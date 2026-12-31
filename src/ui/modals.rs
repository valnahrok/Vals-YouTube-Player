use crate::assets::icon;
use crate::i18n::{tr, video_count_label};
use crate::models::AppLanguage;
use crate::theme::Theme;
use crate::ui::{ActiveModal, AppView};
use crate::updater::{CURRENT_VERSION, UpdateReleaseInfo, format_bytes_mb, localized_release_notes};
use gpui::{
    Context, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, deferred, div, prelude::*, px,
};

fn render_folder_selector(
    app: &AppView,
    label: &'static str,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    let lang = app.lang();
    let selected_id = app.modal_folder_id.as_deref();
    let dropdown_open = app.modal_folder_dropdown_open;
    let folders = app.library.folders.clone();
    let no_folder_lbl = tr(lang, "Kein Ordner", "No folder");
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
                .child(tr(
                    lang,
                    "Noch keine Ordner angelegt – erstelle Ordner in der linken Seitenleiste.",
                    "No folders yet – create folders in the left sidebar.",
                ))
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
                                            gpui::transparent_black().into()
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
                                .children(folders.into_iter().map(|folder| {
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
                                            gpui::transparent_black().into()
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
                                                        .child(folder.name),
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
) -> gpui::AnyElement {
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
                                .child(icon("icons/trash.svg", 13.0, gpui::white().into()))
                                .child(confirm_label),
                        ),
                ),
        )
        .into_any_element()
}

pub fn render_modal_overlay(app: &AppView, cx: &mut Context<AppView>) -> Option<gpui::AnyElement> {
    let modal = app.active_modal.as_ref()?;
    let lang = app.lang();
    let is_busy = app.busy_label.is_some();

    if matches!(modal, ActiveModal::UpdateNotes)
        && let Some(info) = app.update_available.as_ref()
    {
        return Some(render_update_notes_modal(app, info, lang, cx));
    }

    if matches!(modal, ActiveModal::ConfirmClearHistory) {
        return Some(render_confirm_delete_modal(
            ConfirmDeleteModalArgs {
                title: tr(lang, "Verlauf wirklich leeren?", "Clear watch history?"),
                subtitle: tr(
                    lang,
                    "Alle Einträge im Verlauf werden entfernt.",
                    "All watch history entries will be removed.",
                ),
                item_name: tr(lang, "Wiedergabeverlauf", "Watch History").to_string(),
                detail_text: tr(
                    lang,
                    "Deine Playlisten, der Geschaut-Status und deine gesamte Wiedergabezeit-Statistik bleiben dabei erhalten.",
                    "Your playlists, watched status, and lifetime watch-time statistics will remain intact.",
                )
                .to_string(),
                confirm_id: "modal-confirm-clear-history",
                confirm_label: tr(lang, "Verlauf leeren", "Clear history"),
                cancel_label: tr(lang, "Abbrechen", "Cancel"),
            },
            cx,
        ));
    }

    if let ActiveModal::ConfirmDeletePlaylist {
        playlist_name,
        video_count,
        ..
    } = modal
    {
        let count_label = video_count_label(lang, *video_count);
        let detail = match lang {
            AppLanguage::De => format!(
                "Enthält {} und wird dauerhaft aus deiner Sammlung entfernt.",
                count_label
            ),
            AppLanguage::En => format!(
                "Contains {} and will be permanently removed from your collection.",
                count_label
            ),
        };
        return Some(render_confirm_delete_modal(
            ConfirmDeleteModalArgs {
                title: tr(lang, "Playlist wirklich löschen?", "Delete playlist?"),
                subtitle: tr(
                    lang,
                    "Diese Aktion kann nicht rückgängig gemacht werden.",
                    "This action cannot be undone.",
                ),
                item_name: playlist_name.clone(),
                detail_text: detail,
                confirm_id: "modal-confirm-delete",
                confirm_label: tr(lang, "Endgültig löschen", "Delete permanently"),
                cancel_label: tr(lang, "Abbrechen", "Cancel"),
            },
            cx,
        ));
    }

    if let ActiveModal::ConfirmDeleteFolder {
        folder_name,
        playlist_count,
        ..
    } = modal
    {
        let detail = match (lang, *playlist_count) {
            (AppLanguage::De, 0) => "Der Ordner ist leer und wird entfernt.".to_string(),
            (AppLanguage::De, 1) => "Die enthaltene Playlist bleibt erhalten und ist weiterhin unter „Alle Playlisten“ sichtbar.".to_string(),
            (AppLanguage::De, n) => format!(
                "Alle {} Playlisten bleiben erhalten und sind weiterhin unter „Alle Playlisten“ sichtbar.",
                n
            ),
            (AppLanguage::En, 0) => "This folder is empty and will be removed.".to_string(),
            (AppLanguage::En, 1) => "The playlist inside will be kept and remains visible under \"All Playlists\".".to_string(),
            (AppLanguage::En, n) => format!(
                "All {} playlists inside will be kept and remain visible under \"All Playlists\".",
                n
            ),
        };
        return Some(render_confirm_delete_modal(
            ConfirmDeleteModalArgs {
                title: tr(lang, "Ordner wirklich löschen?", "Delete folder?"),
                subtitle: tr(
                    lang,
                    "Deine Playlisten gehen dabei nicht verloren.",
                    "Your playlists will not be deleted.",
                ),
                item_name: folder_name.clone(),
                detail_text: detail,
                confirm_id: "modal-confirm-delete-folder",
                confirm_label: tr(lang, "Ordner löschen", "Delete folder"),
                cancel_label: tr(lang, "Abbrechen", "Cancel"),
            },
            cx,
        ));
    }

    let (title, subtitle, primary_label, show_second_input, show_paste_btn, folder_picker_label) =
        match modal {
            ActiveModal::CreatePlaylist => (
                tr(lang, "Neue Playlist erstellen", "Create New Playlist"),
                tr(
                    lang,
                    "Lege deine eigene Sammlung an und füge beliebige YouTube-Videos hinzu.",
                    "Create your own collection and add any YouTube videos.",
                ),
                tr(lang, "Playlist erstellen", "Create Playlist"),
                true,
                false,
                Some(tr(lang, "Ordner (optional)", "Folder (optional)")),
            ),
            ActiveModal::ImportYoutubePlaylist => (
                tr(lang, "YouTube-Playlist importieren", "Import YouTube Playlist"),
                tr(
                    lang,
                    "Füge eine öffentliche oder nicht gelistete YouTube-Playlist-URL (oder ID wie PL...) ein.",
                    "Paste a public or unlisted YouTube playlist URL (or ID like PL...).",
                ),
                if is_busy {
                    tr(lang, "Importiere...", "Importing...")
                } else {
                    tr(lang, "Importieren", "Import")
                },
                false,
                true,
                Some(tr(lang, "Ordner (optional)", "Folder (optional)")),
            ),
            ActiveModal::AddVideo { .. } => (
                tr(lang, "Video zur Playlist hinzufügen", "Add Video to Playlist"),
                tr(
                    lang,
                    "Füge einen YouTube-Link (watch?v=..., youtu.be/..., shorts/...) oder eine Video-ID ein.",
                    "Paste a YouTube link (watch?v=..., youtu.be/..., shorts/...) or video ID.",
                ),
                if is_busy {
                    tr(lang, "Lade Video...", "Loading video...")
                } else {
                    tr(lang, "Hinzufügen", "Add")
                },
                false,
                true,
                None,
            ),
            ActiveModal::EditPlaylist { .. } => (
                tr(lang, "Playlist bearbeiten", "Edit Playlist"),
                tr(
                    lang,
                    "Ändere den Namen oder ordne diese Playlist einem Ordner zu.",
                    "Rename this playlist or assign it to a folder.",
                ),
                tr(lang, "Speichern", "Save"),
                false,
                false,
                Some(tr(lang, "Ordner", "Folder")),
            ),
            ActiveModal::CreateFolder => (
                tr(lang, "Neuen Ordner erstellen", "Create New Folder"),
                tr(
                    lang,
                    "Ordne deine Playlisten übersichtlich in eigenen Ordnern.",
                    "Organize your playlists neatly into custom folders.",
                ),
                tr(lang, "Ordner erstellen", "Create Folder"),
                false,
                false,
                None,
            ),
            ActiveModal::RenameFolder { .. } => (
                tr(lang, "Ordner umbenennen", "Rename Folder"),
                tr(
                    lang,
                    "Gib einen neuen Namen für diesen Ordner ein.",
                    "Enter a new name for this folder.",
                ),
                tr(lang, "Speichern", "Save"),
                false,
                false,
                None,
            ),
            ActiveModal::EditUserName => (
                tr(lang, "Dein Anzeigename", "Your Display Name"),
                tr(
                    lang,
                    "Dieser Name wird zur persönlichen Begrüßung auf deinem Dashboard angezeigt. Leer lassen zum Entfernen.",
                    "This name is shown in your personal Dashboard greeting. Leave empty to clear.",
                ),
                tr(lang, "Speichern", "Save"),
                false,
                false,
                None,
            ),
            ActiveModal::ConfirmDeletePlaylist { .. }
            | ActiveModal::ConfirmDeleteFolder { .. }
            | ActiveModal::ConfirmClearHistory
            | ActiveModal::UpdateNotes => unreachable!(),
        };

    let use_indigo = matches!(
        modal,
        ActiveModal::CreatePlaylist
            | ActiveModal::EditPlaylist { .. }
            | ActiveModal::CreateFolder
            | ActiveModal::RenameFolder { .. }
            | ActiveModal::EditUserName
    );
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
                                            .child(match modal {
                                                ActiveModal::CreatePlaylist
                                                | ActiveModal::EditPlaylist { .. }
                                                | ActiveModal::EditUserName => "Name",
                                                ActiveModal::CreateFolder
                                                | ActiveModal::RenameFolder { .. } => {
                                                    tr(lang, "Ordnername", "Folder name")
                                                }
                                                ActiveModal::ImportYoutubePlaylist => tr(
                                                    lang,
                                                    "YouTube-Playlist URL oder ID",
                                                    "YouTube playlist URL or ID",
                                                ),
                                                ActiveModal::AddVideo { .. } => tr(
                                                    lang,
                                                    "YouTube-Video URL oder ID",
                                                    "YouTube video URL or ID",
                                                ),
                                                ActiveModal::ConfirmDeletePlaylist { .. }
                                                | ActiveModal::ConfirmDeleteFolder { .. }
                                                | ActiveModal::ConfirmClearHistory
                                                | ActiveModal::UpdateNotes => "",
                                            }),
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
                                                .child(tr(
                                                    lang,
                                                    "Aus Zwischenablage einfügen",
                                                    "Paste from clipboard",
                                                )),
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
                                        .child(tr(
                                            lang,
                                            "Beschreibung (optional)",
                                            "Description (optional)",
                                        )),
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
                                    .child(tr(lang, "Abbrechen", "Cancel")),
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

fn render_update_notes_modal(
    app: &AppView,
    info: &UpdateReleaseInfo,
    lang: AppLanguage,
    cx: &mut Context<AppView>,
) -> gpui::AnyElement {
    let downloading = app.update_downloading;
    let size_label = format_bytes_mb(info.installer_size);
    let has_checksum = info.checksums_url.is_some();
    let header_title = match lang {
        AppLanguage::De => format!("Update v{} verfügbar", info.version),
        AppLanguage::En => format!("Update v{} available", info.version),
    };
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
                                .child(tr(lang, "Neuerungen (Release Notes)", "What's New (Release Notes)")),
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
                                        .child(tr(
                                            lang,
                                            "Für dieses Release wurden keine detaillierten Release Notes hinterlegt.",
                                            "No detailed release notes were provided for this release.",
                                        ))
                                        .into_any_element()
                                } else {
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(6.0))
                                        .children(notes_lines.into_iter().map(|line| {
                                            if let Some(heading) = line.strip_prefix("### ")
                                                .or_else(|| line.strip_prefix("## "))
                                                .or_else(|| line.strip_prefix("# "))
                                            {
                                                div()
                                                    .pt(px(4.0))
                                                    .text_xs()
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(Theme::text_primary())
                                                    .child(heading.trim().replace("**", ""))
                                                    .into_any_element()
                                            } else if let Some(bullet) = line
                                                .strip_prefix("- ")
                                                .or_else(|| line.strip_prefix("* "))
                                                .or_else(|| line.strip_prefix("• "))
                                            {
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
                                                            .child(
                                                                bullet
                                                                    .trim()
                                                                    .replace("**", "")
                                                                    .replace('`', ""),
                                                            ),
                                                    )
                                                    .into_any_element()
                                            } else {
                                                div()
                                                    .text_xs()
                                                    .text_color(Theme::text_secondary())
                                                    .child(line.replace("**", "").replace('`', ""))
                                                    .into_any_element()
                                            }
                                        }))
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
                            .child(tr(
                                lang,
                                "Lade Update herunter und prüfe Integrität... Die App startet danach automatisch neu.",
                                "Downloading update and verifying integrity... The app will restart automatically afterwards.",
                            )),
                    )
                })
                // Footer Buttons
                .child(
                    div()
                        .pt(px(4.0))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(Theme::text_muted())
                                .child(tr(
                                    lang,
                                    "Deine Playlisten bleiben unverändert erhalten.",
                                    "Your playlists and settings remain untouched.",
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .id("modal-update-later")
                                        .px(px(15.0))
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
                                        .child(tr(lang, "Später", "Later")),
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
                                        .child(icon(
                                            "icons/download.svg",
                                            13.0,
                                            gpui::white().into(),
                                        ))
                                        .child(if downloading {
                                            tr(lang, "Installiere...", "Installing...")
                                        } else {
                                            tr(
                                                lang,
                                                "Aktualisieren & neu starten",
                                                "Update & Restart",
                                            )
                                        }),
                                ),
                        ),
                ),
        )
        .into_any_element()
}

