//! A text field. GPUI has none. This one wraps lines, and grows with the text.
//!
//! What it can't do with a key, such as going up from the first line, it leaves to the elements around it. Whoever uses it
//! decides what the enter key means, and what happens when the cursor leaves the field.

use crate::theme::Theme;
use gpui::{
    Action, App, Bounds, ClipboardItem, Context, CursorStyle, Element, ElementId,
    ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable,
    GlobalElementId, InspectorElementId, KeyBinding, KeyBindingContextPredicate, LayoutId,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, SharedString, Style,
    Subscription, TextAlign, TextRun, TextStyle, UTF16Selection, UnderlineStyle, Window,
    WrappedLine, actions, div, fill, point, prelude::*, px, relative, size,
};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motion {
    Left,
    Right,
    WordLeft,
    WordRight,
    LineStart,
    LineEnd,
    Start,
    End,
}

#[derive(Debug, Clone, PartialEq, Action)]
#[action(namespace = field, no_json)]
pub struct Move {
    pub motion: Motion,
    pub select: bool,
}

/// Delete what is between the cursor and there
#[derive(Debug, Clone, PartialEq, Action)]
#[action(namespace = field, no_json)]
pub struct Delete {
    pub motion: Motion,
}

actions!(
    field,
    [
        Enter, Finish, Escape, Up, Down, SelectUp, SelectDown, SelectAll, Cut, Copy, Paste
    ]
);

pub const CONTEXT: &str = "Field";

/// Unlike `KeyBinding::new`, this knows `secondary`: command on a Mac, and control elsewhere
pub fn bind(key: &str, action: impl Action, context: Option<&str>, cx: &App) -> KeyBinding {
    let context = context.map(|c| KeyBindingContextPredicate::parse(c).expect(c).into());
    KeyBinding::load(key, Box::new(action), context, false, None, cx).expect(key)
}

pub fn key_bindings(cx: &App) -> Vec<KeyBinding> {
    let context = Some(CONTEXT);
    let is_mac = cfg!(target_os = "macos");
    let word = if is_mac { "alt" } else { "ctrl" };
    let mut moves = vec![
        ("left".to_string(), Motion::Left),
        ("right".to_string(), Motion::Right),
        (format!("{word}-left"), Motion::WordLeft),
        (format!("{word}-right"), Motion::WordRight),
        ("home".to_string(), Motion::LineStart),
        ("end".to_string(), Motion::LineEnd),
    ];
    if is_mac {
        moves.extend([
            ("cmd-left".to_string(), Motion::LineStart),
            ("cmd-right".to_string(), Motion::LineEnd),
            ("cmd-up".to_string(), Motion::Start),
            ("cmd-down".to_string(), Motion::End),
        ]);
    }
    let mut bindings = vec![];
    for (key, motion) in moves {
        for select in [false, true] {
            let key = &if select {
                format!("shift-{key}")
            } else {
                key.clone()
            };
            bindings.push(bind(key, Move { motion, select }, context, cx));
        }
    }
    if is_mac {
        for (key, motion) in [("ctrl-a", Motion::LineStart), ("ctrl-e", Motion::LineEnd)] {
            let select = false;
            bindings.push(bind(key, Move { motion, select }, context, cx));
        }
        let motion = Motion::LineStart;
        bindings.push(bind("cmd-backspace", Delete { motion }, context, cx));
    }
    for (key, motion) in [
        ("backspace".to_string(), Motion::Left),
        ("shift-backspace".to_string(), Motion::Left),
        ("delete".to_string(), Motion::Right),
        (format!("{word}-backspace"), Motion::WordLeft),
        (format!("{word}-delete"), Motion::WordRight),
    ] {
        bindings.push(bind(&key, Delete { motion }, context, cx));
    }
    bindings.extend([
        bind("enter", Enter, context, cx),
        bind("secondary-enter", Finish, context, cx),
        bind("escape", Escape, context, cx),
        bind("up", Up, context, cx),
        bind("down", Down, context, cx),
        bind("shift-up", SelectUp, context, cx),
        bind("shift-down", SelectDown, context, cx),
        bind("secondary-a", SelectAll, context, cx),
        bind("secondary-x", Cut, context, cx),
        bind("secondary-c", Copy, context, cx),
        bind("secondary-v", Paste, context, cx),
    ]);
    bindings
}

pub enum FieldEvent {
    /// The user has changed the text
    Changed,
    /// The enter key, or in a field with several lines, together with command or control
    Finished,
    Escaped,
    /// The cursor is not in this field any more
    Left,
}

pub struct Field {
    focus_handle: FocusHandle,
    text: SharedString,
    placeholder: SharedString,
    is_multiline: bool,
    /// For a token, which nobody should read on the screen
    is_secret: bool,
    /// In bytes, like all offsets here
    selection: Range<usize>,
    /// Whether the cursor is at the start of the selection
    is_reversed: bool,
    /// What an input method is working on
    marked: Option<Range<usize>>,
    is_selecting: bool,
    /// Where the cursor wants to be when it goes up and down past shorter lines
    goal_x: Option<Pixels>,
    layout: Option<Layout>,
    _blur: Subscription,
}

impl EventEmitter<FieldEvent> for Field {}

/// How the text was painted
struct Layout {
    /// One for each line of the text, which can take several rows
    lines: Vec<WrappedLine>,
    line_height: Pixels,
    bounds: Bounds<Pixels>,
}

impl Layout {
    /// Each line with the offset of its start, and the distance from the top
    fn lines(&self) -> impl Iterator<Item = (&WrappedLine, usize, Pixels)> {
        let (mut start, mut y) = (0, px(0.));
        self.lines.iter().map(move |line| {
            let result = (line, start, y);
            start += line.len() + 1;
            y += line.size(self.line_height).height;
            result
        })
    }

    /// Relative to the field
    fn position(&self, offset: usize) -> Point<Pixels> {
        for (line, start, y) in self.lines() {
            if offset <= start + line.len() {
                let position =
                    line.position_for_index(offset - start.min(offset), self.line_height);
                return position.unwrap_or_default() + point(px(0.), y);
            }
        }
        Point::default()
    }

    fn offset(&self, position: Point<Pixels>) -> usize {
        if position.y < px(0.) {
            return 0;
        }
        let mut end = 0;
        for (line, start, y) in self.lines() {
            if position.y < y + line.size(self.line_height).height {
                let position = position - point(px(0.), y);
                let offset = line.closest_index_for_position(position, self.line_height);
                return start + offset.unwrap_or_else(|nearest| nearest);
            }
            end = start + line.len();
        }
        end
    }

    fn height(&self) -> Pixels {
        let heights = self.lines.iter().map(|l| l.size(self.line_height).height);
        heights.fold(px(0.), |a, b| a + b)
    }

    /// One rectangle for each row that is selected
    fn rectangles(&self, range: &Range<usize>) -> Vec<Bounds<Pixels>> {
        let (start, end) = (self.position(range.start), self.position(range.end));
        let mut result = vec![];
        let mut y = start.y;
        while y <= end.y {
            let left = if y == start.y { start.x } else { px(0.) };
            let right = if y == end.y {
                end.x
            } else {
                self.bounds.size.width
            };
            let origin = self.bounds.origin + point(left, y);
            result.push(Bounds::new(origin, size(right - left, self.line_height)));
            y += self.line_height;
        }
        result
    }
}

impl Field {
    pub fn new(
        placeholder: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Field {
        let focus_handle = cx.focus_handle();
        let blur = cx.on_blur(&focus_handle, window, |_, _, cx| cx.emit(FieldEvent::Left));
        Field {
            focus_handle,
            text: SharedString::default(),
            placeholder: placeholder.into(),
            is_multiline: false,
            is_secret: false,
            selection: 0..0,
            is_reversed: false,
            marked: None,
            is_selecting: false,
            goal_x: None,
            layout: None,
            _blur: blur,
        }
    }

    /// The enter key starts a new line
    #[must_use]
    pub fn multiline(mut self) -> Field {
        self.is_multiline = true;
        self
    }

    #[must_use]
    pub fn secret(mut self) -> Field {
        self.is_secret = true;
        self
    }

    pub fn text(&self) -> &SharedString {
        &self.text
    }

    pub fn cursor(&self) -> usize {
        match self.is_reversed {
            true => self.selection.start,
            false => self.selection.end,
        }
    }

    pub fn has_selection(&self) -> bool {
        !self.selection.is_empty()
    }

    /// Change the text because the document has changed. The cursor stays where it is, as far as possible.
    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        if self.text.as_ref() == text {
            return;
        }
        // What is before and after the change is still the same
        let before = common_prefix(&self.text, text);
        let after = common_prefix_reversed(&self.text[before..], &text[before..]);
        let old_end = self.text.len() - after;
        let adjust = |offset: usize| match offset {
            offset if offset <= before => offset,
            offset if offset >= old_end => offset + text.len() - self.text.len(),
            _ => text.len() - after,
        };
        self.selection = adjust(self.selection.start)..adjust(self.selection.end);
        self.marked = None;
        self.text = text.to_string().into();
        self.goal_x = None;
        cx.notify();
    }

    /// Type something
    pub fn insert(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.replace_text_in_range(None, text, window, cx);
    }

    /// Put the cursor in the field, with everything selected
    pub fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_handle.focus(window, cx);
        self.select_all(cx);
    }

    pub fn is_focused(&self, window: &Window) -> bool {
        self.focus_handle.is_focused(window)
    }

    fn select_all(&mut self, cx: &mut Context<Self>) {
        self.go_to(0, false, cx);
        self.go_to(self.text.len(), true, cx);
    }

    fn go_to(&mut self, offset: usize, select: bool, cx: &mut Context<Self>) {
        // In an empty field, the layout is that of the placeholder, and a secret has one star for each byte
        let offset = self.text.floor_char_boundary(offset);
        let fixed = match (select, self.is_reversed) {
            (false, _) => offset,
            (true, true) => self.selection.end,
            (true, false) => self.selection.start,
        };
        self.is_reversed = offset < fixed;
        self.selection = offset.min(fixed)..offset.max(fixed);
        self.goal_x = None;
        cx.notify();
    }

    fn target(&self, motion: Motion) -> usize {
        let cursor = self.cursor();
        let (before, after) = self.text.split_at(cursor);
        match motion {
            Motion::Left => before
                .grapheme_indices(true)
                .next_back()
                .map_or(0, |(i, _)| i),
            Motion::Right => cursor + after.graphemes(true).next().map_or(0, str::len),
            Motion::WordLeft => {
                let last = before.unicode_word_indices().next_back();
                last.map_or(0, |(i, _)| i)
            }
            Motion::WordRight => {
                let first = after.unicode_word_indices().next();
                cursor + first.map_or(after.len(), |(i, w)| i + w.len())
            }
            Motion::LineStart => before.rfind('\n').map_or(0, |i| i + 1),
            Motion::LineEnd => cursor + after.find('\n').unwrap_or(after.len()),
            Motion::Start => 0,
            Motion::End => self.text.len(),
        }
    }

    fn on_move(&mut self, action: &Move, _: &mut Window, cx: &mut Context<Self>) {
        let offset = match action.motion {
            // With a selection, the first step is to its end
            Motion::Left if !action.select && self.has_selection() => self.selection.start,
            Motion::Right if !action.select && self.has_selection() => self.selection.end,
            motion => self.target(motion),
        };
        self.go_to(offset, action.select, cx);
    }

    fn on_delete(&mut self, action: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        let range = match self.has_selection() {
            true => self.selection.clone(),
            false => {
                let target = self.target(action.motion);
                target.min(self.cursor())..target.max(self.cursor())
            }
        };
        if range.is_empty() {
            // The elements around it can join two fields
            cx.propagate();
        } else {
            self.selection = range;
            self.replace_text_in_range(None, "", window, cx);
        }
    }

    fn on_enter(&mut self, _: &Enter, window: &mut Window, cx: &mut Context<Self>) {
        match self.is_multiline {
            true => self.replace_text_in_range(None, "\n", window, cx),
            false => cx.emit(FieldEvent::Finished),
        }
    }

    fn on_finish(&mut self, _: &Finish, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(FieldEvent::Finished);
    }

    fn on_escape(&mut self, _: &Escape, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(FieldEvent::Escaped);
    }

    /// Go to another row. Returns false if there is none.
    fn go_vertically(&mut self, is_down: bool, select: bool, cx: &mut Context<Self>) -> bool {
        let Some(layout) = &self.layout else {
            return false;
        };
        let position = layout.position(self.cursor());
        let middle = position.y + layout.line_height / 2.;
        let y = match is_down {
            true => middle + layout.line_height,
            false => middle - layout.line_height,
        };
        if y < px(0.) || y > layout.height() {
            return false;
        }
        let x = self.goal_x.unwrap_or(position.x);
        let offset = layout.offset(point(x, y));
        self.go_to(offset, select, cx);
        self.goal_x = Some(x);
        true
    }

    fn on_up(&mut self, _: &Up, _: &mut Window, cx: &mut Context<Self>) {
        if !self.go_vertically(false, false, cx) {
            cx.propagate();
        }
    }

    fn on_down(&mut self, _: &Down, _: &mut Window, cx: &mut Context<Self>) {
        if !self.go_vertically(true, false, cx) {
            cx.propagate();
        }
    }

    fn on_select_up(&mut self, _: &SelectUp, _: &mut Window, cx: &mut Context<Self>) {
        if !self.go_vertically(false, true, cx) {
            self.go_to(0, true, cx);
        }
    }

    fn on_select_down(&mut self, _: &SelectDown, _: &mut Window, cx: &mut Context<Self>) {
        if !self.go_vertically(true, true, cx) {
            self.go_to(self.text.len(), true, cx);
        }
    }

    fn on_select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.select_all(cx);
    }

    fn on_copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if self.has_selection() && !self.is_secret {
            let text = self.text[self.selection.clone()].to_string();
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn on_cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if self.has_selection() {
            self.on_copy(&Copy, window, cx);
            self.replace_text_in_range(None, "", window, cx);
        }
    }

    fn on_paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        let text = text.replace("\r\n", "\n");
        let text = match self.is_multiline {
            true => text,
            false => text.trim().to_string(),
        };
        self.replace_text_in_range(None, &text, window, cx);
    }

    fn offset_at(&self, position: Point<Pixels>) -> usize {
        let layout = self.layout.as_ref();
        layout.map_or(0, |l| l.offset(position - l.bounds.origin))
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_handle.focus(window, cx);
        let offset = self.offset_at(event.position);
        match event.click_count {
            2 => {
                let words = self.text.split_word_bound_indices();
                let word = words.map(|(i, w)| i..i + w.len()).find(|r| r.end > offset);
                if let Some(word) = word {
                    self.go_to(word.start, false, cx);
                    self.go_to(word.end, true, cx);
                }
            }
            3.. => self.on_select_all(&SelectAll, window, cx),
            _ => {
                self.is_selecting = true;
                self.go_to(offset, event.modifiers.shift, cx);
            }
        }
        cx.stop_propagation();
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.is_selecting && event.dragging() {
            self.go_to(self.offset_at(event.position), true, cx);
        }
    }

    fn bytes(&self, range: &Range<usize>) -> Range<usize> {
        let offset = |utf16: usize| {
            let mut count = 0;
            let mut chars = self.text.char_indices();
            let found = chars.find(|(_, c)| {
                let is_there = count >= utf16;
                count += c.len_utf16();
                is_there
            });
            found.map_or(self.text.len(), |(i, _)| i)
        };
        offset(range.start)..offset(range.end)
    }

    fn utf16(&self, range: &Range<usize>) -> Range<usize> {
        let offset = |offset: usize| self.text[..offset].encode_utf16().count();
        offset(range.start)..offset(range.end)
    }

    /// Returns where the new text is
    fn replace(&mut self, range: Option<Range<usize>>, new: &str) -> Range<usize> {
        let range = range.map(|r| self.bytes(&r)).or(self.marked.take());
        let range = range.unwrap_or(self.selection.clone());
        let new = match self.is_multiline {
            true => new.to_string(),
            false => new.replace('\n', " "),
        };
        let mut text = self.text.to_string();
        text.replace_range(range.clone(), &new);
        self.text = text.into();
        let end = range.start + new.len();
        self.selection = end..end;
        self.is_reversed = false;
        self.goal_x = None;
        range.start..end
    }

    /// The text in the way it is painted, wrapped to a width
    fn shape(
        &self,
        style: &TextStyle,
        width: Option<Pixels>,
        window: &mut Window,
        cx: &App,
    ) -> Vec<WrappedLine> {
        let theme = cx.global::<Theme>();
        let (text, color) = match self.text.is_empty() {
            true => (self.placeholder.clone(), theme.muted),
            false if self.is_secret => ("*".repeat(self.text.len()).into(), style.color),
            false => (self.text.clone(), style.color),
        };
        let run = |range: &Range<usize>, is_marked: bool| TextRun {
            len: range.len(),
            font: style.font(),
            color,
            background_color: None,
            underline: is_marked.then_some(UnderlineStyle {
                color: Some(color),
                thickness: px(1.),
                wavy: false,
            }),
            strikethrough: None,
        };
        let runs = match &self.marked {
            Some(marked) if !self.text.is_empty() => vec![
                run(&(0..marked.start), false),
                run(marked, true),
                run(&(marked.end..text.len()), false),
            ],
            _ => vec![run(&(0..text.len()), false)],
        };
        let font_size = style.font_size.to_pixels(window.rem_size());
        let system = window.text_system();
        let lines = system.shape_text(text, font_size, &runs, width, None);
        lines.map(|l| l.into_iter().collect()).unwrap_or_default()
    }
}

fn common_prefix(a: &str, b: &str) -> usize {
    let same = a.chars().zip(b.chars()).take_while(|(a, b)| a == b);
    same.map(|(c, _)| c.len_utf8()).sum()
}

fn common_prefix_reversed(a: &str, b: &str) -> usize {
    let same = a
        .chars()
        .rev()
        .zip(b.chars().rev())
        .take_while(|(a, b)| a == b);
    same.map(|(c, _)| c.len_utf8()).sum()
}

/// For input methods, the character palette, and all normal typing
impl EntityInputHandler for Field {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.bytes(&range);
        *adjusted_range = Some(self.utf16(&range));
        Some(self.text[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.utf16(&self.selection),
            reversed: self.is_reversed,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|range| self.utf16(range))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace(range, text);
        self.marked = None;
        cx.emit(FieldEvent::Changed);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selection: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let new = self.replace(range, text);
        if let Some(selection) = selection {
            let start = self.utf16(&new).start;
            let selection = start + selection.start..start + selection.end;
            self.selection = self.bytes(&selection);
        }
        self.marked = (!new.is_empty()).then_some(new);
        cx.emit(FieldEvent::Changed);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let layout = self.layout.as_ref()?;
        layout.rectangles(&self.bytes(&range)).into_iter().next()
    }

    fn character_index_for_point(
        &mut self,
        position: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let offset = self.offset_at(position);
        Some(self.utf16(&(offset..offset)).start)
    }
}

impl Focusable for Field {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for Field {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .w_full()
            .key_context(CONTEXT)
            .track_focus(&self.focus_handle)
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::on_move))
            .on_action(cx.listener(Self::on_delete))
            .on_action(cx.listener(Self::on_enter))
            .on_action(cx.listener(Self::on_finish))
            .on_action(cx.listener(Self::on_escape))
            .on_action(cx.listener(Self::on_up))
            .on_action(cx.listener(Self::on_down))
            .on_action(cx.listener(Self::on_select_up))
            .on_action(cx.listener(Self::on_select_down))
            .on_action(cx.listener(Self::on_select_all))
            .on_action(cx.listener(Self::on_cut))
            .on_action(cx.listener(Self::on_copy))
            .on_action(cx.listener(Self::on_paste))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .child(FieldText(cx.entity()))
    }
}

/// The text inside of a field
struct FieldText(Entity<Field>);

impl Element for FieldText {
    type RequestLayoutState = ();
    type PrepaintState = Option<Layout>;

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
        _: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        let field = self.0.clone();
        // The style of the text is only known now, not when it is measured
        let (text_style, line_height) = (window.text_style(), window.line_height());
        let id = window.request_measured_layout(style, move |known, available, window, cx| {
            let width = known.width.or(match available.width {
                gpui::AvailableSpace::Definite(width) => Some(width),
                _ => None,
            });
            let lines = field.read(cx).shape(&text_style, width, window, cx);
            let sizes = lines.iter().map(|l| l.size(line_height));
            let total = sizes.fold(size(px(0.), px(0.)), |a, b| {
                size(a.width.max(b.width), a.height + b.height)
            });
            size(width.unwrap_or(total.width), total.height.max(line_height))
        });
        (id, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Layout> {
        let field = self.0.read(cx);
        let style = window.text_style();
        let lines = field.shape(&style, Some(bounds.size.width), window, cx);
        let line_height = window.line_height();
        Some(Layout {
            lines,
            line_height,
            bounds,
        })
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        layout: &mut Option<Layout>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(layout) = layout.take() else {
            return;
        };
        let theme = cx.global::<Theme>();
        let (selected, accent) = (theme.selection, theme.accent);
        let field = self.0.read(cx);
        let focus_handle = field.focus_handle.clone();
        let is_focused = focus_handle.is_focused(window);
        if is_focused && field.has_selection() {
            for rectangle in layout.rectangles(&field.selection) {
                window.paint_quad(fill(rectangle, selected));
            }
        }
        let cursor = match field.text.is_empty() {
            true => Point::default(),
            false => layout.position(field.cursor()),
        };
        let handler = ElementInputHandler::new(bounds, self.0.clone());
        window.handle_input(&focus_handle, handler, cx);
        for (line, _, y) in layout.lines() {
            let origin = bounds.origin + point(px(0.), y);
            let height = layout.line_height;
            let painted = line.paint(origin, height, TextAlign::Left, None, window, cx);
            if let Err(e) = painted {
                log::error!("text can't be painted: {e}");
            }
        }
        let cursor = Bounds::new(bounds.origin + cursor, size(px(2.), layout.line_height));
        if is_focused {
            window.paint_quad(fill(cursor, accent));
        }
        self.0.update(cx, |field, _| {
            field.layout = Some(layout);
        });
    }
}
