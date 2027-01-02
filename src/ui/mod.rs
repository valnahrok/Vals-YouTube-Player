pub mod dashboard_view;
pub mod image_cache;
pub mod modals;
pub mod player_view;
pub mod playlist_view;
pub mod sidebar;
pub mod text_input;

use crate::assets::{APP_ICON_ASSET, icon};
use crate::i18n::{
    fmt1, t, update_available_label, update_failed_label, update_ready_size_label,
};
use crate::models::{
    AppLanguage, DashboardStats, LibraryData, Playlist, PlaylistDropSide, PlaylistFolder,
    PlaylistSortMode, PlaylistSource, SavedWindowMode, SavedWindowState, ThemeMode,
    WatchStatsRange, channel_avatar_cache_key,
};
use crate::player_bridge::{EmbeddedPlayer, FullscreenMetaUpdate, IpcEventQueue, PlayerIpcEvent};
use crate::storage::{
    WatchActivityUpdate, cached_thumbnail_if_exists, cleanup_stale_webview_dirs,
    clear_watch_history, delete_watch_history_entry, flush_library, load_dashboard_stats,
    prune_orphaned_thumbnails, record_watch_activity, save_library_async,
};
use crate::theme::Theme;
use crate::ui::dashboard_view::render_dashboard_view;
use crate::ui::image_cache::LruImageCache;
use crate::ui::modals::render_modal_overlay;
use crate::ui::player_view::render_player_view;
use crate::ui::playlist_view::{render_playlist_detail_view, render_playlists_grid_view};
use crate::ui::text_input::{TextInput, TextInputEvent};
use crate::updater::{
    CURRENT_VERSION, UpdateReleaseInfo, check_for_update, cleanup_stale_update_dirs,
    download_and_verify_installer, format_bytes_mb, launch_silent_installer, release_notes_preview,
};
use crate::youtube::{
    ensure_channel_avatar_cached, ensure_thumbnail_cached, ensure_url_image_cached,
    fetch_single_video, fetch_youtube_playlist, is_trusted_youtube_avatar_url,
};
use gpui::{
    Bounds, Context, DispatchPhase, Entity, FocusHandle, FontWeight, InteractiveElement,
    IntoElement, KeyDownEvent, MouseButton, MouseMoveEvent, MouseUpEvent, ObjectFit, ParentElement,
    Pixels, Render, ScrollHandle, ScrollStrategy, StatefulInteractiveElement, Styled, Subscription,
    UniformListScrollHandle, Window, WindowBounds, WindowControlArea, canvas, div, img,
    prelude::*, px,
};
use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::{Duration, Instant};

const IDLE_PAUSE_RETURN_SECS: u64 = 10 * 60;
const TOAST_SLIDE_IN_MS: f32 = 300.0;
const TOAST_SLIDE_OUT_MS: f32 = 240.0;
const PLAY_PAUSE_MORPH_MS: f32 = 220.0;
const SIDEBAR_ANIM_MS: f32 = 220.0;
const BACK_BTN_ANIM_MS: f32 = 200.0;

/// Smooth frame-synchronized scalar tween (cubic ease-out or cubic ease-in-out).
/// Automatically requests the next animation frame from GPUI only while actively animating,
/// costing 0 CPU wakeups once settled.
#[derive(Debug, Clone, Copy)]
struct TweenAnim {
    value: f32,
    from: f32,
    target: f32,
    started: Option<Instant>,
}

impl TweenAnim {
    fn new(initial: f32) -> Self {
        Self {
            value: initial,
            from: initial,
            target: initial,
            started: None,
        }
    }

    fn set_target(&mut self, target: f32) {
        if (self.target - target).abs() > 0.001 {
            self.from = self.value;
            self.target = target;
            self.started = Some(Instant::now());
        }
    }

    fn snap(&mut self, value: f32) {
        self.value = value;
        self.from = value;
        self.target = value;
        self.started = None;
    }

    fn step(&mut self, window: &Window, duration_ms: f32, ease_in_out: bool, active: bool) {
        let Some(started) = self.started else {
            return;
        };
        if !active {
            self.value = self.target;
            self.started = None;
            return;
        }
        let raw = (Instant::now()
            .saturating_duration_since(started)
            .as_secs_f32()
            * 1000.0
            / duration_ms)
            .clamp(0.0, 1.0);
        let eased = if ease_in_out {
            if raw < 0.5 {
                4.0 * raw * raw * raw
            } else {
                1.0 - (-2.0 * raw + 2.0).powi(3) / 2.0
            }
        } else {
            1.0 - (1.0 - raw).powi(3)
        };
        self.value = self.from + (self.target - self.from) * eased;
        if raw >= 1.0 {
            self.value = self.target;
            self.started = None;
        } else {
            window.request_animation_frame();
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ToastPhase {
    SlidingIn,
    Holding,
    SlidingOut,
}

#[derive(Debug, Clone)]
struct StatusToastState {
    message: String,
    is_error: bool,
    phase: ToastPhase,
    phase_started: Instant,
    slide_out_from: f32,
}

impl StatusToastState {
    fn current_progress(&self, now: Instant) -> f32 {
        match self.phase {
            ToastPhase::SlidingIn => {
                let t = (now.saturating_duration_since(self.phase_started).as_secs_f32() * 1000.0
                    / TOAST_SLIDE_IN_MS)
                    .clamp(0.0, 1.0);
                // Smooth cubic ease-out
                1.0 - (1.0 - t).powi(3)
            }
            ToastPhase::Holding => 1.0,
            ToastPhase::SlidingOut => {
                let t = (now.saturating_duration_since(self.phase_started).as_secs_f32() * 1000.0
                    / TOAST_SLIDE_OUT_MS)
                    .clamp(0.0, 1.0);
                // Smooth cubic ease-in-out fade/slide back out
                let eased = if t < 0.5 {
                    4.0 * t * t * t
                } else {
                    1.0 - (-2.0 * t + 2.0).powi(3) * 0.5
                };
                self.slide_out_from * (1.0 - eased)
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Dashboard,
    Playlists,
    PlaylistDetail,
    Player,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoFilter {
    All,
    Unwatched,
    Watched,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaylistSourceFilter {
    All,
    YouTube,
    Custom,
    NoFolder,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollbarTarget {
    Playlists,
    Detail,
}

#[derive(Debug, Clone, Copy)]
pub struct ScrollbarDragState {
    pub target: ScrollbarTarget,
    pub grab_offset_y: f32,
}

#[derive(Debug, Clone)]
pub struct PlaybackSession {
    pub playlist_id: String,
    pub video_index: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppTooltipTarget {
    AppFullscreen,
    Options,
    Reload,
    Autoplay,
    Loop,
    CardEdit,
    CardFolder,
    CardResetWatched,
    CardDelete,
    SidebarRail,
}

pub struct CustomTooltipHover {
    pub target: AppTooltipTarget,
    pub bounds: Option<Bounds<Pixels>>,
    pub title: String,
    pub subtitle: String,
    pub delay_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptionsTab {
    General,
    Update,
    Info,
}

#[derive(Debug, Clone)]
pub struct OptionsDraft {
    pub active_tab: OptionsTab,
    pub language: AppLanguage,
    pub theme: ThemeMode,
    pub lang_dropdown_open: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppUpdateCheckState {
    Idle,
    Checking,
    UpToDate,
    UpdateAvailable,
    Error(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SidebarPlaylistAction {
    AddVideo { playlist_id: String },
    SyncYoutube { playlist_id: String },
}

#[derive(Debug, Clone)]
pub enum ActiveModal {
    CreatePlaylist,
    ImportYoutubePlaylist,
    AddVideo { playlist_id: String },
    EditPlaylist { playlist_id: String },
    ConfirmDeletePlaylist {
        playlist_id: String,
        playlist_name: String,
        video_count: usize,
    },
    CreateFolder,
    RenameFolder { folder_id: String },
    ConfirmDeleteFolder {
        folder_id: String,
        folder_name: String,
        playlist_count: usize,
    },
    EditUserName,
    ConfirmClearHistory,
    UpdateNotes,
    Options,
}

pub struct AppView {
    pub library: LibraryData,
    pub screen: Screen,
    focus_handle: FocusHandle,
    pub selected_playlist_id: Option<String>,
    pub selected_folder_id: Option<String>,
    pub sidebar_open: bool,
    sidebar_anim: TweenAnim,
    back_btn_anim: TweenAnim,
    pub back_btn_origin_folder_id: Option<String>,
    playlist_action_anim: TweenAnim,
    pub sidebar_playlist_action: Option<SidebarPlaylistAction>,
    pub playback: Option<PlaybackSession>,
    pub drawer_open: bool,
    pub app_fullscreen: bool,
    pub playlist_source_filter: PlaylistSourceFilter,
    pub video_filter: VideoFilter,

    pub player_state_label: String,
    play_pause_morph: TweenAnim,
    pub playback_position: f64,
    pub playback_duration: f64,
    pub playback_buffered: f32,
    pub auto_marked_current: bool,
    pub current_quality: String,
    pub available_qualities: Vec<String>,
    pub quality_menu_open: bool,
    pub drawer_scroll_handle: UniformListScrollHandle,
    pub dashboard_scroll_handle: ScrollHandle,
    pub playlists_scroll_handle: ScrollHandle,
    pub sidebar_scroll_handle: ScrollHandle,
    pub detail_scroll_handle: UniformListScrollHandle,
    pub dashboard_stats: DashboardStats,
    pub dashboard_range: WatchStatsRange,
    watch_playing_since: Option<Instant>,
    watch_accum_secs: f64,
    pub covers_image_cache: Entity<LruImageCache>,
    pub playlist_image_cache: Entity<LruImageCache>,
    scroll_anim_seq: u64,
    last_bounds_save: Instant,

    pub active_modal: Option<ActiveModal>,
    pub options_draft: Option<OptionsDraft>,
    pub options_scroll_handle: ScrollHandle,
    pub update_available: Option<UpdateReleaseInfo>,
    pub update_banner_dismissed: bool,
    pub update_downloading: bool,
    pub update_download_progress: f32,
    pub update_error: Option<String>,
    pub update_check_state: AppUpdateCheckState,
    pub update_notes_scroll_handle: ScrollHandle,
    pub modal_folder_id: Option<String>,
    pub modal_folder_dropdown_open: bool,
    pub modal_folder_scroll_handle: ScrollHandle,
    pub modal_input_primary: Entity<TextInput>,
    pub modal_input_secondary: Entity<TextInput>,
    pub modal_error: Option<String>,
    pub busy_label: Option<String>,
    status_toast: Option<StatusToastState>,
    status_banner_seq: u64,
    idle_pause_seq: u64,
    pub playlist_drag_target: Option<(String, PlaylistDropSide)>,
    pub folder_drag_target: Option<(String, PlaylistDropSide)>,
    pub sidebar_drag_folder_target: Option<Option<String>>,
    pub video_drag_target: Option<(String, PlaylistDropSide)>,

    pub embedded_player: Option<EmbeddedPlayer>,
    ipc_queue: Arc<IpcEventQueue>,
    unsaved_changes: Cell<bool>,
    pub webview_init_error: Option<String>,
    pub volume_slider_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub seek_bar_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub stage_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub app_fullscreen_btn_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub detail_root_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub dashboard_root_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub grid_root_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub grid_tooltip_btn_bounds: Option<Bounds<Pixels>>,
    pub playlists_scrollbar_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub detail_scrollbar_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub scrollbar_drag: Option<ScrollbarDragState>,
    pub scrollbar_hovered: Option<ScrollbarTarget>,
    pub volume_dragging: bool,
    pub seek_dragging: bool,
    pub seek_hover_ratio: Option<f32>,
    pub active_tooltip: Option<AppTooltipTarget>,
    pub active_tooltip_custom: Option<(String, String)>,
    tooltip_hover_seq: u64,
    thumbnail_inflight: HashSet<String>,
    _subscriptions: Vec<Subscription>,
}

impl AppView {
    pub fn new(library: LibraryData, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let saved_drawer_open = library.drawer_open;
        let saved_sidebar_open = library.sidebar_open;
        let saved_preferred_quality = library.preferred_quality.clone();
        let selected_playlist_id = library
            .selected_playlist_id
            .clone()
            .filter(|id| library.playlists.iter().any(|p| &p.id == id))
            .or_else(|| library.playlists.first().map(|p| p.id.clone()));

        let modal_input_primary = cx.new(|cx| TextInput::new("", cx));
        let modal_input_secondary = cx.new(|cx| TextInput::new("", cx));
        // Bounded LRU caches keep GPU texture RAM flat across both the Playlists overview and 5,000+ video playlists
        let covers_image_cache = LruImageCache::new(48, cx);
        let playlist_image_cache = LruImageCache::new(40, cx);

        let sub1 = cx.subscribe_in(
            &modal_input_primary,
            window,
            |this, _, evt: &TextInputEvent, window, cx| match evt {
                TextInputEvent::Submit => this.submit_active_modal(window, cx),
                TextInputEvent::Cancel => this.close_modal(cx),
                TextInputEvent::Changed => {
                    if this.modal_error.is_some() {
                        this.modal_error = None;
                        cx.notify();
                    }
                }
            },
        );
        let sub2 = cx.subscribe_in(
            &modal_input_secondary,
            window,
            |this, _, evt: &TextInputEvent, window, cx| match evt {
                TextInputEvent::Submit => this.submit_active_modal(window, cx),
                TextInputEvent::Cancel => this.close_modal(cx),
                TextInputEvent::Changed => {}
            },
        );
        let sub_bounds = cx.observe_window_bounds(window, |this, window, cx| {
            let prev_w = this.library.window_state.as_ref().map(|w| w.width);
            let prev_mode = this.library.window_state.as_ref().map(|w| w.mode);
            this.record_window_bounds(window, false);
            let next_w = this.library.window_state.as_ref().map(|w| w.width);
            let next_mode = this.library.window_state.as_ref().map(|w| w.mode);
            if prev_mode != next_mode
                || (matches!(this.screen, Screen::Playlists | Screen::PlaylistDetail)
                    && prev_w != next_w)
            {
                cx.notify();
            }
        });

        let weak_for_close = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            let _ = weak_for_close.update(cx, |this, _cx| {
                this.record_window_bounds(window, false);
                this.persist_current_timestamp(false);
                this.save_library_sync();
                // Explicitly tear down WebView2 so COM controller closes and %TEMP% folder is removed
                this.embedded_player = None;
            });
            true
        });

        let ipc_queue = IpcEventQueue::new();

        let initial_lang = library.language;
        Theme::set_mode(library.theme);
        let initial_dashboard_stats = load_dashboard_stats(WatchStatsRange::Days7, initial_lang);

        let mut app = Self {
            library,
            screen: Screen::Dashboard,
            focus_handle: cx.focus_handle(),
            selected_playlist_id,
            selected_folder_id: None,
            sidebar_open: saved_sidebar_open,
            sidebar_anim: TweenAnim::new(if saved_sidebar_open { 1.0 } else { 0.0 }),
            back_btn_anim: TweenAnim::new(0.0),
            back_btn_origin_folder_id: None,
            playlist_action_anim: TweenAnim::new(0.0),
            sidebar_playlist_action: None,
            playback: None,
            drawer_open: saved_drawer_open,
            app_fullscreen: false,
            playlist_source_filter: PlaylistSourceFilter::All,
            video_filter: VideoFilter::All,
            player_state_label: "unstarted".to_string(),
            play_pause_morph: TweenAnim::new(0.0),
            playback_position: 0.0,
            playback_duration: 0.0,
            playback_buffered: 0.0,
            auto_marked_current: false,
            current_quality: saved_preferred_quality,
            available_qualities: Vec::new(),
            quality_menu_open: false,
            drawer_scroll_handle: UniformListScrollHandle::new(),
            dashboard_scroll_handle: ScrollHandle::new(),
            playlists_scroll_handle: ScrollHandle::new(),
            sidebar_scroll_handle: ScrollHandle::new(),
            detail_scroll_handle: UniformListScrollHandle::new(),
            dashboard_stats: initial_dashboard_stats,
            dashboard_range: WatchStatsRange::Days7,
            watch_playing_since: None,
            watch_accum_secs: 0.0,
            covers_image_cache,
            playlist_image_cache,
            scroll_anim_seq: 0,
            last_bounds_save: Instant::now(),
            active_modal: None,
            options_draft: None,
            options_scroll_handle: ScrollHandle::new(),
            update_available: None,
            update_banner_dismissed: false,
            update_downloading: false,
            update_download_progress: 0.0,
            update_error: None,
            update_check_state: AppUpdateCheckState::Idle,
            update_notes_scroll_handle: ScrollHandle::new(),
            modal_folder_id: None,
            modal_folder_dropdown_open: false,
            modal_folder_scroll_handle: ScrollHandle::new(),
            modal_input_primary,
            modal_input_secondary,
            modal_error: None,
            busy_label: None,
            status_toast: None,
            status_banner_seq: 0,
            idle_pause_seq: 0,
            playlist_drag_target: None,
            folder_drag_target: None,
            sidebar_drag_folder_target: None,
            video_drag_target: None,
            embedded_player: None,
            ipc_queue,
            unsaved_changes: Cell::new(false),
            webview_init_error: None,
            volume_slider_bounds: Rc::new(Cell::new(None)),
            seek_bar_bounds: Rc::new(Cell::new(None)),
            stage_bounds: Rc::new(Cell::new(None)),
            app_fullscreen_btn_bounds: Rc::new(Cell::new(None)),
            detail_root_bounds: Rc::new(Cell::new(None)),
            dashboard_root_bounds: Rc::new(Cell::new(None)),
            grid_root_bounds: Rc::new(Cell::new(None)),
            grid_tooltip_btn_bounds: None,
            playlists_scrollbar_bounds: Rc::new(Cell::new(None)),
            detail_scrollbar_bounds: Rc::new(Cell::new(None)),
            scrollbar_drag: None,
            scrollbar_hovered: None,
            volume_dragging: false,
            seek_dragging: false,
            seek_hover_ratio: None,
            active_tooltip: None,
            active_tooltip_custom: None,
            tooltip_hover_seq: 0,
            thumbnail_inflight: HashSet::new(),
            _subscriptions: vec![sub1, sub2, sub_bounds],
        };

        // Start event-driven IPC listener for WebView2 -> GPUI updates (0 wakeups when idle)
        app.start_ipc_listener(window, cx);

        // Clean up stale temp WebView2/update dirs + leftover orphaned thumbnails in background
        cx.background_executor()
            .spawn(async move {
                cleanup_stale_webview_dirs();
                cleanup_stale_update_dirs();
            })
            .detach();
        app.prune_unused_thumbnails(cx);
        app.prefetch_all_playlist_covers(cx);
        app.prefetch_selected_thumbnails(cx);
        app.schedule_startup_update_check(cx);

        app
    }

    fn start_ipc_listener(&self, window: &mut Window, cx: &mut Context<Self>) {
        let queue = Arc::clone(&self.ipc_queue);
        cx.spawn_in(window, async move |weak, cx| {
            while let Some(events) = queue.next_batch().await {
                let still_alive = weak
                    .update_in(cx, |this, window, cx| {
                        for evt in events {
                            this.handle_player_ipc_event(evt, window, cx);
                        }
                    })
                    .is_ok();

                if !still_alive {
                    break;
                }
            }
        })
        .detach();
    }

    fn handle_player_ipc_event(
        &mut self,
        event: PlayerIpcEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            PlayerIpcEvent::Ready => {
                if let Some(player) = self.embedded_player.as_ref() {
                    player.mark_page_ready();
                }
                cx.notify();
            }
            PlayerIpcEvent::PlayIntent { playing } => {
                self.set_play_pause_morph_target(playing);
                cx.notify();
            }
            PlayerIpcEvent::State { state } => {
                let ended = state == "ended";
                let paused = state == "paused";
                if state == "playing" {
                    self.set_play_pause_morph_target(true);
                    if self.watch_playing_since.is_none() {
                        self.watch_playing_since = Some(Instant::now());
                    }
                } else {
                    self.flush_watch_time(false, false, Some(cx));
                    if state != "buffering" {
                        self.set_play_pause_morph_target(false);
                    }
                }
                self.player_state_label = state;
                if paused {
                    self.persist_current_timestamp(true);
                    if self.screen == Screen::Player {
                        self.schedule_idle_pause_return(cx);
                    }
                } else {
                    self.cancel_idle_pause_return();
                }
                if ended {
                    self.clear_current_timestamp();
                    if self.library.auto_mark_watched {
                        self.mark_current_video_watched(cx);
                    }
                    if self.library.autoplay_next {
                        self.play_next_video(window, cx);
                        return;
                    }
                }
                cx.notify();
            }
            PlayerIpcEvent::Progress {
                current,
                duration,
                buffered,
            } => {
                if self.is_current_video_live()
                    || !current.is_finite()
                    || !duration.is_finite()
                    || !buffered.is_finite()
                {
                    return;
                }
                let next_buffered = (buffered as f32).clamp(0.0, 1.0);
                if self.seek_dragging {
                    self.playback_duration = duration;
                    self.playback_buffered = next_buffered;
                    return;
                }
                let prev_pos = self.playback_position;
                let prev_dur = self.playback_duration;
                let prev_buf = self.playback_buffered;
                let scrubbed_while_paused = self.screen == Screen::Player
                    && self.player_state_label == "paused"
                    && (current - prev_pos).abs() > 0.5;
                self.playback_position = current;
                self.playback_duration = duration;
                self.playback_buffered = next_buffered;
                self.update_current_video_timestamp(current, duration);
                if self.player_state_label == "playing" {
                    if let Some(since) = self.watch_playing_since {
                        self.watch_accum_secs += since.elapsed().as_secs_f64().min(15.0);
                    }
                    self.watch_playing_since = Some(Instant::now());
                    if self.watch_accum_secs >= 10.0 {
                        self.flush_watch_time(false, false, Some(cx));
                        self.watch_playing_since = Some(Instant::now());
                    }
                }
                if scrubbed_while_paused {
                    self.schedule_idle_pause_return(cx);
                }
                if self.library.auto_mark_watched
                    && !self.auto_marked_current
                    && duration > 15.0
                    && current / duration >= 0.90
                {
                    self.auto_marked_current = true;
                    self.mark_current_video_watched(cx);
                }
                // In App-Fullscreen, GPUI renders neither the seekbar nor time labels (WebView HUD handles them).
                // In Normal mode, only repaint when displayed time, seekbar pixel, or buffer actually changes.
                if !self.app_fullscreen && self.screen == Screen::Player {
                    let sec_changed = (current.max(0.0) as u64) != (prev_pos.max(0.0) as u64);
                    let dur_changed = (duration.max(0.0) as u64) != (prev_dur.max(0.0) as u64);
                    let bar_moved =
                        duration > 0.5 && ((current - prev_pos).abs() / duration) >= 0.0015;
                    let buf_moved = (next_buffered - prev_buf).abs() >= 0.01;
                    if sec_changed || dur_changed || bar_moved || buf_moved {
                        cx.notify();
                    }
                }
            }
            PlayerIpcEvent::Quality { current, available } => {
                self.current_quality = if current.is_empty() || current == "unknown" {
                    "auto".to_string()
                } else {
                    current
                };
                self.available_qualities = available
                    .into_iter()
                    .filter(|q| !q.is_empty() && q != "unknown")
                    .collect();
                self.sync_quality_menu_surface();
                cx.notify();
            }
            PlayerIpcEvent::ChannelAvatar { url } => {
                if !is_trusted_youtube_avatar_url(&url) {
                    return;
                }
                let channel_name = self.playback.as_ref().and_then(|pb| {
                    self.library
                        .playlists
                        .iter()
                        .find(|p| p.id == pb.playlist_id)
                        .and_then(|pl| pl.videos.get(pb.video_index))
                        .map(|v| v.channel.clone())
                });
                if let Some(channel) = channel_name
                    && !channel.trim().is_empty()
                {
                    let key = channel_avatar_cache_key(&channel);
                    if cached_thumbnail_if_exists(&key).is_none()
                        && !self.thumbnail_inflight.contains(&key)
                    {
                        self.spawn_cover_url_prefetch(vec![(key, url)], cx);
                    }
                }
            }
            PlayerIpcEvent::Live { is_live } => {
                if is_live && let Some(pb) = self.playback.as_ref() {
                    let mut changed = false;
                    if let Some(pl) = self
                        .library
                        .playlists
                        .iter_mut()
                        .find(|p| p.id == pb.playlist_id)
                        && let Some(vid) = pl.videos.get_mut(pb.video_index)
                        && (!vid.is_live_stream()
                            || vid.duration_seconds.is_some()
                            || vid.resume_position_seconds > 0.0
                            || vid.watched)
                    {
                        vid.mark_live();
                        changed = true;
                    }
                    self.playback_position = 0.0;
                    self.playback_duration = 0.0;
                    self.playback_buffered = 0.0;
                    self.seek_dragging = false;
                    self.seek_hover_ratio = None;
                    if changed {
                        self.save_library_silent();
                    }
                    self.sync_fullscreen_meta();
                    cx.notify();
                }
            }
            PlayerIpcEvent::Volume { volume, muted } => {
                let clamped = volume.min(100);
                let mut changed = false;
                if self.library.muted != muted {
                    self.library.muted = muted;
                    changed = true;
                }
                if !muted && clamped > 0 && self.library.volume != clamped {
                    self.library.volume = clamped;
                    changed = true;
                }
                if changed {
                    self.save_library_silent();
                    cx.notify();
                }
            }
            PlayerIpcEvent::PrevVideo => {
                if self.screen == Screen::Player && self.active_modal.is_none() {
                    self.play_previous_video(window, cx);
                }
            }
            PlayerIpcEvent::NextVideo => {
                if self.screen == Screen::Player && self.active_modal.is_none() {
                    self.play_next_video(window, cx);
                }
            }
            PlayerIpcEvent::ToggleAppFullscreen => {
                if self.screen == Screen::Player && self.active_modal.is_none() {
                    self.toggle_app_fullscreen(cx);
                }
            }
            PlayerIpcEvent::ExitAppFullscreen => {
                if self.app_fullscreen {
                    self.set_app_fullscreen(false, cx);
                }
            }
            PlayerIpcEvent::SelectQuality { quality } => {
                self.set_video_quality(&quality, cx);
            }
            PlayerIpcEvent::CloseQualityMenu => {
                if self.quality_menu_open {
                    self.quality_menu_open = false;
                    cx.notify();
                }
            }
            PlayerIpcEvent::Error { code } => {
                self.set_play_pause_morph_target(false);
                self.player_state_label = format!("error({})", code);
                cx.notify();
            }
            PlayerIpcEvent::InitError { message } => {
                self.webview_init_error = Some(message);
                cx.notify();
            }
        }
    }

    pub fn lang(&self) -> AppLanguage {
        if matches!(self.active_modal, Some(ActiveModal::Options))
            && let Some(draft) = self.options_draft.as_ref()
        {
            return draft.language;
        }
        self.library.language
    }

    pub fn selected_playlist(&self) -> Option<&Playlist> {
        let id = self.selected_playlist_id.as_deref()?;
        self.library.playlists.iter().find(|p| p.id == id)
    }

    pub fn is_current_video_live(&self) -> bool {
        let Some(pb) = self.playback.as_ref() else {
            return false;
        };
        self.library
            .playlists
            .iter()
            .find(|p| p.id == pb.playlist_id)
            .and_then(|pl| pl.videos.get(pb.video_index))
            .map(|v| v.is_live_stream())
            .unwrap_or(false)
    }

    pub fn save_library_silent(&self) {
        self.unsaved_changes.set(false);
        save_library_async(&self.library);
    }

    pub fn save_library_sync(&self) {
        let force = self.unsaved_changes.replace(false);
        let _ = flush_library(&self.library, force);
    }

    pub fn record_window_bounds(&mut self, window: &Window, force_save: bool) {
        let (bounds, mode) = match window.window_bounds() {
            WindowBounds::Windowed(b) => (b, SavedWindowMode::Windowed),
            WindowBounds::Maximized(b) => (b, SavedWindowMode::Maximized),
            WindowBounds::Fullscreen(b) => (b, SavedWindowMode::Fullscreen),
        };

        let next_state = SavedWindowState {
            x: f32::from(bounds.origin.x),
            y: f32::from(bounds.origin.y),
            width: f32::from(bounds.size.width),
            height: f32::from(bounds.size.height),
            mode,
        };

        if !next_state.is_valid() {
            return;
        }

        let changed = self.library.window_state.as_ref() != Some(&next_state);
        if changed {
            self.library.window_state = Some(next_state);
            self.unsaved_changes.set(true);
        }

        if force_save || (changed && self.last_bounds_save.elapsed() >= Duration::from_millis(350)) {
            self.last_bounds_save = Instant::now();
            self.save_library_silent();
        }
    }

    fn ensure_embedded_player(&mut self, window: &Window) {
        if self.embedded_player.is_none() {
            match EmbeddedPlayer::new(
                window,
                Arc::clone(&self.ipc_queue),
                self.library.volume,
                self.library.muted,
                &self.library.preferred_quality,
                self.library.language,
                self.library.theme,
            ) {
                Ok(player) => {
                    self.embedded_player = Some(player);
                    self.webview_init_error = None;
                }
                Err(err) => {
                    self.webview_init_error = Some(err.to_string());
                }
            }
        }
    }

    fn hide_webview(&self) {
        if let Some(player) = self.embedded_player.as_ref() {
            player.hide();
        }
    }

    fn pause_and_hide_webview(&mut self) {
        self.flush_watch_time(false, true, None);
        self.persist_current_timestamp(true);
        self.app_fullscreen = false;
        self.seek_dragging = false;
        self.seek_hover_ratio = None;
        self.quality_menu_open = false;
        self.active_tooltip = None;
        self.tooltip_hover_seq = self.tooltip_hover_seq.wrapping_add(1);
        if let Some(player) = self.embedded_player.as_ref() {
            player.sync_webview_app_fullscreen(false);
            player.sync_webview_seek_preview(false, "", 0.0);
            player.sync_webview_quality_menu(false, &self.current_quality, &[]);
            player.sync_webview_tooltip(false, "", "", 0.0, false);
            player.pause_and_suspend();
        }
        if self.player_state_label == "playing" || self.player_state_label == "buffering" {
            self.player_state_label = "paused".to_string();
        }
    }

    pub fn sync_fullscreen_meta(&self) {
        let Some(player) = self.embedded_player.as_ref() else {
            return;
        };
        let Some(pb) = self.playback.as_ref() else {
            return;
        };
        let Some(pl) = self
            .library
            .playlists
            .iter()
            .find(|p| p.id == pb.playlist_id)
        else {
            return;
        };
        let total = pl.videos.len();
        let Some(video) = pl.videos.get(pb.video_index) else {
            return;
        };
        let avatar_path = if !video.channel.trim().is_empty() {
            cached_thumbnail_if_exists(&channel_avatar_cache_key(&video.channel))
        } else {
            None
        };
        let has_prev = pb.video_index > 0 || self.library.loop_playlist;
        let has_next = pb.video_index + 1 < total || self.library.loop_playlist;
        let position_label = format!("Video {} / {}", pb.video_index + 1, total);
        player.sync_webview_fullscreen_meta(FullscreenMetaUpdate {
            title: &video.title,
            channel: &video.channel,
            position_label: &position_label,
            avatar_path: avatar_path.as_deref(),
            has_prev,
            has_next,
            is_live: video.is_live_stream(),
        });
    }

    pub fn set_app_fullscreen(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.app_fullscreen == active {
            return;
        }
        self.app_fullscreen = active;
        self.seek_dragging = false;
        self.seek_hover_ratio = None;
        self.quality_menu_open = false;
        self.active_tooltip = None;
        self.tooltip_hover_seq = self.tooltip_hover_seq.wrapping_add(1);
        if active {
            self.sync_fullscreen_meta();
        }
        if let Some(player) = self.embedded_player.as_ref() {
            player.sync_webview_seek_preview(false, "", 0.0);
            player.sync_webview_quality_menu(false, &self.current_quality, &[]);
            player.sync_webview_tooltip(false, "", "", 0.0, false);
            player.sync_webview_app_fullscreen(active);
        }
        cx.notify();
    }

    pub fn toggle_app_fullscreen(&mut self, cx: &mut Context<Self>) {
        let next = !self.app_fullscreen;
        self.set_app_fullscreen(next, cx);
    }

    pub fn toggle_drawer(&mut self, cx: &mut Context<Self>) {
        self.drawer_open = !self.drawer_open;
        self.library.drawer_open = self.drawer_open;
        self.quality_menu_open = false;
        self.clear_tooltip(cx);
        self.sync_quality_menu_surface();
        if self.drawer_open {
            self.scroll_drawer_to_active();
        }
        self.save_library_silent();
        cx.notify();
    }

    pub fn set_tooltip_hover(
        &mut self,
        target: AppTooltipTarget,
        hovered: bool,
        cx: &mut Context<Self>,
    ) {
        self.tooltip_hover_seq = self.tooltip_hover_seq.wrapping_add(1);
        let seq = self.tooltip_hover_seq;

        if !hovered {
            if self.active_tooltip == Some(target) {
                self.active_tooltip = None;
                self.sync_webview_tooltip_surface();
                cx.notify();
            }
            return;
        }

        // Brief standard delay (320ms) before showing anchored tooltip
        cx.spawn(async move |weak, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(320))
                .await;
            let _ = weak.update(cx, |this, cx| {
                if this.tooltip_hover_seq == seq && !this.quality_menu_open {
                    this.active_tooltip = Some(target);
                    this.sync_webview_tooltip_surface();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn set_card_tooltip_hover(
        &mut self,
        target: AppTooltipTarget,
        bounds: Option<Bounds<Pixels>>,
        hovered: bool,
        cx: &mut Context<Self>,
    ) {
        if hovered {
            self.grid_tooltip_btn_bounds = bounds;
            self.active_tooltip_custom = None;
        }
        self.set_tooltip_hover(target, hovered, cx);
    }

    pub fn set_custom_tooltip_hover(
        &mut self,
        req: CustomTooltipHover,
        hovered: bool,
        cx: &mut Context<Self>,
    ) {
        self.tooltip_hover_seq = self.tooltip_hover_seq.wrapping_add(1);
        let seq = self.tooltip_hover_seq;
        let target = req.target;

        if !hovered {
            if self.active_tooltip == Some(target) {
                self.active_tooltip = None;
                self.active_tooltip_custom = None;
                cx.notify();
            }
            return;
        }

        // Never start a sidebar tooltip while the sidebar is expanding/collapsing (prevents stuck tooltips
        // when the fading layer unmounts mid-hover before firing on_hover(false)).
        if target == AppTooltipTarget::SidebarRail && self.sidebar_anim.started.is_some() {
            return;
        }

        self.grid_tooltip_btn_bounds = req.bounds;
        self.active_tooltip_custom = Some((req.title, req.subtitle));

        cx.spawn(async move |weak, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(req.delay_ms))
                .await;
            let _ = weak.update(cx, |this, cx| {
                if this.tooltip_hover_seq == seq
                    && !this.quality_menu_open
                    && !(target == AppTooltipTarget::SidebarRail
                        && this.sidebar_anim.started.is_some())
                {
                    this.active_tooltip = Some(target);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn clear_tooltip(&mut self, cx: &mut Context<Self>) {
        self.tooltip_hover_seq = self.tooltip_hover_seq.wrapping_add(1);
        self.grid_tooltip_btn_bounds = None;
        self.active_tooltip_custom = None;
        if self.active_tooltip.is_some() {
            self.active_tooltip = None;
            self.sync_webview_tooltip_surface();
            cx.notify();
        }
    }

    pub fn sync_webview_tooltip_surface(&self) {
        let Some(player) = self.embedded_player.as_ref() else {
            return;
        };

        // In App-Fullscreen, the space directly below the Titlebar Reload icon belongs to WebView2,
        // so mirror the Reload tooltip at the top of WebView2.
        let s = t(self.lang());
        if self.app_fullscreen && self.active_tooltip == Some(AppTooltipTarget::Reload) {
            player.sync_webview_tooltip(
                true,
                s.titlebar_reload_tooltip_title,
                s.titlebar_reload_tooltip_sub,
                168.0,
                true,
            );
            return;
        }

        // When the right playlist sidebar is closed, the space directly above the App-Fullscreen
        // button belongs to WebView2, so mirror the anchored tooltip cleanly inside WebView2.
        if !self.drawer_open
            && !self.quality_menu_open
            && !self.app_fullscreen
            && self.active_tooltip == Some(AppTooltipTarget::AppFullscreen)
        {
            let right_center_px = match (self.stage_bounds.get(), self.app_fullscreen_btn_bounds.get())
            {
                (Some(stage), Some(btn)) => {
                    let stage_right = f32::from(stage.origin.x) + f32::from(stage.size.width);
                    let btn_center = f32::from(btn.origin.x) + f32::from(btn.size.width) * 0.5;
                    (stage_right - btn_center).max(24.0)
                }
                _ => 130.0,
            };
            player.sync_webview_tooltip(
                true,
                s.player_fullscreen_title,
                s.player_fullscreen_sub,
                right_center_px,
                false,
            );
            return;
        }

        player.sync_webview_tooltip(false, "", "", 0.0, false);
    }

    pub fn scroll_drawer_to_active(&self) {
        if let Some(pb) = self.playback.as_ref() {
            self.drawer_scroll_handle
                .scroll_to_item_strict(pb.video_index, ScrollStrategy::Center);
        }
    }

    pub fn quality_menu_options(&self) -> Vec<String> {
        let mut opts: Vec<String> = self
            .available_qualities
            .iter()
            .filter(|q| q.as_str() != "auto" && q.as_str() != "default")
            .cloned()
            .collect();
        opts.push("auto".to_string());
        opts
    }

    pub fn toggle_quality_menu(&mut self, cx: &mut Context<Self>) {
        self.quality_menu_open = !self.quality_menu_open;
        if self.quality_menu_open {
            self.clear_tooltip(cx);
        }
        self.sync_quality_menu_surface();
        cx.notify();
    }

    pub fn close_quality_menu(&mut self, cx: &mut Context<Self>) {
        if self.quality_menu_open {
            self.quality_menu_open = false;
            self.sync_quality_menu_surface();
            cx.notify();
        }
    }

    pub fn sync_quality_menu_surface(&self) {
        if let Some(player) = self.embedded_player.as_ref() {
            // When the right playlist drawer is closed, the area above the bottom-right quality
            // button is occupied by WebView2, so mirror the identical upward popup inside WebView2.
            let show_in_webview = self.quality_menu_open && !self.drawer_open;
            let opts = self.quality_menu_options();
            player.sync_webview_quality_menu(show_in_webview, &self.current_quality, &opts);
        }
    }

    pub fn set_video_quality(&mut self, quality: &str, cx: &mut Context<Self>) {
        self.current_quality = quality.to_string();
        self.library.preferred_quality = quality.to_string();
        self.quality_menu_open = false;
        self.sync_quality_menu_surface();
        if let Some(player) = self.embedded_player.as_ref() {
            player.set_quality(quality);
        }
        self.save_library_silent();
        cx.notify();
    }

    pub fn clear_playlist_image_cache(&mut self, cx: &mut Context<Self>) {
        // Synchronously drop every cached video thumbnail and evict its DirectX atlas tiles.
        self.playlist_image_cache.update(cx, |cache, cx| {
            cache.clear(cx);
        });
    }

    fn cancel_idle_pause_return(&mut self) {
        self.idle_pause_seq = self.idle_pause_seq.wrapping_add(1);
    }

    fn schedule_idle_pause_return(&mut self, cx: &mut Context<Self>) {
        self.idle_pause_seq = self.idle_pause_seq.wrapping_add(1);
        let seq = self.idle_pause_seq;
        cx.spawn(async move |weak, cx| {
            cx.background_executor()
                .timer(Duration::from_secs(IDLE_PAUSE_RETURN_SECS))
                .await;
            let _ = weak.update(cx, |this, cx| {
                if this.idle_pause_seq == seq
                    && this.screen == Screen::Player
                    && this.player_state_label == "paused"
                    && this.active_modal.is_none()
                {
                    this.open_playlist_detail_screen(cx);
                    let msg = t(this.lang()).toast_idle_suspended;
                    this.set_status_banner(msg, false, cx);
                }
            });
        })
        .detach();
    }

    pub fn open_dashboard_screen(&mut self, cx: &mut Context<Self>) {
        let was_detail = self.screen == Screen::PlaylistDetail;
        self.cancel_idle_pause_return();
        self.scrollbar_drag = None;
        self.scrollbar_hovered = None;
        self.screen = Screen::Dashboard;
        if was_detail {
            self.set_back_btn_target(false);
            self.set_playlist_action_btn_target(false);
        } else {
            self.reset_back_btn_hidden();
            self.reset_playlist_action_btn_hidden();
        }
        self.pause_and_hide_webview();
        self.clear_playlist_image_cache(cx);
        self.refresh_dashboard_stats(cx);
        self.prefetch_all_playlist_covers(cx);
        cx.notify();
    }

    pub fn refresh_dashboard_stats(&mut self, cx: &mut Context<Self>) {
        let range = self.dashboard_range;
        let lang = self.lang();
        cx.spawn(async move |weak, cx| {
            let stats = cx
                .background_executor()
                .spawn(async move { load_dashboard_stats(range, lang) })
                .await;
            let _ = weak.update(cx, |this, cx| {
                if this.dashboard_range == range {
                    this.dashboard_stats = stats;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn set_dashboard_range(&mut self, range: WatchStatsRange, cx: &mut Context<Self>) {
        if self.dashboard_range == range {
            return;
        }
        self.dashboard_range = range;
        self.refresh_dashboard_stats(cx);
        cx.notify();
    }

    pub fn delete_history_entry(&mut self, entry_id: i64, cx: &mut Context<Self>) {
        self.dashboard_stats
            .recent_history
            .retain(|e| e.id != entry_id);
        cx.notify();
        cx.spawn(async move |weak, cx| {
            cx.background_executor()
                .spawn(async move { delete_watch_history_entry(entry_id) })
                .await;
            let _ = weak.update(cx, |this, cx| {
                this.refresh_dashboard_stats(cx);
            });
        })
        .detach();
    }

    pub fn play_from_watch_history(
        &mut self,
        playlist_id: Option<&str>,
        video_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // First look in the recorded playlist, then fall back to any playlist containing this video_id
        let found = playlist_id
            .and_then(|pid| {
                self.library
                    .playlists
                    .iter()
                    .find(|p| p.id == pid)
                    .and_then(|p| {
                        p.videos
                            .iter()
                            .position(|v| v.video_id == video_id)
                            .map(|idx| (p.id.clone(), idx))
                    })
            })
            .or_else(|| {
                self.library.playlists.iter().find_map(|p| {
                    p.videos
                        .iter()
                        .position(|v| v.video_id == video_id)
                        .map(|idx| (p.id.clone(), idx))
                })
            });

        if let Some((pid, idx)) = found {
            self.start_playback(&pid, idx, window, cx);
        } else {
            self.set_status_banner(t(self.lang()).toast_video_missing, true, cx);
        }
    }

    fn current_watch_meta(&self) -> Option<(Option<String>, String, String, String, String)> {
        let pb = self.playback.as_ref()?;
        let pl = self
            .library
            .playlists
            .iter()
            .find(|p| p.id == pb.playlist_id)?;
        let vid = pl.videos.get(pb.video_index)?;
        Some((
            Some(pl.id.clone()),
            pl.name.clone(),
            vid.video_id.clone(),
            vid.title.clone(),
            vid.channel.clone(),
        ))
    }

    fn flush_watch_time(
        &mut self,
        completed: bool,
        sync: bool,
        cx: Option<&mut Context<Self>>,
    ) {
        if let Some(since) = self.watch_playing_since.take() {
            // Clamp per-session interval safely (12h cap guards against OS sleep/hibernation while preserving long live-stream sessions)
            self.watch_accum_secs += since.elapsed().as_secs_f64().min(12.0 * 3600.0);
        }
        let whole_secs = self.watch_accum_secs.floor().max(0.0) as u64;
        if whole_secs > 0 {
            self.watch_accum_secs = (self.watch_accum_secs - whole_secs as f64).max(0.0);
        }
        if whole_secs == 0 && !completed {
            return;
        }
        let Some((playlist_id, playlist_name, video_id, title, channel)) =
            self.current_watch_meta()
        else {
            return;
        };
        let update = WatchActivityUpdate {
            playlist_id,
            playlist_name,
            video_id,
            title,
            channel,
            delta_seconds: whole_secs,
            started: false,
            completed,
        };
        if sync {
            record_watch_activity(&update);
        } else if let Some(cx) = cx {
            cx.background_executor()
                .spawn(async move {
                    record_watch_activity(&update);
                })
                .detach();
        } else {
            record_watch_activity(&update);
        }
    }

    pub fn open_playlists_screen(&mut self, cx: &mut Context<Self>) {
        let was_detail = self.screen == Screen::PlaylistDetail;
        self.cancel_idle_pause_return();
        self.scrollbar_drag = None;
        self.scrollbar_hovered = None;
        self.screen = Screen::Playlists;
        if was_detail {
            self.set_back_btn_target(false);
            self.set_playlist_action_btn_target(false);
        } else {
            self.reset_back_btn_hidden();
            self.reset_playlist_action_btn_hidden();
        }
        self.pause_and_hide_webview();
        self.clear_playlist_image_cache(cx);
        self.prefetch_all_playlist_covers(cx);
        cx.notify();
    }

    pub fn open_playlist_detail_screen(&mut self, cx: &mut Context<Self>) {
        self.cancel_idle_pause_return();
        self.scrollbar_drag = None;
        self.scrollbar_hovered = None;
        if self.selected_playlist_id.is_none() {
            self.selected_playlist_id = self.library.playlists.first().map(|p| p.id.clone());
        }
        if self.selected_playlist_id.is_some() {
            let from_playlists = self.screen == Screen::Playlists;
            self.screen = Screen::PlaylistDetail;
            if from_playlists {
                self.sync_back_btn_origin();
                self.set_back_btn_target(true);
            } else {
                self.sync_back_btn_origin();
                self.back_btn_anim.snap(1.0);
            }
            self.sync_playlist_action_btn_for_selected(from_playlists);
            self.prefetch_selected_thumbnails(cx);
        } else {
            self.screen = Screen::Playlists;
            self.reset_back_btn_hidden();
            self.reset_playlist_action_btn_hidden();
        }
        self.pause_and_hide_webview();
        cx.notify();
    }

    pub fn select_playlist(&mut self, playlist_id: &str, cx: &mut Context<Self>) {
        self.cancel_idle_pause_return();
        self.scrollbar_drag = None;
        self.scrollbar_hovered = None;
        if self.selected_playlist_id.as_deref() != Some(playlist_id) {
            self.clear_playlist_image_cache(cx);
        }
        self.selected_playlist_id = Some(playlist_id.to_string());
        self.library.selected_playlist_id = self.selected_playlist_id.clone();
        self.screen = Screen::PlaylistDetail;
        self.sync_back_btn_origin();
        self.set_back_btn_target(true);
        self.sync_playlist_action_btn_for_selected(true);
        self.video_filter = VideoFilter::All;
        self.detail_scroll_handle
            .0
            .borrow()
            .base_handle
            .set_offset(gpui::point(px(0.0), px(0.0)));
        self.pause_and_hide_webview();
        self.save_library_silent();
        self.prefetch_selected_thumbnails(cx);
        cx.notify();
    }

    pub fn cancel_scroll_animation(&mut self) {
        self.scroll_anim_seq = self.scroll_anim_seq.wrapping_add(1);
    }

    pub fn scrollbar_metrics(&self, target: ScrollbarTarget) -> Option<(f32, f32, f32, f32)> {
        let (offset_y, max_scroll, viewport_h, track_bounds) = match target {
            ScrollbarTarget::Playlists => {
                let h = &self.playlists_scroll_handle;
                (
                    (-f32::from(h.offset().y)).max(0.0),
                    f32::from(h.max_offset().y).max(0.0),
                    f32::from(h.bounds().size.height).max(0.0),
                    self.playlists_scrollbar_bounds.get(),
                )
            }
            ScrollbarTarget::Detail => {
                let state = self.detail_scroll_handle.0.borrow();
                let h = &state.base_handle;
                (
                    (-f32::from(h.offset().y)).max(0.0),
                    f32::from(h.max_offset().y).max(0.0),
                    f32::from(h.bounds().size.height).max(0.0),
                    self.detail_scrollbar_bounds.get(),
                )
            }
        };

        if max_scroll <= 1.0 {
            return None;
        }
        let track_h = track_bounds
            .map(|b| f32::from(b.size.height))
            .unwrap_or_else(|| (viewport_h - 12.0).max(0.0));
        if track_h <= 16.0 || viewport_h <= 16.0 {
            return None;
        }
        let total_content_h = viewport_h + max_scroll;
        let thumb_h = ((viewport_h / total_content_h) * track_h).clamp(36.0, track_h);
        let max_thumb_top = (track_h - thumb_h).max(0.0);
        let ratio = (offset_y / max_scroll).clamp(0.0, 1.0);
        let thumb_top = ratio * max_thumb_top;
        Some((thumb_top, thumb_h, track_h, max_scroll))
    }

    fn set_scrollbar_offset(&self, target: ScrollbarTarget, scroll_y: f32) {
        let y = -scroll_y.max(0.0);
        match target {
            ScrollbarTarget::Playlists => {
                self.playlists_scroll_handle
                    .set_offset(gpui::point(px(0.0), px(y)));
            }
            ScrollbarTarget::Detail => {
                self.detail_scroll_handle
                    .0
                    .borrow()
                    .base_handle
                    .set_offset(gpui::point(px(0.0), px(y)));
            }
        }
    }

    pub fn begin_scrollbar_drag(
        &mut self,
        target: ScrollbarTarget,
        mouse_y: Pixels,
        cx: &mut Context<Self>,
    ) {
        self.cancel_scroll_animation();
        let track_bounds = match target {
            ScrollbarTarget::Playlists => self.playlists_scrollbar_bounds.get(),
            ScrollbarTarget::Detail => self.detail_scrollbar_bounds.get(),
        };
        let (Some(bounds), Some((thumb_top, thumb_h, track_h, max_scroll))) =
            (track_bounds, self.scrollbar_metrics(target))
        else {
            return;
        };

        let local_y = f32::from(mouse_y) - f32::from(bounds.origin.y);
        if local_y >= thumb_top && local_y <= thumb_top + thumb_h {
            self.scrollbar_drag = Some(ScrollbarDragState {
                target,
                grab_offset_y: local_y - thumb_top,
            });
        } else {
            let grab_offset_y = thumb_h * 0.5;
            let max_thumb_top = (track_h - thumb_h).max(1.0);
            let next_top = (local_y - grab_offset_y).clamp(0.0, max_thumb_top);
            let scroll_y = (next_top / max_thumb_top) * max_scroll;
            self.set_scrollbar_offset(target, scroll_y);
            self.scrollbar_drag = Some(ScrollbarDragState {
                target,
                grab_offset_y,
            });
        }
        cx.notify();
    }

    pub fn finish_active_drags(&mut self, cx: &mut Context<Self>) {
        let mut changed = false;
        if self.scrollbar_drag.is_some() {
            self.scrollbar_drag = None;
            changed = true;
        }
        if self.seek_dragging {
            self.seek_dragging = false;
            self.clear_seek_hover(cx);
            self.persist_current_timestamp(true);
            changed = true;
        }
        if self.volume_dragging {
            self.volume_dragging = false;
            self.save_library_silent();
            changed = true;
        }
        if self.playlist_drag_target.is_some() {
            self.playlist_drag_target = None;
            changed = true;
        }
        if self.video_drag_target.is_some() {
            self.video_drag_target = None;
            changed = true;
        }
        if changed {
            cx.notify();
        }
    }

    pub fn drag_scrollbar_to(
        &mut self,
        drag: ScrollbarDragState,
        mouse_y: Pixels,
        cx: &mut Context<Self>,
    ) {
        let track_bounds = match drag.target {
            ScrollbarTarget::Playlists => self.playlists_scrollbar_bounds.get(),
            ScrollbarTarget::Detail => self.detail_scrollbar_bounds.get(),
        };
        let (Some(bounds), Some((_, thumb_h, track_h, max_scroll))) =
            (track_bounds, self.scrollbar_metrics(drag.target))
        else {
            return;
        };
        let max_thumb_top = (track_h - thumb_h).max(1.0);
        let local_y = f32::from(mouse_y) - f32::from(bounds.origin.y);
        let next_top = (local_y - drag.grab_offset_y).clamp(0.0, max_thumb_top);
        let scroll_y = (next_top / max_thumb_top) * max_scroll;
        self.set_scrollbar_offset(drag.target, scroll_y);
        cx.notify();
    }

    pub fn scroll_playlists_to_top(&mut self, cx: &mut Context<Self>) {
        self.animate_scroll_to_top(false, cx);
    }

    pub fn scroll_detail_to_top(&mut self, cx: &mut Context<Self>) {
        self.animate_scroll_to_top(true, cx);
    }

    fn animate_scroll_to_top(&mut self, is_detail: bool, cx: &mut Context<Self>) {
        self.scroll_anim_seq = self.scroll_anim_seq.wrapping_add(1);
        let seq = self.scroll_anim_seq;
        let start_y = if is_detail {
            f32::from(self.detail_scroll_handle.0.borrow().base_handle.offset().y)
        } else {
            f32::from(self.playlists_scroll_handle.offset().y)
        };
        if start_y >= -1.0 {
            if is_detail {
                self.detail_scroll_handle
                    .0
                    .borrow()
                    .base_handle
                    .set_offset(gpui::point(px(0.0), px(0.0)));
            } else {
                self.playlists_scroll_handle
                    .set_offset(gpui::point(px(0.0), px(0.0)));
            }
            cx.notify();
            return;
        }

        let total_ms = 280.0_f32;
        let started_at = Instant::now();

        cx.spawn(async move |weak, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                let elapsed_ms = started_at.elapsed().as_secs_f32() * 1000.0;
                let t = (elapsed_ms / total_ms).clamp(0.0, 1.0);
                // Smooth cubic ease-out
                let eased = 1.0 - (1.0 - t).powi(3);
                let next_y = if t >= 1.0 {
                    0.0
                } else {
                    start_y * (1.0 - eased)
                };

                let keep_going = weak
                    .update(cx, |this, cx| {
                        if this.scroll_anim_seq != seq {
                            return false;
                        }
                        if is_detail {
                            this.detail_scroll_handle
                                .0
                                .borrow()
                                .base_handle
                                .set_offset(gpui::point(px(0.0), px(next_y)));
                        } else {
                            this.playlists_scroll_handle
                                .set_offset(gpui::point(px(0.0), px(next_y)));
                        }
                        cx.notify();
                        t < 1.0
                    })
                    .unwrap_or(false);

                if !keep_going {
                    break;
                }
            }
        })
        .detach();
    }

    pub fn set_playlist_sort_mode(&mut self, mode: PlaylistSortMode, cx: &mut Context<Self>) {
        self.library.playlist_sort_mode = mode;
        self.save_library_silent();
        cx.notify();
    }

    pub fn set_status_banner(
        &mut self,
        msg: impl Into<String>,
        is_error: bool,
        cx: &mut Context<Self>,
    ) {
        self.status_banner_seq = self.status_banner_seq.wrapping_add(1);
        let seq = self.status_banner_seq;
        self.status_toast = Some(StatusToastState {
            message: msg.into(),
            is_error,
            phase: ToastPhase::SlidingIn,
            phase_started: Instant::now(),
            slide_out_from: 1.0,
        });
        let hold_after = Duration::from_millis(TOAST_SLIDE_IN_MS as u64)
            + if is_error {
                Duration::from_secs(6)
            } else {
                Duration::from_millis(3800)
            };
        cx.spawn(async move |weak, cx| {
            cx.background_executor().timer(hold_after).await;
            let _ = weak.update(cx, |this, cx| {
                if this.status_banner_seq == seq
                    && let Some(toast) = this.status_toast.as_mut()
                    && toast.phase != ToastPhase::SlidingOut
                {
                    let now = Instant::now();
                    toast.slide_out_from = toast.current_progress(now);
                    toast.phase = ToastPhase::SlidingOut;
                    toast.phase_started = now;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub fn clear_status_banner(&mut self, cx: &mut Context<Self>) {
        self.status_banner_seq = self.status_banner_seq.wrapping_add(1);
        if let Some(toast) = self.status_toast.as_mut() {
            if toast.phase == ToastPhase::SlidingOut {
                return;
            }
            let now = Instant::now();
            let cur = toast.current_progress(now);
            if cur <= 0.02 {
                self.status_toast = None;
            } else {
                toast.slide_out_from = cur;
                toast.phase = ToastPhase::SlidingOut;
                toast.phase_started = now;
            }
            cx.notify();
        }
    }

    fn step_toast_animation(&mut self, window: &Window) -> Option<(String, bool, f32)> {
        let now = Instant::now();
        let mut clear_now = false;
        let result = if let Some(toast) = self.status_toast.as_mut() {
            let progress = toast.current_progress(now);
            match toast.phase {
                ToastPhase::SlidingIn => {
                    let elapsed_ms =
                        now.saturating_duration_since(toast.phase_started).as_secs_f32() * 1000.0;
                    if elapsed_ms >= TOAST_SLIDE_IN_MS {
                        toast.phase = ToastPhase::Holding;
                        Some((toast.message.clone(), toast.is_error, 1.0))
                    } else {
                        window.request_animation_frame();
                        Some((toast.message.clone(), toast.is_error, progress))
                    }
                }
                ToastPhase::Holding => Some((toast.message.clone(), toast.is_error, 1.0)),
                ToastPhase::SlidingOut => {
                    let elapsed_ms =
                        now.saturating_duration_since(toast.phase_started).as_secs_f32() * 1000.0;
                    if elapsed_ms >= TOAST_SLIDE_OUT_MS {
                        clear_now = true;
                        None
                    } else {
                        window.request_animation_frame();
                        Some((toast.message.clone(), toast.is_error, progress))
                    }
                }
            }
        } else {
            None
        };
        if clear_now {
            self.status_toast = None;
        }
        result
    }

    pub fn play_pause_morph_t(&self) -> f32 {
        self.play_pause_morph.value
    }

    pub fn sidebar_anim_t(&self) -> f32 {
        self.sidebar_anim.value
    }

    pub fn back_btn_anim_t(&self) -> f32 {
        self.back_btn_anim.value
    }

    pub fn playlist_action_btn_anim_t(&self) -> f32 {
        self.playlist_action_anim.value
    }

    fn set_play_pause_morph_target(&mut self, playing: bool) {
        self.play_pause_morph
            .set_target(if playing { 1.0 } else { 0.0 });
    }

    fn sync_back_btn_origin(&mut self) {
        self.back_btn_origin_folder_id = self
            .selected_folder_id
            .clone()
            .filter(|fid| self.library.folder_exists(fid));
    }

    fn set_back_btn_target(&mut self, visible: bool) {
        self.back_btn_anim
            .set_target(if visible { 1.0 } else { 0.0 });
    }

    fn reset_back_btn_hidden(&mut self) {
        self.back_btn_anim.snap(0.0);
    }

    fn sync_playlist_action_btn_for_selected(&mut self, animate: bool) {
        let action = self.selected_playlist().map(|pl| {
            if pl.is_youtube_imported() {
                SidebarPlaylistAction::SyncYoutube {
                    playlist_id: pl.id.clone(),
                }
            } else {
                SidebarPlaylistAction::AddVideo {
                    playlist_id: pl.id.clone(),
                }
            }
        });
        let visible = action.is_some();
        if let Some(act) = action {
            self.sidebar_playlist_action = Some(act);
        }
        let v = if visible { 1.0 } else { 0.0 };
        if animate {
            self.playlist_action_anim.set_target(v);
        } else {
            self.playlist_action_anim.snap(v);
        }
    }

    fn set_playlist_action_btn_target(&mut self, visible: bool) {
        self.playlist_action_anim
            .set_target(if visible { 1.0 } else { 0.0 });
    }

    fn reset_playlist_action_btn_hidden(&mut self) {
        self.playlist_action_anim.snap(0.0);
    }

    fn step_ui_animations(&mut self, window: &Window) {
        let player_normal = self.screen == Screen::Player && !self.app_fullscreen;
        let sidebar_visible = matches!(
            self.screen,
            Screen::Dashboard | Screen::Playlists | Screen::PlaylistDetail
        );
        let sidebar_was_animating = self.sidebar_anim.started.is_some();
        self.play_pause_morph
            .step(window, PLAY_PAUSE_MORPH_MS, true, player_normal);
        self.sidebar_anim
            .step(window, SIDEBAR_ANIM_MS, false, sidebar_visible);
        if sidebar_was_animating
            && self.sidebar_anim.started.is_none()
            && self.active_tooltip == Some(AppTooltipTarget::SidebarRail)
        {
            self.active_tooltip = None;
            self.active_tooltip_custom = None;
            self.grid_tooltip_btn_bounds = None;
        }
        self.back_btn_anim
            .step(window, BACK_BTN_ANIM_MS, false, sidebar_visible);
        self.playlist_action_anim
            .step(window, BACK_BTN_ANIM_MS, false, sidebar_visible);
    }

    pub fn update_playlist_drag_target(
        &mut self,
        target: Option<(String, PlaylistDropSide)>,
        cx: &mut Context<Self>,
    ) {
        if self.playlist_drag_target != target {
            self.playlist_drag_target = target;
            cx.notify();
        }
    }

    pub fn reorder_playlist_relative(
        &mut self,
        from_id: &str,
        to_id: &str,
        side: PlaylistDropSide,
        cx: &mut Context<Self>,
    ) {
        self.playlist_drag_target = None;
        if from_id == to_id {
            cx.notify();
            return;
        }
        if self.selected_folder_id.is_none()
            && self.library.playlist_sort_mode != PlaylistSortMode::Manual
        {
            // Materialize current sorted order into manual order first, then apply drag-drop reorder
            let ordered = self.library.ordered_playlist_indices();
            let reordered: Vec<Playlist> = ordered
                .into_iter()
                .map(|i| self.library.playlists[i].clone())
                .collect();
            self.library.playlists = reordered;
            self.library.playlist_sort_mode = PlaylistSortMode::Manual;
        }
        if self
            .library
            .reorder_playlist_relative(from_id, to_id, side)
        {
            self.save_library_silent();
        }
        cx.notify();
    }

    pub fn start_playback(
        &mut self,
        playlist_id: &str,
        video_index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Flush watch time & save current video's timestamp before switching to another video
        self.flush_watch_time(false, false, Some(cx));
        self.watch_accum_secs = 0.0;
        self.persist_current_timestamp(false);

        let (playlist_name, video_id, video_title, channel_name, start_seconds, saved_duration) = {
            let Some(pl) = self
                .library
                .playlists
                .iter_mut()
                .find(|p| p.id == playlist_id)
            else {
                return;
            };
            if video_index >= pl.videos.len() {
                return;
            }
            pl.last_played_index = Some(video_index);
            let pl_name = pl.name.clone();
            let vid = &pl.videos[video_index];
            let is_live = vid.is_live_stream();
            (
                pl_name,
                vid.video_id.clone(),
                vid.title.clone(),
                vid.channel.clone(),
                if is_live {
                    0.0
                } else {
                    vid.effective_resume_seconds()
                },
                if is_live {
                    0.0
                } else {
                    vid.duration_seconds.unwrap_or(0) as f64
                },
            )
        };

        // Record video start in SQLite watch history asynchronously
        let start_event = WatchActivityUpdate {
            playlist_id: Some(playlist_id.to_string()),
            playlist_name,
            video_id: video_id.clone(),
            title: video_title,
            channel: channel_name.clone(),
            delta_seconds: 0,
            started: true,
            completed: false,
        };
        cx.background_executor()
            .spawn(async move {
                record_watch_activity(&start_event);
            })
            .detach();

        if self.selected_playlist_id.as_deref() != Some(playlist_id) {
            self.clear_playlist_image_cache(cx);
        }
        self.selected_playlist_id = Some(playlist_id.to_string());
        self.library.selected_playlist_id = self.selected_playlist_id.clone();
        self.save_library_silent();
        self.playback = Some(PlaybackSession {
            playlist_id: playlist_id.to_string(),
            video_index,
        });
        self.cancel_idle_pause_return();
        self.screen = Screen::Player;
        window.focus(&self.focus_handle, cx);
        self.playback_position = start_seconds;
        self.playback_duration = saved_duration;
        self.playback_buffered = 0.0;
        self.seek_dragging = false;
        self.seek_hover_ratio = None;
        self.auto_marked_current = false;
        self.player_state_label = "buffering".to_string();
        self.current_quality = self.library.preferred_quality.clone();
        self.available_qualities.clear();
        self.quality_menu_open = false;
        self.sync_quality_menu_surface();

        if self.drawer_open {
            self.scroll_drawer_to_active();
        }

        self.ensure_embedded_player(window);
        if let Some(player) = self.embedded_player.as_ref() {
            player.load_video(&video_id, start_seconds);
        }
        self.sync_fullscreen_meta();

        self.prefetch_channel_avatar(&video_id, &channel_name, cx);
        self.prefetch_selected_thumbnails(cx);
        cx.notify();
    }

    fn prefetch_channel_avatar(&mut self, video_id: &str, channel: &str, cx: &mut Context<Self>) {
        if channel.trim().is_empty() {
            return;
        }
        let key = channel_avatar_cache_key(channel);
        if cached_thumbnail_if_exists(&key).is_some() || self.thumbnail_inflight.contains(&key) {
            return;
        }
        self.thumbnail_inflight.insert(key.clone());
        let vid = video_id.to_string();
        cx.spawn(async move |weak, cx| {
            let k_bg = key.clone();
            let ok = cx
                .background_executor()
                .spawn(async move { ensure_channel_avatar_cached(&vid, &k_bg).is_some() })
                .await;
            let _ = weak.update(cx, |this, cx| {
                this.thumbnail_inflight.remove(&key);
                if ok {
                    if this.screen == Screen::Player {
                        this.sync_fullscreen_meta();
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn play_next_video(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pb) = self.playback.clone() else {
            return;
        };
        let total = self
            .library
            .playlists
            .iter()
            .find(|p| p.id == pb.playlist_id)
            .map(|p| p.videos.len())
            .unwrap_or(0);
        if total == 0 {
            return;
        }

        let next_idx = if pb.video_index + 1 < total {
            pb.video_index + 1
        } else if self.library.loop_playlist {
            0
        } else {
            return;
        };

        self.start_playback(&pb.playlist_id, next_idx, window, cx);
    }

    pub fn play_previous_video(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pb) = self.playback.clone() else {
            return;
        };
        let total = self
            .library
            .playlists
            .iter()
            .find(|p| p.id == pb.playlist_id)
            .map(|p| p.videos.len())
            .unwrap_or(0);
        if total == 0 {
            return;
        }

        let prev_idx = if pb.video_index > 0 {
            pb.video_index - 1
        } else if self.library.loop_playlist {
            total - 1
        } else {
            return;
        };

        self.start_playback(&pb.playlist_id, prev_idx, window, cx);
    }

    pub fn toggle_play_pause(&mut self, cx: &mut Context<Self>) {
        if let Some(player) = self.embedded_player.as_ref() {
            player.toggle_play();
            let next_playing = self.play_pause_morph.target < 0.5;
            self.set_play_pause_morph_target(next_playing);
        }
        cx.notify();
    }

    pub fn reload_player(&mut self) {
        self.cancel_idle_pause_return();
        if let Some(player) = self.embedded_player.as_ref() {
            player.reload_current();
        }
    }

    pub fn set_volume(&mut self, volume: u8, save_now: bool, cx: &mut Context<Self>) {
        let clamped = volume.min(100);
        self.library.volume = clamped;
        self.library.muted = clamped == 0;
        if let Some(player) = self.embedded_player.as_ref() {
            player.set_volume(self.library.volume, self.library.muted);
        }
        if save_now {
            self.save_library_silent();
        }
        cx.notify();
    }

    pub fn adjust_volume(&mut self, delta: i32, cx: &mut Context<Self>) {
        let base = if self.library.muted {
            0
        } else {
            self.library.volume as i32
        };
        let next = (base + delta).clamp(0, 100) as u8;
        self.set_volume(next, true, cx);
    }

    pub fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        if self.library.muted || self.library.volume == 0 {
            self.library.muted = false;
            if self.library.volume == 0 {
                self.library.volume = 50;
            }
        } else {
            self.library.muted = true;
        }
        if let Some(player) = self.embedded_player.as_ref() {
            player.set_volume(self.library.volume, self.library.muted);
        }
        self.save_library_silent();
        cx.notify();
    }

    pub fn set_volume_from_mouse_x(&mut self, mouse_x: Pixels, save_now: bool, cx: &mut Context<Self>) {
        let Some(bounds) = self.volume_slider_bounds.get() else {
            return;
        };
        let width = f32::from(bounds.size.width);
        if width <= 1.0 {
            return;
        }
        let ratio = ((f32::from(mouse_x) - f32::from(bounds.origin.x)) / width).clamp(0.0, 1.0);
        let vol = (ratio * 100.0).round() as u8;
        self.set_volume(vol, save_now, cx);
    }

    pub fn seek_to(&mut self, seconds: f64, cx: &mut Context<Self>) {
        if self.is_current_video_live() || self.playback_duration <= 0.5 {
            return;
        }
        let clamped = seconds.clamp(0.0, self.playback_duration);
        self.playback_position = clamped;
        self.update_current_video_timestamp(clamped, self.playback_duration);
        if self.player_state_label == "paused" && self.screen == Screen::Player {
            self.schedule_idle_pause_return(cx);
        }
        if let Some(player) = self.embedded_player.as_ref() {
            player.seek_to(clamped);
        }
        cx.notify();
    }

    pub fn seek_by_delta(&mut self, delta: f64, cx: &mut Context<Self>) {
        if self.is_current_video_live() || self.playback_duration <= 0.5 {
            return;
        }
        let target = (self.playback_position + delta).clamp(0.0, self.playback_duration);
        self.seek_to(target, cx);
    }

    fn sync_seek_preview_surface(&self) {
        let Some(player) = self.embedded_player.as_ref() else {
            return;
        };
        if self.app_fullscreen || self.is_current_video_live() || self.playback_duration <= 0.5 {
            player.sync_webview_seek_preview(false, "", 0.0);
            return;
        }
        if let (Some(ratio), Some(bar), Some(stage)) = (
            self.seek_hover_ratio,
            self.seek_bar_bounds.get(),
            self.stage_bounds.get(),
        ) {
            let hover_x = f32::from(bar.origin.x) + f32::from(bar.size.width) * ratio;
            let stage_left = f32::from(stage.origin.x);
            let stage_right = stage_left + f32::from(stage.size.width);
            if hover_x >= stage_left && hover_x <= stage_right {
                let sec = (ratio as f64 * self.playback_duration).round() as u64;
                let label = crate::models::format_duration(sec);
                player.sync_webview_seek_preview(true, &label, hover_x - stage_left);
                return;
            }
        }
        player.sync_webview_seek_preview(false, "", 0.0);
    }

    pub fn update_seek_hover(&mut self, mouse_x: Pixels, cx: &mut Context<Self>) {
        let Some(bounds) = self.seek_bar_bounds.get() else {
            return;
        };
        let width = f32::from(bounds.size.width);
        if width <= 1.0 || self.playback_duration <= 0.5 {
            return;
        }
        let ratio = ((f32::from(mouse_x) - f32::from(bounds.origin.x)) / width).clamp(0.0, 1.0);
        self.seek_hover_ratio = Some(ratio);
        self.sync_seek_preview_surface();
        cx.notify();
    }

    pub fn clear_seek_hover(&mut self, cx: &mut Context<Self>) {
        if self.seek_hover_ratio.is_some() {
            self.seek_hover_ratio = None;
            self.sync_seek_preview_surface();
            cx.notify();
        }
    }

    pub fn seek_from_mouse_x(&mut self, mouse_x: Pixels, cx: &mut Context<Self>) {
        let Some(bounds) = self.seek_bar_bounds.get() else {
            return;
        };
        let width = f32::from(bounds.size.width);
        if width <= 1.0 || self.playback_duration <= 0.5 {
            return;
        }
        let ratio = ((f32::from(mouse_x) - f32::from(bounds.origin.x)) / width).clamp(0.0, 1.0);
        self.seek_hover_ratio = Some(ratio);
        let target = ratio as f64 * self.playback_duration;
        self.seek_to(target, cx);
        self.sync_seek_preview_surface();
    }

    pub fn reset_playlist_watched(&mut self, playlist_id: &str, cx: &mut Context<Self>) {
        let Some(pl) = self
            .library
            .playlists
            .iter_mut()
            .find(|p| p.id == playlist_id)
        else {
            return;
        };

        let cleared = pl.reset_watched();
        if cleared > 0 {
            if self
                .playback
                .as_ref()
                .map(|pb| pb.playlist_id.as_str())
                == Some(playlist_id)
            {
                self.playback_position = 0.0;
            }
            self.auto_marked_current = false;
            if self.video_filter == VideoFilter::Watched {
                self.video_filter = VideoFilter::All;
            }
            let s = t(self.lang());
            let msg = if cleared == 1 {
                s.toast_progress_reset_one.to_string()
            } else {
                fmt1(
                    s.toast_progress_reset_many_tpl,
                    "{count}",
                    &cleared.to_string(),
                )
            };
            self.set_status_banner(msg, false, cx);
            self.save_library_silent();
            cx.notify();
        }
    }

    pub fn update_video_drag_target(
        &mut self,
        target: Option<(String, PlaylistDropSide)>,
        cx: &mut Context<Self>,
    ) {
        if self.video_drag_target != target {
            self.video_drag_target = target;
            cx.notify();
        }
    }

    pub fn reorder_video_relative(
        &mut self,
        playlist_id: &str,
        from_video_id: &str,
        to_video_id: &str,
        side: PlaylistDropSide,
        cx: &mut Context<Self>,
    ) {
        self.video_drag_target = None;
        let Some(pl) = self
            .library
            .playlists
            .iter_mut()
            .find(|p| p.id == playlist_id)
        else {
            cx.notify();
            return;
        };

        let playing_vid_id = self.playback.as_ref().and_then(|pb| {
            if pb.playlist_id == playlist_id {
                pl.videos.get(pb.video_index).map(|v| v.id.clone())
            } else {
                None
            }
        });

        if pl.reorder_video_relative(from_video_id, to_video_id, side) {
            if let (Some(pb), Some(playing_id)) = (self.playback.as_mut(), playing_vid_id)
                && pb.playlist_id == playlist_id
                && let Some(new_idx) = pl.videos.iter().position(|v| v.id == playing_id)
            {
                pb.video_index = new_idx;
            }
            self.save_library_silent();
        }
        cx.notify();
    }

    fn update_current_video_timestamp(&mut self, current: f64, duration: f64) {
        let Some(pb) = self.playback.as_ref() else {
            return;
        };
        if let Some(pl) = self
            .library
            .playlists
            .iter_mut()
            .find(|p| p.id == pb.playlist_id)
            && let Some(vid) = pl.videos.get_mut(pb.video_index)
        {
            if vid.is_live_stream() {
                if vid.resume_position_seconds != 0.0 {
                    vid.resume_position_seconds = 0.0;
                    self.unsaved_changes.set(true);
                }
                return;
            }
            if duration > 1.0 && vid.duration_seconds.is_none() {
                vid.duration_seconds = Some(duration.round() as u64);
                vid.duration = crate::models::format_duration(duration.round() as u64);
                self.unsaved_changes.set(true);
            }
            let next_pos = if duration > 10.0 && current >= (duration - 5.0) {
                0.0
            } else if current >= 2.0 {
                current.floor()
            } else {
                vid.resume_position_seconds
            };
            if (vid.resume_position_seconds - next_pos).abs() >= 0.5 {
                vid.resume_position_seconds = next_pos;
                self.unsaved_changes.set(true);
            }
        }
    }

    fn persist_current_timestamp(&mut self, save_now: bool) {
        let current = self.playback_position;
        let duration = self.playback_duration;
        if let Some(pb) = self.playback.as_ref()
            && let Some(pl) = self
                .library
                .playlists
                .iter_mut()
                .find(|p| p.id == pb.playlist_id)
            && let Some(vid) = pl.videos.get_mut(pb.video_index)
        {
            let next_pos = if vid.is_live_stream() || (duration > 10.0 && current >= (duration - 5.0))
            {
                0.0
            } else if current >= 2.0 {
                current.floor()
            } else {
                vid.resume_position_seconds
            };
            if (vid.resume_position_seconds - next_pos).abs() >= 0.5 {
                vid.resume_position_seconds = next_pos;
                self.unsaved_changes.set(true);
            }
        }
        if save_now && self.unsaved_changes.get() {
            self.save_library_silent();
        }
    }

    fn clear_current_timestamp(&mut self) {
        if let Some(pb) = self.playback.as_ref()
            && let Some(pl) = self
                .library
                .playlists
                .iter_mut()
                .find(|p| p.id == pb.playlist_id)
            && let Some(vid) = pl.videos.get_mut(pb.video_index)
        {
            vid.resume_position_seconds = 0.0;
            self.playback_position = 0.0;
            self.save_library_silent();
        }
    }

    fn mark_current_video_watched(&mut self, cx: &mut Context<Self>) {
        let Some(pb) = self.playback.as_ref() else {
            return;
        };
        if let Some(pl) = self
            .library
            .playlists
            .iter_mut()
            .find(|p| p.id == pb.playlist_id)
            && let Some(vid) = pl.videos.get_mut(pb.video_index)
            && !vid.is_live_stream()
            && !vid.watched
        {
            vid.watched = true;
            self.save_library_silent();
            let was_playing = self.watch_playing_since.is_some();
            self.flush_watch_time(true, false, Some(cx));
            if was_playing {
                self.watch_playing_since = Some(Instant::now());
            }
            cx.notify();
        }
    }

    pub fn toggle_video_watched(
        &mut self,
        playlist_id: &str,
        video_item_id: &str,
        cx: &mut Context<Self>,
    ) {
        if let Some(pl) = self
            .library
            .playlists
            .iter_mut()
            .find(|p| p.id == playlist_id)
            && let Some(vid) = pl.videos.iter_mut().find(|v| v.id == video_item_id)
            && !vid.is_live_stream()
        {
            vid.watched = !vid.watched;
            self.save_library_silent();
            cx.notify();
        }
    }

    pub fn remove_video(
        &mut self,
        playlist_id: &str,
        video_item_id: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(pl) = self
            .library
            .playlists
            .iter_mut()
            .find(|p| p.id == playlist_id)
        else {
            return;
        };

        if let Some(pos) = pl.videos.iter().position(|v| v.id == video_item_id) {
            pl.videos.remove(pos);
            if let Some(pb) = self.playback.as_mut()
                && pb.playlist_id == playlist_id
            {
                if pl.videos.is_empty() {
                    self.playback = None;
                } else if pb.video_index >= pl.videos.len() {
                    pb.video_index = pl.videos.len() - 1;
                }
            }
            self.save_library_silent();
            self.prune_unused_thumbnails(cx);
            cx.notify();
        }
    }

    pub fn delete_playlist(&mut self, playlist_id: &str, cx: &mut Context<Self>) {
        self.library.playlists.retain(|p| p.id != playlist_id);
        if self.selected_playlist_id.as_deref() == Some(playlist_id) {
            self.selected_playlist_id = self.library.playlists.first().map(|p| p.id.clone());
            self.library.selected_playlist_id = self.selected_playlist_id.clone();
            if self.screen == Screen::PlaylistDetail {
                self.screen = Screen::Playlists;
            }
        }
        if self
            .playback
            .as_ref()
            .map(|pb| pb.playlist_id.as_str())
            == Some(playlist_id)
        {
            self.cancel_idle_pause_return();
            self.playback = None;
            if let Some(player) = self.embedded_player.as_ref() {
                player.pause_and_suspend();
            }
            self.screen = Screen::Playlists;
        }
        self.save_library_silent();
        self.clear_playlist_image_cache(cx);
        self.covers_image_cache.update(cx, |cache, cx| cache.clear(cx));
        self.prune_unused_thumbnails(cx);
        cx.notify();
    }

    // --- Sidebar & Folder Management ---

    pub fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_open = !self.sidebar_open;
        self.library.sidebar_open = self.sidebar_open;
        self.sidebar_anim
            .set_target(if self.sidebar_open { 1.0 } else { 0.0 });
        self.clear_tooltip(cx);
        self.save_library_silent();
        cx.notify();
    }

    pub fn select_folder(&mut self, folder_id: Option<String>, cx: &mut Context<Self>) {
        let validated = folder_id.filter(|fid| self.library.folder_exists(fid));
        let folder_changed = self.selected_folder_id != validated;
        if folder_changed {
            self.selected_folder_id = validated;
            self.cancel_scroll_animation();
            self.playlists_scroll_handle
                .set_offset(gpui::point(px(0.0), px(0.0)));
        }
        if self.screen != Screen::Playlists {
            self.clear_tooltip(cx);
            self.open_playlists_screen(cx);
        } else if folder_changed {
            self.clear_tooltip(cx);
            cx.notify();
        }
    }

    pub fn set_modal_folder(&mut self, folder_id: Option<String>, cx: &mut Context<Self>) {
        let validated = folder_id.filter(|fid| self.library.folder_exists(fid));
        self.modal_folder_id = validated;
        self.modal_folder_dropdown_open = false;
        cx.notify();
    }

    pub fn toggle_modal_folder_dropdown(&mut self, cx: &mut Context<Self>) {
        self.modal_folder_dropdown_open = !self.modal_folder_dropdown_open;
        cx.notify();
    }

    pub fn close_modal_folder_dropdown(&mut self, cx: &mut Context<Self>) {
        if self.modal_folder_dropdown_open {
            self.modal_folder_dropdown_open = false;
            cx.notify();
        }
    }

    pub fn update_folder_drag_target(
        &mut self,
        target: Option<(String, PlaylistDropSide)>,
        cx: &mut Context<Self>,
    ) {
        if self.folder_drag_target != target {
            self.folder_drag_target = target;
            cx.notify();
        }
    }

    pub fn reorder_folder_relative(
        &mut self,
        from_id: &str,
        to_id: &str,
        side: PlaylistDropSide,
        cx: &mut Context<Self>,
    ) {
        self.folder_drag_target = None;
        if self.library.reorder_folder_relative(from_id, to_id, side) {
            self.save_library_silent();
        }
        cx.notify();
    }

    pub fn update_sidebar_drag_folder_target(
        &mut self,
        target: Option<Option<String>>,
        cx: &mut Context<Self>,
    ) {
        if self.sidebar_drag_folder_target != target {
            self.sidebar_drag_folder_target = target;
            cx.notify();
        }
    }

    pub fn move_playlist_to_folder(
        &mut self,
        playlist_id: &str,
        folder_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.playlist_drag_target = None;
        self.sidebar_drag_folder_target = None;
        let folder_name = folder_id
            .as_deref()
            .and_then(|fid| self.library.folders.iter().find(|f| f.id == fid))
            .map(|f| f.name.clone());
        if self.library.assign_playlist_folder(playlist_id, folder_id) {
            self.save_library_silent();
            let s = t(self.lang());
            let msg = match folder_name {
                Some(name) => fmt1(s.toast_moved_to_folder_tpl, "{name}", &name),
                None => s.toast_removed_from_folder.to_string(),
            };
            self.set_status_banner(msg, false, cx);
        }
        cx.notify();
    }

    // --- Modals ---

    pub fn open_create_playlist_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.hide_webview();
        self.modal_error = None;
        self.modal_folder_dropdown_open = false;
        self.modal_folder_id = self
            .selected_folder_id
            .clone()
            .filter(|fid| self.library.folder_exists(fid));
        let s = t(self.lang());
        self.active_modal = Some(ActiveModal::CreatePlaylist);
        self.modal_input_primary.update(cx, |inp, cx| {
            inp.use_indigo_accent = true;
            inp.placeholder = s.modal_create_playlist_placeholder_name.into();
            inp.clear(cx);
            window.focus(&inp.focus_handle, cx);
        });
        self.modal_input_secondary.update(cx, |inp, cx| {
            inp.use_indigo_accent = true;
            inp.placeholder = s.modal_create_playlist_placeholder_desc.into();
            inp.clear(cx);
        });
        cx.notify();
    }

    pub fn open_import_youtube_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.hide_webview();
        self.modal_error = None;
        self.modal_folder_dropdown_open = false;
        self.modal_folder_id = self
            .selected_folder_id
            .clone()
            .filter(|fid| self.library.folder_exists(fid));
        self.active_modal = Some(ActiveModal::ImportYoutubePlaylist);
        self.modal_input_primary.update(cx, |inp, cx| {
            inp.use_indigo_accent = false;
            inp.placeholder = "https://www.youtube.com/playlist?list=PL...".into();
            inp.clear(cx);
            window.focus(&inp.focus_handle, cx);
        });
        cx.notify();
    }

    pub fn open_add_video_modal(
        &mut self,
        playlist_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.hide_webview();
        self.modal_error = None;
        self.active_modal = Some(ActiveModal::AddVideo {
            playlist_id: playlist_id.to_string(),
        });
        self.modal_input_primary.update(cx, |inp, cx| {
            inp.use_indigo_accent = false;
            inp.placeholder = "https://www.youtube.com/watch?v=...".into();
            inp.clear(cx);
            window.focus(&inp.focus_handle, cx);
        });
        cx.notify();
    }

    pub fn open_edit_playlist_modal(
        &mut self,
        playlist_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (current_name, current_folder) = self
            .library
            .playlists
            .iter()
            .find(|p| p.id == playlist_id)
            .map(|p| (p.name.clone(), p.folder_id.clone()))
            .unwrap_or_default();

        self.hide_webview();
        self.modal_error = None;
        self.modal_folder_dropdown_open = false;
        self.modal_folder_id = current_folder.filter(|fid| self.library.folder_exists(fid));
        let s = t(self.lang());
        self.active_modal = Some(ActiveModal::EditPlaylist {
            playlist_id: playlist_id.to_string(),
        });
        self.modal_input_primary.update(cx, |inp, cx| {
            inp.use_indigo_accent = true;
            inp.placeholder = s.modal_edit_playlist_placeholder.into();
            inp.set_value(current_name, cx);
            window.focus(&inp.focus_handle, cx);
        });
        cx.notify();
    }

    pub fn open_create_folder_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let s = t(self.lang());
        self.hide_webview();
        self.modal_error = None;
        self.active_modal = Some(ActiveModal::CreateFolder);
        self.modal_input_primary.update(cx, |inp, cx| {
            inp.use_indigo_accent = true;
            inp.placeholder = s.modal_create_folder_placeholder.into();
            inp.clear(cx);
            window.focus(&inp.focus_handle, cx);
        });
        cx.notify();
    }

    pub fn open_rename_folder_modal(
        &mut self,
        folder_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let s = t(self.lang());
        let current_name = self
            .library
            .folders
            .iter()
            .find(|f| f.id == folder_id)
            .map(|f| f.name.clone())
            .unwrap_or_default();

        self.hide_webview();
        self.modal_error = None;
        self.active_modal = Some(ActiveModal::RenameFolder {
            folder_id: folder_id.to_string(),
        });
        self.modal_input_primary.update(cx, |inp, cx| {
            inp.use_indigo_accent = true;
            inp.placeholder = s.modal_rename_folder_placeholder.into();
            inp.set_value(current_name, cx);
            window.focus(&inp.focus_handle, cx);
        });
        cx.notify();
    }

    pub fn open_delete_folder_modal(&mut self, folder_id: &str, cx: &mut Context<Self>) {
        let Some(folder) = self.library.folders.iter().find(|f| f.id == folder_id) else {
            return;
        };
        let folder_name = folder.name.clone();
        let playlist_count = self.library.playlist_count_in_folder(folder_id);
        self.hide_webview();
        self.modal_error = None;
        self.active_modal = Some(ActiveModal::ConfirmDeleteFolder {
            folder_id: folder_id.to_string(),
            folder_name,
            playlist_count,
        });
        cx.notify();
    }

    pub fn open_edit_user_name_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let s = t(self.lang());
        let current = self.library.user_name.clone();
        self.hide_webview();
        self.modal_error = None;
        self.active_modal = Some(ActiveModal::EditUserName);
        self.modal_input_primary.update(cx, |inp, cx| {
            inp.use_indigo_accent = true;
            inp.placeholder = s.modal_edit_user_name_placeholder.into();
            inp.set_value(current, cx);
            window.focus(&inp.focus_handle, cx);
        });
        cx.notify();
    }

    pub fn open_options_modal(&mut self, cx: &mut Context<Self>) {
        if self.screen == Screen::Player {
            return;
        }
        self.clear_tooltip(cx);
        self.hide_webview();
        self.modal_error = None;
        self.options_draft = Some(OptionsDraft {
            active_tab: OptionsTab::General,
            language: self.library.language,
            theme: self.library.theme,
            lang_dropdown_open: false,
        });
        self.active_modal = Some(ActiveModal::Options);
        cx.notify();
    }

    pub fn set_options_tab(&mut self, tab: OptionsTab, cx: &mut Context<Self>) {
        if let Some(draft) = self.options_draft.as_mut()
            && (draft.active_tab != tab || draft.lang_dropdown_open)
        {
            draft.active_tab = tab;
            draft.lang_dropdown_open = false;
            self.options_scroll_handle
                .set_offset(gpui::point(px(0.0), px(0.0)));
            cx.notify();
        }
    }

    pub fn toggle_options_lang_dropdown(&mut self, cx: &mut Context<Self>) {
        if let Some(draft) = self.options_draft.as_mut() {
            draft.lang_dropdown_open = !draft.lang_dropdown_open;
            cx.notify();
        }
    }

    pub fn close_options_lang_dropdown(&mut self, cx: &mut Context<Self>) {
        if let Some(draft) = self.options_draft.as_mut()
            && draft.lang_dropdown_open
        {
            draft.lang_dropdown_open = false;
            cx.notify();
        }
    }

    pub fn update_options_draft_language(&mut self, language: AppLanguage, cx: &mut Context<Self>) {
        if let Some(draft) = self.options_draft.as_mut() {
            draft.language = language;
            draft.lang_dropdown_open = false;
            cx.notify();
        }
    }

    pub fn update_options_draft_theme(&mut self, theme: ThemeMode, cx: &mut Context<Self>) {
        if let Some(draft) = self.options_draft.as_mut() {
            draft.theme = theme;
            draft.lang_dropdown_open = false;
            Theme::set_mode(theme);
            if let Some(player) = self.embedded_player.as_ref() {
                player.set_theme(theme);
            }
            cx.notify();
        }
    }

    pub fn save_options_modal(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = self.options_draft.take() else {
            self.active_modal = None;
            cx.notify();
            return;
        };
        let lang_changed = self.library.language != draft.language;
        self.library.language = draft.language;
        self.library.theme = draft.theme;
        Theme::set_mode(self.library.theme);
        if let Some(player) = self.embedded_player.as_ref() {
            player.set_theme(self.library.theme);
            if lang_changed {
                player.set_language(self.library.language);
            }
        }
        self.active_modal = None;
        self.clear_tooltip(cx);
        if lang_changed {
            self.sync_fullscreen_meta();
            if self.screen == Screen::Dashboard {
                self.refresh_dashboard_stats(cx);
            }
        }
        self.save_library_silent();
        self.set_status_banner(t(self.library.language).toast_settings_saved, false, cx);
        cx.notify();
    }

    pub fn open_clear_history_modal(&mut self, cx: &mut Context<Self>) {
        self.hide_webview();
        self.modal_error = None;
        self.active_modal = Some(ActiveModal::ConfirmClearHistory);
        cx.notify();
    }

    pub fn open_delete_playlist_modal(&mut self, playlist_id: &str, cx: &mut Context<Self>) {
        let Some(pl) = self.library.playlists.iter().find(|p| p.id == playlist_id) else {
            return;
        };
        let playlist_name = pl.name.clone();
        let video_count = pl.total_count();
        self.hide_webview();
        self.modal_error = None;
        self.active_modal = Some(ActiveModal::ConfirmDeletePlaylist {
            playlist_id: playlist_id.to_string(),
            playlist_name,
            video_count,
        });
        cx.notify();
    }

    pub fn close_modal(&mut self, cx: &mut Context<Self>) {
        if self
            .active_modal
            .as_ref()
            .is_some_and(|m| matches!(m, ActiveModal::UpdateNotes | ActiveModal::Options))
            && self.update_downloading
        {
            return;
        }
        if matches!(self.active_modal, Some(ActiveModal::Options)) {
            Theme::set_mode(self.library.theme);
            if let Some(player) = self.embedded_player.as_ref() {
                player.set_theme(self.library.theme);
            }
            self.options_draft = None;
        }
        self.active_modal = None;
        self.modal_folder_id = None;
        self.modal_folder_dropdown_open = false;
        self.modal_error = None;
        cx.notify();
    }

    fn schedule_startup_update_check(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |weak, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1500))
                .await;
            let result = cx
                .background_executor()
                .spawn(async move { check_for_update() })
                .await;
            if let Ok(Some(release)) = result {
                let _ = weak.update(cx, |this, cx| {
                    this.update_available = Some(release);
                    this.update_banner_dismissed = false;
                    this.update_check_state = AppUpdateCheckState::UpdateAvailable;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn check_app_update_manual(&mut self, cx: &mut Context<Self>) {
        if self.update_downloading || self.update_check_state == AppUpdateCheckState::Checking {
            return;
        }
        self.update_error = None;
        self.update_check_state = AppUpdateCheckState::Checking;
        cx.notify();

        cx.spawn(async move |weak, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { check_for_update() })
                .await;
            let _ = weak.update(cx, |this, cx| {
                match result {
                    Ok(Some(release)) => {
                        this.update_available = Some(release);
                        this.update_banner_dismissed = false;
                        this.update_check_state = AppUpdateCheckState::UpdateAvailable;
                    }
                    Ok(None) => {
                        this.update_available = None;
                        this.update_check_state = AppUpdateCheckState::UpToDate;
                    }
                    Err(err) => {
                        this.update_check_state = AppUpdateCheckState::Error(
                            update_failed_label(this.lang(), &err.to_string()),
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn open_update_notes_modal(&mut self, cx: &mut Context<Self>) {
        if self.update_available.is_none() {
            return;
        }
        self.hide_webview();
        self.update_error = None;
        self.active_modal = Some(ActiveModal::UpdateNotes);
        cx.notify();
    }

    pub fn dismiss_update_banner(&mut self, cx: &mut Context<Self>) {
        if self.update_downloading {
            return;
        }
        self.update_banner_dismissed = true;
        cx.notify();
    }

    pub fn start_update_install(&mut self, cx: &mut Context<Self>) {
        if self.update_downloading {
            return;
        }
        let Some(info) = self.update_available.clone() else {
            return;
        };

        self.update_downloading = true;
        self.update_download_progress = 0.03;
        self.update_error = None;
        cx.notify();

        let progress_permille = Arc::new(AtomicU16::new(30));
        let poll_progress = Arc::clone(&progress_permille);
        let bg_progress = Arc::clone(&progress_permille);

        // Lightweight UI ticker that syncs live download progress into GPUI while active (0 CPU once finished)
        cx.spawn(async move |weak, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                let next = (poll_progress.load(Ordering::Relaxed).min(1000) as f32) / 1000.0;
                let keep_running = weak
                    .update(cx, |this, cx| {
                        if !this.update_downloading {
                            return false;
                        }
                        if (next - this.update_download_progress).abs() >= 0.004 {
                            this.update_download_progress = next;
                            cx.notify();
                        }
                        true
                    })
                    .unwrap_or(false);
                if !keep_running {
                    break;
                }
            }
        })
        .detach();

        cx.spawn(async move |weak, cx| {
            let download_res = cx
                .background_executor()
                .spawn(async move {
                    download_and_verify_installer(&info, move |p| {
                        let permille = (p.clamp(0.0, 1.0) * 1000.0).round() as u16;
                        bg_progress.store(permille, Ordering::Relaxed);
                    })
                })
                .await;

            let _ = weak.update(cx, |this, cx| {
                let lang = this.lang();
                match download_res {
                    Ok(installer_path) => {
                        this.update_download_progress = 1.0;
                        match launch_silent_installer(&installer_path) {
                            Ok(()) => {
                                // Flush library and close WebView2 cleanly before exiting so Inno Setup
                                // can replace VVP.exe immediately and auto-relaunch the new version.
                                this.persist_current_timestamp(false);
                                let _ = flush_library(&this.library, true);
                                this.unsaved_changes.set(false);
                                this.pause_and_hide_webview();
                                this.embedded_player = None;
                                cx.quit();
                            }
                            Err(_) => {
                                if let Some(parent) = installer_path.parent() {
                                    let _ = std::fs::remove_dir_all(parent);
                                }
                                this.update_downloading = false;
                                this.update_download_progress = 0.0;
                                this.update_error = Some(t(lang).updater_uac_cancelled.to_string());
                                cx.notify();
                            }
                        }
                    }
                    Err(err) => {
                        this.update_downloading = false;
                        this.update_download_progress = 0.0;
                        this.update_error = Some(update_failed_label(lang, &err.to_string()));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    pub fn submit_active_modal(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.busy_label.is_some() {
            return;
        }

        let Some(modal) = self.active_modal.clone() else {
            return;
        };

        let lang = self.lang();
        let s = t(lang);
        let primary = self.modal_input_primary.read(cx).text().trim().to_string();
        let secondary = self.modal_input_secondary.read(cx).text().trim().to_string();

        match modal {
            ActiveModal::CreatePlaylist => {
                if primary.is_empty() {
                    self.modal_error = Some(s.err_playlist_name_required.into());
                    cx.notify();
                    return;
                }
                let mut pl = Playlist::new_custom(primary, secondary);
                pl.folder_id = self
                    .modal_folder_id
                    .clone()
                    .filter(|fid| self.library.folder_exists(fid));
                let id = pl.id.clone();
                self.library.playlists.insert(0, pl);
                self.selected_playlist_id = Some(id.clone());
                self.library.selected_playlist_id = Some(id);
                self.screen = Screen::PlaylistDetail;
                self.sync_back_btn_origin();
                self.set_back_btn_target(true);
                self.sync_playlist_action_btn_for_selected(true);
                self.active_modal = None;
                self.modal_folder_id = None;
                self.modal_error = None;
                self.set_status_banner(s.toast_playlist_created, false, cx);
                self.save_library_silent();
                cx.notify();
            }
            ActiveModal::ConfirmDeletePlaylist {
                playlist_id,
                playlist_name,
                ..
            } => {
                self.active_modal = None;
                self.modal_folder_id = None;
                self.modal_error = None;
                self.delete_playlist(&playlist_id, cx);
                let msg = fmt1(s.toast_playlist_deleted_tpl, "{name}", &playlist_name);
                self.set_status_banner(msg, false, cx);
            }
            ActiveModal::EditPlaylist { playlist_id } => {
                if primary.is_empty() {
                    self.modal_error = Some(s.err_name_empty.into());
                    cx.notify();
                    return;
                }
                let target_folder = self
                    .modal_folder_id
                    .clone()
                    .filter(|fid| self.library.folder_exists(fid));
                if let Some(pl) = self
                    .library
                    .playlists
                    .iter_mut()
                    .find(|p| p.id == playlist_id)
                {
                    pl.name = primary;
                    pl.folder_id = target_folder;
                    self.save_library_silent();
                }
                self.active_modal = None;
                self.modal_folder_id = None;
                self.modal_error = None;
                cx.notify();
            }
            ActiveModal::CreateFolder => {
                if primary.is_empty() {
                    self.modal_error = Some(s.err_folder_name_required.into());
                    cx.notify();
                    return;
                }
                if self
                    .library
                    .folders
                    .iter()
                    .any(|f| f.name.eq_ignore_ascii_case(&primary))
                {
                    self.modal_error = Some(s.err_folder_exists.into());
                    cx.notify();
                    return;
                }
                let folder = PlaylistFolder::new(primary.clone());
                self.library.folders.push(folder);
                self.active_modal = None;
                self.modal_folder_id = None;
                self.modal_error = None;
                self.save_library_silent();
                let msg = fmt1(s.toast_folder_created_tpl, "{name}", &primary);
                self.set_status_banner(msg, false, cx);
                cx.notify();
            }
            ActiveModal::RenameFolder { folder_id } => {
                if primary.is_empty() {
                    self.modal_error = Some(s.err_folder_name_empty.into());
                    cx.notify();
                    return;
                }
                if self
                    .library
                    .folders
                    .iter()
                    .any(|f| f.id != folder_id && f.name.eq_ignore_ascii_case(&primary))
                {
                    self.modal_error = Some(s.err_folder_exists.into());
                    cx.notify();
                    return;
                }
                if let Some(folder) = self.library.folders.iter_mut().find(|f| f.id == folder_id) {
                    folder.name = primary;
                    self.save_library_silent();
                }
                self.active_modal = None;
                self.modal_folder_id = None;
                self.modal_error = None;
                cx.notify();
            }
            ActiveModal::ConfirmDeleteFolder {
                folder_id,
                folder_name,
                ..
            } => {
                self.library.delete_folder(&folder_id);
                if self.selected_folder_id.as_deref() == Some(folder_id.as_str()) {
                    self.selected_folder_id = None;
                }
                if self.back_btn_origin_folder_id.as_deref() == Some(folder_id.as_str()) {
                    self.back_btn_origin_folder_id = None;
                }
                self.active_modal = None;
                self.modal_folder_id = None;
                self.modal_error = None;
                self.save_library_silent();
                let msg = fmt1(s.toast_folder_deleted_tpl, "{name}", &folder_name);
                self.set_status_banner(msg, false, cx);
                cx.notify();
            }
            ActiveModal::ImportYoutubePlaylist => {
                if primary.is_empty() {
                    self.modal_error = Some(s.err_playlist_url_required.into());
                    cx.notify();
                    return;
                }
                let target_folder = self.modal_folder_id.clone();
                self.busy_label = Some(s.busy_loading_playlist.into());
                self.modal_error = None;
                cx.notify();

                cx.spawn(async move |weak, cx| {
                    let result = cx
                        .background_executor()
                        .spawn(async move { fetch_youtube_playlist(&primary) })
                        .await;

                    let _ = weak.update(cx, |this, cx| {
                        this.busy_label = None;
                        match result {
                            Ok(imported) => {
                                let count = imported.videos.len();
                                let mut pl = Playlist::new_youtube(
                                    imported.title,
                                    imported.description,
                                    imported.playlist_id,
                                    imported.source_url,
                                    imported.videos,
                                );
                                pl.cover_url = imported.cover_url;
                                pl.folder_id = target_folder
                                    .filter(|fid| this.library.folder_exists(fid));
                                let id = pl.id.clone();
                                this.library.playlists.insert(0, pl);
                                this.selected_playlist_id = Some(id.clone());
                                this.library.selected_playlist_id = Some(id);
                                if this.screen == Screen::PlaylistDetail {
                                    this.set_back_btn_target(false);
                                    this.set_playlist_action_btn_target(false);
                                }
                                this.screen = Screen::Playlists;
                                this.active_modal = None;
                                this.modal_folder_id = None;
                                this.modal_error = None;
                                let msg = fmt1(
                                    t(this.lang()).toast_youtube_imported_tpl,
                                    "{count}",
                                    &count.to_string(),
                                );
                                this.set_status_banner(msg, false, cx);
                                this.save_library_silent();
                                this.prefetch_all_playlist_covers(cx);
                            }
                            Err(err) => {
                                this.modal_error = Some(err.to_string());
                            }
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            ActiveModal::AddVideo { playlist_id } => {
                if primary.is_empty() {
                    self.modal_error = Some(s.err_video_url_required.into());
                    cx.notify();
                    return;
                }
                self.busy_label = Some(s.busy_loading_video.into());
                self.modal_error = None;
                cx.notify();

                cx.spawn(async move |weak, cx| {
                    let result = cx
                        .background_executor()
                        .spawn(async move { fetch_single_video(&primary) })
                        .await;

                    let _ = weak.update(cx, |this, cx| {
                        this.busy_label = None;
                        match result {
                            Ok(video) => {
                                let title = video.title.clone();
                                if let Some(pl) = this
                                    .library
                                    .playlists
                                    .iter_mut()
                                    .find(|p| p.id == playlist_id)
                                {
                                    pl.videos.push(video);
                                    this.save_library_silent();
                                }
                                this.active_modal = None;
                                this.modal_error = None;
                                let msg = fmt1(t(this.lang()).toast_video_added_tpl, "{title}", &title);
                                this.set_status_banner(msg, false, cx);
                                this.prefetch_selected_thumbnails(cx);
                            }
                            Err(err) => {
                                this.modal_error = Some(err.to_string());
                            }
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            ActiveModal::EditUserName => {
                let cleaned = primary.chars().take(40).collect::<String>();
                self.library.user_name = cleaned.trim().to_string();
                self.active_modal = None;
                self.modal_error = None;
                self.save_library_silent();
                self.set_status_banner(s.toast_name_saved, false, cx);
                cx.notify();
            }
            ActiveModal::ConfirmClearHistory => {
                self.active_modal = None;
                self.modal_error = None;
                self.dashboard_stats.recent_history.clear();
                self.set_status_banner(s.toast_history_cleared, false, cx);
                cx.notify();
                cx.spawn(async move |weak, cx| {
                    cx.background_executor()
                        .spawn(async move { clear_watch_history() })
                        .await;
                    let _ = weak.update(cx, |this, cx| {
                        this.refresh_dashboard_stats(cx);
                    });
                })
                .detach();
            }
            ActiveModal::UpdateNotes => {
                self.start_update_install(cx);
            }
            ActiveModal::Options => {
                self.save_options_modal(cx);
            }
        }
    }

    pub fn sync_youtube_playlist(&mut self, playlist_id: &str, cx: &mut Context<Self>) {
        if self.busy_label.is_some() {
            return;
        }
        let Some(source_url) = self
            .library
            .playlists
            .iter()
            .find(|p| p.id == playlist_id)
            .and_then(|p| match &p.source {
                PlaylistSource::YouTube { source_url, .. } => Some(source_url.clone()),
                PlaylistSource::Custom => None,
            })
        else {
            return;
        };

        let target_id = playlist_id.to_string();
        self.busy_label = Some(t(self.lang()).busy_syncing_playlist.into());
        self.clear_status_banner(cx);
        cx.notify();

        cx.spawn(async move |weak, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { fetch_youtube_playlist(&source_url) })
                .await;

            let _ = weak.update(cx, |this, cx| {
                this.busy_label = None;
                match result {
                    Ok(imported) => {
                        let count = imported.videos.len();
                        if let Some(pl) = this
                            .library
                            .playlists
                            .iter_mut()
                            .find(|p| p.id == target_id)
                        {
                            pl.cover_url = imported.cover_url;
                            pl.merge_synced_videos(imported.videos);
                            this.save_library_silent();
                        }
                        let msg = fmt1(
                            t(this.lang()).toast_synced_tpl,
                            "{count}",
                            &count.to_string(),
                        );
                        this.set_status_banner(msg, false, cx);
                        this.prune_unused_thumbnails(cx);
                        this.prefetch_selected_thumbnails(cx);
                    }
                    Err(err) => {
                        this.set_status_banner(err.to_string(), true, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn prune_unused_thumbnails(&self, cx: &mut Context<Self>) {
        let mut active_ids: HashSet<String> = self
            .library
            .playlists
            .iter()
            .flat_map(|pl| pl.videos.iter().map(|v| v.video_id.clone()))
            .collect();
        for pl in &self.library.playlists {
            if pl.cover_url.is_some() {
                active_ids.insert(pl.cover_cache_key());
            }
            for v in &pl.videos {
                if !v.channel.trim().is_empty() {
                    active_ids.insert(channel_avatar_cache_key(&v.channel));
                }
            }
        }
        cx.background_executor()
            .spawn(async move {
                prune_orphaned_thumbnails(&active_ids);
            })
            .detach();
    }

    fn spawn_cover_url_prefetch(
        &mut self,
        pending_covers: Vec<(String, String)>,
        cx: &mut Context<Self>,
    ) {
        if pending_covers.is_empty() {
            return;
        }
        for (key, _) in &pending_covers {
            self.thumbnail_inflight.insert(key.clone());
        }
        cx.spawn(async move |weak, cx| {
            for (key, url) in pending_covers {
                let k_bg = key.clone();
                let ok = cx
                    .background_executor()
                    .spawn(async move { ensure_url_image_cached(&k_bg, &url).is_some() })
                    .await;
                let alive = weak
                    .update(cx, |this, cx| {
                        this.thumbnail_inflight.remove(&key);
                        if ok {
                            if this.screen == Screen::Player {
                                this.sync_fullscreen_meta();
                            }
                            cx.notify();
                        }
                    })
                    .is_ok();
                if !alive {
                    break;
                }
            }
        })
        .detach();
    }

    fn prefetch_all_playlist_covers(&mut self, cx: &mut Context<Self>) {
        let mut pending: Vec<String> = Vec::new();
        let mut seen_pending: HashSet<&str> = HashSet::new();
        let mut pending_covers: Vec<(String, String)> = Vec::new();
        for pl in &self.library.playlists {
            if let Some(url) = pl.cover_url.as_ref() {
                let key = pl.cover_cache_key();
                if cached_thumbnail_if_exists(&key).is_none()
                    && !self.thumbnail_inflight.contains(&key)
                {
                    pending_covers.push((key, url.clone()));
                }
            }
            let cover_vid = pl
                .videos
                .get(pl.resume_video_index())
                .or_else(|| pl.videos.first())
                .map(|v| v.video_id.as_str());
            if let Some(vid) = cover_vid
                && cached_thumbnail_if_exists(vid).is_none()
                && !self.thumbnail_inflight.contains(vid)
                && seen_pending.insert(vid)
            {
                pending.push(vid.to_string());
            }
            if let Some(first_vid) = pl.videos.first().map(|v| v.video_id.as_str())
                && cached_thumbnail_if_exists(first_vid).is_none()
                && !self.thumbnail_inflight.contains(first_vid)
                && seen_pending.insert(first_vid)
            {
                pending.push(first_vid.to_string());
            }
        }
        self.spawn_cover_url_prefetch(pending_covers, cx);
        self.spawn_thumbnail_prefetch(pending, cx);
    }

    fn prefetch_selected_thumbnails(&mut self, cx: &mut Context<Self>) {
        let Some(pl) = self.selected_playlist() else {
            return;
        };
        let mut pending_covers: Vec<(String, String)> = Vec::new();
        if let Some(url) = pl.cover_url.as_ref() {
            let key = pl.cover_cache_key();
            if cached_thumbnail_if_exists(&key).is_none() && !self.thumbnail_inflight.contains(&key)
            {
                pending_covers.push((key, url.clone()));
            }
        }
        let mut pending: Vec<String> = Vec::new();
        let mut seen_pending: HashSet<&str> = HashSet::new();
        for v in &pl.videos {
            let vid = v.video_id.as_str();
            if cached_thumbnail_if_exists(vid).is_none()
                && !self.thumbnail_inflight.contains(vid)
                && seen_pending.insert(vid)
            {
                pending.push(vid.to_string());
            }
        }

        self.spawn_cover_url_prefetch(pending_covers, cx);
        self.spawn_thumbnail_prefetch(pending, cx);
    }

    fn spawn_thumbnail_prefetch(&mut self, pending: Vec<String>, cx: &mut Context<Self>) {
        if pending.is_empty() {
            return;
        }

        for vid in &pending {
            self.thumbnail_inflight.insert(vid.clone());
        }

        // Download in concurrent batches of 6 using the pooled keep-alive HTTP client
        cx.spawn(async move |weak, cx| {
            for chunk in pending.chunks(6) {
                let batch: Vec<String> = chunk.to_vec();
                let tasks: Vec<_> = batch
                    .into_iter()
                    .map(|vid| {
                        let bg = cx.background_executor().clone();
                        bg.spawn(async move {
                            let ok = ensure_thumbnail_cached(&vid).is_some();
                            (vid, ok)
                        })
                    })
                    .collect();

                let mut any_fetched = false;
                let mut finished_ids = Vec::with_capacity(tasks.len());
                for task in tasks {
                    let (vid, ok) = task.await;
                    if ok {
                        any_fetched = true;
                    }
                    finished_ids.push(vid);
                }

                let alive = weak
                    .update(cx, |this, cx| {
                        for vid in finished_ids {
                            this.thumbnail_inflight.remove(&vid);
                        }
                        if any_fetched {
                            cx.notify();
                        }
                    })
                    .is_ok();
                if !alive {
                    break;
                }
            }
        })
        .detach();
    }
}

impl Drop for AppView {
    fn drop(&mut self) {
        self.ipc_queue.close();
        self.flush_watch_time(false, true, None);
        self.persist_current_timestamp(false);
        self.save_library_sync();
    }
}

impl Render for AppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !cx.has_active_drag() {
            if self.playlist_drag_target.is_some() {
                self.playlist_drag_target = None;
            }
            if self.folder_drag_target.is_some() {
                self.folder_drag_target = None;
            }
            if self.sidebar_drag_folder_target.is_some() {
                self.sidebar_drag_folder_target = None;
            }
            if self.video_drag_target.is_some() {
                self.video_drag_target = None;
            }
        }
        let lang = self.lang();
        let modal = render_modal_overlay(self, cx);
        let active_toast = self.step_toast_animation(window);
        self.step_ui_animations(window);
        let toast_overlay = render_toast_overlay(active_toast, self.busy_label.clone(), lang, cx);
        let update_banner = if !self.update_banner_dismissed
            && !self.app_fullscreen
            && matches!(
                self.screen,
                Screen::Dashboard | Screen::Playlists | Screen::PlaylistDetail
            )
        {
            self.update_available.as_ref().map(|info| {
                render_update_banner(
                    info,
                    self.update_downloading,
                    self.update_download_progress,
                    self.update_error.as_deref(),
                    lang,
                    cx,
                )
            })
        } else {
            None
        };
        let is_maximized = window.is_maximized();
        let is_any_drag_active =
            self.scrollbar_drag.is_some() || self.seek_dragging || self.volume_dragging;
        let weak_for_drag = cx.weak_entity();

        let titlebar_center = match self.screen {
            Screen::Dashboard => Some(TitlebarCenter::Dashboard),
            Screen::Playlists
                if !self.library.playlists.is_empty() || !self.library.folders.is_empty() =>
            {
                if let Some(folder) = self
                    .selected_folder_id
                    .as_deref()
                    .and_then(|fid| self.library.folders.iter().find(|f| f.id == fid))
                {
                    let count = self.library.playlist_count_in_folder(&folder.id);
                    Some(TitlebarCenter::Collection {
                        title: folder.name.clone(),
                        count,
                        is_folder: true,
                    })
                } else {
                    Some(TitlebarCenter::Collection {
                        title: t(lang).sidebar_all_playlists.to_string(),
                        count: self.library.playlists.len(),
                        is_folder: false,
                    })
                }
            }
            Screen::PlaylistDetail => self.selected_playlist().map(|pl| {
                TitlebarCenter::Collection {
                    title: pl.name.clone(),
                    count: pl.total_count(),
                    is_folder: false,
                }
            }),
            _ => None,
        };

        div()
            .id("app-root")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(Theme::bg_app())
            .text_color(Theme::text_primary())
            .flex()
            .flex_col()
            .overflow_hidden()
            // Window-global mouse capture while dragging scrollbar / seekbar / volume slider so
            // dragging continues smoothly even outside the window edge and releases cleanly anywhere.
            .when(is_any_drag_active, |d| {
                d.child(
                    canvas(
                        |_, _, _| {},
                        move |_, _, window, _cx| {
                            let weak_move = weak_for_drag.clone();
                            window.on_mouse_event(
                                move |evt: &MouseMoveEvent, phase, _window, cx| {
                                    if phase != DispatchPhase::Capture {
                                        return;
                                    }
                                    let _ = weak_move.update(cx, |this, cx| {
                                        if evt.pressed_button != Some(MouseButton::Left) {
                                            this.finish_active_drags(cx);
                                            return;
                                        }
                                        if let Some(drag) = this.scrollbar_drag {
                                            this.drag_scrollbar_to(drag, evt.position.y, cx);
                                        } else if this.seek_dragging {
                                            this.seek_from_mouse_x(evt.position.x, cx);
                                        } else if this.volume_dragging {
                                            this.set_volume_from_mouse_x(evt.position.x, false, cx);
                                        }
                                    });
                                },
                            );

                            let weak_up = weak_for_drag.clone();
                            window.on_mouse_event(
                                move |evt: &MouseUpEvent, phase, _window, cx| {
                                    if phase != DispatchPhase::Capture
                                        || evt.button != MouseButton::Left
                                    {
                                        return;
                                    }
                                    let _ = weak_up.update(cx, |this, cx| {
                                        this.finish_active_drags(cx);
                                    });
                                },
                            );
                        },
                    )
                    .absolute()
                    .size_0(),
                )
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _evt: &gpui::MouseDownEvent, window, cx| {
                    if this.screen == Screen::Player && this.active_modal.is_none() {
                        window.focus(&this.focus_handle, cx);
                    }
                }),
            )
            .on_key_down(cx.listener(|this, evt: &KeyDownEvent, _window, cx| {
                if matches!(this.active_modal, Some(ActiveModal::Options))
                    && evt.keystroke.key.as_str() == "escape"
                {
                    this.close_modal(cx);
                    cx.stop_propagation();
                    return;
                }
                if this.screen != Screen::Player || this.active_modal.is_some() {
                    return;
                }
                let mods = &evt.keystroke.modifiers;
                if mods.control || mods.alt || mods.platform {
                    return;
                }
                let key = evt.keystroke.key.as_str();
                if key == "escape" && this.app_fullscreen {
                    this.set_app_fullscreen(false, cx);
                    cx.stop_propagation();
                } else if key.eq_ignore_ascii_case("f") {
                    this.toggle_app_fullscreen(cx);
                    cx.stop_propagation();
                } else if key == "space" {
                    this.toggle_play_pause(cx);
                    cx.stop_propagation();
                } else if key == "left" {
                    this.seek_by_delta(-5.0, cx);
                    cx.stop_propagation();
                } else if key == "right" {
                    this.seek_by_delta(5.0, cx);
                    cx.stop_propagation();
                } else if key.eq_ignore_ascii_case("m") {
                    this.toggle_mute(cx);
                    cx.stop_propagation();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _evt: &MouseUpEvent, _window, cx| {
                    this.finish_active_drags(cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _evt: &MouseUpEvent, _window, cx| {
                    this.finish_active_drags(cx);
                }),
            )
            // Sleek Custom Windows Titlebar (native drag, Aero Snap, Windows 11 Snap Layouts)
            .child(render_custom_titlebar(
                is_maximized,
                self.screen == Screen::Player && self.playback.is_some(),
                self.screen != Screen::Player,
                titlebar_center,
                cx,
            ))
            // Main App Viewport below Custom Titlebar
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .overflow_hidden()
                    .child(match self.screen {
                        Screen::Dashboard => render_dashboard_view(self, cx).into_any_element(),
                        Screen::Playlists => {
                            render_playlists_grid_view(self, window, cx).into_any_element()
                        }
                        Screen::PlaylistDetail => {
                            render_playlist_detail_view(self, window, cx).into_any_element()
                        }
                        Screen::Player => render_player_view(self, cx).into_any_element(),
                    })
                    .when(
                        self.screen != Screen::Player
                            && self.active_modal.is_none()
                            && self.active_tooltip == Some(AppTooltipTarget::Options),
                        |d| {
                            let s = t(lang);
                            d.child(
                                div()
                                    .absolute()
                                    .top(px(6.0))
                                    .right(px(148.0))
                                    .px(px(11.0))
                                    .py(px(7.0))
                                    .rounded(px(9.0))
                                    .bg(Theme::bg_surface_elevated())
                                    .border_1()
                                    .border_color(Theme::border_strong())
                                    .shadow_lg()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Theme::text_primary())
                                            .whitespace_nowrap()
                                            .child(s.titlebar_options_tooltip_title),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(Theme::text_secondary())
                                            .whitespace_nowrap()
                                            .child(s.titlebar_options_tooltip_sub),
                                    ),
                            )
                        },
                    )
                    .when_some(update_banner, |d, banner| d.child(banner))
                    .when_some(toast_overlay, |d, toast| d.child(toast))
                    .when_some(modal, |d, m| d.child(m)),
            )
    }
}

/// Compact, theme-aware progress bar shared by the floating update pill, the update notes modal,
/// and the Options -> Update tab while an installer download is in flight.
pub(crate) fn render_update_progress_bar(progress: f32, bar_width: Option<f32>) -> impl IntoElement {
    let clamped = progress.clamp(0.03, 1.0);
    let pct = (progress.clamp(0.0, 1.0) * 100.0).round() as u8;
    let track = div()
        .h(px(6.0))
        .rounded(px(999.0))
        .bg(Theme::surface_subtle())
        .overflow_hidden()
        .child(
            div()
                .h_full()
                .w(gpui::relative(clamped))
                .rounded(px(999.0))
                .bg(Theme::primary_indigo()),
        );

    div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .when(bar_width.is_none(), |d| d.w_full())
        .child(match bar_width {
            Some(w) => track.w(px(w)).flex_shrink_0(),
            None => track.flex_1().min_w(px(80.0)),
        })
        .child(
            div()
                .flex_shrink_0()
                .w(px(34.0))
                .text_right()
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(Theme::text_secondary())
                .child(format!("{pct}%")),
        )
}

fn render_update_banner(
    info: &UpdateReleaseInfo,
    downloading: bool,
    download_progress: f32,
    error: Option<&str>,
    lang: AppLanguage,
    cx: &mut Context<AppView>,
) -> impl IntoElement + use<> {
    let s = t(lang);
    let preview = release_notes_preview(&info.release_notes, lang);
    let size_label = format_bytes_mb(info.installer_size);
    let version_text = update_available_label(lang, &info.version);
    let sub_text = if let Some(err) = error {
        Some(err.to_string())
    } else if downloading {
        None
    } else if let Some(line) = preview {
        if size_label.is_empty() {
            Some(line)
        } else {
            Some(format!("{} • {}", line, size_label))
        }
    } else if !size_label.is_empty() {
        Some(update_ready_size_label(lang, &size_label))
    } else {
        Some(s.updater_ready.to_string())
    };

    div()
        .absolute()
        .top(px(14.0))
        .left_0()
        .right_0()
        .flex()
        .justify_center()
        .px(px(24.0))
        .child(
            div()
                .id("update-floating-banner")
                .occlude()
                .max_w(px(640.0))
                .px(px(14.0))
                .py(px(10.0))
                .rounded(px(14.0))
                .bg(Theme::bg_surface_elevated())
                .border_1()
                .border_color(if error.is_some() {
                    Theme::danger()
                } else {
                    Theme::primary_indigo_border()
                })
                .shadow_lg()
                .flex()
                .items_center()
                .gap(px(12.0))
                .child(
                    div()
                        .size(px(32.0))
                        .flex_shrink_0()
                        .rounded(px(10.0))
                        .bg(Theme::primary_indigo_soft())
                        .border_1()
                        .border_color(Theme::primary_indigo_border())
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(
                            "icons/sparkles.svg",
                            15.0,
                            Theme::primary_indigo_hover(),
                        )),
                )
                .child(
                    div()
                        .id("update-banner-open-notes")
                        .flex_1()
                        .min_w_0()
                        .cursor_pointer()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.open_update_notes_modal(cx);
                        }))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .text_color(Theme::text_primary())
                                .truncate()
                                .child(version_text),
                        )
                        .when_some(sub_text, |d, line| {
                            d.child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(if error.is_some() {
                                        Theme::danger()
                                    } else {
                                        Theme::text_secondary()
                                    })
                                    .truncate()
                                    .child(line),
                            )
                        }),
                )
                .child(if downloading {
                    div()
                        .flex_shrink_0()
                        .pl(px(4.0))
                        .flex()
                        .items_center()
                        .child(render_update_progress_bar(download_progress, Some(136.0)))
                        .into_any_element()
                } else {
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .id("update-banner-notes-btn")
                                .px(px(10.0))
                                .py(px(6.0))
                                .rounded(px(8.0))
                                .bg(Theme::bg_surface())
                                .border_1()
                                .border_color(Theme::border_subtle())
                                .hover(|s| {
                                    s.bg(Theme::bg_surface_hover())
                                        .border_color(Theme::border_hover())
                                })
                                .cursor_pointer()
                                .text_size(px(11.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(Theme::text_secondary())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.open_update_notes_modal(cx);
                                }))
                                .child("Release Notes"),
                        )
                        .child(
                            div()
                                .id("update-banner-install-btn")
                                .px(px(12.0))
                                .py(px(6.0))
                                .rounded(px(8.0))
                                .bg(Theme::primary_indigo())
                                .hover(|s| s.bg(Theme::primary_indigo_hover()))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.start_update_install(cx);
                                }))
                                .flex()
                                .items_center()
                                .gap(px(5.0))
                                .text_size(px(11.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(gpui::white())
                                .child(icon("icons/download.svg", 12.0, gpui::white()))
                                .child(s.common_update),
                        )
                        .child(
                            div()
                                .id("update-banner-dismiss-btn")
                                .size(px(26.0))
                                .rounded(px(7.0))
                                .hover(|s| s.bg(Theme::bg_surface_hover()))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.dismiss_update_banner(cx);
                                }))
                                .child(icon("icons/x.svg", 13.0, Theme::text_muted())),
                        )
                        .into_any_element()
                }),
        )
}

enum TitlebarCenter {
    Dashboard,
    Collection {
        title: String,
        count: usize,
        is_folder: bool,
    },
}

fn render_custom_titlebar(
    is_maximized: bool,
    show_reload: bool,
    show_options: bool,
    titlebar_center: Option<TitlebarCenter>,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    let seamless_sidebar = titlebar_center.is_some();
    div()
        .relative()
        .h(px(36.0))
        .w_full()
        .flex_shrink_0()
        .bg(Theme::bg_sidebar())
        .when(!seamless_sidebar, |d| {
            d.border_b_1().border_color(Theme::border_subtle())
        })
        .flex()
        .items_center()
        .justify_between()
        // Centered Title + optional Counter Pill inside Custom Titlebar (Dashboard, All Playlists, Folder, or Playlist)
        // Symmetrical 200px horizontal inset keeps it dead-center while never overlapping Options/Reload + Min/Max/Close controls
        // and without overriding the WindowControlArea::Drag bounds of the flex_1 drag region below.
        .when_some(titlebar_center, |d, center| {
            let content = match center {
                TitlebarCenter::Dashboard => div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(7.0))
                    .child(icon(
                        "icons/home.svg",
                        13.0,
                        Theme::primary_indigo_hover(),
                    ))
                    .child(
                        div()
                            .text_size(px(13.0))
                            .line_height(gpui::relative(1.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(Theme::text_primary())
                            .child("Dashboard"),
                    )
                    .into_any_element(),
                TitlebarCenter::Collection {
                    title,
                    count,
                    is_folder,
                } => div()
                    .max_w(px(460.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(8.0))
                    .when(is_folder, |row| {
                        row.child(icon(
                            "icons/folder.svg",
                            13.0,
                            Theme::primary_indigo_hover(),
                        ))
                    })
                    .child(
                        div()
                            .text_size(px(13.0))
                            .line_height(gpui::relative(1.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(Theme::text_primary())
                            .truncate()
                            .child(title),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .min_w(px(22.0))
                            .h(px(19.0))
                            .px(px(6.0))
                            .rounded(px(999.0))
                            .bg(Theme::primary_indigo_soft())
                            .border_1()
                            .border_color(Theme::primary_indigo_border())
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .line_height(gpui::relative(1.0))
                                    .pb(px(1.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Theme::primary_indigo_hover())
                                    .child(format!("{}", count)),
                            ),
                    )
                    .into_any_element(),
            };
            d.child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(200.0))
                    .right(px(200.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(content),
            )
        })
        // Draggable title region (native Windows drag, double-click maximize, Aero Snap)
        .child(
            div()
                .flex_1()
                .h_full()
                .px(px(12.0))
                .window_control_area(WindowControlArea::Drag)
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    img(APP_ICON_ASSET)
                        .size(px(18.0))
                        .rounded(px(4.5))
                        .object_fit(ObjectFit::Cover),
                )
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(Theme::text_secondary())
                        .child("Val's Video Player"),
                )
                .child(
                    div()
                        .px(px(6.0))
                        .py(px(1.5))
                        .rounded(px(999.0))
                        .bg(Theme::bg_surface_elevated())
                        .border_1()
                        .border_color(Theme::border_subtle())
                        .text_size(px(9.5))
                        .line_height(gpui::relative(1.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(Theme::text_muted())
                        .child(format!("v{}", CURRENT_VERSION)),
                ),
        )
        // Right Titlebar Actions: Video Reload (Player only) OR Options Gear Icon (hidden in Player) + vertical divider spacer
        .when(show_reload || show_options, |tb| {
            tb.child(
                div()
                    .h_full()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .when(show_reload, |d| {
                        d.child(
                            div()
                                .id("titlebar-reload-btn")
                                .group("grp-tb-reload")
                                .mt(px(1.0))
                                .size(px(28.0))
                                .rounded(px(6.0))
                                .hover(|s| s.bg(Theme::bg_surface_hover()))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .on_hover(cx.listener(|this, hovered, _, cx| {
                                    this.set_tooltip_hover(AppTooltipTarget::Reload, *hovered, cx);
                                }))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.clear_tooltip(cx);
                                    this.reload_player();
                                }))
                                .child(
                                    icon("icons/refresh.svg", 14.0, Theme::text_secondary())
                                        .group_hover("grp-tb-reload", |s| {
                                            s.text_color(Theme::text_primary())
                                        }),
                                ),
                        )
                    })
                    .when(show_options, |d| {
                        d.child(
                            div()
                                .id("titlebar-options-btn")
                                .group("grp-tb-options")
                                .mt(px(1.0))
                                .size(px(28.0))
                                .rounded(px(6.0))
                                .hover(|s| s.bg(Theme::bg_surface_hover()))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .on_hover(cx.listener(|this, hovered, _, cx| {
                                    this.set_tooltip_hover(
                                        AppTooltipTarget::Options,
                                        *hovered,
                                        cx,
                                    );
                                }))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.open_options_modal(cx);
                                }))
                                .child(
                                    icon("icons/settings.svg", 15.0, Theme::text_secondary())
                                        .group_hover("grp-tb-options", |s| {
                                            s.text_color(Theme::primary_indigo_hover())
                                        }),
                                ),
                        )
                    })
                    .child(
                        div()
                            .ml(px(2.0))
                            .mr(px(6.0))
                            .w(px(1.0))
                            .h(px(16.0))
                            .rounded(px(999.0))
                            .bg(Theme::border_strong()),
                    ),
            )
        })
        // Native Windows Window Control Buttons (Min / Max-Restore / Close)
        .child(
            div()
                .h_full()
                .flex()
                .items_center()
                .child(
                    div()
                        .id("win-ctrl-min")
                        .w(px(46.0))
                        .h_full()
                        .window_control_area(WindowControlArea::Min)
                        .hover(|s| s.bg(Theme::bg_surface_hover()))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon("icons/win-min.svg", 13.0, Theme::text_secondary())),
                )
                .child(
                    div()
                        .id("win-ctrl-max")
                        .w(px(46.0))
                        .h_full()
                        .window_control_area(WindowControlArea::Max)
                        .hover(|s| s.bg(Theme::bg_surface_hover()))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(
                            if is_maximized {
                                "icons/win-restore.svg"
                            } else {
                                "icons/win-max.svg"
                            },
                            12.0,
                            Theme::text_secondary(),
                        )),
                )
                .child(
                    div()
                        .id("win-ctrl-close")
                        .group("grp-win-close")
                        .w(px(46.0))
                        .h_full()
                        .window_control_area(WindowControlArea::Close)
                        .hover(|s| s.bg(Theme::yt_red()))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            icon("icons/x.svg", 13.0, Theme::text_secondary())
                                .group_hover("grp-win-close", |s| s.text_color(gpui::white())),
                        ),
                ),
        )
}

fn render_toast_overlay(
    status_toast: Option<(String, bool, f32)>,
    busy_label: Option<String>,
    lang: AppLanguage,
    cx: &mut Context<AppView>,
) -> Option<gpui::AnyElement> {
    if status_toast.is_none() && busy_label.is_none() {
        return None;
    }

    let mut stack = div()
        .absolute()
        .top(px(16.0))
        .right(px(0.0))
        .flex()
        .flex_col()
        .items_end()
        .gap(px(10.0));

    if let Some((msg, is_err, progress)) = status_toast {
        let p = progress.clamp(0.0, 1.0);
        // Smooth VSync-locked slide from off-screen right (-380px) to 18px inset
        let right_inset = -380.0 + 398.0 * p;
        let accent_color = if is_err {
            Theme::danger()
        } else {
            Theme::watched()
        };
        let badge_bg = if is_err {
            Theme::danger_soft()
        } else {
            Theme::watched_soft()
        };
        let border_col = if is_err {
            Theme::danger()
        } else {
            Theme::watched_border()
        };
        let s = t(lang);
        let heading = if is_err {
            s.common_error
        } else {
            s.common_notice
        };
        let icon_path = if is_err {
            "icons/x.svg"
        } else {
            "icons/check.svg"
        };

        stack = stack.child(
            div()
                .mr(px(right_inset))
                .max_w(px(360.0))
                .pl(px(10.0))
                .pr(px(12.0))
                .py(px(9.0))
                .rounded(px(999.0))
                .bg(Theme::bg_floating())
                .border_1()
                .border_color(border_col)
                .shadow_lg()
                .flex()
                .items_center()
                .gap(px(11.0))
                // Circular status icon badge
                .child(
                    div()
                        .size(px(30.0))
                        .flex_shrink_0()
                        .rounded(px(999.0))
                        .bg(badge_bg)
                        .border_1()
                        .border_color(border_col)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(icon_path, 14.0, accent_color)),
                )
                // Title + message
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(1.0))
                        .child(
                            div()
                                .text_size(px(11.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(accent_color)
                                .child(heading),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(Theme::text_primary())
                                .child(msg),
                        ),
                )
                // Circular dismiss button
                .child(
                    div()
                        .id("dismiss-toast")
                        .size(px(26.0))
                        .flex_shrink_0()
                        .rounded(px(999.0))
                        .cursor_pointer()
                        .hover(|s| s.bg(Theme::bg_surface_hover()))
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.clear_status_banner(cx);
                        }))
                        .child(icon("icons/x.svg", 12.0, Theme::text_muted())),
                ),
        );
    }

    if let Some(label) = busy_label {
        stack = stack.child(
            div()
                .mr(px(18.0))
                .max_w(px(360.0))
                .pl(px(10.0))
                .pr(px(16.0))
                .py(px(9.0))
                .rounded(px(999.0))
                .bg(Theme::bg_floating())
                .border_1()
                .border_color(Theme::info())
                .shadow_lg()
                .flex()
                .items_center()
                .gap(px(11.0))
                .child(
                    div()
                        .size(px(30.0))
                        .flex_shrink_0()
                        .rounded(px(999.0))
                        .bg(Theme::info_soft())
                        .border_1()
                        .border_color(Theme::info())
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon("icons/refresh.svg", 14.0, Theme::info())),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(1.0))
                        .child(
                            div()
                                .text_size(px(11.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(Theme::info())
                                .child(t(lang).common_please_wait),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(Theme::text_primary())
                                .child(label),
                        ),
                ),
        );
    }

    Some(stack.into_any_element())
}

