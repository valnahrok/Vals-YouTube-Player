use crate::models::{
    AppLanguage, DashboardStats, LibraryData, Playlist, PlaylistFolder, PlaylistSortMode,
    PlaylistSource, SavedWindowState, TopChannelStat, VideoItem, WatchChartBucket,
    WatchHistoryEntry, WatchStatsRange,
};
use anyhow::{Context, Result};
use rusqlite::{Connection, OptionalExtension, params};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, OnceLock, RwLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const DB_FILENAME: &str = "vytp.db";
const HISTORY_MERGE_WINDOW_SECS: i64 = 30 * 60;
const DASHBOARD_HISTORY_LIMIT: i64 = 15;
const HISTORY_THUMBNAIL_RETAIN_LIMIT: i64 = 20;

pub fn app_data_dir() -> PathBuf {
    let base = dirs::data_dir().unwrap_or_else(|| PathBuf::from("."));
    base.join("ValsYouTubePlayer")
}

pub fn thumbnail_cache_dir() -> PathBuf {
    app_data_dir().join("thumbnails")
}

pub fn safe_thumbnail_key(video_id: &str) -> Cow<'_, str> {
    if video_id
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        Cow::Borrowed(video_id)
    } else {
        Cow::Owned(
            video_id
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
                .collect(),
        )
    }
}

pub fn thumbnail_path_with_ext(video_id: &str, ext: &str) -> PathBuf {
    let safe_id = safe_thumbnail_key(video_id);
    thumbnail_cache_dir().join(format!("{}.{}", safe_id, ext))
}

fn unix_now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

// --- SQLite Database Initialization & Persistent Connection ---

fn open_db_in_dir(dir: &Path) -> Result<Connection> {
    fs::create_dir_all(dir).context("Konnte App-Datenverzeichnis nicht erstellen")?;
    let db_path = dir.join(DB_FILENAME);
    let conn = Connection::open(&db_path).context("Konnte SQLite-Datenbank nicht öffnen")?;
    conn.busy_timeout(Duration::from_secs(5))?;
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA foreign_keys = ON;
         PRAGMA temp_store = MEMORY;

         CREATE TABLE IF NOT EXISTS app_settings (
             key TEXT PRIMARY KEY,
             value TEXT NOT NULL
         );

         CREATE TABLE IF NOT EXISTS folders (
             id TEXT PRIMARY KEY,
             name TEXT NOT NULL,
             sort_order INTEGER NOT NULL
         );

         CREATE TABLE IF NOT EXISTS playlists (
             id TEXT PRIMARY KEY,
             name TEXT NOT NULL,
             description TEXT NOT NULL,
             source_kind TEXT NOT NULL,
             source_playlist_id TEXT,
             source_url TEXT,
             cover_url TEXT,
             folder_id TEXT,
             last_played_index INTEGER,
             sort_order INTEGER NOT NULL
         );

         CREATE TABLE IF NOT EXISTS videos (
             id TEXT PRIMARY KEY,
             playlist_id TEXT NOT NULL,
             video_id TEXT NOT NULL,
             title TEXT NOT NULL,
             channel TEXT NOT NULL,
             duration TEXT NOT NULL,
             duration_seconds INTEGER,
             watched INTEGER NOT NULL DEFAULT 0,
             resume_position_seconds REAL NOT NULL DEFAULT 0.0,
             is_live INTEGER NOT NULL DEFAULT 0,
             sort_order INTEGER NOT NULL,
             FOREIGN KEY (playlist_id) REFERENCES playlists(id) ON DELETE CASCADE
         );

         CREATE INDEX IF NOT EXISTS idx_videos_playlist_order
             ON videos(playlist_id, sort_order);

         CREATE TABLE IF NOT EXISTS watch_history (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             playlist_id TEXT,
             playlist_name TEXT NOT NULL,
             video_id TEXT NOT NULL,
             title TEXT NOT NULL,
             channel TEXT NOT NULL,
             watched_at INTEGER NOT NULL,
             watch_seconds INTEGER NOT NULL DEFAULT 0,
             completed INTEGER NOT NULL DEFAULT 0
         );

         CREATE INDEX IF NOT EXISTS idx_watch_history_watched_at
             ON watch_history(watched_at DESC);
         CREATE INDEX IF NOT EXISTS idx_watch_history_video_time
             ON watch_history(video_id, watched_at DESC);

         CREATE TABLE IF NOT EXISTS daily_watch_stats (
             day TEXT PRIMARY KEY,
             watch_seconds INTEGER NOT NULL DEFAULT 0,
             videos_started INTEGER NOT NULL DEFAULT 0,
             videos_completed INTEGER NOT NULL DEFAULT 0
         );",
    )
    .context("SQLite-Schema konnte nicht initialisiert werden")?;

    ensure_videos_is_live_column(&conn)?;
    Ok(conn)
}

/// Ensures pre-existing `videos` tables transparently gain `is_live` if ever opened from an older dev DB.
fn ensure_videos_is_live_column(conn: &Connection) -> Result<()> {
    let mut stmt = conn.prepare("PRAGMA table_info(videos)")?;
    let has_is_live = stmt
        .query_map([], |row| row.get::<_, String>(1))?
        .flatten()
        .any(|col| col == "is_live");
    if !has_is_live {
        conn.execute(
            "ALTER TABLE videos ADD COLUMN is_live INTEGER NOT NULL DEFAULT 0",
            [],
        )?;
    }
    Ok(())
}

// --- Async Debounced Coalescing Library Saver & Reusable Main DB Connection ---

const SAVE_DEBOUNCE: Duration = Duration::from_millis(250);
const SAVE_MAX_DEBOUNCE: Duration = Duration::from_millis(1500);

struct PendingSave {
    data: LibraryData,
    first_queued: Instant,
    deadline: Instant,
}

struct LibrarySaver {
    pending: Mutex<Option<PendingSave>>,
    notify: Condvar,
    db: Mutex<Option<Connection>>,
}

fn library_saver() -> &'static Arc<LibrarySaver> {
    static SAVER: OnceLock<Arc<LibrarySaver>> = OnceLock::new();
    SAVER.get_or_init(|| {
        let saver = Arc::new(LibrarySaver {
            pending: Mutex::new(None),
            notify: Condvar::new(),
            db: Mutex::new(None),
        });
        let worker_saver = Arc::clone(&saver);
        let _ = thread::Builder::new()
            .name("library-saver".to_string())
            .spawn(move || {
                loop {
                    let next = {
                        let Ok(mut guard) = worker_saver.pending.lock() else {
                            break;
                        };
                        loop {
                            let Some(pending) = guard.as_ref() else {
                                match worker_saver.notify.wait(guard) {
                                    Ok(g) => {
                                        guard = g;
                                        continue;
                                    }
                                    Err(_) => return,
                                }
                            };
                            let now = Instant::now();
                            let max_deadline = pending.first_queued + SAVE_MAX_DEBOUNCE;
                            let target_time = pending.deadline.min(max_deadline);
                            if now >= target_time {
                                break guard.take().map(|p| p.data);
                            }
                            let wait_dur = target_time.saturating_duration_since(now);
                            match worker_saver.notify.wait_timeout(guard, wait_dur) {
                                Ok((g, _)) => guard = g,
                                Err(_) => return,
                            }
                        }
                    };
                    if let Some(data) = next {
                        let _ = with_main_db(|conn| write_library_on_conn(conn, &data));
                    }
                }
            });
        saver
    })
}

/// Executes `f` against the lazily initialized persistent SQLite connection for `app_data_dir()`.
/// Avoids reopening the database file and re-running DDL/PRAGMAs on every save or 10s watch tick.
fn with_main_db<T>(f: impl FnOnce(&mut Connection) -> Result<T>) -> Result<T> {
    let saver = library_saver();
    let mut guard = saver
        .db
        .lock()
        .map_err(|_| anyhow::anyhow!("Datenbank-Mutex vergiftet"))?;
    if guard.is_none() {
        *guard = Some(open_db_in_dir(&app_data_dir())?);
    }
    let Some(conn) = guard.as_mut() else {
        return Err(anyhow::anyhow!("Datenbankverbindung nicht verfügbar"));
    };
    f(conn)
}

fn sort_mode_to_str(mode: PlaylistSortMode) -> &'static str {
    match mode {
        PlaylistSortMode::Manual => "Manual",
        PlaylistSortMode::NameAsc => "NameAsc",
        PlaylistSortMode::NameDesc => "NameDesc",
        PlaylistSortMode::ProgressDesc => "ProgressDesc",
    }
}

fn sort_mode_from_str(s: &str) -> PlaylistSortMode {
    match s {
        "NameAsc" => PlaylistSortMode::NameAsc,
        "NameDesc" => PlaylistSortMode::NameDesc,
        "ProgressDesc" => PlaylistSortMode::ProgressDesc,
        _ => PlaylistSortMode::Manual,
    }
}

fn language_to_str(lang: AppLanguage) -> &'static str {
    match lang {
        AppLanguage::De => "De",
        AppLanguage::En => "En",
    }
}

fn language_from_str(s: &str) -> AppLanguage {
    match s {
        "En" => AppLanguage::En,
        _ => AppLanguage::De,
    }
}

fn write_library_on_conn(conn: &mut Connection, data: &LibraryData) -> Result<()> {
    let tx = conn.transaction()?;

    {
        let mut upsert_setting = tx.prepare_cached(
            "INSERT INTO app_settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        )?;

        let bool_str = |b: bool| if b { "1" } else { "0" };
        upsert_setting.execute(params!["sidebar_open", bool_str(data.sidebar_open)])?;
        upsert_setting.execute(params!["autoplay_next", bool_str(data.autoplay_next)])?;
        upsert_setting.execute(params!["loop_playlist", bool_str(data.loop_playlist)])?;
        upsert_setting.execute(params![
            "auto_mark_watched",
            bool_str(data.auto_mark_watched)
        ])?;
        upsert_setting.execute(params!["drawer_open", bool_str(data.drawer_open)])?;
        upsert_setting.execute(params![
            "selected_playlist_id",
            data.selected_playlist_id.as_deref().unwrap_or("")
        ])?;
        let window_state_json = data
            .window_state
            .as_ref()
            .and_then(|ws| serde_json::to_string(ws).ok())
            .unwrap_or_default();
        upsert_setting.execute(params!["window_state", window_state_json])?;
        upsert_setting.execute(params!["volume", data.volume.to_string()])?;
        upsert_setting.execute(params!["muted", bool_str(data.muted)])?;
        upsert_setting.execute(params![
            "playlist_sort_mode",
            sort_mode_to_str(data.playlist_sort_mode)
        ])?;
        upsert_setting.execute(params!["preferred_quality", &data.preferred_quality])?;
        upsert_setting.execute(params!["language", language_to_str(data.language)])?;
        upsert_setting.execute(params!["user_name", &data.user_name])?;
    }

    // Replace folders, playlists, and videos cleanly inside the same atomic SQLite transaction.
    // `watch_history` and `daily_watch_stats` are intentionally untouched!
    tx.execute("DELETE FROM videos", [])?;
    tx.execute("DELETE FROM playlists", [])?;
    tx.execute("DELETE FROM folders", [])?;

    {
        let mut ins_folder =
            tx.prepare_cached("INSERT INTO folders (id, name, sort_order) VALUES (?1, ?2, ?3)")?;
        for (idx, folder) in data.folders.iter().enumerate() {
            ins_folder.execute(params![folder.id, folder.name, idx as i64])?;
        }
    }

    {
        let mut ins_pl = tx.prepare_cached(
            "INSERT INTO playlists (
                id, name, description, source_kind, source_playlist_id, source_url,
                cover_url, folder_id, last_played_index, sort_order
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        )?;
        let mut ins_vid = tx.prepare_cached(
            "INSERT INTO videos (
                id, playlist_id, video_id, title, channel, duration, duration_seconds,
                watched, resume_position_seconds, is_live, sort_order
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        )?;

        for (p_idx, pl) in data.playlists.iter().enumerate() {
            let (source_kind, source_pid, source_url) = match &pl.source {
                PlaylistSource::Custom => ("Custom", None, None),
                PlaylistSource::YouTube {
                    playlist_id,
                    source_url,
                } => (
                    "YouTube",
                    Some(playlist_id.as_str()),
                    Some(source_url.as_str()),
                ),
            };
            ins_pl.execute(params![
                pl.id,
                pl.name,
                pl.description,
                source_kind,
                source_pid,
                source_url,
                pl.cover_url,
                pl.folder_id,
                pl.last_played_index.map(|i| i as i64),
                p_idx as i64,
            ])?;

            for (v_idx, vid) in pl.videos.iter().enumerate() {
                ins_vid.execute(params![
                    vid.id,
                    pl.id,
                    vid.video_id,
                    vid.title,
                    vid.channel,
                    vid.duration,
                    vid.duration_seconds.map(|s| s as i64),
                    if vid.watched { 1i64 } else { 0i64 },
                    vid.resume_position_seconds,
                    if vid.is_live { 1i64 } else { 0i64 },
                    v_idx as i64,
                ])?;
            }
        }
    }

    tx.commit()?;
    Ok(())
}

fn write_library_to_dir(dir: &Path, data: &LibraryData) -> Result<()> {
    let mut conn = open_db_in_dir(dir)?;
    write_library_on_conn(&mut conn, data)
}

fn try_load_legacy_json(dir: &Path) -> Option<LibraryData> {
    let primary = dir.join("library.json");
    if primary.exists()
        && let Ok(raw) = fs::read_to_string(&primary)
        && let Ok(parsed) = serde_json::from_str::<LibraryData>(&raw)
    {
        return Some(parsed);
    }
    let backup = dir.join("library.json.bak");
    if backup.exists()
        && let Ok(raw) = fs::read_to_string(&backup)
        && let Ok(parsed) = serde_json::from_str::<LibraryData>(&raw)
    {
        return Some(parsed);
    }
    None
}

fn load_library_from_db(conn: &Connection) -> Result<LibraryData> {
    let mut data = LibraryData::default();

    {
        let mut stmt = conn.prepare_cached("SELECT key, value FROM app_settings")?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        for row in rows.flatten() {
            let (k, v) = row;
            match k.as_str() {
                "sidebar_open" => data.sidebar_open = v == "1",
                "autoplay_next" => data.autoplay_next = v == "1",
                "loop_playlist" => data.loop_playlist = v == "1",
                "auto_mark_watched" => data.auto_mark_watched = v == "1",
                "drawer_open" => data.drawer_open = v == "1",
                "selected_playlist_id" => {
                    data.selected_playlist_id = if v.is_empty() { None } else { Some(v) };
                }
                "window_state" => {
                    data.window_state = if v.is_empty() {
                        None
                    } else {
                        serde_json::from_str::<SavedWindowState>(&v).ok()
                    };
                }
                "volume" => {
                    if let Ok(vol) = v.parse::<u8>() {
                        data.volume = vol.min(100);
                    }
                }
                "muted" => data.muted = v == "1",
                "playlist_sort_mode" => data.playlist_sort_mode = sort_mode_from_str(&v),
                "preferred_quality" => {
                    if !v.is_empty() {
                        data.preferred_quality = v;
                    }
                }
                "language" => data.language = language_from_str(&v),
                "user_name" => data.user_name = v,
                _ => {}
            }
        }
    }

    {
        let mut stmt =
            conn.prepare_cached("SELECT id, name FROM folders ORDER BY sort_order ASC")?;
        let rows = stmt.query_map([], |row| {
            Ok(PlaylistFolder {
                id: row.get(0)?,
                name: row.get(1)?,
            })
        })?;
        for folder in rows.flatten() {
            data.folders.push(folder);
        }
    }

    // Load all videos grouped by playlist_id in a single sequential index scan
    let mut videos_by_playlist: HashMap<String, Vec<VideoItem>> = HashMap::new();
    {
        let mut stmt = conn.prepare_cached(
            "SELECT id, playlist_id, video_id, title, channel, duration, duration_seconds,
                    watched, resume_position_seconds, is_live
             FROM videos
             ORDER BY playlist_id ASC, sort_order ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            let playlist_id: String = row.get(1)?;
            let dur_secs: Option<i64> = row.get(6)?;
            let watched_int: i64 = row.get(7)?;
            let is_live_int: i64 = row.get(9)?;
            let video = VideoItem {
                id: row.get(0)?,
                video_id: row.get(2)?,
                title: row.get(3)?,
                channel: row.get(4)?,
                duration: row.get(5)?,
                duration_seconds: dur_secs.and_then(|s| u64::try_from(s).ok()),
                watched: watched_int != 0,
                resume_position_seconds: row.get(8)?,
                is_live: is_live_int != 0,
            };
            Ok((playlist_id, video))
        })?;
        for row in rows.flatten() {
            videos_by_playlist.entry(row.0).or_default().push(row.1);
        }
    }

    {
        let mut stmt = conn.prepare_cached(
            "SELECT id, name, description, source_kind, source_playlist_id, source_url,
                    cover_url, folder_id, last_played_index
             FROM playlists
             ORDER BY sort_order ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            let id: String = row.get(0)?;
            let source_kind: String = row.get(3)?;
            let source_pid: Option<String> = row.get(4)?;
            let source_url: Option<String> = row.get(5)?;
            let last_played: Option<i64> = row.get(8)?;
            let source = if source_kind.eq_ignore_ascii_case("youtube") {
                PlaylistSource::YouTube {
                    playlist_id: source_pid.unwrap_or_default(),
                    source_url: source_url.unwrap_or_default(),
                }
            } else {
                PlaylistSource::Custom
            };
            Ok(Playlist {
                id,
                name: row.get(1)?,
                description: row.get(2)?,
                source,
                cover_url: row.get(6)?,
                folder_id: row.get(7)?,
                videos: Vec::new(),
                last_played_index: last_played.and_then(|i| usize::try_from(i).ok()),
            })
        })?;
        for mut pl in rows.flatten() {
            if let Some(vids) = videos_by_playlist.remove(&pl.id) {
                pl.videos = vids;
            }
            data.playlists.push(pl);
        }
    }

    Ok(data)
}

fn load_library_from_dir(dir: &Path) -> LibraryData {
    let db_path = dir.join(DB_FILENAME);

    // One-time seamless migration from legacy library.json -> vytp.db
    if !db_path.exists()
        && let Some(legacy_data) = try_load_legacy_json(dir)
        && write_library_to_dir(dir, &legacy_data).is_ok()
    {
        let legacy_json = dir.join("library.json");
        let archived = dir.join("library.json.pre-sqlite.bak");
        if legacy_json.exists() && !archived.exists() {
            let _ = fs::rename(&legacy_json, &archived);
        }
        return legacy_data;
    }

    match open_db_in_dir(dir).and_then(|conn| load_library_from_db(&conn)) {
        Ok(data) => data,
        Err(_) => try_load_legacy_json(dir).unwrap_or_default(),
    }
}

pub fn load_library() -> LibraryData {
    let dir = app_data_dir();
    let db_path = dir.join(DB_FILENAME);
    if !db_path.exists() {
        return load_library_from_dir(&dir);
    }
    with_main_db(|conn| load_library_from_db(conn))
        .unwrap_or_else(|_| load_library_from_dir(&dir))
}

/// Queues a non-blocking debounced background save on the dedicated writer thread.
/// Rapid successive calls (e.g. volume drag/scroll or window resize) coalesce into a single write.
pub fn save_library_async(data: &LibraryData) {
    let saver = library_saver();
    let now = Instant::now();
    if let Ok(mut pending) = saver.pending.lock() {
        let first_queued = pending
            .as_ref()
            .map(|p| p.first_queued)
            .unwrap_or(now);
        *pending = Some(PendingSave {
            data: data.clone(),
            first_queued,
            deadline: now + SAVE_DEBOUNCE,
        });
        saver.notify.notify_one();
    }
}

/// Synchronously flushes `data` to SQLite when `force` is true or a debounced async write is still
/// pending (serialized against any in-flight background write). Skips disk I/O completely when
/// nothing is dirty, preventing duplicate writes on close.
pub fn flush_library(data: &LibraryData, force: bool) -> Result<()> {
    let saver = library_saver();
    let had_pending = if let Ok(mut pending) = saver.pending.lock() {
        pending.take().is_some()
    } else {
        false
    };
    if !force && !had_pending {
        return Ok(());
    }
    with_main_db(|conn| write_library_on_conn(conn, data))
}

// --- Incremental Watch History & Playback Statistics (SQLite) ---

#[derive(Debug, Clone)]
pub struct WatchActivityUpdate {
    pub playlist_id: Option<String>,
    pub playlist_name: String,
    pub video_id: String,
    pub title: String,
    pub channel: String,
    pub delta_seconds: u64,
    pub started: bool,
    pub completed: bool,
}

fn record_watch_activity_on_conn(conn: &mut Connection, event: &WatchActivityUpdate) -> Result<()> {
    if event.video_id.is_empty() {
        return Ok(());
    }
    let tx = conn.transaction()?;
    let now = unix_now_secs();
    let today: String = tx.query_row("SELECT date('now', 'localtime')", [], |r| r.get(0))?;

    // 1. Update aggregated daily statistics table (O(1) upsert)
    tx.prepare_cached(
        "INSERT INTO daily_watch_stats (day, watch_seconds, videos_started, videos_completed)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(day) DO UPDATE SET
             watch_seconds = watch_seconds + excluded.watch_seconds,
             videos_started = videos_started + excluded.videos_started,
             videos_completed = videos_completed + excluded.videos_completed",
    )?
    .execute(params![
        today,
        event.delta_seconds as i64,
        if event.started { 1i64 } else { 0i64 },
        if event.completed { 1i64 } else { 0i64 },
    ])?;

    // 2. Coalesce into an existing recent watch_history row for the same video (within 30 min)
    //    via the covering `(video_id, watched_at DESC)` index.
    let merge_cutoff = now - HISTORY_MERGE_WINDOW_SECS;
    let recent_row: Option<i64> = tx
        .prepare_cached(
            "SELECT id FROM watch_history
             WHERE video_id = ?1 AND watched_at >= ?2
             ORDER BY watched_at DESC
             LIMIT 1",
        )?
        .query_row(params![event.video_id, merge_cutoff], |r| r.get(0))
        .optional()?;

    if let Some(row_id) = recent_row {
        tx.prepare_cached(
            "UPDATE watch_history
             SET watched_at = ?1,
                 watch_seconds = watch_seconds + ?2,
                 completed = MAX(completed, ?3),
                 playlist_id = COALESCE(?4, playlist_id),
                 playlist_name = CASE WHEN ?5 <> '' THEN ?5 ELSE playlist_name END,
                 title = CASE WHEN ?6 <> '' THEN ?6 ELSE title END,
                 channel = CASE WHEN ?7 <> '' THEN ?7 ELSE channel END
             WHERE id = ?8",
        )?
        .execute(params![
            now,
            event.delta_seconds as i64,
            if event.completed { 1i64 } else { 0i64 },
            event.playlist_id,
            event.playlist_name,
            event.title,
            event.channel,
            row_id,
        ])?;
    } else if event.started || event.delta_seconds > 0 || event.completed {
        tx.prepare_cached(
            "INSERT INTO watch_history (
                playlist_id, playlist_name, video_id, title, channel,
                watched_at, watch_seconds, completed
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        )?
        .execute(params![
            event.playlist_id,
            event.playlist_name,
            event.video_id,
            event.title,
            event.channel,
            now,
            event.delta_seconds as i64,
            if event.completed { 1i64 } else { 0i64 },
        ])?;
    }

    tx.commit()?;
    Ok(())
}

/// Records real playback time, video starts, and video completions incrementally in SQLite.
pub fn record_watch_activity(event: &WatchActivityUpdate) {
    let _ = with_main_db(|conn| record_watch_activity_on_conn(conn, event));
}

pub fn delete_watch_history_entry(entry_id: i64) {
    let _ = with_main_db(|conn| {
        conn.prepare_cached("DELETE FROM watch_history WHERE id = ?1")?
            .execute(params![entry_id])?;
        Ok(())
    });
}

pub fn clear_watch_history() {
    let _ = with_main_db(|conn| {
        conn.execute("DELETE FROM watch_history", [])?;
        Ok(())
    });
}

fn weekday_short_label(dow: u32, lang: AppLanguage) -> &'static str {
    match (lang, dow) {
        (AppLanguage::De, 0) => "So",
        (AppLanguage::De, 1) => "Mo",
        (AppLanguage::De, 2) => "Di",
        (AppLanguage::De, 3) => "Mi",
        (AppLanguage::De, 4) => "Do",
        (AppLanguage::De, 5) => "Fr",
        (AppLanguage::De, 6) => "Sa",
        (AppLanguage::En, 0) => "Sun",
        (AppLanguage::En, 1) => "Mon",
        (AppLanguage::En, 2) => "Tue",
        (AppLanguage::En, 3) => "Wed",
        (AppLanguage::En, 4) => "Thu",
        (AppLanguage::En, 5) => "Fri",
        (AppLanguage::En, 6) => "Sat",
        _ => "",
    }
}

fn month_short_label(month: u32, lang: AppLanguage) -> &'static str {
    match (lang, month) {
        (AppLanguage::De, 1) => "Jan",
        (AppLanguage::De, 2) => "Feb",
        (AppLanguage::De, 3) => "Mär",
        (AppLanguage::De, 4) => "Apr",
        (AppLanguage::De, 5) => "Mai",
        (AppLanguage::De, 6) => "Jun",
        (AppLanguage::De, 7) => "Jul",
        (AppLanguage::De, 8) => "Aug",
        (AppLanguage::De, 9) => "Sep",
        (AppLanguage::De, 10) => "Okt",
        (AppLanguage::De, 11) => "Nov",
        (AppLanguage::De, 12) => "Dez",
        (AppLanguage::En, 1) => "Jan",
        (AppLanguage::En, 2) => "Feb",
        (AppLanguage::En, 3) => "Mar",
        (AppLanguage::En, 4) => "Apr",
        (AppLanguage::En, 5) => "May",
        (AppLanguage::En, 6) => "Jun",
        (AppLanguage::En, 7) => "Jul",
        (AppLanguage::En, 8) => "Aug",
        (AppLanguage::En, 9) => "Sep",
        (AppLanguage::En, 10) => "Oct",
        (AppLanguage::En, 11) => "Nov",
        (AppLanguage::En, 12) => "Dec",
        _ => "",
    }
}

fn load_dashboard_stats_on_conn(
    conn: &Connection,
    range: WatchStatsRange,
    lang: AppLanguage,
) -> Result<DashboardStats> {
    let mut stats = DashboardStats::default();

    // 1. Single local-clock + Julian-day anchor query
    let (today_str, yesterday_str, today_jd, local_hour): (String, String, i64, u32) =
        conn.query_row(
            "SELECT date('now', 'localtime'),
                    date('now', 'localtime', '-1 day'),
                    CAST(julianday(date('now', 'localtime')) AS INTEGER),
                    CAST(strftime('%H', 'now', 'localtime') AS INTEGER)",
            [],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get::<_, i64>(3)?.clamp(0, 23) as u32,
                ))
            },
        )?;
    stats.local_hour = local_hour;

    // 2. Single-pass conditional aggregate for ALL headline KPIs (replaces 4 separate scans)
    let (total_secs, total_completed, active_days, today_secs, week_secs, month_secs): (
        i64,
        i64,
        i64,
        i64,
        i64,
        i64,
    ) = conn.query_row(
        "SELECT COALESCE(SUM(watch_seconds), 0),
                COALESCE(SUM(videos_completed), 0),
                SUM(CASE WHEN watch_seconds > 0 OR videos_completed > 0 OR videos_started > 0 THEN 1 ELSE 0 END),
                COALESCE(SUM(CASE WHEN day = ?1 THEN watch_seconds ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN day >= date('now', 'localtime', '-6 days') THEN watch_seconds ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN day >= date('now', 'localtime', '-29 days') THEN watch_seconds ELSE 0 END), 0)
         FROM daily_watch_stats",
        params![today_str],
        |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get::<_, Option<i64>>(2)?.unwrap_or(0),
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
            ))
        },
    )?;
    stats.total_watch_seconds = total_secs.max(0) as u64;
    stats.total_videos_completed = total_completed.max(0) as u64;
    stats.active_days = active_days.max(0) as u64;
    stats.today_watch_seconds = today_secs.max(0) as u64;
    stats.week_watch_seconds = week_secs.max(0) as u64;
    stats.month_watch_seconds = month_secs.max(0) as u64;

    // 3. Single-query streak computation via integer Julian day numbers (0 SQL round-trips in loops)
    {
        let mut active_jds: HashSet<i64> = HashSet::new();
        let mut stmt = conn.prepare_cached(
            "SELECT CAST(julianday(day) AS INTEGER)
             FROM daily_watch_stats
             WHERE watch_seconds > 0 OR videos_completed > 0 OR videos_started > 0",
        )?;
        for jd in stmt.query_map([], |r| r.get::<_, i64>(0))?.flatten() {
            active_jds.insert(jd);
        }

        let start_jd = if active_jds.contains(&today_jd) {
            Some(today_jd)
        } else if active_jds.contains(&(today_jd - 1)) {
            Some(today_jd - 1)
        } else {
            None
        };

        if let Some(mut cur_jd) = start_jd {
            let mut streak = 0u64;
            while active_jds.contains(&cur_jd) {
                streak += 1;
                cur_jd -= 1;
            }
            stats.current_streak_days = streak;
        }
    }

    // 4. Single recursive CTE query per chart range (eliminates N+1 date queries completely)
    match range {
        WatchStatsRange::Days7 => {
            let mut stmt = conn.prepare_cached(
                "WITH RECURSIVE span(offset) AS (
                     VALUES (6)
                     UNION ALL
                     SELECT offset - 1 FROM span WHERE offset > 0
                 ),
                 days AS (
                     SELECT date('now', 'localtime', '-' || offset || ' days') AS day_key,
                            CAST(strftime('%w', date('now', 'localtime', '-' || offset || ' days')) AS INTEGER) AS dow,
                            strftime('%d.%m.', date('now', 'localtime', '-' || offset || ' days')) AS ddmm,
                            offset
                     FROM span
                 )
                 SELECT d.dow, d.ddmm, COALESCE(s.watch_seconds, 0)
                 FROM days d
                 LEFT JOIN daily_watch_stats s ON s.day = d.day_key
                 ORDER BY d.offset DESC",
            )?;
            for row in stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, i64>(0)? as u32,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?.max(0) as u64,
                    ))
                })?
                .flatten()
            {
                let wd = weekday_short_label(row.0, lang);
                stats.chart_buckets.push(WatchChartBucket {
                    label: wd.to_string(),
                    full_label: format!("{} {}", wd, row.1),
                    watch_seconds: row.2,
                });
            }
        }
        WatchStatsRange::Days30 => {
            let mut stmt = conn.prepare_cached(
                "WITH RECURSIVE span(offset) AS (
                     VALUES (29)
                     UNION ALL
                     SELECT offset - 1 FROM span WHERE offset > 0
                 ),
                 days AS (
                     SELECT date('now', 'localtime', '-' || offset || ' days') AS day_key,
                            strftime('%d', date('now', 'localtime', '-' || offset || ' days')) AS short_d,
                            strftime('%d.%m.%Y', date('now', 'localtime', '-' || offset || ' days')) AS full_d,
                            offset
                     FROM span
                 )
                 SELECT d.short_d, d.full_d, COALESCE(s.watch_seconds, 0)
                 FROM days d
                 LEFT JOIN daily_watch_stats s ON s.day = d.day_key
                 ORDER BY d.offset DESC",
            )?;
            for row in stmt
                .query_map([], |r| {
                    Ok(WatchChartBucket {
                        label: r.get(0)?,
                        full_label: r.get(1)?,
                        watch_seconds: r.get::<_, i64>(2)?.max(0) as u64,
                    })
                })?
                .flatten()
            {
                stats.chart_buckets.push(row);
            }
        }
        WatchStatsRange::Months12 => {
            let mut stmt = conn.prepare_cached(
                "WITH RECURSIVE span(offset) AS (
                     VALUES (11)
                     UNION ALL
                     SELECT offset - 1 FROM span WHERE offset > 0
                 ),
                 months AS (
                     SELECT strftime('%Y-%m', date('now', 'localtime', 'start of month', '-' || offset || ' months')) AS ym,
                            CAST(strftime('%m', date('now', 'localtime', 'start of month', '-' || offset || ' months')) AS INTEGER) AS m_num,
                            strftime('%Y', date('now', 'localtime', 'start of month', '-' || offset || ' months')) AS yr,
                            offset
                     FROM span
                 ),
                 agg AS (
                     SELECT substr(day, 1, 7) AS ym, COALESCE(SUM(watch_seconds), 0) AS secs
                     FROM daily_watch_stats
                     WHERE day >= date('now', 'localtime', 'start of month', '-11 months')
                     GROUP BY ym
                 )
                 SELECT m.m_num, m.yr, COALESCE(a.secs, 0)
                 FROM months m
                 LEFT JOIN agg a ON a.ym = m.ym
                 ORDER BY m.offset DESC",
            )?;
            for row in stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, i64>(0)? as u32,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?.max(0) as u64,
                    ))
                })?
                .flatten()
            {
                let m_lbl = month_short_label(row.0, lang);
                stats.chart_buckets.push(WatchChartBucket {
                    label: m_lbl.to_string(),
                    full_label: format!("{} {}", m_lbl, row.1),
                    watch_seconds: row.2,
                });
            }
        }
        WatchStatsRange::Years => {
            let mut by_year: HashMap<i32, u64> = HashMap::new();
            let mut stmt = conn.prepare_cached(
                "SELECT CAST(substr(day, 1, 4) AS INTEGER) AS yr,
                        COALESCE(SUM(watch_seconds), 0)
                 FROM daily_watch_stats
                 GROUP BY yr
                 ORDER BY yr ASC",
            )?;
            for row in stmt
                .query_map([], |r| Ok((r.get::<_, i32>(0)?, r.get::<_, i64>(1)?.max(0) as u64)))?
                .flatten()
            {
                by_year.insert(row.0, row.1);
            }
            let cur_year: i32 = conn.query_row(
                "SELECT CAST(strftime('%Y', 'now', 'localtime') AS INTEGER)",
                [],
                |r| r.get(0),
            )?;
            let start_year = by_year
                .keys()
                .copied()
                .min()
                .unwrap_or(cur_year)
                .min(cur_year - 2);
            for yr in start_year..=cur_year {
                let secs = by_year.get(&yr).copied().unwrap_or(0);
                let label = yr.to_string();
                stats.chart_buckets.push(WatchChartBucket {
                    label: label.clone(),
                    full_label: label,
                    watch_seconds: secs,
                });
            }
        }
    }

    // 5. Top 5 most-watched channels (all time)
    {
        let mut stmt = conn.prepare_cached(
            "SELECT channel,
                    COALESCE(SUM(watch_seconds), 0) AS total_s,
                    COUNT(DISTINCT video_id) AS vid_cnt
             FROM watch_history
             WHERE TRIM(channel) <> ''
             GROUP BY channel
             ORDER BY total_s DESC, vid_cnt DESC
             LIMIT 5",
        )?;
        for row in stmt
            .query_map([], |r| {
                Ok(TopChannelStat {
                    channel: r.get(0)?,
                    watch_seconds: r.get::<_, i64>(1)?.max(0) as u64,
                    video_count: r.get::<_, i64>(2)?.max(0) as u64,
                })
            })?
            .flatten()
        {
            stats.top_channels.push(row);
        }
    }

    // 6. Chronological Watch History (capped at latest 15 entries for the Dashboard)
    {
        let mut stmt = conn.prepare_cached(
            "SELECT id, playlist_id, playlist_name, video_id, title, channel,
                    watch_seconds, completed,
                    date(watched_at, 'unixepoch', 'localtime'),
                    strftime('%H:%M', watched_at, 'unixepoch', 'localtime'),
                    strftime('%d.%m.%Y, %H:%M', watched_at, 'unixepoch', 'localtime')
             FROM watch_history
             ORDER BY watched_at DESC, id DESC
             LIMIT ?1",
        )?;
        for row in stmt
            .query_map(params![DASHBOARD_HISTORY_LIMIT], |r| {
                let entry_day: String = r.get(8)?;
                let hm: String = r.get(9)?;
                let full_dt: String = r.get(10)?;
                let formatted_time = if entry_day == today_str {
                    match lang {
                        AppLanguage::De => format!("Heute, {}", hm),
                        AppLanguage::En => format!("Today, {}", hm),
                    }
                } else if entry_day == yesterday_str {
                    match lang {
                        AppLanguage::De => format!("Gestern, {}", hm),
                        AppLanguage::En => format!("Yesterday, {}", hm),
                    }
                } else {
                    full_dt
                };
                Ok(WatchHistoryEntry {
                    id: r.get(0)?,
                    playlist_id: r.get(1)?,
                    playlist_name: r.get(2)?,
                    video_id: r.get(3)?,
                    title: r.get(4)?,
                    channel: r.get(5)?,
                    formatted_time,
                    watch_seconds: r.get::<_, i64>(6)?.max(0) as u64,
                    completed: r.get::<_, i64>(7)? != 0,
                })
            })?
            .flatten()
        {
            stats.recent_history.push(row);
        }
    }

    Ok(stats)
}

pub fn load_dashboard_stats(range: WatchStatsRange, lang: AppLanguage) -> DashboardStats {
    with_main_db(|conn| load_dashboard_stats_on_conn(conn, range, lang)).unwrap_or_default()
}

// --- In-Memory Thumbnail Cache ---

fn thumbnail_index() -> &'static RwLock<HashMap<String, PathBuf>> {
    static INDEX: OnceLock<RwLock<HashMap<String, PathBuf>>> = OnceLock::new();
    INDEX.get_or_init(|| {
        let mut map: HashMap<String, PathBuf> = HashMap::new();
        let dir = thumbnail_cache_dir();
        if let Ok(entries) = fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_file() {
                    continue;
                }
                let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
                    continue;
                };
                if !matches!(ext, "jpg" | "webp" | "png") {
                    continue;
                }
                let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                    continue;
                };
                if fs::metadata(&path).map(|m| m.len() >= 256).unwrap_or(false) {
                    map.insert(stem.to_string(), path);
                }
            }
        }
        RwLock::new(map)
    })
}

pub fn register_cached_thumbnail(key: &str, path: PathBuf) {
    let safe = safe_thumbnail_key(key);
    if let Ok(mut guard) = thumbnail_index().write() {
        guard.insert(safe.into_owned(), path);
    }
}

pub fn invalidate_cached_thumbnail(key: &str) {
    let safe = safe_thumbnail_key(key);
    if let Ok(mut guard) = thumbnail_index().write() {
        guard.remove(safe.as_ref());
    }
}

pub fn cached_thumbnail_if_exists(video_id: &str) -> Option<PathBuf> {
    let safe = safe_thumbnail_key(video_id);
    if let Ok(guard) = thumbnail_index().read() {
        return guard.get(safe.as_ref()).cloned();
    }
    None
}

/// Detects the image container format from raw magic bytes and enforces a minimum valid size.
pub fn detect_image_extension(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() < 256 {
        return None;
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some("jpg");
    }
    if bytes.starts_with(&[0x89, 0x50, 0x4E, 0x47]) {
        return Some("png");
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some("webp");
    }
    None
}

pub fn is_valid_image_bytes(bytes: &[u8]) -> bool {
    detect_image_extension(bytes).is_some()
}

/// Removes cached thumbnail files on disk that are no longer referenced by any playlist/video
/// or recent watch history entry.
pub fn prune_orphaned_thumbnails(valid_keys: &HashSet<String>) -> usize {
    let dir = thumbnail_cache_dir();
    let Ok(entries) = fs::read_dir(&dir) else {
        return 0;
    };
    let mut keep_keys = valid_keys.clone();
    // Retain thumbnails referenced by the Dashboard's recent watch history
    let _ = with_main_db(|conn| {
        let mut stmt = conn.prepare_cached(
            "SELECT DISTINCT video_id FROM watch_history ORDER BY watched_at DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![HISTORY_THUMBNAIL_RETAIN_LIMIT], |r| {
            r.get::<_, String>(0)
        })?;
        for vid in rows.flatten() {
            keep_keys.insert(safe_thumbnail_key(&vid).into_owned());
        }
        Ok(())
    });

    let mut removed = 0usize;
    let mut removed_keys = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if !keep_keys.contains(stem) && fs::remove_file(&path).is_ok() {
            removed += 1;
            removed_keys.push(stem.to_string());
        }
    }
    if !removed_keys.is_empty()
        && let Ok(mut guard) = thumbnail_index().write()
    {
        for key in removed_keys {
            guard.remove(&key);
        }
    }
    removed
}

/// Removes stale per-PID temp WebView2 user-data folders left behind by previous crashed sessions.
pub fn cleanup_stale_webview_dirs() {
    let temp = std::env::temp_dir();
    let my_prefix = format!("vytp-wv2-{}-", std::process::id());
    let Ok(entries) = fs::read_dir(&temp) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if name_str.starts_with("vytp-wv2-") && !name_str.starts_with(&my_prefix) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_test_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "vytp-storage-{}-{}-{}",
            tag,
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn detects_webp_jpeg_png_and_rejects_corrupt_bytes() {
        let mut webp = vec![0u8; 300];
        webp[0..4].copy_from_slice(b"RIFF");
        webp[8..12].copy_from_slice(b"WEBP");
        assert_eq!(detect_image_extension(&webp), Some("webp"));
        assert!(is_valid_image_bytes(&webp));

        let mut jpg = vec![0u8; 300];
        jpg[0..3].copy_from_slice(&[0xFF, 0xD8, 0xFF]);
        assert_eq!(detect_image_extension(&jpg), Some("jpg"));

        let mut png = vec![0u8; 300];
        png[0..4].copy_from_slice(&[0x89, 0x50, 0x4E, 0x47]);
        assert_eq!(detect_image_extension(&png), Some("png"));

        let html_err = b"<html>404 Not Found</html>".repeat(20);
        assert_eq!(detect_image_extension(&html_err), None);
        assert!(!is_valid_image_bytes(&[0xFF, 0xD8, 0xFF, 0x00]));
    }

    #[test]
    fn sqlite_roundtrip_preserves_folders_playlists_videos_and_settings() {
        let dir = temp_test_dir("roundtrip");
        let mut data = LibraryData::default();
        data.user_name = "Val".to_string();
        data.volume = 64;
        data.language = AppLanguage::En;
        data.playlist_sort_mode = PlaylistSortMode::ProgressDesc;

        let folder = PlaylistFolder::new("Musik");
        let fid = folder.id.clone();
        data.folders.push(folder);

        let mut pl = Playlist::new_custom("Synthwave", "Chill");
        pl.folder_id = Some(fid.clone());
        let mut vid = VideoItem::new("dQw4w9WgXcQ", "Night Drive", "RetroWave", "5:00", Some(300));
        vid.watched = true;
        vid.resume_position_seconds = 142.5;
        let live = VideoItem::new("jfKfPfyJRdk", "Lofi Radio", "Lofi Girl", "LIVE", None);
        pl.videos.push(vid);
        pl.videos.push(live);
        data.playlists.push(pl);

        write_library_to_dir(&dir, &data).expect("sqlite write");
        assert!(dir.join(DB_FILENAME).exists());

        let restored = load_library_from_dir(&dir);
        assert_eq!(restored.user_name, "Val");
        assert_eq!(restored.volume, 64);
        assert_eq!(restored.language, AppLanguage::En);
        assert_eq!(restored.playlist_sort_mode, PlaylistSortMode::ProgressDesc);
        assert_eq!(restored.folders.len(), 1);
        assert_eq!(restored.playlists.len(), 1);
        assert_eq!(restored.playlists[0].folder_id.as_deref(), Some(fid.as_str()));
        assert_eq!(restored.playlists[0].videos.len(), 2);
        assert!(restored.playlists[0].videos[0].watched);
        assert!(!restored.playlists[0].videos[0].is_live);
        assert_eq!(restored.playlists[0].videos[0].resume_position_seconds, 142.5);
        assert!(restored.playlists[0].videos[1].is_live);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn migrates_legacy_library_json_to_sqlite_automatically() {
        let dir = temp_test_dir("migrate");
        fs::create_dir_all(&dir).expect("mkdir");

        let mut legacy = LibraryData::default();
        legacy.volume = 72;
        legacy.playlists.push(Playlist::new_custom("Old Collection", ""));
        let raw = serde_json::to_string_pretty(&legacy).expect("serialize");
        fs::write(dir.join("library.json"), raw).expect("write legacy json");

        let loaded = load_library_from_dir(&dir);
        assert_eq!(loaded.volume, 72);
        assert_eq!(loaded.playlists.len(), 1);
        assert_eq!(loaded.playlists[0].name, "Old Collection");
        assert!(dir.join(DB_FILENAME).exists());
        assert!(dir.join("library.json.pre-sqlite.bak").exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn tracks_watch_history_and_aggregates_dashboard_stats() {
        let dir = temp_test_dir("history");
        let mut conn = open_db_in_dir(&dir).expect("open db");

        record_watch_activity_on_conn(
            &mut conn,
            &WatchActivityUpdate {
                playlist_id: Some("pl-1".to_string()),
                playlist_name: "Gaming".to_string(),
                video_id: "abcdefghijk".to_string(),
                title: "Episode 1".to_string(),
                channel: "Gronkh".to_string(),
                delta_seconds: 120,
                started: true,
                completed: false,
            },
        )
        .expect("record start");

        // Second flush for the same video within 30 min merges cleanly into the same history row
        record_watch_activity_on_conn(
            &mut conn,
            &WatchActivityUpdate {
                playlist_id: Some("pl-1".to_string()),
                playlist_name: "Gaming".to_string(),
                video_id: "abcdefghijk".to_string(),
                title: "Episode 1".to_string(),
                channel: "Gronkh".to_string(),
                delta_seconds: 180,
                started: false,
                completed: true,
            },
        )
        .expect("record completion");

        let stats_7d =
            load_dashboard_stats_on_conn(&conn, WatchStatsRange::Days7, AppLanguage::De)
                .expect("load 7d stats");
        assert_eq!(stats_7d.total_watch_seconds, 300);
        assert_eq!(stats_7d.today_watch_seconds, 300);
        assert_eq!(stats_7d.week_watch_seconds, 300);
        assert_eq!(stats_7d.month_watch_seconds, 300);
        assert_eq!(stats_7d.total_videos_completed, 1);
        assert_eq!(stats_7d.current_streak_days, 1);
        assert_eq!(stats_7d.chart_buckets.len(), 7);
        assert_eq!(stats_7d.recent_history.len(), 1);
        assert_eq!(stats_7d.recent_history[0].watch_seconds, 300);
        assert!(stats_7d.recent_history[0].completed);
        assert_eq!(stats_7d.top_channels.len(), 1);
        assert_eq!(stats_7d.top_channels[0].channel, "Gronkh");
        assert_eq!(stats_7d.top_channels[0].video_count, 1);

        let stats_30d =
            load_dashboard_stats_on_conn(&conn, WatchStatsRange::Days30, AppLanguage::De)
                .expect("load 30d stats");
        assert_eq!(stats_30d.chart_buckets.len(), 30);

        let stats_12m =
            load_dashboard_stats_on_conn(&conn, WatchStatsRange::Months12, AppLanguage::En)
                .expect("load 12m stats");
        assert_eq!(stats_12m.chart_buckets.len(), 12);

        let stats_years =
            load_dashboard_stats_on_conn(&conn, WatchStatsRange::Years, AppLanguage::En)
                .expect("load years stats");
        assert!(stats_years.chart_buckets.len() >= 3);

        conn.execute("DELETE FROM watch_history", [])
            .expect("clear history");
        let after_clear =
            load_dashboard_stats_on_conn(&conn, WatchStatsRange::Days7, AppLanguage::De)
                .expect("reload stats");
        assert!(after_clear.recent_history.is_empty());
        // Daily lifetime stats remain preserved even when watch history list is cleared
        assert_eq!(after_clear.total_watch_seconds, 300);

        drop(conn);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn enforces_dashboard_history_limit_of_15() {
        let dir = temp_test_dir("limit15");
        let mut conn = open_db_in_dir(&dir).expect("open db");
        for i in 0..20 {
            record_watch_activity_on_conn(
                &mut conn,
                &WatchActivityUpdate {
                    playlist_id: Some("pl-1".to_string()),
                    playlist_name: "Mix".to_string(),
                    video_id: format!("vid{:08}", i),
                    title: format!("Video {}", i),
                    channel: "TestChannel".to_string(),
                    delta_seconds: 60,
                    started: true,
                    completed: false,
                },
            )
            .expect("insert history");
        }
        let stats = load_dashboard_stats_on_conn(&conn, WatchStatsRange::Days7, AppLanguage::De)
            .expect("load stats");
        assert_eq!(stats.recent_history.len(), 15);
        assert_eq!(stats.total_watch_seconds, 20 * 60);

        drop(conn);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn sanitizes_thumbnail_keys_without_allocating_for_clean_ids() {
        let clean = safe_thumbnail_key("dQw4w9WgXcQ");
        assert!(matches!(clean, Cow::Borrowed("dQw4w9WgXcQ")));

        let traversal = safe_thumbnail_key("../../etc/passwd?foo=1");
        assert!(matches!(traversal, Cow::Owned(_)));
        assert!(!traversal.contains('/'));
        assert!(!traversal.contains('.'));
        assert!(!traversal.contains('?'));
        assert_eq!(traversal.as_ref(), "etcpasswdfoo1");
    }
}
