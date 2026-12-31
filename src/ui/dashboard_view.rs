use crate::assets::icon;
use crate::i18n::{tr, video_count_label};
use crate::models::{
    AppLanguage, WatchChartBucket, WatchHistoryEntry, WatchStatsRange,
    format_duration_hours_minutes_in,
};
use crate::storage::cached_thumbnail_if_exists;
use crate::theme::Theme;
use crate::ui::AppView;
use crate::ui::sidebar::{
    render_anchored_tooltip, render_folders_sidebar, resolve_sidebar_rail_tooltip,
};
use gpui::{
    Context, FontWeight, InteractiveElement, IntoElement, ObjectFit, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, canvas, div, img, prelude::*, px,
};

fn format_watch_duration(secs: u64, lang: AppLanguage) -> String {
    if secs == 0 {
        return match lang {
            AppLanguage::De => "0 Min.".to_string(),
            AppLanguage::En => "0 min".to_string(),
        };
    }
    if secs < 60 {
        return match lang {
            AppLanguage::De => format!("{} Sek.", secs),
            AppLanguage::En => format!("{} sec", secs),
        };
    }
    format_duration_hours_minutes_in(secs, lang)
}

fn format_short_duration(secs: u64) -> String {
    if secs == 0 {
        return "0m".to_string();
    }
    if secs < 60 {
        return format!("{}s", secs);
    }
    let total_mins = secs / 60;
    let hours = total_mins / 60;
    let mins = total_mins % 60;
    if hours > 0 {
        if mins > 0 {
            format!("{}h {}m", hours, mins)
        } else {
            format!("{}h", hours)
        }
    } else {
        format!("{}m", mins)
    }
}

fn greeting_text(hour: u32, user_name: &str, lang: AppLanguage) -> String {
    let trimmed = user_name.trim();
    let base = match (lang, hour) {
        (AppLanguage::De, 5..=10) => "Guten Morgen",
        (AppLanguage::De, 11..=17) => "Willkommen zurück",
        (AppLanguage::De, 18..=22) => "Guten Abend",
        (AppLanguage::De, _) => "Schöne Nacht",
        (AppLanguage::En, 5..=11) => "Good morning",
        (AppLanguage::En, 12..=17) => "Good afternoon",
        (AppLanguage::En, 18..=22) => "Good evening",
        (AppLanguage::En, _) => "Late night session",
    };
    if trimmed.is_empty() {
        format!("{}!", base)
    } else {
        format!("{}, {}!", base, trimmed)
    }
}

pub fn render_dashboard_view(app: &AppView, cx: &mut Context<AppView>) -> impl IntoElement {
    let lang = app.lang();
    let stats = &app.dashboard_stats;
    let range = app.dashboard_range;
    let user_name = app.library.user_name.trim().to_string();
    let has_name = !user_name.is_empty();
    let greeting = greeting_text(stats.local_hour, &user_name, lang);

    // Aggregate library overview counts for KPI context
    let total_playlists = app.library.playlists.len();
    let library_watched_videos: u64 = app
        .library
        .playlists
        .iter()
        .map(|p| p.stats().watched as u64)
        .sum();
    let displayed_watched = stats.total_videos_completed.max(library_watched_videos);

    // Quick resume shortcut (most recently selected/played playlist with videos)
    let quick_resume_pl = app
        .library
        .selected_playlist_id
        .as_deref()
        .and_then(|sid| app.library.playlists.iter().find(|p| p.id == sid))
        .or_else(|| app.library.playlists.first())
        .filter(|p| !p.videos.is_empty())
        .map(|p| {
            let st = p.stats();
            (p.id.clone(), p.name.clone(), st.resume_index, st.has_resumable)
        });

    let today_label = format_watch_duration(stats.today_watch_seconds, lang);
    let hero_subtitle = if stats.today_watch_seconds > 0 {
        match lang {
            AppLanguage::De => format!(
                "Heute bereits {} geschaut • {} aktive Tage gesamt",
                today_label, stats.active_days
            ),
            AppLanguage::En => format!(
                "{} watched today • {} total active days",
                today_label, stats.active_days
            ),
        }
    } else if total_playlists > 0 {
        match lang {
            AppLanguage::De => format!(
                "Deine Bibliothek enthält {} Playlisten – wähle direkt ein Video aus dem Verlauf oder starte eine Playlist.",
                total_playlists
            ),
            AppLanguage::En => format!(
                "Your library has {} playlists – jump right back into your history or start a playlist.",
                total_playlists
            ),
        }
    } else {
        tr(
            lang,
            "Importiere deine erste YouTube-Playlist oder erstelle eine eigene Sammlung in der Seitenleiste.",
            "Import your first YouTube playlist or create a custom collection from the sidebar.",
        )
        .to_string()
    };

    let root_bounds_cell = app.dashboard_root_bounds.clone();
    let sidebar_tooltip_overlay =
        resolve_sidebar_rail_tooltip(app, app.dashboard_root_bounds.get());

    let range_total_secs: u64 = stats.chart_buckets.iter().map(|b| b.watch_seconds).sum();
    let peak_bucket = stats
        .chart_buckets
        .iter()
        .max_by_key(|b| b.watch_seconds)
        .filter(|b| b.watch_seconds > 0)
        .cloned();
    let max_bucket_secs = peak_bucket
        .as_ref()
        .map(|b| b.watch_seconds)
        .unwrap_or(0)
        .max(1);

    let max_channel_secs = stats
        .top_channels
        .first()
        .map(|c| c.watch_seconds)
        .unwrap_or(0)
        .max(1);

    let covers_cache = app.covers_image_cache.clone();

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
        // Shared Collapsible Left Folders Sidebar
        .child(render_folders_sidebar(app, cx))
        // Main Dashboard Viewport (curves smoothly into sidebar/titlebar)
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
                .image_cache(covers_cache.clone())
                .child(
                    div()
                        .id("dashboard-scroll")
                        .track_scroll(&app.dashboard_scroll_handle)
                        .size_full()
                        .overflow_y_scroll()
                        .px(px(28.0))
                        .py(px(24.0))
                        .flex()
                        .flex_col()
                        .items_center()
                        .child(
                            div()
                                .w_full()
                                .max_w(px(1160.0))
                                .flex()
                                .flex_col()
                                .gap(px(20.0))
                                .pb(px(32.0))
                                // 1. Personal Greeting Hero Card
                                .child(
                                    div()
                                        .w_full()
                                        .p(px(22.0))
                                        .rounded(px(18.0))
                                        .bg(gpui::linear_gradient(
                                            135.0,
                                            gpui::linear_color_stop(gpui::rgba(0x1a1b2eff), 0.0),
                                            gpui::linear_color_stop(gpui::rgba(0x14151eff), 1.0),
                                        ))
                                        .border_1()
                                        .border_color(Theme::primary_indigo_border())
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(18.0))
                                        .flex_wrap()
                                        // Left: Greeting + Editable Name Trigger
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w(px(260.0))
                                                .flex()
                                                .items_center()
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .flex()
                                                        .flex_col()
                                                        .gap(px(5.0))
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .items_center()
                                                                .gap(px(10.0))
                                                                .flex_wrap()
                                                                .child(
                                                                    div()
                                                                        .text_size(px(22.0))
                                                                        .line_height(px(26.0))
                                                                        .font_weight(
                                                                            FontWeight::BOLD,
                                                                        )
                                                                        .text_color(
                                                                            Theme::text_primary(),
                                                                        )
                                                                        .child(greeting),
                                                                )
                                                                .child({
                                                                    let grp = SharedString::from(
                                                                        "grp-dash-edit-name",
                                                                    );
                                                                    div()
                                                                        .id("dash-edit-name-btn")
                                                                        .group(grp.clone())
                                                                        .px(px(9.0))
                                                                        .py(px(4.0))
                                                                        .rounded(px(999.0))
                                                                        .bg(
                                                                            Theme::bg_surface_elevated(),
                                                                        )
                                                                        .border_1()
                                                                        .border_color(
                                                                            Theme::border_subtle(),
                                                                        )
                                                                        .hover(|s| {
                                                                            s.bg(
                                                                                Theme::primary_indigo_soft(),
                                                                            )
                                                                            .border_color(
                                                                                Theme::primary_indigo_border(),
                                                                            )
                                                                        })
                                                                        .cursor_pointer()
                                                                        .flex()
                                                                        .items_center()
                                                                        .gap(px(5.0))
                                                                        .on_click(cx.listener(
                                                                            |this,
                                                                             _,
                                                                             window,
                                                                             cx| {
                                                                                this.open_edit_user_name_modal(window, cx);
                                                                            },
                                                                        ))
                                                                        .child(
                                                                            icon(
                                                                                "icons/edit.svg",
                                                                                11.0,
                                                                                Theme::text_muted(),
                                                                            )
                                                                            .group_hover(
                                                                                grp.clone(),
                                                                                |s| {
                                                                                    s.text_color(
                                                                                        Theme::primary_indigo_hover(),
                                                                                    )
                                                                                },
                                                                            ),
                                                                        )
                                                                        .child(
                                                                            div()
                                                                                .text_size(px(11.0))
                                                                                .font_weight(
                                                                                    FontWeight::MEDIUM,
                                                                                )
                                                                                .text_color(
                                                                                    Theme::text_secondary(),
                                                                                )
                                                                                .group_hover(
                                                                                    grp,
                                                                                    |s| {
                                                                                        s.text_color(
                                                                                            Theme::text_primary(),
                                                                                        )
                                                                                    },
                                                                                )
                                                                                .child(if has_name {
                                                                                    tr(
                                                                                        lang,
                                                                                        "Namen ändern",
                                                                                        "Edit name",
                                                                                    )
                                                                                } else {
                                                                                    tr(
                                                                                        lang,
                                                                                        "Namen festlegen",
                                                                                        "Set your name",
                                                                                    )
                                                                                }),
                                                                        )
                                                                }),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .text_color(Theme::text_secondary())
                                                                .child(hero_subtitle),
                                                        ),
                                                ),
                                        )
                                        // Right: Quick Action Button (Continue Watching or Browse Playlists)
                                        .child(if let Some((pl_id, pl_name, resume_idx, has_res)) =
                                            quick_resume_pl
                                        {
                                            div()
                                                .id("dash-quick-resume-btn")
                                                .px(px(15.0))
                                                .py(px(10.0))
                                                .rounded(px(12.0))
                                                .bg(Theme::primary_indigo())
                                                .hover(|s| s.bg(Theme::primary_indigo_hover()))
                                                .cursor_pointer()
                                                .flex()
                                                .items_center()
                                                .gap(px(8.0))
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        this.start_playback(
                                                            &pl_id, resume_idx, window, cx,
                                                        );
                                                    },
                                                ))
                                                .child(icon(
                                                    "icons/play.svg",
                                                    13.0,
                                                    gpui::white().into(),
                                                ))
                                                .child(
                                                    div()
                                                        .max_w(px(220.0))
                                                        .flex()
                                                        .flex_col()
                                                        .child(
                                                            div()
                                                                .text_size(px(10.0))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(gpui::rgba(0xffffffcc))
                                                                .child(if has_res {
                                                                    tr(
                                                                        lang,
                                                                        "Weiter schauen",
                                                                        "Continue watching",
                                                                    )
                                                                } else {
                                                                    tr(
                                                                        lang,
                                                                        "Direkt starten",
                                                                        "Quick play",
                                                                    )
                                                                }),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .font_weight(FontWeight::BOLD)
                                                                .text_color(gpui::white())
                                                                .truncate()
                                                                .child(pl_name),
                                                        ),
                                                )
                                                .into_any_element()
                                        } else {
                                            div()
                                                .id("dash-browse-playlists-btn")
                                                .px(px(14.0))
                                                .py(px(9.0))
                                                .rounded(px(11.0))
                                                .bg(Theme::primary_indigo())
                                                .hover(|s| s.bg(Theme::primary_indigo_hover()))
                                                .cursor_pointer()
                                                .flex()
                                                .items_center()
                                                .gap(px(7.0))
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(gpui::white())
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.select_folder(None, cx);
                                                }))
                                                .child(icon(
                                                    "icons/layers.svg",
                                                    14.0,
                                                    gpui::white().into(),
                                                ))
                                                .child(tr(
                                                    lang,
                                                    "Alle Playlisten",
                                                    "All Playlists",
                                                ))
                                                .into_any_element()
                                        }),
                                )
                                // 2. KPI Statistics Strip (4 Cards)
                                .child(
                                    div()
                                        .w_full()
                                        .flex()
                                        .items_stretch()
                                        .gap(px(14.0))
                                        .flex_wrap()
                                        .child(render_kpi_card(
                                            "icons/bar-chart.svg",
                                            Theme::info(),
                                            Theme::info_soft(),
                                            tr(lang, "Letzte 7 Tage", "Last 7 Days"),
                                            format_watch_duration(stats.week_watch_seconds, lang),
                                            match lang {
                                                AppLanguage::De => format!("Heute: {}", today_label),
                                                AppLanguage::En => format!("Today: {}", today_label),
                                            },
                                        ))
                                        .child(render_kpi_card(
                                            "icons/clock.svg",
                                            Theme::primary_indigo_hover(),
                                            Theme::primary_indigo_soft(),
                                            tr(lang, "Gesamte Wiedergabezeit", "Total Watch Time"),
                                            format_watch_duration(stats.total_watch_seconds, lang),
                                            match lang {
                                                AppLanguage::De => format!(
                                                    "30 Tage: {}",
                                                    format_watch_duration(
                                                        stats.month_watch_seconds,
                                                        lang
                                                    )
                                                ),
                                                AppLanguage::En => format!(
                                                    "30 days: {}",
                                                    format_watch_duration(
                                                        stats.month_watch_seconds,
                                                        lang
                                                    )
                                                ),
                                            },
                                        ))
                                        .child(render_kpi_card(
                                            "icons/check.svg",
                                            Theme::watched(),
                                            Theme::watched_soft(),
                                            tr(lang, "Geschaute Videos", "Videos Watched"),
                                            format!("{}", displayed_watched),
                                            match lang {
                                                AppLanguage::De => {
                                                    format!("in {} Playlisten", total_playlists)
                                                }
                                                AppLanguage::En => {
                                                    format!("across {} playlists", total_playlists)
                                                }
                                            },
                                        ))
                                        .child(render_kpi_card(
                                            "icons/flame.svg",
                                            Theme::accent(),
                                            Theme::danger_soft(),
                                            tr(lang, "Aktuelle Serie", "Current Streak"),
                                            match (lang, stats.current_streak_days) {
                                                (AppLanguage::De, 1) => "1 Tag".to_string(),
                                                (AppLanguage::De, n) => format!("{} Tage", n),
                                                (AppLanguage::En, 1) => "1 Day".to_string(),
                                                (AppLanguage::En, n) => format!("{} Days", n),
                                            },
                                            match lang {
                                                AppLanguage::De => {
                                                    format!("{} aktive Tage gesamt", stats.active_days)
                                                }
                                                AppLanguage::En => {
                                                    format!("{} total active days", stats.active_days)
                                                }
                                            },
                                        )),
                                )
                                // 3. Analytics Row: Watch Activity Chart (left) + Top Channels (right)
                                .child(
                                    div()
                                        .w_full()
                                        .flex()
                                        .items_stretch()
                                        .gap(px(16.0))
                                        .flex_wrap()
                                        // Left: Multi-Horizon Watch Activity Bar Chart
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w(px(460.0))
                                                .p(px(18.0))
                                                .rounded(px(16.0))
                                                .bg(Theme::bg_surface())
                                                .border_1()
                                                .border_color(Theme::border_subtle())
                                                .flex()
                                                .flex_col()
                                                .gap(px(14.0))
                                                // Chart Header + Range Switcher
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .gap(px(10.0))
                                                        .flex_wrap()
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .flex_col()
                                                                .gap(px(2.0))
                                                                .child(
                                                                    div()
                                                                        .text_sm()
                                                                        .font_weight(
                                                                            FontWeight::BOLD,
                                                                        )
                                                                        .text_color(
                                                                            Theme::text_primary(),
                                                                        )
                                                                        .child(tr(
                                                                            lang,
                                                                            "Wiedergabe-Aktivität",
                                                                            "Watch Activity",
                                                                        )),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .text_size(px(11.0))
                                                                        .text_color(
                                                                            Theme::text_muted(),
                                                                        )
                                                                        .child(
                                                                            if let Some(peak) =
                                                                                peak_bucket
                                                                            {
                                                                                match lang {
                                                                                    AppLanguage::De => format!(
                                                                                        "Zeitraum: {} • Spitze: {} ({})",
                                                                                        format_watch_duration(range_total_secs, lang),
                                                                                        format_watch_duration(peak.watch_seconds, lang),
                                                                                        peak.full_label
                                                                                    ),
                                                                                    AppLanguage::En => format!(
                                                                                        "Period: {} • Peak: {} ({})",
                                                                                        format_watch_duration(range_total_secs, lang),
                                                                                        format_watch_duration(peak.watch_seconds, lang),
                                                                                        peak.full_label
                                                                                    ),
                                                                                }
                                                                            } else {
                                                                                tr(
                                                                                    lang,
                                                                                    "Noch keine Wiedergabezeit in diesem Zeitraum",
                                                                                    "No watch time recorded in this period yet",
                                                                                )
                                                                                .to_string()
                                                                            },
                                                                        ),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .items_center()
                                                                .gap(px(5.0))
                                                                .child(render_range_pill(
                                                                    "dash-range-7d",
                                                                    tr(lang, "7 Tage", "7 Days"),
                                                                    range == WatchStatsRange::Days7,
                                                                    WatchStatsRange::Days7,
                                                                    cx,
                                                                ))
                                                                .child(render_range_pill(
                                                                    "dash-range-30d",
                                                                    tr(lang, "30 Tage", "30 Days"),
                                                                    range == WatchStatsRange::Days30,
                                                                    WatchStatsRange::Days30,
                                                                    cx,
                                                                ))
                                                                .child(render_range_pill(
                                                                    "dash-range-12m",
                                                                    tr(
                                                                        lang,
                                                                        "12 Monate",
                                                                        "12 Months",
                                                                    ),
                                                                    range
                                                                        == WatchStatsRange::Months12,
                                                                    WatchStatsRange::Months12,
                                                                    cx,
                                                                ))
                                                                .child(render_range_pill(
                                                                    "dash-range-years",
                                                                    tr(lang, "Jahre", "Years"),
                                                                    range == WatchStatsRange::Years,
                                                                    WatchStatsRange::Years,
                                                                    cx,
                                                                )),
                                                        ),
                                                )
                                                // Bar Chart Area
                                                .child(render_activity_chart(
                                                    &stats.chart_buckets,
                                                    max_bucket_secs,
                                                    range,
                                                )),
                                        )
                                        // Right: Top Channels Card
                                        .child(
                                            div()
                                                .w(px(330.0))
                                                .flex_shrink_0()
                                                .p(px(18.0))
                                                .rounded(px(16.0))
                                                .bg(Theme::bg_surface())
                                                .border_1()
                                                .border_color(Theme::border_subtle())
                                                .flex()
                                                .flex_col()
                                                .gap(px(12.0))
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .child(
                                                            div()
                                                                .text_sm()
                                                                .font_weight(FontWeight::BOLD)
                                                                .text_color(Theme::text_primary())
                                                                .child(tr(
                                                                    lang,
                                                                    "Top-Kanäle",
                                                                    "Top Channels",
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(11.0))
                                                                .text_color(Theme::text_muted())
                                                                .child(tr(
                                                                    lang,
                                                                    "Gesamt",
                                                                    "All time",
                                                                )),
                                                        ),
                                                )
                                                .child(if stats.top_channels.is_empty() {
                                                    div()
                                                        .flex_1()
                                                        .min_h(px(150.0))
                                                        .flex()
                                                        .flex_col()
                                                        .items_center()
                                                        .justify_center()
                                                        .gap(px(8.0))
                                                        .child(icon(
                                                            "icons/bar-chart.svg",
                                                            24.0,
                                                            Theme::text_muted(),
                                                        ))
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .text_color(Theme::text_muted())
                                                                .text_center()
                                                                .child(tr(
                                                                    lang,
                                                                    "Starte Videos, um deine meistgeschauten Kanäle hier zu sehen.",
                                                                    "Watch videos to see your most-watched channels here.",
                                                                )),
                                                        )
                                                        .into_any_element()
                                                } else {
                                                    div()
                                                        .flex()
                                                        .flex_col()
                                                        .gap(px(10.0))
                                                        .children(
                                                            stats.top_channels.iter().enumerate().map(
                                                                |(idx, ch)| {
                                                                    let ratio = (ch.watch_seconds as f32
                                                                        / max_channel_secs as f32)
                                                                        .clamp(0.06, 1.0);
                                                                    let dur = format!(
                                                                        "{} • {}",
                                                                        video_count_label(
                                                                            lang,
                                                                            ch.video_count as usize
                                                                        ),
                                                                        format_watch_duration(
                                                                            ch.watch_seconds,
                                                                            lang
                                                                        )
                                                                    );
                                                                    div()
                                                                        .flex()
                                                                        .flex_col()
                                                                        .gap(px(4.0))
                                                                        .child(
                                                                            div()
                                                                                .flex()
                                                                                .items_center()
                                                                                .justify_between()
                                                                                .gap(px(8.0))
                                                                                .child(
                                                                                    div()
                                                                                        .flex_1()
                                                                                        .min_w_0()
                                                                                        .flex()
                                                                                        .items_center()
                                                                                        .gap(px(6.0))
                                                                                        .child(
                                                                                            div()
                                                                                                .text_size(px(10.0))
                                                                                                .font_weight(FontWeight::BOLD)
                                                                                                .text_color(Theme::primary_indigo_hover())
                                                                                                .child(format!("#{}", idx + 1)),
                                                                                        )
                                                                                        .child(
                                                                                            div()
                                                                                                .text_xs()
                                                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                                                .text_color(Theme::text_primary())
                                                                                                .truncate()
                                                                                                .child(ch.channel.clone()),
                                                                                        ),
                                                                                )
                                                                                .child(
                                                                                    div()
                                                                                        .flex_shrink_0()
                                                                                        .text_size(px(11.0))
                                                                                        .text_color(Theme::text_secondary())
                                                                                        .child(dur),
                                                                                ),
                                                                        )
                                                                        .child(
                                                                            div()
                                                                                .w_full()
                                                                                .h(px(5.0))
                                                                                .rounded(px(999.0))
                                                                                .bg(Theme::bg_surface_elevated())
                                                                                .overflow_hidden()
                                                                                .child(
                                                                                    div()
                                                                                        .h_full()
                                                                                        .w(gpui::relative(ratio))
                                                                                        .rounded(px(999.0))
                                                                                        .bg(Theme::primary_indigo()),
                                                                                ),
                                                                        )
                                                                },
                                                            ),
                                                        )
                                                        .into_any_element()
                                                }),
                                        ),
                                )
                                // 4. Chronological Watch History Card
                                .child(
                                    div()
                                        .w_full()
                                        .p(px(18.0))
                                        .rounded(px(16.0))
                                        .bg(Theme::bg_surface())
                                        .border_1()
                                        .border_color(Theme::border_subtle())
                                        .flex()
                                        .flex_col()
                                        .gap(px(12.0))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(10.0))
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(8.0))
                                                        .child(icon(
                                                            "icons/clock.svg",
                                                            16.0,
                                                            Theme::primary_indigo_hover(),
                                                        ))
                                                        .child(
                                                            div()
                                                                .text_sm()
                                                                .font_weight(FontWeight::BOLD)
                                                                .text_color(Theme::text_primary())
                                                                .child(tr(
                                                                    lang,
                                                                    "Verlauf",
                                                                    "Watch History",
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .px(px(7.0))
                                                                .py(px(1.5))
                                                                .rounded(px(999.0))
                                                                .bg(Theme::bg_surface_elevated())
                                                                .text_size(px(10.0))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(Theme::text_muted())
                                                                .child(format!(
                                                                    "{}",
                                                                    stats.recent_history.len()
                                                                )),
                                                        ),
                                                )
                                                .when(!stats.recent_history.is_empty(), |d| {
                                                    d.child(
                                                        div()
                                                            .id("dash-clear-history-btn")
                                                            .px(px(10.0))
                                                            .py(px(5.0))
                                                            .rounded(px(8.0))
                                                            .bg(Theme::bg_surface_elevated())
                                                            .border_1()
                                                            .border_color(Theme::border_subtle())
                                                            .hover(|s| {
                                                                s.bg(Theme::danger())
                                                                    .border_color(Theme::danger())
                                                                    .text_color(gpui::white())
                                                            })
                                                            .cursor_pointer()
                                                            .text_size(px(11.0))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(Theme::text_secondary())
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.open_clear_history_modal(cx);
                                                            }))
                                                            .child(tr(
                                                                lang,
                                                                "Verlauf leeren",
                                                                "Clear history",
                                                            )),
                                                    )
                                                }),
                                        )
                                        .child(if stats.recent_history.is_empty() {
                                            div()
                                                .py(px(28.0))
                                                .flex()
                                                .flex_col()
                                                .items_center()
                                                .justify_center()
                                                .gap(px(8.0))
                                                .child(icon(
                                                    "icons/play.svg",
                                                    24.0,
                                                    Theme::text_muted(),
                                                ))
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(Theme::text_muted())
                                                        .child(tr(
                                                            lang,
                                                            "Dein Verlauf ist noch leer – gespielte Videos erscheinen hier automatisch.",
                                                            "Your watch history is empty – played videos will appear here automatically.",
                                                        )),
                                                )
                                                .into_any_element()
                                        } else {
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap(px(6.0))
                                                .children(stats.recent_history.iter().map(|entry| {
                                                    render_history_row(
                                                        entry,
                                                        &covers_cache,
                                                        lang,
                                                        cx,
                                                    )
                                                }))
                                                .into_any_element()
                                        }),
                                ),
                        ),
                ),
        )
        // Anchored Hover Tooltip Overlay for Collapsed Sidebar Rail / Header Buttons
        .when_some(sidebar_tooltip_overlay, |d, (left, top, title, sub)| {
            d.child(render_anchored_tooltip(left, top, title, sub))
        })
}

fn render_kpi_card(
    icon_path: &'static str,
    accent: gpui::Hsla,
    accent_soft: gpui::Hsla,
    label: &'static str,
    value: String,
    sub: String,
) -> impl IntoElement {
    div()
        .flex_1()
        .min_w(px(210.0))
        .p(px(16.0))
        .rounded(px(15.0))
        .bg(Theme::bg_surface())
        .border_1()
        .border_color(Theme::border_subtle())
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(Theme::text_secondary())
                        .child(label),
                )
                .child(
                    div()
                        .size(px(30.0))
                        .rounded(px(9.0))
                        .bg(accent_soft)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(icon_path, 16.0, accent)),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .text_size(px(20.0))
                        .line_height(px(24.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(Theme::text_primary())
                        .truncate()
                        .child(value),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(Theme::text_muted())
                        .truncate()
                        .child(sub),
                ),
        )
}

fn render_range_pill(
    id: &'static str,
    label: &'static str,
    active: bool,
    target: WatchStatsRange,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    div()
        .id(id)
        .px(px(10.0))
        .py(px(5.0))
        .rounded(px(999.0))
        .cursor_pointer()
        .bg(if active {
            Theme::primary_indigo_soft()
        } else {
            Theme::bg_surface_elevated()
        })
        .border_1()
        .border_color(if active {
            Theme::primary_indigo()
        } else {
            Theme::border_subtle()
        })
        .hover(move |s| {
            if active {
                s
            } else {
                s.bg(Theme::bg_surface_hover())
                    .border_color(Theme::border_hover())
            }
        })
        .text_size(px(11.0))
        .font_weight(if active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(if active {
            Theme::text_primary()
        } else {
            Theme::text_secondary()
        })
        .on_click(cx.listener(move |this, _, _, cx| {
            this.set_dashboard_range(target, cx);
        }))
        .child(label)
}

fn render_activity_chart(
    buckets: &[WatchChartBucket],
    max_secs: u64,
    range: WatchStatsRange,
) -> impl IntoElement {
    let total = buckets.len();
    let max_bar_h = 128.0_f32;
    let is_dense = range == WatchStatsRange::Days30;

    div()
        .w_full()
        .h(px(174.0))
        .pt(px(8.0))
        .flex()
        .items_end()
        .gap(if is_dense { px(3.0) } else { px(8.0) })
        .children(buckets.iter().enumerate().map(|(idx, bucket)| {
            let is_latest = idx + 1 == total;
            let has_time = bucket.watch_seconds > 0;
            let bar_h = if has_time {
                ((bucket.watch_seconds as f32 / max_secs as f32) * max_bar_h).max(6.0)
            } else {
                3.0
            };
            let show_top_val = !is_dense && has_time;
            let show_axis_lbl = !is_dense || idx == 0 || idx + 1 == total || idx % 5 == 0;
            let val_text = format_short_duration(bucket.watch_seconds);

            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_end()
                .gap(px(5.0))
                .child(
                    div()
                        .h(px(14.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(show_top_val, |d| {
                            d.child(
                                div()
                                    .text_size(px(9.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if is_latest {
                                        Theme::primary_indigo_hover()
                                    } else {
                                        Theme::text_muted()
                                    })
                                    .child(val_text),
                            )
                        }),
                )
                .child(
                    div()
                        .w_full()
                        .max_w(if is_dense { px(16.0) } else { px(42.0) })
                        .h(px(bar_h))
                        .rounded_t(px(6.0))
                        .rounded_b(if has_time { px(3.0) } else { px(2.0) })
                        .bg(if !has_time {
                            Theme::bg_surface_elevated()
                        } else if is_latest {
                            Theme::primary_indigo_hover()
                        } else {
                            Theme::primary_indigo()
                        }),
                )
                .child(
                    div()
                        .h(px(14.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(show_axis_lbl, |d| {
                            d.child(
                                div()
                                    .text_size(px(10.0))
                                    .font_weight(if is_latest {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(if is_latest {
                                        Theme::text_primary()
                                    } else {
                                        Theme::text_muted()
                                    })
                                    .child(bucket.label.clone()),
                            )
                        }),
                )
        }))
}

fn render_history_row(
    entry: &WatchHistoryEntry,
    covers_cache: &gpui::Entity<crate::ui::image_cache::LruImageCache>,
    lang: AppLanguage,
    cx: &mut Context<AppView>,
) -> impl IntoElement + use<> {
    let entry_id = entry.id;
    let playlist_id = entry.playlist_id.clone();
    let video_id = entry.video_id.clone();
    let thumb = cached_thumbnail_if_exists(&entry.video_id);
    let grp = SharedString::from(format!("grp-hist-row-{}", entry_id));
    let del_grp = SharedString::from(format!("grp-hist-del-{}", entry_id));
    let dur_label = if entry.watch_seconds > 0 {
        Some(format_watch_duration(entry.watch_seconds, lang))
    } else {
        None
    };

    div()
        .id(SharedString::from(format!("hist-row-{}", entry_id)))
        .group(grp.clone())
        .w_full()
        .p(px(8.0))
        .rounded(px(11.0))
        .bg(Theme::bg_surface_elevated())
        .border_1()
        .border_color(Theme::border_subtle())
        .hover(|s| {
            s.bg(Theme::bg_surface_hover())
                .border_color(Theme::primary_indigo_border())
        })
        .cursor_pointer()
        .flex()
        .items_center()
        .gap(px(12.0))
        .on_click(cx.listener(move |this, _, window, cx| {
            this.play_from_watch_history(playlist_id.as_deref(), &video_id, window, cx);
        }))
        // 16:9 Thumbnail
        .child(
            div()
                .relative()
                .w(px(96.0))
                .h(px(54.0))
                .flex_shrink_0()
                .rounded(px(7.0))
                .bg(Theme::bg_stage())
                .overflow_hidden()
                .child(if let Some(path) = thumb {
                    img(path)
                        .image_cache(covers_cache)
                        .size_full()
                        .object_fit(ObjectFit::Cover)
                        .into_any_element()
                } else {
                    div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon("icons/play.svg", 16.0, Theme::text_muted()))
                        .into_any_element()
                })
                .when(entry.completed, |d| {
                    d.child(
                        div()
                            .absolute()
                            .top(px(4.0))
                            .right(px(4.0))
                            .size(px(18.0))
                            .rounded(px(999.0))
                            .bg(Theme::watched())
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon("icons/check.svg", 10.0, gpui::white().into())),
                    )
                }),
        )
        // Title + Channel + Playlist Pill
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(Theme::text_primary())
                        .truncate()
                        .child(entry.title.clone()),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(7.0))
                        .min_w_0()
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(Theme::text_secondary())
                                .truncate()
                                .child(entry.channel.clone()),
                        )
                        .when(!entry.playlist_name.is_empty(), |row| {
                            row.child(
                                div()
                                    .flex_shrink_0()
                                    .max_w(px(180.0))
                                    .px(px(7.0))
                                    .py(px(1.5))
                                    .rounded(px(999.0))
                                    .bg(Theme::primary_indigo_soft())
                                    .text_size(px(10.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(Theme::primary_indigo_hover())
                                    .truncate()
                                    .child(entry.playlist_name.clone()),
                            )
                        }),
                ),
        )
        // Right: Timestamp + Watch Duration + Remove X
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_end()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(11.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(Theme::text_secondary())
                                .whitespace_nowrap()
                                .child(entry.formatted_time.clone()),
                        )
                        .when_some(dur_label, |col, dur| {
                            col.child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(Theme::text_muted())
                                    .whitespace_nowrap()
                                    .child(dur),
                            )
                        }),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("hist-del-{}", entry_id)))
                        .group(del_grp.clone())
                        .size(px(24.0))
                        .rounded(px(6.0))
                        .opacity(0.0)
                        .group_hover(grp, |s| s.opacity(1.0))
                        .hover(|s| s.bg(Theme::danger()))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.delete_history_entry(entry_id, cx);
                        }))
                        .child(
                            icon("icons/x.svg", 12.0, Theme::text_muted())
                                .group_hover(del_grp, |s| s.text_color(gpui::white())),
                        ),
                ),
        )
}
