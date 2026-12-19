//! Plain-text editing and caret geometry.

use std::borrow::Cow;
use std::ops::Range;
use std::rc::Rc;

use rugkit_layout::Insets;
use rugkit_reactive::Signal;
use rugkit_render::{Color, Painter, Point, Rect, TextStyle, TextSystem};

use crate::theme::Theme;

/// State for an editable plain-text input node.
pub(crate) struct TextInputState {
    pub value: Signal<String>,
    pub placeholder: String,
    pub style: TextStyle,
    /// Caret position as a UTF-8 byte offset into `value`.
    pub cursor: usize,
    /// Selection anchor as a UTF-8 byte offset into `value`.
    pub anchor: usize,
    /// Active IME composition text and optional highlighted clause byte range.
    pub preedit: Option<(String, Option<(usize, usize)>)>,
    pub on_submit: Option<Rc<dyn Fn(String)>>,
    /// Caret rectangle in the node's paint coordinates (updated on paint).
    pub cursor_rect: Rect,
    pub multiline: bool,
    pub scroll_x: f64,
    pub scroll_y: f64,
    pub preferred_x: Option<f64>,
}

impl TextInputState {
    pub fn selection(&self, text: &str) -> (usize, usize) {
        let c = clamp_boundary(text, self.cursor);
        let a = clamp_boundary(text, self.anchor);
        (a.min(c), a.max(c))
    }

    pub fn selected_text(&self) -> String {
        self.value.with_untracked(|text| {
            let (s, e) = self.selection(text);
            text[s..e].to_owned()
        })
    }

    pub fn insert_text(&mut self, insert: &str) {
        self.preferred_x = None;
        let insert = normalize_text(insert, self.multiline);
        let mut next_cursor = 0;
        self.value.update(|text| {
            let (s, e) = self.selection(text);
            text.replace_range(s..e, &insert);
            next_cursor = s + insert.len();
        });
        self.cursor = next_cursor;
        self.anchor = next_cursor;
    }

    pub fn set_value(&mut self, new_value: String) {
        self.preferred_x = None;
        let new_value = normalize_text(&new_value, self.multiline);
        let len = new_value.len();
        self.value.set(new_value.into_owned());
        self.cursor = len;
        self.anchor = len;
        self.preedit = None;
    }

    pub fn set_preedit(&mut self, text: &str, range: Option<(usize, usize)>) {
        self.preedit = (!text.is_empty()).then(|| (text.to_owned(), range));
    }

    pub fn backspace(&mut self) {
        self.preferred_x = None;
        let mut next_cursor = self.cursor;
        self.value.update(|text| {
            let (s, e) = self.selection(text);
            if s != e {
                text.replace_range(s..e, "");
                next_cursor = s;
            } else if s > 0 {
                let prev = prev_char_boundary(text, s);
                text.replace_range(prev..s, "");
                next_cursor = prev;
            }
        });
        self.cursor = next_cursor;
        self.anchor = next_cursor;
    }

    pub fn delete_forward(&mut self) {
        self.preferred_x = None;
        let mut next_cursor = self.cursor;
        self.value.update(|text| {
            let (s, e) = self.selection(text);
            if s != e {
                text.replace_range(s..e, "");
                next_cursor = s;
            } else if e < text.len() {
                let next = next_char_boundary(text, e);
                text.replace_range(e..next, "");
                next_cursor = e;
            }
        });
        self.cursor = next_cursor;
        self.anchor = next_cursor;
    }

    pub fn move_left(&mut self, extend: bool) {
        self.preferred_x = None;
        let (cursor, anchor) = self.value.with_untracked(|text| {
            let (s, e) = self.selection(text);
            if !extend && s != e {
                (s, s)
            } else {
                let c = prev_char_boundary(text, clamp_boundary(text, self.cursor));
                (
                    c,
                    if extend {
                        clamp_boundary(text, self.anchor)
                    } else {
                        c
                    },
                )
            }
        });
        self.cursor = cursor;
        self.anchor = anchor;
    }

    pub fn move_right(&mut self, extend: bool) {
        self.preferred_x = None;
        let (cursor, anchor) = self.value.with_untracked(|text| {
            let (s, e) = self.selection(text);
            if !extend && s != e {
                (e, e)
            } else {
                let c = next_char_boundary(text, clamp_boundary(text, self.cursor));
                (
                    c,
                    if extend {
                        clamp_boundary(text, self.anchor)
                    } else {
                        c
                    },
                )
            }
        });
        self.cursor = cursor;
        self.anchor = anchor;
    }

    pub fn move_line_edge(&mut self, end: bool, extend: bool) {
        let cursor = self.value.with_untracked(|text| {
            let cursor = clamp_boundary(text, self.cursor);
            let (_, start, line) = line_at_byte(text, cursor, self.multiline);
            if end { start + line.len() } else { start }
        });
        self.set_cursor(cursor, extend);
    }

    pub fn move_vertical(&mut self, down: bool, extend: bool, shapes: &mut TextSystem, scale: f64) {
        if !self.multiline {
            return;
        }
        let previous_x = self.preferred_x;
        let (target, preferred_x) = self.value.with_untracked(|text| {
            let current = clamp_boundary(text, self.cursor);
            let (row, start, line) = line_at_byte(text, current, true);
            let x = previous_x.unwrap_or_else(|| {
                shapes.text_x_for_byte(line, current - start, &self.style, scale)
            });
            let target = if down {
                row.checked_add(1)
            } else {
                row.checked_sub(1)
            };
            let target = target.and_then(|row| lines(text, true).nth(row));
            let target = target.map_or(current, |(start, line)| {
                start + shapes.text_byte_for_x(line, x, &self.style, scale)
            });
            (target, x)
        });
        self.set_cursor(target, extend);
        self.preferred_x = Some(preferred_x);
    }

    pub fn place_cursor(
        &mut self,
        point: Point,
        inner: Rect,
        extend: bool,
        shapes: &mut TextSystem,
        scale: f64,
    ) {
        let origin = self.origin(inner);
        let cursor = self.value.with_untracked(|text| {
            let row = ((point.y - origin.y) / self.line_height()).floor().max(0.0) as usize;
            let Some((start, line)) = lines(text, self.multiline).nth(row) else {
                return text.len();
            };
            let line = normalize_text(line, self.multiline);
            start + shapes.text_byte_for_x(&line, point.x - origin.x, &self.style, scale)
        });
        self.preedit = None;
        self.set_cursor(cursor, extend);
    }

    fn set_cursor(&mut self, cursor: usize, extend: bool) {
        self.preferred_x = None;
        self.cursor = cursor;
        if !extend {
            self.anchor = cursor;
        }
    }

    fn line_height(&self) -> f64 {
        f64::from(self.style.size * self.style.line_height).max(1.0)
    }

    fn origin(&self, inner: Rect) -> Point {
        let top = if self.multiline {
            inner.y0 - self.scroll_y
        } else {
            inner.y0 + ((inner.height() - self.line_height()) * 0.5).max(0.0)
        };
        Point::new(inner.x0 - self.scroll_x, top)
    }

    pub fn paint(
        &mut self,
        painter: &mut Painter<'_>,
        inner: Rect,
        color: Color,
        theme: Theme,
        focused: bool,
    ) {
        let value = self.value.get_untracked();
        let (sel_start, sel_end) = self.selection(&value);
        let mut caret = clamp_boundary(&value, self.cursor);
        let composing = self.preedit.as_ref().filter(|(text, _)| !text.is_empty());
        let composed;
        let mut preedit_range = None;
        let mut clause_range = None;
        let display = if let Some((text, clause)) = composing {
            composed = [&value[..sel_start], text, &value[sel_end..]].concat();
            let end = sel_start + text.len();
            preedit_range = Some(sel_start..end);
            caret = end;
            if let Some((start, end)) = clause {
                let start = sel_start + clamp_boundary(text, *start);
                let end = sel_start + clamp_boundary(text, *end);
                caret = end;
                clause_range = (start < end).then_some(start..end);
            }
            composed.as_str()
        } else {
            value.as_str()
        };
        let single_line;
        let display = if self.multiline {
            display
        } else {
            single_line = normalize_text(display, false);
            single_line.as_ref()
        };
        let style = self.style.clone().color(color);
        let line_h = self.line_height();
        let (row, start, line) = line_at_byte(display, caret, self.multiline);
        let caret_x = painter.text_x_for_byte(line, caret - start, &style);
        let caret_y = row as f64 * line_h;
        let width = inner.width();
        let height = inner.height();
        self.scroll_x = self
            .scroll_x
            .clamp((caret_x - width + 2.0).max(0.0), caret_x.max(0.0));
        self.scroll_y = if self.multiline {
            let bottom = (caret_y + line_h - height).max(0.0);
            let content_height = lines(display, true).count() as f64 * line_h;
            self.scroll_y
                .max(bottom)
                .min(caret_y)
                .min((content_height - height).max(0.0))
        } else {
            0.0
        };

        let origin = self.origin(inner);
        self.cursor_rect = Rect::from_xywh(
            (origin.x + caret_x).clamp(inner.x0, (inner.x1 - 2.0).max(inner.x0)),
            (origin.y + caret_y).clamp(inner.y0, inner.y1),
            2.0,
            line_h.min(height),
        );

        painter.with_clip(inner, 4.0, |painter| {
            let first_row = ((inner.y0 - origin.y) / line_h).floor().max(0.0) as usize;
            let last_row = ((inner.y1 - origin.y) / line_h).ceil().max(0.0) as usize;
            let showing_placeholder = display.is_empty() && !self.placeholder.is_empty();
            let drawn_text = if showing_placeholder {
                &self.placeholder
            } else {
                display
            };
            let text_style = if showing_placeholder {
                style.clone().color(theme.ink_soft)
            } else {
                style.clone()
            };

            for (row, (start, line)) in lines(drawn_text, self.multiline)
                .enumerate()
                .skip(first_row)
                .take(last_row.saturating_sub(first_row))
            {
                let y = origin.y + row as f64 * line_h;
                let span_rect = |painter: &mut Painter<'_>, span: Range<usize>, top, height| {
                    let end = start + line.len();
                    if span.start >= end.saturating_add(1) || span.end <= start {
                        return None;
                    }
                    let left =
                        painter.text_x_for_byte(line, span.start.saturating_sub(start), &style);
                    let right = painter.text_x_for_byte(line, span.end.min(end) - start, &style);
                    Some(Rect::from_xywh(
                        origin.x + left.min(right),
                        top,
                        (right - left).abs().max(2.0),
                        height,
                    ))
                };

                if focused
                    && composing.is_none()
                    && sel_start != sel_end
                    && let Some(rect) = span_rect(painter, sel_start..sel_end, y, line_h)
                {
                    painter.fill_rect(rect, 4.0, theme.accent.with_alpha(0.24));
                }
                painter.text(line, Point::new(origin.x, y), &text_style);
                if let Some(range) = preedit_range.clone()
                    && let Some(rect) = span_rect(painter, range, y + line_h - 2.0, 1.5)
                {
                    painter.fill_rect(rect, 0.5, color.with_alpha(0.45));
                }
                if let Some(range) = clause_range.clone()
                    && let Some(rect) = span_rect(painter, range, y + line_h - 2.5, 2.5)
                {
                    painter.fill_rect(rect, 1.0, theme.accent);
                }
            }

            if focused && (composing.is_some() || sel_start == sel_end) {
                painter.fill_rect(self.cursor_rect.inset(0.5), 0.5, theme.accent);
            }
        });
    }

    pub fn select_all(&mut self) {
        self.preferred_x = None;
        let len = self.value.with_untracked(String::len);
        self.anchor = 0;
        self.cursor = len;
    }
}

fn clamp_boundary(text: &str, mut idx: usize) -> usize {
    idx = idx.min(text.len());
    while idx > 0 && !text.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

fn prev_char_boundary(text: &str, idx: usize) -> usize {
    let idx = clamp_boundary(text, idx);
    if idx == 0 {
        return 0;
    }
    text[..idx].char_indices().next_back().map_or(0, |(i, _)| i)
}

fn next_char_boundary(text: &str, idx: usize) -> usize {
    let idx = clamp_boundary(text, idx);
    if idx >= text.len() {
        return text.len();
    }
    text[idx..]
        .chars()
        .next()
        .map_or(text.len(), |c| idx + c.len_utf8())
}

pub(crate) fn text_input_inner(frame: Rect, pad: Insets) -> Rect {
    Rect::from_xywh(
        frame.x0 + pad.left,
        frame.y0 + pad.top,
        (frame.width() - pad.left - pad.right).max(1.0),
        (frame.height() - pad.top - pad.bottom).max(1.0),
    )
}

fn normalize_text(text: &str, multiline: bool) -> Cow<'_, str> {
    if multiline && text.contains('\r') {
        Cow::Owned(text.replace("\r\n", "\n").replace('\r', "\n"))
    } else if !multiline && text.contains(['\r', '\n']) {
        Cow::Owned(text.replace(['\r', '\n'], " "))
    } else {
        Cow::Borrowed(text)
    }
}

fn lines(text: &str, multiline: bool) -> impl Iterator<Item = (usize, &str)> {
    text.split(move |ch| multiline && ch == '\n')
        .scan(0, |index, line| {
            let start = *index;
            *index += line.len() + 1;
            Some((start, line.strip_suffix('\r').unwrap_or(line)))
        })
}

fn line_at_byte(text: &str, cursor: usize, multiline: bool) -> (usize, usize, &str) {
    lines(text, multiline)
        .enumerate()
        .take_while(|(_, (start, _))| *start <= cursor)
        .last()
        .map_or((0, 0, ""), |(row, (start, text))| (row, start, text))
}
