use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum AppLanguage {
    #[default]
    De,
    En,
}

impl AppLanguage {
    pub const ALL: [Self; 2] = [Self::De, Self::En];

    pub fn display_name(self) -> &'static str {
        match self {
            Self::De => "Deutsch (German)",
            Self::En => "English",
        }
    }

    pub fn js_code(self) -> &'static str {
        match self {
            Self::De => "de",
            Self::En => "en",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum ThemeMode {
    #[default]
    Default,
    Light,
    Slate,
}

impl ThemeMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::Light => "Light",
            Self::Slate => "Slate",
        }
    }

    pub fn js_code(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Light => "light",
            Self::Slate => "slate",
        }
    }

    pub fn from_str_lossy(raw: &str) -> Self {
        match raw {
            "Light" => Self::Light,
            "Slate" => Self::Slate,
            _ => Self::Default,
        }
    }
}

/// Checks whether a YouTube duration label represents a live broadcast.
#[inline]
fn is_live_duration_label(duration: &str) -> bool {
    let trimmed = duration.trim();
    trimmed.eq_ignore_ascii_case("live") || trimmed.eq_ignore_ascii_case("live-stream")
}

/// A single video entry inside a playlist, tracking playback resume position and watched state.
/// Live streams never accumulate watched state or resume timestamps.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct VideoItem {
    pub id: String,
    pub video_id: String,
    pub title: String,
    pub channel: String,
    pub duration: String,
    pub duration_seconds: Option<u64>,
    pub watched: bool,
    #[serde(default)]
    pub resume_position_seconds: f64,
    #[serde(default)]
    pub is_live: bool,
}

impl VideoItem {
    pub fn new(
        video_id: impl Into<String>,
        title: impl Into<String>,
        channel: impl Into<String>,
        duration: impl Into<String>,
        duration_seconds: Option<u64>,
    ) -> Self {
        let video_id = video_id.into();
        let duration_str = duration.into();
        let is_live = is_live_duration_label(&duration_str);
        Self {
            id: Uuid::new_v4().to_string(),
            video_id,
            title: title.into(),
            channel: channel.into(),
            duration: if is_live {
                "LIVE".to_string()
            } else {
                duration_str
            },
            duration_seconds: if is_live { None } else { duration_seconds },
            watched: false,
            resume_position_seconds: 0.0,
            is_live,
        }
    }

    #[inline]
    pub fn is_live_stream(&self) -> bool {
        self.is_live || is_live_duration_label(&self.duration)
    }

    /// Promotes a video to live-stream mode and clears any non-applicable progress fields.
    pub fn mark_live(&mut self) {
        self.is_live = true;
        self.duration = "LIVE".to_string();
        self.duration_seconds = None;
        self.watched = false;
        self.resume_position_seconds = 0.0;
    }

    /// Returns a meaningful resume timestamp in seconds, or `0.0` if the video is live,
    /// near the very beginning (< 2s), or already within 5 seconds of the end.
    pub fn effective_resume_seconds(&self) -> f64 {
        if self.is_live_stream() {
            return 0.0;
        }
        let pos = self.resume_position_seconds;
        if pos < 2.0 || !pos.is_finite() {
            return 0.0;
        }
        if let Some(dur) = self.duration_seconds
            && dur > 10
            && pos >= (dur as f64 - 5.0)
        {
            return 0.0;
        }
        pos
    }

    pub fn resume_progress_ratio(&self) -> Option<f32> {
        let pos = self.effective_resume_seconds();
        if pos <= 0.0 {
            return None;
        }
        let dur = self.duration_seconds? as f64;
        if dur <= 0.0 {
            return None;
        }
        Some((pos / dur).clamp(0.02, 1.0) as f32)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum PlaylistSource {
    Custom,
    YouTube {
        playlist_id: String,
        source_url: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PlaylistFolder {
    pub id: String,
    pub name: String,
}

impl PlaylistFolder {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            name: name.into(),
        }
    }
}

/// Single-pass aggregated metrics for a `Playlist`, avoiding repeated O(N) scans per render frame.
#[derive(Debug, Clone, Copy)]
pub struct PlaylistStats {
    pub total: usize,
    pub trackable: usize,
    pub watched: usize,
    pub has_live: bool,
    pub is_live_only: bool,
    pub has_resettable: bool,
    pub total_duration_secs: u64,
    pub resume_index: usize,
    pub has_resumable: bool,
}

impl PlaylistStats {
    pub fn all_watched(&self) -> bool {
        self.trackable > 0 && self.watched == self.trackable
    }

    pub fn progress_ratio(&self) -> f32 {
        if self.trackable == 0 {
            0.0
        } else {
            self.watched as f32 / self.trackable as f32
        }
    }

    pub fn duration_label_in(&self, lang: AppLanguage) -> Option<String> {
        if self.has_live || self.total_duration_secs == 0 {
            return None;
        }
        Some(format_duration_hours_minutes_in(
            self.total_duration_secs,
            lang,
        ))
    }

    #[cfg(test)]
    pub fn duration_label(&self) -> Option<String> {
        self.duration_label_in(AppLanguage::De)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Playlist {
    pub id: String,
    pub name: String,
    pub description: String,
    pub source: PlaylistSource,
    pub videos: Vec<VideoItem>,
    pub last_played_index: Option<usize>,
    #[serde(default)]
    pub cover_url: Option<String>,
    #[serde(default)]
    pub folder_id: Option<String>,
}

impl Playlist {
    pub fn new_custom(name: impl Into<String>, description: impl Into<String>) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            name: name.into(),
            description: description.into(),
            source: PlaylistSource::Custom,
            videos: Vec::new(),
            last_played_index: None,
            cover_url: None,
            folder_id: None,
        }
    }

    pub fn new_youtube(
        name: impl Into<String>,
        description: impl Into<String>,
        playlist_id: impl Into<String>,
        source_url: impl Into<String>,
        videos: Vec<VideoItem>,
    ) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            name: name.into(),
            description: description.into(),
            source: PlaylistSource::YouTube {
                playlist_id: playlist_id.into(),
                source_url: source_url.into(),
            },
            videos,
            last_played_index: None,
            cover_url: None,
            folder_id: None,
        }
    }

    pub fn cover_cache_key(&self) -> String {
        format!("plcover_{}", self.id)
    }

    pub fn is_youtube_imported(&self) -> bool {
        matches!(self.source, PlaylistSource::YouTube { .. })
    }

    pub fn total_count(&self) -> usize {
        self.videos.len()
    }

    /// Computes all playlist progress, duration, live, reset, and resume metrics in ONE O(N) pass.
    pub fn stats(&self) -> PlaylistStats {
        let total = self.videos.len();
        let mut trackable = 0usize;
        let mut watched = 0usize;
        let mut has_live = false;
        let mut has_resettable = false;
        let mut total_duration_secs = 0u64;
        let mut first_unwatched: Option<usize> = None;
        let mut first_resumable_unwatched: Option<usize> = None;

        for (idx, v) in self.videos.iter().enumerate() {
            if v.is_live_stream() {
                has_live = true;
                continue;
            }
            trackable += 1;
            let has_resume_ts = v.effective_resume_seconds() >= 2.0;
            if v.watched {
                watched += 1;
                has_resettable = true;
            } else {
                if first_unwatched.is_none() {
                    first_unwatched = Some(idx);
                }
                if has_resume_ts {
                    has_resettable = true;
                    if first_resumable_unwatched.is_none() {
                        first_resumable_unwatched = Some(idx);
                    }
                }
            }
            if !has_live
                && let Some(dur) = v.duration_seconds
            {
                total_duration_secs = total_duration_secs.saturating_add(dur);
            }
        }

        let is_live_only = total > 0 && trackable == 0;
        let resume_index = if is_live_only {
            self.last_played_index
                .filter(|&idx| idx < total)
                .unwrap_or(0)
        } else if let Some(idx) = self.last_played_index
            && let Some(v) = self.videos.get(idx)
            && !v.is_live_stream()
            && (!v.watched || v.effective_resume_seconds() >= 2.0)
        {
            idx
        } else if let Some(idx) = first_resumable_unwatched {
            idx
        } else {
            first_unwatched
                .or_else(|| {
                    self.last_played_index.filter(|&idx| {
                        self.videos
                            .get(idx)
                            .map(|v| !v.is_live_stream())
                            .unwrap_or(false)
                    })
                })
                .unwrap_or(0)
        };

        let all_watched = trackable > 0 && watched == trackable;
        let has_resumable = if trackable == 0 || all_watched {
            false
        } else if let Some(v) = self.videos.get(resume_index) {
            !v.is_live_stream() && (watched > 0 || v.effective_resume_seconds() >= 2.0)
        } else {
            false
        };

        PlaylistStats {
            total,
            trackable,
            watched,
            has_live,
            is_live_only,
            has_resettable,
            total_duration_secs: if has_live { 0 } else { total_duration_secs },
            resume_index,
            has_resumable,
        }
    }

    pub fn resume_video_index(&self) -> usize {
        self.stats().resume_index
    }

    #[cfg(test)]
    pub fn watched_count(&self) -> usize {
        self.stats().watched
    }

    #[cfg(test)]
    pub fn first_unwatched_index(&self) -> Option<usize> {
        self.videos
            .iter()
            .position(|v| !v.is_live_stream() && !v.watched)
    }

    #[cfg(test)]
    pub fn total_duration_label(&self) -> Option<String> {
        self.stats().duration_label()
    }

    /// Resets the watched status and saved playback timestamps for all videos in this playlist.
    /// Returns the number of regular (non-live) videos whose watched/resume progress was cleared.
    pub fn reset_watched(&mut self) -> usize {
        let mut cleared = 0;
        for video in &mut self.videos {
            let had_progress =
                !video.is_live_stream() && (video.watched || video.effective_resume_seconds() >= 2.0);
            if video.watched || video.resume_position_seconds > 0.0 {
                if had_progress {
                    cleared += 1;
                }
                video.watched = false;
                video.resume_position_seconds = 0.0;
            }
        }
        self.last_played_index = None;
        cleared
    }

    /// Merge newly fetched videos from a YouTube playlist sync while preserving watched state & timestamps.
    /// Borrows `video_id` keys directly from `self.videos` to avoid cloning every ID during sync.
    pub fn merge_synced_videos(&mut self, incoming: Vec<VideoItem>) {
        use std::collections::HashMap;
        let merged = {
            let state_by_vid: HashMap<&str, (bool, f64, bool)> = self
                .videos
                .iter()
                .map(|v| {
                    (
                        v.video_id.as_str(),
                        (v.watched, v.resume_position_seconds, v.is_live_stream()),
                    )
                })
                .collect();

            incoming
                .into_iter()
                .map(|mut item| {
                    if let Some(&(was_watched, saved_pos, was_live)) =
                        state_by_vid.get(item.video_id.as_str())
                    {
                        if item.is_live_stream() || (was_live && item.duration_seconds.is_none()) {
                            item.mark_live();
                        } else {
                            item.watched = was_watched;
                            item.resume_position_seconds = saved_pos;
                        }
                    } else if item.is_live_stream() {
                        item.mark_live();
                    }
                    item
                })
                .collect()
        };

        self.videos = merged;
        if let Some(idx) = self.last_played_index
            && idx >= self.videos.len()
        {
            self.last_played_index = self.videos.len().checked_sub(1);
        }
    }

    /// Moves the video with `from_id` directly before or after `to_id`, keeping `last_played_index` synced.
    pub fn reorder_video_relative(
        &mut self,
        from_id: &str,
        to_id: &str,
        side: PlaylistDropSide,
    ) -> bool {
        let last_played_vid_id = self
            .last_played_index
            .and_then(|idx| self.videos.get(idx))
            .map(|v| v.id.clone());

        let moved = reorder_by_id_relative(&mut self.videos, |v| &v.id, from_id, to_id, side);
        if moved && let Some(last_id) = last_played_vid_id {
            self.last_played_index = self.videos.iter().position(|v| v.id == last_id);
        }
        moved
    }
}

/// Generic, panic-free relative drag-and-drop reorder helper shared by playlists, folders, and videos.
fn reorder_by_id_relative<T>(
    items: &mut Vec<T>,
    id_of: impl Fn(&T) -> &str,
    from_id: &str,
    to_id: &str,
    side: PlaylistDropSide,
) -> bool {
    if from_id == to_id {
        return false;
    }
    let Some(from_idx) = items.iter().position(|item| id_of(item) == from_id) else {
        return false;
    };
    if !items.iter().any(|item| id_of(item) == to_id) {
        return false;
    }
    let item = items.remove(from_idx);
    let Some(target_idx) = items.iter().position(|entry| id_of(entry) == to_id) else {
        items.insert(from_idx, item);
        return false;
    };
    let insert_idx = match side {
        PlaylistDropSide::Before => target_idx,
        PlaylistDropSide::After => target_idx + 1,
    };
    items.insert(insert_idx, item);
    insert_idx != from_idx
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaylistDropSide {
    Before,
    After,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum PlaylistSortMode {
    #[default]
    Manual,
    NameAsc,
    NameDesc,
    ProgressDesc,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum SavedWindowMode {
    #[default]
    Windowed,
    Maximized,
    Fullscreen,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SavedWindowState {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    #[serde(default)]
    pub mode: SavedWindowMode,
}

impl SavedWindowState {
    pub fn is_valid(&self) -> bool {
        self.x.is_finite()
            && self.y.is_finite()
            && self.width.is_finite()
            && self.height.is_finite()
            && self.width >= 200.0
            && self.height >= 150.0
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LibraryData {
    pub playlists: Vec<Playlist>,
    #[serde(default)]
    pub folders: Vec<PlaylistFolder>,
    #[serde(default = "default_true")]
    pub sidebar_open: bool,
    #[serde(default = "default_true")]
    pub autoplay_next: bool,
    #[serde(default)]
    pub loop_playlist: bool,
    #[serde(default = "default_true")]
    pub auto_mark_watched: bool,
    #[serde(default = "default_true")]
    pub drawer_open: bool,
    #[serde(default)]
    pub selected_playlist_id: Option<String>,
    #[serde(default)]
    pub window_state: Option<SavedWindowState>,
    #[serde(default = "default_volume")]
    pub volume: u8,
    #[serde(default)]
    pub muted: bool,
    #[serde(default)]
    pub playlist_sort_mode: PlaylistSortMode,
    #[serde(default = "default_preferred_quality")]
    pub preferred_quality: String,
    #[serde(default)]
    pub language: AppLanguage,
    #[serde(default)]
    pub theme: ThemeMode,
    #[serde(default)]
    pub user_name: String,
}

impl LibraryData {
    /// Returns playlist indices ordered according to the active `playlist_sort_mode`.
    pub fn ordered_playlist_indices(&self) -> Vec<usize> {
        let mut indices: Vec<usize> = (0..self.playlists.len()).collect();
        match self.playlist_sort_mode {
            PlaylistSortMode::Manual => {}
            PlaylistSortMode::NameAsc => {
                indices.sort_by_cached_key(|&i| self.playlists[i].name.to_lowercase());
            }
            PlaylistSortMode::NameDesc => {
                indices.sort_by_cached_key(|&i| self.playlists[i].name.to_lowercase());
                indices.reverse();
            }
            PlaylistSortMode::ProgressDesc => {
                // Precompute progress stats once per playlist in O(P * V) instead of per comparison
                let keys: Vec<(f32, usize)> = self
                    .playlists
                    .iter()
                    .map(|p| {
                        let s = p.stats();
                        (s.progress_ratio(), s.watched)
                    })
                    .collect();
                indices.sort_by(|&a, &b| {
                    keys[b]
                        .0
                        .total_cmp(&keys[a].0)
                        .then_with(|| keys[b].1.cmp(&keys[a].1))
                });
            }
        }
        indices
    }

    /// Moves the playlist with `from_id` either directly before or after `to_id` in manual order.
    pub fn reorder_playlist_relative(
        &mut self,
        from_id: &str,
        to_id: &str,
        side: PlaylistDropSide,
    ) -> bool {
        reorder_by_id_relative(&mut self.playlists, |p| &p.id, from_id, to_id, side)
    }

    /// Moves the folder with `from_id` directly before or after `to_id`.
    pub fn reorder_folder_relative(
        &mut self,
        from_id: &str,
        to_id: &str,
        side: PlaylistDropSide,
    ) -> bool {
        reorder_by_id_relative(&mut self.folders, |f| &f.id, from_id, to_id, side)
    }

    pub fn playlist_count_in_folder(&self, folder_id: &str) -> usize {
        self.playlists
            .iter()
            .filter(|p| p.folder_id.as_deref() == Some(folder_id))
            .count()
    }

    pub fn folder_exists(&self, folder_id: &str) -> bool {
        self.folders.iter().any(|f| f.id == folder_id)
    }

    pub fn assign_playlist_folder(&mut self, playlist_id: &str, folder_id: Option<String>) -> bool {
        let validated = folder_id.filter(|fid| self.folder_exists(fid));
        let Some(pl) = self.playlists.iter_mut().find(|p| p.id == playlist_id) else {
            return false;
        };
        if pl.folder_id == validated {
            return false;
        }
        pl.folder_id = validated;
        true
    }

    /// Removes a folder and unassigns its playlists so they remain safely in "Alle Playlisten".
    pub fn delete_folder(&mut self, folder_id: &str) -> usize {
        self.folders.retain(|f| f.id != folder_id);
        let mut unassigned = 0;
        for pl in &mut self.playlists {
            if pl.folder_id.as_deref() == Some(folder_id) {
                pl.folder_id = None;
                unassigned += 1;
            }
        }
        unassigned
    }
}

fn default_true() -> bool {
    true
}

fn default_volume() -> u8 {
    100
}

fn default_preferred_quality() -> String {
    "hd1080".to_string()
}

impl Default for LibraryData {
    fn default() -> Self {
        Self {
            playlists: Vec::new(),
            folders: Vec::new(),
            sidebar_open: true,
            autoplay_next: true,
            loop_playlist: false,
            auto_mark_watched: true,
            drawer_open: true,
            selected_playlist_id: None,
            window_state: None,
            volume: 100,
            muted: false,
            playlist_sort_mode: PlaylistSortMode::Manual,
            preferred_quality: default_preferred_quality(),
            language: AppLanguage::De,
            theme: ThemeMode::Default,
            user_name: String::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WatchStatsRange {
    #[default]
    Days7,
    Days30,
    Months12,
    Years,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchHistoryEntry {
    pub id: i64,
    pub playlist_id: Option<String>,
    pub playlist_name: String,
    pub video_id: String,
    pub title: String,
    pub channel: String,
    pub formatted_time: String,
    pub watch_seconds: u64,
    pub completed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchChartBucket {
    pub label: String,
    pub full_label: String,
    pub watch_seconds: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TopChannelStat {
    pub channel: String,
    pub watch_seconds: u64,
    pub video_count: u64,
}

#[derive(Debug, Clone, Default)]
pub struct DashboardStats {
    pub total_watch_seconds: u64,
    pub today_watch_seconds: u64,
    pub week_watch_seconds: u64,
    pub month_watch_seconds: u64,
    pub total_videos_completed: u64,
    pub active_days: u64,
    pub current_streak_days: u64,
    pub local_hour: u32,
    pub chart_buckets: Vec<WatchChartBucket>,
    pub top_channels: Vec<TopChannelStat>,
    pub recent_history: Vec<WatchHistoryEntry>,
}

pub fn channel_avatar_cache_key(channel: &str) -> String {
    let trimmed = channel.trim().to_lowercase();
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in trimmed.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("avatar_{:016x}", hash)
}

pub fn format_duration(total_seconds: u64) -> String {
    let hours = total_seconds / 3600;
    let minutes = (total_seconds % 3600) / 60;
    let seconds = total_seconds % 60;
    if hours > 0 {
        format!("{}:{:02}:{:02}", hours, minutes, seconds)
    } else {
        format!("{}:{:02}", minutes, seconds)
    }
}

pub fn format_duration_hours_minutes_in(total_seconds: u64, lang: AppLanguage) -> String {
    let total_minutes = total_seconds / 60;
    let hours = total_minutes / 60;
    let minutes = total_minutes % 60;
    let s = crate::i18n::t(lang);
    if hours > 0 {
        if minutes > 0 {
            format!(
                "{} {} {} {}",
                hours, s.common_unit_hour_short, minutes, s.common_unit_min_short
            )
        } else {
            format!("{} {}", hours, s.common_unit_hour_short)
        }
    } else {
        format!("{} {}", minutes.max(1), s.common_unit_min_short)
    }
}

/// Parses a `MM:SS` or `HH:MM:SS` duration string into total seconds with zero heap allocations.
pub fn parse_duration_seconds(label: &str) -> Option<u64> {
    let mut parts = label.trim().split(':');
    let first = parts.next()?.parse::<u64>().ok()?;
    let second = parts.next()?.parse::<u64>().ok()?;
    match (parts.next(), parts.next()) {
        (None, _) => Some(first.saturating_mul(60).saturating_add(second)),
        (Some(third), None) => {
            let secs = third.parse::<u64>().ok()?;
            Some(
                first
                    .saturating_mul(3600)
                    .saturating_add(second.saturating_mul(60))
                    .saturating_add(secs),
            )
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playlist_progress_and_sync_preserve_watched() {
        let mut v1 = VideoItem::new("vid00000001", "Erstes Video", "Kanal A", "10:00", Some(600));
        v1.watched = true;
        let v2 = VideoItem::new("vid00000002", "Zweites Video", "Kanal A", "5:30", Some(330));

        let mut pl = Playlist::new_youtube(
            "Test Playlist",
            "",
            "PL1234567890",
            "https://www.youtube.com/playlist?list=PL1234567890",
            vec![v1, v2],
        );

        assert_eq!(pl.total_count(), 2);
        assert_eq!(pl.watched_count(), 1);
        assert_eq!(pl.first_unwatched_index(), Some(1));
        assert_eq!(pl.total_duration_label().as_deref(), Some("15 Min."));

        // Sync with updated list: vid1 stays watched, vid3 is new unwatched
        let incoming = vec![
            VideoItem::new("vid00000001", "Erstes Video (Neu)", "Kanal A", "10:00", Some(600)),
            VideoItem::new("vid00000003", "Drittes Video", "Kanal B", "1:02:03", Some(3723)),
        ];
        pl.merge_synced_videos(incoming);

        assert_eq!(pl.total_count(), 2);
        assert!(pl.videos[0].watched);
        assert!(!pl.videos[1].watched);
        assert_eq!(pl.videos[0].title, "Erstes Video (Neu)");
        assert_eq!(pl.total_duration_label().as_deref(), Some("1 Std. 12 Min."));

        // Test saved resume timestamp preservation across sync & clearing on reset
        let mut v_partial = VideoItem::new("vid00000001", "Erstes Video", "Kanal A", "10:00", Some(600));
        v_partial.resume_position_seconds = 145.0;
        assert_eq!(v_partial.effective_resume_seconds(), 145.0);
        assert!(v_partial.resume_progress_ratio().is_some());

        // Reset watched status for entire playlist
        assert_eq!(pl.reset_watched(), 1);
        assert_eq!(pl.watched_count(), 0);
        assert_eq!(pl.first_unwatched_index(), Some(0));
    }

    #[test]
    fn formats_and_parses_durations() {
        assert_eq!(format_duration(65), "1:05");
        assert_eq!(format_duration(3661), "1:01:01");
        assert_eq!(format_duration_hours_minutes_in(3720, AppLanguage::De), "1 Std. 2 Min.");
        assert_eq!(format_duration_hours_minutes_in(3720, AppLanguage::En), "1 hr 2 min");
        assert_eq!(parse_duration_seconds("12:34"), Some(754));
        assert_eq!(parse_duration_seconds("1:02:03"), Some(3723));
    }

    #[test]
    fn serializes_and_validates_window_state() {
        let data = LibraryData {
            window_state: Some(SavedWindowState {
                x: -1200.0,
                y: 80.0,
                width: 1120.0,
                height: 700.0,
                mode: SavedWindowMode::Windowed,
            }),
            ..LibraryData::default()
        };
        let raw = serde_json::to_string(&data).unwrap();
        let restored: LibraryData = serde_json::from_str(&raw).unwrap();
        let ws = restored.window_state.unwrap();
        assert!(ws.is_valid());
        assert_eq!(ws.x, -1200.0);
        assert_eq!(ws.width, 1120.0);
        assert_eq!(ws.height, 700.0);
        assert_eq!(ws.mode, SavedWindowMode::Windowed);
    }

    #[test]
    fn sorts_and_reorders_playlists() {
        let mut data = LibraryData::default();
        let mut p1 = Playlist::new_custom("Zeta", "");
        p1.videos.push(VideoItem::new("v1000000001", "A", "C", "1:00", Some(60)));
        let mut p2 = Playlist::new_custom("Alpha", "");
        let mut v2 = VideoItem::new("v2000000002", "B", "C", "2:00", Some(120));
        v2.watched = true;
        p2.videos.push(v2);
        p2.videos.push(VideoItem::new("v3000000003", "C", "C", "3:00", Some(180)));

        data.playlists = vec![p1, p2];

        data.playlist_sort_mode = PlaylistSortMode::NameAsc;
        assert_eq!(data.ordered_playlist_indices(), vec![1, 0]);

        data.playlist_sort_mode = PlaylistSortMode::NameDesc;
        assert_eq!(data.ordered_playlist_indices(), vec![0, 1]);

        data.playlist_sort_mode = PlaylistSortMode::ProgressDesc;
        assert_eq!(data.ordered_playlist_indices(), vec![1, 0]);

        data.playlist_sort_mode = PlaylistSortMode::Manual;
        let p3 = Playlist::new_custom("Middle", "");
        data.playlists.push(p3);
        let id_zeta = data.playlists[0].id.clone();
        let id_alpha = data.playlists[1].id.clone();
        let id_middle = data.playlists[2].id.clone();

        // Insert Zeta after Alpha: [Zeta, Alpha, Middle] -> [Alpha, Zeta, Middle]
        assert!(data.reorder_playlist_relative(&id_zeta, &id_alpha, PlaylistDropSide::After));
        assert_eq!(data.playlists[0].name, "Alpha");
        assert_eq!(data.playlists[1].name, "Zeta");
        assert_eq!(data.playlists[2].name, "Middle");

        // Insert Middle before Alpha: [Alpha, Zeta, Middle] -> [Middle, Alpha, Zeta]
        assert!(data.reorder_playlist_relative(&id_middle, &id_alpha, PlaylistDropSide::Before));
        assert_eq!(data.playlists[0].name, "Middle");
        assert_eq!(data.playlists[1].name, "Alpha");
        assert_eq!(data.playlists[2].name, "Zeta");

        // Dropping Middle right before Alpha again is a no-op
        assert!(!data.reorder_playlist_relative(&id_middle, &id_alpha, PlaylistDropSide::Before));
    }

    #[test]
    fn live_videos_never_track_timestamps_or_watched() {
        let mut pl = Playlist::new_custom("Musik Streams", "");
        let mut live = VideoItem::new("jfKfPfyJRdk", "Lofi Girl Radio", "Lofi Girl", "LIVE", None);
        live.resume_position_seconds = 320.0;
        live.watched = true;
        pl.videos.push(live);

        let s0 = pl.stats();
        assert!(pl.videos[0].is_live_stream());
        assert_eq!(pl.videos[0].effective_resume_seconds(), 0.0);
        assert!(pl.videos[0].resume_progress_ratio().is_none());
        assert!(s0.is_live_only);
        assert_eq!(s0.trackable, 0);
        assert_eq!(s0.watched, 0);
        assert!(!s0.all_watched());
        assert!(!s0.has_resumable);
        assert!(!s0.has_resettable);
        assert!(s0.duration_label().is_none());

        // Mixed playlist: live video still hides total duration and never triggers resume by itself
        pl.videos.push(VideoItem::new("abc12345678", "Normal Song", "Artist", "3:30", Some(210)));
        let s1 = pl.stats();
        assert!(!s1.is_live_only);
        assert!(s1.has_live);
        assert_eq!(s1.trackable, 1);
        assert!(s1.duration_label().is_none());
        assert!(!s1.has_resumable);
        assert!(!s1.has_resettable);
        assert_eq!(s1.resume_index, 1);

        // Partially watched normal video in a mixed playlist can be reset even when watched_count == 0
        pl.videos[1].resume_position_seconds = 95.0;
        let s2 = pl.stats();
        assert!(s2.has_resumable);
        assert!(s2.has_resettable);
        assert_eq!(pl.reset_watched(), 1);
        assert!(!pl.stats().has_resettable);
        assert_eq!(pl.videos[1].effective_resume_seconds(), 0.0);
        assert!(pl.videos[0].is_live_stream());

        // Fully watched normal video in a mixed playlist can also be reset
        pl.videos[1].watched = true;
        assert!(pl.stats().has_resettable);
        assert_eq!(pl.reset_watched(), 1);
        assert!(!pl.stats().has_resettable);
        assert_eq!(pl.watched_count(), 0);

        // Drag & Drop video reorder keeps last_played_index aligned to the moved video
        let id0 = pl.videos[0].id.clone();
        let id1 = pl.videos[1].id.clone();
        pl.last_played_index = Some(1);
        assert!(pl.reorder_video_relative(&id1, &id0, PlaylistDropSide::Before));
        assert_eq!(pl.videos[0].id, id1);
        assert_eq!(pl.last_played_index, Some(0));
    }

    #[test]
    fn folder_assignment_and_safe_deletion_preserve_playlists() {
        let mut data = LibraryData::default();
        let f1 = PlaylistFolder::new("Gaming");
        let f2 = PlaylistFolder::new("Musik");
        let f1_id = f1.id.clone();
        let f2_id = f2.id.clone();
        data.folders.push(f1);
        data.folders.push(f2);

        let p1 = Playlist::new_custom("Let's Plays", "");
        let p2 = Playlist::new_custom("Lofi Beats", "");
        let p1_id = p1.id.clone();
        let p2_id = p2.id.clone();
        data.playlists.push(p1);
        data.playlists.push(p2);

        assert!(data.assign_playlist_folder(&p1_id, Some(f1_id.clone())));
        assert!(data.assign_playlist_folder(&p2_id, Some(f2_id.clone())));
        assert!(!data.assign_playlist_folder(&p1_id, Some(f1_id.clone()))); // no-op
        assert_eq!(data.playlist_count_in_folder(&f1_id), 1);
        assert_eq!(data.playlist_count_in_folder(&f2_id), 1);

        // Deleting folder unassigns its playlists instead of deleting them
        assert_eq!(data.delete_folder(&f1_id), 1);
        assert_eq!(data.folders.len(), 1);
        assert_eq!(data.playlists.len(), 2);
        assert_eq!(data.playlists[0].folder_id, None);
        assert_eq!(data.playlists[1].folder_id.as_deref(), Some(f2_id.as_str()));

        // Reordering folders via Drag & Drop
        let f3 = PlaylistFolder::new("Tutorials");
        let f4 = PlaylistFolder::new("Podcasts");
        let f3_id = f3.id.clone();
        let f4_id = f4.id.clone();
        data.folders.push(f3);
        data.folders.push(f4);
        // [Musik, Tutorials, Podcasts] -> move Podcasts before Musik
        assert!(data.reorder_folder_relative(&f4_id, &f2_id, PlaylistDropSide::Before));
        assert_eq!(data.folders[0].name, "Podcasts");
        assert_eq!(data.folders[1].name, "Musik");
        assert_eq!(data.folders[2].name, "Tutorials");
        // Move Musik after Tutorials -> [Podcasts, Tutorials, Musik]
        assert!(data.reorder_folder_relative(&f2_id, &f3_id, PlaylistDropSide::After));
        assert_eq!(data.folders[0].name, "Podcasts");
        assert_eq!(data.folders[1].name, "Tutorials");
        assert_eq!(data.folders[2].name, "Musik");

        // Edge cases: self-drop and unknown IDs are safe no-ops
        assert!(!data.reorder_folder_relative(&f2_id, &f2_id, PlaylistDropSide::Before));
        assert!(!data.reorder_folder_relative("missing-id", &f2_id, PlaylistDropSide::Before));
        assert!(!data.reorder_folder_relative(&f2_id, "missing-id", PlaylistDropSide::After));
    }

    #[test]
    fn language_defaults_to_german_and_roundtrips_via_serde() {
        let default_lib = LibraryData::default();
        assert_eq!(default_lib.language, AppLanguage::De);

        let en_lib = LibraryData {
            language: AppLanguage::En,
            ..LibraryData::default()
        };
        let raw = serde_json::to_string(&en_lib).expect("serialize");
        let restored: LibraryData = serde_json::from_str(&raw).expect("deserialize");
        assert_eq!(restored.language, AppLanguage::En);

        // Legacy library.json without `language` field safely defaults to German
        let legacy: LibraryData =
            serde_json::from_str(r#"{"playlists":[]}"#).expect("legacy deserialize");
        assert_eq!(legacy.language, AppLanguage::De);
    }
}

