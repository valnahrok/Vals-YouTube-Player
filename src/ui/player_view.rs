use crate::assets::icon;
use crate::i18n::tr;
use crate::models::{AppLanguage, Playlist, channel_avatar_cache_key, format_duration};
use crate::storage::cached_thumbnail_if_exists;
use crate::theme::Theme;
use crate::ui::{AppTooltipTarget, AppView};
use gpui::{
    Bounds, Context, FontWeight, Hsla, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, ObjectFit, ParentElement, PathBuilder, Pixels, ScrollEvent,
    SharedString, StatefulInteractiveElement, Styled, Window, canvas, div, img, point, prelude::*,
    px,
};

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn lerp_f32(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn lerp_pt(a: (f32, f32), b: (f32, f32), t: f32) -> (f32, f32) {
    (lerp_f32(a.0, b.0, t), lerp_f32(a.1, b.1, t))
}

fn pt_dist(a: (f32, f32), b: (f32, f32)) -> f32 {
    ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt()
}

fn pt_step_toward(from: (f32, f32), toward: (f32, f32), dist: f32) -> (f32, f32) {
    let len = pt_dist(from, toward);
    if len <= 1e-4 || dist <= 0.0 {
        return from;
    }
    let ratio = (dist / len).min(0.49);
    (
        from.0 + (toward.0 - from.0) * ratio,
        from.1 + (toward.1 - from.1) * ratio,
    )
}

/// Paints a mathematically centered, smooth-rounded two-half Play (t=0) <-> Pause (t=1) morph.
fn paint_play_pause_morph(bounds: Bounds<Pixels>, window: &mut Window, t: f32, color: Hsla) {
    let t = t.clamp(0.0, 1.0);
    let ox = f32::from(bounds.origin.x);
    let oy = f32::from(bounds.origin.y);
    let scale = f32::from(bounds.size.width).min(f32::from(bounds.size.height)) / 24.0;
    if scale <= 0.01 {
        return;
    }
    let to_px = |p: (f32, f32)| point(px(ox + p.0 * scale), px(oy + p.1 * scale));

    // Optically centered Play triangle split down x=13.3 (tiny +0.35 overlap on left half prevents seam)
    let l_play = [(6.7, 4.2), (13.65, 8.307), (13.65, 15.693), (6.7, 19.8)];
    let l_pause = [(5.4, 4.2), (10.0, 4.2), (10.0, 19.8), (5.4, 19.8)];

    let r_play = [(13.3, 8.1), (19.9, 12.0), (19.9, 12.0), (13.3, 15.9)];
    let r_pause = [(14.0, 4.2), (18.6, 4.2), (18.6, 19.8), (14.0, 19.8)];

    let l_pts = [
        lerp_pt(l_play[0], l_pause[0], t),
        lerp_pt(l_play[1], l_pause[1], t),
        lerp_pt(l_play[2], l_pause[2], t),
        lerp_pt(l_play[3], l_pause[3], t),
    ];
    let r_pts = [
        lerp_pt(r_play[0], r_pause[0], t),
        lerp_pt(r_play[1], r_pause[1], t),
        lerp_pt(r_play[2], r_pause[2], t),
        lerp_pt(r_play[3], r_pause[3], t),
    ];

    let r_outer = 1.4;
    let r_seam = 1.4 * smoothstep(0.15, 0.75, t);

    // Left half (4 non-degenerate edges across entire morph)
    {
        let radii = [r_outer, r_seam, r_seam, r_outer];
        let mut pb = PathBuilder::fill();
        for i in 0..4 {
            let prev = l_pts[(i + 3) % 4];
            let curr = l_pts[i];
            let next = l_pts[(i + 1) % 4];
            let r = radii[i];
            let p_in = pt_step_toward(curr, prev, r);
            let p_out = pt_step_toward(curr, next, r);
            if i == 0 {
                pb.move_to(to_px(p_in));
            } else {
                pb.line_to(to_px(p_in));
            }
            if r > 0.01 {
                pb.curve_to(to_px(p_out), to_px(curr));
            } else {
                pb.line_to(to_px(curr));
            }
        }
        pb.close();
        if let Ok(path) = pb.build() {
            window.paint_path(path, color);
        }
    }

    // Right half (tip smoothly unfolds from single rounded vertex at t=0 into two rounded corners)
    {
        let [p0, p1, p2, p3] = r_pts;
        let q0_in = pt_step_toward(p0, p3, r_seam);
        let q0_out = pt_step_toward(p0, p1, r_seam);
        let q1_in = pt_step_toward(p1, p0, r_outer);
        let q2_out = pt_step_toward(p2, p3, r_outer);
        let d12 = pt_dist(p1, p2);
        let s = (d12 / (2.0 * r_outer)).clamp(0.0, 1.0);
        let m_tip = (
            0.25 * (q1_in.0 + p1.0 + p2.0 + q2_out.0),
            0.25 * (q1_in.1 + p1.1 + p2.1 + q2_out.1),
        );
        let q1_out_full = if d12 > 1e-4 {
            pt_step_toward(p1, p2, r_outer)
        } else {
            m_tip
        };
        let q2_in_full = if d12 > 1e-4 {
            pt_step_toward(p2, p1, r_outer)
        } else {
            m_tip
        };
        let q1_out = lerp_pt(m_tip, q1_out_full, s);
        let q2_in = lerp_pt(m_tip, q2_in_full, s);
        let ctrl1 = lerp_pt(((q1_in.0 + p1.0) * 0.5, (q1_in.1 + p1.1) * 0.5), p1, s);
        let ctrl2 = lerp_pt(((p2.0 + q2_out.0) * 0.5, (p2.1 + q2_out.1) * 0.5), p2, s);
        let q3_in = pt_step_toward(p3, p2, r_seam);
        let q3_out = pt_step_toward(p3, p0, r_seam);

        let mut pb = PathBuilder::fill();
        pb.move_to(to_px(q0_in));
        if r_seam > 0.01 {
            pb.curve_to(to_px(q0_out), to_px(p0));
        }
        pb.line_to(to_px(q1_in));
        pb.curve_to(to_px(q1_out), to_px(ctrl1));
        if pt_dist(q1_out, q2_in) > 0.01 {
            pb.line_to(to_px(q2_in));
        }
        pb.curve_to(to_px(q2_out), to_px(ctrl2));
        pb.line_to(to_px(q3_in));
        if r_seam > 0.01 {
            pb.curve_to(to_px(q3_out), to_px(p3));
        }
        pb.close();
        if let Ok(path) = pb.build() {
            window.paint_path(path, color);
        }
    }
}

fn render_anchored_tooltip_box(title: &'static str, subtitle: &'static str) -> impl IntoElement {
    div()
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
        .child(
            div()
                .text_size(px(11.0))
                .text_color(Theme::text_secondary())
                .whitespace_nowrap()
                .child(subtitle),
        )
}

fn format_quality_label(code: &str) -> &'static str {
    match code {
        "highres" => "4K+",
        "hd2160" => "4K",
        "hd1440" => "1440p",
        "hd1080" => "1080p",
        "hd720" => "720p",
        "large" => "480p",
        "medium" => "360p",
        "small" => "240p",
        "tiny" => "144p",
        _ => "Auto",
    }
}

fn is_hd_quality(code: &str) -> bool {
    matches!(code, "highres" | "hd2160" | "hd1440" | "hd1080" | "hd720")
}

pub fn render_player_view(app: &AppView, cx: &mut Context<AppView>) -> impl IntoElement {
    let lang = app.lang();
    let Some(pb) = app.playback.as_ref() else {
        return render_no_video_selected(lang, cx).into_any_element();
    };

    let Some(playlist) = app
        .library
        .playlists
        .iter()
        .find(|p| p.id == pb.playlist_id)
    else {
        return render_no_video_selected(lang, cx).into_any_element();
    };

    let pl_stats = playlist.stats();
    let total = pl_stats.total;
    if total == 0 {
        return render_no_video_selected(lang, cx).into_any_element();
    }

    let current_idx = pb.video_index.min(total - 1);
    let current_video = &playlist.videos[current_idx];
    let current_is_live = current_video.is_live_stream();
    let is_live_only_pl = pl_stats.is_live_only;
    let watched_count = pl_stats.watched;
    let has_prev = current_idx > 0 || app.library.loop_playlist;
    let has_next = current_idx + 1 < total || app.library.loop_playlist;
    let drawer_open = app.drawer_open;
    let app_fullscreen = app.app_fullscreen;
    let play_pause_morph_t = app.play_pause_morph_t();
    let show_webview = app.active_modal.is_none();

    let player_handle = app.embedded_player.clone();
    let volume_bounds_cell = app.volume_slider_bounds.clone();
    let seek_bounds_cell = app.seek_bar_bounds.clone();
    let stage_bounds_cell = app.stage_bounds.clone();
    let app_fullscreen_bounds_cell = app.app_fullscreen_btn_bounds.clone();
    let active_tooltip = app.active_tooltip;
    let seek_active = app.seek_hover_ratio.is_some() || app.seek_dragging;
    let play_ratio = if app.playback_duration > 0.5 {
        (app.playback_position / app.playback_duration).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    let current_time_label = format_duration(app.playback_position.max(0.0) as u64);
    let total_time_label = if app.playback_duration > 0.5 {
        format_duration(app.playback_duration.max(0.0) as u64)
    } else if !current_video.duration.is_empty() {
        current_video.duration.clone()
    } else {
        "0:00".to_string()
    };
    let buffered_ratio = app.playback_buffered.clamp(0.0, 1.0);
    let seek_knob_left_px = app.seek_bar_bounds.get().map(|b| {
        let w = f32::from(b.size.width).max(12.0);
        (play_ratio * w - 6.0).clamp(0.0, (w - 12.0).max(0.0))
    });
    // When drawer is open and cursor hovers the rightmost portion of the seekbar (above drawer, outside WebView2),
    // render the matching floating time preview pill directly in GPUI.
    let gpui_seek_preview_pill: Option<(f32, String)> =
        if !app_fullscreen && !current_is_live && drawer_open && app.playback_duration > 0.5 {
            if let (Some(ratio), Some(bar), Some(stage)) = (
                app.seek_hover_ratio,
                app.seek_bar_bounds.get(),
                app.stage_bounds.get(),
            ) {
                let bar_left = f32::from(bar.origin.x);
                let bar_w = f32::from(bar.size.width);
                let hover_x = bar_left + bar_w * ratio;
                let stage_right = f32::from(stage.origin.x) + f32::from(stage.size.width);
                if hover_x > stage_right {
                    let sec = (ratio as f64 * app.playback_duration).round() as u64;
                    let rel_x = (hover_x - f32::from(stage.origin.x) - 28.0)
                        .clamp(8.0, (bar_left + bar_w - f32::from(stage.origin.x) - 56.0).max(8.0));
                    Some((rel_x, format_duration(sec)))
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };
    let effective_volume = if app.library.muted {
        0
    } else {
        app.library.volume
    };
    let volume_ratio = (effective_volume as f32 / 100.0).clamp(0.0, 1.0);
    let volume_icon_path = if effective_volume == 0 {
        "icons/volume-x.svg"
    } else if effective_volume <= 50 {
        "icons/volume-1.svg"
    } else {
        "icons/volume-2.svg"
    };

    let current_quality = app.current_quality.clone();
    let current_quality_label = format_quality_label(&current_quality);
    let current_is_hd = is_hd_quality(&current_quality);
    let quality_menu_open = app.quality_menu_open;
    let quality_options = app.quality_menu_options();
    let channel_avatar_path = if !current_video.channel.trim().is_empty() {
        cached_thumbnail_if_exists(&channel_avatar_cache_key(&current_video.channel))
    } else {
        None
    };
    let channel_initial: String = current_video
        .channel
        .trim()
        .chars()
        .next()
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "?".to_string());

    div()
        .relative()
        .flex_1()
        .h_full()
        .bg(Theme::bg_app())
        .flex()
        .flex_col()
        .overflow_hidden()
        // Top Player Header Bar (65px height matching Footer, Pill Playlist button + Channel Avatar)
        .when(!app_fullscreen, |d| {
            d.child(
                div()
                    .h(px(65.0))
                .px(px(20.0))
                .bg(Theme::bg_surface())
                .border_b_1()
                .border_color(Theme::border_subtle())
                .flex()
                .items_center()
                .justify_between()
                .gap(px(14.0))
                // Left: Pill Playlist button + Circular Channel Avatar + Video title & channel
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(12.0))
                        .min_w_0()
                        .flex_1()
                        .child(
                            div()
                                .id("player-back-btn")
                                .px(px(13.0))
                                .py(px(7.0))
                                .rounded(px(999.0))
                                .bg(Theme::bg_surface_elevated())
                                .border_1()
                                .border_color(Theme::border_subtle())
                                .hover(|s| {
                                    s.bg(Theme::bg_surface_hover())
                                        .border_color(Theme::border_hover())
                                })
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .gap(px(7.0))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Theme::text_primary())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.open_playlist_detail_screen(cx);
                                }))
                                .child(icon("icons/arrow-left.svg", 14.0, Theme::text_secondary()))
                                .child("Playlist"),
                        )
                        // Circular Channel Avatar (matches embedded YouTube player header)
                        .child(
                            div()
                                .size(px(38.0))
                                .flex_shrink_0()
                                .rounded(px(999.0))
                                .bg(Theme::primary_indigo_soft())
                                .border_1()
                                .border_color(Theme::border_strong())
                                .overflow_hidden()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(if let Some(avatar_path) = channel_avatar_path {
                                    img(avatar_path)
                                        .size_full()
                                        .rounded(px(999.0))
                                        .object_fit(ObjectFit::Cover)
                                        .into_any_element()
                                } else {
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(Theme::primary_indigo_hover())
                                        .child(channel_initial)
                                        .into_any_element()
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .min_w_0()
                                .flex_1()
                                .child(
                                    div()
                                        .text_size(px(16.0))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(Theme::text_primary())
                                        .truncate()
                                        .child(current_video.title.clone()),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(Theme::text_muted())
                                        .truncate()
                                        .child(current_video.channel.clone()),
                                ),
                        ),
                )
                // Right: "Video X / Y • Z geschaut" Drawer Toggle Button in top-right corner
                .child(
                    div()
                        .id("ctrl-position-indicator-btn")
                        .px(px(13.0))
                        .py(px(7.0))
                        .rounded(px(999.0))
                        .cursor_pointer()
                        .bg(if drawer_open {
                            Theme::primary_indigo_soft()
                        } else {
                            Theme::bg_surface_elevated()
                        })
                        .border_1()
                        .border_color(if drawer_open {
                            Theme::primary_indigo_border()
                        } else {
                            Theme::border_subtle()
                        })
                        .hover(move |s| {
                            s.bg(Theme::bg_surface_hover()).border_color(if drawer_open {
                                Theme::primary_indigo_hover()
                            } else {
                                Theme::border_hover()
                            })
                        })
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.toggle_drawer(cx);
                        }))
                        .child(icon(
                            "icons/list-video.svg",
                            14.0,
                            if drawer_open {
                                Theme::primary_indigo_hover()
                            } else {
                                Theme::text_secondary()
                            },
                        ))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .text_color(Theme::text_primary())
                                .child(format!("Video {} / {}", current_idx + 1, total)),
                        )
                        .child(if is_live_only_pl {
                            div()
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .text_color(Theme::accent())
                                .child("• LIVE")
                                .into_any_element()
                        } else {
                            div()
                                .text_xs()
                                .text_color(Theme::text_muted())
                                .child(format!(
                                    "• {} {}",
                                    watched_count,
                                    tr(lang, "geschaut", "watched")
                                ))
                                .into_any_element()
                        })
                        .child(icon(
                            if drawer_open {
                                "icons/chevron-right.svg"
                            } else {
                                "icons/chevron-left.svg"
                            },
                            14.0,
                            if drawer_open {
                                Theme::primary_indigo_hover()
                            } else {
                                Theme::text_secondary()
                            },
                        )),
                ),
            )
        })
        // Main Video Stage + Collapsible Playlist Drawer
        .child(
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .flex()
                .overflow_hidden()
                // Video Stage (Embedded WebView2 synced cleanly to this exact rect)
                .child(
                    div()
                        .flex_1()
                        .h_full()
                        .bg(Theme::bg_stage())
                        .relative()
                        .child(
                            canvas(
                                move |bounds, window, _cx| {
                                    stage_bounds_cell.set(Some(bounds));
                                    let scale = window.scale_factor();
                                    if let Some(player) = player_handle.as_ref() {
                                        player.sync_layout(bounds, scale, show_webview);
                                    }
                                },
                                |_, _, _, _| {},
                            )
                            .size_full(),
                        )
                        .when_some(app.webview_init_error.clone(), |d, err| {
                            d.child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .justify_center()
                                    .gap(px(10.0))
                                    .p(px(24.0))
                                    .child(
                                        div()
                                            .text_base()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(Theme::danger())
                                            .child(tr(
                                                lang,
                                                "WebView2 konnte nicht gestartet werden",
                                                "Failed to start WebView2",
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(Theme::text_secondary())
                                            .child(err),
                                    ),
                            )
                        }),
                )
                // Ausklappbares Playlist-Menü (Collapsible Side Drawer)
                .when(drawer_open && !app_fullscreen, |d| {
                    d.child(render_playlist_drawer(app, &playlist, cx))
                }),
        )
        // Interactive GPUI Seekbar Row (or clean LIVE status rail for Live Streams) right above the 65px Footer
        .when(!app_fullscreen, |d| {
            d.child(if current_is_live {
                div()
                    .w_full()
                    .h(px(28.0))
                    .px(px(20.0))
                    .py(px(3.0))
                    .flex_shrink_0()
                    .bg(Theme::bg_surface())
                    .border_t_1()
                    .border_color(Theme::border_subtle())
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(
                        div()
                            .px(px(8.0))
                            .py(px(3.0))
                            .rounded(px(999.0))
                            .bg(Theme::accent_soft())
                            .border_1()
                            .border_color(Theme::border_accent())
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .child(
                                div()
                                    .size(px(6.0))
                                    .rounded(px(999.0))
                                    .bg(Theme::yt_red()),
                            )
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .line_height(px(10.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(Theme::accent())
                                    .child("LIVE"),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .h(px(4.0))
                            .rounded(px(999.0))
                            .bg(Theme::yt_red()),
                    )
                    .into_any_element()
            } else {
                div()
                    .w_full()
                    .h(px(28.0))
                    .px(px(20.0))
                    .py(px(3.0))
                    .flex_shrink_0()
                    .bg(Theme::bg_surface())
                    .border_t_1()
                    .border_color(Theme::border_subtle())
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    // Current playback time on the left of the seekbar
                    .child(
                        div()
                            .font_family("Consolas")
                            .text_size(px(12.0))
                            .line_height(px(12.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(Theme::text_secondary())
                            .whitespace_nowrap()
                            .child(current_time_label),
                    )
                    // Interactive Scrub Track
                    .child(
                        div()
                            .id("player-seekbar")
                            .relative()
                            .flex_1()
                            .h(px(16.0))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, evt: &MouseDownEvent, _window, cx| {
                                    if this.playback_duration > 0.5 {
                                        this.seek_dragging = true;
                                        this.seek_from_mouse_x(evt.position.x, cx);
                                    }
                                }),
                            )
                            .on_mouse_move(cx.listener(|this, evt: &MouseMoveEvent, _window, cx| {
                                if !this.seek_dragging {
                                    this.update_seek_hover(evt.position.x, cx);
                                }
                            }))
                            .on_hover(cx.listener(|this, hovered: &bool, _window, cx| {
                                if !*hovered && !this.seek_dragging {
                                    this.clear_seek_hover(cx);
                                }
                            }))
                            .child(
                                canvas(
                                    move |bounds, _window, _cx| {
                                        seek_bounds_cell.set(Some(bounds));
                                    },
                                    |_, _, _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            )
                            .child(
                                div()
                                    .relative()
                                    .w_full()
                                    .h(if seek_active { px(6.0) } else { px(4.0) })
                                    .rounded(px(999.0))
                                    .bg(Theme::border_strong())
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .absolute()
                                            .top_0()
                                            .bottom_0()
                                            .left_0()
                                            .w(gpui::relative(buffered_ratio))
                                            .rounded(px(999.0))
                                            .bg(gpui::rgba(0xffffff28)),
                                    )
                                    .child(
                                        div()
                                            .absolute()
                                            .top_0()
                                            .bottom_0()
                                            .left_0()
                                            .w(gpui::relative(play_ratio))
                                            .rounded(px(999.0))
                                            .bg(Theme::primary_indigo()),
                                    ),
                            )
                            .when(seek_active && app.playback_duration > 0.5, |bar| {
                                bar.when_some(seek_knob_left_px, |bar, left_px| {
                                    bar.child(
                                        div()
                                            .absolute()
                                            .top(px(2.0))
                                            .left(px(left_px))
                                            .size(px(12.0))
                                            .rounded(px(999.0))
                                            .bg(gpui::white())
                                            .border_2()
                                            .border_color(Theme::primary_indigo()),
                                    )
                                })
                            }),
                    )
                    // Total duration on the right of the seekbar
                    .child(
                        div()
                            .font_family("Consolas")
                            .text_size(px(12.0))
                            .line_height(px(12.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(Theme::text_muted())
                            .whitespace_nowrap()
                            .child(total_time_label),
                    )
                    .into_any_element()
            })
        })
        // Bottom Haupt-Player Control Bar (65px height matching Header)
        .when(!app_fullscreen, |d| {
            d.child(
                div()
                    .h(px(65.0))
                    .px(px(20.0))
                    .bg(Theme::bg_surface())
                    .flex()
                .items_center()
                .justify_between()
                .gap(px(14.0))
                // Left: Volume Slider (Video running time is displayed centered in Custom Titlebar)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .justify_start()
                        // Volume Control (Mute Toggle + Interactive Slider + % label)
                        .child(
                            div()
                                .id("ctrl-volume-group")
                                .px(px(10.0))
                                .py(px(6.0))
                                .rounded(px(10.0))
                                .bg(Theme::bg_surface_elevated())
                                .border_1()
                                .border_color(Theme::border_subtle())
                                .hover(|s| s.border_color(Theme::border_hover()))
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .on_scroll(cx.listener(
                                    |this, evt: &ScrollEvent, _window, cx| {
                                        let dy = match evt.delta {
                                            gpui::ScrollDelta::Lines(p) => p.y,
                                            gpui::ScrollDelta::Pixels(p) => f32::from(p.y) / 20.0,
                                        };
                                        if dy > 0.0 {
                                            this.adjust_volume(2, cx);
                                        } else if dy < 0.0 {
                                            this.adjust_volume(-2, cx);
                                        }
                                    },
                                ))
                                // Mute / Unmute Button
                                .child(
                                    div()
                                        .id("ctrl-volume-mute")
                                        .size(px(22.0))
                                        .rounded(px(6.0))
                                        .hover(|s| s.bg(Theme::bg_surface_hover()))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.toggle_mute(cx);
                                        }))
                                        .child(icon(
                                            volume_icon_path,
                                            15.0,
                                            if effective_volume == 0 {
                                                Theme::text_muted()
                                            } else {
                                                Theme::text_primary()
                                            },
                                        )),
                                )
                                // Interactive Slider Track (Click & Drag)
                                .child(
                                    div()
                                        .id("ctrl-volume-slider")
                                        .relative()
                                        .w(px(84.0))
                                        .h(px(20.0))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(
                                                |this, evt: &MouseDownEvent, _window, cx| {
                                                    this.volume_dragging = true;
                                                    this.set_volume_from_mouse_x(
                                                        evt.position.x,
                                                        false,
                                                        cx,
                                                    );
                                                },
                                            ),
                                        )
                                        .child(
                                            canvas(
                                                move |bounds, _window, _cx| {
                                                    volume_bounds_cell.set(Some(bounds));
                                                },
                                                |_, _, _, _| {},
                                            )
                                            .absolute()
                                            .inset_0(),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .h(px(5.0))
                                                .rounded(px(999.0))
                                                .bg(Theme::border_strong())
                                                .overflow_hidden()
                                                .child(
                                                    div()
                                                        .h_full()
                                                        .w(gpui::relative(volume_ratio))
                                                        .rounded(px(999.0))
                                                        .bg(Theme::primary_indigo()),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .absolute()
                                                .top(px(4.0))
                                                .left(px((volume_ratio * 72.0).clamp(0.0, 72.0)))
                                                .size(px(12.0))
                                                .rounded(px(999.0))
                                                .bg(gpui::white())
                                                .border_2()
                                                .border_color(Theme::primary_indigo()),
                                        ),
                                )
                                .child(
                                    div()
                                        .w(px(34.0))
                                        .h(px(22.0))
                                        .pb(px(1.0))
                                        .flex()
                                        .items_center()
                                        .justify_end()
                                        .text_size(px(11.0))
                                        .line_height(px(11.0))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(Theme::text_secondary())
                                        .child(format!("{}%", effective_volume)),
                                ),
                        ),
                )
                // Center: Borderless Transport Controls ONLY (mathematically centered, zero jitter)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(12.0))
                        .child(
                            div()
                                .id("ctrl-prev-video")
                                .size(px(36.0))
                                .rounded(px(10.0))
                                .bg(Theme::bg_surface_elevated())
                                .border_1()
                                .border_color(Theme::border_subtle())
                                .flex()
                                .items_center()
                                .justify_center()
                                .when(has_prev, |el| {
                                    el.cursor_pointer()
                                        .hover(|s| {
                                            s.bg(Theme::bg_surface_hover())
                                                .border_color(Theme::border_hover())
                                        })
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.play_previous_video(window, cx);
                                        }))
                                })
                                .child(icon(
                                    "icons/skip-back.svg",
                                    18.0,
                                    if has_prev {
                                        Theme::text_primary()
                                    } else {
                                        Theme::text_muted()
                                    },
                                )),
                        )
                        .child(
                            div()
                                .id("ctrl-play-pause")
                                .size(px(42.0))
                                .rounded(px(999.0))
                                .bg(Theme::primary_indigo())
                                .hover(|s| s.bg(Theme::primary_indigo_hover()))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.toggle_play_pause(cx);
                                }))
                                .child(
                                    canvas(
                                        |_, _, _| {},
                                        move |bounds, _, window, _| {
                                            paint_play_pause_morph(
                                                bounds,
                                                window,
                                                play_pause_morph_t,
                                                gpui::white().into(),
                                            );
                                        },
                                    )
                                    .size(px(18.0)),
                                ),
                        )
                        .child(
                            div()
                                .id("ctrl-next-video")
                                .size(px(36.0))
                                .rounded(px(10.0))
                                .bg(Theme::bg_surface_elevated())
                                .border_1()
                                .border_color(Theme::border_subtle())
                                .flex()
                                .items_center()
                                .justify_center()
                                .when(has_next, |el| {
                                    el.cursor_pointer()
                                        .hover(|s| {
                                            s.bg(Theme::bg_surface_hover())
                                                .border_color(Theme::border_hover())
                                        })
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.play_next_video(window, cx);
                                        }))
                                })
                                .child(icon(
                                    "icons/skip-forward.svg",
                                    18.0,
                                    if has_next {
                                        Theme::text_primary()
                                    } else {
                                        Theme::text_muted()
                                    },
                                )),
                        ),
                )
                // Right: App-Fullscreen + Dynamic Video Quality Button (opens upward!)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(8.0))
                        // App-Fullscreen Toggle Button (directly left of Quality dropdown)
                        .child(
                            div()
                                .id("ctrl-app-fullscreen-btn")
                                .relative()
                                .size(px(34.0))
                                .rounded(px(10.0))
                                .bg(Theme::bg_surface_elevated())
                                .border_1()
                                .border_color(Theme::border_subtle())
                                .hover(|s| {
                                    s.bg(Theme::bg_surface_hover())
                                        .border_color(Theme::border_hover())
                                })
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .on_hover(cx.listener(|this, hovered, _, cx| {
                                    this.set_tooltip_hover(
                                        AppTooltipTarget::AppFullscreen,
                                        *hovered,
                                        cx,
                                    );
                                }))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.clear_tooltip(cx);
                                    this.toggle_app_fullscreen(cx);
                                }))
                                .child(
                                    canvas(
                                        move |bounds, _window, _cx| {
                                            app_fullscreen_bounds_cell.set(Some(bounds));
                                        },
                                        |_, _, _, _| {},
                                    )
                                    .absolute()
                                    .inset_0(),
                                )
                                .child(icon("icons/maximize.svg", 15.0, Theme::text_secondary())),
                        )
                        .child(
                            div()
                                .id("ctrl-quality-btn")
                                .px(px(12.0))
                                .py(px(8.0))
                                .rounded(px(10.0))
                                .cursor_pointer()
                                .bg(if quality_menu_open {
                                    Theme::primary_indigo_soft()
                                } else {
                                    Theme::bg_surface_elevated()
                                })
                                .border_1()
                                .border_color(if quality_menu_open {
                                    Theme::primary_indigo_border()
                                } else {
                                    Theme::border_strong()
                                })
                                .hover(|s| s.bg(Theme::bg_surface_hover()))
                                .flex()
                                .items_center()
                                .gap(px(7.0))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.toggle_quality_menu(cx);
                                }))
                                .child(icon(
                                    "icons/settings.svg",
                                    14.0,
                                    if quality_menu_open {
                                        Theme::primary_indigo_hover()
                                    } else {
                                        Theme::text_secondary()
                                    },
                                ))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(Theme::text_primary())
                                        .child(current_quality_label),
                                )
                                .when(current_is_hd, |d| {
                                    d.child(
                                        div()
                                            .px(px(5.0))
                                            .py(px(1.0))
                                            .rounded(px(4.0))
                                            .bg(Theme::primary_indigo_soft())
                                            .text_size(px(10.0))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(Theme::primary_indigo_hover())
                                            .child("HD"),
                                    )
                                }),
                        ),
                ),
            )
        })
        // GPUI Seekbar Hover Time Preview Pill (when cursor hovers over right drawer section of Seekbar)
        .when_some(gpui_seek_preview_pill, |d, (left_px, label)| {
            d.child(
                div()
                    .absolute()
                    .bottom(px(94.0))
                    .left(px(left_px))
                    .px(px(9.0))
                    .py(px(4.0))
                    .rounded(px(999.0))
                    .bg(gpui::rgba(0x161824f5))
                    .border_1()
                    .border_color(Theme::primary_indigo_border())
                    .shadow_lg()
                    .font_family("Consolas")
                    .text_size(px(11.5))
                    .font_weight(FontWeight::BOLD)
                    .text_color(Theme::text_primary())
                    .whitespace_nowrap()
                    .child(label),
            )
        })
        // Anchored Top-Right Reload Tooltip cleanly BELOW the Titlebar Reload icon (normal Player mode)
        .when(
            !app_fullscreen && active_tooltip == Some(AppTooltipTarget::Reload),
            |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(6.0))
                        .right(px(182.0))
                        .child(render_anchored_tooltip_box(
                            tr(lang, "Player neu laden", "Reload player"),
                            tr(
                                lang,
                                "Lädt das aktuelle Video im Player erneut",
                                "Reloads the current video in the player",
                            ),
                        )),
                )
            },
        )
        // Anchored Bottom-Right Tooltip (App-Fullscreen) above the button when right sidebar is open
        .when(
            !app_fullscreen
                && drawer_open
                && !quality_menu_open
                && active_tooltip == Some(AppTooltipTarget::AppFullscreen),
            |d| {
                d.child(
                    div()
                        .absolute()
                        .right(px(20.0))
                        .bottom(px(95.0))
                        .child(render_anchored_tooltip_box(
                            tr(lang, "App-Vollbild", "App Fullscreen"),
                            tr(
                                lang,
                                "Video im gesamten App-Fenster öffnen (F)",
                                "Expand video to fill the app window (F)",
                            ),
                        )),
                )
            },
        )
        // Anchored Autoplay / Loop Tooltip cleanly BELOW the right sidebar header buttons
        .when(
            !app_fullscreen
                && drawer_open
                && matches!(
                    active_tooltip,
                    Some(AppTooltipTarget::Autoplay | AppTooltipTarget::Loop)
                ),
            |d| {
                let (title, sub) = match active_tooltip {
                    Some(AppTooltipTarget::Autoplay) => {
                        if app.library.autoplay_next {
                            (
                                tr(lang, "Autoplay: Ein", "Autoplay: On"),
                                tr(
                                    lang,
                                    "Startet nach dem Video automatisch das nächste",
                                    "Automatically starts the next video when finished",
                                ),
                            )
                        } else {
                            (
                                tr(lang, "Autoplay: Aus", "Autoplay: Off"),
                                tr(
                                    lang,
                                    "Stoppt die Wiedergabe am Ende des Videos",
                                    "Stops playback at the end of the video",
                                ),
                            )
                        }
                    }
                    _ => {
                        if app.library.loop_playlist {
                            (
                                tr(lang, "Playlist-Loop: Ein", "Playlist Loop: On"),
                                tr(
                                    lang,
                                    "Wiederholt die Playlist nach dem letzten Video",
                                    "Repeats the playlist after the last video",
                                ),
                            )
                        } else {
                            (
                                tr(lang, "Playlist-Loop: Aus", "Playlist Loop: Off"),
                                tr(
                                    lang,
                                    "Endet nach dem letzten Video der Playlist",
                                    "Stops after the last video in the playlist",
                                ),
                            )
                        }
                    }
                };
                d.child(
                    div()
                        .absolute()
                        .top(px(127.0))
                        .right(px(14.0))
                        .child(render_anchored_tooltip_box(title, sub)),
                )
            },
        )
        // Upward-opening GPUI Quality Popup (renders cleanly above bottom-right button when right sidebar is open)
        .when(!app_fullscreen && quality_menu_open && drawer_open, |d| {
            d.child(
                div()
                    .id("quality-popup-backdrop")
                    .absolute()
                    .inset_0()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.close_quality_menu(cx);
                    }))
                    .child(
                        div()
                            .id("quality-popup-menu")
                            .absolute()
                            .right(px(20.0))
                            .bottom(px(97.0))
                            .w(px(148.0))
                            .p(px(6.0))
                            .rounded(px(12.0))
                            .bg(Theme::bg_surface_elevated())
                            .border_1()
                            .border_color(Theme::primary_indigo_border())
                            .shadow_lg()
                            .on_click(|_, _, cx| {
                                cx.stop_propagation();
                            })
                            .flex()
                            .flex_col()
                            .gap(px(3.0))
                            .child(
                                div()
                                    .px(px(8.0))
                                    .pt(px(4.0))
                                    .pb(px(5.0))
                                    .text_size(px(10.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(Theme::text_muted())
                                    .child(tr(lang, "QUALITÄT", "QUALITY")),
                            )
                            .children(quality_options.into_iter().map(|q| {
                                let is_selected = q == current_quality
                                    || (q == "auto" && current_quality == "default");
                                let label = format_quality_label(&q);
                                let is_hd = is_hd_quality(&q);
                                let q_click = q.clone();
                                div()
                                    .id(SharedString::from(format!("qual-opt-{}", q)))
                                    .px(px(9.0))
                                    .py(px(7.0))
                                    .rounded(px(8.0))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .bg(if is_selected {
                                        Theme::primary_indigo()
                                    } else {
                                        Theme::bg_surface_elevated()
                                    })
                                    .hover(|s| {
                                        if is_selected {
                                            s.bg(Theme::primary_indigo_hover())
                                        } else {
                                            s.bg(Theme::bg_surface_hover())
                                        }
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.set_video_quality(&q_click, cx);
                                    }))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if is_selected {
                                                gpui::white().into()
                                            } else {
                                                Theme::text_primary()
                                            })
                                            .child(label),
                                    )
                                    .when(is_hd, |d| {
                                        d.child(
                                            div()
                                                .px(px(5.0))
                                                .py(px(1.0))
                                                .rounded(px(4.0))
                                                .bg(if is_selected {
                                                    gpui::rgba(0xffffff38).into()
                                                } else {
                                                    Theme::primary_indigo_soft()
                                                })
                                                .text_size(px(9.0))
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(if is_selected {
                                                    gpui::white().into()
                                                } else {
                                                    Theme::primary_indigo_hover()
                                                })
                                                .child("HD"),
                                        )
                                    })
                            })),
                    ),
            )
        })
        .into_any_element()
}

fn render_playlist_drawer(
    app: &AppView,
    playlist: &Playlist,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    let total = playlist.total_count();
    let pl_id = playlist.id.clone();

    div()
        .w(px(368.0))
        .min_w(px(368.0))
        .h_full()
        .bg(Theme::bg_sidebar())
        .border_l_1()
        .border_color(Theme::border_subtle())
        .flex()
        .flex_col()
        // Minimal Drawer Header: Larger Playlist Info + Icon-only Autoplay & Loop Buttons (with Tooltips)
        .child(
            div()
                .px(px(15.0))
                .py(px(14.0))
                .bg(Theme::bg_surface())
                .border_b_1()
                .border_color(Theme::border_subtle())
                .flex()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .text_base()
                        .font_weight(FontWeight::BOLD)
                        .text_color(Theme::text_primary())
                        .truncate()
                        .child(playlist.name.clone()),
                )
                // Icon-only Autoplay & Loop controls with rich hover tooltips
                .child({
                    let autoplay_on = app.library.autoplay_next;
                    let loop_on = app.library.loop_playlist;
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .id("ctrl-autoplay")
                                .size(px(34.0))
                                .rounded(px(9.0))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .bg(if autoplay_on {
                                    Theme::info_soft()
                                } else {
                                    Theme::bg_surface_elevated()
                                })
                                .border_1()
                                .border_color(if autoplay_on {
                                    Theme::info()
                                } else {
                                    Theme::border_subtle()
                                })
                                .hover(|s| s.bg(Theme::bg_surface_hover()))
                                .on_hover(cx.listener(|this, hovered, _, cx| {
                                    this.set_tooltip_hover(
                                        AppTooltipTarget::Autoplay,
                                        *hovered,
                                        cx,
                                    );
                                }))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.library.autoplay_next = !this.library.autoplay_next;
                                    this.save_library_silent();
                                    cx.notify();
                                }))
                                .child(icon(
                                    "icons/autoplay.svg",
                                    16.0,
                                    if autoplay_on {
                                        Theme::info()
                                    } else {
                                        Theme::text_muted()
                                    },
                                )),
                        )
                        .child(
                            div()
                                .id("ctrl-loop")
                                .size(px(34.0))
                                .rounded(px(9.0))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .bg(if loop_on {
                                    Theme::primary_indigo_soft()
                                } else {
                                    Theme::bg_surface_elevated()
                                })
                                .border_1()
                                .border_color(if loop_on {
                                    Theme::primary_indigo_border()
                                } else {
                                    Theme::border_subtle()
                                })
                                .hover(|s| s.bg(Theme::bg_surface_hover()))
                                .on_hover(cx.listener(|this, hovered, _, cx| {
                                    this.set_tooltip_hover(
                                        AppTooltipTarget::Loop,
                                        *hovered,
                                        cx,
                                    );
                                }))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.library.loop_playlist = !this.library.loop_playlist;
                                    this.save_library_silent();
                                    cx.notify();
                                }))
                                .child(icon(
                                    "icons/repeat.svg",
                                    15.0,
                                    if loop_on {
                                        Theme::primary_indigo_hover()
                                    } else {
                                        Theme::text_muted()
                                    },
                                )),
                        )
                }),
        )
        // Virtualized Scrollable Queue Video List inside shared bounded LRU ImageCache.
        // Uses div().image_cache(...) + direct .image_cache(...) on each img() so GPUI's
        // uniform_list prepaint never falls back to the unbounded window asset cache.
        .child(
            div()
                .image_cache(app.playlist_image_cache.clone())
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(
                    gpui::uniform_list(
                        "player-drawer-scroll",
                        total,
                        cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                            let Some(pl) = this.library.playlists.iter().find(|p| p.id == pl_id)
                            else {
                                return Vec::new();
                            };
                            let active_idx = this
                                .playback
                                .as_ref()
                                .map(|pb| pb.video_index)
                                .unwrap_or(0);
                            let thumb_cache = this.playlist_image_cache.clone();

                            range
                                .filter_map(|idx| {
                                    let video = pl.videos.get(idx)?;
                                    let is_active = idx == active_idx;
                                    let is_live = video.is_live_stream();
                                    let is_watched = !is_live && video.watched;
                                    let pid_play = pl.id.clone();
                                    let pid_watch = pl.id.clone();
                                    let vid_id = video.id.clone();
                                    let thumb = cached_thumbnail_if_exists(&video.video_id);

                                    Some(
                                        div()
                                            .w_full()
                                            .pb(px(5.0))
                                            .child(
                                                div()
                                                    .id(SharedString::from(format!(
                                                        "drawer-vid-{}",
                                                        video.id
                                                    )))
                                                    .w_full()
                                                    .h(px(60.0))
                                                    .px(px(10.0))
                                                    .rounded(px(10.0))
                                                    .bg(if is_active {
                                                        Theme::primary_indigo_soft()
                                                    } else {
                                                        Theme::bg_surface()
                                                    })
                                                    .border_1()
                                                    .border_color(if is_active {
                                                        Theme::primary_indigo()
                                                    } else {
                                                        Theme::border_subtle()
                                                    })
                                                    .hover(|s| s.bg(Theme::bg_surface_hover()))
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(10.0))
                                                    // Clickable area to jump to video
                                                    .child(
                                                        div()
                                                            .id(SharedString::from(format!(
                                                                "drawer-jump-{}",
                                                                video.id
                                                            )))
                                                            .flex_1()
                                                            .min_w_0()
                                                            .cursor_pointer()
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(10.0))
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    this.start_playback(
                                                                        &pid_play, idx, window, cx,
                                                                    );
                                                                },
                                                            ))
                                                            // Index / Playing icon
                                                            .child(
                                                                div()
                                                                    .w(px(22.0))
                                                                    .flex()
                                                                    .items_center()
                                                                    .justify_center()
                                                                    .text_xs()
                                                                    .font_weight(FontWeight::BOLD)
                                                                    .text_color(Theme::text_muted())
                                                                    .child(if is_active {
                                                                        icon(
                                                                            "icons/play.svg",
                                                                            12.0,
                                                                            Theme::primary_indigo_hover(),
                                                                        )
                                                                        .into_any_element()
                                                                    } else {
                                                                        div()
                                                                            .child(format!(
                                                                                "{}",
                                                                                idx + 1
                                                                            ))
                                                                            .into_any_element()
                                                                    }),
                                                            )
                                                            // Mini thumbnail
                                                            .child(
                                                                div()
                                                                    .relative()
                                                                    .w(px(74.0))
                                                                    .h(px(42.0))
                                                                    .min_w(px(74.0))
                                                                    .rounded(px(7.0))
                                                                    .bg(Theme::bg_stage())
                                                                    .overflow_hidden()
                                                                    .child(if let Some(path) = thumb {
                                                                        img(path)
                                                                            .image_cache(&thumb_cache)
                                                                            .size_full()
                                                                            .object_fit(
                                                                                ObjectFit::Cover,
                                                                            )
                                                                            .into_any_element()
                                                                    } else {
                                                                        div()
                                                                            .size_full()
                                                                            .flex()
                                                                            .items_center()
                                                                            .justify_center()
                                                                            .child(icon(
                                                                                "icons/play.svg",
                                                                                13.0,
                                                                                Theme::text_muted(),
                                                                            ))
                                                                            .into_any_element()
                                                                    })
                                                                    .when(is_live, |d| {
                                                                        d.child(
                                                                            div()
                                                                                .absolute()
                                                                                .bottom(px(2.0))
                                                                                .right(px(2.0))
                                                                                .px(px(4.0))
                                                                                .rounded(px(3.0))
                                                                                .bg(Theme::yt_red())
                                                                                .text_color(
                                                                                    gpui::white(),
                                                                                )
                                                                                .font_weight(
                                                                                    FontWeight::BOLD,
                                                                                )
                                                                                .text_size(px(9.0))
                                                                                .child("LIVE"),
                                                                        )
                                                                    })
                                                                    .when(
                                                                        !is_live
                                                                            && !video
                                                                                .duration
                                                                                .is_empty(),
                                                                        |d| {
                                                                            d.child(
                                                                                div()
                                                                                    .absolute()
                                                                                    .bottom(px(2.0))
                                                                                    .right(px(2.0))
                                                                                    .px(px(4.0))
                                                                                    .rounded(px(3.0))
                                                                                    .bg(gpui::rgba(
                                                                                        0x000000cc,
                                                                                    ))
                                                                                    .text_color(
                                                                                        gpui::white(
                                                                                        ),
                                                                                    )
                                                                                    .text_size(px(
                                                                                        10.0,
                                                                                    ))
                                                                                    .child(
                                                                                        video
                                                                                            .duration
                                                                                            .clone(),
                                                                                    ),
                                                                            )
                                                                        },
                                                                    ),
                                                            )
                                                            // Title + channel
                                                            .child(
                                                                div()
                                                                    .flex_1()
                                                                    .min_w_0()
                                                                    .flex()
                                                                    .flex_col()
                                                                    .gap(px(2.0))
                                                                    .child(
                                                                        div()
                                                                            .text_xs()
                                                                            .font_weight(
                                                                                FontWeight::SEMIBOLD,
                                                                            )
                                                                            .text_color(if is_active {
                                                                                Theme::primary_indigo_hover()
                                                                            } else if is_watched {
                                                                                Theme::text_secondary()
                                                                            } else {
                                                                                Theme::text_primary()
                                                                            })
                                                                            .truncate()
                                                                            .child(
                                                                                video.title.clone(),
                                                                            ),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .text_size(px(11.0))
                                                                            .text_color(
                                                                                Theme::text_muted(),
                                                                            )
                                                                            .truncate()
                                                                            .child(
                                                                                video
                                                                                    .channel
                                                                                    .clone(),
                                                                            ),
                                                                    ),
                                                            ),
                                                    )
                                                    // Quick watched toggle badge (or subtle LIVE pill for Live Streams)
                                                    .child(if is_live {
                                                        div()
                                                            .px(px(6.0))
                                                            .py(px(2.0))
                                                            .rounded(px(999.0))
                                                            .bg(Theme::accent_soft())
                                                            .border_1()
                                                            .border_color(Theme::border_accent())
                                                            .text_size(px(9.0))
                                                            .font_weight(FontWeight::BOLD)
                                                            .text_color(Theme::accent())
                                                            .child("LIVE")
                                                            .into_any_element()
                                                    } else {
                                                        div()
                                                            .id(SharedString::from(format!(
                                                                "drawer-watch-{}",
                                                                video.id
                                                            )))
                                                            .size(px(26.0))
                                                            .min_w(px(26.0))
                                                            .rounded(px(999.0))
                                                            .cursor_pointer()
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .bg(if is_watched {
                                                                Theme::watched_soft()
                                                            } else {
                                                                Theme::bg_surface_elevated()
                                                            })
                                                            .border_1()
                                                            .border_color(if is_watched {
                                                                Theme::watched_border()
                                                            } else {
                                                                Theme::border_subtle()
                                                            })
                                                            .hover(|s| {
                                                                s.border_color(Theme::watched())
                                                            })
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.toggle_video_watched(
                                                                        &pid_watch, &vid_id, cx,
                                                                    );
                                                                },
                                                            ))
                                                            .child(icon(
                                                                if is_watched {
                                                                    "icons/check.svg"
                                                                } else {
                                                                    "icons/circle.svg"
                                                                },
                                                                13.0,
                                                                if is_watched {
                                                                    Theme::watched()
                                                                } else {
                                                                    Theme::text_muted()
                                                                },
                                                            ))
                                                            .into_any_element()
                                                    }),
                                            ),
                                    )
                                })
                                .collect()
                        }),
                    )
                    .track_scroll(&app.drawer_scroll_handle)
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .p(px(10.0)),
                ),
        )
}

fn render_no_video_selected(lang: AppLanguage, cx: &mut Context<AppView>) -> impl IntoElement {
    div()
        .relative()
        .flex_1()
        .h_full()
        .bg(Theme::bg_app())
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(14.0))
        .child(
            div()
                .size(px(58.0))
                .rounded(px(16.0))
                .bg(Theme::bg_surface_elevated())
                .border_1()
                .border_color(Theme::border_subtle())
                .flex()
                .items_center()
                .justify_center()
                .child(icon("icons/play.svg", 22.0, Theme::text_muted())),
        )
        .child(
            div()
                .text_lg()
                .font_weight(FontWeight::BOLD)
                .text_color(Theme::text_primary())
                .child(tr(lang, "Kein Video aktiv", "No active video")),
        )
        .child(
            div()
                .text_sm()
                .text_color(Theme::text_secondary())
                .child(tr(
                    lang,
                    "Wähle zuerst ein Video aus einer deiner Playlisten in der Bibliothek aus.",
                    "Select a video from one of your playlists in the library first.",
                )),
        )
        .child(
            div()
                .id("empty-player-go-library")
                .mt(px(4.0))
                .px(px(18.0))
                .py(px(10.0))
                .rounded(px(10.0))
                .bg(Theme::primary_indigo())
                .hover(|s| s.bg(Theme::primary_indigo_hover()))
                .cursor_pointer()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(gpui::white())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.open_playlists_screen(cx);
                }))
                .child(tr(lang, "Zu den Playlisten", "Go to Playlists")),
        )
}
