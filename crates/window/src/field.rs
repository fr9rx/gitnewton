//! A text field, for commit messages and branch names. Based on GPUI's `input` example
//! (Apache-2.0), with wrapped lines, undo and moving by word added.

use std::{ops::Range, rc::Rc};

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, Element, ElementId, ElementInputHandler,
    Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable, GlobalElementId, Hsla,
    InspectorElementId, KeyBinding, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, SharedString, Style, TextAlign, TextRun, UTF16Selection,
    UnderlineStyle, Window, WrappedLine, actions, div, fill, point, prelude::*, px, relative, rgb,
    rgba, size,
};
use unicode_segmentation::UnicodeSegmentation as _;

use crate::ink;

actions!(
    field,
    [
        Backspace,
        BackspaceWord,
        Delete,
        Left,
        Right,
        Up,
        Down,
        WordLeft,
        WordRight,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        SelectAll,
        Home,
        End,
        SelectHome,
        SelectEnd,
        Paste,
        Cut,
        Copy,
        Undo,
        Enter,
        Submit,
    ]
);

const CONTEXT: &str = "Field";
const LINE: f32 = 22.0;
const MOST_UNDO: usize = 100;

/// Makes the keys work in every field.
pub fn bind_keys(cx: &mut App) {
    let context = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, context),
        KeyBinding::new("shift-backspace", Backspace, context),
        KeyBinding::new("ctrl-backspace", BackspaceWord, context),
        KeyBinding::new("delete", Delete, context),
        KeyBinding::new("left", Left, context),
        KeyBinding::new("right", Right, context),
        KeyBinding::new("up", Up, context),
        KeyBinding::new("down", Down, context),
        KeyBinding::new("ctrl-left", WordLeft, context),
        KeyBinding::new("ctrl-right", WordRight, context),
        KeyBinding::new("shift-left", SelectLeft, context),
        KeyBinding::new("shift-right", SelectRight, context),
        KeyBinding::new("shift-up", SelectUp, context),
        KeyBinding::new("shift-down", SelectDown, context),
        KeyBinding::new("home", Home, context),
        KeyBinding::new("end", End, context),
        KeyBinding::new("shift-home", SelectHome, context),
        KeyBinding::new("shift-end", SelectEnd, context),
        KeyBinding::new("ctrl-a", SelectAll, context),
        KeyBinding::new("ctrl-v", Paste, context),
        KeyBinding::new("ctrl-c", Copy, context),
        KeyBinding::new("ctrl-x", Cut, context),
        KeyBinding::new("ctrl-z", Undo, context),
        KeyBinding::new("enter", Enter, context),
        KeyBinding::new("shift-enter", Enter, context),
        KeyBinding::new("ctrl-enter", Submit, context),
    ]);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldEvent {
    Changed,
    /// Enter in a field of one line, or Ctrl+Enter in any field.
    Submitted,
}

pub struct Field {
    focus: FocusHandle,
    text: SharedString,
    hint: SharedString,
    /// Visible lines. With more than one, Enter starts a new line.
    rows: usize,
    selected: Range<usize>,
    reversed: bool,
    /// Text that an input method is still composing.
    marked: Option<Range<usize>>,
    before: Vec<(SharedString, Range<usize>)>,
    lines: Rc<Vec<WrappedLine>>,
    bounds: Option<Bounds<Pixels>>,
    scrolled: Pixels,
    selecting: bool,
}

impl EventEmitter<FieldEvent> for Field {}

impl Focusable for Field {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Field {
    pub fn new(hint: impl Into<SharedString>, rows: usize, cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
            text: SharedString::default(),
            hint: hint.into(),
            rows,
            selected: 0..0,
            reversed: false,
            marked: None,
            before: Vec::new(),
            lines: Rc::default(),
            bounds: None,
            scrolled: px(0.0),
            selecting: false,
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.text = SharedString::default();
        self.selected = 0..0;
        self.reversed = false;
        self.marked = None;
        self.before.clear();
        cx.emit(FieldEvent::Changed);
        cx.notify();
    }

    /// Replaces everything, with the cursor at the end.
    pub fn set_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.clear(cx);
        self.text = text.into().replace("\r\n", "\n").into();
        self.selected = self.text.len()..self.text.len();
    }

    fn cursor(&self) -> usize {
        if self.reversed {
            self.selected.start
        } else {
            self.selected.end
        }
    }

    fn move_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        self.selected = offset..offset;
        self.reversed = false;
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    fn select_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        if self.reversed {
            self.selected.start = offset;
        } else {
            self.selected.end = offset;
        }
        if self.selected.end < self.selected.start {
            self.reversed = !self.reversed;
            self.selected = self.selected.end..self.selected.start;
        }
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    fn move_or_select(&mut self, to: usize, select: bool, window: &Window, cx: &mut Context<Self>) {
        if select {
            self.select_to(to, window, cx);
        } else {
            self.move_to(to, window, cx);
        }
    }

    // ---- places in the text

    fn before_cursor(&self) -> usize {
        let cursor = self.cursor();
        let mut letters = self.text.grapheme_indices(true).rev();
        letters
            .find_map(|(index, _)| (index < cursor).then_some(index))
            .unwrap_or(0)
    }

    fn after_cursor(&self) -> usize {
        let cursor = self.cursor();
        let mut letters = self.text.grapheme_indices(true);
        letters
            .find_map(|(index, _)| (index > cursor).then_some(index))
            .unwrap_or(self.text.len())
    }

    fn word_before(&self) -> usize {
        let cursor = self.cursor();
        let words = self.text.split_word_bound_indices().rev();
        let mut words = words.filter(|(_, word)| !word.trim().is_empty());
        words
            .find_map(|(index, _)| (index < cursor).then_some(index))
            .unwrap_or(0)
    }

    fn word_after(&self) -> usize {
        let cursor = self.cursor();
        let words = self.text.split_word_bound_indices();
        let mut words = words.filter(|(_, word)| !word.trim().is_empty());
        words
            .find_map(|(index, word)| (index + word.len() > cursor).then_some(index + word.len()))
            .unwrap_or(self.text.len())
    }

    fn line_start(&self) -> usize {
        self.text[..self.cursor()]
            .rfind('\n')
            .map_or(0, |at| at + 1)
    }

    fn line_end(&self) -> usize {
        let cursor = self.cursor();
        self.text[cursor..]
            .find('\n')
            .map_or(self.text.len(), |at| cursor + at)
    }

    /// The position of a place in the text, from the top left of the whole text.
    fn position(&self, offset: usize) -> Point<Pixels> {
        let (mut start, mut top) = (0, px(0.0));
        for line in self.lines.iter() {
            if offset <= start + line.text.len() {
                let within = line.position_for_index(offset - start, px(LINE));
                return within.unwrap_or_default() + point(px(0.0), top);
            }
            start += line.text.len() + 1;
            top += line.size(px(LINE)).height;
        }
        point(px(0.0), top)
    }

    /// The place in the text nearest to a position.
    fn offset_at(&self, position: Point<Pixels>) -> usize {
        if position.y < px(0.0) {
            return 0;
        }
        let (mut start, mut top) = (0, px(0.0));
        for line in self.lines.iter() {
            let height = line.size(px(LINE)).height;
            if position.y < top + height {
                let within = position - point(px(0.0), top);
                let (Ok(index) | Err(index)) = line.closest_index_for_position(within, px(LINE));
                return (start + index).min(self.text.len());
            }
            start += line.text.len() + 1;
            top += height;
        }
        self.text.len()
    }

    fn offset_at_mouse(&self, mouse: Point<Pixels>) -> usize {
        self.bounds.map_or(0, |bounds| {
            self.offset_at(mouse - bounds.origin + point(px(0.0), self.scrolled))
        })
    }

    fn line_away(&self, lines: f32) -> usize {
        let at = self.position(self.cursor()) + point(px(0.0), px(LINE * (lines + 0.5)));
        self.offset_at(at)
    }

    // ---- editing

    fn insert(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.replace_text_in_range(None, text, window, cx);
    }

    fn remember(&mut self) {
        if self
            .before
            .last()
            .is_none_or(|(text, _)| *text != self.text)
        {
            self.before.push((self.text.clone(), self.selected.clone()));
            if self.before.len() > MOST_UNDO {
                self.before.remove(0);
            }
        }
    }

    fn undo(&mut self, _: &Undo, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((text, selected)) = self.before.pop() {
            self.text = text;
            self.selected = selected;
            self.reversed = false;
            self.marked = None;
            window.notify_text_input_changed(&self.focus);
            cx.emit(FieldEvent::Changed);
            cx.notify();
        }
    }

    fn delete_to(&mut self, offset: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_empty() {
            self.select_to(offset, window, cx);
        }
        if !self.selected.is_empty() {
            self.insert("", window, cx);
        }
    }

    fn enter(&mut self, _: &Enter, window: &mut Window, cx: &mut Context<Self>) {
        if self.rows > 1 {
            self.insert("\n", window, cx);
        } else {
            cx.emit(FieldEvent::Submitted);
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selected.is_empty() {
            let text = self.text[self.selected.clone()].to_owned();
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selected.is_empty() {
            self.copy(&Copy, window, cx);
            self.insert("", window, cx);
        }
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let text = text.replace("\r\n", "\n");
            let text = if self.rows > 1 {
                text
            } else {
                text.replace('\n', " ")
            };
            self.insert(&text, window, cx);
        }
    }

    // ---- mouse

    fn press(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.selecting = true;
        let offset = self.offset_at_mouse(event.position);
        self.move_or_select(offset, event.modifiers.shift, window, cx);
        if event.click_count == 2 {
            let end = self.word_after();
            let start = self.word_before();
            self.move_to(start, window, cx);
            self.select_to(end, window, cx);
        }
    }

    fn drag(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.selecting {
            self.select_to(self.offset_at_mouse(event.position), window, cx);
        }
    }

    fn release(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.selecting = false;
    }

    // ---- Windows counts in UTF-16

    fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        let offset = |wanted: usize| {
            let mut count = 0;
            let mut letters = self.text.char_indices();
            letters
                .find_map(|(index, letter)| {
                    let here = (count >= wanted).then_some(index);
                    count += letter.len_utf16();
                    here
                })
                .unwrap_or(self.text.len())
        };
        offset(range.start)..offset(range.end)
    }

    fn to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        let offset = |end: usize| self.text[..end].encode_utf16().count();
        offset(range.start)..offset(range.end)
    }

    fn replace(&mut self, range: Option<Range<usize>>, text: &str) -> Range<usize> {
        self.remember();
        let range = range
            .map(|range| self.range_from_utf16(&range))
            .or(self.marked.take())
            .unwrap_or(self.selected.clone());
        self.text = format!(
            "{}{text}{}",
            &self.text[..range.start],
            &self.text[range.end..]
        )
        .into();
        range.start..range.start + text.len()
    }
}

impl EntityInputHandler for Field {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range);
        actual.replace(self.to_utf16(&range));
        Some(self.text[range].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.to_utf16(&self.selected),
            reversed: self.reversed,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected = self.range_from_utf16(&range);
        self.reversed = false;
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.text.encode_utf16().count())
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|range| self.to_utf16(range))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let new = self.replace(range, text);
        self.selected = new.end..new.end;
        self.reversed = false;
        self.marked = None;
        window.notify_text_input_changed(&self.focus);
        cx.emit(FieldEvent::Changed);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let new = self.replace(range, text);
        self.marked = (!text.is_empty()).then(|| new.clone());
        let start = self.to_utf16(&(0..new.start)).end;
        let length = text.encode_utf16().count();
        self.selected = selected.map_or(new.end..new.end, |selected| {
            let inside = |at: usize| start + at.min(length);
            self.range_from_utf16(&(inside(selected.start)..inside(selected.end)))
        });
        self.reversed = false;
        window.notify_text_input_changed(&self.focus);
        cx.emit(FieldEvent::Changed);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = self.range_from_utf16(&range);
        let at = bounds.origin + self.position(range.start) - point(px(0.0), self.scrolled);
        Some(Bounds::new(at, size(px(2.0), px(LINE))))
    }

    fn selection_bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        self.bounds_for_range(range, bounds, window, cx)
            .into_iter()
            .collect()
    }

    fn character_index_for_point(
        &mut self,
        at: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let offset = self.offset_at_mouse(at);
        Some(self.to_utf16(&(0..offset)).end)
    }
}

/// The text itself, with its selection and cursor.
struct FieldText {
    field: Entity<Field>,
}

impl Element for FieldText {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let rows = self.field.read(cx).rows as f32;
        let mut style = Style::default();
        style.size.width = relative(1.0).into();
        style.size.height = px(LINE * rows).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let field = self.field.read(cx);
        let (text, color): (_, Hsla) = if field.text.is_empty() {
            (field.hint.clone(), rgb(0x8a919c).into())
        } else {
            (field.text.clone(), ink().into())
        };
        let run = |len, underline| TextRun {
            len,
            font: style.font(),
            color,
            background_color: None,
            underline,
            strikethrough: None,
        };
        let composing = UnderlineStyle {
            color: Some(color),
            thickness: px(1.0),
            wavy: false,
        };
        let runs = match &field.marked {
            Some(marked) => vec![
                run(marked.start, None),
                run(marked.len(), Some(composing)),
                run(text.len() - marked.end, None),
            ],
            None => vec![run(text.len(), None)],
        };
        let width = (field.rows > 1).then_some(bounds.size.width);
        let lines = window
            .text_system()
            .shape_text(text, font_size, &runs, width, None)
            .map(|lines| lines.into_vec())
            .unwrap_or_default();
        self.field.update(cx, |field, _| {
            field.lines = Rc::new(lines);
            field.bounds = Some(bounds);
            // Keep the cursor in sight.
            let cursor = if field.text.is_empty() {
                px(0.0)
            } else {
                field.position(field.cursor()).y
            };
            let lowest = cursor + px(LINE) - bounds.size.height;
            field.scrolled = field.scrolled.min(cursor).max(lowest).max(px(0.0));
        });
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus = self.field.read(cx).focus.clone();
        window.handle_input(
            &focus,
            ElementInputHandler::new(bounds, self.field.clone()),
            cx,
        );
        let field = self.field.read(cx);
        let origin = bounds.origin - point(px(0.0), field.scrolled);
        let (lines, selected) = (field.lines.clone(), field.selected.clone());
        let is_empty = field.text.is_empty();
        let from = field.position(selected.start);
        let to = field.position(selected.end);
        let cursor = if is_empty {
            Point::default()
        } else {
            field.position(field.cursor())
        };

        let mask = gpui::ContentMask { bounds };
        window.with_content_mask(Some(mask), |window| {
            if !selected.is_empty() {
                let mut top = from.y;
                while top <= to.y {
                    let left = if top == from.y { from.x } else { px(0.0) };
                    let right = if top == to.y { to.x } else { bounds.size.width };
                    let corners = Bounds::from_corners(
                        origin + point(left, top),
                        origin + point(right, top + px(LINE)),
                    );
                    window.paint_quad(fill(corners, rgba(0x2489ff66)));
                    top += px(LINE);
                }
            }
            let mut top = px(0.0);
            for line in lines.iter() {
                let at = origin + point(px(0.0), top);
                line.paint(at, px(LINE), TextAlign::Left, None, window, cx)
                    .ok();
                top += line.size(px(LINE)).height;
            }
            if focus.is_focused(window) && selected.is_empty() {
                let at = Bounds::new(origin + cursor, size(px(1.5), px(LINE)));
                window.paint_quad(fill(at, ink()));
            }
        });
    }
}

impl Render for Field {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus.is_focused(window);
        div()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            .w_full()
            .px(px(12.0))
            .py(px(8.0))
            .rounded(px(12.0))
            .bg(rgb(0x15171a))
            .border_1()
            .border_color(if focused {
                rgb(0x8a919c)
            } else {
                rgb(0x3a3e46)
            })
            .text_size(px(15.0))
            .on_action(cx.listener(|this, _: &Backspace, window, cx| {
                this.delete_to(this.before_cursor(), window, cx);
            }))
            .on_action(cx.listener(|this, _: &BackspaceWord, window, cx| {
                this.delete_to(this.word_before(), window, cx);
            }))
            .on_action(cx.listener(|this, _: &Delete, window, cx| {
                this.delete_to(this.after_cursor(), window, cx);
            }))
            .on_action(cx.listener(|this, _: &Left, window, cx| {
                let to = if this.selected.is_empty() {
                    this.before_cursor()
                } else {
                    this.selected.start
                };
                this.move_to(to, window, cx);
            }))
            .on_action(cx.listener(|this, _: &Right, window, cx| {
                let to = if this.selected.is_empty() {
                    this.after_cursor()
                } else {
                    this.selected.end
                };
                this.move_to(to, window, cx);
            }))
            .on_action(cx.listener(|this, _: &Up, window, cx| {
                this.move_to(this.line_away(-1.0), window, cx);
            }))
            .on_action(cx.listener(|this, _: &Down, window, cx| {
                this.move_to(this.line_away(1.0), window, cx);
            }))
            .on_action(cx.listener(|this, _: &WordLeft, window, cx| {
                this.move_to(this.word_before(), window, cx);
            }))
            .on_action(cx.listener(|this, _: &WordRight, window, cx| {
                this.move_to(this.word_after(), window, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectLeft, window, cx| {
                this.select_to(this.before_cursor(), window, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectRight, window, cx| {
                this.select_to(this.after_cursor(), window, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectUp, window, cx| {
                this.select_to(this.line_away(-1.0), window, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectDown, window, cx| {
                this.select_to(this.line_away(1.0), window, cx);
            }))
            .on_action(cx.listener(|this, _: &Home, window, cx| {
                this.move_to(this.line_start(), window, cx);
            }))
            .on_action(cx.listener(|this, _: &End, window, cx| {
                this.move_to(this.line_end(), window, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectHome, window, cx| {
                this.select_to(this.line_start(), window, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectEnd, window, cx| {
                this.select_to(this.line_end(), window, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectAll, window, cx| {
                this.move_to(0, window, cx);
                this.select_to(this.text.len(), window, cx);
            }))
            .on_action(cx.listener(|_, _: &Submit, _, cx| cx.emit(FieldEvent::Submitted)))
            .on_action(cx.listener(Self::enter))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::undo))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::release))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::release))
            .on_mouse_move(cx.listener(Self::drag))
            .child(FieldText { field: cx.entity() })
    }
}
