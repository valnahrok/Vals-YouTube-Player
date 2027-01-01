#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod assets;
mod i18n;
mod models;
mod player_bridge;
mod storage;
mod theme;
mod ui;
mod updater;
mod youtube;

use assets::AppAssets;
use gpui::{
    App, AppContext, Bounds, DisplayId, Pixels, Point, TitlebarOptions, Window, WindowBounds,
    WindowOptions, px, size,
};
use models::{SavedWindowMode, SavedWindowState};
use ui::AppView;

fn apply_native_window_icon(window: &Window) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::ffi::c_void;
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        ICON_BIG, ICON_SMALL, IMAGE_ICON, LR_DEFAULTSIZE, LR_SHARED, LoadImageW, SendMessageW,
        WM_SETICON,
    };
    use windows_core::PCWSTR;

    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let hwnd = match handle.as_raw() {
        RawWindowHandle::Win32(win32) => HWND(win32.hwnd.get() as *mut c_void),
        _ => return,
    };

    unsafe {
        if let Ok(hinstance) = GetModuleHandleW(PCWSTR::null()) {
            // Win32 MAKEINTRESOURCEW(1): integer resource ID 1 embedded by app.rc (must stay exact address 1).
            let res_id = PCWSTR(std::ptr::without_provenance(1));
            if let Ok(big) = LoadImageW(
                Some(hinstance.into()),
                res_id,
                IMAGE_ICON,
                48,
                48,
                LR_SHARED,
            ) {
                let _ = SendMessageW(
                    hwnd,
                    WM_SETICON,
                    Some(WPARAM(ICON_BIG as usize)),
                    Some(LPARAM(big.0 as isize)),
                );
            }
            if let Ok(small) = LoadImageW(
                Some(hinstance.into()),
                res_id,
                IMAGE_ICON,
                16,
                16,
                LR_SHARED | LR_DEFAULTSIZE,
            ) {
                let _ = SendMessageW(
                    hwnd,
                    WM_SETICON,
                    Some(WPARAM(ICON_SMALL as usize)),
                    Some(LPARAM(small.0 as isize)),
                );
            }
        }
    }
}

fn install_shutdown_guard(window: &Window) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::ffi::c_void;
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::{
        SendMessageW, WM_CLOSE, WM_ENDSESSION, WM_NCDESTROY, WM_QUERYENDSESSION,
    };

    const SHUTDOWN_SUBCLASS_ID: usize = 0x5659_5450;

    unsafe extern "system" fn shutdown_subclass_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        uid_subclass: usize,
        _ref_data: usize,
    ) -> LRESULT {
        match msg {
            WM_QUERYENDSESSION => LRESULT(1),
            WM_ENDSESSION => {
                if wparam.0 != 0 {
                    player_bridge::mark_system_shutting_down();
                    let _ = unsafe {
                        SendMessageW(hwnd, WM_CLOSE, Some(WPARAM(0)), Some(LPARAM(0)))
                    };
                }
                LRESULT(0)
            }
            WM_NCDESTROY => {
                let _ = unsafe {
                    RemoveWindowSubclass(hwnd, Some(shutdown_subclass_proc), uid_subclass)
                };
                unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
            }
            _ => unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) },
        }
    }

    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let hwnd = match handle.as_raw() {
        RawWindowHandle::Win32(win32) => HWND(win32.hwnd.get() as *mut c_void),
        _ => return,
    };

    let _ = unsafe {
        SetWindowSubclass(hwnd, Some(shutdown_subclass_proc), SHUTDOWN_SUBCLASS_ID, 0)
    };
}

fn resolve_initial_window_bounds(
    saved: Option<&SavedWindowState>,
    cx: &App,
) -> (WindowBounds, Option<DisplayId>) {
    let default_size = size(px(1360.0), px(840.0));

    let Some(ws) = saved.filter(|s| s.is_valid()) else {
        let centered = Bounds::centered(None, default_size, cx);
        return (WindowBounds::Windowed(centered), None);
    };

    let width = ws.width.max(520.0);
    let height = ws.height.max(340.0);
    let desired_size = size(px(width), px(height));
    let desired_bounds: Bounds<Pixels> = Bounds {
        origin: Point {
            x: px(ws.x),
            y: px(ws.y),
        },
        size: desired_size,
    };

    // Check if the saved position is visible on any currently connected display
    let matched_display = cx.displays().into_iter().find(|display| {
        let db = display.bounds();
        let left = f32::from(db.origin.x);
        let top = f32::from(db.origin.y);
        let right = left + f32::from(db.size.width);
        let bottom = top + f32::from(db.size.height);

        let win_right = ws.x + width;
        let win_bottom = ws.y + height;

        // Require at least 80px horizontal overlap and titlebar visibility inside a display
        let overlap_x = win_right.min(right) - ws.x.max(left);
        let overlap_y = win_bottom.min(bottom) - ws.y.max(top);
        overlap_x >= 80.0 && overlap_y >= 60.0 && ws.y >= top - 40.0 && ws.y <= bottom - 40.0
    });

    let (final_bounds, display_id) = match matched_display {
        Some(display) => (desired_bounds, Some(display.id())),
        None => (Bounds::centered(None, desired_size, cx), None),
    };

    let window_bounds = match ws.mode {
        SavedWindowMode::Windowed => WindowBounds::Windowed(final_bounds),
        SavedWindowMode::Maximized => WindowBounds::Maximized(final_bounds),
        SavedWindowMode::Fullscreen => WindowBounds::Fullscreen(final_bounds),
    };

    (window_bounds, display_id)
}

fn main() {
    gpui_platform::application()
        .with_assets(AppAssets)
        .run(|cx: &mut App| {
            let saved_library = storage::load_library();
            let (window_bounds, display_id) =
                resolve_initial_window_bounds(saved_library.window_state.as_ref(), cx);

            let window_options = WindowOptions {
                window_bounds: Some(window_bounds),
                display_id,
                window_min_size: Some(size(px(520.0), px(340.0))),
                titlebar: Some(TitlebarOptions {
                    title: Some("Val's Video Player".into()),
                    appears_transparent: true,
                    traffic_light_position: None,
                }),
                ..Default::default()
            };

            cx.open_window(window_options, move |window, cx| {
                apply_native_window_icon(window);
                install_shutdown_guard(window);
                cx.new(|cx| AppView::new(saved_library, window, cx))
            })
            .detach();

            cx.activate(true);
        });
}
