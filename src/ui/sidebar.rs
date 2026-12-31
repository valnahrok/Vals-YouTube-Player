use crate::assets::icon;
use crate::i18n::{playlist_count_label, tr};
use crate::models::{AppLanguage, PlaylistDropSide};
use crate::theme::Theme;
use crate::ui::playlist_view::DraggedPlaylist;
use crate::ui::{AppTooltipTarget, AppView, Screen, SidebarPlaylistAction};
use gpui::{
    Bounds, Context, DragMoveEvent, FontWeight, InteractiveElement, IntoElement, ParentElement,
    Pixels, Render, SharedString, StatefulInteractiveElement, Styled, Window, canvas, div,
    prelude::*, px,
};
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

const SIDEBAR_EXPANDED_W: f32 = 248.0;
const SIDEBAR_COLLAPSED_W: f32 = 64.0;

pub fn animated_sidebar_width(app: &AppView) -> f32 {
    let t = app.sidebar_anim_t().clamp(0.0, 1.0);
    SIDEBAR_COLLAPSED_W + (SIDEBAR_EXPANDED_W - SIDEBAR_COLLAPSED_W) * t
}

/// Computes the anchored position for Sidebar Rail / Header hover tooltips relative to a view root.
pub fn resolve_sidebar_rail_tooltip(
    app: &AppView,
    root_bounds: Option<Bounds<Pixels>>,
) -> Option<(f32, f32, String, String)> {
    if app.active_tooltip != Some(AppTooltipTarget::SidebarRail) {
        return None;
    }
    let root_b = root_bounds?;
    let (btn, (title, sub)) = app
        .grid_tooltip_btn_bounds
        .zip(app.active_tooltip_custom.clone())?;
    let root_x = f32::from(root_b.origin.x);
    let root_y = f32::from(root_b.origin.y);
    let root_w = f32::from(root_b.size.width);
    let root_h = f32::from(root_b.size.height);
    let btn_right = (f32::from(btn.origin.x) - root_x) + f32::from(btn.size.width);
    let btn_center_y = (f32::from(btn.origin.y) - root_y) + f32::from(btn.size.height) * 0.5;
    let est_h = if sub.is_empty() { 32.0_f32 } else { 50.0_f32 };
    let left = (btn_right + 10.0).min((root_w - 220.0).max(12.0));
    let top = (btn_center_y - est_h * 0.5).clamp(10.0, (root_h - est_h - 10.0).max(10.0));
    Some((left, top, title, sub))
}

/// Renders the shared floating anchored tooltip pill used across Dashboard, Overview, and Detail views.
pub fn render_anchored_tooltip(
    left: f32,
    top: f32,
    title: String,
    sub: String,
) -> impl IntoElement {
    div()
        .absolute()
        .left(px(left))
        .top(px(top))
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
                .child(title),
        )
        .when(!sub.is_empty(), |box_el| {
            box_el.child(
                div()
                    .text_size(px(11.0))
                    .text_color(Theme::text_secondary())
                    .whitespace_nowrap()
                    .child(sub),
            )
        })
}

#[derive(Clone)]
struct DraggedFolder {
    id: String,
    name: String,
}

struct DraggedFolderGhost {
    name: String,
}

impl Render for DraggedFolderGhost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(12.0))
            .py(px(8.0))
            .rounded(px(10.0))
            .bg(Theme::bg_surface_elevated())
            .border_1()
            .border_color(Theme::primary_indigo())
            .shadow_lg()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(icon(
                "icons/folder.svg",
                14.0,
                Theme::primary_indigo_hover(),
            ))
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::BOLD)
                    .text_color(Theme::text_primary())
                    .child(self.name.clone()),
            )
    }
}

fn folder_monogram(name: &str) -> String {
    let words: Vec<&str> = name.split_whitespace().collect();
    let chars: Vec<char> = if words.len() >= 2 {
        words
            .iter()
            .take(2)
            .filter_map(|w| {
                w.chars()
                    .find(|c| c.is_alphanumeric())
                    .or_else(|| w.chars().next())
            })
            .collect()
    } else {
        name.trim().chars().take(2).collect()
    };
    let s: String = chars.into_iter().flat_map(|c| c.to_uppercase()).collect();
    if s.is_empty() { "?".to_string() } else { s }
}

struct SidebarRenderData<'a> {
    is_dashboard: bool,
    folders: &'a [(String, String, usize)],
    total_playlists: usize,
    selected_folder_id: Option<&'a str>,
    drag_folder_target: &'a Option<Option<String>>,
    reorder_target: &'a Option<(String, PlaylistDropSide)>,
    back_btn_t: f32,
    back_btn_origin_id: Option<&'a str>,
    back_btn_clickable: bool,
    playlist_action_t: f32,
    playlist_action: Option<&'a SidebarPlaylistAction>,
    playlist_action_clickable: bool,
    is_syncing: bool,
    attach_scroll: bool,
}

/// Collapsible Left Sidebar shared across Playlists Overview and Playlist Detail.
/// Smoothly animates between Expanded (248px) and Collapsed Discord-style Rail (64px)
/// with synchronized Back button expand/collapse animation and identical 40px footer button heights.
pub fn render_folders_sidebar(
    app: &AppView,
    cx: &mut Context<AppView>,
) -> impl IntoElement + use<> {
    let sidebar_t = app.sidebar_anim_t().clamp(0.0, 1.0);
    let sidebar_w = animated_sidebar_width(app);
    let back_btn_t = app.back_btn_anim_t().clamp(0.0, 1.0);
    let back_btn_clickable = app.screen == Screen::PlaylistDetail;
    let back_btn_origin_id = app
        .back_btn_origin_folder_id
        .as_deref()
        .filter(|fid| app.library.folder_exists(fid))
        .map(|fid| fid.to_string());
    let playlist_action_t = app.playlist_action_btn_anim_t().clamp(0.0, 1.0);
    let playlist_action = app.sidebar_playlist_action.clone();
    let playlist_action_clickable =
        app.screen == Screen::PlaylistDetail && app.selected_playlist().is_some();
    let is_syncing = app.busy_label.is_some();

    let total_playlists = app.library.playlists.len();
    let selected_folder_id = app
        .selected_folder_id
        .as_deref()
        .filter(|fid| app.library.folder_exists(fid))
        .map(|fid| fid.to_string());
    let drag_folder_target = app.sidebar_drag_folder_target.clone();
    let reorder_target = app.folder_drag_target.clone();

    // Single O(P) pass to compute playlist counts for every folder
    let mut folder_counts: HashMap<&str, usize> = HashMap::with_capacity(app.library.folders.len());
    for pl in &app.library.playlists {
        if let Some(fid) = pl.folder_id.as_deref() {
            *folder_counts.entry(fid).or_insert(0) += 1;
        }
    }
    let folders: Vec<(String, String, usize)> = app
        .library
        .folders
        .iter()
        .map(|f| {
            (
                f.id.clone(),
                f.name.clone(),
                folder_counts.get(f.id.as_str()).copied().unwrap_or(0),
            )
        })
        .collect();

    let make_data = |attach_scroll: bool| SidebarRenderData {
        is_dashboard: app.screen == Screen::Dashboard,
        folders: &folders,
        total_playlists,
        selected_folder_id: selected_folder_id.as_deref(),
        drag_folder_target: &drag_folder_target,
        reorder_target: &reorder_target,
        back_btn_t,
        back_btn_origin_id: back_btn_origin_id.as_deref(),
        back_btn_clickable,
        playlist_action_t,
        playlist_action: playlist_action.as_ref(),
        playlist_action_clickable,
        is_syncing,
        attach_scroll,
    };

    if sidebar_t <= 0.001 {
        let data = make_data(true);
        return div()
            .relative()
            .w(px(SIDEBAR_COLLAPSED_W))
            .flex_shrink_0()
            .h_full()
            .bg(Theme::bg_sidebar())
            .overflow_hidden()
            .child(render_collapsed_sidebar_rail(app, &data, cx))
            .into_any_element();
    }

    if sidebar_t >= 0.999 {
        let data = make_data(true);
        return div()
            .relative()
            .w(px(SIDEBAR_EXPANDED_W))
            .flex_shrink_0()
            .h_full()
            .bg(Theme::bg_sidebar())
            .overflow_hidden()
            .child(render_expanded_sidebar_panel(app, &data, cx))
            .into_any_element();
    }

    // Smooth crossfade + width clip during expand/collapse transition
    let rail_alpha = 1.0 - (sidebar_t / 0.55).clamp(0.0, 1.0);
    let expanded_alpha = ((sidebar_t - 0.12) / 0.88).clamp(0.0, 1.0);
    let track_expanded = app.sidebar_open;

    div()
        .relative()
        .w(px(sidebar_w))
        .flex_shrink_0()
        .h_full()
        .bg(Theme::bg_sidebar())
        .overflow_hidden()
        .when(rail_alpha > 0.01, |d| {
            let data = make_data(!track_expanded);
            d.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .w(px(SIDEBAR_COLLAPSED_W))
                    .h_full()
                    .opacity(rail_alpha)
                    .child(render_collapsed_sidebar_rail(app, &data, cx)),
            )
        })
        .when(expanded_alpha > 0.01, |d| {
            let data = make_data(track_expanded);
            d.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .w(px(SIDEBAR_EXPANDED_W))
                    .h_full()
                    .opacity(expanded_alpha)
                    .child(render_expanded_sidebar_panel(app, &data, cx)),
            )
        })
        .into_any_element()
}

fn render_collapsed_sidebar_rail(
    app: &AppView,
    data: &SidebarRenderData<'_>,
    cx: &mut Context<AppView>,
) -> impl IntoElement + use<> {
    let lang = app.lang();
    let dashboard_active = data.is_dashboard;
    let all_active = !data.is_dashboard && data.selected_folder_id.is_none();
    let all_drop_hover = *data.drag_folder_target == Some(None);
    let show_back_btn = data.back_btn_t > 0.005;
    let back_btn_t = data.back_btn_t;
    let back_btn_clickable = data.back_btn_clickable;

    let make_rail_back_btn = |target_name: String, cx: &mut Context<AppView>| {
        let grp = SharedString::from("grp-rail-back-overview");
        let btn_bounds: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));
        let btn_bounds_hover = btn_bounds.clone();
        let tooltip_title = tr(lang, "Zurück", "Back").to_string();
        let tooltip_sub = match lang {
            AppLanguage::De => format!("Zurück zu {}", target_name),
            AppLanguage::En => format!("Back to {}", target_name),
        };
        div()
            .w_full()
            .h(px(38.0 * back_btn_t))
            .pt(px(4.0 * back_btn_t))
            .overflow_hidden()
            .opacity(back_btn_t)
            .flex()
            .items_start()
            .justify_center()
            .child(
                div()
                    .id("rail-back-to-overview")
                    .group(grp.clone())
                    .relative()
                    .size(px(34.0))
                    .flex_shrink_0()
                    .rounded(px(11.0))
                    .bg(Theme::primary_indigo_soft())
                    .border_1()
                    .border_color(Theme::primary_indigo_border())
                    .when(back_btn_clickable, |d| {
                        d.hover(|s| {
                            s.bg(Theme::primary_indigo())
                                .border_color(Theme::primary_indigo_hover())
                        })
                        .cursor_pointer()
                        .on_hover(cx.listener(move |this, hovered, _, cx| {
                            this.set_custom_tooltip_hover(
                                AppTooltipTarget::SidebarRail,
                                btn_bounds_hover.get(),
                                tooltip_title.clone(),
                                tooltip_sub.clone(),
                                140,
                                *hovered,
                                cx,
                            );
                        }))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.clear_tooltip(cx);
                            this.open_playlists_screen(cx);
                        }))
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        canvas(
                            move |bounds, _window, _cx| {
                                btn_bounds.set(Some(bounds));
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
                    .child(
                        icon("icons/arrow-left.svg", 14.0, Theme::primary_indigo_hover())
                            .group_hover(grp, |s| s.text_color(gpui::white())),
                    ),
            )
    };

    div()
        .w(px(SIDEBAR_COLLAPSED_W))
        .h_full()
        .bg(Theme::bg_sidebar())
        .flex()
        .flex_col()
        .items_center()
        .overflow_hidden()
        // Top: Expand Sidebar Toggle (flows seamlessly below Custom Titlebar)
        .child(
            div()
                .w_full()
                .h(px(46.0))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .child({
                    let grp = SharedString::from("grp-rail-expand");
                    let btn_bounds: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));
                    let btn_bounds_hover = btn_bounds.clone();
                    div()
                        .id("rail-expand-btn")
                        .group(grp.clone())
                        .relative()
                        .size(px(36.0))
                        .rounded(px(10.0))
                        .hover(|s| s.bg(Theme::bg_surface_hover()))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_hover(cx.listener(move |this, hovered, _, cx| {
                            this.set_custom_tooltip_hover(
                                AppTooltipTarget::SidebarRail,
                                btn_bounds_hover.get(),
                                tr(lang, "Seitenleiste ausklappen", "Expand sidebar").to_string(),
                                String::new(),
                                160,
                                *hovered,
                                cx,
                            );
                        }))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.toggle_sidebar(cx);
                        }))
                        .child(
                            canvas(
                                move |bounds, _window, _cx| {
                                    btn_bounds.set(Some(bounds));
                                },
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .inset_0(),
                        )
                        .child(
                            icon("icons/panel-left.svg", 16.0, Theme::text_secondary())
                                .group_hover(grp, |s| s.text_color(Theme::text_primary())),
                        )
                }),
        )
        // Middle: Scrollable Discord-Style Folder Tiles
        .child(
            div()
                .id("rail-folders-scroll")
                .when(data.attach_scroll, |d| {
                    d.track_scroll(&app.sidebar_scroll_handle)
                })
                .w_full()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .py(px(10.0))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(8.0))
                // Top Tile: Dashboard / Home
                .child({
                    let btn_bounds: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));
                    let btn_bounds_hover = btn_bounds.clone();
                    let dash_label = tr(lang, "Dashboard", "Dashboard");
                    let dash_sub = tr(lang, "Verlauf & Statistiken", "History & Statistics");
                    div()
                        .relative()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(dashboard_active, |d| {
                            d.child(
                                div()
                                    .absolute()
                                    .left_0()
                                    .w(px(3.5))
                                    .h(px(22.0))
                                    .rounded_r(px(999.0))
                                    .bg(Theme::primary_indigo_hover()),
                            )
                        })
                        .child(
                            div()
                                .id("rail-dashboard")
                                .relative()
                                .size(px(42.0))
                                .rounded(px(13.0))
                                .bg(if dashboard_active {
                                    Theme::primary_indigo()
                                } else {
                                    Theme::bg_surface_elevated()
                                })
                                .border_1()
                                .border_color(if dashboard_active {
                                    Theme::primary_indigo_hover()
                                } else {
                                    Theme::border_subtle()
                                })
                                .hover(move |s| {
                                    if dashboard_active {
                                        s
                                    } else {
                                        s.bg(Theme::primary_indigo_soft())
                                            .border_color(Theme::primary_indigo_border())
                                    }
                                })
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .on_hover(cx.listener(move |this, hovered, _, cx| {
                                    this.set_custom_tooltip_hover(
                                        AppTooltipTarget::SidebarRail,
                                        btn_bounds_hover.get(),
                                        dash_label.to_string(),
                                        dash_sub.to_string(),
                                        140,
                                        *hovered,
                                        cx,
                                    );
                                }))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.clear_tooltip(cx);
                                    this.open_dashboard_screen(cx);
                                }))
                                .child(
                                    canvas(
                                        move |bounds, _window, _cx| {
                                            btn_bounds.set(Some(bounds));
                                        },
                                        |_, _, _, _| {},
                                    )
                                    .absolute()
                                    .inset_0(),
                                )
                                .child(icon(
                                    "icons/home.svg",
                                    18.0,
                                    if dashboard_active {
                                        gpui::white().into()
                                    } else {
                                        Theme::text_secondary()
                                    },
                                )),
                        )
                })
                // Root Tile: "Alle Playlisten" + smoothly animated Back Button underneath
                .child({
                    let btn_bounds: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));
                    let btn_bounds_hover = btn_bounds.clone();
                    let count_sub = playlist_count_label(lang, data.total_playlists);
                    let all_label = tr(lang, "Alle Playlisten", "All Playlists");
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .items_center()
                        .child(
                            div()
                                .relative()
                                .w_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .when(all_active, |d| {
                                    d.child(
                                        div()
                                            .absolute()
                                            .left_0()
                                            .w(px(3.5))
                                            .h(px(22.0))
                                            .rounded_r(px(999.0))
                                            .bg(Theme::primary_indigo_hover()),
                                    )
                                })
                                .child(
                                    div()
                                        .id("rail-folder-all")
                                        .relative()
                                        .size(px(42.0))
                                        .rounded(px(13.0))
                                        .bg(if all_active || all_drop_hover {
                                            Theme::primary_indigo()
                                        } else {
                                            Theme::bg_surface_elevated()
                                        })
                                        .border_1()
                                        .border_color(if all_drop_hover || all_active {
                                            Theme::primary_indigo_hover()
                                        } else {
                                            Theme::border_subtle()
                                        })
                                        .hover(move |s| {
                                            if all_active {
                                                s
                                            } else {
                                                s.bg(Theme::primary_indigo_soft())
                                                    .border_color(Theme::primary_indigo_border())
                                            }
                                        })
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .on_hover(cx.listener(move |this, hovered, _, cx| {
                                            this.set_custom_tooltip_hover(
                                                AppTooltipTarget::SidebarRail,
                                                btn_bounds_hover.get(),
                                                all_label.to_string(),
                                                count_sub.clone(),
                                                140,
                                                *hovered,
                                                cx,
                                            );
                                        }))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.select_folder(None, cx);
                                        }))
                                        .on_drag_move(cx.listener(
                                            |this,
                                             evt: &DragMoveEvent<DraggedPlaylist>,
                                             _window,
                                             cx| {
                                                if evt.bounds.contains(&evt.event.position) {
                                                    this.update_playlist_drag_target(None, cx);
                                                    this.update_sidebar_drag_folder_target(
                                                        Some(None),
                                                        cx,
                                                    );
                                                } else if this.sidebar_drag_folder_target
                                                    == Some(None)
                                                {
                                                    this.update_sidebar_drag_folder_target(
                                                        None, cx,
                                                    );
                                                }
                                            },
                                        ))
                                        .on_drop(cx.listener(
                                            |this, dragged: &DraggedPlaylist, _window, cx| {
                                                this.move_playlist_to_folder(&dragged.id, None, cx);
                                            },
                                        ))
                                        .child(
                                            canvas(
                                                move |bounds, _window, _cx| {
                                                    btn_bounds.set(Some(bounds));
                                                },
                                                |_, _, _, _| {},
                                            )
                                            .absolute()
                                            .inset_0(),
                                        )
                                        .child(icon(
                                            "icons/layers.svg",
                                            18.0,
                                            if all_active || all_drop_hover {
                                                gpui::white().into()
                                            } else {
                                                Theme::text_secondary()
                                            },
                                        )),
                                ),
                        )
                        .when(show_back_btn && data.back_btn_origin_id.is_none(), |d| {
                            d.child(make_rail_back_btn(all_label.to_string(), cx))
                        })
                })
                // Subtle Discord-style horizontal separator pill
                .child(
                    div()
                        .w(px(28.0))
                        .h(px(2.0))
                        .rounded(px(999.0))
                        .bg(Theme::border_subtle()),
                )
                // Custom Folder Tiles (draggable to reorder + drop target for playlists)
                .children(data.folders.iter().map(|(fid, fname, fcount)| {
                    let is_active =
                        !data.is_dashboard && data.selected_folder_id == Some(fid.as_str());
                    let is_back_host =
                        show_back_btn && data.back_btn_origin_id == Some(fid.as_str());
                    let is_pl_drop = data.drag_folder_target.as_ref() == Some(&Some(fid.clone()));
                    let folder_drop_side = data.reorder_target.as_ref().and_then(|(tid, side)| {
                        if tid == fid { Some(*side) } else { None }
                    });
                    let monogram = folder_monogram(fname);
                    let count_sub = playlist_count_label(lang, *fcount);
                    let fname_tt = fname.clone();
                    let fid_select = fid.clone();
                    let fid_pl_move = fid.clone();
                    let fid_pl_drop = fid.clone();
                    let fid_f_move = fid.clone();
                    let fid_f_drop = fid.clone();
                    let fid_drag_check = fid.clone();
                    let drag_payload = DraggedFolder {
                        id: fid.clone(),
                        name: fname.clone(),
                    };
                    let btn_bounds: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));
                    let btn_bounds_hover = btn_bounds.clone();
                    let fname_back = fname.clone();

                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .items_center()
                        .child(
                            div()
                                .id(SharedString::from(format!("rail-folder-slot-{}", fid)))
                                .relative()
                                .w_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .on_drag(drag_payload, |drag, _cursor, _window, cx| {
                                    let name = drag.name.clone();
                                    cx.new(|_| DraggedFolderGhost { name })
                                })
                                .on_drag_move(cx.listener(
                                    move |this, evt: &DragMoveEvent<DraggedFolder>, _window, cx| {
                                        if evt.drag(cx).id == fid_f_move {
                                            return;
                                        }
                                        if evt.bounds.contains(&evt.event.position) {
                                            let mid_y = f32::from(evt.bounds.origin.y)
                                                + f32::from(evt.bounds.size.height) * 0.5;
                                            let side = if f32::from(evt.event.position.y) < mid_y {
                                                PlaylistDropSide::Before
                                            } else {
                                                PlaylistDropSide::After
                                            };
                                            this.update_folder_drag_target(
                                                Some((fid_f_move.clone(), side)),
                                                cx,
                                            );
                                        } else if this
                                            .folder_drag_target
                                            .as_ref()
                                            .map(|(id, _)| id.as_str())
                                            == Some(fid_f_move.as_str())
                                        {
                                            this.update_folder_drag_target(None, cx);
                                        }
                                    },
                                ))
                                .on_drop(cx.listener(
                                    move |this, dragged: &DraggedFolder, _window, cx| {
                                        let side = this
                                            .folder_drag_target
                                            .as_ref()
                                            .and_then(|(id, s)| {
                                                if id == &fid_f_drop { Some(*s) } else { None }
                                            })
                                            .unwrap_or(PlaylistDropSide::Before);
                                        this.reorder_folder_relative(
                                            &dragged.id,
                                            &fid_f_drop,
                                            side,
                                            cx,
                                        );
                                    },
                                ))
                                .when(is_active, |d| {
                                    d.child(
                                        div()
                                            .absolute()
                                            .left_0()
                                            .w(px(3.5))
                                            .h(px(22.0))
                                            .rounded_r(px(999.0))
                                            .bg(Theme::primary_indigo_hover()),
                                    )
                                })
                                .when(folder_drop_side == Some(PlaylistDropSide::Before), |d| {
                                    d.child(
                                        div()
                                            .absolute()
                                            .top(px(-5.0))
                                            .left(px(10.0))
                                            .right(px(10.0))
                                            .h(px(3.0))
                                            .rounded(px(999.0))
                                            .bg(Theme::primary_indigo_hover()),
                                    )
                                })
                                .when(folder_drop_side == Some(PlaylistDropSide::After), |d| {
                                    d.child(
                                        div()
                                            .absolute()
                                            .bottom(px(-5.0))
                                            .left(px(10.0))
                                            .right(px(10.0))
                                            .h(px(3.0))
                                            .rounded(px(999.0))
                                            .bg(Theme::primary_indigo_hover()),
                                    )
                                })
                                .child(
                                    div()
                                        .id(SharedString::from(format!("rail-folder-{}", fid)))
                                        .relative()
                                        .size(px(42.0))
                                        .rounded(px(13.0))
                                        .bg(if is_active {
                                            Theme::primary_indigo()
                                        } else if is_pl_drop {
                                            Theme::primary_indigo_soft()
                                        } else {
                                            Theme::bg_surface_elevated()
                                        })
                                        .border_1()
                                        .border_color(if is_pl_drop || is_active {
                                            Theme::primary_indigo_hover()
                                        } else {
                                            Theme::border_subtle()
                                        })
                                        .hover(move |s| {
                                            if is_active {
                                                s
                                            } else {
                                                s.bg(Theme::primary_indigo_soft())
                                                    .border_color(Theme::primary_indigo_border())
                                            }
                                        })
                                        .drag_over::<DraggedFolder>(move |style, dragged, _, _| {
                                            if dragged.id == fid_drag_check {
                                                style.opacity(0.35)
                                            } else {
                                                style
                                            }
                                        })
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .on_hover(cx.listener(move |this, hovered, _, cx| {
                                            this.set_custom_tooltip_hover(
                                                AppTooltipTarget::SidebarRail,
                                                btn_bounds_hover.get(),
                                                fname_tt.clone(),
                                                count_sub.clone(),
                                                140,
                                                *hovered,
                                                cx,
                                            );
                                        }))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.select_folder(Some(fid_select.clone()), cx);
                                        }))
                                        .on_drag_move(cx.listener(
                                            move |this,
                                                  evt: &DragMoveEvent<DraggedPlaylist>,
                                                  _window,
                                                  cx| {
                                                if evt.bounds.contains(&evt.event.position) {
                                                    this.update_playlist_drag_target(None, cx);
                                                    this.update_sidebar_drag_folder_target(
                                                        Some(Some(fid_pl_move.clone())),
                                                        cx,
                                                    );
                                                } else if this.sidebar_drag_folder_target.as_ref()
                                                    == Some(&Some(fid_pl_move.clone()))
                                                {
                                                    this.update_sidebar_drag_folder_target(
                                                        None, cx,
                                                    );
                                                }
                                            },
                                        ))
                                        .on_drop(cx.listener(
                                            move |this,
                                                  dragged: &DraggedPlaylist,
                                                  _window,
                                                  cx| {
                                                this.move_playlist_to_folder(
                                                    &dragged.id,
                                                    Some(fid_pl_drop.clone()),
                                                    cx,
                                                );
                                            },
                                        ))
                                        .child(
                                            canvas(
                                                move |bounds, _window, _cx| {
                                                    btn_bounds.set(Some(bounds));
                                                },
                                                |_, _, _, _| {},
                                            )
                                            .absolute()
                                            .inset_0(),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(if is_active {
                                                    gpui::white().into()
                                                } else {
                                                    Theme::text_primary()
                                                })
                                                .child(monogram),
                                        ),
                                ),
                        )
                        .when(is_back_host, |d| {
                            d.child(make_rail_back_btn(fname_back, cx))
                        })
                }))
                // Compact "+ Neuer Ordner" tile at the bottom of the folder rail (Discord-style)
                .child({
                    let grp = SharedString::from("grp-rail-add-folder");
                    let btn_bounds: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));
                    let btn_bounds_hover = btn_bounds.clone();
                    div()
                        .id("rail-add-folder-btn")
                        .group(grp.clone())
                        .relative()
                        .size(px(40.0))
                        .rounded(px(13.0))
                        .bg(Theme::bg_surface())
                        .border_1()
                        .border_color(Theme::border_subtle())
                        .hover(|s| {
                            s.bg(Theme::primary_indigo_soft())
                                .border_color(Theme::primary_indigo_border())
                        })
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_hover(cx.listener(move |this, hovered, _, cx| {
                            this.set_custom_tooltip_hover(
                                AppTooltipTarget::SidebarRail,
                                btn_bounds_hover.get(),
                                tr(lang, "Neuer Ordner", "New Folder").to_string(),
                                tr(lang, "Neuen Ordner erstellen", "Create a new folder")
                                    .to_string(),
                                140,
                                *hovered,
                                cx,
                            );
                        }))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.clear_tooltip(cx);
                            this.open_create_folder_modal(window, cx);
                        }))
                        .child(
                            canvas(
                                move |bounds, _window, _cx| {
                                    btn_bounds.set(Some(bounds));
                                },
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .inset_0(),
                        )
                        .child(
                            icon("icons/folder-plus.svg", 16.0, Theme::text_secondary())
                                .group_hover(grp, |s| {
                                    s.text_color(Theme::primary_indigo_hover())
                                }),
                        )
                }),
        )
        // Dynamic Playlist Action Button directly above the Rail Footer (no top divider; smoothly animated:
        // "Video hinzufügen" for custom playlists, "Mit YouTube synchronisieren" for YouTube-imported playlists)
        .when(data.playlist_action_t > 0.005, |d| {
            let Some(action) = data.playlist_action.cloned() else {
                return d;
            };
            let grp = SharedString::from("grp-rail-playlist-action");
            let btn_bounds: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));
            let btn_bounds_hover = btn_bounds.clone();
            let action_t = data.playlist_action_t;
            let action_clickable = data.playlist_action_clickable;
            let is_syncing = data.is_syncing;
            let (icon_path, tooltip_title, tooltip_sub) = match &action {
                SidebarPlaylistAction::AddVideo { .. } => (
                    "icons/plus.svg",
                    tr(lang, "Video hinzufügen", "Add Video").to_string(),
                    tr(
                        lang,
                        "YouTube-Video per Link hinzufügen",
                        "Add YouTube video via link",
                    )
                    .to_string(),
                ),
                SidebarPlaylistAction::SyncYoutube { .. } => (
                    "icons/refresh.svg",
                    if is_syncing {
                        tr(lang, "Synchronisiere...", "Syncing...").to_string()
                    } else {
                        tr(lang, "Mit YouTube synchronisieren", "Sync with YouTube").to_string()
                    },
                    tr(
                        lang,
                        "Aktualisiert die Videos und behält den Geschaut-Status",
                        "Updates videos while preserving watched status",
                    )
                    .to_string(),
                ),
            };
            let is_sync_action = matches!(action, SidebarPlaylistAction::SyncYoutube { .. });
            let icon_color = if is_sync_action && is_syncing {
                Theme::info()
            } else {
                Theme::primary_indigo_hover()
            };
            d.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .h(px(50.0 * action_t))
                    .overflow_hidden()
                    .opacity(action_t)
                    .child(
                        div()
                            .w_full()
                            .h(px(50.0))
                            .pt(px(6.0))
                            .pb(px(4.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                div()
                                    .id("rail-playlist-action-btn")
                                    .group(grp.clone())
                                    .relative()
                                    .size(px(40.0))
                                    .rounded(px(11.0))
                                    .bg(Theme::primary_indigo_soft())
                                    .border_1()
                                    .border_color(Theme::primary_indigo_border())
                                    .when(action_clickable, |b| {
                                        let action_click = action.clone();
                                        b.hover(|s| {
                                            s.bg(Theme::primary_indigo())
                                                .border_color(Theme::primary_indigo_hover())
                                        })
                                        .cursor_pointer()
                                        .on_hover(cx.listener(move |this, hovered, _, cx| {
                                            this.set_custom_tooltip_hover(
                                                AppTooltipTarget::SidebarRail,
                                                btn_bounds_hover.get(),
                                                tooltip_title.clone(),
                                                tooltip_sub.clone(),
                                                140,
                                                *hovered,
                                                cx,
                                            );
                                        }))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.clear_tooltip(cx);
                                            match &action_click {
                                                SidebarPlaylistAction::AddVideo { playlist_id } => {
                                                    this.open_add_video_modal(
                                                        playlist_id,
                                                        window,
                                                        cx,
                                                    );
                                                }
                                                SidebarPlaylistAction::SyncYoutube {
                                                    playlist_id,
                                                } => {
                                                    this.sync_youtube_playlist(playlist_id, cx);
                                                }
                                            }
                                        }))
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        canvas(
                                            move |bounds, _window, _cx| {
                                                btn_bounds.set(Some(bounds));
                                            },
                                            |_, _, _, _| {},
                                        )
                                        .absolute()
                                        .inset_0(),
                                    )
                                    .child(
                                        icon(icon_path, 16.0, icon_color)
                                            .group_hover(grp, |s| s.text_color(gpui::white())),
                                    ),
                            ),
                    ),
            )
        })
        // Matching Discord-style separator above the Rail Footer (identical to the one under "Alle Playlisten")
        .child(
            div()
                .w_full()
                .h(px(12.0))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .w(px(28.0))
                        .h(px(2.0))
                        .rounded(px(999.0))
                        .bg(Theme::border_subtle()),
                ),
        )
        // Bottom Rail Footer: Compact YT Playlist + Eigene Playlist buttons (exact 40px height, 8px gap)
        .child(
            div()
                .w_full()
                .flex_shrink_0()
                .pt(px(4.0))
                .pb(px(10.0))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(8.0))
                .child({
                    let btn_bounds: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));
                    let btn_bounds_hover = btn_bounds.clone();
                    div()
                        .id("rail-import-yt")
                        .relative()
                        .size(px(40.0))
                        .rounded(px(11.0))
                        .bg(Theme::yt_red())
                        .hover(|s| s.bg(Theme::yt_red_hover()))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_hover(cx.listener(move |this, hovered, _, cx| {
                            this.set_custom_tooltip_hover(
                                AppTooltipTarget::SidebarRail,
                                btn_bounds_hover.get(),
                                "YT Playlist".to_string(),
                                tr(
                                    lang,
                                    "YouTube-Playlist importieren",
                                    "Import YouTube playlist",
                                )
                                .to_string(),
                                140,
                                *hovered,
                                cx,
                            );
                        }))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.clear_tooltip(cx);
                            this.open_import_youtube_modal(window, cx);
                        }))
                        .child(
                            canvas(
                                move |bounds, _window, _cx| {
                                    btn_bounds.set(Some(bounds));
                                },
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .inset_0(),
                        )
                        .child(icon("icons/download.svg", 16.0, gpui::white().into()))
                })
                .child({
                    let btn_bounds: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));
                    let btn_bounds_hover = btn_bounds.clone();
                    div()
                        .id("rail-create-pl")
                        .relative()
                        .size(px(40.0))
                        .rounded(px(11.0))
                        .bg(Theme::primary_indigo())
                        .hover(|s| s.bg(Theme::primary_indigo_hover()))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_hover(cx.listener(move |this, hovered, _, cx| {
                            this.set_custom_tooltip_hover(
                                AppTooltipTarget::SidebarRail,
                                btn_bounds_hover.get(),
                                tr(lang, "Eigene Playlist", "Custom Playlist").to_string(),
                                tr(
                                    lang,
                                    "Neue eigene Playlist erstellen",
                                    "Create a new custom playlist",
                                )
                                .to_string(),
                                140,
                                *hovered,
                                cx,
                            );
                        }))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.clear_tooltip(cx);
                            this.open_create_playlist_modal(window, cx);
                        }))
                        .child(
                            canvas(
                                move |bounds, _window, _cx| {
                                    btn_bounds.set(Some(bounds));
                                },
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .inset_0(),
                        )
                        .child(icon("icons/plus.svg", 16.0, gpui::white().into()))
                }),
        )
}

fn render_expanded_sidebar_panel(
    app: &AppView,
    data: &SidebarRenderData<'_>,
    cx: &mut Context<AppView>,
) -> impl IntoElement + use<> {
    let lang = app.lang();
    let dashboard_active = data.is_dashboard;
    let all_active = !data.is_dashboard && data.selected_folder_id.is_none();
    let all_drop_hover = *data.drag_folder_target == Some(None);
    let show_back_btn = data.back_btn_t > 0.005;
    let back_btn_t = data.back_btn_t;
    let back_btn_clickable = data.back_btn_clickable;

    let make_expanded_back_btn = |cx: &mut Context<AppView>| {
        let grp = SharedString::from("grp-sb-back-overview");
        div()
            .w_full()
            .h(px(36.0 * back_btn_t))
            .pt(px(4.0 * back_btn_t))
            .overflow_hidden()
            .opacity(back_btn_t)
            .child(
                div()
                    .w_full()
                    .h(px(32.0))
                    .pl(px(12.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .w(px(2.0))
                            .h(px(22.0))
                            .rounded(px(999.0))
                            .bg(Theme::primary_indigo_border()),
                    )
                    .child(
                        div()
                            .id("sidebar-back-to-overview")
                            .group(grp.clone())
                            .flex_1()
                            .h(px(30.0))
                            .px(px(10.0))
                            .rounded(px(9.0))
                            .bg(Theme::bg_surface_elevated())
                            .border_1()
                            .border_color(Theme::border_subtle())
                            .when(back_btn_clickable, |d| {
                                d.hover(|s| {
                                    s.bg(Theme::primary_indigo_soft())
                                        .border_color(Theme::primary_indigo_border())
                                })
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.clear_tooltip(cx);
                                    this.open_playlists_screen(cx);
                                }))
                            })
                            .flex()
                            .items_center()
                            .gap(px(7.0))
                            .child(
                                icon("icons/arrow-left.svg", 13.0, Theme::text_secondary())
                                    .group_hover(grp.clone(), |s| {
                                        s.text_color(Theme::primary_indigo_hover())
                                    }),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Theme::text_secondary())
                                    .group_hover(grp, |s| s.text_color(Theme::text_primary()))
                                    .child(tr(lang, "Zurück", "Back")),
                            ),
                    ),
            )
    };

    div()
        .w(px(SIDEBAR_EXPANDED_W))
        .h_full()
        .bg(Theme::bg_sidebar())
        .flex()
        .flex_col()
        .overflow_hidden()
        // Sidebar Top Header (flows seamlessly below Custom Titlebar, no bottom divider)
        .child(
            div()
                .h(px(46.0))
                .flex_shrink_0()
                .px(px(14.0))
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(Theme::text_muted())
                        .child(tr(lang, "ORDNER", "FOLDERS")),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .child({
                            let grp = SharedString::from("grp-sb-add-folder");
                            let btn_bounds: Rc<Cell<Option<Bounds<Pixels>>>> =
                                Rc::new(Cell::new(None));
                            let btn_bounds_hover = btn_bounds.clone();
                            div()
                                .id("sidebar-add-folder-top")
                                .group(grp.clone())
                                .relative()
                                .size(px(28.0))
                                .rounded(px(7.0))
                                .hover(|s| s.bg(Theme::bg_surface_hover()))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .on_hover(cx.listener(move |this, hovered, _, cx| {
                                    this.set_custom_tooltip_hover(
                                        AppTooltipTarget::SidebarRail,
                                        btn_bounds_hover.get(),
                                        tr(lang, "Neuer Ordner", "New Folder").to_string(),
                                        tr(lang, "Neuen Ordner erstellen", "Create a new folder")
                                            .to_string(),
                                        160,
                                        *hovered,
                                        cx,
                                    );
                                }))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.clear_tooltip(cx);
                                    this.open_create_folder_modal(window, cx);
                                }))
                                .child(
                                    canvas(
                                        move |bounds, _window, _cx| {
                                            btn_bounds.set(Some(bounds));
                                        },
                                        |_, _, _, _| {},
                                    )
                                    .absolute()
                                    .inset_0(),
                                )
                                .child(
                                    icon("icons/folder-plus.svg", 15.0, Theme::text_secondary())
                                        .group_hover(grp, |s| {
                                            s.text_color(Theme::primary_indigo_hover())
                                        }),
                                )
                        })
                        .child({
                            let grp = SharedString::from("grp-sb-collapse");
                            let btn_bounds: Rc<Cell<Option<Bounds<Pixels>>>> =
                                Rc::new(Cell::new(None));
                            let btn_bounds_hover = btn_bounds.clone();
                            div()
                                .id("sidebar-collapse-btn")
                                .group(grp.clone())
                                .relative()
                                .size(px(28.0))
                                .rounded(px(7.0))
                                .hover(|s| s.bg(Theme::bg_surface_hover()))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .on_hover(cx.listener(move |this, hovered, _, cx| {
                                    this.set_custom_tooltip_hover(
                                        AppTooltipTarget::SidebarRail,
                                        btn_bounds_hover.get(),
                                        tr(lang, "Seitenleiste einklappen", "Collapse sidebar")
                                            .to_string(),
                                        String::new(),
                                        160,
                                        *hovered,
                                        cx,
                                    );
                                }))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.toggle_sidebar(cx);
                                }))
                                .child(
                                    canvas(
                                        move |bounds, _window, _cx| {
                                            btn_bounds.set(Some(bounds));
                                        },
                                        |_, _, _, _| {},
                                    )
                                    .absolute()
                                    .inset_0(),
                                )
                                .child(
                                    icon("icons/panel-left.svg", 15.0, Theme::text_secondary())
                                        .group_hover(grp, |s| s.text_color(Theme::text_primary())),
                                )
                        }),
                ),
        )
        // Scrollable Folder Navigation List
        .child(
            div()
                .id("sidebar-folders-scroll")
                .when(data.attach_scroll, |d| {
                    d.track_scroll(&app.sidebar_scroll_handle)
                })
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .p(px(10.0))
                .flex()
                .flex_col()
                .gap(px(4.0))
                // Top Item: Dashboard / Home
                .child(
                    div()
                        .id("sidebar-dashboard")
                        .w_full()
                        .px(px(10.0))
                        .py(px(8.0))
                        .rounded(px(10.0))
                        .cursor_pointer()
                        .bg(if dashboard_active {
                            Theme::primary_indigo_soft()
                        } else {
                            gpui::transparent_black().into()
                        })
                        .border_1()
                        .border_color(if dashboard_active {
                            Theme::primary_indigo_border()
                        } else {
                            gpui::transparent_black().into()
                        })
                        .hover(move |s| {
                            if dashboard_active {
                                s
                            } else {
                                s.bg(Theme::bg_surface_hover())
                            }
                        })
                        .flex()
                        .items_center()
                        .gap(px(9.0))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.clear_tooltip(cx);
                            this.open_dashboard_screen(cx);
                        }))
                        .child(icon(
                            "icons/home.svg",
                            15.0,
                            if dashboard_active {
                                Theme::primary_indigo_hover()
                            } else {
                                Theme::text_secondary()
                            },
                        ))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(if dashboard_active {
                                    FontWeight::BOLD
                                } else {
                                    FontWeight::SEMIBOLD
                                })
                                .text_color(if dashboard_active {
                                    Theme::text_primary()
                                } else {
                                    Theme::text_secondary()
                                })
                                .truncate()
                                .child("Dashboard"),
                        ),
                )
                // Root Item: "Alle Playlisten" + smoothly animated Back Button underneath
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .id("sidebar-folder-all")
                                .w_full()
                                .px(px(10.0))
                                .py(px(8.0))
                                .rounded(px(10.0))
                                .cursor_pointer()
                                .bg(if all_drop_hover || all_active {
                                    Theme::primary_indigo_soft()
                                } else {
                                    gpui::transparent_black().into()
                                })
                                .border_1()
                                .border_color(if all_drop_hover {
                                    Theme::primary_indigo()
                                } else if all_active {
                                    Theme::primary_indigo_border()
                                } else {
                                    gpui::transparent_black().into()
                                })
                                .hover(move |s| {
                                    if all_active {
                                        s
                                    } else {
                                        s.bg(Theme::bg_surface_hover())
                                    }
                                })
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.0))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.select_folder(None, cx);
                                }))
                                .on_drag_move(cx.listener(
                                    |this,
                                     evt: &DragMoveEvent<DraggedPlaylist>,
                                     _window,
                                     cx| {
                                        if evt.bounds.contains(&evt.event.position) {
                                            this.update_playlist_drag_target(None, cx);
                                            this.update_sidebar_drag_folder_target(Some(None), cx);
                                        } else if this.sidebar_drag_folder_target == Some(None) {
                                            this.update_sidebar_drag_folder_target(None, cx);
                                        }
                                    },
                                ))
                                .on_drop(cx.listener(
                                    |this, dragged: &DraggedPlaylist, _window, cx| {
                                        this.move_playlist_to_folder(&dragged.id, None, cx);
                                    },
                                ))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .items_center()
                                        .gap(px(9.0))
                                        .child(icon(
                                            "icons/layers.svg",
                                            15.0,
                                            if all_active || all_drop_hover {
                                                Theme::primary_indigo_hover()
                                            } else {
                                                Theme::text_secondary()
                                            },
                                        ))
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(if all_active {
                                                    FontWeight::BOLD
                                                } else {
                                                    FontWeight::SEMIBOLD
                                                })
                                                .text_color(if all_active {
                                                    Theme::text_primary()
                                                } else {
                                                    Theme::text_secondary()
                                                })
                                                .truncate()
                                                .child(tr(lang, "Alle Playlisten", "All Playlists")),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .min_w(px(22.0))
                                        .h(px(20.0))
                                        .px(px(6.0))
                                        .rounded(px(999.0))
                                        .bg(if all_active {
                                            Theme::primary_indigo()
                                        } else {
                                            Theme::bg_surface_elevated()
                                        })
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_size(px(10.0))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(if all_active {
                                            gpui::white().into()
                                        } else {
                                            Theme::text_muted()
                                        })
                                        .child(format!("{}", data.total_playlists)),
                                ),
                        )
                        .when(show_back_btn && data.back_btn_origin_id.is_none(), |d| {
                            d.child(make_expanded_back_btn(cx))
                        }),
                )
                // Divider between root and custom folders
                .when(!data.folders.is_empty(), |d| {
                    d.child(
                        div()
                            .my(px(5.0))
                            .mx(px(4.0))
                            .h(px(1.0))
                            .bg(Theme::border_subtle()),
                    )
                })
                // Custom User Folders (freely reorderable via Drag & Drop + drop target for playlists)
                .children(data.folders.iter().map(|(fid, fname, fcount)| {
                    let is_active =
                        !data.is_dashboard && data.selected_folder_id == Some(fid.as_str());
                    let is_back_host =
                        show_back_btn && data.back_btn_origin_id == Some(fid.as_str());
                    let is_drop_hover =
                        data.drag_folder_target.as_ref() == Some(&Some(fid.clone()));
                    let folder_drop_side = data.reorder_target.as_ref().and_then(|(tid, side)| {
                        if tid == fid { Some(*side) } else { None }
                    });
                    let grp = SharedString::from(format!("grp-sb-folder-{}", fid));
                    let fid_select = fid.clone();
                    let fid_rename = fid.clone();
                    let fid_del = fid.clone();
                    let fid_move = fid.clone();
                    let fid_drop = fid.clone();
                    let fid_f_move = fid.clone();
                    let fid_f_drop = fid.clone();
                    let fid_drag_check = fid.clone();
                    let drag_payload = DraggedFolder {
                        id: fid.clone(),
                        name: fname.clone(),
                    };

                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .id(SharedString::from(format!("sidebar-folder-slot-{}", fid)))
                                .relative()
                                .w_full()
                                .on_drag(drag_payload, |drag, _cursor, _window, cx| {
                                    let name = drag.name.clone();
                                    cx.new(|_| DraggedFolderGhost { name })
                                })
                                .on_drag_move(cx.listener(
                                    move |this, evt: &DragMoveEvent<DraggedFolder>, _window, cx| {
                                        if evt.drag(cx).id == fid_f_move {
                                            return;
                                        }
                                        if evt.bounds.contains(&evt.event.position) {
                                            let mid_y = f32::from(evt.bounds.origin.y)
                                                + f32::from(evt.bounds.size.height) * 0.5;
                                            let side = if f32::from(evt.event.position.y) < mid_y {
                                                PlaylistDropSide::Before
                                            } else {
                                                PlaylistDropSide::After
                                            };
                                            this.update_folder_drag_target(
                                                Some((fid_f_move.clone(), side)),
                                                cx,
                                            );
                                        } else if this
                                            .folder_drag_target
                                            .as_ref()
                                            .map(|(id, _)| id.as_str())
                                            == Some(fid_f_move.as_str())
                                        {
                                            this.update_folder_drag_target(None, cx);
                                        }
                                    },
                                ))
                                .on_drop(cx.listener(
                                    move |this, dragged: &DraggedFolder, _window, cx| {
                                        let side = this
                                            .folder_drag_target
                                            .as_ref()
                                            .and_then(|(id, s)| {
                                                if id == &fid_f_drop { Some(*s) } else { None }
                                            })
                                            .unwrap_or(PlaylistDropSide::Before);
                                        this.reorder_folder_relative(
                                            &dragged.id,
                                            &fid_f_drop,
                                            side,
                                            cx,
                                        );
                                    },
                                ))
                                .when(folder_drop_side == Some(PlaylistDropSide::Before), |d| {
                                    d.child(
                                        div()
                                            .absolute()
                                            .top(px(-3.0))
                                            .left(px(6.0))
                                            .right(px(6.0))
                                            .h(px(3.0))
                                            .rounded(px(999.0))
                                            .bg(Theme::primary_indigo_hover()),
                                    )
                                })
                                .when(folder_drop_side == Some(PlaylistDropSide::After), |d| {
                                    d.child(
                                        div()
                                            .absolute()
                                            .bottom(px(-3.0))
                                            .left(px(6.0))
                                            .right(px(6.0))
                                            .h(px(3.0))
                                            .rounded(px(999.0))
                                            .bg(Theme::primary_indigo_hover()),
                                    )
                                })
                                .child(
                                    div()
                                        .id(SharedString::from(format!("sidebar-folder-{}", fid)))
                                        .group(grp.clone())
                                        .w_full()
                                        .px(px(10.0))
                                        .py(px(7.0))
                                        .rounded(px(10.0))
                                        .cursor_pointer()
                                        .bg(if is_drop_hover || is_active {
                                            Theme::primary_indigo_soft()
                                        } else {
                                            gpui::transparent_black().into()
                                        })
                                        .border_1()
                                        .border_color(if is_drop_hover {
                                            Theme::primary_indigo()
                                        } else if is_active {
                                            Theme::primary_indigo_border()
                                        } else {
                                            gpui::transparent_black().into()
                                        })
                                        .hover(move |s| {
                                            if is_active {
                                                s
                                            } else {
                                                s.bg(Theme::bg_surface_hover())
                                            }
                                        })
                                        .drag_over::<DraggedFolder>(move |style, dragged, _, _| {
                                            if dragged.id == fid_drag_check {
                                                style.opacity(0.35)
                                            } else {
                                                style
                                            }
                                        })
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(6.0))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.select_folder(Some(fid_select.clone()), cx);
                                        }))
                                        .on_drag_move(cx.listener(
                                            move |this,
                                                  evt: &DragMoveEvent<DraggedPlaylist>,
                                                  _window,
                                                  cx| {
                                                if evt.bounds.contains(&evt.event.position) {
                                                    this.update_playlist_drag_target(None, cx);
                                                    this.update_sidebar_drag_folder_target(
                                                        Some(Some(fid_move.clone())),
                                                        cx,
                                                    );
                                                } else if this.sidebar_drag_folder_target.as_ref()
                                                    == Some(&Some(fid_move.clone()))
                                                {
                                                    this.update_sidebar_drag_folder_target(
                                                        None, cx,
                                                    );
                                                }
                                            },
                                        ))
                                        .on_drop(cx.listener(
                                            move |this,
                                                  dragged: &DraggedPlaylist,
                                                  _window,
                                                  cx| {
                                                this.move_playlist_to_folder(
                                                    &dragged.id,
                                                    Some(fid_drop.clone()),
                                                    cx,
                                                );
                                            },
                                        ))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .flex()
                                                .items_center()
                                                .gap(px(9.0))
                                                .child(icon(
                                                    "icons/folder.svg",
                                                    14.0,
                                                    if is_active || is_drop_hover {
                                                        Theme::primary_indigo_hover()
                                                    } else {
                                                        Theme::text_muted()
                                                    },
                                                ))
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_weight(if is_active {
                                                            FontWeight::BOLD
                                                        } else {
                                                            FontWeight::MEDIUM
                                                        })
                                                        .text_color(if is_active {
                                                            Theme::text_primary()
                                                        } else {
                                                            Theme::text_secondary()
                                                        })
                                                        .truncate()
                                                        .child(fname.clone()),
                                                ),
                                        )
                                        // Right side: Hover Rename/Delete controls + Count pill
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .flex()
                                                .items_center()
                                                .gap(px(3.0))
                                                .child({
                                                    let btn_grp = SharedString::from(format!(
                                                        "grp-sb-ren-{}",
                                                        fid
                                                    ));
                                                    div()
                                                        .id(SharedString::from(format!(
                                                            "sb-ren-{}",
                                                            fid
                                                        )))
                                                        .group(btn_grp.clone())
                                                        .size(px(22.0))
                                                        .rounded(px(6.0))
                                                        .opacity(0.0)
                                                        .group_hover(grp.clone(), |s| {
                                                            s.opacity(1.0)
                                                        })
                                                        .hover(|s| {
                                                            s.bg(Theme::bg_surface_elevated())
                                                        })
                                                        .cursor_pointer()
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .on_click(cx.listener(
                                                            move |this, _, window, cx| {
                                                                cx.stop_propagation();
                                                                this.open_rename_folder_modal(
                                                                    &fid_rename,
                                                                    window,
                                                                    cx,
                                                                );
                                                            },
                                                        ))
                                                        .child(
                                                            icon(
                                                                "icons/edit.svg",
                                                                11.0,
                                                                Theme::text_muted(),
                                                            )
                                                            .group_hover(btn_grp, |s| {
                                                                s.text_color(gpui::white())
                                                            }),
                                                        )
                                                })
                                                .child({
                                                    let btn_grp = SharedString::from(format!(
                                                        "grp-sb-del-{}",
                                                        fid
                                                    ));
                                                    div()
                                                        .id(SharedString::from(format!(
                                                            "sb-del-{}",
                                                            fid
                                                        )))
                                                        .group(btn_grp.clone())
                                                        .size(px(22.0))
                                                        .rounded(px(6.0))
                                                        .opacity(0.0)
                                                        .group_hover(grp, |s| s.opacity(1.0))
                                                        .hover(|s| s.bg(Theme::danger()))
                                                        .cursor_pointer()
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                cx.stop_propagation();
                                                                this.open_delete_folder_modal(
                                                                    &fid_del, cx,
                                                                );
                                                            },
                                                        ))
                                                        .child(
                                                            icon(
                                                                "icons/trash.svg",
                                                                11.0,
                                                                Theme::text_muted(),
                                                            )
                                                            .group_hover(btn_grp, |s| {
                                                                s.text_color(gpui::white())
                                                            }),
                                                        )
                                                })
                                                .child(
                                                    div()
                                                        .min_w(px(22.0))
                                                        .h(px(20.0))
                                                        .px(px(6.0))
                                                        .rounded(px(999.0))
                                                        .bg(if is_active {
                                                            Theme::primary_indigo()
                                                        } else {
                                                            Theme::bg_surface_elevated()
                                                        })
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .text_size(px(10.0))
                                                        .font_weight(FontWeight::BOLD)
                                                        .text_color(if is_active {
                                                            gpui::white().into()
                                                        } else {
                                                            Theme::text_muted()
                                                        })
                                                        .child(format!("{}", fcount)),
                                                ),
                                        ),
                                ),
                        )
                        .when(is_back_host, |d| d.child(make_expanded_back_btn(cx)))
                }))
                // Helpful empty state when no folders exist yet
                .when(data.folders.is_empty(), |d| {
                    d.child(
                        div()
                            .mt(px(8.0))
                            .p(px(12.0))
                            .rounded(px(11.0))
                            .bg(Theme::bg_surface())
                            .border_1()
                            .border_color(Theme::border_subtle())
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Theme::text_secondary())
                                    .child(tr(lang, "Noch keine Ordner", "No folders yet")),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(Theme::text_muted())
                                    .child(tr(
                                        lang,
                                        "Klicke oben auf das Ordner-Plus-Icon, um Ordner anzulegen.",
                                        "Click the folder-plus icon above to create folders.",
                                    )),
                            ),
                    )
                }),
        )
        // Dynamic Playlist Action Button directly above the Sidebar Footer (no top divider; smoothly animated:
        // "Video hinzufügen" for custom playlists, "Synchronisieren" for YouTube-imported playlists)
        .when(data.playlist_action_t > 0.005, |d| {
            let Some(action) = data.playlist_action.cloned() else {
                return d;
            };
            let grp = SharedString::from("grp-sb-playlist-action");
            let btn_bounds: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));
            let btn_bounds_hover = btn_bounds.clone();
            let action_t = data.playlist_action_t;
            let action_clickable = data.playlist_action_clickable;
            let is_syncing = data.is_syncing;
            let is_sync_action = matches!(action, SidebarPlaylistAction::SyncYoutube { .. });
            let (icon_path, label) = match &action {
                SidebarPlaylistAction::AddVideo { .. } => {
                    ("icons/plus.svg", tr(lang, "Video hinzufügen", "Add Video"))
                }
                SidebarPlaylistAction::SyncYoutube { .. } => (
                    "icons/refresh.svg",
                    if is_syncing {
                        tr(lang, "Synchronisiere...", "Syncing...")
                    } else {
                        tr(lang, "Synchronisieren", "Sync Playlist")
                    },
                ),
            };
            let icon_color = if is_sync_action && is_syncing {
                Theme::info()
            } else {
                Theme::primary_indigo_hover()
            };
            d.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .h(px(50.0 * action_t))
                    .overflow_hidden()
                    .opacity(action_t)
                    .child(
                        div()
                            .w_full()
                            .h(px(50.0))
                            .px(px(10.0))
                            .pt(px(6.0))
                            .pb(px(4.0))
                            .child(
                                div()
                                    .id("sidebar-playlist-action-btn")
                                    .group(grp.clone())
                                    .relative()
                                    .w_full()
                                    .h(px(40.0))
                                    .rounded(px(11.0))
                                    .bg(Theme::primary_indigo_soft())
                                    .border_1()
                                    .border_color(Theme::primary_indigo_border())
                                    .when(action_clickable, |b| {
                                        let action_click = action.clone();
                                        b.hover(|s| {
                                            s.bg(Theme::primary_indigo())
                                                .border_color(Theme::primary_indigo_hover())
                                        })
                                        .cursor_pointer()
                                        .when(is_sync_action, |sb| {
                                            sb.on_hover(cx.listener(move |this, hovered, _, cx| {
                                                this.set_custom_tooltip_hover(
                                                    AppTooltipTarget::SidebarRail,
                                                    btn_bounds_hover.get(),
                                                    if is_syncing {
                                                        tr(lang, "Synchronisiere...", "Syncing...")
                                                            .to_string()
                                                    } else {
                                                        tr(
                                                            lang,
                                                            "Mit YouTube synchronisieren",
                                                            "Sync with YouTube",
                                                        )
                                                        .to_string()
                                                    },
                                                    tr(
                                                        lang,
                                                        "Aktualisiert die Videos und behält den Geschaut-Status",
                                                        "Updates videos while preserving watched status",
                                                    )
                                                    .to_string(),
                                                    180,
                                                    *hovered,
                                                    cx,
                                                );
                                            }))
                                        })
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.clear_tooltip(cx);
                                            match &action_click {
                                                SidebarPlaylistAction::AddVideo { playlist_id } => {
                                                    this.open_add_video_modal(
                                                        playlist_id,
                                                        window,
                                                        cx,
                                                    );
                                                }
                                                SidebarPlaylistAction::SyncYoutube {
                                                    playlist_id,
                                                } => {
                                                    this.sync_youtube_playlist(playlist_id, cx);
                                                }
                                            }
                                        }))
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .gap(px(8.0))
                                    .child(
                                        canvas(
                                            move |bounds, _window, _cx| {
                                                btn_bounds.set(Some(bounds));
                                            },
                                            |_, _, _, _| {},
                                        )
                                        .absolute()
                                        .inset_0(),
                                    )
                                    .child(
                                        icon(icon_path, 15.0, icon_color)
                                            .group_hover(grp.clone(), |s| {
                                                s.text_color(gpui::white())
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Theme::text_primary())
                                            .group_hover(grp, |s| s.text_color(gpui::white()))
                                            .child(label),
                                    ),
                            ),
                    ),
            )
        })
        // Matching inset divider above the Sidebar Footer (identical to the one under "Alle Playlisten")
        .child(
            div()
                .w_full()
                .h(px(12.0))
                .flex_shrink_0()
                .px(px(14.0))
                .flex()
                .items_center()
                .child(div().w_full().h(px(1.0)).bg(Theme::border_subtle())),
        )
        // Sidebar Footer: YT Playlist Import & Eigene Playlist CTAs (exact 40px height, 8px gap — matches Collapsed Rail!)
        .child(
            div()
                .w_full()
                .flex_shrink_0()
                .px(px(10.0))
                .pt(px(4.0))
                .pb(px(10.0))
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .id("sidebar-import-yt")
                        .w_full()
                        .h(px(40.0))
                        .rounded(px(11.0))
                        .bg(Theme::yt_red())
                        .hover(|s| s.bg(Theme::yt_red_hover()))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(8.0))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(gpui::white())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.clear_tooltip(cx);
                            this.open_import_youtube_modal(window, cx);
                        }))
                        .child(icon("icons/download.svg", 15.0, gpui::white().into()))
                        .child("YT Playlist"),
                )
                .child(
                    div()
                        .id("sidebar-create-pl")
                        .w_full()
                        .h(px(40.0))
                        .rounded(px(11.0))
                        .bg(Theme::primary_indigo())
                        .hover(|s| s.bg(Theme::primary_indigo_hover()))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(8.0))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(gpui::white())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.clear_tooltip(cx);
                            this.open_create_playlist_modal(window, cx);
                        }))
                        .child(icon("icons/plus.svg", 15.0, gpui::white().into()))
                        .child(tr(lang, "Eigene Playlist", "Custom Playlist")),
                ),
        )
}
