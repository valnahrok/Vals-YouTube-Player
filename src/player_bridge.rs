use crate::models::{AppLanguage, ThemeMode};
use anyhow::{Context, Result, anyhow};
use gpui::{Bounds, Pixels, Window};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde::Deserialize;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::ffi::c_void;
use std::fs;
use std::future::poll_fn;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Poll, Waker};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_COLOR, COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND_ALLOW,
    COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
    CreateCoreWebView2EnvironmentWithOptions, ICoreWebView2, ICoreWebView2_3, ICoreWebView2_19,
    ICoreWebView2Controller, ICoreWebView2Controller2, ICoreWebView2EnvironmentOptions,
    ICoreWebView2Settings4, ICoreWebView2Settings6,
};
use webview2_com::{
    AddScriptToExecuteOnDocumentCreatedCompletedHandler, CoreWebView2EnvironmentOptions,
    CreateCoreWebView2ControllerCompletedHandler, CreateCoreWebView2EnvironmentCompletedHandler,
    ExecuteScriptCompletedHandler, TrySuspendCompletedHandler, WebMessageReceivedEventHandler,
    take_pwstr,
};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_SHUTTINGDOWN};
use windows_core::{HSTRING, Interface, PCWSTR, PWSTR};

static SYSTEM_SHUTTING_DOWN: AtomicBool = AtomicBool::new(false);

/// Signals that Windows is ending the user session (shutdown / restart / logoff)
/// so WebView2 teardown skips spawning any helper cleanup process.
pub fn mark_system_shutting_down() {
    SYSTEM_SHUTTING_DOWN.store(true, Ordering::SeqCst);
}

fn is_system_shutting_down() -> bool {
    SYSTEM_SHUTTING_DOWN.load(Ordering::SeqCst)
        || unsafe { GetSystemMetrics(SM_SHUTTINGDOWN) != 0 }
}

const PLAYER_VIRTUAL_HOST: &str = "vvp.example";
const PLAYER_HOST_URL: &str = "https://vvp.example/index.html";

pub struct FullscreenMetaUpdate<'a> {
    pub title: &'a str,
    pub channel: &'a str,
    pub position_label: &'a str,
    pub avatar_path: Option<&'a Path>,
    pub has_prev: bool,
    pub has_next: bool,
    pub is_live: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PlayerIpcEvent {
    Ready,
    State { state: String },
    PlayIntent { playing: bool },
    Progress {
        current: f64,
        duration: f64,
        #[serde(default)]
        buffered: f64,
    },
    Quality { current: String, available: Vec<String> },
    ChannelAvatar { url: String },
    Live { is_live: bool },
    Volume { volume: u8, muted: bool },
    PrevVideo,
    NextVideo,
    ToggleAppFullscreen,
    ExitAppFullscreen,
    SelectQuality { quality: String },
    CloseQualityMenu,
    Error { code: i32 },
    InitError { message: String },
}

const MAX_QUEUED_IPC_EVENTS: usize = 256;

struct IpcQueueState {
    events: VecDeque<PlayerIpcEvent>,
    waker: Option<Waker>,
    closed: bool,
}

/// Event-driven async IPC queue bridging WebView2 COM callbacks to GPUI without polling timers.
/// When idle, the consumer task stays parked (`Poll::Pending`) with 0 CPU wakeups per second.
pub struct IpcEventQueue {
    state: Mutex<IpcQueueState>,
}

impl IpcEventQueue {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(IpcQueueState {
                events: VecDeque::new(),
                waker: None,
                closed: false,
            }),
        })
    }

    pub fn push(&self, evt: PlayerIpcEvent) {
        let waker = if let Ok(mut st) = self.state.lock() {
            while st.events.len() >= MAX_QUEUED_IPC_EVENTS {
                st.events.pop_front();
            }
            st.events.push_back(evt);
            st.waker.take()
        } else {
            None
        };
        if let Some(w) = waker {
            w.wake();
        }
    }

    pub fn close(&self) {
        let waker = if let Ok(mut st) = self.state.lock() {
            st.closed = true;
            st.waker.take()
        } else {
            None
        };
        if let Some(w) = waker {
            w.wake();
        }
    }

    pub async fn next_batch(&self) -> Option<Vec<PlayerIpcEvent>> {
        poll_fn(|cx| {
            let Ok(mut st) = self.state.lock() else {
                return Poll::Ready(None);
            };
            if !st.events.is_empty() {
                return Poll::Ready(Some(st.events.drain(..).collect()));
            }
            if st.closed {
                return Poll::Ready(None);
            }
            st.waker = Some(cx.waker().clone());
            Poll::Pending
        })
        .await
    }
}

struct FullscreenMetaState {
    title: String,
    channel: String,
    position_label: String,
    avatar_url: String,
    has_prev: bool,
    has_next: bool,
    is_live: bool,
}

struct WebViewInner {
    controller: Option<ICoreWebView2Controller>,
    webview: Option<ICoreWebView2>,
    page_ready: bool,
    visible: bool,
    desired_visible: bool,
    suspended: bool,
    suspend_requested: bool,
    last_rect: Option<(i32, i32, i32, i32)>,
    desired_rect: Option<(i32, i32, i32, i32)>,
    current_video_id: Option<String>,
    current_start_seconds: f64,
    volume: u8,
    muted: bool,
    preferred_quality: String,
    language: AppLanguage,
    theme: ThemeMode,
    app_fullscreen: bool,
    fullscreen_meta: Option<FullscreenMetaState>,
    last_seek_preview_sig: String,
    last_tooltip_sig: String,
    avatar_seq: u64,
    last_avatar_src: Option<PathBuf>,
    host_dir: PathBuf,
    user_data_dir: PathBuf,
}

impl Drop for WebViewInner {
    fn drop(&mut self) {
        if let Some(controller) = self.controller.take() {
            let _ = unsafe { controller.Close() };
        }
        self.webview = None;

        // Clean up ephemeral WebView2 temp folder (0 MB left behind after normal exit).
        // If Edge child processes still hold file locks for ~1s after Close(), schedule a hidden cleanup,
        // EXCEPT when Windows is shutting down / logging off (spawning cmd.exe during shutdown causes a
        // Windows 0xc0000142 error popup; stale temp dirs are cleaned on next app launch automatically).
        if self.user_data_dir.exists()
            && fs::remove_dir_all(&self.user_data_dir).is_err()
            && !is_system_shutting_down()
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            let cmd = format!(
                "ping 127.0.0.1 -n 3 >nul & rmdir /S /Q \"{}\"",
                self.user_data_dir.to_string_lossy()
            );
            let _ = Command::new("cmd.exe")
                .raw_arg(format!("/C \"{}\"", cmd))
                .creation_flags(CREATE_NO_WINDOW)
                .spawn();
        }
    }
}

impl WebViewInner {
    fn set_memory_target_low(&self, low: bool) {
        if let Some(webview) = self.webview.as_ref()
            && let Ok(wv19) = webview.cast::<ICoreWebView2_19>()
        {
            let level = if low {
                COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
            } else {
                COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
            };
            let _ = unsafe { wv19.SetMemoryUsageTargetLevel(level) };
        }
    }

    fn resume_if_needed(&mut self) {
        self.suspend_requested = false;
        self.set_memory_target_low(false);
        if self.suspended
            && let Some(webview) = self.webview.as_ref()
            && let Ok(wv3) = webview.cast::<ICoreWebView2_3>()
        {
            let _ = unsafe { wv3.Resume() };
            self.suspended = false;
        }
    }

    fn apply_bounds_and_visibility(&mut self) {
        if self.desired_visible
            && let Some((x, y, w, h)) = self.desired_rect
            && w > 10
            && h > 10
        {
            self.resume_if_needed();
            let Some(controller) = self.controller.as_ref() else {
                return;
            };
            if self.last_rect != Some((x, y, w, h)) {
                let rect = RECT {
                    left: x,
                    top: y,
                    right: x + w,
                    bottom: y + h,
                };
                if unsafe { controller.SetBounds(rect) }.is_ok() {
                    self.last_rect = Some((x, y, w, h));
                }
            }
            if !self.visible && unsafe { controller.SetIsVisible(true) }.is_ok() {
                self.visible = true;
            }
        } else if self.visible
            && let Some(controller) = self.controller.as_ref()
            && unsafe { controller.SetIsVisible(false) }.is_ok()
        {
            self.visible = false;
        }
    }

    fn execute_script(&self, js: &str) {
        if let Some(webview) = self.webview.as_ref() {
            let script = HSTRING::from(js);
            let handler = ExecuteScriptCompletedHandler::create(Box::new(|_, _| Ok(())));
            let _ = unsafe { webview.ExecuteScript(&script, &handler) };
        }
    }

    fn send_current_video_if_ready(&self) {
        if self.page_ready {
            self.send_language_if_ready();
            self.send_theme_if_ready();
            self.send_volume_if_ready();
            self.send_preferences_if_ready();
            if let Some(vid) = self.current_video_id.as_ref() {
                let start = self.current_start_seconds.max(0.0).floor() as u64;
                let script = format!(
                    "window.valPlayer && window.valPlayer.loadVideo('{}', {});",
                    vid, start
                );
                self.execute_script(&script);
            }
        }
    }

    fn send_language_if_ready(&self) {
        if self.page_ready {
            let script = format!(
                "window.valPlayer && window.valPlayer.setLanguage('{}');",
                self.language.js_code()
            );
            self.execute_script(&script);
        }
    }

    fn send_theme_if_ready(&self) {
        if self.page_ready {
            let script = format!(
                "window.valPlayer && window.valPlayer.setTheme('{}');",
                self.theme.js_code()
            );
            self.execute_script(&script);
        }
    }

    fn send_preferences_if_ready(&self) {
        if self.page_ready {
            let safe_q: String = self
                .preferred_quality
                .chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .collect();
            let q = if safe_q.is_empty() { "hd1080" } else { &safe_q };
            let script = format!(
                "window.valPlayer && window.valPlayer.setPreferredQuality('{}');",
                q
            );
            self.execute_script(&script);
        }
    }

    fn send_volume_if_ready(&self) {
        if self.page_ready {
            let script = format!(
                "window.valPlayer && window.valPlayer.setVolume({}, {});",
                self.volume.min(100),
                if self.muted { "true" } else { "false" }
            );
            self.execute_script(&script);
        }
    }
}

/// Non-blocking native Windows WebView2 player embedded into the GPUI window.
///
/// Crucially, initialization is 100% asynchronous via WebView2 COM completion handlers
/// (without `wait_with_pump`), so it never runs a nested Win32 message loop inside a GPUI
/// event callback and can never trigger re-entrant `RefCell` panics in GPUI.
#[derive(Clone)]
pub struct EmbeddedPlayer {
    inner: Rc<RefCell<WebViewInner>>,
}

impl EmbeddedPlayer {
    pub fn new(
        window: &Window,
        events: Arc<IpcEventQueue>,
        initial_volume: u8,
        initial_muted: bool,
        preferred_quality: &str,
        initial_language: AppLanguage,
        initial_theme: ThemeMode,
    ) -> Result<Self> {
        let handle = HasWindowHandle::window_handle(window)
            .map_err(|e| anyhow!("Konnte Window-Handle nicht abrufen: {}", e))?;

        let parent_hwnd = match handle.as_raw() {
            RawWindowHandle::Win32(win32) => HWND(win32.hwnd.get() as *mut c_void),
            _ => return Err(anyhow!("Nur Windows Win32-Fenster werden unterstützt")),
        };

        let user_data_dir = std::env::temp_dir().join(format!("VVP-WebView2-{}", std::process::id()));
        let host_dir = user_data_dir.join("host");
        fs::create_dir_all(&host_dir).context("Konnte Player-Host-Verzeichnis nicht erstellen")?;
        fs::write(host_dir.join("index.html"), PLAYER_HTML.as_bytes())
            .context("Konnte lokale Player-HTML-Datei nicht schreiben")?;
        let user_data_hstring = HSTRING::from(user_data_dir.as_os_str());

        let safe_pref_q: String = preferred_quality
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect();
        let pref_q = if safe_pref_q.is_empty() {
            "hd1080".to_string()
        } else {
            safe_pref_q
        };

        let inner = Rc::new(RefCell::new(WebViewInner {
            controller: None,
            webview: None,
            page_ready: false,
            visible: false,
            desired_visible: false,
            suspended: false,
            suspend_requested: false,
            last_rect: None,
            desired_rect: None,
            current_video_id: None,
            current_start_seconds: 0.0,
            volume: initial_volume.min(100),
            muted: initial_muted,
            preferred_quality: pref_q.clone(),
            language: initial_language,
            theme: initial_theme,
            app_fullscreen: false,
            fullscreen_meta: None,
            last_seek_preview_sig: String::new(),
            last_tooltip_sig: String::new(),
            avatar_seq: 0,
            last_avatar_src: None,
            host_dir: host_dir.clone(),
            user_data_dir,
        }));

        let options = CoreWebView2EnvironmentOptions::default();
        unsafe {
            options.set_additional_browser_arguments(concat!(
                "--autoplay-policy=no-user-gesture-required ",
                "--disable-background-networking ",
                "--disable-component-update ",
                "--disable-sync ",
                "--no-first-run ",
                "--disable-default-apps ",
                "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,Translate,OptimizationHints,MediaRouter ",
                "--disk-cache-size=33554432 ",
                "--media-cache-size=16777216 ",
                "--js-flags=--max-old-space-size=128"
            ).to_string());
        }
        let env_options: ICoreWebView2EnvironmentOptions = options.into();

        let inner_for_env = Rc::clone(&inner);
        let events_for_env = Arc::clone(&events);
        let host_dir_for_env = host_dir;
        let pref_q_for_env = pref_q;

        let env_handler = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(
            move |error_code, environment| {
                if let Err(err) = error_code {
                    push_init_error(&events_for_env, format!("WebView2 Umgebung fehlgeschlagen: {}", err));
                    return Ok(());
                }
                let Some(environment) = environment else {
                    push_init_error(&events_for_env, "WebView2 Umgebung konnte nicht erstellt werden.".into());
                    return Ok(());
                };

                let inner_for_ctrl = Rc::clone(&inner_for_env);
                let events_for_ctrl = Arc::clone(&events_for_env);
                let host_dir_for_ctrl = host_dir_for_env.clone();
                let pref_q_for_ctrl = pref_q_for_env.clone();

                let ctrl_handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
                    move |ctrl_err, controller| {
                        if let Err(err) = ctrl_err {
                            push_init_error(
                                &events_for_ctrl,
                                format!("WebView2 Controller fehlgeschlagen: {}", err),
                            );
                            return Ok(());
                        }
                        let Some(controller) = controller else {
                            push_init_error(
                                &events_for_ctrl,
                                "WebView2 Controller konnte nicht erstellt werden.".into(),
                            );
                            return Ok(());
                        };

                        // Set dark background color so there is no white flash
                        if let Ok(ctrl2) = controller.cast::<ICoreWebView2Controller2>() {
                            let _ = unsafe {
                                ctrl2.SetDefaultBackgroundColor(COREWEBVIEW2_COLOR {
                                    R: 10,
                                    G: 10,
                                    B: 14,
                                    A: 255,
                                })
                            };
                        }

                        let webview = match unsafe { controller.CoreWebView2() } {
                            Ok(wv) => wv,
                            Err(err) => {
                                push_init_error(
                                    &events_for_ctrl,
                                    format!("CoreWebView2 konnte nicht abgerufen werden: {}", err),
                                );
                                return Ok(());
                            }
                        };

                        // Disable unneeded browser chrome quirks & background form services
                        if let Ok(settings) = unsafe { webview.Settings() } {
                            let _ = unsafe { settings.SetAreDefaultContextMenusEnabled(false) };
                            let _ = unsafe { settings.SetIsStatusBarEnabled(false) };
                            let _ = unsafe { settings.SetIsZoomControlEnabled(false) };
                            if let Ok(settings4) = settings.cast::<ICoreWebView2Settings4>() {
                                let _ = unsafe { settings4.SetIsGeneralAutofillEnabled(false) };
                                let _ = unsafe { settings4.SetIsPasswordAutosaveEnabled(false) };
                            }
                            if let Ok(settings6) = settings.cast::<ICoreWebView2Settings6>() {
                                let _ = unsafe { settings6.SetIsSwipeNavigationEnabled(false) };
                            }
                        }

                        // Register WebMessageReceived IPC handler (JS -> Rust)
                        let events_for_ipc = Arc::clone(&events_for_ctrl);
                        let mut token = 0i64;
                        let msg_handler = WebMessageReceivedEventHandler::create(Box::new(
                            move |_, args| {
                                let Some(args) = args else {
                                    return Ok(());
                                };
                                let mut raw = PWSTR::null();
                                if unsafe { args.TryGetWebMessageAsString(&mut raw) }.is_ok() {
                                    let body = take_pwstr(raw);
                                    if let Ok(evt) = serde_json::from_str::<PlayerIpcEvent>(&body) {
                                        events_for_ipc.push(evt);
                                    }
                                }
                                Ok(())
                            },
                        ));
                        let _ = unsafe { webview.add_WebMessageReceived(&msg_handler, &mut token) };

                        // Inject same-origin YouTube embed frame controller (pre-seeds 1080p + keeps captions off at document_start)
                        let bootstrap = format!(
                            "window.__VAL_INIT_QUALITY = '{}';\n{}",
                            pref_q_for_ctrl,
                            YOUTUBE_FRAME_QUALITY_SCRIPT
                        );
                        let frame_js = HSTRING::from(bootstrap);
                        let script_handler =
                            AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(
                                |_, _| Ok(()),
                            ));
                        let _ = unsafe {
                            webview
                                .AddScriptToExecuteOnDocumentCreated(&frame_js, &script_handler)
                        };

                        // Map our ephemeral player folder to an HTTPS virtual hostname (https://vvp.example)
                        // so YouTube receives a valid HTTPS Referer/origin (preventing Error 150/153 on videos
                        // that reject HTTP or .local origins).
                        if let Ok(wv3) = webview.cast::<ICoreWebView2_3>() {
                            let host_name = HSTRING::from(PLAYER_VIRTUAL_HOST);
                            let folder_path = HSTRING::from(host_dir_for_ctrl.as_os_str());
                            let _ = unsafe {
                                wv3.SetVirtualHostNameToFolderMapping(
                                    &host_name,
                                    &folder_path,
                                    COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND_ALLOW,
                                )
                            };
                        }

                        let nav_url = HSTRING::from(PLAYER_HOST_URL);
                        let _ = unsafe { webview.Navigate(&nav_url) };
                        let _ = unsafe { controller.SetIsVisible(false) };

                        let mut state = inner_for_ctrl.borrow_mut();
                        state.controller = Some(controller);
                        state.webview = Some(webview);
                        state.visible = false;
                        state.last_rect = None;
                        state.apply_bounds_and_visibility();

                        Ok(())
                    },
                ));

                if let Err(err) =
                    unsafe { environment.CreateCoreWebView2Controller(parent_hwnd, &ctrl_handler) }
                {
                    push_init_error(
                        &events_for_env,
                        format!("CreateCoreWebView2Controller fehlgeschlagen: {}", err),
                    );
                }

                Ok(())
            },
        ));

        unsafe {
            CreateCoreWebView2EnvironmentWithOptions(
                PCWSTR::null(),
                &user_data_hstring,
                &env_options,
                &env_handler,
            )
            .context("Microsoft Edge WebView2-Laufzeit konnte nicht gestartet werden")?;
        }

        Ok(Self { inner })
    }

    pub fn mark_page_ready(&self) {
        let mut state = self.inner.borrow_mut();
        state.page_ready = true;
        state.last_seek_preview_sig.clear();
        state.last_tooltip_sig.clear();
        state.send_current_video_if_ready();
        if let Some(meta) = state.fullscreen_meta.as_ref() {
            let title_j = serde_json::to_string(&meta.title).unwrap_or_else(|_| "\"\"".into());
            let chan_j = serde_json::to_string(&meta.channel).unwrap_or_else(|_| "\"\"".into());
            let pos_j =
                serde_json::to_string(&meta.position_label).unwrap_or_else(|_| "\"\"".into());
            let avatar_j =
                serde_json::to_string(&meta.avatar_url).unwrap_or_else(|_| "\"\"".into());
            let script = format!(
                "window.valPlayer && window.valPlayer.syncFullscreenMeta({}, {}, {}, {}, {}, {}, {});",
                title_j,
                chan_j,
                pos_j,
                avatar_j,
                if meta.has_prev { "true" } else { "false" },
                if meta.has_next { "true" } else { "false" },
                if meta.is_live { "true" } else { "false" }
            );
            state.execute_script(&script);
        }
        if state.app_fullscreen {
            state.execute_script("window.valPlayer && window.valPlayer.syncAppFullscreen(true);");
        }
    }

    pub fn load_video(&self, video_id: &str, start_seconds: f64) {
        let safe_id: String = video_id
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .collect();
        if safe_id.is_empty() {
            return;
        }
        let mut state = self.inner.borrow_mut();
        state.resume_if_needed();
        state.current_video_id = Some(safe_id);
        state.current_start_seconds = if start_seconds.is_finite() && start_seconds >= 2.0 {
            start_seconds
        } else {
            0.0
        };
        state.send_current_video_if_ready();
    }

    pub fn reload_current(&self) {
        let mut state = self.inner.borrow_mut();
        state.resume_if_needed();
        if state.page_ready && state.current_video_id.is_some() {
            state.send_current_video_if_ready();
        } else if let Some(webview) = state.webview.as_ref() {
            let nav_url = HSTRING::from(PLAYER_HOST_URL);
            let _ = unsafe { webview.Navigate(&nav_url) };
        }
    }

    pub fn toggle_play(&self) {
        let mut state = self.inner.borrow_mut();
        state.resume_if_needed();
        state.execute_script("window.valPlayer && window.valPlayer.togglePlay();");
    }

    /// Pauses playback, hides WebView2, switches memory target to LOW, and suspends the
    /// renderer process once `pause()` completes so browsing playlists uses minimal RAM & 0% CPU.
    pub fn pause_and_suspend(&self) {
        let webview_opt = {
            let mut state = self.inner.borrow_mut();
            state.desired_visible = false;
            state.suspend_requested = true;
            state.apply_bounds_and_visibility();
            state.webview.clone()
        };

        let Some(webview) = webview_opt else {
            return;
        };

        let inner_for_pause = Rc::clone(&self.inner);
        let pause_script = HSTRING::from("window.valPlayer && window.valPlayer.pause();");
        let pause_handler = ExecuteScriptCompletedHandler::create(Box::new(move |_, _| {
            let wv_to_suspend = {
                let state = inner_for_pause.borrow();
                if !state.suspend_requested || state.desired_visible || state.suspended {
                    return Ok(());
                }
                state.set_memory_target_low(true);
                state.webview.clone()
            };

            if let Some(wv) = wv_to_suspend
                && let Ok(wv3) = wv.cast::<ICoreWebView2_3>()
            {
                let inner_for_suspend = Rc::clone(&inner_for_pause);
                let suspend_handler = TrySuspendCompletedHandler::create(Box::new(
                    move |hr, is_successful| {
                        if hr.is_ok() && is_successful {
                            let mut state = inner_for_suspend.borrow_mut();
                            if state.suspend_requested && !state.desired_visible {
                                state.suspended = true;
                            } else {
                                // User returned to the player while TrySuspend was in flight; wake immediately
                                state.suspended = true;
                                state.resume_if_needed();
                            }
                        }
                        Ok(())
                    },
                ));
                let _ = unsafe { wv3.TrySuspend(&suspend_handler) };
            }
            Ok(())
        }));

        let _ = unsafe { webview.ExecuteScript(&pause_script, &pause_handler) };
    }

    pub fn set_language(&self, language: AppLanguage) {
        let mut state = self.inner.borrow_mut();
        state.language = language;
        state.send_language_if_ready();
    }

    pub fn set_theme(&self, theme: ThemeMode) {
        let mut state = self.inner.borrow_mut();
        state.theme = theme;
        state.send_theme_if_ready();
    }

    pub fn set_volume(&self, volume: u8, muted: bool) {
        let mut state = self.inner.borrow_mut();
        state.volume = volume.min(100);
        state.muted = muted;
        state.send_volume_if_ready();
    }

    pub fn seek_to(&self, seconds: f64) {
        if !seconds.is_finite() {
            return;
        }
        let clamped = seconds.max(0.0);
        let state = self.inner.borrow();
        let script = format!(
            "window.valPlayer && window.valPlayer.seekTo({:.2});",
            clamped
        );
        state.execute_script(&script);
    }

    pub fn sync_webview_seek_preview(&self, visible: bool, time_label: &str, left_px: f32) {
        let mut state = self.inner.borrow_mut();
        let clamped_x = left_px.max(0.0);
        let sig = if visible {
            format!("1|{}|{:.1}", time_label, clamped_x)
        } else {
            String::new()
        };
        if state.last_seek_preview_sig == sig {
            return;
        }
        state.last_seek_preview_sig = sig;
        let label_j = serde_json::to_string(time_label).unwrap_or_else(|_| "\"\"".into());
        let script = format!(
            "window.valPlayer && window.valPlayer.syncSeekPreview({}, {}, {:.1});",
            if visible { "true" } else { "false" },
            label_j,
            clamped_x
        );
        state.execute_script(&script);
    }

    pub fn sync_webview_fullscreen_meta(&self, meta: FullscreenMetaUpdate<'_>) {
        let mut state = self.inner.borrow_mut();
        let avatar_url = match meta.avatar_path {
            Some(path) if path.exists() => {
                if state.last_avatar_src.as_deref() != Some(path) {
                    let dest = state.host_dir.join("avatar.img");
                    if fs::copy(path, &dest).is_ok() {
                        state.avatar_seq = state.avatar_seq.wrapping_add(1);
                        state.last_avatar_src = Some(path.to_path_buf());
                    }
                }
                if state.last_avatar_src.is_some() {
                    format!("https://{}/avatar.img?v={}", PLAYER_VIRTUAL_HOST, state.avatar_seq)
                } else {
                    String::new()
                }
            }
            _ => {
                state.last_avatar_src = None;
                String::new()
            }
        };

        state.fullscreen_meta = Some(FullscreenMetaState {
            title: meta.title.to_string(),
            channel: meta.channel.to_string(),
            position_label: meta.position_label.to_string(),
            avatar_url: avatar_url.clone(),
            has_prev: meta.has_prev,
            has_next: meta.has_next,
            is_live: meta.is_live,
        });

        if state.page_ready {
            let title_j = serde_json::to_string(meta.title).unwrap_or_else(|_| "\"\"".into());
            let chan_j = serde_json::to_string(meta.channel).unwrap_or_else(|_| "\"\"".into());
            let pos_j =
                serde_json::to_string(meta.position_label).unwrap_or_else(|_| "\"\"".into());
            let avatar_j = serde_json::to_string(&avatar_url).unwrap_or_else(|_| "\"\"".into());
            let script = format!(
                "window.valPlayer && window.valPlayer.syncFullscreenMeta({}, {}, {}, {}, {}, {}, {});",
                title_j,
                chan_j,
                pos_j,
                avatar_j,
                if meta.has_prev { "true" } else { "false" },
                if meta.has_next { "true" } else { "false" },
                if meta.is_live { "true" } else { "false" }
            );
            state.execute_script(&script);
        }
    }

    pub fn set_quality(&self, quality: &str) {
        let safe_q: String = quality
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect();
        if safe_q.is_empty() {
            return;
        }
        let mut state = self.inner.borrow_mut();
        state.preferred_quality = safe_q.clone();
        let script = format!(
            "window.valPlayer && window.valPlayer.setQuality('{}');",
            safe_q
        );
        state.execute_script(&script);
    }

    pub fn sync_webview_quality_menu(
        &self,
        open: bool,
        current: &str,
        options: &[String],
    ) {
        let opts_json = serde_json::to_string(options).unwrap_or_else(|_| "[]".to_string());
        let curr_json = serde_json::to_string(current).unwrap_or_else(|_| "\"auto\"".to_string());
        let script = format!(
            "window.valPlayer && window.valPlayer.syncQualityMenu({}, {}, {});",
            if open { "true" } else { "false" },
            curr_json,
            opts_json
        );
        self.inner.borrow().execute_script(&script);
    }

    pub fn sync_webview_tooltip(
        &self,
        visible: bool,
        title: &str,
        subtitle: &str,
        right_center_px: f32,
        from_top: bool,
    ) {
        let mut state = self.inner.borrow_mut();
        let clamped_x = right_center_px.max(12.0);
        let sig = if visible {
            format!("1|{}|{}|{:.1}|{}", title, subtitle, clamped_x, from_top)
        } else {
            String::new()
        };
        if state.last_tooltip_sig == sig {
            return;
        }
        state.last_tooltip_sig = sig;
        let title_json = serde_json::to_string(title).unwrap_or_else(|_| "\"\"".to_string());
        let sub_json = serde_json::to_string(subtitle).unwrap_or_else(|_| "\"\"".to_string());
        let script = format!(
            "window.valPlayer && window.valPlayer.syncTooltip({}, {}, {}, {:.1}, {});",
            if visible { "true" } else { "false" },
            title_json,
            sub_json,
            clamped_x,
            if from_top { "true" } else { "false" }
        );
        state.execute_script(&script);
    }

    pub fn sync_webview_app_fullscreen(&self, active: bool) {
        let mut state = self.inner.borrow_mut();
        state.app_fullscreen = active;
        let script = format!(
            "window.valPlayer && window.valPlayer.syncAppFullscreen({});",
            if active { "true" } else { "false" }
        );
        state.execute_script(&script);
    }

    pub fn sync_layout(&self, bounds: Bounds<Pixels>, scale_factor: f32, should_show: bool) {
        let x = (f32::from(bounds.origin.x) * scale_factor).round() as i32;
        let y = (f32::from(bounds.origin.y) * scale_factor).round() as i32;
        let w = (f32::from(bounds.size.width) * scale_factor).round().max(1.0) as i32;
        let h = (f32::from(bounds.size.height) * scale_factor).round().max(1.0) as i32;

        let mut state = self.inner.borrow_mut();
        state.desired_rect = Some((x, y, w, h));
        state.desired_visible = should_show;
        state.apply_bounds_and_visibility();
    }

    pub fn hide(&self) {
        let mut state = self.inner.borrow_mut();
        state.desired_visible = false;
        state.apply_bounds_and_visibility();
    }
}

fn push_init_error(events: &Arc<IpcEventQueue>, message: String) {
    events.push(PlayerIpcEvent::InitError { message });
}

const PLAYER_HTML: &str = r#"<!DOCTYPE html>
<html lang="de">
<head>
  <meta charset="utf-8" />
  <meta name="referrer" content="strict-origin-when-cross-origin" />
  <title>Val's Video Player</title>
  <style>
    :root {
      --pill-bg: rgba(22, 24, 36, 0.94);
      --pill-border: rgba(109, 94, 252, 0.46);
      --pill-shadow: 0 8px 24px rgba(0, 0, 0, 0.58);
      --dock-shadow: 0 12px 34px rgba(0, 0, 0, 0.65);
      --popup-bg: #1b1d29;
      --popup-border: rgba(109, 94, 252, 0.52);
      --tooltip-bg: #1b1d29;
      --tooltip-border: #32364a;
      --tip-bg: #171926;
      --text-primary: #f4f5fa;
      --text-secondary: #a3a8be;
      --text-muted: #8c92aa;
      --icon-color: #e4e6f2;
      --icon-hover-bg: #23263a;
      --icon-hover-border: rgba(255, 255, 255, 0.12);
      --icon-hover-color: #ffffff;
      --accent: #6d5efc;
      --accent-hover: #8073ff;
      --accent-soft: rgba(109, 94, 252, 0.25);
      --accent-border: rgba(109, 94, 252, 0.55);
      --accent-text: #c4b5fd;
      --accent-icon: #a5b4fc;
      --rail-bg: rgba(255, 255, 255, 0.15);
      --rail-buffered: rgba(255, 255, 255, 0.24);
      --divider: rgba(255, 255, 255, 0.10);
      --avatar-border: rgba(255, 255, 255, 0.16);
      --muted-btn-bg: #1f2234;
      --muted-btn-hover: #272b42;
      --q-item-color: #d4d8e8;
      --q-item-hover: #222534;
      --q-header-color: #6c728a;
      --thumb-bg: #ffffff;
      --exit-hover-color: #ffffff;
    }
    :root[data-theme="light"] {
      --pill-bg: rgba(255, 255, 255, 0.94);
      --pill-border: rgba(91, 77, 240, 0.36);
      --pill-shadow: 0 8px 24px rgba(15, 23, 42, 0.22);
      --dock-shadow: 0 12px 34px rgba(15, 23, 42, 0.28);
      --popup-bg: #ffffff;
      --popup-border: rgba(91, 77, 240, 0.42);
      --tooltip-bg: #ffffff;
      --tooltip-border: #cbd5e1;
      --tip-bg: #ffffff;
      --text-primary: #0f172a;
      --text-secondary: #475569;
      --text-muted: #64748b;
      --icon-color: #334155;
      --icon-hover-bg: #e6ebf4;
      --icon-hover-border: #cbd5e1;
      --icon-hover-color: #0f172a;
      --accent: #5b4df0;
      --accent-hover: #4c3ee0;
      --accent-soft: rgba(91, 77, 240, 0.14);
      --accent-border: rgba(91, 77, 240, 0.48);
      --accent-text: #5b4df0;
      --accent-icon: #5b4df0;
      --rail-bg: rgba(15, 23, 42, 0.14);
      --rail-buffered: rgba(15, 23, 42, 0.24);
      --divider: rgba(15, 23, 42, 0.12);
      --avatar-border: rgba(15, 23, 42, 0.14);
      --muted-btn-bg: #e6ebf4;
      --muted-btn-hover: #d8e0ec;
      --q-item-color: #1e293b;
      --q-item-hover: #eef2f8;
      --q-header-color: #64748b;
      --thumb-bg: #ffffff;
      --exit-hover-color: #4c3ee0;
    }
    :root[data-theme="slate"] {
      --pill-bg: rgba(35, 36, 40, 0.95);
      --pill-border: rgba(88, 101, 242, 0.50);
      --pill-shadow: 0 8px 24px rgba(0, 0, 0, 0.56);
      --dock-shadow: 0 12px 34px rgba(0, 0, 0, 0.64);
      --popup-bg: #2b2d31;
      --popup-border: rgba(88, 101, 242, 0.54);
      --tooltip-bg: #232428;
      --tooltip-border: #4e5058;
      --tip-bg: #1e1f22;
      --text-primary: #f2f3f5;
      --text-secondary: #b5bac1;
      --text-muted: #949ba4;
      --icon-color: #dbdee1;
      --icon-hover-bg: #404249;
      --icon-hover-border: rgba(255, 255, 255, 0.12);
      --icon-hover-color: #ffffff;
      --accent: #5865f2;
      --accent-hover: #7983f5;
      --accent-soft: rgba(88, 101, 242, 0.24);
      --accent-border: rgba(88, 101, 242, 0.58);
      --accent-text: #99a3ff;
      --accent-icon: #7983f5;
      --rail-bg: rgba(255, 255, 255, 0.16);
      --rail-buffered: rgba(255, 255, 255, 0.24);
      --divider: rgba(255, 255, 255, 0.10);
      --avatar-border: rgba(255, 255, 255, 0.16);
      --muted-btn-bg: #383a40;
      --muted-btn-hover: #404249;
      --q-item-color: #dbdee1;
      --q-item-hover: #383a40;
      --q-header-color: #949ba4;
      --thumb-bg: #ffffff;
      --exit-hover-color: #ffffff;
    }

    * { box-sizing: border-box; margin: 0; padding: 0; }
    html, body {
      width: 100%;
      height: 100%;
      overflow: hidden;
      background: #0a0a0e;
      color: var(--text-primary);
      font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
    }
    #stage {
      position: relative;
      width: 100%;
      height: 100%;
      background: #0a0a0e;
      cursor: default;
      user-select: none;
      outline: none;
    }
    #yt-player,
    #yt-player iframe {
      width: 100%;
      height: 100%;
      border: 0;
      pointer-events: none;
    }
    #stage.ad-showing #yt-player,
    #stage.ad-showing #yt-player iframe {
      pointer-events: auto;
    }
    #overlay {
      position: absolute;
      inset: 0;
      display: flex;
      flex-direction: column;
      align-items: center;
      justify-content: center;
      gap: 14px;
      background: radial-gradient(circle at 50% 40%, #161622 0%, #0a0a0e 78%);
      text-align: center;
      padding: 28px;
      z-index: 5;
    }
    #overlay.hidden {
      display: none;
      opacity: 0;
      pointer-events: none;
    }
    #overlay.hidden .spinner {
      animation: none;
    }
    .spinner {
      width: 34px;
      height: 34px;
      border-radius: 50%;
      border: 3px solid rgba(255,255,255,0.12);
      border-top-color: var(--accent);
      animation: spin 0.8s linear infinite;
    }
    @keyframes spin { to { transform: rotate(360deg); } }
    .msg-title {
      font-size: 16px;
      font-weight: 600;
      color: #f4f4f8;
    }
    .msg-sub {
      font-size: 13px;
      color: #9ca3b5;
      max-width: 440px;
      line-height: 1.5;
    }
    #quality-backdrop {
      position: absolute;
      inset: 0;
      z-index: 20;
      display: none;
    }
    #quality-backdrop.open { display: block; }
    #quality-popup {
      position: absolute;
      right: 18px;
      bottom: 8px;
      width: 146px;
      background: var(--popup-bg);
      border: 1px solid var(--popup-border);
      border-radius: 12px;
      padding: 6px;
      box-shadow: var(--dock-shadow);
      display: none;
      flex-direction: column;
      gap: 3px;
      z-index: 25;
    }
    #quality-popup.open { display: flex; }
    .q-header {
      font-size: 10px;
      font-weight: 700;
      letter-spacing: 0.05em;
      color: var(--q-header-color);
      padding: 4px 8px 6px 8px;
      text-transform: uppercase;
    }
    .q-item {
      display: flex;
      align-items: center;
      justify-content: space-between;
      padding: 7px 9px;
      border-radius: 8px;
      border: 0;
      background: transparent;
      color: var(--q-item-color);
      font-size: 12px;
      font-weight: 600;
      cursor: pointer;
      text-align: left;
      width: 100%;
    }
    .q-item:hover { background: var(--q-item-hover); }
    .q-item.active {
      background: var(--accent);
      color: #ffffff;
    }
    .q-hd {
      font-size: 9px;
      font-weight: 700;
      padding: 1px 5px;
      border-radius: 4px;
      background: var(--accent-soft);
      color: var(--accent-icon);
    }
    .q-item.active .q-hd {
      background: rgba(255, 255, 255, 0.22);
      color: #ffffff;
    }
    #anchored-tooltip {
      position: absolute;
      bottom: 8px;
      right: 120px;
      transform: translateX(50%);
      width: max-content;
      max-width: calc(100vw - 24px);
      background: var(--tooltip-bg);
      border: 1px solid var(--tooltip-border);
      border-radius: 9px;
      padding: 7px 11px;
      box-shadow: var(--pill-shadow);
      pointer-events: none;
      display: none;
      flex-direction: column;
      gap: 2px;
      z-index: 30;
    }
    #anchored-tooltip.open { display: flex; }
    #anchored-tooltip .tt-title {
      font-size: 12px;
      font-weight: 600;
      color: var(--text-primary);
      white-space: nowrap;
    }
    #anchored-tooltip .tt-sub {
      font-size: 11px;
      color: var(--text-secondary);
      white-space: nowrap;
    }
    #gpui-seek-preview {
      position: absolute;
      bottom: 8px;
      left: 0;
      transform: translateX(-50%);
      padding: 4px 9px;
      border-radius: 999px;
      background: var(--pill-bg);
      border: 1px solid var(--accent-border);
      color: var(--text-primary);
      font-family: Consolas, monospace;
      font-size: 11.5px;
      font-weight: 700;
      box-shadow: var(--pill-shadow);
      pointer-events: none;
      display: none;
      white-space: nowrap;
      z-index: 35;
    }
    #gpui-seek-preview.open { display: block; }

    /* App-Fullscreen Synchronized Floating Pill HUD */
    #app-fs-title-pill {
      position: absolute;
      top: 16px;
      left: 18px;
      z-index: 40;
      max-width: min(calc(50vw - 115px), 520px);
      display: none;
      align-items: center;
      gap: 11px;
      padding: 7px 18px 7px 8px;
      border-radius: 999px;
      border: 1px solid var(--pill-border);
      background: var(--pill-bg);
      color: var(--text-primary);
      box-shadow: var(--pill-shadow);
      opacity: 0;
      visibility: hidden;
      pointer-events: none;
      transition: opacity 0.18s ease, visibility 0s linear 0.18s;
    }
    #app-fs-title-pill.fs-active { display: inline-flex; }
    #app-fs-title-pill.fs-active.visible {
      opacity: 1;
      visibility: visible;
      pointer-events: auto;
      transition: opacity 0.18s ease, visibility 0s linear 0s;
    }
    #app-fs-pos-pill {
      position: absolute;
      top: 23px;
      left: 50%;
      transform: translateX(-50%);
      z-index: 40;
      height: 36px;
      padding: 0 15px;
      display: none;
      align-items: center;
      gap: 8px;
      border-radius: 999px;
      border: 1px solid var(--pill-border);
      background: var(--pill-bg);
      color: var(--text-primary);
      font-size: 13px;
      font-weight: 700;
      white-space: nowrap;
      user-select: none;
      box-shadow: var(--pill-shadow);
      opacity: 0;
      visibility: hidden;
      pointer-events: none;
      transition: opacity 0.18s ease, visibility 0s linear 0.18s;
    }
    #app-fs-pos-pill.fs-active { display: inline-flex; }
    #app-fs-pos-pill.fs-active.visible {
      opacity: 1;
      visibility: visible;
      pointer-events: auto;
      transition: opacity 0.18s ease, visibility 0s linear 0s;
    }
    #app-fs-pos-pill svg {
      width: 14px;
      height: 14px;
      color: var(--accent-icon);
      flex-shrink: 0;
      display: block;
    }
    .fs-avatar {
      width: 34px;
      height: 34px;
      border-radius: 999px;
      flex-shrink: 0;
      background: var(--accent-soft);
      border: 1px solid var(--avatar-border);
      overflow: hidden;
      display: flex;
      align-items: center;
      justify-content: center;
      font-size: 13px;
      font-weight: 700;
      color: var(--accent-text);
    }
    .fs-avatar img {
      width: 100%;
      height: 100%;
      object-fit: cover;
      display: none;
    }
    .fs-title-meta {
      min-width: 0;
      display: flex;
      flex-direction: column;
      gap: 2px;
    }
    #app-fs-title-text {
      font-size: 15px;
      font-weight: 700;
      color: var(--text-primary);
      white-space: nowrap;
      overflow: hidden;
      text-overflow: ellipsis;
      line-height: 1.25;
    }
    #app-fs-channel-text {
      font-size: 12px;
      font-weight: 700;
      color: var(--text-secondary);
      white-space: nowrap;
      overflow: hidden;
      text-overflow: ellipsis;
      line-height: 1.2;
    }

    /* Bottom-Center Mini-Control-Dock Pill (Konzept C) */
    #app-fs-dock-wrap {
      position: absolute;
      bottom: 18px;
      left: 0;
      right: 0;
      z-index: 40;
      display: flex;
      justify-content: center;
      pointer-events: none;
    }
    #app-fs-dock {
      position: relative;
      width: min(calc(100% - 36px), 880px);
      display: none;
      align-items: center;
      gap: 12px;
      padding: 8px 16px;
      border-radius: 999px;
      border: 1px solid var(--pill-border);
      background: var(--pill-bg);
      box-shadow: var(--dock-shadow);
      opacity: 0;
      visibility: hidden;
      pointer-events: none;
      transition: opacity 0.18s ease, visibility 0s linear 0.18s;
    }
    #app-fs-dock.fs-active { display: flex; }
    #app-fs-dock.fs-active.visible {
      opacity: 1;
      visibility: visible;
      pointer-events: auto;
      transition: opacity 0.18s ease, visibility 0s linear 0s;
    }
    .fs-transport {
      display: flex;
      align-items: center;
      gap: 6px;
      flex-shrink: 0;
    }
    .fs-icon-btn {
      width: 30px;
      height: 30px;
      padding: 0;
      line-height: 0;
      border-radius: 999px;
      border: 1px solid transparent;
      background: transparent;
      color: var(--icon-color);
      display: inline-flex;
      align-items: center;
      justify-content: center;
      cursor: pointer;
      transition: background 0.14s ease, border-color 0.14s ease, color 0.14s ease, box-shadow 0.14s ease;
    }
    .fs-icon-btn:hover:not(:disabled) {
      background: var(--icon-hover-bg);
      border-color: var(--icon-hover-border);
      color: var(--icon-hover-color);
    }
    .fs-icon-btn:disabled {
      opacity: 0.35;
      cursor: default;
    }
    .fs-icon-btn svg { width: 15px; height: 15px; display: block; }
    .fs-play-btn {
      width: 34px;
      height: 34px;
      padding: 0;
      line-height: 0;
      border-radius: 999px;
      border: 0;
      background: var(--accent);
      color: #ffffff;
      display: inline-flex;
      align-items: center;
      justify-content: center;
      cursor: pointer;
      transition: background 0.14s ease;
    }
    .fs-play-btn:hover { background: var(--accent-hover); }
    .fs-play-btn svg { width: 16px; height: 16px; display: block; }

    .fs-seek-group {
      flex: 1;
      min-width: 120px;
      display: flex;
      align-items: center;
      gap: 10px;
    }
    .fs-time {
      font-family: Consolas, monospace;
      font-size: 11.5px;
      font-weight: 700;
      color: var(--text-primary);
      white-space: nowrap;
      user-select: none;
      flex-shrink: 0;
    }
    .fs-time.muted { color: var(--text-muted); font-weight: 600; }
    #fs-live-badge {
      display: none;
      align-items: center;
      gap: 6px;
      padding: 3px 9px;
      border-radius: 999px;
      background: rgba(255, 46, 76, 0.20);
      border: 1px solid rgba(255, 46, 76, 0.55);
      color: #ff6b81;
      font-size: 11px;
      font-weight: 700;
      letter-spacing: 0.04em;
      flex-shrink: 0;
      user-select: none;
    }
    #fs-live-badge .live-dot {
      width: 7px;
      height: 7px;
      border-radius: 999px;
      background: #ff2e4c;
    }
    #fs-seek-track.live-mode {
      cursor: default;
    }
    #fs-seek-track.live-mode #fs-seek-fill {
      background: #ff2e4c;
    }
    #fs-seek-track.live-mode #fs-seek-thumb,
    #fs-seek-track.live-mode #fs-seek-tip {
      display: none !important;
    }
    #fs-seek-track {
      position: relative;
      flex: 1;
      height: 22px;
      display: flex;
      align-items: center;
      cursor: pointer;
    }
    .fs-seek-rail {
      position: relative;
      width: 100%;
      height: 5px;
      border-radius: 999px;
      background: var(--rail-bg);
      overflow: hidden;
      transition: height 0.12s ease;
    }
    #fs-seek-track:hover .fs-seek-rail,
    #fs-seek-track.dragging .fs-seek-rail {
      height: 7px;
    }
    #fs-seek-buffered {
      position: absolute;
      left: 0;
      top: 0;
      bottom: 0;
      width: 0%;
      background: var(--rail-buffered);
      border-radius: 999px;
    }
    #fs-seek-fill {
      position: absolute;
      left: 0;
      top: 0;
      bottom: 0;
      width: 0%;
      background: var(--accent);
      border-radius: 999px;
    }
    #fs-seek-thumb {
      position: absolute;
      top: 50%;
      left: 0%;
      width: 13px;
      height: 13px;
      margin-left: -6.5px;
      margin-top: -6.5px;
      border-radius: 999px;
      background: var(--thumb-bg);
      border: 2px solid var(--accent);
      box-shadow: 0 2px 8px rgba(0, 0, 0, 0.35);
      opacity: 0;
      pointer-events: none;
      transition: opacity 0.12s ease;
    }
    #fs-seek-track:hover #fs-seek-thumb,
    #fs-seek-track.dragging #fs-seek-thumb {
      opacity: 1;
    }
    #fs-seek-tip {
      position: absolute;
      bottom: 24px;
      left: 0%;
      transform: translateX(-50%);
      padding: 3px 8px;
      border-radius: 999px;
      background: var(--tip-bg);
      border: 1px solid var(--accent-border);
      color: var(--text-primary);
      font-family: Consolas, monospace;
      font-size: 11px;
      font-weight: 700;
      pointer-events: none;
      white-space: nowrap;
      display: none;
      box-shadow: var(--pill-shadow);
    }
    #fs-seek-tip.open { display: block; }

    .fs-vol-group {
      display: flex;
      align-items: center;
      gap: 13px;
      flex-shrink: 0;
    }
    #fs-mute-btn.is-muted {
      background: var(--muted-btn-bg);
      border-color: var(--icon-hover-border);
      color: var(--text-primary);
    }
    #fs-mute-btn.is-muted:hover {
      background: var(--muted-btn-hover);
      border-color: var(--icon-hover-border);
      color: var(--icon-hover-color);
    }
    #fs-vol-track {
      position: relative;
      width: 68px;
      height: 20px;
      display: flex;
      align-items: center;
      cursor: pointer;
    }
    .fs-vol-rail {
      width: 100%;
      height: 4px;
      border-radius: 999px;
      background: var(--rail-bg);
      overflow: hidden;
    }
    #fs-vol-fill {
      height: 100%;
      width: 100%;
      background: var(--accent);
      border-radius: 999px;
    }
    #fs-vol-thumb {
      position: absolute;
      top: 50%;
      left: 100%;
      width: 11px;
      height: 11px;
      margin-left: -5.5px;
      margin-top: -5.5px;
      border-radius: 999px;
      background: var(--thumb-bg);
      border: 2px solid var(--accent);
      pointer-events: none;
    }
    #fs-vol-tip {
      position: absolute;
      bottom: 24px;
      left: 50%;
      transform: translateX(-50%);
      padding: 3px 8px;
      border-radius: 999px;
      background: var(--tip-bg);
      border: 1px solid var(--accent-border);
      color: var(--text-primary);
      font-family: Consolas, monospace;
      font-size: 11px;
      font-weight: 700;
      pointer-events: none;
      white-space: nowrap;
      display: none;
      box-shadow: var(--pill-shadow);
    }
    #fs-vol-tip.open { display: block; }
    .fs-dock-actions {
      display: flex;
      align-items: center;
      justify-content: center;
      flex-shrink: 0;
      padding: 0 12px;
      border-left: 1px solid var(--divider);
      border-right: 1px solid var(--divider);
    }
    #fs-exit-dock-btn {
      color: var(--accent-text);
    }
    #fs-exit-dock-btn:hover {
      background: var(--accent-soft);
      border-color: var(--accent-border);
      color: var(--exit-hover-color);
    }
    #fs-dock-tooltip {
      position: absolute;
      bottom: calc(100% + 10px);
      left: 50%;
      transform: translateX(-50%);
      width: max-content;
      max-width: 260px;
      background: var(--tooltip-bg);
      border: 1px solid var(--tooltip-border);
      border-radius: 9px;
      padding: 6px 10px;
      box-shadow: var(--pill-shadow);
      pointer-events: none;
      display: none;
      flex-direction: column;
      gap: 2px;
      z-index: 45;
    }
    #fs-dock-tooltip.open { display: flex; }
    #fs-dock-tt-title {
      font-size: 12px;
      font-weight: 600;
      color: var(--text-primary);
      white-space: nowrap;
    }
    #fs-dock-tt-sub {
      font-size: 11px;
      color: var(--text-secondary);
      white-space: nowrap;
    }
  </style>
</head>
<body>
  <div id="stage" tabindex="-1">
    <div id="yt-player"></div>
    <div id="overlay">
      <div class="spinner" id="spinner"></div>
      <div class="msg-title" id="overlay-title">Player wird geladen...</div>
      <div class="msg-sub" id="overlay-sub">Wähle ein Video aus deiner Playlist aus.</div>
    </div>
    <div id="quality-backdrop"></div>
    <div id="quality-popup"></div>
    <div id="anchored-tooltip">
      <div class="tt-title" id="tt-title"></div>
      <div class="tt-sub" id="tt-sub"></div>
    </div>
    <div id="gpui-seek-preview">0:00</div>

    <!-- Top-Left Title + Channel Avatar Pill (App-Fullscreen) -->
    <div id="app-fs-title-pill">
      <div class="fs-avatar">
        <img id="app-fs-avatar-img" alt="" />
        <span id="app-fs-avatar-init">?</span>
      </div>
      <div class="fs-title-meta">
        <div id="app-fs-title-text"></div>
        <div id="app-fs-channel-text"></div>
      </div>
    </div>

    <!-- Top-Center Video Position Pill (App-Fullscreen) -->
    <div id="app-fs-pos-pill">
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round"><path d="M4 6h16"/><path d="M4 12h10"/><path d="M4 18h7"/><path d="M15 15l5 3-5 3v-6z" fill="currentColor" stroke="none"/></svg>
      <span id="app-fs-pos-text"></span>
    </div>

    <!-- Bottom-Center Mini-Control-Dock Pill (Konzept C) -->
    <div id="app-fs-dock-wrap">
      <div id="app-fs-dock">
        <div id="fs-dock-tooltip">
          <div id="fs-dock-tt-title"></div>
          <div id="fs-dock-tt-sub"></div>
        </div>
        <div class="fs-transport">
          <button id="fs-prev-btn" class="fs-icon-btn" type="button">
            <svg viewBox="0 0 24 24" fill="currentColor"><rect x="4" y="4.5" width="2.6" height="15" rx="1.3"/><path d="M19.2 5.4c0-1.1-1.2-1.8-2.2-1.2L8.4 9.7c-.9.6-.9 1.9 0 2.5l8.6 5.5c1 .6 2.2-.1 2.2-1.2V5.4z"/></svg>
          </button>
          <button id="fs-play-btn" class="fs-play-btn" type="button">
            <svg id="fs-play-icon" viewBox="0 0 24 24" fill="currentColor"><path id="fs-play-left"/><path id="fs-play-right"/></svg>
          </button>
          <button id="fs-next-btn" class="fs-icon-btn" type="button">
            <svg viewBox="0 0 24 24" fill="currentColor"><rect x="17.4" y="4.5" width="2.6" height="15" rx="1.3"/><path d="M4.8 5.4c0-1.1 1.2-1.8 2.2-1.2l8.6 5.5c.9.6.9 1.9 0 2.5L7 17.7c-1 .6-2.2-.1-2.2-1.2V5.4z"/></svg>
          </button>
        </div>

        <div class="fs-seek-group">
          <span id="fs-live-badge"><span class="live-dot"></span>LIVE</span>
          <span id="fs-cur-time" class="fs-time">0:00</span>
          <div id="fs-seek-track">
            <div class="fs-seek-rail">
              <div id="fs-seek-buffered"></div>
              <div id="fs-seek-fill"></div>
            </div>
            <div id="fs-seek-thumb"></div>
            <div id="fs-seek-tip">0:00</div>
          </div>
          <span id="fs-dur-time" class="fs-time muted">0:00</span>
        </div>

        <div class="fs-dock-actions">
          <button id="fs-exit-dock-btn" class="fs-icon-btn" type="button">
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M8 3v3a2 2 0 0 1-2 2H3"/><path d="M21 8h-3a2 2 0 0 1-2-2V3"/><path d="M3 16h3a2 2 0 0 1 2 2v3"/><path d="M16 21v-3a2 2 0 0 1 2-2h3"/></svg>
          </button>
        </div>

        <div class="fs-vol-group" id="fs-vol-group">
          <button id="fs-mute-btn" class="fs-icon-btn" type="button">
            <svg id="fs-vol-icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round"><polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5" fill="currentColor" stroke="none"/><path d="M15.5 8.5a5 5 0 0 1 0 7"/><path d="M19 5.5a9.5 9.5 0 0 1 0 13"/></svg>
          </button>
          <div id="fs-vol-track">
            <div class="fs-vol-rail"><div id="fs-vol-fill"></div></div>
            <div id="fs-vol-thumb"></div>
            <div id="fs-vol-tip">100%</div>
          </div>
        </div>
      </div>
    </div>
  </div>

  <script>
    function sendIpc(obj) {
      try {
        if (window.chrome && window.chrome.webview && typeof window.chrome.webview.postMessage === 'function') {
          window.chrome.webview.postMessage(JSON.stringify(obj));
        }
      } catch (e) {}
    }

    let player = null;
    let apiReady = false;
    let playerReady = false;
    let pendingVideo = null;
    let activeVideoId = null;
    let activeStartSec = 0;
    let progressTimer = null;
    let desiredVolume = 100;
    let desiredMuted = false;
    let desiredQuality = 'hd1080';
    let uiLang = 'de';
    let loadSeq = 0;

    function trJs(de, en) {
      return uiLang === 'en' ? en : de;
    }
    let enforcedForSeq = 0;
    let awaitingRevealSeq = 0;
    let revealFallbackTimer = null;
    let hideYtControls = true;
    let retriedControlsSeq = 0;
    let lastQualitySig = '';
    let lastAvatarUrl = '';
    let lastReportedVolSig = '';
    let lastReportedProgressSig = '';
    let appFullscreenActive = false;
    let fsExitHideTimer = null;
    let fsVolTipTimer = null;
    let fsHudHoverCount = 0;
    let fsSeekDragging = false;
    let fsVolDragging = false;
    let knownCurrentTime = 0;
    let knownDuration = 0;
    let knownBuffered = 0;
    let knownIsPlaying = false;
    let knownIsLive = false;
    let knownAdShowing = false;
    let reportedLiveForSeq = 0;

    function fmtTime(sec) {
      const s = Math.max(0, Math.floor(Number(sec) || 0));
      const h = Math.floor(s / 3600);
      const m = Math.floor((s % 3600) / 60);
      const r = s % 60;
      if (h > 0) {
        return h + ':' + String(m).padStart(2, '0') + ':' + String(r).padStart(2, '0');
      }
      return m + ':' + String(r).padStart(2, '0');
    }

    function reportQuality(force) {
      if (!player || typeof player.getPlaybackQuality !== 'function') return;
      try {
        const current = player.getPlaybackQuality() || 'auto';
        const available = (typeof player.getAvailableQualityLevels === 'function')
          ? (player.getAvailableQualityLevels() || [])
          : [];
        const sig = current + '|' + available.join(',');
        if (force || sig !== lastQualitySig) {
          lastQualitySig = sig;
          sendIpc({ type: 'quality', current, available });
        }
      } catch (e) {}
    }

    function applyDesiredVolume() {
      if (!player || typeof player.setVolume !== 'function') return;
      try {
        player.setVolume(desiredVolume);
        if (awaitingRevealSeq || desiredMuted || desiredVolume === 0) {
          player.mute();
        } else {
          player.unMute();
        }
      } catch (e) {}
    }

    const stageEl = document.getElementById('stage');
    stageEl.addEventListener('mousedown', (ev) => {
      if (ev.target === stageEl) {
        stageEl.focus();
      }
    });
    const overlay = document.getElementById('overlay');
    const spinner = document.getElementById('spinner');
    const overlayTitle = document.getElementById('overlay-title');
    const overlaySub = document.getElementById('overlay-sub');
    const qBackdrop = document.getElementById('quality-backdrop');
    const qPopup = document.getElementById('quality-popup');
    const ttBox = document.getElementById('anchored-tooltip');
    const ttTitle = document.getElementById('tt-title');
    const ttSub = document.getElementById('tt-sub');
    const gpuiSeekPreview = document.getElementById('gpui-seek-preview');
    const fsTitlePill = document.getElementById('app-fs-title-pill');
    const fsPosPill = document.getElementById('app-fs-pos-pill');
    const fsPosText = document.getElementById('app-fs-pos-text');
    const fsAvatarImg = document.getElementById('app-fs-avatar-img');
    const fsAvatarInit = document.getElementById('app-fs-avatar-init');
    const fsTitleText = document.getElementById('app-fs-title-text');
    const fsChannelText = document.getElementById('app-fs-channel-text');
    const fsExitDockBtn = document.getElementById('fs-exit-dock-btn');
    const fsDock = document.getElementById('app-fs-dock');
    const fsDockTt = document.getElementById('fs-dock-tooltip');
    const fsDockTtTitle = document.getElementById('fs-dock-tt-title');
    const fsDockTtSub = document.getElementById('fs-dock-tt-sub');
    const fsPrevBtn = document.getElementById('fs-prev-btn');
    const fsPlayBtn = document.getElementById('fs-play-btn');
    const fsPlayLeft = document.getElementById('fs-play-left');
    const fsPlayRight = document.getElementById('fs-play-right');
    const fsNextBtn = document.getElementById('fs-next-btn');
    const fsLiveBadge = document.getElementById('fs-live-badge');
    const fsCurTime = document.getElementById('fs-cur-time');
    const fsDurTime = document.getElementById('fs-dur-time');
    const fsSeekTrack = document.getElementById('fs-seek-track');
    const fsSeekBuffered = document.getElementById('fs-seek-buffered');
    const fsSeekFill = document.getElementById('fs-seek-fill');
    const fsSeekThumb = document.getElementById('fs-seek-thumb');
    const fsSeekTip = document.getElementById('fs-seek-tip');
    const fsVolGroup = document.getElementById('fs-vol-group');
    const fsMuteBtn = document.getElementById('fs-mute-btn');
    const fsVolIcon = document.getElementById('fs-vol-icon');
    const fsVolTrack = document.getElementById('fs-vol-track');
    const fsVolFill = document.getElementById('fs-vol-fill');
    const fsVolThumb = document.getElementById('fs-vol-thumb');
    const fsVolTip = document.getElementById('fs-vol-tip');

    const fsHudEls = [fsTitlePill, fsPosPill, fsDock];

    const SVG_VOL_X = '<polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5" fill="currentColor" stroke="none"/><path d="M22 9l-6 6"/><path d="M16 9l6 6"/>';
    const SVG_VOL_1 = '<polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5" fill="currentColor" stroke="none"/><path d="M15.5 8.5a5 5 0 0 1 0 7"/>';
    const SVG_VOL_2 = '<polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5" fill="currentColor" stroke="none"/><path d="M15.5 8.5a5 5 0 0 1 0 7"/><path d="M19 5.5a9.5 9.5 0 0 1 0 13"/>';

    let fsDockTtTimer = null;
    let fsDockTtBtn = null;

    function getDockTooltipContent(btn) {
      if (!btn || btn.disabled) return null;
      if (btn === fsPrevBtn) {
        return [
          trJs('Vorheriges Video', 'Previous Video'),
          trJs('Zum vorherigen Video springen', 'Jump to previous video')
        ];
      }
      if (btn === fsPlayBtn) {
        return knownIsPlaying
          ? [trJs('Pause', 'Pause'), trJs('Wiedergabe pausieren (Leertaste)', 'Pause playback (Space)')]
          : [trJs('Abspielen', 'Play'), trJs('Wiedergabe starten (Leertaste)', 'Start playback (Space)')];
      }
      if (btn === fsNextBtn) {
        return [
          trJs('Nächstes Video', 'Next Video'),
          trJs('Zum nächsten Video springen', 'Jump to next video')
        ];
      }
      if (btn === fsExitDockBtn) {
        return [
          trJs('Vollbild beenden', 'Exit Fullscreen'),
          trJs('Zur normalen Ansicht zurückkehren (Esc / F)', 'Return to normal view (Esc / F)')
        ];
      }
      if (btn === fsMuteBtn) {
        const isMuted = desiredMuted || desiredVolume === 0;
        return isMuted
          ? [trJs('Ton einschalten', 'Unmute'), trJs('Stummschaltung aufheben (M)', 'Unmute audio (M)')]
          : [trJs('Stummschalten', 'Mute'), trJs('Ton stummschalten (M)', 'Mute audio (M)')];
      }
      return null;
    }

    function positionDockTooltip(btn) {
      const dockRect = fsDock.getBoundingClientRect();
      const btnRect = btn.getBoundingClientRect();
      if (!dockRect || dockRect.width <= 1) return;
      const center = (btnRect.left - dockRect.left) + btnRect.width * 0.5;
      const halfW = (fsDockTt.offsetWidth || 160) * 0.5;
      const clamped = Math.max(halfW + 8, Math.min(dockRect.width - halfW - 8, center));
      fsDockTt.style.left = clamped + 'px';
    }

    function showDockTooltipNow(btn) {
      const content = getDockTooltipContent(btn);
      if (!content) {
        hideDockTooltip();
        return;
      }
      fsDockTtTitle.textContent = content[0];
      fsDockTtSub.textContent = content[1];
      fsDockTt.classList.add('open');
      positionDockTooltip(btn);
    }

    function scheduleDockTooltip(btn) {
      if (fsDockTtTimer) {
        clearTimeout(fsDockTtTimer);
        fsDockTtTimer = null;
      }
      fsDockTtBtn = btn;
      if (!getDockTooltipContent(btn)) {
        fsDockTt.classList.remove('open');
        return;
      }
      fsDockTtTimer = setTimeout(() => {
        fsDockTtTimer = null;
        if (fsDockTtBtn === btn && appFullscreenActive && fsDock.classList.contains('visible')) {
          showDockTooltipNow(btn);
        }
      }, 220);
    }

    function hideDockTooltip() {
      if (fsDockTtTimer) {
        clearTimeout(fsDockTtTimer);
        fsDockTtTimer = null;
      }
      fsDockTtBtn = null;
      fsDockTt.classList.remove('open');
    }

    [fsPrevBtn, fsPlayBtn, fsNextBtn, fsExitDockBtn, fsMuteBtn].forEach((btn) => {
      btn.addEventListener('mouseenter', () => scheduleDockTooltip(btn));
      btn.addEventListener('mouseleave', () => {
        if (fsDockTtBtn === btn) hideDockTooltip();
      });
    });

    let fsPlayMorphT = 0;
    let fsPlayMorphTarget = 0;
    let fsPlayMorphFrom = 0;
    let fsPlayMorphStart = 0;
    let fsPlayMorphRaf = 0;

    function morphLerpPt(a, b, t) {
      return [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
    }
    function morphDist(a, b) {
      return Math.hypot(b[0] - a[0], b[1] - a[1]);
    }
    function morphStep(from, toward, dist) {
      const len = morphDist(from, toward);
      if (len <= 1e-4 || dist <= 0) return from;
      const r = Math.min(0.49, dist / len);
      return [from[0] + (toward[0] - from[0]) * r, from[1] + (toward[1] - from[1]) * r];
    }
    function morphFmt(p) {
      return p[0].toFixed(2) + ' ' + p[1].toFixed(2);
    }

    function drawFsPlayMorph(t) {
      const clamped = Math.max(0, Math.min(1, t));
      const ss = Math.max(0, Math.min(1, (clamped - 0.15) / 0.6));
      const rOuter = 1.4;
      const rSeam = 1.4 * ss * ss * (3 - 2 * ss);

      const lPlay = [[6.7, 4.2], [13.65, 8.307], [13.65, 15.693], [6.7, 19.8]];
      const lPause = [[5.4, 4.2], [10.0, 4.2], [10.0, 19.8], [5.4, 19.8]];
      const rPlay = [[13.3, 8.1], [19.9, 12.0], [19.9, 12.0], [13.3, 15.9]];
      const rPause = [[14.0, 4.2], [18.6, 4.2], [18.6, 19.8], [14.0, 19.8]];

      const lPts = lPlay.map((p, i) => morphLerpPt(p, lPause[i], clamped));
      const lRadii = [rOuter, rSeam, rSeam, rOuter];
      let dL = '';
      for (let i = 0; i < 4; i++) {
        const prev = lPts[(i + 3) % 4];
        const curr = lPts[i];
        const next = lPts[(i + 1) % 4];
        const r = lRadii[i];
        const pIn = morphStep(curr, prev, r);
        const pOut = morphStep(curr, next, r);
        dL += (i === 0 ? 'M' : 'L') + morphFmt(pIn) + ' ';
        dL += r > 0.01 ? ('Q' + morphFmt(curr) + ' ' + morphFmt(pOut) + ' ') : ('L' + morphFmt(curr) + ' ');
      }
      dL += 'Z';
      fsPlayLeft.setAttribute('d', dL);

      const [p0, p1, p2, p3] = rPlay.map((p, i) => morphLerpPt(p, rPause[i], clamped));
      const q0In = morphStep(p0, p3, rSeam);
      const q0Out = morphStep(p0, p1, rSeam);
      const q1In = morphStep(p1, p0, rOuter);
      const q2Out = morphStep(p2, p3, rOuter);
      const d12 = morphDist(p1, p2);
      const s = Math.max(0, Math.min(1, d12 / (2 * rOuter)));
      const mTip = [
        0.25 * (q1In[0] + p1[0] + p2[0] + q2Out[0]),
        0.25 * (q1In[1] + p1[1] + p2[1] + q2Out[1])
      ];
      const q1OutFull = d12 > 1e-4 ? morphStep(p1, p2, rOuter) : mTip;
      const q2InFull = d12 > 1e-4 ? morphStep(p2, p1, rOuter) : mTip;
      const q1Out = morphLerpPt(mTip, q1OutFull, s);
      const q2In = morphLerpPt(mTip, q2InFull, s);
      const ctrl1 = morphLerpPt([(q1In[0] + p1[0]) * 0.5, (q1In[1] + p1[1]) * 0.5], p1, s);
      const ctrl2 = morphLerpPt([(p2[0] + q2Out[0]) * 0.5, (p2[1] + q2Out[1]) * 0.5], p2, s);
      const q3In = morphStep(p3, p2, rSeam);
      const q3Out = morphStep(p3, p0, rSeam);

      let dR = 'M' + morphFmt(q0In) + ' ';
      if (rSeam > 0.01) dR += 'Q' + morphFmt(p0) + ' ' + morphFmt(q0Out) + ' ';
      dR += 'L' + morphFmt(q1In) + ' ';
      dR += 'Q' + morphFmt(ctrl1) + ' ' + morphFmt(q1Out) + ' ';
      if (morphDist(q1Out, q2In) > 0.01) dR += 'L' + morphFmt(q2In) + ' ';
      dR += 'Q' + morphFmt(ctrl2) + ' ' + morphFmt(q2Out) + ' ';
      dR += 'L' + morphFmt(q3In) + ' ';
      if (rSeam > 0.01) dR += 'Q' + morphFmt(p3) + ' ' + morphFmt(q3Out) + ' ';
      dR += 'Z';
      fsPlayRight.setAttribute('d', dR);
    }

    drawFsPlayMorph(0);

    function stepFsPlayMorph(now) {
      const raw = Math.max(0, Math.min(1, (now - fsPlayMorphStart) / 220));
      const eased = raw < 0.5 ? 4 * raw * raw * raw : 1 - Math.pow(-2 * raw + 2, 3) / 2;
      fsPlayMorphT = fsPlayMorphFrom + (fsPlayMorphTarget - fsPlayMorphFrom) * eased;
      drawFsPlayMorph(fsPlayMorphT);
      if (raw < 1 && appFullscreenActive) {
        fsPlayMorphRaf = requestAnimationFrame(stepFsPlayMorph);
      } else {
        fsPlayMorphRaf = 0;
        fsPlayMorphT = fsPlayMorphTarget;
        drawFsPlayMorph(fsPlayMorphT);
      }
    }

    function renderDockPlayState(instant) {
      const target = knownIsPlaying ? 1 : 0;
      if (instant || !appFullscreenActive) {
        if (fsPlayMorphRaf) {
          cancelAnimationFrame(fsPlayMorphRaf);
          fsPlayMorphRaf = 0;
        }
        fsPlayMorphTarget = target;
        fsPlayMorphT = target;
        drawFsPlayMorph(target);
      } else if (Math.abs(fsPlayMorphTarget - target) > 0.001) {
        fsPlayMorphFrom = fsPlayMorphT;
        fsPlayMorphTarget = target;
        fsPlayMorphStart = performance.now();
        if (!fsPlayMorphRaf) {
          fsPlayMorphRaf = requestAnimationFrame(stepFsPlayMorph);
        }
      }
      if (fsDockTtBtn === fsPlayBtn && fsDockTt.classList.contains('open')) {
        showDockTooltipNow(fsPlayBtn);
      }
    }

    function renderDockVolume() {
      const eff = desiredMuted ? 0 : desiredVolume;
      const pct = Math.max(0, Math.min(100, eff));
      fsVolFill.style.width = pct + '%';
      fsVolThumb.style.left = pct + '%';
      fsVolIcon.innerHTML = eff === 0 ? SVG_VOL_X : (eff <= 50 ? SVG_VOL_1 : SVG_VOL_2);
      fsMuteBtn.classList.toggle('is-muted', eff === 0);
      if (fsDockTtBtn === fsMuteBtn && fsDockTt.classList.contains('open')) {
        showDockTooltipNow(fsMuteBtn);
      }
    }

    function renderDockProgress(cur, dur, buf) {
      if (knownIsLive) {
        fsLiveBadge.style.display = 'inline-flex';
        fsCurTime.style.display = 'none';
        fsDurTime.style.display = 'none';
        fsSeekTrack.classList.add('live-mode');
        fsSeekFill.style.width = '100%';
        fsSeekBuffered.style.width = '100%';
        fsSeekTip.classList.remove('open');
        return;
      }
      fsLiveBadge.style.display = 'none';
      fsCurTime.style.display = 'inline';
      fsDurTime.style.display = 'inline';
      fsSeekTrack.classList.remove('live-mode');
      const safeDur = Math.max(0, Number(dur) || 0);
      const safeCur = Math.max(0, Math.min(safeDur || 0, Number(cur) || 0));
      const pct = safeDur > 0.1 ? (safeCur / safeDur) * 100 : 0;
      const bufPct = Math.max(0, Math.min(100, (Number(buf) || 0) * 100));
      fsCurTime.textContent = fmtTime(safeCur);
      fsDurTime.textContent = fmtTime(safeDur);
      fsSeekFill.style.width = pct.toFixed(2) + '%';
      fsSeekThumb.style.left = pct.toFixed(2) + '%';
      fsSeekBuffered.style.width = bufPct.toFixed(2) + '%';
    }

    function clearFsExitTimer() {
      if (fsExitHideTimer) {
        clearTimeout(fsExitHideTimer);
        fsExitHideTimer = null;
      }
    }

    function hideFsHudNow(deactivate) {
      clearFsExitTimer();
      hideDockTooltip();
      fsHudEls.forEach((el) => {
        el.classList.remove('visible');
        if (deactivate) el.classList.remove('fs-active');
      });
    }

    function nudgeFsHud(durationMs) {
      if (!appFullscreenActive) return;
      renderDockProgress(knownCurrentTime, knownDuration, knownBuffered);
      let activated = false;
      fsHudEls.forEach((el) => {
        if (!el.classList.contains('fs-active')) {
          el.classList.add('fs-active');
          activated = true;
        }
      });
      if (activated) void fsDock.offsetWidth;
      fsHudEls.forEach((el) => el.classList.add('visible'));
      clearFsExitTimer();
      fsExitHideTimer = setTimeout(() => {
        fsExitHideTimer = null;
        if (fsHudHoverCount === 0 && !fsSeekDragging && !fsVolDragging) {
          hideDockTooltip();
          fsHudEls.forEach((el) => el.classList.remove('visible'));
        }
      }, durationMs || 2400);
    }

    fsHudEls.forEach((el) => {
      el.addEventListener('mouseenter', () => {
        fsHudHoverCount += 1;
        clearFsExitTimer();
        if (appFullscreenActive) {
          fsHudEls.forEach((h) => h.classList.add('fs-active', 'visible'));
        }
      });
      el.addEventListener('mouseleave', () => {
        fsHudHoverCount = Math.max(0, fsHudHoverCount - 1);
        if (appFullscreenActive && fsHudHoverCount === 0 && !fsSeekDragging && !fsVolDragging) {
          nudgeFsHud(1400);
        }
      });
    });

    fsExitDockBtn.addEventListener('click', (ev) => {
      ev.stopPropagation();
      appFullscreenActive = false;
      fsHudHoverCount = 0;
      hideFsHudNow(true);
      sendIpc({ type: 'exit_app_fullscreen' });
    });
    fsPrevBtn.addEventListener('click', (ev) => {
      ev.stopPropagation();
      if (!fsPrevBtn.disabled) sendIpc({ type: 'prev_video' });
    });
    fsNextBtn.addEventListener('click', (ev) => {
      ev.stopPropagation();
      if (!fsNextBtn.disabled) sendIpc({ type: 'next_video' });
    });
    fsPlayBtn.addEventListener('click', (ev) => {
      ev.stopPropagation();
      fsPlayBtn.blur();
      window.valPlayer && window.valPlayer.togglePlay(true);
    });

    function seekRatioFromEvent(ev) {
      const rect = fsSeekTrack.getBoundingClientRect();
      if (!rect || rect.width <= 1) return 0;
      return Math.max(0, Math.min(1, (ev.clientX - rect.left) / rect.width));
    }

    function updateFsSeekTip(ratio) {
      const sec = ratio * knownDuration;
      fsSeekTip.textContent = fmtTime(sec);
      fsSeekTip.style.left = (ratio * 100).toFixed(2) + '%';
      fsSeekTip.classList.add('open');
    }

    fsSeekTrack.addEventListener('mousedown', (ev) => {
      if (ev.button !== 0 || knownIsLive || knownAdShowing || knownDuration <= 0.5) return;
      ev.stopPropagation();
      ev.preventDefault();
      fsSeekDragging = true;
      fsSeekTrack.classList.add('dragging');
      clearFsExitTimer();
      const ratio = seekRatioFromEvent(ev);
      const target = ratio * knownDuration;
      knownCurrentTime = target;
      renderDockProgress(target, knownDuration, knownBuffered);
      updateFsSeekTip(ratio);
      window.valPlayer && window.valPlayer.seekTo(target);
    });
    fsSeekTrack.addEventListener('mousemove', (ev) => {
      if (knownIsLive || knownAdShowing || knownDuration <= 0.5) return;
      const ratio = seekRatioFromEvent(ev);
      updateFsSeekTip(ratio);
    });
    fsSeekTrack.addEventListener('mouseleave', () => {
      if (!fsSeekDragging) fsSeekTip.classList.remove('open');
    });

    function showFsVolTip(pct, autoHideMs) {
      const clamped = Math.max(0, Math.min(100, Math.round(Number(pct) || 0)));
      fsVolTip.textContent = clamped + '%';
      fsVolTip.style.left = clamped + '%';
      fsVolTip.classList.add('open');
      if (fsVolTipTimer) {
        clearTimeout(fsVolTipTimer);
        fsVolTipTimer = null;
      }
      if (autoHideMs > 0) {
        fsVolTipTimer = setTimeout(() => {
          fsVolTipTimer = null;
          if (!fsVolDragging) fsVolTip.classList.remove('open');
        }, autoHideMs);
      }
    }

    function hideFsVolTipNow() {
      if (fsVolTipTimer) {
        clearTimeout(fsVolTipTimer);
        fsVolTipTimer = null;
      }
      fsVolTip.classList.remove('open');
    }

    function applyDockVolFromEvent(ev) {
      const rect = fsVolTrack.getBoundingClientRect();
      if (!rect || rect.width <= 1) return;
      const ratio = Math.max(0, Math.min(1, (ev.clientX - rect.left) / rect.width));
      const vol = Math.round(ratio * 100);
      desiredVolume = vol;
      desiredMuted = vol === 0;
      applyDesiredVolume();
      renderDockVolume();
      showFsVolTip(vol, 0);
      const sig = desiredVolume + '|' + desiredMuted;
      if (sig !== lastReportedVolSig) {
        lastReportedVolSig = sig;
        sendIpc({ type: 'volume', volume: desiredVolume, muted: desiredMuted });
      }
    }

    fsVolTrack.addEventListener('mousedown', (ev) => {
      if (ev.button !== 0) return;
      ev.stopPropagation();
      ev.preventDefault();
      fsVolDragging = true;
      clearFsExitTimer();
      applyDockVolFromEvent(ev);
    });
    fsVolTrack.addEventListener('mouseenter', () => {
      const eff = desiredMuted ? 0 : desiredVolume;
      showFsVolTip(eff, 0);
    });
    fsVolTrack.addEventListener('mouseleave', () => {
      if (!fsVolDragging) hideFsVolTipNow();
    });
    fsMuteBtn.addEventListener('click', (ev) => {
      ev.stopPropagation();
      if (desiredMuted || desiredVolume === 0) {
        desiredMuted = false;
        if (desiredVolume === 0) desiredVolume = 50;
      } else {
        desiredMuted = true;
      }
      applyDesiredVolume();
      renderDockVolume();
      showFsVolTip(desiredMuted ? 0 : desiredVolume, 900);
      lastReportedVolSig = desiredVolume + '|' + desiredMuted;
      sendIpc({ type: 'volume', volume: desiredVolume, muted: desiredMuted });
    });
    fsVolGroup.addEventListener('wheel', (ev) => {
      ev.preventDefault();
      ev.stopPropagation();
      const delta = ev.deltaY < 0 ? 2 : -2;
      const base = desiredMuted ? 0 : desiredVolume;
      const next = Math.max(0, Math.min(100, base + delta));
      desiredVolume = next;
      desiredMuted = next === 0;
      applyDesiredVolume();
      renderDockVolume();
      showFsVolTip(next, 900);
      lastReportedVolSig = desiredVolume + '|' + desiredMuted;
      sendIpc({ type: 'volume', volume: desiredVolume, muted: desiredMuted });
    }, { passive: false });

    window.addEventListener('mousemove', (ev) => {
      if (fsSeekDragging && knownDuration > 0.5) {
        const ratio = seekRatioFromEvent(ev);
        const target = ratio * knownDuration;
        knownCurrentTime = target;
        renderDockProgress(target, knownDuration, knownBuffered);
        updateFsSeekTip(ratio);
        window.valPlayer && window.valPlayer.seekTo(target);
      } else if (fsVolDragging) {
        applyDockVolFromEvent(ev);
      } else if (appFullscreenActive) {
        nudgeFsHud(2400);
      }
    }, { capture: true, passive: true });
    window.addEventListener('mouseup', () => {
      if (fsSeekDragging) {
        fsSeekDragging = false;
        fsSeekTrack.classList.remove('dragging');
        fsSeekTip.classList.remove('open');
        if (appFullscreenActive && fsHudHoverCount === 0) nudgeFsHud(1800);
      }
      if (fsVolDragging) {
        fsVolDragging = false;
        hideFsVolTipNow();
        if (appFullscreenActive && fsHudHoverCount === 0) nudgeFsHud(1800);
      }
    }, { capture: true });
    window.addEventListener('pointermove', () => {
      if (appFullscreenActive && !fsSeekDragging && !fsVolDragging) nudgeFsHud(2400);
    }, { capture: true, passive: true });

    const QUALITY_LABELS = {
      highres: '4K+',
      hd2160: '4K',
      hd1440: '1440p',
      hd1080: '1080p',
      hd720: '720p',
      large: '480p',
      medium: '360p',
      small: '240p',
      tiny: '144p',
      auto: 'Auto',
      default: 'Auto'
    };

    qBackdrop.addEventListener('click', () => {
      qBackdrop.classList.remove('open');
      qPopup.classList.remove('open');
      sendIpc({ type: 'close_quality_menu' });
    });

    function postToYoutubeIframe(payload) {
      try {
        const iframe = (player && typeof player.getIframe === 'function')
          ? player.getIframe()
          : document.querySelector('#yt-player iframe, iframe#yt-player');
        if (iframe && iframe.contentWindow) {
          iframe.contentWindow.postMessage(payload, '*');
        }
      } catch (e) {}
    }

    window.addEventListener('message', (event) => {
      const data = event.data;
      if (data && data.__valQualityReport === true) {
        const current = data.current || 'auto';
        const available = Array.isArray(data.available) ? data.available : [];
        const sig = current + '|' + available.join(',');
        if (sig !== lastQualitySig) {
          lastQualitySig = sig;
          sendIpc({ type: 'quality', current, available });
        }
      } else if (data && data.__valDefaultsApplied === true) {
        if (!awaitingRevealSeq || data.loadSeq === awaitingRevealSeq) {
          revealPlayerNow();
        }
      } else if (data && data.__valAvatarReport === true) {
        const url = typeof data.url === 'string' ? data.url : '';
        if (url && url !== lastAvatarUrl) {
          lastAvatarUrl = url;
          sendIpc({ type: 'channel_avatar', url });
        }
      } else if (data && data.__valAdState === true) {
        const nextAd = Boolean(data.adShowing);
        const wasAd = knownAdShowing;
        knownAdShowing = nextAd;
        stageEl.classList.toggle('ad-showing', nextAd);
        if (nextAd) {
          revealPlayerNow();
        } else if (wasAd && activeVideoId) {
          applyDesiredVolume();
          enforcedForSeq = loadSeq;
          postToYoutubeIframe({
            __valApplyDefaults: true,
            loadSeq: loadSeq,
            quality: desiredQuality
          });
        }
      } else if (data && data.__valLiveReport === true && data.isLive === true) {
        knownIsLive = true;
        renderDockProgress(0, 0, 1);
        if (reportedLiveForSeq !== loadSeq) {
          reportedLiveForSeq = loadSeq;
          sendIpc({ type: 'live', is_live: true });
        }
      } else if (data && data.__valVolumeReport === true) {
        if (!awaitingRevealSeq) {
          const vol = Math.max(0, Math.min(100, Math.round(Number(data.volume) || 0)));
          const muted = Boolean(data.muted);
          if (muted !== desiredMuted || (!muted && Math.abs(vol - desiredVolume) >= 1)) {
            desiredVolume = vol;
            desiredMuted = muted;
            renderDockVolume();
            const sig = vol + '|' + muted;
            if (sig !== lastReportedVolSig) {
              lastReportedVolSig = sig;
              sendIpc({ type: 'volume', volume: vol, muted });
            }
          }
        }
      } else if (data && data.__valFrameMouseMove === true) {
        if (appFullscreenActive && !fsSeekDragging && !fsVolDragging) {
          nudgeFsHud(2400);
        }
      } else if (data && data.__valFrameHudState === true) {
        if (appFullscreenActive && data.visible && !fsSeekDragging && !fsVolDragging) {
          nudgeFsHud(2600);
        }
      } else if (data && data.__valExitAppFullscreen === true) {
        if (appFullscreenActive) {
          appFullscreenActive = false;
          fsHudHoverCount = 0;
          hideFsHudNow(true);
          sendIpc({ type: 'exit_app_fullscreen' });
        }
      }
    });

    // Support Space (Play/Pause), M (Mute/Unmute), Arrows (±5s), F (App-Fullscreen), and Esc
    window.addEventListener('keydown', (ev) => {
      if (ev.ctrlKey || ev.altKey || ev.metaKey) return;
      if (ev.key === 'Escape' && appFullscreenActive) {
        ev.preventDefault();
        appFullscreenActive = false;
        fsHudHoverCount = 0;
        hideFsHudNow(true);
        sendIpc({ type: 'exit_app_fullscreen' });
      } else if (ev.key === 'f' || ev.key === 'F') {
        ev.preventDefault();
        sendIpc({ type: 'toggle_app_fullscreen' });
      } else if (ev.code === 'Space' || ev.key === ' ') {
        ev.preventDefault();
        window.valPlayer && window.valPlayer.togglePlay(true);
      } else if (ev.key === 'ArrowLeft' && !knownIsLive && !knownAdShowing && knownDuration > 0.5) {
        ev.preventDefault();
        window.valPlayer && window.valPlayer.seekTo(Math.max(0, knownCurrentTime - 5));
      } else if (ev.key === 'ArrowRight' && !knownIsLive && !knownAdShowing && knownDuration > 0.5) {
        ev.preventDefault();
        window.valPlayer && window.valPlayer.seekTo(Math.min(knownDuration, knownCurrentTime + 5));
      } else if (ev.key === 'm' || ev.key === 'M') {
        ev.preventDefault();
        if (desiredMuted || desiredVolume === 0) {
          desiredMuted = false;
          if (desiredVolume === 0) desiredVolume = 50;
        } else {
          desiredMuted = true;
        }
        applyDesiredVolume();
        renderDockVolume();
        lastReportedVolSig = desiredVolume + '|' + desiredMuted;
        sendIpc({ type: 'volume', volume: desiredVolume, muted: desiredMuted });
      }
    });

    function showOverlay(title, sub, showSpinner) {
      if (revealFallbackTimer) {
        clearTimeout(revealFallbackTimer);
        revealFallbackTimer = null;
      }
      overlayTitle.textContent = title;
      overlaySub.textContent = sub;
      spinner.style.display = showSpinner ? 'block' : 'none';
      overlay.classList.remove('hidden');
    }

    function hideOverlay() {
      if (revealFallbackTimer) {
        clearTimeout(revealFallbackTimer);
        revealFallbackTimer = null;
      }
      overlay.classList.add('hidden');
    }

    function revealPlayerNow() {
      const wasAwaiting = awaitingRevealSeq !== 0;
      awaitingRevealSeq = 0;
      if (wasAwaiting && player) {
        if (!knownAdShowing) {
          try {
            if (typeof player.getCurrentTime === 'function' && typeof player.seekTo === 'function') {
              const cur = Number(player.getCurrentTime() || 0);
              if (cur > activeStartSec + 1.0 && cur < activeStartSec + 3.0) {
                player.seekTo(activeStartSec, true);
              }
            }
          } catch (e) {}
        }
        applyDesiredVolume();
      }
      hideOverlay();
    }

    function reportProgress() {
      if (!player || typeof player.getCurrentTime !== 'function') return;
      if (knownIsLive || knownAdShowing) return;
      try {
        const current = Number(player.getCurrentTime() || 0);
        const duration = Number(player.getDuration() || 0);
        const buffered = typeof player.getVideoLoadedFraction === 'function'
          ? Math.max(0, Math.min(1, Number(player.getVideoLoadedFraction() || 0)))
          : 0;
        const st = typeof player.getPlayerState === 'function' ? player.getPlayerState() : -1;
        if (st === YT.PlayerState.PLAYING && duration <= 0.5) {
          knownIsLive = true;
          if (appFullscreenActive) {
            renderDockProgress(0, 0, 1);
          }
          if (reportedLiveForSeq !== loadSeq) {
            reportedLiveForSeq = loadSeq;
            sendIpc({ type: 'live', is_live: true });
          }
          return;
        }
        if (duration > 0 && current >= 0) {
          knownDuration = duration;
          knownBuffered = buffered;
          if (!fsSeekDragging) {
            knownCurrentTime = current;
            if (appFullscreenActive && fsDock.classList.contains('visible')) {
              renderDockProgress(current, duration, buffered);
            }
          }
          const sig = Math.round(current * 2) + '|' + Math.round(duration) + '|' + Math.round(buffered * 100);
          if (sig !== lastReportedProgressSig) {
            lastReportedProgressSig = sig;
            sendIpc({ type: 'progress', current, duration, buffered });
          }
        }
      } catch (e) {}
    }

    function startProgressPolling() {
      if (progressTimer) clearInterval(progressTimer);
      let tick = 0;
      progressTimer = setInterval(() => {
        if (!player || typeof player.getPlayerState !== 'function') return;
        try {
          const st = player.getPlayerState();
          tick += 1;
          if (st === YT.PlayerState.PLAYING || tick % 4 === 0) {
            reportProgress();
          }
          if (tick % 4 === 0) {
            reportQuality(false);
          }
        } catch (e) {}
      }, 500);
    }

    function createOrLoad(videoId, startSeconds) {
      const startSec = Math.max(0, Math.floor(Number(startSeconds) || 0));
      activeVideoId = videoId;
      activeStartSec = startSec;
      lastAvatarUrl = '';
      lastReportedProgressSig = '';
      knownIsLive = false;
      knownAdShowing = false;
      stageEl.classList.remove('ad-showing');
      knownCurrentTime = 0;
      knownDuration = 0;
      loadSeq += 1;
      if (!apiReady) {
        awaitingRevealSeq = loadSeq;
        pendingVideo = { videoId, startSec };
        showOverlay(
          trJs('Video wird vorbereitet...', 'Preparing video...'),
          trJs('YouTube Player wird initialisiert.', 'Initializing YouTube player.'),
          true
        );
        return;
      }

      if (!player) {
        awaitingRevealSeq = loadSeq;
        showOverlay(trJs('Video wird geladen...', 'Loading video...'), '', true);
        const vars = {
          autoplay: 1,
          mute: 1,
          rel: 0,
          modestbranding: 1,
          playsinline: 1,
          enablejsapi: 1,
          cc_load_policy: 0,
          iv_load_policy: 3,
          origin: window.location.origin
        };
        if (hideYtControls) {
          vars.controls = 0;
          vars.fs = 0;
        }
        if (startSec >= 2) {
          vars.start = startSec;
        }
        player = new YT.Player('yt-player', {
          width: '100%',
          height: '100%',
          videoId: videoId,
          playerVars: vars,
          events: {
            onReady: function(event) {
              playerReady = true;
              applyDesiredVolume();
              startProgressPolling();
              reportQuality(true);
              if (pendingVideo) {
                const next = pendingVideo;
                pendingVideo = null;
                activeVideoId = next.videoId;
                activeStartSec = next.startSec;
                loadSeq += 1;
                awaitingRevealSeq = loadSeq;
                try { event.target.mute(); } catch (e) {}
                event.target.loadVideoById({
                  videoId: next.videoId,
                  startSeconds: next.startSec
                });
              } else {
                event.target.playVideo();
              }
            },
            onStateChange: function(event) {
              const map = {
                [-1]: 'unstarted',
                [0]: 'ended',
                [1]: 'playing',
                [2]: 'paused',
                [3]: 'buffering',
                [5]: 'cued'
              };
              const name = map[event.data] || 'unknown';
              if (event.data === 0 && knownAdShowing) {
                return;
              }
              if (event.data === 1) {
                knownIsPlaying = true;
                renderDockPlayState(false);
              } else if (event.data !== 3) {
                knownIsPlaying = false;
                renderDockPlayState(false);
              }
              if (event.data === 2) {
                reportProgress();
                revealPlayerNow();
              }
              if (event.data === 1 || event.data === 3 || event.data === 5) {
                if (!knownAdShowing) {
                  reportQuality(false);
                }
                if (knownAdShowing && event.data === 1) {
                  revealPlayerNow();
                } else if (activeVideoId && enforcedForSeq !== loadSeq && event.data === 1) {
                  enforcedForSeq = loadSeq;
                  postToYoutubeIframe({
                    __valApplyDefaults: true,
                    loadSeq: loadSeq,
                    quality: desiredQuality
                  });
                  if (awaitingRevealSeq) {
                    if (revealFallbackTimer) clearTimeout(revealFallbackTimer);
                    revealFallbackTimer = setTimeout(revealPlayerNow, 1800);
                  }
                } else if (event.data === 1 && !awaitingRevealSeq) {
                  hideOverlay();
                }
              }
              sendIpc({ type: 'state', state: name });
            },
            onPlaybackQualityChange: function(event) {
              reportQuality(true);
            },
            onError: function(event) {
              const code = event.data;
              if ((code === 150 || code === 152 || code === 153) && hideYtControls && retriedControlsSeq !== loadSeq && activeVideoId) {
                retriedControlsSeq = loadSeq;
                hideYtControls = false;
                try {
                  if (player && typeof player.destroy === 'function') player.destroy();
                } catch (e) {}
                player = null;
                playerReady = false;
                const stage = document.getElementById('stage');
                if (stage && !document.getElementById('yt-player')) {
                  const holder = document.createElement('div');
                  holder.id = 'yt-player';
                  stage.insertBefore(holder, stage.firstChild);
                }
                createOrLoad(activeVideoId, activeStartSec);
                return;
              }
              awaitingRevealSeq = 0;
              sendIpc({ type: 'error', code: code });
              let reason = trJs(
                'Dieses Video konnte nicht im eingebetteten Player geladen werden (Fehler ' + code + ').',
                'This video could not be loaded in the embedded player (Error ' + code + ').'
              );
              if (code === 101 || code === 150) {
                reason = trJs(
                  'Der Kanal hat die eingebettete Wiedergabe für dieses Video deaktiviert (Fehler ' + code + ').',
                  'The channel has disabled embedded playback for this video (Error ' + code + ').'
                );
              } else if (code === 100) {
                reason = trJs(
                  'Dieses Video ist nicht verfügbar oder wurde entfernt.',
                  'This video is unavailable or has been removed.'
                );
              }
              showOverlay(trJs('Wiedergabe eingeschränkt', 'Playback restricted'), reason, false);
            }
          }
        });
      } else if (!playerReady) {
        awaitingRevealSeq = loadSeq;
        pendingVideo = { videoId, startSec };
        showOverlay(trJs('Video wird geladen...', 'Loading video...'), '', true);
      } else {
        // Player is already initialized: switch seamlessly without a loading screen or mute gap.
        // Preferred quality and captions-off still adjust dynamically once playback begins.
        awaitingRevealSeq = 0;
        pendingVideo = null;
        hideOverlay();
        applyDesiredVolume();
        try {
          player.loadVideoById({
            videoId: videoId,
            startSeconds: startSec
          });
        } catch (e) {}
      }
    }

    window.onYouTubeIframeAPIReady = function() {
      apiReady = true;
      sendIpc({ type: 'ready' });
      if (pendingVideo) {
        const next = pendingVideo;
        pendingVideo = null;
        createOrLoad(next.videoId, next.startSec);
      } else {
        showOverlay(
          trJs('Bereit zum Abspielen', 'Ready to play'),
          trJs('Wähle ein Video aus deiner Playlist.', 'Select a video from your playlist.'),
          false
        );
      }
    };

    window.valPlayer = {
      setTheme: function(mode) {
        const clean = (mode === 'light' || mode === 'slate') ? mode : 'default';
        document.documentElement.setAttribute('data-theme', clean);
      },
      setLanguage: function(lang) {
        uiLang = lang === 'en' ? 'en' : 'de';
        document.documentElement.lang = uiLang;
        const hdr = qPopup.querySelector('.q-header');
        if (hdr) hdr.textContent = trJs('Qualität', 'Quality');
        if (fsDockTtBtn && fsDockTt.classList.contains('open')) {
          showDockTooltipNow(fsDockTtBtn);
        }
      },
      loadVideo: function(videoId, startSeconds) {
        createOrLoad(videoId, startSeconds || 0);
      },
      togglePlay: function(notifyParent) {
        if (!player || typeof player.getPlayerState !== 'function') return;
        const st = player.getPlayerState();
        if (st === YT.PlayerState.PLAYING || (st === YT.PlayerState.BUFFERING && knownIsPlaying)) {
          knownIsPlaying = false;
          renderDockPlayState(false);
          if (notifyParent) sendIpc({ type: 'play_intent', playing: false });
          reportProgress();
          player.pauseVideo();
        } else {
          knownIsPlaying = true;
          renderDockPlayState(false);
          if (notifyParent) sendIpc({ type: 'play_intent', playing: true });
          player.playVideo();
        }
      },
      pause: function() {
        if (player && typeof player.pauseVideo === 'function') {
          reportProgress();
          player.pauseVideo();
        }
      },
      setVolume: function(vol, muted) {
        desiredVolume = Math.max(0, Math.min(100, Math.round(Number(vol) || 0)));
        desiredMuted = Boolean(muted);
        lastReportedVolSig = desiredVolume + '|' + desiredMuted;
        applyDesiredVolume();
        renderDockVolume();
      },
      seekTo: function(seconds) {
        if (!player || typeof player.seekTo !== 'function' || knownAdShowing) return;
        const target = Math.max(0, Number(seconds) || 0);
        try {
          player.seekTo(target, true);
          knownCurrentTime = target;
          if (knownDuration > 0) {
            renderDockProgress(target, knownDuration, knownBuffered);
            lastReportedProgressSig = Math.round(target * 4) + '|' + Math.round(knownDuration) + '|' + Math.round(knownBuffered * 100);
            sendIpc({ type: 'progress', current: target, duration: knownDuration, buffered: knownBuffered });
          }
        } catch (e) {}
      },
      syncSeekPreview: function(visible, label, leftPx) {
        if (!visible || appFullscreenActive || knownIsLive) {
          gpuiSeekPreview.classList.remove('open');
          return;
        }
        gpuiSeekPreview.textContent = label || '';
        const clamped = Math.max(28, Math.min((window.innerWidth || 800) - 28, Number(leftPx) || 0));
        gpuiSeekPreview.style.left = clamped + 'px';
        gpuiSeekPreview.classList.add('open');
      },
      syncFullscreenMeta: function(title, channel, positionLabel, avatarUrl, hasPrev, hasNext, isLive) {
        fsTitleText.textContent = title || '';
        fsChannelText.textContent = channel || '';
        fsChannelText.style.display = channel ? 'block' : 'none';
        fsPosText.textContent = positionLabel || '';
        const initChar = (channel || title || '?').trim().charAt(0).toUpperCase() || '?';
        fsAvatarInit.textContent = initChar;
        if (avatarUrl) {
          fsAvatarImg.onload = () => {
            fsAvatarImg.style.display = 'block';
            fsAvatarInit.style.display = 'none';
          };
          fsAvatarImg.onerror = () => {
            fsAvatarImg.style.display = 'none';
            fsAvatarInit.style.display = 'block';
          };
          fsAvatarImg.src = avatarUrl;
        } else {
          fsAvatarImg.style.display = 'none';
          fsAvatarInit.style.display = 'block';
        }
        fsPrevBtn.disabled = !hasPrev;
        fsNextBtn.disabled = !hasNext;
        if (isLive) {
          knownIsLive = true;
          renderDockProgress(0, 0, 1);
        }
      },
      setPreferredQuality: function(quality) {
        if (typeof quality === 'string' && quality.length > 0) {
          desiredQuality = quality;
        }
      },
      setQuality: function(q) {
        desiredQuality = q;
        postToYoutubeIframe({ __valQualityCmd: true, quality: q });
        if (player) {
          try {
            if (q === 'auto' || q === 'default') {
              if (typeof player.setPlaybackQualityRange === 'function') {
                player.setPlaybackQualityRange('tiny', 'highres');
              }
              if (typeof player.setPlaybackQuality === 'function') {
                player.setPlaybackQuality('default');
              }
            } else {
              if (typeof player.setPlaybackQualityRange === 'function') {
                player.setPlaybackQualityRange(q, q);
              }
              if (typeof player.setPlaybackQuality === 'function') {
                player.setPlaybackQuality(q);
              }
            }
          } catch (e) {}
        }
        setTimeout(() => {
          postToYoutubeIframe({ __valQualityPing: true });
          reportQuality(true);
        }, 450);
        setTimeout(() => {
          postToYoutubeIframe({ __valQualityPing: true });
          reportQuality(true);
        }, 1400);
      },
      syncQualityMenu: function(open, current, options) {
        if (!open) {
          qBackdrop.classList.remove('open');
          qPopup.classList.remove('open');
          return;
        }
        qPopup.innerHTML = '';
        const hdr = document.createElement('div');
        hdr.className = 'q-header';
        hdr.textContent = trJs('Qualität', 'Quality');
        qPopup.appendChild(hdr);
        (options || []).forEach((q) => {
          const btn = document.createElement('button');
          btn.className = 'q-item' + ((q === current || (q === 'auto' && current === 'default')) ? ' active' : '');
          const lbl = document.createElement('span');
          lbl.textContent = QUALITY_LABELS[q] || q;
          btn.appendChild(lbl);
          if (['highres', 'hd2160', 'hd1440', 'hd1080', 'hd720'].includes(q)) {
            const hd = document.createElement('span');
            hd.className = 'q-hd';
            hd.textContent = 'HD';
            btn.appendChild(hd);
          }
          btn.addEventListener('click', (ev) => {
            ev.stopPropagation();
            qBackdrop.classList.remove('open');
            qPopup.classList.remove('open');
            sendIpc({ type: 'select_quality', quality: q });
          });
          qPopup.appendChild(btn);
        });
        qBackdrop.classList.add('open');
        qPopup.classList.add('open');
      },
      syncTooltip: function(visible, title, sub, rightCenterPx, fromTop) {
        if (!visible) {
          ttBox.classList.remove('open');
          return;
        }
        ttTitle.textContent = title || '';
        ttSub.textContent = sub || '';
        ttSub.style.display = sub ? 'block' : 'none';
        if (fromTop) {
          ttBox.style.bottom = 'auto';
          ttBox.style.top = '8px';
        } else {
          ttBox.style.top = 'auto';
          ttBox.style.bottom = '8px';
        }
        ttBox.classList.add('open');
        const halfW = (ttBox.offsetWidth || 160) / 2;
        const clampedRight = Math.max(halfW + 10, Number(rightCenterPx) || 120);
        ttBox.style.right = clampedRight + 'px';
      },
      syncAppFullscreen: function(active) {
        appFullscreenActive = Boolean(active);
        fsHudHoverCount = 0;
        fsSeekDragging = false;
        fsVolDragging = false;
        gpuiSeekPreview.classList.remove('open');
        if (appFullscreenActive) {
          renderDockPlayState(true);
          renderDockVolume();
          renderDockProgress(knownCurrentTime, knownDuration, knownBuffered);
          fsHudEls.forEach((el) => el.classList.add('fs-active'));
          void fsDock.offsetWidth;
          nudgeFsHud(2800);
        } else {
          hideFsVolTipNow();
          hideFsHudNow(true);
        }
      }
    };

    // Signal immediately that page + window.valPlayer are available
    sendIpc({ type: 'ready' });

    const tag = document.createElement('script');
    tag.src = 'https://www.youtube.com/iframe_api';
    tag.onerror = function() {
      showOverlay(
        'Keine Verbindung zu YouTube',
        'Die YouTube Player API konnte nicht geladen werden. Prüfe deine Internetverbindung.',
        false
      );
    };
    document.head.appendChild(tag);
  </script>
</body>
</html>
"#;

const YOUTUBE_FRAME_QUALITY_SCRIPT: &str = r#"
(function() {
  if (!window.location || !window.location.hostname || !window.location.hostname.includes('youtube')) {
    return;
  }
  if (window.__valFrameInit) {
    return;
  }
  window.__valFrameInit = true;

  const PIXELS_MAP = {
    highres: 2160,
    hd2160: 2160,
    hd1440: 1440,
    hd1080: 1080,
    hd720: 720,
    large: 480,
    medium: 360,
    small: 240,
    tiny: 144
  };

  function applyCaptionsShield() {
    try {
      if (!document.getElementById('val-cc-shield')) {
        const st = document.createElement('style');
        st.id = 'val-cc-shield';
        st.textContent = '.ytp-caption-window-container, .caption-window { opacity: 0 !important; visibility: hidden !important; }';
        (document.head || document.documentElement).appendChild(st);
      }
    } catch (e) {}
  }

  // Pre-seed preferred quality & permanently block auto-captions flash BEFORE YouTube boots!
  (function preseedStorage() {
    try {
      applyCaptionsShield();
      const initQ = window.__VAL_INIT_QUALITY || 'hd1080';
      if (initQ && initQ !== 'auto' && initQ !== 'default' && PIXELS_MAP[initQ]) {
        const pxVal = PIXELS_MAP[initQ];
        const now = Date.now();
        const payload = JSON.stringify({
          data: JSON.stringify({ quality: pxVal, previousQuality: pxVal }),
          expiration: now + 86400000 * 30,
          creation: now
        });
        try { localStorage.setItem('yt-player-quality', payload); } catch (e) {}
        try { sessionStorage.setItem('yt-player-quality', payload); } catch (e) {}
      }
    } catch (e) {}
  })();

  function getMoviePlayer() {
    return document.getElementById('movie_player') || document.querySelector('.html5-video-player');
  }

  let lastAvatarVideoId = '';
  let lastSentAvatarUrl = '';
  let lastSentVolSig = '';
  let lastSentQualitySig = '';
  let lastSentLiveVideoId = '';

  function getCurrentVideoId(mp) {
    try {
      const vd = mp && typeof mp.getVideoData === 'function' ? mp.getVideoData() : null;
      return (vd && typeof vd.video_id === 'string') ? vd.video_id : '';
    } catch (e) {
      return '';
    }
  }

  function reportAvatarToParent(mp) {
    try {
      const vid = getCurrentVideoId(mp);
      if (vid && vid === lastAvatarVideoId && lastSentAvatarUrl) {
        return;
      }
      let url = '';
      const imgEl = document.querySelector(
        '.ytp-title-channel-logo img, a.ytp-title-channel-logo img, img.ytp-title-channel-logo, img[src*="yt3.ggpht.com"], img[src*="yt3.googleusercontent.com"]'
      );
      if (imgEl && imgEl.src && imgEl.src.startsWith('http')) {
        url = imgEl.src;
      } else {
        const el = document.querySelector('.ytp-title-channel-logo');
        if (el) {
          const bg = (el.style && el.style.backgroundImage) || getComputedStyle(el).backgroundImage || '';
          const m = bg.match(/url\(["']?(https?:\/\/[^"')]+)["']?\)/i);
          if (m && m[1]) url = m[1];
        }
      }
      if (url) {
        if (vid) lastAvatarVideoId = vid;
        if (url !== lastSentAvatarUrl) {
          lastSentAvatarUrl = url;
          window.parent.postMessage({ __valAvatarReport: true, url }, '*');
        }
      }
    } catch (e) {}
  }

  function reportVolumeToParent(force) {
    try {
      const mp = getMoviePlayer();
      if (!mp || typeof mp.isMuted !== 'function' || typeof mp.getVolume !== 'function') return;
      const muted = Boolean(mp.isMuted());
      const volume = Math.max(0, Math.min(100, Math.round(Number(mp.getVolume()) || 0)));
      const sig = volume + '|' + muted;
      if (force || sig !== lastSentVolSig) {
        lastSentVolSig = sig;
        window.parent.postMessage({ __valVolumeReport: true, volume, muted }, '*');
      }
    } catch (e) {}
  }

  function isAdShowing(mp) {
    try {
      if (mp && (mp.classList.contains('ad-showing') || mp.classList.contains('ad-interrupting'))) {
        return true;
      }
      return Boolean(document.querySelector(
        '.ytp-ad-player-overlay, .ytp-ad-player-overlay-layout, .ytp-skip-ad-button, .ytp-ad-skip-button, .ytp-ad-skip-button-modern'
      ));
    } catch (e) {
      return false;
    }
  }

  let lastAdShowing = null;
  function emitAdState(mp) {
    const adShowing = isAdShowing(mp);
    if (adShowing !== lastAdShowing) {
      lastAdShowing = adShowing;
      try {
        document.documentElement.classList.toggle('val-ad-active', adShowing);
      } catch (e) {}
      try {
        window.parent.postMessage({ __valAdState: true, adShowing }, '*');
      } catch (e) {}
    }
    return adShowing;
  }

  function reportToParent(force) {
    const mp = getMoviePlayer();
    if (!mp || typeof mp.getPlaybackQuality !== 'function') return;
    try {
      if (emitAdState(mp)) {
        return;
      }
      const ps = typeof mp.getPlayerState === 'function' ? mp.getPlayerState() : -1;
      if ((ps === 1 || ps === 2) && (!document.getElementById('val-clean-top') || !document.documentElement.classList.contains('val-v-ready'))) {
        ensureCleanTopOverlayCss(true);
      }
      const vid = getCurrentVideoId(mp);
      let isLive = false;
      try {
        const vd = typeof mp.getVideoData === 'function' ? mp.getVideoData() : null;
        if (vd && (vd.isLive === true || vd.isLive === 1)) isLive = true;
        if (!isLive && typeof mp.getPlayerResponse === 'function') {
          const pr = mp.getPlayerResponse();
          if (pr && ((pr.videoDetails && pr.videoDetails.isLive === true)
              || (pr.microformat && pr.microformat.playerMicroformatRenderer
                  && pr.microformat.playerMicroformatRenderer.liveBroadcastDetails
                  && pr.microformat.playerMicroformatRenderer.liveBroadcastDetails.isLiveNow === true))) {
            isLive = true;
          }
        }
      } catch (e) {}
      if (isLive && (force || !vid || vid !== lastSentLiveVideoId)) {
        if (vid) lastSentLiveVideoId = vid;
        window.parent.postMessage({ __valLiveReport: true, isLive: true }, '*');
      }
      const current = mp.getPlaybackQuality() || 'auto';
      const available = typeof mp.getAvailableQualityLevels === 'function'
        ? (mp.getAvailableQualityLevels() || [])
        : [];
      const qSig = current + '|' + available.join(',');
      if (force || qSig !== lastSentQualitySig) {
        lastSentQualitySig = qSig;
        window.parent.postMessage({ __valQualityReport: true, current, available }, '*');
      }
    } catch (e) {}
    reportAvatarToParent(mp);
    reportVolumeToParent(force);
  }

  let enforcedDefaultsSeq = 0;

  function enforceCaptionsOff() {
    try {
      applyCaptionsShield();
      const btn = document.querySelector('.ytp-subtitles-button');
      const mp = getMoviePlayer();
      if (btn && btn.getAttribute('aria-pressed') === 'true') {
        btn.click();
      }
      if (mp) {
        if (typeof mp.setOption === 'function') {
          try { mp.setOption('captions', 'track', {}); } catch (e) {}
        }
        if (typeof mp.unloadModule === 'function') {
          try { mp.unloadModule('captions'); } catch (e) {}
        }
      }
    } catch (e) {}
  }

  function clickNativeQualityMenu(targetQuality) {
    try {
      const settingsBtn = document.querySelector('.ytp-settings-button');
      if (!settingsBtn) return;

      const wasOpen = settingsBtn.getAttribute('aria-expanded') === 'true';
      if (!wasOpen) settingsBtn.click();

      setTimeout(() => {
        const items = Array.from(document.querySelectorAll('.ytp-panel-menu .ytp-menuitem'));
        const qualityRow = items.find((el) => {
          const txt = (el.textContent || '').toLowerCase();
          return txt.includes('qualität') || txt.includes('quality');
        });
        if (!qualityRow) {
          if (!wasOpen && settingsBtn.getAttribute('aria-expanded') === 'true') settingsBtn.click();
          return;
        }
        qualityRow.click();

        setTimeout(() => {
          const qItems = Array.from(document.querySelectorAll('.ytp-quality-menu .ytp-menuitem, .ytp-panel-menu .ytp-menuitem'));
          const pxTarget = PIXELS_MAP[targetQuality];
          let match = null;
          if (targetQuality === 'auto' || targetQuality === 'default') {
            match = qItems.find((el) => (el.textContent || '').toLowerCase().includes('auto'));
          } else if (pxTarget) {
            const needle = pxTarget + 'p';
            match = qItems.find((el) => (el.textContent || '').toLowerCase().includes(needle));
          }
          if (match) {
            match.click();
          } else if (settingsBtn.getAttribute('aria-expanded') === 'true') {
            settingsBtn.click();
          }
          setTimeout(reportToParent, 350);
        }, 60);
      }, 60);
    } catch (e) {}
  }

  function applyQuality(q) {
    const mp = getMoviePlayer();
    if (!mp) return;
    try {
      const now = Date.now();
      if (q === 'auto' || q === 'default') {
        try {
          localStorage.removeItem('yt-player-quality');
          sessionStorage.removeItem('yt-player-quality');
        } catch (e) {}
        if (typeof mp.setPlaybackQualityRange === 'function') {
          mp.setPlaybackQualityRange('tiny', 'highres');
        }
        if (typeof mp.setPlaybackQuality === 'function') {
          mp.setPlaybackQuality('auto');
        }
        setTimeout(() => {
          clickNativeQualityMenu('auto');
        }, 120);
      } else {
        const pxVal = PIXELS_MAP[q] || 720;
        const payload = JSON.stringify({
          data: JSON.stringify({ quality: pxVal, previousQuality: pxVal }),
          expiration: now + 86400000 * 30,
          creation: now
        });
        try {
          localStorage.setItem('yt-player-quality', payload);
          sessionStorage.setItem('yt-player-quality', payload);
        } catch (e) {}

        if (typeof mp.setPlaybackQualityRange === 'function') {
          mp.setPlaybackQualityRange(q, q);
        }
        if (typeof mp.setPlaybackQuality === 'function') {
          mp.setPlaybackQuality(q);
        }

        // Verify whether #movie_player actually switched; if YouTube ABR resisted, use native menu
        setTimeout(() => {
          const active = typeof mp.getPlaybackQuality === 'function' ? mp.getPlaybackQuality() : '';
          if (active !== q) {
            clickNativeQualityMenu(q);
          } else {
            reportToParent();
          }
        }, 180);
      }
    } catch (e) {}
  }

  function markVideoAncestors() {
    try {
      const v = document.querySelector('video');
      if (!v) return false;
      let cur = v;
      while (cur && cur !== document.body && cur !== document.documentElement) {
        if (!cur.classList.contains('val-v-keep')) {
          cur.classList.add('val-v-keep');
        }
        cur = cur.parentElement;
      }
      document.documentElement.classList.add('val-v-ready');
      return true;
    } catch (e) {
      return false;
    }
  }

  function ensureCleanTopOverlayCss(scanShadowRoots) {
    try {
      markVideoAncestors();
      const css = [
        'html.val-v-ready:not(.val-ad-active) body > :not(.val-v-keep):not(script):not(style),',
        'html.val-v-ready:not(.val-ad-active) .val-v-keep > :not(.val-v-keep) {',
        '  visibility: hidden !important;',
        '  opacity: 0 !important;',
        '  pointer-events: none !important;',
        '}',
        'html.val-v-ready:not(.val-ad-active) .ytp-spinner,',
        'html.val-v-ready:not(.val-ad-active) .ytp-spinner * {',
        '  animation: none !important;',
        '}'
      ].join('\n');
      let injected = false;
      if (!document.getElementById('val-clean-top')) {
        const st = document.createElement('style');
        st.id = 'val-clean-top';
        st.textContent = css;
        (document.head || document.documentElement).appendChild(st);
        injected = true;
      }
      // Scan open Shadow DOM overlay hosts only on initial injection or video load (not during ads or every second)
      if ((injected || scanShadowRoots) && !isAdShowing(getMoviePlayer())) {
        document.querySelectorAll('*').forEach((el) => {
          if (el.shadowRoot && !el.shadowRoot.getElementById('val-clean-top')) {
            const st = document.createElement('style');
            st.id = 'val-clean-top';
            st.textContent = ':host, * { visibility: hidden !important; opacity: 0 !important; pointer-events: none !important; animation: none !important; }';
            el.shadowRoot.appendChild(st);
          }
        });
      }
    } catch (e) {}
  }

  function applyVideoDefaults(seq, preferredQuality) {
    ensureCleanTopOverlayCss(true);
    if (seq && enforcedDefaultsSeq === seq) {
      window.parent.postMessage({ __valDefaultsApplied: true, loadSeq: seq }, '*');
      return;
    }
    enforcedDefaultsSeq = seq || 0;

    const mp = getMoviePlayer();
    let switchedQuality = false;
    if (mp && preferredQuality && preferredQuality !== 'auto' && preferredQuality !== 'default') {
      try {
        const levels = typeof mp.getAvailableQualityLevels === 'function'
          ? (mp.getAvailableQualityLevels() || []).filter((l) => l && l !== 'auto' && l !== 'default')
          : [];
        let targetQ = preferredQuality;
        if (levels.length > 0 && !levels.includes(targetQ)) {
          // Pick the highest quality that does not exceed preferredQuality, or highest available
          const prefPx = PIXELS_MAP[targetQ] || 1080;
          const under = levels.find((l) => (PIXELS_MAP[l] || 0) <= prefPx);
          targetQ = under || levels[0];
        }
        const current = typeof mp.getPlaybackQuality === 'function' ? mp.getPlaybackQuality() : '';
        if (targetQ && current !== targetQ) {
          switchedQuality = true;
          applyQuality(targetQ);
        }
      } catch (e) {}
    }

    // Keep subtitles permanently disabled
    enforceCaptionsOff();
    setTimeout(enforceCaptionsOff, 400);
    setTimeout(enforceCaptionsOff, 1100);

    // Keep the loading overlay visible briefly until quality & captions have settled, then reveal cleanly
    const settleMs = switchedQuality ? 520 : 280;
    setTimeout(() => {
      reportToParent();
      window.parent.postMessage({ __valDefaultsApplied: true, loadSeq: seq }, '*');
    }, settleMs);
  }

  window.addEventListener('message', (event) => {
    const d = event.data;
    if (!d) return;
    if (d.__valQualityCmd === true && typeof d.quality === 'string') {
      applyQuality(d.quality);
    } else if (d.__valQualityPing === true) {
      reportToParent(true);
    } else if (d.__valApplyDefaults === true) {
      applyVideoDefaults(Number(d.loadSeq) || 0, d.quality || 'hd1080');
    }
  });

  let lastMovePing = 0;
  function notifyParentMove() {
    const now = Date.now();
    if (now - lastMovePing >= 180) {
      lastMovePing = now;
      try {
        window.parent.postMessage({ __valFrameMouseMove: true }, '*');
      } catch (e) {}
    }
  }
  document.addEventListener('pointermove', notifyParentMove, { capture: true, passive: true });
  document.addEventListener('mousemove', notifyParentMove, { capture: true, passive: true });
  document.addEventListener('mousedown', notifyParentMove, { capture: true, passive: true });

  // Keep floating fullscreen HUD & ad state synced immediately with #movie_player classes
  let lastHudVisible = null;
  function attachHudObserver() {
    const mp = getMoviePlayer();
    if (!mp || mp.__valHudObserved) return;
    mp.__valHudObserved = true;
    const emitHud = () => {
      emitAdState(mp);
      const visible = !mp.classList.contains('ytp-autohide');
      if (visible !== lastHudVisible) {
        lastHudVisible = visible;
        try {
          window.parent.postMessage({ __valFrameHudState: true, visible }, '*');
        } catch (e) {}
      }
    };
    emitAdState(mp);
    const obs = new MutationObserver(emitHud);
    obs.observe(mp, { attributes: true, attributeFilter: ['class'] });
  }

  // Low-frequency fallback heartbeat for quality/volume/avatar sync + one-shot HUD observer attachment
  setInterval(() => {
    reportToParent(false);
    attachHudObserver();
  }, 2500);

  window.addEventListener('keydown', (ev) => {
    if (ev.key === 'm' || ev.key === 'M') {
      setTimeout(() => reportVolumeToParent(true), 80);
      setTimeout(() => reportVolumeToParent(true), 250);
    } else if (ev.key === 'Escape' && !document.fullscreenElement) {
      try {
        window.parent.postMessage({ __valExitAppFullscreen: true }, '*');
      } catch (e) {}
    }
  }, true);
})();
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use std::pin::pin;
    use std::task::{Context, RawWaker, RawWakerVTable};

    fn noop_waker() -> Waker {
        unsafe fn clone(_: *const ()) -> RawWaker {
            RawWaker::new(std::ptr::null(), &VTABLE)
        }
        unsafe fn noop(_: *const ()) {}
        static VTABLE: RawWakerVTable = RawWakerVTable::new(clone, noop, noop, noop);
        unsafe { Waker::from_raw(RawWaker::new(std::ptr::null(), &VTABLE)) }
    }

    #[test]
    fn ipc_event_queue_batches_and_closes_cleanly() {
        let q = IpcEventQueue::new();
        let waker = noop_waker();
        let mut cx = Context::from_waker(&waker);

        {
            let mut fut = pin!(q.next_batch());
            assert!(matches!(fut.as_mut().poll(&mut cx), Poll::Pending));
            q.push(PlayerIpcEvent::Ready);
            q.push(PlayerIpcEvent::NextVideo);
            match fut.as_mut().poll(&mut cx) {
                Poll::Ready(Some(batch)) => assert_eq!(batch.len(), 2),
                _ => panic!("expected batch of 2 events"),
            }
        }

        q.close();
        let mut fut = pin!(q.next_batch());
        assert!(matches!(fut.as_mut().poll(&mut cx), Poll::Ready(None)));
    }
}
