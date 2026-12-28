//! Native GPUI text input field with UTF-8 cursor editing, clipboard ops,
//! password masking toggle, Enter submit, and optional multiline mode.

use gpui::{Context, FocusHandle, KeyDownEvent, SharedString, Window, div, prelude::*, px};

use crate::ui::theme::DesktopTheme;

/// Editable text field state owned by a parent GPUI view.
#[derive(Debug, Clone)]
pub struct TextField {
    pub value: String,
    pub placeholder: String,
    pub masked: bool,
    pub multiline: bool,
    pub cursor: usize,
    pub selected_all: bool,
    pub focus_handle: FocusHandle,
}

impl TextField {
    /// Create a single-line text field with its own GPUI [`FocusHandle`].
    pub fn new<V: 'static>(
        placeholder: impl Into<String>,
        masked: bool,
        cx: &mut Context<V>,
    ) -> Self {
        Self {
            value: String::new(),
            placeholder: placeholder.into(),
            masked,
            multiline: false,
            cursor: 0,
            selected_all: false,
            focus_handle: cx.focus_handle(),
        }
    }

    /// Create a multiline text area (for annotations, AO3 cookies, notes).
    pub fn new_multiline<V: 'static>(placeholder: impl Into<String>, cx: &mut Context<V>) -> Self {
        let mut f = Self::new(placeholder, false, cx);
        f.multiline = true;
        f
    }

    /// Replace value safely and move cursor to the end.
    pub fn set_value(&mut self, next: impl Into<String>) {
        self.value = next.into();
        self.cursor = self.value.chars().count();
        self.selected_all = false;
    }

    /// Clear text and reset cursor.
    pub fn clear(&mut self) {
        self.value.clear();
        self.cursor = 0;
        self.selected_all = false;
    }

    /// Handle a GPUI [`KeyDownEvent`]; returns `true` when submitted (`Enter`, or `Ctrl+Enter` when multiline).
    pub fn handle_key_down(&mut self, event: &KeyDownEvent, cx: &mut gpui::App) -> bool {
        let key = event.keystroke.key.as_str();
        let ctrl = event.keystroke.modifiers.control;
        let alt = event.keystroke.modifiers.alt;
        let char_len = self.value.chars().count();
        self.cursor = self.cursor.min(char_len);

        if ctrl && (key == "a" || key == "A") {
            self.selected_all = !self.value.is_empty();
            return false;
        }
        if ctrl && (key == "c" || key == "C") {
            if !self.masked && !self.value.is_empty() {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(self.value.clone()));
            }
            return false;
        }
        if ctrl && (key == "x" || key == "X") {
            if !self.masked && !self.value.is_empty() {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(self.value.clone()));
                self.clear();
            }
            return false;
        }
        if ctrl && (key == "v" || key == "V") {
            if let Some(item) = cx.read_from_clipboard()
                && let Some(text) = item.text()
            {
                let clean: String = if self.multiline {
                    text.replace('\r', "")
                } else {
                    text.chars().filter(|c| *c != '\n' && *c != '\r').collect()
                };
                if self.selected_all {
                    self.clear();
                }
                self.insert_str_at_cursor(&clean);
            }
            return false;
        }
        if ctrl && (key == "u" || key == "U") {
            self.clear();
            return false;
        }
        if ctrl && key == "enter" && self.multiline {
            return true;
        }

        match key {
            "enter" => {
                if self.multiline {
                    if self.selected_all {
                        self.clear();
                    }
                    self.insert_str_at_cursor("\n");
                    false
                } else {
                    true
                }
            }
            "left" => {
                self.selected_all = false;
                self.cursor = self.cursor.saturating_sub(1);
                false
            }
            "right" => {
                self.selected_all = false;
                self.cursor = (self.cursor + 1).min(char_len);
                false
            }
            "home" => {
                self.selected_all = false;
                self.cursor = 0;
                false
            }
            "end" => {
                self.selected_all = false;
                self.cursor = char_len;
                false
            }
            "backspace" => {
                if self.selected_all {
                    self.clear();
                } else if self.cursor > 0 {
                    self.delete_char_at(self.cursor - 1);
                    self.cursor -= 1;
                }
                false
            }
            "delete" => {
                if self.selected_all {
                    self.clear();
                } else if self.cursor < char_len {
                    self.delete_char_at(self.cursor);
                }
                false
            }
            "space" => {
                if self.selected_all {
                    self.clear();
                }
                self.insert_str_at_cursor(" ");
                false
            }
            _ => {
                if !ctrl
                    && !alt
                    && let Some(ref ch) = event.keystroke.key_char
                {
                    if self.selected_all {
                        self.clear();
                    }
                    self.insert_str_at_cursor(ch);
                }
                false
            }
        }
    }

    fn byte_index(&self, char_idx: usize) -> usize {
        self.value
            .char_indices()
            .nth(char_idx)
            .map(|(b, _)| b)
            .unwrap_or(self.value.len())
    }

    fn insert_str_at_cursor(&mut self, s: &str) {
        let byte_pos = self.byte_index(self.cursor);
        self.value.insert_str(byte_pos, s);
        self.cursor += s.chars().count();
    }

    fn delete_char_at(&mut self, char_idx: usize) {
        let start = self.byte_index(char_idx);
        let end = self.byte_index(char_idx + 1);
        if start < end {
            self.value.drain(start..end);
        }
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
        let is_placeholder = self.value.is_empty();
        let fh = self.focus_handle.clone();
        let radius = if pill && !self.multiline { 999.0 } else { 10.0 };

        let text = if is_placeholder {
            if focused {
                format!("▏{}", self.placeholder)
            } else {
                self.placeholder.clone()
            }
        } else {
            let masked_str;
            let src = if self.masked {
                masked_str = "•".repeat(self.value.chars().count());
                masked_str.as_str()
            } else {
                self.value.as_str()
            };
            if focused {
                let c = self.cursor.min(src.chars().count());
                let byte_pos = src
                    .char_indices()
                    .nth(c)
                    .map(|(b, _)| b)
                    .unwrap_or(src.len());
                format!("{}▏{}", &src[..byte_pos], &src[byte_pos..])
            } else {
                src.to_owned()
            }
        };

        let mut el = div()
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
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .px(px(14.0))
            .py(px(8.0))
            .rounded(px(radius))
            .bg(if self.selected_all && focused {
                t.secondary_container
            } else {
                t.surface_container
            })
            .border_1()
            .border_color(if focused {
                t.primary
            } else {
                t.outline_variant
            })
            .text_sm()
            .text_color(if is_placeholder {
                t.on_surface_variant
            } else {
                t.on_surface
            })
            .cursor_text();

        if self.multiline {
            el = el.min_h(px(88.0)).items_start();
        } else {
            el = el.min_h(px(38.0)).items_center().whitespace_nowrap();
        }
        el.child(SharedString::from(text))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn utf8_char_boundary_slicing_matches_expected() {
        let s = "olá日本語";
        let pos = s.char_indices().nth(3).map(|(b, _)| b).unwrap_or(s.len());
        assert_eq!(&s[..pos], "olá");
        assert_eq!(&s[pos..], "日本語");
    }
}
