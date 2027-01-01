use crate::theme::Theme;
use gpui::{
    ClipboardItem, Context, DispatchPhase, EventEmitter, FocusHandle, Focusable, Font,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ParentElement, Pixels, Render, SharedString, Styled, TextRun, Window, canvas,
    div, prelude::FluentBuilder, px,
};
use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

#[derive(Debug, Clone)]
pub enum TextInputEvent {
    Submit,
    Cancel,
    Changed,
}

/// Lightweight single-line GPUI text input supporting cursor positioning, mouse drag selection,
/// keyboard navigation/shortcuts (Ctrl+A/C/V/X), and UTF-8 char-boundary safety.
pub struct TextInput {
    pub value: String,
    pub placeholder: SharedString,
    pub focus_handle: FocusHandle,
    pub use_indigo_accent: bool,
    cursor_byte: usize,
    selection_anchor: Option<usize>,
    dragging: bool,
    last_layout: Rc<RefCell<Option<(f32, Pixels, Font)>>>,
}

impl EventEmitter<TextInputEvent> for TextInput {}

impl Focusable for TextInput {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl TextInput {
    pub fn new(placeholder: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Self {
            value: String::new(),
            placeholder: placeholder.into(),
            focus_handle: cx.focus_handle(),
            use_indigo_accent: false,
            cursor_byte: 0,
            selection_anchor: None,
            dragging: false,
            last_layout: Rc::new(RefCell::new(None)),
        }
    }

    pub fn set_value(&mut self, value: impl Into<String>, cx: &mut Context<Self>) {
        self.value = value.into();
        self.cursor_byte = self.value.len();
        self.selection_anchor = None;
        self.dragging = false;
        cx.notify();
    }

    pub fn text(&self) -> &str {
        &self.value
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.value.clear();
        self.cursor_byte = 0;
        self.selection_anchor = None;
        self.dragging = false;
        cx.notify();
    }

    fn selection_range(&self) -> Option<Range<usize>> {
        let anchor = self.selection_anchor?.min(self.value.len());
        let cursor = self.cursor_byte.min(self.value.len());
        if anchor == cursor {
            None
        } else {
            Some(anchor.min(cursor)..anchor.max(cursor))
        }
    }

    fn delete_selection(&mut self) -> bool {
        let Some(range) = self.selection_range() else {
            self.selection_anchor = None;
            return false;
        };
        self.value.drain(range.clone());
        self.cursor_byte = range.start;
        self.selection_anchor = None;
        true
    }

    fn byte_index_for_x(&self, mouse_x: Pixels, window: &Window) -> usize {
        if self.value.is_empty() {
            return 0;
        }
        let Some((origin_x, font_size, font)) = self.last_layout.borrow().clone() else {
            return self.value.len();
        };
        let rel_x = px((f32::from(mouse_x) - origin_x).max(0.0));
        let run = TextRun {
            len: self.value.len(),
            font,
            color: Theme::text_primary(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let shaped = window.text_system().shape_line(
            SharedString::from(self.value.clone()),
            font_size,
            &[run],
            None,
        );
        let mut idx = shaped.closest_index_for_x(rel_x).min(self.value.len());
        while idx > 0 && !self.value.is_char_boundary(idx) {
            idx -= 1;
        }
        idx
    }

    fn update_drag_selection(&mut self, mouse_x: Pixels, window: &Window, cx: &mut Context<Self>) {
        let next = self.byte_index_for_x(mouse_x, window);
        if self.cursor_byte != next {
            self.cursor_byte = next;
            cx.notify();
        }
    }

    fn finish_drag(&mut self, cx: &mut Context<Self>) {
        if self.dragging {
            self.dragging = false;
            if self.selection_anchor == Some(self.cursor_byte) {
                self.selection_anchor = None;
            }
            cx.notify();
        }
    }

    pub fn paste_from_clipboard(&mut self, cx: &mut Context<Self>) {
        if let Some(item) = cx.read_from_clipboard()
            && let Some(text) = item.text()
        {
            let cleaned = text.replace(['\r', '\n'], " ");
            self.insert_str(&cleaned);
            cx.emit(TextInputEvent::Changed);
            cx.notify();
        }
    }

    fn insert_str(&mut self, text: &str) {
        self.delete_selection();
        let pos = self.cursor_byte.min(self.value.len());
        self.value.insert_str(pos, text);
        self.cursor_byte = pos + text.len();
    }

    fn prev_char_boundary(&self, idx: usize) -> usize {
        if idx == 0 {
            return 0;
        }
        let mut i = idx.min(self.value.len()) - 1;
        while i > 0 && !self.value.is_char_boundary(i) {
            i -= 1;
        }
        i
    }

    fn next_char_boundary(&self, idx: usize) -> usize {
        let len = self.value.len();
        if idx >= len {
            return len;
        }
        let mut i = idx + 1;
        while i < len && !self.value.is_char_boundary(i) {
            i += 1;
        }
        i
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let ctrl = event.keystroke.modifiers.control || event.keystroke.modifiers.platform;
        let shift = event.keystroke.modifiers.shift;

        if ctrl {
            match key {
                "v" | "V" => {
                    self.paste_from_clipboard(cx);
                    return;
                }
                "a" | "A" => {
                    if !self.value.is_empty() {
                        self.selection_anchor = Some(0);
                        self.cursor_byte = self.value.len();
                        cx.notify();
                    }
                    return;
                }
                "c" | "C" => {
                    if let Some(range) = self.selection_range() {
                        cx.write_to_clipboard(ClipboardItem::new_string(
                            self.value[range].to_string(),
                        ));
                    } else if !self.value.is_empty() {
                        cx.write_to_clipboard(ClipboardItem::new_string(self.value.clone()));
                    }
                    return;
                }
                "x" | "X" => {
                    if let Some(range) = self.selection_range() {
                        cx.write_to_clipboard(ClipboardItem::new_string(
                            self.value[range].to_string(),
                        ));
                        self.delete_selection();
                        cx.emit(TextInputEvent::Changed);
                        cx.notify();
                    } else if !self.value.is_empty() {
                        cx.write_to_clipboard(ClipboardItem::new_string(self.value.clone()));
                        self.value.clear();
                        self.cursor_byte = 0;
                        self.selection_anchor = None;
                        cx.emit(TextInputEvent::Changed);
                        cx.notify();
                    }
                    return;
                }
                "backspace" => {
                    self.value.clear();
                    self.cursor_byte = 0;
                    self.selection_anchor = None;
                    cx.emit(TextInputEvent::Changed);
                    cx.notify();
                    return;
                }
                _ => return,
            }
        }

        match key {
            "enter" => {
                cx.emit(TextInputEvent::Submit);
                return;
            }
            "escape" => {
                cx.emit(TextInputEvent::Cancel);
                return;
            }
            "backspace" => {
                if !self.delete_selection() && self.cursor_byte > 0 {
                    let prev = self.prev_char_boundary(self.cursor_byte);
                    self.value.drain(prev..self.cursor_byte);
                    self.cursor_byte = prev;
                }
                cx.emit(TextInputEvent::Changed);
                cx.notify();
                return;
            }
            "delete" => {
                if !self.delete_selection() && self.cursor_byte < self.value.len() {
                    let next = self.next_char_boundary(self.cursor_byte);
                    self.value.drain(self.cursor_byte..next);
                }
                cx.emit(TextInputEvent::Changed);
                cx.notify();
                return;
            }
            "left" => {
                if shift {
                    if self.selection_anchor.is_none() {
                        self.selection_anchor = Some(self.cursor_byte);
                    }
                    self.cursor_byte = self.prev_char_boundary(self.cursor_byte);
                } else if let Some(range) = self.selection_range() {
                    self.cursor_byte = range.start;
                    self.selection_anchor = None;
                } else {
                    self.selection_anchor = None;
                    self.cursor_byte = self.prev_char_boundary(self.cursor_byte);
                }
                cx.notify();
                return;
            }
            "right" => {
                if shift {
                    if self.selection_anchor.is_none() {
                        self.selection_anchor = Some(self.cursor_byte);
                    }
                    self.cursor_byte = self.next_char_boundary(self.cursor_byte);
                } else if let Some(range) = self.selection_range() {
                    self.cursor_byte = range.end;
                    self.selection_anchor = None;
                } else {
                    self.selection_anchor = None;
                    self.cursor_byte = self.next_char_boundary(self.cursor_byte);
                }
                cx.notify();
                return;
            }
            "home" => {
                if shift {
                    if self.selection_anchor.is_none() {
                        self.selection_anchor = Some(self.cursor_byte);
                    }
                } else {
                    self.selection_anchor = None;
                }
                self.cursor_byte = 0;
                cx.notify();
                return;
            }
            "end" => {
                if shift {
                    if self.selection_anchor.is_none() {
                        self.selection_anchor = Some(self.cursor_byte);
                    }
                } else {
                    self.selection_anchor = None;
                }
                self.cursor_byte = self.value.len();
                cx.notify();
                return;
            }
            "space" => {
                self.insert_str(" ");
                cx.emit(TextInputEvent::Changed);
                cx.notify();
                return;
            }
            _ => {}
        }

        if let Some(ch) = &event.keystroke.key_char
            && !ch.is_empty()
            && !ch.chars().all(|c| c.is_control())
        {
            self.insert_str(ch);
            cx.emit(TextInputEvent::Changed);
            cx.notify();
        }
    }
}

impl Render for TextInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_focused = self.focus_handle.is_focused(window);
        let focus_accent = if self.use_indigo_accent {
            Theme::primary_indigo()
        } else {
            Theme::accent()
        };
        let focus_accent_soft = if self.use_indigo_accent {
            Theme::primary_indigo_soft()
        } else {
            Theme::accent_soft()
        };
        let border_color = if is_focused {
            focus_accent
        } else {
            Theme::border_strong()
        };

        let is_empty = self.value.is_empty();
        let sel_range = self.selection_range();
        let cursor = self.cursor_byte.min(self.value.len());

        let layout_cell = self.last_layout.clone();
        let is_dragging = self.dragging;
        let weak_for_drag = cx.weak_entity();

        div()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, evt: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    window.focus(&this.focus_handle, cx);
                    if evt.click_count >= 2 && !this.value.is_empty() {
                        this.selection_anchor = Some(0);
                        this.cursor_byte = this.value.len();
                        this.dragging = false;
                        cx.notify();
                        return;
                    }
                    let idx = this.byte_index_for_x(evt.position.x, window);
                    if evt.modifiers.shift {
                        if this.selection_anchor.is_none() {
                            this.selection_anchor = Some(this.cursor_byte);
                        }
                        this.cursor_byte = idx;
                        this.dragging = true;
                    } else {
                        this.cursor_byte = idx;
                        this.selection_anchor = Some(idx);
                        this.dragging = true;
                    }
                    cx.notify();
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _evt: &MouseUpEvent, _window, cx| {
                    this.finish_drag(cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _evt: &MouseUpEvent, _window, cx| {
                    this.finish_drag(cx);
                }),
            )
            .w_full()
            .min_h(px(40.0))
            .px(px(12.0))
            .py(px(8.0))
            .rounded(px(10.0))
            .bg(Theme::bg_input())
            .border_1()
            .border_color(border_color)
            .flex()
            .items_center()
            .overflow_hidden()
            .cursor_text()
            .text_sm()
            // Window-global mouse capture while drag-selecting text so selection stays smooth
            // even if the cursor moves past the left/right edge of the input box.
            .when(is_dragging, |d| {
                d.child(
                    canvas(
                        |_, _, _| {},
                        move |_, _, window, _cx| {
                            let weak_move = weak_for_drag.clone();
                            window.on_mouse_event(
                                move |evt: &MouseMoveEvent, phase, window, cx| {
                                    if phase != DispatchPhase::Capture {
                                        return;
                                    }
                                    let _ = weak_move.update(cx, |this, cx| {
                                        if evt.pressed_button != Some(MouseButton::Left) {
                                            this.finish_drag(cx);
                                            return;
                                        }
                                        if this.dragging {
                                            this.update_drag_selection(evt.position.x, window, cx);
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
                                        this.finish_drag(cx);
                                    });
                                },
                            );
                        },
                    )
                    .absolute()
                    .size_0(),
                )
            })
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .child(
                        canvas(
                            move |bounds, window, _cx| {
                                let style = window.text_style();
                                let font_size = style.font_size.to_pixels(window.rem_size());
                                *layout_cell.borrow_mut() =
                                    Some((f32::from(bounds.origin.x), font_size, style.font()));
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
                    .child(if is_empty {
                        div()
                            .flex()
                            .items_center()
                            .w_full()
                            .child(
                                div()
                                    .w(px(2.0))
                                    .h(px(16.0))
                                    .mr(px(2.0))
                                    .rounded(px(1.0))
                                    .when(is_focused, |d| d.bg(focus_accent)),
                            )
                            .child(
                                div()
                                    .text_color(Theme::text_muted())
                                    .truncate()
                                    .child(self.placeholder.clone()),
                            )
                            .into_any_element()
                    } else if let Some(range) = sel_range {
                        let before = self.value[..range.start].to_string();
                        let selected = self.value[range.clone()].to_string();
                        let after = self.value[range.end..].to_string();
                        div()
                            .flex()
                            .items_center()
                            .whitespace_nowrap()
                            .text_color(Theme::text_primary())
                            .when(!before.is_empty(), |d| d.child(before))
                            .child(
                                div()
                                    .py(px(1.0))
                                    .rounded(px(3.0))
                                    .bg(focus_accent_soft)
                                    .text_color(Theme::text_primary())
                                    .child(selected),
                            )
                            .when(!after.is_empty(), |d| d.child(after))
                            .into_any_element()
                    } else {
                        let before = self.value[..cursor].to_string();
                        let after = self.value[cursor..].to_string();
                        div()
                            .flex()
                            .items_center()
                            .whitespace_nowrap()
                            .text_color(Theme::text_primary())
                            .child(before)
                            .child(
                                div()
                                    .relative()
                                    .w(px(0.0))
                                    .h(px(16.0))
                                    .when(is_focused, |d| {
                                        d.child(
                                            div()
                                                .absolute()
                                                .left(px(-1.0))
                                                .top_0()
                                                .w(px(2.0))
                                                .h(px(16.0))
                                                .rounded(px(1.0))
                                                .bg(focus_accent),
                                        )
                                    }),
                            )
                            .child(after)
                            .into_any_element()
                    }),
            )
    }
}
