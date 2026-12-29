use crate::models::LibraryData;
use anyhow::{Context, Result};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, OnceLock, RwLock};
use std::thread;
use std::time::{Duration, Instant};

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

// --- Async Debounced Coalescing Library Saver ---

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
    write_lock: Mutex<()>,
}

fn library_saver() -> &'static Arc<LibrarySaver> {
    static SAVER: OnceLock<Arc<LibrarySaver>> = OnceLock::new();
    SAVER.get_or_init(|| {
        let saver = Arc::new(LibrarySaver {
            pending: Mutex::new(None),
            notify: Condvar::new(),
            write_lock: Mutex::new(()),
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
                        let _write_guard = worker_saver.write_lock.lock();
                        let _ = write_library_to_disk(&data);
                    }
                }
            });
        saver
    })
}

fn write_library_to_dir(dir: &Path, data: &LibraryData) -> Result<()> {
    fs::create_dir_all(dir).context("Konnte App-Datenverzeichnis nicht erstellen")?;

    let target = dir.join("library.json");
    let backup = dir.join("library.json.bak");
    let temp = dir.join("library.json.tmp");

    let json = serde_json::to_string_pretty(data).context("Serialisierung fehlgeschlagen")?;
    fs::write(&temp, json).context("Schreiben der temporären Bibliotheksdatei fehlgeschlagen")?;

    // Preserve the previous known-good library.json as library.json.bak before replacing it
    if target.exists() {
        let _ = fs::copy(&target, &backup);
    }

    fs::rename(&temp, &target).or_else(|_| {
        let copy_res = fs::copy(&temp, &target);
        let _ = fs::remove_file(&temp);
        copy_res.map(|_| ())
    })?;
    Ok(())
}

fn write_library_to_disk(data: &LibraryData) -> Result<()> {
    write_library_to_dir(&app_data_dir(), data)
}

fn load_library_from_dir(dir: &Path) -> LibraryData {
    let path = dir.join("library.json");
    let backup = dir.join("library.json.bak");

    if path.exists() {
        if let Ok(raw) = fs::read_to_string(&path)
            && let Ok(parsed) = serde_json::from_str::<LibraryData>(&raw)
        {
            return parsed;
        }
        // Preserve corrupted file instead of silently overwriting it on next save
        let corrupt = dir.join("library.corrupt.json");
        let _ = fs::copy(&path, &corrupt);
    }

    // Automatic recovery from last known-good backup
    if backup.exists()
        && let Ok(raw) = fs::read_to_string(&backup)
        && let Ok(parsed) = serde_json::from_str::<LibraryData>(&raw)
    {
        return parsed;
    }

    LibraryData::default()
}

pub fn load_library() -> LibraryData {
    load_library_from_dir(&app_data_dir())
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

/// Synchronously flushes `data` to disk when `force` is true or a debounced async write is still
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
    let _write_guard = saver.write_lock.lock();
    write_library_to_disk(data)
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
                let ext = path.extension().and_then(|e| e.to_str());
                if matches!(ext, Some("webp" | "jpg" | "png"))
                    && let Ok(meta) = entry.metadata()
                    && meta.len() > 256
                    && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
                {
                    let key = stem.to_string();
                    // Prefer .webp if both .webp and .jpg exist for the same video
                    let replace = match map.get(&key) {
                        None => true,
                        Some(_) => ext == Some("webp"),
                    };
                    if replace {
                        map.insert(key, path);
                    }
                }
            }
        }
        RwLock::new(map)
    })
}

/// Pure O(1) in-memory lookup with zero filesystem syscalls and zero key allocations on valid IDs.
pub fn cached_thumbnail_if_exists(video_id: &str) -> Option<PathBuf> {
    let key = safe_thumbnail_key(video_id);
    if key.is_empty() {
        return None;
    }
    thumbnail_index()
        .read()
        .ok()
        .and_then(|map| map.get(key.as_ref()).cloned())
}

/// Registers a freshly downloaded valid thumbnail in the in-memory index.
pub fn register_cached_thumbnail(video_id: &str, path: PathBuf) {
    let key = safe_thumbnail_key(video_id);
    if key.is_empty() {
        return;
    }
    if let Ok(mut map) = thumbnail_index().write() {
        map.insert(key.into_owned(), path);
    }
}

/// Removes a corrupted/deleted thumbnail entry from the in-memory index.
pub fn invalidate_cached_thumbnail(video_id: &str) {
    let key = safe_thumbnail_key(video_id);
    if key.is_empty() {
        return;
    }
    if let Ok(mut map) = thumbnail_index().write() {
        map.remove(key.as_ref());
    }
}

/// Deletes cached thumbnails (`.webp`, `.jpg`, `.png`) on disk and from the in-memory index
/// whose video IDs are no longer referenced by any playlist in `active_video_ids`.
pub fn prune_orphaned_thumbnails(active_video_ids: &HashSet<String>) -> usize {
    let active_keys: HashSet<Cow<'_, str>> = active_video_ids
        .iter()
        .map(|id| safe_thumbnail_key(id))
        .filter(|k| !k.is_empty())
        .collect();

    let dir = thumbnail_cache_dir();
    let Ok(entries) = fs::read_dir(&dir) else {
        return 0;
    };

    let mut removed_keys = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !matches!(
            path.extension().and_then(|e| e.to_str()),
            Some("webp" | "jpg" | "png")
        ) {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if !active_keys.contains(stem) && fs::remove_file(&path).is_ok() {
            removed_keys.push(stem.to_string());
        }
    }

    let removed_count = removed_keys.len();
    if !removed_keys.is_empty()
        && let Ok(mut map) = thumbnail_index().write()
    {
        for key in removed_keys {
            map.remove(&key);
        }
    }

    removed_count
}

/// Cleans up any leftover `VYTP-WebView2-*` temp folders in `%TEMP%` from previous runs.
pub fn cleanup_stale_webview_dirs() {
    let current_name = format!("VYTP-WebView2-{}", std::process::id());
    if let Ok(entries) = fs::read_dir(std::env::temp_dir()) {
        for entry in entries.flatten() {
            let path = entry.path();
            if let Some(name) = path.file_name().and_then(|n| n.to_str())
                && name.starts_with("VYTP-WebView2-")
                && name != current_name
            {
                let _ = fs::remove_dir_all(&path);
            }
        }
    }
}

/// Detects the real image format from magic bytes (`webp`, `jpg`, or `png`).
pub fn detect_image_extension(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() < 256 {
        return None;
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some("webp");
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some("jpg");
    }
    if bytes.starts_with(&[0x89, 0x50, 0x4E, 0x47]) {
        return Some("png");
    }
    None
}

pub fn is_valid_image_bytes(bytes: &[u8]) -> bool {
    detect_image_extension(bytes).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn recovers_from_backup_and_preserves_corrupt_library() {
        let dir = std::env::temp_dir().join(format!(
            "vytp-storage-test-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        let _ = fs::remove_dir_all(&dir);

        let mut v1 = LibraryData::default();
        v1.volume = 72;
        write_library_to_dir(&dir, &v1).expect("first write");

        let mut v2 = LibraryData::default();
        v2.volume = 88;
        write_library_to_dir(&dir, &v2).expect("second write creates .bak");
        assert!(dir.join("library.json.bak").exists());
        assert_eq!(load_library_from_dir(&dir).volume, 88);

        // Corrupt primary library.json -> should recover v1 from .bak and preserve .corrupt.json
        fs::write(dir.join("library.json"), "{ invalid json").expect("corrupt write");
        let recovered = load_library_from_dir(&dir);
        assert_eq!(recovered.volume, 72);
        assert!(dir.join("library.corrupt.json").exists());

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
