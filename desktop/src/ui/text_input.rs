//! Lightweight native GPUI text input field (supports typing, backspace,
//! clipboard paste, password masking, Enter submit, and Escape blur).

use gpui::{Context, FocusHandle, KeyDownEvent, SharedString, Window, div, prelude::*, px};

use crate::ui::theme::DesktopTheme;

/// Editable text field state owned by a parent GPUI view.
#[derive(Debug, Clone)]
pub struct TextField {
    pub value: String,
    pub placeholder: String,
    pub masked: bool,
    pub focus_handle: FocusHandle,
}

impl TextField {
    /// Create a new text field with its own GPUI [`FocusHandle`].
    pub fn new<V: 'static>(
        placeholder: impl Into<String>,
        masked: bool,
        cx: &mut Context<V>,
    ) -> Self {
        Self {
            value: String::new(),
            placeholder: placeholder.into(),
            masked,
            focus_handle: cx.focus_handle(),
        }
    }

    /// Handle a GPUI [`KeyDownEvent`]; returns `true` if Enter was pressed (submit).
    pub fn handle_key_down(&mut self, event: &KeyDownEvent, cx: &mut gpui::App) -> bool {
        let key = event.keystroke.key.as_str();
        let ctrl = event.keystroke.modifiers.control;
        if ctrl && (key == "v" || key == "V") {
            if let Some(item) = cx.read_from_clipboard()
                && let Some(text) = item.text()
            {
                let clean: String = text.chars().filter(|c| *c != '\n' && *c != '\r').collect();
                self.value.push_str(&clean);
            }
            return false;
        }
        if ctrl && (key == "u" || key == "U") {
            self.value.clear();
            return false;
        }
        match key {
            "enter" => return true,
            "backspace" => {
                self.value.pop();
            }
            "space" => {
                self.value.push(' ');
            }
            _ => {
                if !ctrl
                    && !event.keystroke.modifiers.alt
                    && let Some(ref ch) = event.keystroke.key_char
                {
                    self.value.push_str(ch);
                }
            }
        }
        false
    }

    /// Render the field as a styled M3 outlined/pill text box.
    pub fn render_box<V: 'static>(
        &self,
        id: impl Into<SharedString>,
        pill: bool,
        window: &Window,
        t: DesktopTheme,
        on_key: impl Fn(&mut V, &KeyDownEvent, &mut Window, &mut Context<V>) + 'static,
        cx: &mut Context<V>,
    ) -> impl IntoElement {
        let focused = self.focus_handle.is_focused(window);
        let display = if self.value.is_empty() {
            self.placeholder.clone()
        } else if self.masked {
            "•".repeat(self.value.chars().count())
        } else {
            self.value.clone()
        };
        let is_placeholder = self.value.is_empty();
        let fh = self.focus_handle.clone();
        let radius = if pill { 999.0 } else { 10.0 };

        div()
            .id(id.into())
            .track_focus(&self.focus_handle)
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |_this, _, window, cx| {
                    window.focus(&fh);
                    cx.notify();
                }),
            )
            .on_key_down(cx.listener(on_key))
            .flex()
            .items_center()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .min_h(px(38.0))
            .px(px(14.0))
            .py(px(6.0))
            .rounded(px(radius))
            .bg(t.surface_container)
            .border_1()
            .border_color(if focused { t.primary } else { t.outline_variant })
            .text_sm()
            .text_color(if is_placeholder {
                t.on_surface_variant
            } else {
                t.on_surface
            })
            .cursor_text()
            .child(SharedString::from(if focused && !is_placeholder {
                format!("{display}▏")
            } else if focused {
                format!("▏{display}")
            } else {
                display
            }))
    }
}
