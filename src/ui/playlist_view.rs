use crate::assets::{APP_ICON_ASSET, icon};
use crate::i18n::{tr, video_of_total_label};
use crate::models::{
    AppLanguage, Playlist, PlaylistDropSide, PlaylistSortMode, PlaylistStats, VideoItem,
    format_duration,
};
use crate::storage::cached_thumbnail_if_exists;
use crate::theme::Theme;
use crate::ui::image_cache::LruImageCache;
use crate::ui::sidebar::{animated_sidebar_width, render_folders_sidebar};
use crate::ui::{
    AppTooltipTarget, AppView, PlaylistSourceFilter, ScrollbarTarget, VideoFilter,
};
use gpui::{
    Bounds, Context, DragMoveEvent, Entity, FontWeight, InteractiveElement, IntoElement,
    MouseButton, MouseDownEvent, ObjectFit, ParentElement, Pixels, Render, ScrollEvent,
    SharedString, StatefulInteractiveElement, Styled, Window, canvas, div, img, prelude::*, px,
};
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

const VIDEO_CARD_WIDTH: f32 = 282.0;
const VIDEO_CARD_HEIGHT: f32 = 246.0;
const VIDEO_GRID_GAP: f32 = 16.0;
const VIDEO_GRID_PAD_X: f32 = 26.0;

#[derive(Clone)]
pub(super) struct DraggedPlaylist {
    pub(super) id: String,
    name: String,
    video_count: usize,
}

struct DraggedPlaylistGhost {
    name: String,
    video_count: usize,
}

impl Render for DraggedPlaylistGhost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(14.0))
            .py(px(10.0))
            .rounded(px(12.0))
            .bg(Theme::bg_surface_elevated())
            .border_1()
            .border_color(Theme::primary_indigo())
            .shadow_lg()
            .flex()
            .items_center()
            .gap(px(9.0))
            .child(icon(
                "icons/list-video.svg",
                15.0,
                Theme::primary_indigo_hover(),
            ))
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::BOLD)
                    .text_color(Theme::text_primary())
                    .child(self.name.clone()),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(Theme::text_muted())
                    .child(format!("{} Videos", self.video_count)),
            )
    }
}

#[derive(Clone)]
struct DraggedVideo {
    playlist_id: String,
    video_item_id: String,
    title: String,
    index_label: String,
}

struct DraggedVideoGhost {
    title: String,
    index_label: String,
}

impl Render for DraggedVideoGhost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .max_w(px(320.0))
            .px(px(14.0))
            .py(px(10.0))
            .rounded(px(12.0))
            .bg(Theme::bg_surface_elevated())
            .border_1()
            .border_color(Theme::primary_indigo())
            .shadow_lg()
            .flex()
            .items_center()
            .gap(px(9.0))
            .child(
                div()
                    .px(px(6.0))
                    .py(px(2.0))
                    .rounded(px(6.0))
                    .bg(Theme::primary_indigo_soft())
                    .text_size(px(10.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(Theme::primary_indigo_hover())
                    .child(self.index_label.clone()),
            )
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::BOLD)
                    .text_color(Theme::text_primary())
                    .truncate()
                    .child(self.title.clone()),
            )
    }
}

/// Central View 1: Collapsible Folders Sidebar + sortable & drag-and-drop reorderable Playlist Card Grid.
pub fn render_playlists_grid_view(
    app: &AppView,
    window: &Window,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    let lang = app.lang();
    if app.library.playlists.is_empty() && app.library.folders.is_empty() {
        return render_empty_welcome(lang, cx).into_any_element();
    }

    const PLAYLIST_CARD_WIDTH: f32 = 292.0;
    const PLAYLIST_GRID_GAP: f32 = 18.0;
    const PLAYLIST_GRID_PAD_X: f32 = 26.0;

    let sort_mode = app.library.playlist_sort_mode;
    let source_filter = app.playlist_source_filter;
    let active_folder_id = app
        .selected_folder_id
        .as_deref()
        .filter(|fid| app.library.folder_exists(fid))
        .map(|fid| fid.to_string());
    let ordered_indices: Vec<usize> = if let Some(fid) = active_folder_id.as_deref() {
        // Custom folders always use manual Drag & Drop order without sort/filter controls
        (0..app.library.playlists.len())
            .filter(|&idx| app.library.playlists[idx].folder_id.as_deref() == Some(fid))
            .collect()
    } else {
        app.library
            .ordered_playlist_indices()
            .into_iter()
            .filter(|&idx| {
                let pl = &app.library.playlists[idx];
                match source_filter {
                    PlaylistSourceFilter::All => true,
                    PlaylistSourceFilter::YouTube => pl.is_youtube_imported(),
                    PlaylistSourceFilter::Custom => !pl.is_youtube_imported(),
                    PlaylistSourceFilter::NoFolder => pl
                        .folder_id
                        .as_deref()
                        .map(|fid| !app.library.folder_exists(fid))
                        .unwrap_or(true),
                }
            })
            .collect()
    };
    let playing_playlist_id = if app.is_current_video_live() {
        None
    } else {
        app.playback.as_ref().map(|p| p.playlist_id.clone())
    };
    let grid_root_bounds_cell = app.grid_root_bounds.clone();
    let show_grid_scroll_top = -f32::from(app.playlists_scroll_handle.offset().y) > 260.0;
    let sidebar_w = animated_sidebar_width(app);

    let avail_w = (f32::from(window.viewport_size().width) - sidebar_w - PLAYLIST_GRID_PAD_X * 2.0)
        .max(PLAYLIST_CARD_WIDTH);
    let grid_cols = (((avail_w + PLAYLIST_GRID_GAP)
        / (PLAYLIST_CARD_WIDTH + PLAYLIST_GRID_GAP))
        .floor() as usize)
        .max(1);
    let effective_cols = grid_cols.min(ordered_indices.len().max(1));
    let grid_content_w = effective_cols as f32 * PLAYLIST_CARD_WIDTH
        + effective_cols.saturating_sub(1) as f32 * PLAYLIST_GRID_GAP;
    let controls_bar_w = grid_cols as f32 * PLAYLIST_CARD_WIDTH
        + grid_cols.saturating_sub(1) as f32 * PLAYLIST_GRID_GAP;

    // Resolve anchored hover tooltip for Playlist Cards AND Collapsed Discord-style Sidebar Rail
    let grid_tooltip_overlay: Option<(f32, f32, String, String)> =
        if let (Some(root_b), Some(btn)) =
            (app.grid_root_bounds.get(), app.grid_tooltip_btn_bounds)
        {
            let is_rail = app.active_tooltip == Some(AppTooltipTarget::SidebarRail);
            let is_card_folder = app.active_tooltip == Some(AppTooltipTarget::CardFolder);
            let target_info: Option<(String, String)> = match app.active_tooltip {
                Some(AppTooltipTarget::CardEdit) => Some((
                    tr(lang, "Playlist bearbeiten", "Edit Playlist").to_string(),
                    tr(
                        lang,
                        "Name und Ordner dieser Playlist bearbeiten",
                        "Edit this playlist's name and folder",
                    )
                    .to_string(),
                )),
                Some(AppTooltipTarget::CardResetWatched) => Some((
                    tr(lang, "Gesehen zurücksetzen", "Reset Watched").to_string(),
                    tr(
                        lang,
                        "Setzt Gesehen-Status & Fortschritt dieser Playlist zurück",
                        "Resets watched status & progress for this playlist",
                    )
                    .to_string(),
                )),
                Some(AppTooltipTarget::CardDelete) => Some((
                    tr(lang, "Playlist löschen", "Delete Playlist").to_string(),
                    tr(
                        lang,
                        "Entfernt diese Playlist nach Sicherheitsabfrage",
                        "Removes this playlist after confirmation",
                    )
                    .to_string(),
                )),
                Some(AppTooltipTarget::CardFolder) | Some(AppTooltipTarget::SidebarRail) => {
                    app.active_tooltip_custom.clone()
                }
                _ => None,
            };

            target_info.map(|(title, sub)| {
                let root_x = f32::from(root_b.origin.x);
                let root_y = f32::from(root_b.origin.y);
                let root_w = f32::from(root_b.size.width);
                let root_h = f32::from(root_b.size.height);

                let btn_left = f32::from(btn.origin.x) - root_x;
                let btn_right = btn_left + f32::from(btn.size.width);
                let btn_top = f32::from(btn.origin.y) - root_y;
                let btn_bottom = btn_top + f32::from(btn.size.height);
                let btn_center_x = btn_left + f32::from(btn.size.width) * 0.5;
                let btn_center_y = btn_top + f32::from(btn.size.height) * 0.5;

                let est_h = if sub.is_empty() { 32.0_f32 } else { 50.0_f32 };
                if is_rail {
                    let left = (btn_right + 10.0).min((root_w - 220.0).max(12.0));
                    let top = (btn_center_y - est_h * 0.5)
                        .clamp(10.0, (root_h - est_h - 10.0).max(10.0));
                    (left, top, title, sub)
                } else if is_card_folder {
                    // Anchor directly ABOVE the folder icon so the tooltip stays cleanly inside the card cover
                    let left = btn_left.clamp(12.0, (root_w - 180.0).max(12.0));
                    let top = (btn_top - est_h - 6.0).max(10.0);
                    (left, top, title, sub)
                } else {
                    let est_w = 240.0_f32;
                    let left = (btn_center_x - est_w * 0.5)
                        .clamp(12.0, (root_w - est_w - 12.0).max(12.0));
                    let top = if root_h - btn_bottom >= est_h + 14.0 {
                        btn_bottom + 8.0
                    } else {
                        (btn_top - est_h - 8.0).max(12.0)
                    };
                    (left, top, title, sub)
                }
            })
        } else {
            None
        };

    div()
        .relative()
        .flex_1()
        .h_full()
        .bg(Theme::bg_sidebar())
        .flex()
        .flex_row()
        .overflow_hidden()
        .child(
            canvas(
                move |bounds, _window, _cx| {
                    grid_root_bounds_cell.set(Some(bounds));
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0(),
        )
        // Always-present Collapsible Left Folders Sidebar (Expanded 248px <-> Compact 64px Discord Rail)
        .child(render_folders_sidebar(app, cx))
        // Main Playlists Content Viewport (Title lives in Custom Titlebar; rounded top-left curves cleanly into Titlebar & Sidebar)
        .child(
            div()
                .relative()
                .flex_1()
                .min_w_0()
                .h_full()
                .bg(Theme::bg_app())
                .rounded_tl(px(16.0))
                .border_t_1()
                .border_l_1()
                .border_color(Theme::border_subtle())
                .overflow_hidden()
                .flex()
                .flex_col()
                // Sticky Filter (left) & Sort (right) Bar aligned cleanly to the Card Grid edges (only in "Alle Playlisten")
                .when(active_folder_id.is_none(), |d| {
                    d.child(
                        div()
                            .flex_shrink_0()
                            .w_full()
                            .px(px(26.0))
                            .pt(px(16.0))
                            .pb(px(10.0))
                            .bg(Theme::bg_app())
                            .flex()
                            .justify_center()
                            .child(
                                div()
                                    .w(px(controls_bar_w))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(12.0))
                                    .flex_wrap()
                                    // Left: Source Filter aligned to first card's left edge
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .flex_wrap()
                                            .child(
                                                div()
                                                    .mr(px(4.0))
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(Theme::text_muted())
                                                    .child("Filter:"),
                                            )
                                            .child(render_source_filter_pill(
                                                "src-filter-all",
                                                tr(lang, "Alle", "All"),
                                                source_filter == PlaylistSourceFilter::All,
                                                PlaylistSourceFilter::All,
                                                false,
                                                cx,
                                            ))
                                            .child(render_source_filter_pill(
                                                "src-filter-yt",
                                                "YouTube",
                                                source_filter == PlaylistSourceFilter::YouTube,
                                                PlaylistSourceFilter::YouTube,
                                                true,
                                                cx,
                                            ))
                                            .child(render_source_filter_pill(
                                                "src-filter-custom",
                                                tr(lang, "Eigene", "Custom"),
                                                source_filter == PlaylistSourceFilter::Custom,
                                                PlaylistSourceFilter::Custom,
                                                false,
                                                cx,
                                            ))
                                            .child(render_source_filter_pill(
                                                "src-filter-no-folder",
                                                tr(lang, "Ohne Ordner", "No Folder"),
                                                source_filter == PlaylistSourceFilter::NoFolder,
                                                PlaylistSourceFilter::NoFolder,
                                                false,
                                                cx,
                                            )),
                                    )
                                    // Right: Sort Controls aligned to last card's right edge
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .flex_wrap()
                                            .child(
                                                div()
                                                    .mr(px(4.0))
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(Theme::text_muted())
                                                    .child(tr(lang, "Sortieren:", "Sort:")),
                                            )
                                            .child(render_sort_pill(
                                                "sort-manual",
                                                tr(lang, "Eigene Reihenfolge", "Custom Order"),
                                                sort_mode == PlaylistSortMode::Manual,
                                                PlaylistSortMode::Manual,
                                                cx,
                                            ))
                                            .child(render_sort_pill(
                                                "sort-name-asc",
                                                "Name A–Z",
                                                sort_mode == PlaylistSortMode::NameAsc,
                                                PlaylistSortMode::NameAsc,
                                                cx,
                                            ))
                                            .child(render_sort_pill(
                                                "sort-name-desc",
                                                "Name Z–A",
                                                sort_mode == PlaylistSortMode::NameDesc,
                                                PlaylistSortMode::NameDesc,
                                                cx,
                                            ))
                                            .child(render_sort_pill(
                                                "sort-progress",
                                                tr(lang, "Fortschritt", "Progress"),
                                                sort_mode == PlaylistSortMode::ProgressDesc,
                                                PlaylistSortMode::ProgressDesc,
                                                cx,
                                            )),
                                    ),
                            ),
                    )
                })
                // Scrollable Responsive Playlist Cards Area inside bounded LRU cover cache
                .child(
                    div()
                        .relative()
                        .image_cache(app.covers_image_cache.clone())
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .id("playlists-grid-scroll")
                                .track_scroll(&app.playlists_scroll_handle)
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .px(px(26.0))
                                .pt(if active_folder_id.is_some() {
                                    px(20.0)
                                } else {
                                    px(10.0)
                                })
                                .pb(px(26.0))
                                .on_scroll(cx.listener(|this, _evt: &ScrollEvent, _window, cx| {
                                    this.cancel_scroll_animation();
                                    cx.notify();
                                }))
                                .child(if ordered_indices.is_empty() {
                                    let empty_msg = if active_folder_id.is_some() {
                                        tr(
                                            lang,
                                            "Dieser Ordner enthält noch keine Playlisten. Ziehe eine Playlist aus „Alle Playlisten“ auf den Ordner oder bearbeite eine Playlist.",
                                            "This folder has no playlists yet. Drag a playlist from \"All Playlists\" onto this folder or edit a playlist.",
                                        )
                                    } else {
                                        match source_filter {
                                            PlaylistSourceFilter::YouTube => tr(
                                                lang,
                                                "Keine importierten YouTube-Playlisten vorhanden.",
                                                "No imported YouTube playlists found.",
                                            ),
                                            PlaylistSourceFilter::Custom => tr(
                                                lang,
                                                "Keine eigenen Playlisten vorhanden.",
                                                "No custom playlists found.",
                                            ),
                                            PlaylistSourceFilter::NoFolder => tr(
                                                lang,
                                                "Alle Playlisten sind bereits einem Ordner zugeordnet.",
                                                "All playlists are already assigned to a folder.",
                                            ),
                                            PlaylistSourceFilter::All => tr(
                                                lang,
                                                "Keine Playlisten vorhanden.",
                                                "No playlists yet.",
                                            ),
                                        }
                                    };
                            div()
                                .w_full()
                                .p(px(32.0))
                                .rounded(px(16.0))
                                .bg(Theme::bg_surface())
                                .border_1()
                                .border_color(Theme::border_subtle())
                                .text_sm()
                                .text_color(Theme::text_muted())
                                .text_center()
                                .child(empty_msg)
                                .into_any_element()
                        } else {
                            let covers_cache = app.covers_image_cache.clone();
                            // O(1) folder name lookup per card (only needed in "Alle Playlisten")
                            let folder_names: HashMap<&str, &str> = if active_folder_id.is_none() {
                                app.library
                                    .folders
                                    .iter()
                                    .map(|f| (f.id.as_str(), f.name.as_str()))
                                    .collect()
                            } else {
                                HashMap::new()
                            };
                            div()
                                .w_full()
                                .flex()
                                .justify_center()
                                .child(
                                    div()
                                        .w(px(grid_content_w))
                                        .flex()
                                        .flex_wrap()
                                        .gap(px(PLAYLIST_GRID_GAP))
                                        .children(ordered_indices.iter().map(|&orig_idx| {
                                            let pl = &app.library.playlists[orig_idx];
                                            let drop_side = app
                                                .playlist_drag_target
                                                .as_ref()
                                                .and_then(|(target_id, side)| {
                                                    if target_id == &pl.id {
                                                        Some(*side)
                                                    } else {
                                                        None
                                                    }
                                                });
                                            // Only show folder badge indicator when viewing "Alle Playlisten"
                                            let folder_info = if active_folder_id.is_none() {
                                                pl.folder_id.as_deref().and_then(|fid| {
                                                    folder_names
                                                        .get(fid)
                                                        .map(|&name| (fid.to_string(), name.to_string()))
                                                })
                                            } else {
                                                None
                                            };
                                            let pl_stats = pl.stats();
                                            render_playlist_card(
                                                PlaylistCardArgs {
                                                    pl,
                                                    stats: pl_stats,
                                                    is_playing: !pl_stats.is_live_only
                                                        && playing_playlist_id.as_deref()
                                                            == Some(pl.id.as_str()),
                                                    drop_side,
                                                    folder_info,
                                                    covers_cache: &covers_cache,
                                                    lang,
                                                },
                                                cx,
                                            )
                                        })),
                                )
                                .into_any_element()
                        }),
                )
                .child(render_vertical_scrollbar(app, ScrollbarTarget::Playlists, cx)),
        )
        // Floating Scroll-to-Top Button (appears after scrolling down)
        .when(show_grid_scroll_top, |d| {
            d.child(
                div()
                    .id("btn-playlists-scroll-top")
                    .absolute()
                    .bottom(px(22.0))
                    .right(px(26.0))
                    .size(px(42.0))
                    .rounded(px(999.0))
                    .bg(Theme::primary_indigo())
                    .border_1()
                    .border_color(Theme::primary_indigo_hover())
                    .hover(|s| s.bg(Theme::primary_indigo_hover()))
                    .shadow_lg()
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.scroll_playlists_to_top(cx);
                    }))
                    .child(icon("icons/arrow-up.svg", 18.0, gpui::white().into())),
            )
        }),
        )
        // Unified Anchored Hover Tooltip Overlay (renders over Sidebar Rail AND Playlist Cards without clipping)
        .when_some(grid_tooltip_overlay, |d, (left, top, title, sub)| {
            d.child(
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
                    }),
            )
        })
        .into_any_element()
}

struct PlaylistCardArgs<'a> {
    pl: &'a Playlist,
    stats: PlaylistStats,
    is_playing: bool,
    drop_side: Option<PlaylistDropSide>,
    folder_info: Option<(String, String)>,
    covers_cache: &'a Entity<LruImageCache>,
    lang: AppLanguage,
}

fn render_playlist_card(
    args: PlaylistCardArgs<'_>,
    cx: &mut Context<AppView>,
) -> impl IntoElement + use<> {
    let PlaylistCardArgs {
        pl,
        stats,
        is_playing,
        drop_side,
        folder_info,
        covers_cache,
        lang,
    } = args;
    let has_folder = folder_info.is_some();
    let pl_id_open = pl.id.clone();
    let pl_id_play = pl.id.clone();
    let pl_id_reset = pl.id.clone();
    let pl_id_rename = pl.id.clone();
    let pl_id_del = pl.id.clone();
    let pl_id_drag_check = pl.id.clone();
    let pl_id_move = pl.id.clone();
    let pl_id_drop = pl.id.clone();

    let total = stats.total;
    let trackable = stats.trackable;
    let watched = stats.watched;
    let ratio = stats.progress_ratio();
    let all_watched = stats.all_watched();
    let is_live_only = stats.is_live_only;
    let can_reset_watched = stats.has_resettable;
    let is_yt = pl.is_youtube_imported();
    let resume_idx = stats.resume_index;
    let has_resume = stats.has_resumable;
    let duration_label = stats.duration_label_in(lang);

    let cover_thumb = pl
        .cover_url
        .as_ref()
        .and_then(|_| cached_thumbnail_if_exists(&pl.cover_cache_key()))
        .or_else(|| {
            pl.videos
                .get(resume_idx)
                .or_else(|| pl.videos.first())
                .and_then(|v| cached_thumbnail_if_exists(&v.video_id))
        });

    let drag_payload = DraggedPlaylist {
        id: pl.id.clone(),
        name: pl.name.clone(),
        video_count: total,
    };

    // Outer relative wrapper allows the glowing insertion indicator bar to render in the gap between cards
    div()
        .id(SharedString::from(format!("pl-card-slot-{}", pl.id)))
        .relative()
        .w(px(292.0))
        .on_drag(drag_payload, |drag, _cursor_offset, _window, cx| {
            let name = drag.name.clone();
            let video_count = drag.video_count;
            cx.new(|_| DraggedPlaylistGhost { name, video_count })
        })
        .on_drag_move::<DraggedPlaylist>(cx.listener(
            move |this, evt: &DragMoveEvent<DraggedPlaylist>, _window, cx| {
                if evt.drag(cx).id == pl_id_move {
                    if this
                        .playlist_drag_target
                        .as_ref()
                        .map(|(id, _)| id.as_str())
                        == Some(pl_id_move.as_str())
                    {
                        this.update_playlist_drag_target(None, cx);
                    }
                    return;
                }
                if evt.bounds.contains(&evt.event.position) {
                    let mid_x =
                        f32::from(evt.bounds.origin.x) + f32::from(evt.bounds.size.width) * 0.5;
                    let side = if f32::from(evt.event.position.x) < mid_x {
                        PlaylistDropSide::Before
                    } else {
                        PlaylistDropSide::After
                    };
                    this.update_playlist_drag_target(Some((pl_id_move.clone(), side)), cx);
                } else if this
                    .playlist_drag_target
                    .as_ref()
                    .map(|(id, _)| id.as_str())
                    == Some(pl_id_move.as_str())
                {
                    this.update_playlist_drag_target(None, cx);
                }
            },
        ))
        .on_drop(cx.listener(move |this, dragged: &DraggedPlaylist, _window, cx| {
            let side = this
                .playlist_drag_target
                .as_ref()
                .and_then(|(id, s)| if id == &pl_id_drop { Some(*s) } else { None })
                .unwrap_or(PlaylistDropSide::Before);
            this.reorder_playlist_relative(&dragged.id, &pl_id_drop, side, cx);
        }))
        // Actual Playlist Card (1px outer border + zero-shift 2px inner ring = crisp 3px on active/resume/hover)
        .child({
            let card_grp = SharedString::from(format!("grp-pl-card-{}", pl.id));
            let is_completed_dim = !is_playing && all_watched;
            let active_border_col = if drop_side.is_some() {
                Some(Theme::primary_indigo_border())
            } else if is_playing {
                Some(Theme::primary_indigo())
            } else if has_resume {
                Some(Theme::primary_indigo_border())
            } else {
                None
            };
            let hover_border_col = if is_playing {
                Theme::primary_indigo_hover()
            } else {
                Theme::primary_indigo_border()
            };

            div()
                .id(SharedString::from(format!("pl-card-{}", pl.id)))
                .group(card_grp.clone())
                .relative()
                .w_full()
                .rounded(px(16.0))
                .bg(Theme::bg_surface())
                .border_1()
                .border_color(active_border_col.unwrap_or_else(Theme::border_subtle))
                .when(is_completed_dim, |d| d.opacity(0.62))
                .hover(move |s| {
                    let s = s.border_color(hover_border_col);
                    if is_completed_dim {
                        s.opacity(0.92)
                    } else {
                        s
                    }
                })
                .drag_over::<DraggedPlaylist>(move |style, dragged, _window, _cx| {
                    if dragged.id == pl_id_drag_check {
                        style.opacity(0.38)
                    } else {
                        style
                    }
                })
                .overflow_hidden()
                .flex()
                .flex_col()
        // Clickable Top Cover Banner (opens Playlist Detail)
        .child(
            div()
                .id(SharedString::from(format!("pl-card-cover-{}", pl.id)))
                .relative()
                .w_full()
                .h(px(162.0))
                .rounded_t(px(15.0))
                .bg(Theme::bg_stage())
                .cursor_pointer()
                .overflow_hidden()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.select_playlist(&pl_id_open, cx);
                }))
                .child(if let Some(path) = cover_thumb {
                    img(path)
                        .image_cache(covers_cache)
                        .size_full()
                        .rounded_t(px(15.0))
                        .object_fit(ObjectFit::Cover)
                        .into_any_element()
                } else {
                    div()
                        .size_full()
                        .bg(Theme::bg_surface_elevated())
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(8.0))
                        .child(icon(
                            "icons/list-video.svg",
                            32.0,
                            Theme::primary_indigo_hover(),
                        ))
                        .child(
                            div()
                                .text_xs()
                                .text_color(Theme::text_muted())
                                .child(tr(lang, "Noch keine Videos", "No videos yet")),
                        )
                        .into_any_element()
                })
                // Top-left source badge
                .child(
                    div()
                        .absolute()
                        .top(px(10.0))
                        .left(px(10.0))
                        .px(px(8.0))
                        .py(px(3.0))
                        .rounded(px(999.0))
                        .bg(gpui::rgba(0x09090dd8))
                        .border_1()
                        .border_color(if is_yt {
                            Theme::border_accent()
                        } else {
                            Theme::primary_indigo_border()
                        })
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .text_size(px(10.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(if is_yt {
                            Theme::accent()
                        } else {
                            Theme::primary_indigo_hover()
                        })
                        .when(!is_yt, |d| {
                            d.child(icon("icons/sparkles.svg", 10.0, Theme::primary_indigo_hover()))
                        })
                        .child(if is_yt {
                            "YouTube"
                        } else {
                            tr(lang, "Eigene", "Custom")
                        }),
                )
                // Top-right badge (Recently Watched in primary indigo or Completed)
                .when(is_playing, |d| {
                    d.child(
                        div()
                            .absolute()
                            .top(px(10.0))
                            .right(px(10.0))
                            .px(px(8.0))
                            .py(px(3.0))
                            .rounded(px(999.0))
                            .bg(Theme::primary_indigo())
                            .border_1()
                            .border_color(Theme::primary_indigo_hover())
                            .text_size(px(10.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(gpui::white())
                            .child(tr(lang, "Zuletzt Angeschaut", "Recently Watched")),
                    )
                })
                .when(!is_playing && all_watched, |d| {
                    d.child(
                        div()
                            .absolute()
                            .top(px(10.0))
                            .right(px(10.0))
                            .size(px(24.0))
                            .rounded(px(999.0))
                            .bg(Theme::watched())
                            .border_1()
                            .border_color(Theme::watched())
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon("icons/check.svg", 13.0, gpui::white().into())),
                    )
                })
                .when(!is_playing && has_resume, |d| {
                    d.child(
                        div()
                            .absolute()
                            .top(px(10.0))
                            .right(px(10.0))
                            .px(px(8.0))
                            .py(px(3.0))
                            .rounded(px(999.0))
                            .bg(Theme::primary_indigo())
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .text_size(px(10.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(gpui::white())
                            .child(icon("icons/play.svg", 9.0, gpui::white().into()))
                            .child(format!(
                                "{} • #{}",
                                tr(lang, "Weiter", "Resume"),
                                resume_idx + 1
                            )),
                    )
                })
                // Bottom-left Folder Indicator Icon (high-contrast solid hover, tooltip directly above inside card)
                .when_some(folder_info, |d, (fid, fname)| {
                    let btn_bounds: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));
                    let btn_bounds_hover = btn_bounds.clone();
                    let pl_id_badge = pl.id.clone();
                    let grp = SharedString::from(format!("grp-pl-folder-{}", pl_id_badge));
                    d.child(
                        div()
                            .id(SharedString::from(format!("pl-card-folder-{}", pl_id_badge)))
                            .group(grp.clone())
                            .absolute()
                            .bottom(px(10.0))
                            .left(px(10.0))
                            .size(px(26.0))
                            .rounded(px(8.0))
                            .bg(gpui::rgba(0x09090df0))
                            .border_1()
                            .border_color(Theme::primary_indigo_border())
                            .hover(|s| {
                                s.bg(Theme::primary_indigo())
                                    .border_color(Theme::primary_indigo_hover())
                            })
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .on_hover(cx.listener(move |this, hovered, _, cx| {
                                this.set_custom_tooltip_hover(
                                    AppTooltipTarget::CardFolder,
                                    btn_bounds_hover.get(),
                                    fname.clone(),
                                    String::new(),
                                    140,
                                    *hovered,
                                    cx,
                                );
                            }))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.select_folder(Some(fid.clone()), cx);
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
                                icon("icons/folder.svg", 13.0, Theme::primary_indigo_hover())
                                    .group_hover(grp, |s| s.text_color(gpui::white())),
                            ),
                    )
                })
                // Bottom-right Video count + duration badge
                .child(
                    div()
                        .absolute()
                        .bottom(px(10.0))
                        .right(px(10.0))
                        .max_w(if has_folder { px(230.0) } else { px(272.0) })
                        .px(px(8.0))
                        .py(px(3.0))
                        .rounded(px(6.0))
                        .bg(gpui::rgba(0x050508d8))
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(gpui::white())
                        .truncate()
                        .child(match duration_label {
                            Some(dur) => format!("{} Videos • {}", total, dur),
                            None => format!("{} Videos", total),
                        }),
                )
                // Bottom progress bar along cover edge (hidden on live-only playlists)
                .when(!is_live_only, |d| {
                    d.child(
                        div()
                            .absolute()
                            .bottom_0()
                            .left_0()
                            .right_0()
                            .h(px(4.0))
                            .bg(gpui::rgba(0x00000099))
                            .child(
                                div()
                                    .h_full()
                                    .w(gpui::relative(ratio))
                                    .bg(if all_watched {
                                        Theme::watched()
                                    } else {
                                        Theme::primary_indigo()
                                    }),
                            ),
                    )
                }),
        )
        // Card Body
        .child(
            div()
                .px(px(14.0))
                .pt(px(14.0))
                .pb(px(12.0))
                .flex()
                .flex_col()
                .gap(px(10.0))
                // Title & Watched Summary (clickable to open)
                .child({
                    let pid_title = pl.id.clone();
                    div()
                        .id(SharedString::from(format!("pl-card-title-{}", pl.id)))
                        .cursor_pointer()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.select_playlist(&pid_title, cx);
                        }))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::BOLD)
                                .text_color(Theme::text_primary())
                                .truncate()
                                .child(pl.name.clone()),
                        )
                        .child(if is_live_only {
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .text_xs()
                                .child(
                                    div()
                                        .size(px(7.0))
                                        .rounded(px(999.0))
                                        .bg(Theme::yt_red()),
                                )
                                .child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(Theme::accent())
                                        .child(if total == 1 {
                                            "Live-Stream".to_string()
                                        } else {
                                            format!("{} Live-Streams", total)
                                        }),
                                )
                                .into_any_element()
                        } else {
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .text_xs()
                                .child(
                                    div()
                                        .text_color(if all_watched {
                                            Theme::watched()
                                        } else {
                                            Theme::text_muted()
                                        })
                                        .child(format!(
                                            "{} / {} {}",
                                            watched,
                                            trackable,
                                            tr(lang, "geschaut", "watched")
                                        )),
                                )
                                .child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if all_watched {
                                            Theme::watched()
                                        } else {
                                            Theme::text_secondary()
                                        })
                                        .child(format!("{}%", (ratio * 100.0).round() as u32)),
                                )
                                .into_any_element()
                        })
                })
                // Footer Action Bar: Quick Play + Rename + Reset Watched + Delete
                .child(
                    div()
                        .pt(px(12.0))
                        .border_t_1()
                        .border_color(Theme::border_subtle())
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(6.0))
                        // Left: Play button (or Open if empty)
                        .child(if total > 0 {
                            div()
                                .id(SharedString::from(format!("pl-card-play-{}", pl.id)))
                                .px(px(11.0))
                                .py(px(6.0))
                                .rounded(px(8.0))
                                .bg(Theme::primary_indigo())
                                .hover(|s| s.bg(Theme::primary_indigo_hover()))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .gap(px(5.0))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(gpui::white())
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.start_playback(&pl_id_play, resume_idx, window, cx);
                                }))
                                .child(icon("icons/play.svg", 11.0, gpui::white().into()))
                                .child(if has_resume {
                                    tr(lang, "Weiter", "Resume")
                                } else {
                                    tr(lang, "Abspielen", "Play")
                                })
                                .into_any_element()
                        } else {
                            let pid_open = pl.id.clone();
                            div()
                                .id(SharedString::from(format!("pl-card-open-{}", pl.id)))
                                .px(px(11.0))
                                .py(px(6.0))
                                .rounded(px(8.0))
                                .bg(Theme::bg_surface_elevated())
                                .hover(|s| s.bg(Theme::bg_surface_hover()))
                                .cursor_pointer()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(Theme::text_secondary())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.select_playlist(&pid_open, cx);
                                }))
                                .child(tr(lang, "Öffnen", "Open"))
                                .into_any_element()
                        })
                        // Right: Rename (Bearbeiten) + Reset Watched (Gesehen zurücksetzen) + Delete (Löschen)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(3.0))
                                .child({
                                    let grp = SharedString::from(format!("grp-pl-rename-{}", pl.id));
                                    let btn_bounds: Rc<Cell<Option<Bounds<Pixels>>>> =
                                        Rc::new(Cell::new(None));
                                    let btn_bounds_hover = btn_bounds.clone();
                                    div()
                                        .id(SharedString::from(format!("pl-rename-{}", pl.id)))
                                        .group(grp.clone())
                                        .relative()
                                        .size(px(26.0))
                                        .rounded(px(7.0))
                                        .cursor_pointer()
                                        .hover(|s| s.bg(Theme::bg_surface_hover()))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .on_hover(cx.listener(move |this, hovered, _, cx| {
                                            this.set_card_tooltip_hover(
                                                AppTooltipTarget::CardEdit,
                                                btn_bounds_hover.get(),
                                                *hovered,
                                                cx,
                                            );
                                        }))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.clear_tooltip(cx);
                                            this.open_edit_playlist_modal(
                                                &pl_id_rename,
                                                window,
                                                cx,
                                            );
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
                                            icon("icons/edit.svg", 13.0, Theme::text_muted())
                                                .group_hover(grp, |s| s.text_color(gpui::white())),
                                        )
                                })
                                .when(can_reset_watched, |d| {
                                    let grp = SharedString::from(format!("grp-pl-reset-{}", pl.id));
                                    let btn_bounds: Rc<Cell<Option<Bounds<Pixels>>>> =
                                        Rc::new(Cell::new(None));
                                    let btn_bounds_hover = btn_bounds.clone();
                                    d.child(
                                        div()
                                            .id(SharedString::from(format!(
                                                "pl-reset-watched-{}",
                                                pl.id
                                            )))
                                            .group(grp.clone())
                                            .relative()
                                            .size(px(26.0))
                                            .rounded(px(7.0))
                                            .cursor_pointer()
                                            .hover(|s| s.bg(Theme::danger()))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .on_hover(cx.listener(move |this, hovered, _, cx| {
                                                this.set_card_tooltip_hover(
                                                    AppTooltipTarget::CardResetWatched,
                                                    btn_bounds_hover.get(),
                                                    *hovered,
                                                    cx,
                                                );
                                            }))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.clear_tooltip(cx);
                                                this.reset_playlist_watched(&pl_id_reset, cx);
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
                                                icon(
                                                    "icons/eye-off.svg",
                                                    13.0,
                                                    Theme::text_muted(),
                                                )
                                                .group_hover(grp, |s| s.text_color(gpui::white())),
                                            ),
                                    )
                                })
                                .child({
                                    let grp = SharedString::from(format!("grp-pl-del-{}", pl.id));
                                    let btn_bounds: Rc<Cell<Option<Bounds<Pixels>>>> =
                                        Rc::new(Cell::new(None));
                                    let btn_bounds_hover = btn_bounds.clone();
                                    div()
                                        .id(SharedString::from(format!("pl-del-{}", pl.id)))
                                        .group(grp.clone())
                                        .relative()
                                        .size(px(26.0))
                                        .rounded(px(7.0))
                                        .cursor_pointer()
                                        .hover(|s| s.bg(Theme::danger()))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .on_hover(cx.listener(move |this, hovered, _, cx| {
                                            this.set_card_tooltip_hover(
                                                AppTooltipTarget::CardDelete,
                                                btn_bounds_hover.get(),
                                                *hovered,
                                                cx,
                                            );
                                        }))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.clear_tooltip(cx);
                                            this.open_delete_playlist_modal(&pl_id_del, cx);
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
                                            icon("icons/trash.svg", 13.0, Theme::text_muted())
                                                .group_hover(grp, |s| s.text_color(gpui::white())),
                                        )
                                }),
                        ),
                ),
            )
            // Zero-shift 2px inner ring combining with the 1px outer border into a crisp 3px border
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(15.0))
                    .border_2()
                    .border_color(active_border_col.unwrap_or_else(gpui::transparent_black))
                    .group_hover(card_grp, move |s| s.border_color(hover_border_col)),
            )
        })
        // Clean vertical insertion bar BEFORE this card (matches Sidebar drag indicator — no circles, no text)
        .when(drop_side == Some(PlaylistDropSide::Before), |d| {
            d.child(
                div()
                    .absolute()
                    .left(px(-10.5))
                    .top(px(8.0))
                    .bottom(px(8.0))
                    .w(px(3.0))
                    .rounded(px(999.0))
                    .bg(Theme::primary_indigo_hover()),
            )
        })
        // Clean vertical insertion bar AFTER this card (matches Sidebar drag indicator — no circles, no text)
        .when(drop_side == Some(PlaylistDropSide::After), |d| {
            d.child(
                div()
                    .absolute()
                    .right(px(-10.5))
                    .top(px(8.0))
                    .bottom(px(8.0))
                    .w(px(3.0))
                    .rounded(px(999.0))
                    .bg(Theme::primary_indigo_hover()),
            )
        })
}

/// Central View 2: Collapsible Folders Sidebar + Selected Playlist Detail with Videos in the matching modern Card Grid.
pub fn render_playlist_detail_view(
    app: &AppView,
    window: &Window,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    let Some(playlist) = app.selected_playlist() else {
        return render_playlists_grid_view(app, window, cx).into_any_element();
    };

    let lang = app.lang();
    let pl_id = playlist.id.clone();
    let stats = playlist.stats();
    let total = stats.total;
    let trackable = stats.trackable;
    let watched = stats.watched;
    let unwatched = trackable.saturating_sub(watched);
    let is_live_only = stats.is_live_only;
    let can_reset_watched = stats.has_resettable;
    let is_yt = playlist.is_youtube_imported();
    let active_tooltip = app.active_tooltip;

    let root_bounds_cell = app.detail_root_bounds.clone();
    let show_detail_scroll_top =
        -f32::from(app.detail_scroll_handle.0.borrow().base_handle.offset().y) > 260.0;

    let sidebar_w = animated_sidebar_width(app);

    let filter = if is_live_only {
        VideoFilter::All
    } else {
        app.video_filter
    };
    let filtered_indices: Vec<usize> = playlist
        .videos
        .iter()
        .enumerate()
        .filter_map(|(idx, v)| {
            let keep = match filter {
                VideoFilter::All => true,
                VideoFilter::Unwatched => !v.is_live_stream() && !v.watched,
                VideoFilter::Watched => !v.is_live_stream() && v.watched,
            };
            keep.then_some(idx)
        })
        .collect();
    let filtered_count = filtered_indices.len();

    // Responsive column count matching the uniform video card width + gap layout beside the sidebar
    let avail_w = (f32::from(window.viewport_size().width) - sidebar_w - VIDEO_GRID_PAD_X * 2.0)
        .max(VIDEO_CARD_WIDTH);
    let grid_cols =
        (((avail_w + VIDEO_GRID_GAP) / (VIDEO_CARD_WIDTH + VIDEO_GRID_GAP)).floor() as usize)
            .max(1);
    let effective_cols = grid_cols.min(filtered_count.max(1));
    let row_content_w = effective_cols as f32 * VIDEO_CARD_WIDTH
        + effective_cols.saturating_sub(1) as f32 * VIDEO_GRID_GAP;
    // Filter & Action bar always spans the full possible grid width for the current app width
    let detail_controls_w = grid_cols as f32 * VIDEO_CARD_WIDTH
        + grid_cols.saturating_sub(1) as f32 * VIDEO_GRID_GAP;
    let row_count = filtered_count.div_ceil(grid_cols);

    let resume_idx = stats.resume_index;
    let has_resume_progress = stats.has_resumable;
    let show_floating_resume = !is_live_only && total > 0;
    // Append one empty uniform-height spacer row at the very end when the floating resume pill is shown,
    // so bottom videos can scroll clear of the pill WITHOUT shrinking uniform_list's visible viewport!
    let list_row_count = row_count + usize::from(show_floating_resume);
    let resume_video = playlist.videos.get(resume_idx);
    let resume_video_ratio = resume_video.and_then(|v| v.resume_progress_ratio());
    let resume_thumb = resume_video
        .and_then(|v| cached_thumbnail_if_exists(&v.video_id))
        .or_else(|| {
            playlist
                .cover_url
                .as_ref()
                .and_then(|_| cached_thumbnail_if_exists(&playlist.cover_cache_key()))
        })
        .or_else(|| {
            playlist
                .videos
                .first()
                .and_then(|v| cached_thumbnail_if_exists(&v.video_id))
        });

    // Resolve anchored tooltip for the Sidebar (Collapsed Rail & Expanded Header/Sync Buttons)
    let detail_tooltip_overlay: Option<(f32, f32, String, String)> =
        if active_tooltip == Some(AppTooltipTarget::SidebarRail) {
            app.detail_root_bounds.get().and_then(|root_b| {
                let root_x = f32::from(root_b.origin.x);
                let root_y = f32::from(root_b.origin.y);
                let root_w = f32::from(root_b.size.width);
                let root_h = f32::from(root_b.size.height);
                app.grid_tooltip_btn_bounds
                    .zip(app.active_tooltip_custom.clone())
                    .map(|(btn, (title, sub))| {
                        let btn_right =
                            (f32::from(btn.origin.x) - root_x) + f32::from(btn.size.width);
                        let btn_center_y =
                            (f32::from(btn.origin.y) - root_y) + f32::from(btn.size.height) * 0.5;
                        let est_h = if sub.is_empty() { 32.0_f32 } else { 50.0_f32 };
                        let left = (btn_right + 10.0).min((root_w - 220.0).max(12.0));
                        let top = (btn_center_y - est_h * 0.5)
                            .clamp(10.0, (root_h - est_h - 10.0).max(10.0));
                        (left, top, title, sub)
                    })
            })
        } else {
            None
        };

    div()
        .relative()
        .flex_1()
        .h_full()
        .bg(Theme::bg_sidebar())
        .flex()
        .flex_row()
        .overflow_hidden()
        .child(
            canvas(
                move |bounds, _window, _cx| {
                    root_bounds_cell.set(Some(bounds));
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0(),
        )
        // Always-present Collapsible Left Folders Sidebar with dynamic Back Button under active origin
        .child(render_folders_sidebar(app, cx))
        // Main Playlist Detail Viewport (Playlist Title lives in Custom Titlebar; rounded top-left curves into Sidebar)
        .child(
            div()
                .relative()
                .flex_1()
                .min_w_0()
                .h_full()
                .bg(Theme::bg_app())
                .rounded_tl(px(16.0))
                .border_t_1()
                .border_l_1()
                .border_color(Theme::border_subtle())
                .overflow_hidden()
                .flex()
                .flex_col()
                // Sticky Filter (left) & Action Pills (right) Bar aligned cleanly to the Video Card Grid edges
                .child(
                    div()
                        .flex_shrink_0()
                        .w_full()
                        .px(px(VIDEO_GRID_PAD_X))
                        .pt(px(16.0))
                        .pb(px(10.0))
                        .bg(Theme::bg_app())
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .w(px(detail_controls_w))
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(10.0))
                                .flex_wrap()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(7.0))
                                        .child(render_filter_pill(
                                            "filter-all",
                                            format!("{} ({})", tr(lang, "Alle", "All"), total),
                                            filter == VideoFilter::All,
                                            VideoFilter::All,
                                            cx,
                                        ))
                                        .when(!is_live_only, |d| {
                                            d.child(render_filter_pill(
                                                "filter-unwatched",
                                                format!(
                                                    "{} ({})",
                                                    tr(lang, "Ungesehen", "Unwatched"),
                                                    unwatched
                                                ),
                                                filter == VideoFilter::Unwatched,
                                                VideoFilter::Unwatched,
                                                cx,
                                            ))
                                            .child(render_filter_pill(
                                                "filter-watched",
                                                format!(
                                                    "{} ({})",
                                                    tr(lang, "Geschaut", "Watched"),
                                                    watched
                                                ),
                                                filter == VideoFilter::Watched,
                                                VideoFilter::Watched,
                                                cx,
                                            ))
                                        }),
                                )
                                // Right: Gesehen zurücksetzen Pill (Sync button lives dynamically in the Left Sidebar)
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(7.0))
                                        // Pill: Gesehen zurücksetzen
                                        .when(can_reset_watched, |d| {
                                            let pid = pl_id.clone();
                                            let grp =
                                                SharedString::from("grp-detail-reset-watched");
                                            d.child(
                                                div()
                                                    .id("btn-reset-watched")
                                                    .group(grp.clone())
                                                    .px(px(11.0))
                                                    .py(px(6.0))
                                                    .rounded(px(999.0))
                                                    .bg(Theme::bg_surface_elevated())
                                                    .border_1()
                                                    .border_color(Theme::border_subtle())
                                                    .hover(|s| {
                                                        s.bg(Theme::danger())
                                                            .border_color(Theme::danger())
                                                            .text_color(gpui::white())
                                                    })
                                                    .cursor_pointer()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(5.0))
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(Theme::text_secondary())
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.clear_tooltip(cx);
                                                        this.reset_playlist_watched(&pid, cx);
                                                    }))
                                                    .child(
                                                        icon(
                                                            "icons/eye-off.svg",
                                                            12.0,
                                                            Theme::text_secondary(),
                                                        )
                                                        .group_hover(grp, |s| {
                                                            s.text_color(gpui::white())
                                                        }),
                                                    )
                                                    .child(tr(
                                                        lang,
                                                        "Gesehen zurücksetzen",
                                                        "Reset Watched",
                                                    )),
                                            )
                                        }),
                                ),
                        ),
                )
                // Virtualized Scrollable Video Cards Grid inside bounded LRU ImageCache.
                .child(
                    div()
                        .relative()
                        .image_cache(app.playlist_image_cache.clone())
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .child(if filtered_count == 0 {
                            let msg = if total == 0 {
                                if is_yt {
                                    tr(
                                        lang,
                                        "Diese YouTube-Playlist enthält aktuell keine Videos. Klicke rechts oben auf Synchronisieren, um sie mit YouTube abzugleichen.",
                                        "This YouTube playlist currently has no videos. Click Sync at the top right to fetch updates from YouTube.",
                                    )
                                } else {
                                    tr(
                                        lang,
                                        "Diese Playlist enthält noch keine Videos. Klicke links in der Seitenleiste auf „Video hinzufügen“, um YouTube-Videos per Link hinzuzufügen.",
                                        "This playlist has no videos yet. Click \"Add Video\" in the left sidebar to add YouTube videos by link.",
                                    )
                                }
                            } else {
                                tr(
                                    lang,
                                    "Keine Videos entsprechen dem aktuellen Filter.",
                                    "No videos match the current filter.",
                                )
                            };
                            div()
                                .flex_1()
                                .px(px(VIDEO_GRID_PAD_X))
                                .pt(px(10.0))
                                .pb(px(26.0))
                                .flex()
                                .justify_center()
                                .child(
                                    div()
                                        .w(px(detail_controls_w))
                                        .h(px(96.0))
                                        .p(px(32.0))
                                        .rounded(px(16.0))
                                        .bg(Theme::bg_surface())
                                        .border_1()
                                        .border_color(Theme::border_subtle())
                                        .text_sm()
                                        .text_color(Theme::text_muted())
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_center()
                                        .child(msg),
                                )
                                .into_any_element()
                        } else {
                            gpui::uniform_list(
                                "playlist-videos-scroll",
                                list_row_count,
                                cx.processor(
                                    move |this, range: std::ops::Range<usize>, _window, cx| {
                                        let Some(pl) = this.selected_playlist() else {
                                            return Vec::new();
                                        };
                                        let pid = pl.id.clone();
                                        let total_vids = pl.total_count();
                                        let is_yt_pl = pl.is_youtube_imported();
                                        let cur_filter = this.video_filter;
                                        let playing_vid_id = this.playback.as_ref().and_then(|pb| {
                                            if pb.playlist_id == pl.id {
                                                pl.videos
                                                    .get(pb.video_index)
                                                    .filter(|v| !v.is_live_stream())
                                                    .map(|v| v.id.clone())
                                            } else {
                                                None
                                            }
                                        });

                                        let thumb_cache = this.playlist_image_cache.clone();
                                        let drag_target = this.video_drag_target.clone();
                                        let can_drag = !is_yt_pl
                                            && cur_filter == VideoFilter::All
                                            && total_vids > 1;

                                        range
                                            .map(|row_idx| {
                                                if row_idx >= row_count {
                                                    return div()
                                                        .w_full()
                                                        .h(px(VIDEO_CARD_HEIGHT + VIDEO_GRID_GAP));
                                                }
                                                let start = row_idx * grid_cols;
                                                let end =
                                                    (start + grid_cols).min(filtered_indices.len());
                                                let row_cards: Vec<_> = filtered_indices
                                                    [start..end]
                                                    .iter()
                                                    .filter_map(|&original_idx| {
                                                        let video = pl.videos.get(original_idx)?;
                                                        let is_current = playing_vid_id.as_deref()
                                                            == Some(video.id.as_str());
                                                        let drop_side = if can_drag {
                                                            drag_target.as_ref().and_then(
                                                                |(tid, side)| {
                                                                    if tid == &video.id {
                                                                        Some(*side)
                                                                    } else {
                                                                        None
                                                                    }
                                                                },
                                                            )
                                                        } else {
                                                            None
                                                        };
                                                        Some(render_video_card(
                                                            VideoCardArgs {
                                                                pl_id: &pid,
                                                                original_idx,
                                                                can_drag,
                                                                drop_side,
                                                                video,
                                                                is_current,
                                                                thumb_cache: &thumb_cache,
                                                                lang: this.lang(),
                                                            },
                                                            cx,
                                                        ))
                                                    })
                                                    .collect();

                                                div()
                                                    .w_full()
                                                    .pb(px(VIDEO_GRID_GAP))
                                                    .flex()
                                                    .justify_center()
                                                    .child(
                                                        div()
                                                            .w(px(row_content_w))
                                                            .flex()
                                                            .items_start()
                                                            .gap(px(VIDEO_GRID_GAP))
                                                            .children(row_cards),
                                                    )
                                            })
                                            .collect()
                                    },
                                ),
                            )
                            .track_scroll(&app.detail_scroll_handle)
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .px(px(VIDEO_GRID_PAD_X))
                            .pt(px(10.0))
                            .pb(px(10.0))
                            .on_scroll(cx.listener(|this, _evt: &ScrollEvent, _window, cx| {
                                this.cancel_scroll_animation();
                                cx.notify();
                            }))
                            .into_any_element()
                        })
                        .when(filtered_count > 0, |d| {
                            d.child(render_vertical_scrollbar(app, ScrollbarTarget::Detail, cx))
                        }),
                )
                // Floating Scroll-to-Top Button (positioned neatly beside the Floating Resume Pill)
                .when(show_detail_scroll_top, |d| {
                    d.child(
                        div()
                            .id("btn-detail-scroll-top")
                            .occlude()
                            .absolute()
                            .bottom(px(20.0))
                            .right(if show_floating_resume {
                                px(236.0)
                            } else {
                                px(26.0)
                            })
                            .size(px(42.0))
                            .rounded(px(999.0))
                            .bg(Theme::primary_indigo())
                            .border_1()
                            .border_color(Theme::primary_indigo_hover())
                            .hover(|s| s.bg(Theme::primary_indigo_hover()))
                            .shadow_lg()
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.scroll_detail_to_top(cx);
                            }))
                            .child(icon("icons/arrow-up.svg", 18.0, gpui::white().into())),
                    )
                })
                // Floating Bottom-Right "Weiter schauen" Pill Card (Thumbnail -> "Video X von Y" -> Action Button)
                .when(show_floating_resume, |d| {
                    let pid_thumb = pl_id.clone();
                    let pid_btn = pl_id.clone();
                    let btn_label = if has_resume_progress {
                        tr(lang, "Weiter schauen", "Resume")
                    } else {
                        tr(lang, "Abspielen", "Play")
                    };
                    let resume_cache = app.playlist_image_cache.clone();
                    d.child(
                        div()
                            .id("floating-resume-pill")
                            .occlude()
                            .absolute()
                            .bottom(px(20.0))
                            .right(px(24.0))
                            .w(px(200.0))
                            .p(px(10.0))
                            .rounded(px(18.0))
                            .bg(gpui::rgba(0x141621f4))
                            .border_1()
                            .border_color(Theme::border_strong())
                            .shadow_lg()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(8.0))
                            // 1. Thumbnail
                            .child(
                                div()
                                    .id("floating-resume-thumb")
                                    .relative()
                                    .w_full()
                                    .h(px(101.0))
                                    .rounded(px(11.0))
                                    .bg(Theme::bg_stage())
                                    .border_1()
                                    .border_color(Theme::border_subtle())
                                    .overflow_hidden()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.clear_tooltip(cx);
                                        this.start_playback(&pid_thumb, resume_idx, window, cx);
                                    }))
                                    .child(if let Some(path) = resume_thumb {
                                        img(path)
                                            .image_cache(&resume_cache)
                                            .size_full()
                                            .rounded(px(10.0))
                                            .object_fit(ObjectFit::Cover)
                                            .into_any_element()
                                    } else {
                                        div()
                                            .size_full()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(icon(
                                                "icons/play.svg",
                                                22.0,
                                                Theme::text_muted(),
                                            ))
                                            .into_any_element()
                                    })
                                    .when_some(resume_video_ratio, |thumb_el, prog| {
                                        thumb_el.child(
                                            div()
                                                .absolute()
                                                .bottom(px(6.0))
                                                .left(px(8.0))
                                                .right(px(8.0))
                                                .h(px(4.0))
                                                .rounded(px(999.0))
                                                .bg(gpui::rgba(0x000000b8))
                                                .child(
                                                    div()
                                                        .h_full()
                                                        .w(gpui::relative(prog))
                                                        .rounded(px(999.0))
                                                        .bg(Theme::accent()),
                                                ),
                                        )
                                    }),
                            )
                            // 2. "Video X von Y" / "Video X of Y" text
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Theme::text_primary())
                                    .child(video_of_total_label(lang, resume_idx + 1, total)),
                            )
                            // 3. Play / Weiter schauen button
                            .child(
                                div()
                                    .id("btn-play-playlist")
                                    .w_full()
                                    .py(px(7.5))
                                    .px(px(12.0))
                                    .rounded(px(999.0))
                                    .bg(Theme::primary_indigo())
                                    .hover(|s| s.bg(Theme::primary_indigo_hover()))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .gap(px(6.0))
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(gpui::white())
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.clear_tooltip(cx);
                                        this.start_playback(&pid_btn, resume_idx, window, cx);
                                    }))
                                    .child(icon("icons/play.svg", 12.0, gpui::white().into()))
                                    .child(btn_label),
                            ),
                    )
                }),
        )
        // Unified Anchored Hover Tooltip Overlay (renders over Sidebar Rail AND Detail Action Buttons without clipping)
        .when_some(detail_tooltip_overlay, |d, (left, top, title, sub)| {
            d.child(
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
                    }),
            )
        })
        .into_any_element()
}

struct VideoCardArgs<'a> {
    pl_id: &'a str,
    original_idx: usize,
    can_drag: bool,
    drop_side: Option<PlaylistDropSide>,
    video: &'a VideoItem,
    is_current: bool,
    thumb_cache: &'a Entity<LruImageCache>,
    lang: AppLanguage,
}

fn render_video_card(
    args: VideoCardArgs<'_>,
    cx: &mut Context<AppView>,
) -> impl IntoElement + use<> {
    let VideoCardArgs {
        pl_id,
        original_idx,
        can_drag,
        drop_side,
        video,
        is_current,
        thumb_cache,
        lang,
    } = args;
    let pid_play_thumb = pl_id.to_string();
    let pid_play_title = pl_id.to_string();
    let pid_watch = pl_id.to_string();
    let pid_del = pl_id.to_string();
    let pid_drop = pl_id.to_string();
    let vid_id_watch = video.id.clone();
    let vid_id_del = video.id.clone();
    let vid_id_drag_check = video.id.clone();
    let vid_id_move = video.id.clone();
    let vid_id_drop = video.id.clone();

    let is_live = video.is_live_stream();
    let is_watched = !is_live && video.watched;
    let resume_secs = video.effective_resume_seconds();
    let resume_ratio = video.resume_progress_ratio();
    let thumb_path = cached_thumbnail_if_exists(&video.video_id);

    let drag_payload = DraggedVideo {
        playlist_id: pl_id.to_string(),
        video_item_id: video.id.clone(),
        title: video.title.clone(),
        index_label: format!("#{:02}", original_idx + 1),
    };

    // Outer relative slot wrapper allows the glowing insertion indicator bar to render in the gap between cards
    let slot = div()
        .id(SharedString::from(format!("vid-card-slot-{}", video.id)))
        .relative()
        .w(px(VIDEO_CARD_WIDTH))
        .h(px(VIDEO_CARD_HEIGHT))
        .flex_shrink_0()
        .when(can_drag, |el| {
            el.on_drag(drag_payload, |drag, _cursor_offset, _window, cx| {
                let title = drag.title.clone();
                let index_label = drag.index_label.clone();
                cx.new(|_| DraggedVideoGhost { title, index_label })
            })
            .on_drag_move::<DraggedVideo>(cx.listener(
                move |this, evt: &DragMoveEvent<DraggedVideo>, _window, cx| {
                    let dragged = evt.drag(cx);
                    if dragged.video_item_id == vid_id_move {
                        if this
                            .video_drag_target
                            .as_ref()
                            .map(|(id, _)| id.as_str())
                            == Some(vid_id_move.as_str())
                        {
                            this.update_video_drag_target(None, cx);
                        }
                        return;
                    }
                    if evt.bounds.contains(&evt.event.position) {
                        let mid_x = f32::from(evt.bounds.origin.x)
                            + f32::from(evt.bounds.size.width) * 0.5;
                        let side = if f32::from(evt.event.position.x) < mid_x {
                            PlaylistDropSide::Before
                        } else {
                            PlaylistDropSide::After
                        };
                        this.update_video_drag_target(Some((vid_id_move.clone(), side)), cx);
                    } else if this
                        .video_drag_target
                        .as_ref()
                        .map(|(id, _)| id.as_str())
                        == Some(vid_id_move.as_str())
                    {
                        this.update_video_drag_target(None, cx);
                    }
                },
            ))
            .on_drop(cx.listener(move |this, dragged: &DraggedVideo, _window, cx| {
                if dragged.playlist_id != pid_drop {
                    return;
                }
                let side = this
                    .video_drag_target
                    .as_ref()
                    .and_then(|(id, s)| if id == &vid_id_drop { Some(*s) } else { None })
                    .unwrap_or(PlaylistDropSide::Before);
                this.reorder_video_relative(
                    &pid_drop,
                    &dragged.video_item_id,
                    &vid_id_drop,
                    side,
                    cx,
                );
            }))
        });

    let vid_card_grp = SharedString::from(format!("grp-vid-card-{}", video.id));
    let is_watched_dim = !is_current && is_watched;
    let vid_active_border_col = if drop_side.is_some() {
        Some(Theme::primary_indigo_border())
    } else if is_current {
        Some(Theme::primary_indigo())
    } else {
        None
    };

    slot.child(
        div()
            .id(SharedString::from(format!("vid-card-{}", video.id)))
            .group(vid_card_grp.clone())
            .relative()
            .size_full()
            .rounded(px(15.0))
            .bg(if is_current {
                Theme::bg_surface_active()
            } else {
                Theme::bg_surface()
            })
            .border_1()
            .border_color(vid_active_border_col.unwrap_or_else(Theme::border_subtle))
            .when(is_watched_dim, |d| d.opacity(0.62))
            .hover(move |s| {
                let s = s.border_color(Theme::primary_indigo_border());
                if is_watched_dim {
                    s.opacity(0.92)
                } else {
                    s
                }
            })
            .when(can_drag, |el| {
                el.drag_over::<DraggedVideo>(move |style, dragged, _window, _cx| {
                    if dragged.video_item_id == vid_id_drag_check {
                        style.opacity(0.38)
                    } else {
                        style
                    }
                })
            })
            .overflow_hidden()
            .flex()
            .flex_col()
        // 16:9 Thumbnail Area (rounded top corners, clickable to play)
        .child(
            div()
                .id(SharedString::from(format!("vid-card-thumb-{}", video.id)))
                .relative()
                .w_full()
                .h(px(158.0))
                .rounded_t(px(14.0))
                .bg(Theme::bg_stage())
                .cursor_pointer()
                .overflow_hidden()
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.start_playback(&pid_play_thumb, original_idx, window, cx);
                }))
                .child(if let Some(path) = thumb_path {
                    img(path)
                        .image_cache(thumb_cache)
                        .size_full()
                        .rounded_t(px(14.0))
                        .object_fit(ObjectFit::Cover)
                        .into_any_element()
                } else {
                    div()
                        .size_full()
                        .rounded_t(px(14.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon("icons/play.svg", 24.0, Theme::text_muted()))
                        .into_any_element()
                })
                // Top-left Index / Playing Badge
                .child(
                    div()
                        .absolute()
                        .top(px(8.0))
                        .left(px(8.0))
                        .px(px(7.0))
                        .py(px(3.0))
                        .rounded(px(7.0))
                        .bg(if is_current {
                            Theme::primary_indigo()
                        } else {
                            gpui::rgba(0x050508d8).into()
                        })
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .text_size(px(10.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(gpui::white())
                        .when(is_current, |d| {
                            d.child(icon("icons/play.svg", 10.0, gpui::white().into()))
                        })
                        .child(if is_current {
                            format!(
                                "#{:02} {}",
                                original_idx + 1,
                                tr(lang, "Aktiv", "Playing")
                            )
                        } else {
                            format!("#{:02}", original_idx + 1)
                        }),
                )
                // Top-right Clickable Watched Checkmark Toggle (hidden for Live Streams)
                .when(!is_live, |d| {
                    d.child(
                        div()
                            .id(SharedString::from(format!("vid-watch-{}", video.id)))
                            .absolute()
                            .top(px(8.0))
                            .right(px(8.0))
                            .size(px(24.0))
                            .rounded(px(999.0))
                            .cursor_pointer()
                            .bg(if is_watched {
                                Theme::watched()
                            } else {
                                gpui::rgba(0x050508cc).into()
                            })
                            .border_1()
                            .border_color(if is_watched {
                                Theme::watched()
                            } else {
                                Theme::border_strong()
                            })
                            .hover(|s| s.border_color(Theme::watched()))
                            .flex()
                            .items_center()
                            .justify_center()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.toggle_video_watched(&pid_watch, &vid_id_watch, cx);
                            }))
                            .child(icon(
                                if is_watched {
                                    "icons/check.svg"
                                } else {
                                    "icons/circle.svg"
                                },
                                13.0,
                                if is_watched {
                                    gpui::white().into()
                                } else {
                                    Theme::text_secondary()
                                },
                            )),
                    )
                })
                // Bottom-right LIVE Pill or Duration Pill
                .when(is_live, |d| {
                    d.child(
                        div()
                            .absolute()
                            .bottom(px(8.0))
                            .right(px(8.0))
                            .px(px(7.0))
                            .py(px(2.0))
                            .rounded(px(999.0))
                            .bg(Theme::yt_red())
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .text_color(gpui::white())
                            .text_size(px(10.0))
                            .font_weight(FontWeight::BOLD)
                            .child(
                                div()
                                    .size(px(5.0))
                                    .rounded(px(999.0))
                                    .bg(gpui::white()),
                            )
                            .child("LIVE"),
                    )
                })
                .when(!is_live && !video.duration.is_empty(), |d| {
                    d.child(
                        div()
                            .absolute()
                            .bottom(px(8.0))
                            .right(px(8.0))
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded(px(5.0))
                            .bg(gpui::rgba(0x000000d8))
                            .text_color(gpui::white())
                            .text_size(px(11.0))
                            .font_weight(FontWeight::MEDIUM)
                            .child(video.duration.clone()),
                    )
                })
                // Bottom edge resume progress bar
                .when_some(resume_ratio, |d, prog| {
                    d.child(
                        div()
                            .absolute()
                            .bottom_0()
                            .left_0()
                            .right_0()
                            .h(px(4.0))
                            .bg(gpui::rgba(0x00000099))
                            .child(
                                div()
                                    .h_full()
                                    .w(gpui::relative(prog))
                                    .bg(Theme::accent()),
                            ),
                    )
                }),
        )
        // Compact Card Body (Title + Single Channel/Actions Row — no extra footer section)
        .child(
            div()
                .px(px(12.0))
                .pt(px(10.0))
                .pb(px(11.0))
                .flex()
                .flex_col()
                .gap(px(6.0))
                // Clickable Title
                .child(
                    div()
                        .id(SharedString::from(format!("vid-card-title-{}", video.id)))
                        .cursor_pointer()
                        .h(px(36.0))
                        .overflow_hidden()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .line_height(px(18.0))
                        .text_color(if is_current {
                            Theme::primary_indigo_hover()
                        } else if is_watched {
                            Theme::text_secondary()
                        } else {
                            Theme::text_primary()
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.start_playback(&pid_play_title, original_idx, window, cx);
                        }))
                        .child(video.title.clone()),
                )
                // Channel + Resume Pill + Inline Reorder & Delete X
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(6.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .min_w_0()
                                        .text_size(px(11.0))
                                        .text_color(Theme::text_muted())
                                        .truncate()
                                        .child(video.channel.clone()),
                                )
                                .when(resume_secs >= 2.0, |d| {
                                    d.child(
                                        div()
                                            .px(px(6.0))
                                            .py(px(1.0))
                                            .rounded(px(999.0))
                                            .bg(Theme::primary_indigo_soft())
                                            .text_size(px(10.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Theme::primary_indigo_hover())
                                            .whitespace_nowrap()
                                            .child(format!(
                                                "{} {}",
                                                tr(lang, "ab", "at"),
                                                format_duration(resume_secs as u64)
                                            )),
                                    )
                                }),
                        )
                        .child({
                            let grp = SharedString::from(format!("grp-vid-del-{}", video.id));
                            div()
                                .id(SharedString::from(format!("vid-del-{}", video.id)))
                                .group(grp.clone())
                                .size(px(22.0))
                                .rounded(px(6.0))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .hover(|s| s.bg(Theme::danger()))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.remove_video(&pid_del, &vid_id_del, cx);
                                }))
                                .child(
                                    icon("icons/x.svg", 13.0, Theme::text_muted())
                                        .group_hover(grp, |s| s.text_color(gpui::white())),
                                )
                        }),
                ),
        )
        // Zero-shift 2px inner ring combining with the 1px outer border into a crisp 3px border
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(px(14.0))
                .border_2()
                .border_color(vid_active_border_col.unwrap_or_else(gpui::transparent_black))
                .group_hover(vid_card_grp, |s| {
                    s.border_color(Theme::primary_indigo_border())
                }),
        ),
    )
    // Clean vertical insertion bar BEFORE this video card (matches sidebar & playlist drag indicator)
    .when(drop_side == Some(PlaylistDropSide::Before), |d| {
        d.child(
            div()
                .absolute()
                .left(px(-9.5))
                .top(px(6.0))
                .bottom(px(6.0))
                .w(px(3.0))
                .rounded(px(999.0))
                .bg(Theme::primary_indigo_hover()),
        )
    })
    // Clean vertical insertion bar AFTER this video card (matches sidebar & playlist drag indicator)
    .when(drop_side == Some(PlaylistDropSide::After), |d| {
        d.child(
            div()
                .absolute()
                .right(px(-9.5))
                .top(px(6.0))
                .bottom(px(6.0))
                .w(px(3.0))
                .rounded(px(999.0))
                .bg(Theme::primary_indigo_hover()),
        )
    })
}

fn render_empty_welcome(lang: AppLanguage, cx: &mut Context<AppView>) -> impl IntoElement {
    div()
        .relative()
        .flex_1()
        .h_full()
        .bg(Theme::bg_app())
        .overflow_hidden()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .p(px(40.0))
        // Subtle studio gradient backdrop matching the app theme
        .child(
            div()
                .absolute()
                .inset_0()
                .bg(gpui::linear_gradient(
                    180.0,
                    gpui::linear_color_stop(gpui::rgba(0x161728ff), 0.0),
                    gpui::linear_color_stop(gpui::rgba(0x09090dff), 1.0),
                )),
        )
        .child(
            div()
                .relative()
                .max_w(px(540.0))
                .p(px(38.0))
                .rounded(px(22.0))
                .bg(gpui::rgba(0x14151ee8))
                .border_1()
                .border_color(Theme::border_strong())
                .shadow_lg()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(18.0))
                .child(
                    img(APP_ICON_ASSET)
                        .size(px(74.0))
                        .rounded(px(18.0))
                        .object_fit(ObjectFit::Cover),
                )
                .child(
                    div()
                        .text_2xl()
                        .font_weight(FontWeight::BOLD)
                        .text_color(Theme::text_primary())
                        .text_center()
                        .child(tr(
                            lang,
                            "Willkommen bei Val's YouTube Player",
                            "Welcome to Val's YouTube Player",
                        )),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(Theme::text_secondary())
                        .text_center()
                        .child(tr(
                            lang,
                            "Erstelle eigene Playlisten, importiere komplette YouTube-Playlisten per Link und behalte immer im Blick, welche Videos du schon geschaut hast.",
                            "Create custom playlists, import full YouTube playlists by link, and always keep track of which videos you've already watched.",
                        )),
                )
                // Matching Equal-Width CTA Buttons: 1. YT Playlist (red) | 2. Eigene Playlist (indigo)
                .child(
                    div()
                        .pt(px(8.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(12.0))
                        .child(
                            div()
                                .id("welcome-import")
                                .w(px(172.0))
                                .py(px(11.0))
                                .rounded(px(11.0))
                                .bg(Theme::yt_red())
                                .hover(|s| s.bg(Theme::yt_red_hover()))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .gap(px(7.0))
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(gpui::white())
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_import_youtube_modal(window, cx);
                                }))
                                .child(icon("icons/download.svg", 15.0, gpui::white().into()))
                                .child("YT Playlist"),
                        )
                        .child(
                            div()
                                .id("welcome-create")
                                .w(px(172.0))
                                .py(px(11.0))
                                .rounded(px(11.0))
                                .bg(Theme::primary_indigo())
                                .hover(|s| s.bg(Theme::primary_indigo_hover()))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .gap(px(7.0))
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(gpui::white())
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_create_playlist_modal(window, cx);
                                }))
                                .child(icon("icons/plus.svg", 15.0, gpui::white().into()))
                                .child(tr(lang, "Eigene Playlist", "Custom Playlist")),
                        ),
                ),
        )
}

fn render_sort_pill(
    id: &'static str,
    label: &'static str,
    active: bool,
    mode: PlaylistSortMode,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    div()
        .id(id)
        .px(px(11.0))
        .py(px(5.0))
        .rounded(px(999.0))
        .cursor_pointer()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .bg(if active {
            Theme::primary_indigo_soft()
        } else {
            Theme::bg_surface_elevated()
        })
        .border_1()
        .border_color(if active {
            Theme::primary_indigo_border()
        } else {
            Theme::border_subtle()
        })
        .text_color(if active {
            Theme::primary_indigo_hover()
        } else {
            Theme::text_secondary()
        })
        .hover(|s| s.bg(Theme::bg_surface_hover()))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.set_playlist_sort_mode(mode, cx);
        }))
        .child(label)
}

fn render_source_filter_pill(
    id: &'static str,
    label: &'static str,
    active: bool,
    target: PlaylistSourceFilter,
    is_yt_accent: bool,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    div()
        .id(id)
        .px(px(11.0))
        .py(px(5.0))
        .rounded(px(999.0))
        .cursor_pointer()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .bg(if active {
            if is_yt_accent {
                Theme::accent_soft()
            } else {
                Theme::primary_indigo_soft()
            }
        } else {
            Theme::bg_surface_elevated()
        })
        .border_1()
        .border_color(if active {
            if is_yt_accent {
                Theme::border_accent()
            } else {
                Theme::primary_indigo_border()
            }
        } else {
            Theme::border_subtle()
        })
        .text_color(if active {
            if is_yt_accent {
                Theme::accent()
            } else {
                Theme::primary_indigo_hover()
            }
        } else {
            Theme::text_secondary()
        })
        .hover(|s| s.bg(Theme::bg_surface_hover()))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.playlist_source_filter = target;
            this.playlists_scroll_handle
                .set_offset(gpui::point(px(0.0), px(0.0)));
            cx.notify();
        }))
        .child(label)
}

fn render_filter_pill(
    id: &'static str,
    label: String,
    active: bool,
    target: VideoFilter,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    div()
        .id(id)
        .px(px(11.0))
        .py(px(6.0))
        .rounded(px(999.0))
        .cursor_pointer()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .bg(if active {
            Theme::primary_indigo_soft()
        } else {
            Theme::bg_surface_elevated()
        })
        .border_1()
        .border_color(if active {
            Theme::primary_indigo_border()
        } else {
            Theme::border_subtle()
        })
        .text_color(if active {
            Theme::primary_indigo_hover()
        } else {
            Theme::text_secondary()
        })
        .hover(|s| s.bg(Theme::bg_surface_hover()))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.video_filter = target;
            this.detail_scroll_handle
                .0
                .borrow()
                .base_handle
                .set_offset(gpui::point(px(0.0), px(0.0)));
            cx.notify();
        }))
        .child(label)
}

/// Sleek interactive vertical scrollbar overlay with click-to-jump and smooth thumb dragging.
/// Automatically appears only when content overflows vertically and stays synced with GPUI layout.
fn render_vertical_scrollbar(
    app: &AppView,
    target: ScrollbarTarget,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    let metrics = app.scrollbar_metrics(target);
    let rendered_max_scroll = metrics.map(|m| m.3).unwrap_or(0.0);
    let rendered_track_h = metrics.map(|m| m.2).unwrap_or(0.0);
    let is_dragging = app.scrollbar_drag.map(|d| d.target) == Some(target);
    let is_hovered = app.scrollbar_hovered == Some(target);
    let active = is_dragging || is_hovered;

    let (id, bounds_cell, pl_handle, detail_handle) = match target {
        ScrollbarTarget::Playlists => (
            "scrollbar-playlists",
            app.playlists_scrollbar_bounds.clone(),
            Some(app.playlists_scroll_handle.clone()),
            None,
        ),
        ScrollbarTarget::Detail => (
            "scrollbar-detail",
            app.detail_scrollbar_bounds.clone(),
            None,
            Some(app.detail_scroll_handle.clone()),
        ),
    };

    let mut track = div()
        .id(id)
        .absolute()
        .top(px(6.0))
        .bottom(px(6.0))
        .right(px(4.0))
        .w(px(14.0))
        .child(
            canvas(
                move |bounds, window, _cx| {
                    bounds_cell.set(Some(bounds));
                    let actual_max_scroll = if let Some(h) = pl_handle.as_ref() {
                        f32::from(h.max_offset().y).max(0.0)
                    } else if let Some(h) = detail_handle.as_ref() {
                        f32::from(h.0.borrow().base_handle.max_offset().y).max(0.0)
                    } else {
                        0.0
                    };
                    let actual_h = f32::from(bounds.size.height);
                    if (actual_max_scroll - rendered_max_scroll).abs() > 1.5
                        || (actual_max_scroll > 1.0 && (actual_h - rendered_track_h).abs() > 1.5)
                    {
                        window.request_animation_frame();
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0(),
        );

    if let Some((thumb_top, thumb_h, _, _)) = metrics {
        let thumb_w = if active { 8.0 } else { 6.0 };
        let thumb_right = if active { 2.0 } else { 3.0 };
        let thumb_color = if is_dragging {
            Theme::primary_indigo_hover()
        } else if is_hovered {
            Theme::primary_indigo()
        } else {
            gpui::rgba(0x7c829e88).into()
        };

        track = track
            .cursor_pointer()
            .on_hover(cx.listener(move |this, hovered, _, cx| {
                let next = if *hovered {
                    Some(target)
                } else if this.scrollbar_hovered == Some(target) {
                    None
                } else {
                    this.scrollbar_hovered
                };
                if this.scrollbar_hovered != next {
                    this.scrollbar_hovered = next;
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, evt: &MouseDownEvent, _window, cx| {
                    cx.stop_propagation();
                    this.begin_scrollbar_drag(target, evt.position.y, cx);
                }),
            )
            // Subtle pill rail visible on hover / active drag
            .when(active, |d| {
                d.child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .right(px(2.0))
                        .w(px(8.0))
                        .rounded(px(999.0))
                        .bg(gpui::rgba(0xffffff0f)),
                )
            })
            // Draggable scrollbar thumb
            .child(
                div()
                    .absolute()
                    .top(px(thumb_top))
                    .right(px(thumb_right))
                    .w(px(thumb_w))
                    .h(px(thumb_h))
                    .rounded(px(999.0))
                    .bg(thumb_color),
            );
    }

    track
}
