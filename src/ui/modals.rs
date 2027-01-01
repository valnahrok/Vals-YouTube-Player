use crate::assets::{APP_ICON_ASSET, icon};
use crate::i18n::{
    PatchNoteEntry, fmt1, patchnotes, t, update_available_label, update_up_to_date_label,
    video_count_label,
};
use crate::models::{AppLanguage, ThemeMode};
use crate::theme::Theme;
use crate::ui::{ActiveModal, AppUpdateCheckState, AppView, OptionsDraft, OptionsTab};
use crate::updater::{
    CURRENT_VERSION, UpdateReleaseInfo, format_bytes_mb, format_display_date,
    localized_release_notes, open_external_url, parse_semver, strip_inline_markdown,
};
use gpui::{
    AnyElement, Context, FontWeight, Hsla, InteractiveElement, IntoElement, MouseButton, ObjectFit,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, deferred, div, img,
    prelude::*, px, rgb,
};

fn render_folder_selector(
    app: &AppView,
    label: &'static str,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    let lang = app.lang();
    let s = t(lang);
    let selected_id = app.modal_folder_id.as_deref();
    let dropdown_open = app.modal_folder_dropdown_open;
    let folders = &app.library.folders;
    let no_folder_lbl = s.common_no_folder;
    let selected_name = selected_id
        .and_then(|sid| folders.iter().find(|f| f.id == sid))
        .map(|f| f.name.clone())
        .unwrap_or_else(|| no_folder_lbl.to_string());
    let has_selection = selected_id.is_some();

    div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(Theme::text_secondary())
                .child(label),
        )
        .child(if folders.is_empty() {
            div()
                .px(px(12.0))
                .py(px(9.0))
                .rounded(px(10.0))
                .bg(Theme::bg_input())
                .border_1()
                .border_color(Theme::border_subtle())
                .text_xs()
                .text_color(Theme::text_muted())
                .child(s.modal_no_folders_hint)
                .into_any_element()
        } else {
            let none_active = !has_selection;
            div()
                .relative()
                .w_full()
                // Dropdown Trigger Button (fixed height — opening dropdown never shifts modal vertically)
                .child(
                    div()
                        .id("modal-folder-dropdown-trigger")
                        .w_full()
                        .px(px(12.0))
                        .py(px(9.0))
                        .rounded(px(10.0))
                        .bg(Theme::bg_input())
                        .border_1()
                        .border_color(if dropdown_open {
                            Theme::primary_indigo()
                        } else {
                            Theme::border_subtle()
                        })
                        .hover(move |s| {
                            if dropdown_open {
                                s
                            } else {
                                s.border_color(Theme::border_hover())
                            }
                        })
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.toggle_modal_folder_dropdown(cx);
                        }))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(icon(
                                    "icons/folder.svg",
                                    14.0,
                                    if has_selection {
                                        Theme::primary_indigo_hover()
                                    } else {
                                        Theme::text_muted()
                                    },
                                ))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(if has_selection {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::MEDIUM
                                        })
                                        .text_color(if has_selection {
                                            Theme::text_primary()
                                        } else {
                                            Theme::text_secondary()
                                        })
                                        .truncate()
                                        .child(selected_name),
                                ),
                        )
                        .child(icon(
                            "icons/chevron-down.svg",
                            14.0,
                            if dropdown_open {
                                Theme::primary_indigo_hover()
                            } else {
                                Theme::text_muted()
                            },
                        )),
                )
                // Floating Deferred Dropdown Options List (floats above footer buttons with zero layout shift)
                .when(dropdown_open, |d| {
                    d.child(
                        deferred(
                            div()
                                .id("modal-folder-dropdown-list")
                                .occlude()
                                .track_scroll(&app.modal_folder_scroll_handle)
                                .absolute()
                                .top_full()
                                .left_0()
                                .right_0()
                                .mt(px(6.0))
                                .max_h(px(196.0))
                                .overflow_y_scroll()
                                .p(px(5.0))
                                .rounded(px(10.0))
                                .bg(Theme::bg_surface_elevated())
                                .border_1()
                                .border_color(Theme::primary_indigo_border())
                                .shadow_lg()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .on_click(|_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .child(
                                    div()
                                        .id("modal-folder-opt-none")
                                        .w_full()
                                        .px(px(10.0))
                                        .py(px(7.0))
                                        .rounded(px(7.0))
                                        .cursor_pointer()
                                        .bg(if none_active {
                                            Theme::primary_indigo_soft()
                                        } else {
                                            gpui::transparent_black()
                                        })
                                        .hover(move |s| {
                                            if none_active {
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
                                            cx.stop_propagation();
                                            this.set_modal_folder(None, cx);
                                        }))
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(if none_active {
                                                    FontWeight::SEMIBOLD
                                                } else {
                                                    FontWeight::MEDIUM
                                                })
                                                .text_color(if none_active {
                                                    Theme::text_primary()
                                                } else {
                                                    Theme::text_secondary()
                                                })
                                                .child(no_folder_lbl),
                                        )
                                        .when(none_active, |row| {
                                            row.child(icon(
                                                "icons/check.svg",
                                                13.0,
                                                Theme::primary_indigo_hover(),
                                            ))
                                        }),
                                )
                                .children(folders.iter().map(|folder| {
                                    let is_active = selected_id == Some(folder.id.as_str());
                                    let fid = folder.id.clone();
                                    div()
                                        .id(SharedString::from(format!(
                                            "modal-folder-opt-{}",
                                            folder.id
                                        )))
                                        .w_full()
                                        .px(px(10.0))
                                        .py(px(7.0))
                                        .rounded(px(7.0))
                                        .cursor_pointer()
                                        .bg(if is_active {
                                            Theme::primary_indigo_soft()
                                        } else {
                                            gpui::transparent_black()
                                        })
                                        .hover(move |s| {
                                            if is_active {
                                                s
                                            } else {
                                                s.bg(Theme::bg_surface_hover())
                                            }
                                        })
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.0))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.set_modal_folder(Some(fid.clone()), cx);
                                        }))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .flex()
                                                .items_center()
                                                .gap(px(8.0))
                                                .child(icon(
                                                    "icons/folder.svg",
                                                    13.0,
                                                    if is_active {
                                                        Theme::primary_indigo_hover()
                                                    } else {
                                                        Theme::text_muted()
                                                    },
                                                ))
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_weight(if is_active {
                                                            FontWeight::SEMIBOLD
                                                        } else {
                                                            FontWeight::MEDIUM
                                                        })
                                                        .text_color(if is_active {
                                                            Theme::text_primary()
                                                        } else {
                                                            Theme::text_secondary()
                                                        })
                                                        .truncate()
                                                        .child(folder.name.clone()),
                                                ),
                                        )
                                        .when(is_active, |row| {
                                            row.child(icon(
                                                "icons/check.svg",
                                                13.0,
                                                Theme::primary_indigo_hover(),
                                            ))
                                        })
                                })),
                        )
                        .with_priority(10),
                    )
                })
                .into_any_element()
        })
}

struct ConfirmDeleteModalArgs {
    title: &'static str,
    subtitle: &'static str,
    item_name: String,
    detail_text: String,
    confirm_id: &'static str,
    confirm_label: &'static str,
    cancel_label: &'static str,
}

fn render_confirm_delete_modal(
    args: ConfirmDeleteModalArgs,
    cx: &mut Context<AppView>,
) -> AnyElement {
    let ConfirmDeleteModalArgs {
        title,
        subtitle,
        item_name,
        detail_text,
        confirm_id,
        confirm_label,
        cancel_label,
    } = args;
    div()
        .id("modal-backdrop")
        .occlude()
        .absolute()
        .inset_0()
        .bg(Theme::bg_overlay())
        .flex()
        .items_center()
        .justify_center()
        .p(px(24.0))
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .on_click(|_, _, cx| {
            cx.stop_propagation();
        })
        .child(
            div()
                .id("modal-dialog")
                .w(px(460.0))
                .max_w_full()
                .p(px(24.0))
                .rounded(px(18.0))
                .bg(Theme::bg_surface())
                .border_1()
                .border_color(Theme::danger())
                .shadow_lg()
                .on_click(|_, _, cx| {
                    cx.stop_propagation();
                })
                .flex()
                .flex_col()
                .gap(px(16.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(12.0))
                        .child(
                            div()
                                .size(px(40.0))
                                .rounded(px(12.0))
                                .bg(Theme::danger_soft())
                                .border_1()
                                .border_color(Theme::danger())
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon("icons/trash.svg", 18.0, Theme::danger())),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .text_lg()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(Theme::text_primary())
                                        .child(title),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(Theme::text_secondary())
                                        .child(subtitle),
                                ),
                        ),
                )
                .child(
                    div()
                        .px(px(14.0))
                        .py(px(12.0))
                        .rounded(px(12.0))
                        .bg(Theme::bg_surface_elevated())
                        .border_1()
                        .border_color(Theme::border_subtle())
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Theme::text_primary())
                                .child(item_name),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(Theme::text_muted())
                                .child(detail_text),
                        ),
                )
                .child(
                    div()
                        .pt(px(4.0))
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(10.0))
                        .child(
                            div()
                                .id("modal-cancel")
                                .px(px(16.0))
                                .py(px(9.0))
                                .rounded(px(10.0))
                                .bg(Theme::bg_surface_elevated())
                                .border_1()
                                .border_color(Theme::border_subtle())
                                .hover(|s| s.bg(Theme::bg_surface_hover()))
                                .cursor_pointer()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Theme::text_secondary())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.close_modal(cx);
                                }))
                                .child(cancel_label),
                        )
                        .child(
                            div()
                                .id(confirm_id)
                                .px(px(18.0))
                                .py(px(9.0))
                                .rounded(px(10.0))
                                .bg(Theme::danger())
                                .hover(|s| s.bg(Theme::accent_hover()))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(gpui::white())
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.submit_active_modal(window, cx);
                                }))
                                .child(icon("icons/trash.svg", 13.0, gpui::white()))
                                .child(confirm_label),
                        ),
                ),
        )
        .into_any_element()
}

struct FormModalSpec {
    title: &'static str,
    subtitle: &'static str,
    primary_input_label: &'static str,
    primary_label: &'static str,
    show_second_input: bool,
    show_paste_btn: bool,
    folder_picker_label: Option<&'static str>,
    use_indigo: bool,
}

pub fn render_modal_overlay(app: &AppView, cx: &mut Context<AppView>) -> Option<AnyElement> {
    let modal = app.active_modal.as_ref()?;
    let lang = app.lang();
    let s = t(lang);
    let is_busy = app.busy_label.is_some();

    let spec = match modal {
        ActiveModal::Options => {
            return app
                .options_draft
                .as_ref()
                .map(|draft| render_options_modal(app, draft, cx));
        }
        ActiveModal::UpdateNotes => {
            return app
                .update_available
                .as_ref()
                .map(|info| render_update_notes_modal(app, info, lang, cx));
        }
        ActiveModal::ConfirmClearHistory => {
            return Some(render_confirm_delete_modal(
                ConfirmDeleteModalArgs {
                    title: s.modal_clear_history_title,
                    subtitle: s.modal_clear_history_sub,
                    item_name: s.modal_clear_history_card_title.to_string(),
                    detail_text: s.modal_clear_history_card_desc.to_string(),
                    confirm_id: "modal-confirm-clear-history",
                    confirm_label: s.dashboard_history_clear,
                    cancel_label: s.common_cancel,
                },
                cx,
            ));
        }
        ActiveModal::ConfirmDeletePlaylist {
            playlist_name,
            video_count,
            ..
        } => {
            let count_label = video_count_label(lang, *video_count);
            let detail = fmt1(
                s.modal_delete_playlist_detail_tpl,
                "{count_label}",
                &count_label,
            );
            return Some(render_confirm_delete_modal(
                ConfirmDeleteModalArgs {
                    title: s.modal_delete_playlist_title,
                    subtitle: s.modal_delete_playlist_sub,
                    item_name: playlist_name.clone(),
                    detail_text: detail,
                    confirm_id: "modal-confirm-delete",
                    confirm_label: s.modal_delete_playlist_confirm,
                    cancel_label: s.common_cancel,
                },
                cx,
            ));
        }
        ActiveModal::ConfirmDeleteFolder {
            folder_name,
            playlist_count,
            ..
        } => {
            let detail = match *playlist_count {
                0 => s.modal_delete_folder_empty.to_string(),
                1 => s.modal_delete_folder_one.to_string(),
                n => fmt1(s.modal_delete_folder_many_tpl, "{count}", &n.to_string()),
            };
            return Some(render_confirm_delete_modal(
                ConfirmDeleteModalArgs {
                    title: s.modal_delete_folder_title,
                    subtitle: s.modal_delete_folder_sub,
                    item_name: folder_name.clone(),
                    detail_text: detail,
                    confirm_id: "modal-confirm-delete-folder",
                    confirm_label: s.modal_delete_folder_confirm,
                    cancel_label: s.common_cancel,
                },
                cx,
            ));
        }
        ActiveModal::CreatePlaylist => FormModalSpec {
            title: s.modal_create_playlist_title,
            subtitle: s.modal_create_playlist_sub,
            primary_input_label: s.common_name,
            primary_label: s.modal_create_playlist_confirm,
            show_second_input: true,
            show_paste_btn: false,
            folder_picker_label: Some(s.modal_folder_optional),
            use_indigo: true,
        },
        ActiveModal::ImportYoutubePlaylist => FormModalSpec {
            title: s.modal_import_youtube_title,
            subtitle: s.modal_import_youtube_sub,
            primary_input_label: s.modal_import_youtube_label,
            primary_label: if is_busy {
                s.modal_import_youtube_busy
            } else {
                s.common_import
            },
            show_second_input: false,
            show_paste_btn: true,
            folder_picker_label: Some(s.modal_folder_optional),
            use_indigo: false,
        },
        ActiveModal::AddVideo { .. } => FormModalSpec {
            title: s.modal_add_video_title,
            subtitle: s.modal_add_video_sub,
            primary_input_label: s.modal_add_video_label,
            primary_label: if is_busy {
                s.modal_add_video_busy
            } else {
                s.common_add
            },
            show_second_input: false,
            show_paste_btn: true,
            folder_picker_label: None,
            use_indigo: false,
        },
        ActiveModal::EditPlaylist { .. } => FormModalSpec {
            title: s.modal_edit_playlist_title,
            subtitle: s.modal_edit_playlist_sub,
            primary_input_label: s.common_name,
            primary_label: s.common_save,
            show_second_input: false,
            show_paste_btn: false,
            folder_picker_label: Some(s.common_folder),
            use_indigo: true,
        },
        ActiveModal::CreateFolder => FormModalSpec {
            title: s.modal_create_folder_title,
            subtitle: s.modal_create_folder_sub,
            primary_input_label: s.modal_rename_folder_placeholder,
            primary_label: s.modal_create_folder_confirm,
            show_second_input: false,
            show_paste_btn: false,
            folder_picker_label: None,
            use_indigo: true,
        },
        ActiveModal::RenameFolder { .. } => FormModalSpec {
            title: s.modal_rename_folder_title,
            subtitle: s.modal_rename_folder_sub,
            primary_input_label: s.modal_rename_folder_placeholder,
            primary_label: s.common_save,
            show_second_input: false,
            show_paste_btn: false,
            folder_picker_label: None,
            use_indigo: true,
        },
        ActiveModal::EditUserName => FormModalSpec {
            title: s.modal_edit_user_name_title,
            subtitle: s.modal_edit_user_name_sub,
            primary_input_label: s.common_name,
            primary_label: s.common_save,
            show_second_input: false,
            show_paste_btn: false,
            folder_picker_label: None,
            use_indigo: true,
        },
    };

    let FormModalSpec {
        title,
        subtitle,
        primary_input_label,
        primary_label,
        show_second_input,
        show_paste_btn,
        folder_picker_label,
        use_indigo,
    } = spec;
    let primary_label_owned = primary_label.to_string();

    Some(
        div()
            .id("modal-backdrop")
            .occlude()
            .absolute()
            .inset_0()
            .bg(Theme::bg_overlay())
            .flex()
            .items_center()
            .justify_center()
            .p(px(24.0))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.close_modal_folder_dropdown(cx);
                }),
            )
            .on_click(|_, _, cx| {
                cx.stop_propagation();
            })
            .child(
                div()
                    .id("modal-dialog")
                    .w(px(500.0))
                    .max_w_full()
                    .p(px(24.0))
                    .rounded(px(18.0))
                    .bg(Theme::bg_surface())
                    .border_1()
                    .border_color(Theme::border_strong())
                    .shadow_lg()
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.close_modal_folder_dropdown(cx);
                    }))
                    .flex()
                    .flex_col()
                    .gap(px(16.0))
                    // Header
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_lg()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(Theme::text_primary())
                                    .child(title),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(Theme::text_secondary())
                                    .child(subtitle),
                            ),
                    )
                    // Primary Input + optional Paste Button
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Theme::text_secondary())
                                            .child(primary_input_label),
                                    )
                                    .when(show_paste_btn, |d| {
                                        d.child(
                                            div()
                                                .id("modal-paste-btn")
                                                .px(px(9.0))
                                                .py(px(3.0))
                                                .rounded(px(6.0))
                                                .bg(Theme::bg_surface_elevated())
                                                .border_1()
                                                .border_color(Theme::border_subtle())
                                                .hover(|s| s.bg(Theme::bg_surface_hover()))
                                                .cursor_pointer()
                                                .text_xs()
                                                .text_color(Theme::info())
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    let input = this.modal_input_primary.clone();
                                                    input.update(cx, |inp, cx| {
                                                        window.focus(&inp.focus_handle, cx);
                                                        inp.paste_from_clipboard(cx);
                                                    });
                                                }))
                                                .child(s.modal_paste_clipboard),
                                        )
                                    }),
                            )
                            .child(app.modal_input_primary.clone()),
                    )
                    // Optional Secondary Input (Description for CreatePlaylist)
                    .when(show_second_input, |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(Theme::text_secondary())
                                        .child(s.modal_description_optional),
                                )
                                .child(app.modal_input_secondary.clone()),
                        )
                    })
                    // Optional Folder Selector (CreatePlaylist / ImportYoutubePlaylist / EditPlaylist)
                    .when_some(folder_picker_label, |d, lbl| {
                        d.child(render_folder_selector(app, lbl, cx))
                    })
                    // Error / Busy Feedback inside Modal
                    .when_some(app.modal_error.clone(), |d, err| {
                        d.child(
                            div()
                                .px(px(12.0))
                                .py(px(9.0))
                                .rounded(px(9.0))
                                .bg(Theme::danger_soft())
                                .border_1()
                                .border_color(Theme::danger())
                                .text_xs()
                                .text_color(Theme::danger())
                                .child(err),
                        )
                    })
                    .when_some(app.busy_label.clone(), |d, busy| {
                        d.child(
                            div()
                                .px(px(12.0))
                                .py(px(9.0))
                                .rounded(px(9.0))
                                .bg(Theme::info_soft())
                                .border_1()
                                .border_color(Theme::info())
                                .text_xs()
                                .text_color(Theme::info())
                                .child(format!("⏳ {}", busy)),
                        )
                    })
                    // Footer Buttons
                    .child(
                        div()
                            .pt(px(4.0))
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .id("modal-cancel")
                                    .px(px(16.0))
                                    .py(px(9.0))
                                    .rounded(px(10.0))
                                    .bg(Theme::bg_surface_elevated())
                                    .border_1()
                                    .border_color(Theme::border_subtle())
                                    .hover(|s| s.bg(Theme::bg_surface_hover()))
                                    .cursor_pointer()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Theme::text_secondary())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if this.busy_label.is_none() {
                                            this.close_modal(cx);
                                        }
                                    }))
                                    .child(s.common_cancel),
                            )
                            .child(
                                div()
                                    .id("modal-submit")
                                    .px(px(18.0))
                                    .py(px(9.0))
                                    .rounded(px(10.0))
                                    .bg(if use_indigo {
                                        Theme::primary_indigo()
                                    } else {
                                        Theme::accent()
                                    })
                                    .hover(move |s| {
                                        s.bg(if use_indigo {
                                            Theme::primary_indigo_hover()
                                        } else {
                                            Theme::accent_hover()
                                        })
                                    })
                                    .cursor_pointer()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(gpui::white())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.submit_active_modal(window, cx);
                                    }))
                                    .child(primary_label_owned),
                            ),
                    ),
            )
            .into_any_element(),
    )
}

fn render_markdown_note_line(line: &str) -> AnyElement {
    if let Some(heading) = line
        .strip_prefix("### ")
        .or_else(|| line.strip_prefix("## "))
        .or_else(|| line.strip_prefix("# "))
    {
        return div()
            .pt(px(4.0))
            .text_xs()
            .font_weight(FontWeight::BOLD)
            .text_color(Theme::text_primary())
            .child(strip_inline_markdown(heading.trim()))
            .into_any_element();
    }

    if let Some(bullet) = line
        .strip_prefix("- ")
        .or_else(|| line.strip_prefix("* "))
        .or_else(|| line.strip_prefix("• "))
    {
        return div()
            .flex()
            .items_start()
            .gap(px(8.0))
            .child(
                div()
                    .mt(px(6.0))
                    .size(px(5.0))
                    .flex_shrink_0()
                    .rounded(px(999.0))
                    .bg(Theme::primary_indigo_hover()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_xs()
                    .text_color(Theme::text_secondary())
                    .child(strip_inline_markdown(bullet.trim())),
            )
            .into_any_element();
    }

    div()
        .text_xs()
        .text_color(Theme::text_secondary())
        .child(strip_inline_markdown(line))
        .into_any_element()
}

fn render_update_notes_modal(
    app: &AppView,
    info: &UpdateReleaseInfo,
    lang: AppLanguage,
    cx: &mut Context<AppView>,
) -> AnyElement {
    let s = t(lang);
    let downloading = app.update_downloading;
    let size_label = format_bytes_mb(info.installer_size);
    let has_checksum = info.checksums_url.is_some();
    let header_title = update_available_label(lang, &info.version);
    let version_transition = format!("v{}  →  v{}", CURRENT_VERSION, info.version);
    let localized_notes = localized_release_notes(&info.release_notes, lang);
    let notes_lines: Vec<String> = localized_notes
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();

    div()
        .id("modal-backdrop")
        .occlude()
        .absolute()
        .inset_0()
        .bg(Theme::bg_overlay())
        .flex()
        .items_center()
        .justify_center()
        .p(px(24.0))
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .on_click(|_, _, cx| {
            cx.stop_propagation();
        })
        .child(
            div()
                .id("modal-dialog")
                .w(px(540.0))
                .max_w_full()
                .p(px(24.0))
                .rounded(px(18.0))
                .bg(Theme::bg_surface())
                .border_1()
                .border_color(Theme::primary_indigo_border())
                .shadow_lg()
                .on_click(|_, _, cx| {
                    cx.stop_propagation();
                })
                .flex()
                .flex_col()
                .gap(px(16.0))
                // Header
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(12.0))
                        .child(
                            div()
                                .size(px(42.0))
                                .flex_shrink_0()
                                .rounded(px(12.0))
                                .bg(Theme::primary_indigo_soft())
                                .border_1()
                                .border_color(Theme::primary_indigo_border())
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon(
                                    "icons/sparkles.svg",
                                    20.0,
                                    Theme::primary_indigo_hover(),
                                )),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(4.0))
                                .child(
                                    div()
                                        .text_lg()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(Theme::text_primary())
                                        .truncate()
                                        .child(header_title),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .flex_wrap()
                                        .child(
                                            div()
                                                .px(px(8.0))
                                                .py(px(2.0))
                                                .rounded(px(999.0))
                                                .bg(Theme::primary_indigo_soft())
                                                .border_1()
                                                .border_color(Theme::primary_indigo_border())
                                                .text_size(px(11.0))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(Theme::primary_indigo_hover())
                                                .child(version_transition),
                                        )
                                        .when(!size_label.is_empty(), |row| {
                                            row.child(
                                                div()
                                                    .text_size(px(11.0))
                                                    .text_color(Theme::text_muted())
                                                    .child(size_label),
                                            )
                                        })
                                        .when(has_checksum, |row| {
                                            row.child(
                                                div()
                                                    .px(px(7.0))
                                                    .py(px(2.0))
                                                    .rounded(px(999.0))
                                                    .bg(Theme::watched_soft())
                                                    .text_size(px(10.0))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(Theme::watched())
                                                    .child("SHA-256"),
                                            )
                                        }),
                                ),
                        ),
                )
                // Scrollable Release Notes Box
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Theme::text_secondary())
                                .child(s.updater_whats_new),
                        )
                        .child(
                            div()
                                .id("update-notes-scroll")
                                .track_scroll(&app.update_notes_scroll_handle)
                                .w_full()
                                .max_h(px(260.0))
                                .overflow_y_scroll()
                                .p(px(14.0))
                                .rounded(px(12.0))
                                .bg(Theme::bg_input())
                                .border_1()
                                .border_color(Theme::border_subtle())
                                .flex()
                                .flex_col()
                                .gap(px(6.0))
                                .child(if notes_lines.is_empty() {
                                    div()
                                        .text_xs()
                                        .text_color(Theme::text_muted())
                                        .child(s.updater_no_notes)
                                        .into_any_element()
                                } else {
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(6.0))
                                        .children(
                                            notes_lines
                                                .iter()
                                                .map(|line| render_markdown_note_line(line)),
                                        )
                                        .into_any_element()
                                }),
                        ),
                )
                // Info / Progress / Error Box
                .when_some(app.update_error.clone(), |d, err| {
                    d.child(
                        div()
                            .px(px(12.0))
                            .py(px(9.0))
                            .rounded(px(9.0))
                            .bg(Theme::danger_soft())
                            .border_1()
                            .border_color(Theme::danger())
                            .text_xs()
                            .text_color(Theme::danger())
                            .child(err),
                    )
                })
                .when(downloading, |d| {
                    d.child(
                        div()
                            .px(px(12.0))
                            .py(px(9.0))
                            .rounded(px(9.0))
                            .bg(Theme::info_soft())
                            .border_1()
                            .border_color(Theme::info())
                            .text_xs()
                            .text_color(Theme::info())
                            .child(s.updater_downloading_long),
                    )
                })
                // Footer Buttons (flush with the right edge of the release notes box)
                .child(
                    div()
                        .w_full()
                        .pt(px(4.0))
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(10.0))
                        .child(
                            div()
                                .id("modal-update-later")
                                .px(px(16.0))
                                .py(px(9.0))
                                .rounded(px(10.0))
                                .bg(Theme::bg_surface_elevated())
                                .border_1()
                                .border_color(Theme::border_subtle())
                                .when(!downloading, |b| {
                                    b.hover(|s| s.bg(Theme::bg_surface_hover()))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.close_modal(cx);
                                        }))
                                })
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Theme::text_secondary())
                                .child(s.common_later),
                        )
                        .child(
                            div()
                                .id("modal-update-install")
                                .px(px(16.0))
                                .py(px(9.0))
                                .rounded(px(10.0))
                                .bg(if downloading {
                                    Theme::primary_indigo_soft()
                                } else {
                                    Theme::primary_indigo()
                                })
                                .when(!downloading, |b| {
                                    b.hover(|s| s.bg(Theme::primary_indigo_hover()))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.start_update_install(cx);
                                        }))
                                })
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(gpui::white())
                                .child(icon("icons/download.svg", 13.0, gpui::white()))
                                .child(if downloading {
                                    s.common_installing
                                } else {
                                    s.updater_install_restart
                                }),
                        ),
                ),
        )
        .into_any_element()
}

// --- Centered Options Modal (Allgemein / Update / Info — matching YT Downloader structure) ---

fn render_options_modal(
    app: &AppView,
    draft: &OptionsDraft,
    cx: &mut Context<AppView>,
) -> AnyElement {
    let lang = draft.language;
    let s = t(lang);
    let active_tab = draft.active_tab;

    div()
        .id("modal-backdrop")
        .occlude()
        .absolute()
        .inset_0()
        .bg(Theme::bg_overlay())
        .flex()
        .items_center()
        .justify_center()
        .p(px(24.0))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.close_options_lang_dropdown(cx);
            }),
        )
        .on_click(|_, _, cx| {
            cx.stop_propagation();
        })
        .child(
            div()
                .id("options-modal-dialog")
                .w(px(620.0))
                .max_w_full()
                .h(px(540.0))
                .max_h_full()
                .rounded(px(18.0))
                .bg(Theme::bg_surface())
                .border_1()
                .border_color(Theme::border_strong())
                .shadow_lg()
                .overflow_hidden()
                .on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.close_options_lang_dropdown(cx);
                }))
                .flex()
                .flex_col()
                // Top Segmented Tab Bar (Allgemein | Update | Info)
                .child(
                    div()
                        .flex_shrink_0()
                        .w_full()
                        .px(px(22.0))
                        .py(px(14.0))
                        .border_b_1()
                        .border_color(Theme::border_subtle())
                        .child(
                            div()
                                .w_full()
                                .p(px(4.0))
                                .rounded(px(11.0))
                                .bg(Theme::bg_input())
                                .border_1()
                                .border_color(Theme::border_subtle())
                                .flex()
                                .items_center()
                                .gap(px(4.0))
                                .child(render_options_tab_btn(
                                    "opt-tab-general",
                                    s.options_tab_general,
                                    active_tab == OptionsTab::General,
                                    OptionsTab::General,
                                    cx,
                                ))
                                .child(render_options_tab_btn(
                                    "opt-tab-update",
                                    s.options_tab_update,
                                    active_tab == OptionsTab::Update,
                                    OptionsTab::Update,
                                    cx,
                                ))
                                .child(render_options_tab_btn(
                                    "opt-tab-info",
                                    s.options_tab_info,
                                    active_tab == OptionsTab::Info,
                                    OptionsTab::Info,
                                    cx,
                                )),
                        ),
                )
                // Scrollable Tab Content Area
                .child(
                    div()
                        .id("options-content-scroll")
                        .track_scroll(&app.options_scroll_handle)
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .overflow_y_scroll()
                        .px(px(24.0))
                        .py(px(20.0))
                        .child(match active_tab {
                            OptionsTab::General => {
                                render_options_general_tab(draft, cx).into_any_element()
                            }
                            OptionsTab::Update => {
                                render_options_update_tab(app, lang, cx).into_any_element()
                            }
                            OptionsTab::Info => render_options_info_tab(lang).into_any_element(),
                        }),
                )
                // Footer (Cancel / Save)
                .child(
                    div()
                        .flex_shrink_0()
                        .px(px(24.0))
                        .py(px(13.0))
                        .bg(Theme::bg_sidebar())
                        .border_t_1()
                        .border_color(Theme::border_subtle())
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(10.0))
                        .child(
                            div()
                                .id("btn-options-cancel")
                                .px(px(16.0))
                                .py(px(8.5))
                                .rounded(px(9.0))
                                .bg(Theme::bg_surface_elevated())
                                .border_1()
                                .border_color(Theme::border_subtle())
                                .hover(|s| {
                                    s.bg(Theme::bg_surface_hover())
                                        .border_color(Theme::border_hover())
                                })
                                .cursor_pointer()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Theme::text_secondary())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.close_modal(cx);
                                }))
                                .child(s.common_cancel),
                        )
                        .child(
                            div()
                                .id("btn-options-save")
                                .px(px(20.0))
                                .py(px(8.5))
                                .rounded(px(9.0))
                                .bg(Theme::primary_indigo())
                                .hover(|s| s.bg(Theme::primary_indigo_hover()))
                                .cursor_pointer()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(gpui::white())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.save_options_modal(cx);
                                }))
                                .child(s.common_save),
                        ),
                ),
        )
        .into_any_element()
}

fn render_options_tab_btn(
    id: &'static str,
    label: &'static str,
    active: bool,
    tab: OptionsTab,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    let mut el = div()
        .id(id)
        .flex_1()
        .py(px(7.5))
        .px(px(12.0))
        .rounded(px(8.0))
        .border_1()
        .flex()
        .items_center()
        .justify_center()
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .cursor_pointer()
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.set_options_tab(tab, cx);
        }));

    if active {
        el = el
            .bg(Theme::tab_active_gradient())
            .border_color(Theme::primary_indigo_border())
            .text_color(Theme::primary_indigo_hover());
    } else {
        el = el
            .border_color(gpui::transparent_black())
            .text_color(Theme::text_muted())
            .hover(|s| {
                s.bg(Theme::surface_subtle())
                    .text_color(Theme::text_primary())
            });
    }

    el.child(label)
}

fn render_options_general_tab(
    draft: &OptionsDraft,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    let lang = draft.language;
    let s = t(lang);
    let dd_open = draft.lang_dropdown_open;

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(22.0))
        // 1. Language Dropdown
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(7.0))
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(Theme::text_secondary())
                        .child(s.options_language_label),
                )
                .child(
                    div()
                        .relative()
                        .w_full()
                        .child(
                            div()
                                .id("options-lang-dropdown-trigger")
                                .w_full()
                                .px(px(13.0))
                                .py(px(10.0))
                                .rounded(px(10.0))
                                .bg(Theme::bg_input())
                                .border_1()
                                .border_color(if dd_open {
                                    Theme::primary_indigo()
                                } else {
                                    Theme::border_subtle()
                                })
                                .hover(move |style| {
                                    if dd_open {
                                        style
                                    } else {
                                        style.border_color(Theme::border_hover())
                                    }
                                })
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_between()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.toggle_options_lang_dropdown(cx);
                                }))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(Theme::text_primary())
                                        .child(draft.language.display_name()),
                                )
                                .child(icon(
                                    if dd_open {
                                        "icons/chevron-up.svg"
                                    } else {
                                        "icons/chevron-down.svg"
                                    },
                                    13.0,
                                    Theme::text_muted(),
                                )),
                        )
                        .when(dd_open, |container| {
                            container.child(
                                deferred(
                                    div()
                                        .id("options-lang-dropdown-menu")
                                        .occlude()
                                        .absolute()
                                        .top(px(42.0))
                                        .left_0()
                                        .right_0()
                                        .p(px(5.0))
                                        .rounded(px(10.0))
                                        .bg(Theme::bg_surface_elevated())
                                        .border_1()
                                        .border_color(Theme::primary_indigo_border())
                                        .shadow_lg()
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation();
                                        })
                                        .on_click(|_, _, cx| {
                                            cx.stop_propagation();
                                        })
                                        .flex()
                                        .flex_col()
                                        .gap(px(3.0))
                                        .children(AppLanguage::ALL.into_iter().map(|opt_lang| {
                                            let is_sel = opt_lang == draft.language;
                                            div()
                                                .id(SharedString::from(format!(
                                                    "opt-lang-{}",
                                                    opt_lang.js_code()
                                                )))
                                                .w_full()
                                                .px(px(11.0))
                                                .py(px(8.0))
                                                .rounded(px(7.0))
                                                .bg(if is_sel {
                                                    Theme::primary_indigo_soft()
                                                } else {
                                                    gpui::transparent_black()
                                                })
                                                .hover(move |style| {
                                                    if is_sel {
                                                        style
                                                    } else {
                                                        style.bg(Theme::bg_surface_hover())
                                                    }
                                                })
                                                .cursor_pointer()
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.update_options_draft_language(
                                                        opt_lang, cx,
                                                    );
                                                }))
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_weight(if is_sel {
                                                            FontWeight::BOLD
                                                        } else {
                                                            FontWeight::MEDIUM
                                                        })
                                                        .text_color(if is_sel {
                                                            Theme::primary_indigo_hover()
                                                        } else {
                                                            Theme::text_primary()
                                                        })
                                                        .child(opt_lang.display_name()),
                                                )
                                                .when(is_sel, |row| {
                                                    row.child(icon(
                                                        "icons/check.svg",
                                                        13.0,
                                                        Theme::primary_indigo_hover(),
                                                    ))
                                                })
                                        })),
                                )
                                .with_priority(10),
                            )
                        }),
                ),
        )
        // 2. Theme Selection (3 Theme Preview Cards: Standard / Hell / Slate)
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(3.0))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Theme::text_secondary())
                                .child(s.options_theme_label),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(Theme::text_muted())
                                .child(s.options_theme_desc),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .gap(px(12.0))
                        .child(render_theme_preview_card(
                            "theme-card-default",
                            ThemeMode::Default,
                            s.options_theme_default,
                            draft.theme == ThemeMode::Default,
                            cx,
                        ))
                        .child(render_theme_preview_card(
                            "theme-card-light",
                            ThemeMode::Light,
                            s.options_theme_light,
                            draft.theme == ThemeMode::Light,
                            cx,
                        ))
                        .child(render_theme_preview_card(
                            "theme-card-slate",
                            ThemeMode::Slate,
                            s.options_theme_slate,
                            draft.theme == ThemeMode::Slate,
                            cx,
                        )),
                ),
        )
}

fn render_theme_preview_card(
    id: &'static str,
    mode: ThemeMode,
    label: &'static str,
    selected: bool,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    let pal = Theme::palette(mode);
    let mut card = div()
        .id(id)
        .flex_1()
        .py(px(18.0))
        .px(px(14.0))
        .rounded(px(12.0))
        .border_1()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(10.0))
        .cursor_pointer()
        .hover(|s| s.border_color(Theme::primary_indigo_hover()))
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.update_options_draft_theme(mode, cx);
        }));

    if selected {
        card = card
            .bg(Theme::tab_active_gradient())
            .border_color(Theme::primary_indigo());
    } else {
        card = card
            .bg(Theme::bg_input())
            .border_color(Theme::border_subtle());
    }

    // Layered mini UI preview swatch (background + elevated card + accent bar)
    card.child(
        div()
            .w(px(68.0))
            .h(px(42.0))
            .p(px(5.0))
            .rounded(px(8.0))
            .bg(rgb(pal.swatch_bg))
            .border_1()
            .border_color(rgb(pal.swatch_border))
            .flex()
            .flex_col()
            .justify_between()
            .child(
                div()
                    .w_full()
                    .h(px(18.0))
                    .rounded(px(4.0))
                    .bg(rgb(pal.swatch_surface)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .child(
                        div()
                            .w(px(26.0))
                            .h(px(6.0))
                            .rounded(px(999.0))
                            .bg(rgb(pal.swatch_accent)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .h(px(6.0))
                            .rounded(px(999.0))
                            .bg(rgb(pal.swatch_surface)),
                    ),
            ),
    )
    .child(
        div()
            .flex()
            .items_center()
            .gap(px(5.0))
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(if selected {
                        Theme::text_primary()
                    } else {
                        Theme::text_secondary()
                    })
                    .child(label),
            )
            .when(selected, |row| {
                row.child(icon(
                    "icons/check.svg",
                    12.0,
                    Theme::primary_indigo_hover(),
                ))
            }),
    )
}

fn options_update_status_banner(app: &AppView, lang: AppLanguage) -> Option<(String, Hsla)> {
    let s = t(lang);
    if let Some(ref err) = app.update_error {
        return Some((err.clone(), Theme::danger()));
    }
    if app.update_downloading {
        return Some((s.updater_downloading_long.to_string(), Theme::primary_indigo_hover()));
    }
    match &app.update_check_state {
        AppUpdateCheckState::Checking => {
            Some((s.options_update_checking.to_string(), Theme::primary_indigo_hover()))
        }
        AppUpdateCheckState::UpToDate => Some((
            update_up_to_date_label(lang, CURRENT_VERSION),
            Theme::watched(),
        )),
        AppUpdateCheckState::Idle | AppUpdateCheckState::UpdateAvailable => {
            app.update_available.as_ref().map(|rel| {
                let size_lbl = format_bytes_mb(rel.installer_size);
                let base = update_available_label(lang, &rel.version);
                let msg = if size_lbl.is_empty() {
                    base
                } else {
                    format!("{base} • {size_lbl}")
                };
                (msg, Theme::primary_indigo_hover())
            })
        }
        AppUpdateCheckState::Error(err) => Some((err.clone(), Theme::danger())),
    }
}

fn render_options_update_tab(
    app: &AppView,
    lang: AppLanguage,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    let s = t(lang);
    let busy = app.update_downloading || app.update_check_state == AppUpdateCheckState::Checking;
    let status_banner = options_update_status_banner(app, lang);
    let current_semver = parse_semver(CURRENT_VERSION);
    let installed_pill = fmt1(s.options_update_installed_tpl, "{version}", CURRENT_VERSION);

    div()
        .w_full()
        .pb(px(8.0))
        .flex()
        .flex_col()
        .gap(px(16.0))
        // Card 1: App Update Check & Install
        .child(
            div()
                .w_full()
                .p(px(18.0))
                .rounded(px(12.0))
                .bg(Theme::bg_input())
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
                        .gap(px(12.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(9.0))
                                .child(icon(
                                    "icons/sparkles.svg",
                                    16.0,
                                    Theme::primary_indigo_hover(),
                                ))
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(Theme::text_primary())
                                        .child(s.options_update_title),
                                ),
                        )
                        .child(
                            div()
                                .px(px(10.0))
                                .py(px(3.5))
                                .rounded(px(999.0))
                                .bg(Theme::tab_active_gradient())
                                .border_1()
                                .border_color(Theme::primary_indigo_border())
                                .text_size(px(11.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Theme::primary_indigo_hover())
                                .child(installed_pill),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(Theme::text_secondary())
                        .child(s.options_update_desc),
                )
                .child(div().w_full().h(px(1.0)).bg(Theme::border_subtle()))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(
                            div()
                                .id("btn-options-check-update")
                                .px(px(15.0))
                                .py(px(8.0))
                                .rounded(px(8.0))
                                .bg(Theme::bg_surface_elevated())
                                .border_1()
                                .border_color(Theme::border_subtle())
                                .opacity(if busy { 0.5 } else { 1.0 })
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Theme::text_primary())
                                .when(!busy, |d| {
                                    d.cursor_pointer()
                                        .hover(|s| {
                                            s.bg(Theme::bg_surface_hover())
                                                .border_color(Theme::border_hover())
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.check_app_update_manual(cx);
                                        }))
                                })
                                .child(s.options_update_check_btn),
                        )
                        .when(app.update_available.is_some(), |row| {
                            row.child(
                                div()
                                    .id("btn-options-install-update")
                                    .px(px(16.0))
                                    .py(px(8.0))
                                    .rounded(px(8.0))
                                    .bg(Theme::btn_success_gradient())
                                    .border_1()
                                    .border_color(Theme::watched_border())
                                    .opacity(if busy { 0.5 } else { 1.0 })
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Theme::watched())
                                    .when(!busy, |d| {
                                        d.cursor_pointer()
                                            .hover(|s| {
                                                s.bg(Theme::btn_success_hover_gradient())
                                                    .border_color(Theme::watched())
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.start_update_install(cx);
                                            }))
                                    })
                                    .child(icon("icons/download.svg", 13.0, Theme::watched()))
                                    .child(if app.update_downloading {
                                        s.common_installing
                                    } else {
                                        s.updater_install_restart
                                    }),
                            )
                        }),
                )
                .when_some(status_banner, |d, (msg, tone)| {
                    d.child(
                        div()
                            .w_full()
                            .px(px(12.0))
                            .py(px(8.5))
                            .rounded(px(8.0))
                            .bg(tone.opacity(0.12))
                            .border_1()
                            .border_color(tone.opacity(0.45))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(tone)
                            .child(msg),
                    )
                }),
        )
        // Card 2: Built-in Localized Patchnotes History (max 5 entries from locales/*.json)
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(Theme::text_secondary())
                        .child(s.options_update_patchnotes_title),
                )
                .children(
                    patchnotes(lang)
                        .iter()
                        .map(|entry| render_patchnote_card(entry, current_semver, lang)),
                ),
        )
}

fn render_patchnote_card(
    entry: &PatchNoteEntry,
    current_semver: Option<(u64, u64, u64)>,
    lang: AppLanguage,
) -> impl IntoElement {
    let s = t(lang);
    let entry_semver = parse_semver(entry.tag);
    let is_current = current_semver.is_some() && entry_semver == current_semver;

    div()
        .w_full()
        .p(px(14.0))
        .rounded(px(11.0))
        .bg(Theme::bg_input())
        .border_1()
        .border_color(if is_current {
            Theme::primary_indigo_border()
        } else {
            Theme::border_subtle()
        })
        .flex()
        .flex_col()
        .gap(px(8.0))
        // Release Header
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
                        .gap(px(8.0))
                        .child(
                            div()
                                .flex_shrink_0()
                                .px(px(8.0))
                                .py(px(2.0))
                                .rounded(px(999.0))
                                .bg(Theme::tab_active_gradient())
                                .border_1()
                                .border_color(Theme::primary_indigo_border())
                                .text_size(px(11.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(Theme::primary_indigo_hover())
                                .child(entry.tag),
                        )
                        .when(is_current, |row| {
                            row.child(
                                div()
                                    .flex_shrink_0()
                                    .px(px(7.0))
                                    .py(px(2.0))
                                    .rounded(px(999.0))
                                    .bg(Theme::watched_soft())
                                    .border_1()
                                    .border_color(Theme::watched_border())
                                    .text_size(px(10.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Theme::watched())
                                    .child(s.options_update_badge_current),
                            )
                        })
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Theme::text_primary())
                                .truncate()
                                .child(entry.name),
                        ),
                )
                .when(!entry.date.is_empty(), |row| {
                    row.child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(11.0))
                            .text_color(Theme::text_muted())
                            .child(format_display_date(entry.date, lang)),
                    )
                }),
        )
        // Localized Patchnotes Bullet List
        .child(if entry.items.is_empty() {
            div()
                .text_xs()
                .text_color(Theme::text_muted())
                .child(s.updater_no_notes)
                .into_any_element()
        } else {
            div()
                .flex()
                .flex_col()
                .gap(px(5.0))
                .children(entry.items.iter().map(|item| {
                    div()
                        .flex()
                        .items_start()
                        .gap(px(8.0))
                        .child(
                            div()
                                .mt(px(6.0))
                                .size(px(5.0))
                                .flex_shrink_0()
                                .rounded(px(999.0))
                                .bg(Theme::primary_indigo_hover()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_xs()
                                .text_color(Theme::text_secondary())
                                .child(*item),
                        )
                }))
                .into_any_element()
        })
}

fn render_options_info_tab(lang: AppLanguage) -> impl IntoElement {
    let s = t(lang);
    let version_text = fmt1(s.options_info_version_tpl, "{version}", CURRENT_VERSION);

    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(10.0))
        .py(px(28.0))
        .child(
            img(APP_ICON_ASSET)
                .size(px(84.0))
                .rounded(px(20.0))
                .object_fit(ObjectFit::Cover),
        )
        .child(
            div()
                .pt(px(4.0))
                .text_size(px(20.0))
                .font_weight(FontWeight::BOLD)
                .text_color(Theme::text_primary())
                .child("Val's Video Player"),
        )
        .child(
            div()
                .text_sm()
                .text_color(Theme::text_secondary())
                .child(s.options_info_built_by),
        )
        .child(
            div()
                .text_xs()
                .text_color(Theme::text_muted())
                .child(version_text),
        )
        .child(
            div()
                .id("btn-options-support-kofi")
                .mt(px(6.0))
                .px(px(18.0))
                .py(px(9.0))
                .rounded(px(9.0))
                .bg(Theme::primary_indigo())
                .hover(|s| s.bg(Theme::primary_indigo_hover()))
                .cursor_pointer()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(gpui::white())
                .on_click(|_, _, _| {
                    open_external_url("https://ko-fi.com/valnahrok");
                })
                .child(s.options_info_support_btn),
        )
}

