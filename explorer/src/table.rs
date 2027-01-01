//! The elements of an array as a table. It reads and draws only those that can be seen, because an array can be larger than
//! the memory. For the same reason it counts in rows and columns and not in pixels, of which there can be too many.

use crate::field::{Field, FieldEvent, bind};
use crate::icons::Icon;
use crate::overlays::{Entry, Input, Parts};
use crate::store::Store;
use crate::theme::Theme;
use crate::widgets::{Marked, icon_button, link, text_button};
use binc::array::{Array, ElementType};
use binc::attributes::AttributeValue;
use binc::node_id::NodeId;
use binc::transaction::Transaction;
use binc_view::input::without_point;
use binc_view::units::digits_by_name;
use binc_view::values::{COLUMNS, ROWS, table};
use gpui::{
    Action, AnyElement, App, Bounds, ClipboardItem, Context, DragMoveEvent, Empty, Entity,
    EventEmitter, FocusHandle, KeyBinding, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, Pixels, Point, ScrollEvent, SharedString, Subscription, Window, actions,
    canvas, deferred, div, prelude::*, px,
};
use std::ops::Range;

/// Where to go with a key
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Up,
    Down,
    Left,
    Right,
    PageUp,
    PageDown,
    RowStart,
    RowEnd,
    First,
    Last,
}

#[derive(Debug, Clone, PartialEq, Action)]
#[action(namespace = table, no_json)]
pub struct Go {
    pub step: Step,
    pub select: bool,
}

actions!(
    table,
    [Edit, Clear, Copy, Paste, SelectAll, Next, Previous, Leave]
);

const CONTEXT: &str = "Table";
const ROW: f32 = 22.;
const COLUMN: f32 = 76.;
/// How thick a scroll bar is
const BAR: f32 = 9.;
/// Rows that are shown between the other values
const FEW_ROWS: usize = 12;
/// A larger part doesn't go to the clipboard
const MOST_COPIED: usize = 1_000_000;
/// The bytes of a larger change would take long, and maybe more memory than there is
const MOST_CHANGED: usize = 64 << 20;

pub fn key_bindings(cx: &App) -> Vec<KeyBinding> {
    let context = Some(CONTEXT);
    let steps = [
        ("up", Step::Up),
        ("down", Step::Down),
        ("left", Step::Left),
        ("right", Step::Right),
        ("pageup", Step::PageUp),
        ("pagedown", Step::PageDown),
        ("home", Step::RowStart),
        ("end", Step::RowEnd),
        ("secondary-left", Step::RowStart),
        ("secondary-right", Step::RowEnd),
        ("secondary-up", Step::First),
        ("secondary-down", Step::Last),
        ("secondary-home", Step::First),
        ("secondary-end", Step::Last),
    ];
    let mut bindings = vec![];
    for (key, step) in steps {
        let select = false;
        bindings.push(bind(key, Go { step, select }, context, cx));
        let select = true;
        let key = format!("shift-{key}");
        bindings.push(bind(&key, Go { step, select }, context, cx));
    }
    bindings.extend([
        bind("enter", Edit, context, cx),
        bind("f2", Edit, context, cx),
        bind("backspace", Clear, context, cx),
        bind("delete", Clear, context, cx),
        bind("tab", Next, context, cx),
        bind("shift-tab", Previous, context, cx),
        bind("escape", Leave, context, cx),
        bind("secondary-c", Copy, context, cx),
        bind("secondary-v", Paste, context, cx),
        bind("secondary-a", SelectAll, context, cx),
    ]);
    bindings
}

// Elements and text

/// The bytes of one element that somebody has typed. So many digits are behind the point.
pub fn element_bytes(element: ElementType, text: &str, digits: u8) -> Result<Vec<u8>, String> {
    let text = without_point(text.trim(), digits)?;
    let text = text.as_str();
    let wrong = || format!("“{text}” is not a number of the type {}", element.name());
    macro_rules! typed {
        ($($kind:ident $number:ty),*) => {
            match element {
                $(ElementType::$kind => {
                    Ok(text.parse::<$number>().map_err(|_| wrong())?.to_be_bytes().to_vec())
                })*
                ElementType::Bool => match text {
                    "true" | "1" => Ok(vec![1]),
                    "false" | "0" => Ok(vec![0]),
                    _ => Err(format!("“{text}” is not true or false")),
                },
                ElementType::U24 => {
                    let number = text.parse::<u32>().ok().filter(|n| *n < 1 << 24);
                    Ok(number.ok_or_else(wrong)?.to_be_bytes()[1..].to_vec())
                }
                ElementType::I24 => {
                    let range = -(1 << 23)..1 << 23;
                    let number = text.parse::<i32>().ok().filter(|n| range.contains(n));
                    Ok(number.ok_or_else(wrong)?.to_be_bytes()[1..].to_vec())
                }
                ElementType::F16 => {
                    let number = text.parse::<f64>().map_err(|_| wrong())?;
                    Ok(half(number).to_be_bytes().to_vec())
                }
            }
        };
    }
    typed!(
        U8 u8, U16 u16, U32 u32, U64 u64, I8 i8, I16 i16, I32 i32, I64 i64, F32 f32, F64 f64
    )
}

/// The closest number with 16 bits, which is the even one of two
fn half(number: f64) -> u16 {
    let sign = if number.is_sign_negative() { 0x8000 } else { 0 };
    let size = number.abs();
    if number.is_nan() {
        return 0x7E00;
    }
    // The smallest step in the range of the number. Below 2^-14, it stays the same.
    let exponent = (size.log2().floor() as i32).clamp(-14, 16);
    if exponent == 16 {
        return sign | 0x7C00;
    }
    let steps = (size / 2f64.powi(exponent - 10)).round_ties_even() as u32;
    // With 2048 steps it is the first one of the next exponent, which the addition takes care of. That can be infinity.
    let bits = match steps {
        0..1024 => steps,
        _ => ((exponent + 15) as u32) * 1024 + (steps - 1024),
    };
    sign | bits as u16
}

/// Elements for a change, which are written one by one
fn zeros(element: ElementType, size: &[usize]) -> Result<Array, String> {
    let zeros = Array::zeros(element, size).map_err(|e| e.to_string())?;
    match zeros.byte_length() > MOST_CHANGED {
        true => Err("This is too much to change it at once".to_string()),
        false => Ok(zeros),
    }
}

/// How many rows and columns there are. A list has one column.
fn extent(size: &[usize]) -> [usize; 2] {
    match size {
        [] => [0, 0],
        [rows] => [*rows, 1],
        [.., rows, columns] => [*rows, *columns],
    }
}

/// The start and the size of a part, in all dimensions
fn part(position: &[usize], [rows, columns]: &[Range<usize>; 2]) -> (Vec<usize>, Vec<usize>) {
    let (mut start, mut size) = (position.to_vec(), vec![1; position.len()]);
    let axes = position.len();
    let row_axis = axes.saturating_sub(2);
    (start[row_axis], size[row_axis]) = (rows.start, rows.len());
    if axes > 1 {
        (start[axes - 1], size[axes - 1]) = (columns.start, columns.len());
    }
    (start, size)
}

/// The text of some elements
fn texts(
    array: &Array,
    position: &[usize],
    [rows, columns]: &[Range<usize>; 2],
    digits: u8,
) -> Vec<Vec<String>> {
    let mut lines = vec![Vec::with_capacity(columns.len()); rows.len()];
    // `table` makes the text of the start of an array, which is at most so large
    for row in rows.clone().step_by(ROWS) {
        for column in columns.clone().step_by(COLUMNS) {
            let piece = [
                row..rows.end.min(row + ROWS),
                column..columns.end.min(column + COLUMNS),
            ];
            let (start, size) = part(position, &piece);
            let Ok(piece) = array.range(&start, &size) else {
                return vec![];
            };
            for (i, texts) in table(&piece, digits).rows.into_iter().enumerate() {
                lines[row - rows.start + i].extend(texts);
            }
        }
    }
    lines
}

// The table

/// A command of the menu
type Act = fn(&mut Grid, &mut Context<Grid>);

struct Editing {
    field: Entity<Field>,
    /// The text when it began
    before: SharedString,
    /// The size of the array when it began. If that changes, the element may be somewhere else.
    size: Vec<usize>,
    _subscription: Subscription,
}

pub enum GridEvent {
    /// Show it in the place of the tree, or not any more
    Enlarged(bool),
}

pub struct Grid {
    parts: Parts,
    id: NodeId,
    name: String,
    /// The selected element, in all dimensions. The last two are the row and the column.
    position: Vec<usize>,
    /// The other corner of the selection
    anchor: Option<[usize; 2]>,
    /// The first row and the first column that are shown
    first: [usize; 2],
    /// How many of them fit
    fitting: [usize; 2],
    /// What is left of scrolling by less than a row or a column
    rest: [f32; 2],
    area: Bounds<Pixels>,
    editing: Option<Editing>,
    error: Option<String>,
    is_large: bool,
    focus_handle: FocusHandle,
    _subscription: Subscription,
}

impl EventEmitter<GridEvent> for Grid {}

/// The part of a scroll bar that somebody drags
#[derive(Clone, Copy)]
struct Thumb {
    grid: gpui::EntityId,
    axis: usize,
}

impl Render for Thumb {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

impl Grid {
    pub fn new(parts: Parts, id: NodeId, name: String, cx: &mut Context<Self>) -> Grid {
        let subscription = cx.observe(&parts.store, |_, _, cx| cx.notify());
        Grid {
            parts,
            id,
            name,
            position: vec![],
            anchor: None,
            first: [0; 2],
            fitting: [FEW_ROWS, 4],
            rest: [0.; 2],
            area: Bounds::default(),
            editing: None,
            error: None,
            is_large: false,
            focus_handle: cx.focus_handle(),
            _subscription: subscription,
        }
    }

    pub fn is_for(&self, id: NodeId, name: &str, cx: &App) -> bool {
        self.name == name && self.parts.store.read(cx).shown().resolve(self.id) == id
    }

    /// Whether the array is still there, and is the one that the window shows
    pub fn is_shown(&self, cx: &App) -> bool {
        let store = self.parts.store.read(cx);
        store.selected() == store.shown().resolve(self.id) && self.array(cx).is_some()
    }

    pub fn is_large(&self) -> bool {
        self.is_large
    }

    pub fn enlarge(&mut self, is_large: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.commit(cx);
        self.is_large = is_large;
        self.focus_handle.focus(window, cx);
        cx.emit(GridEvent::Enlarged(is_large));
        cx.notify();
    }

    fn array<'a>(&self, cx: &'a App) -> Option<&'a Array> {
        let view = self.parts.store.read(cx).shown();
        let nodes = view.nodes();
        let key = nodes.attribute_names.get_index(&self.name)?;
        match nodes.get(nodes.resolve(self.id))?.get_attribute(key)? {
            AttributeValue::Array(array) => Some(array),
            _ => None,
        }
    }

    /// How many digits of each element are behind the point
    fn digits(&self, cx: &App) -> u8 {
        let nodes = self.parts.store.read(cx).shown().nodes();
        digits_by_name(nodes, nodes.resolve(self.id), &self.name)
    }

    fn size(&self, cx: &App) -> Vec<usize> {
        self.array(cx).map_or(vec![], |array| array.size().to_vec())
    }

    /// Others can have changed the size since the last time
    fn clamp(&mut self, size: &[usize]) {
        self.position.resize(size.len(), 0);
        for (at, size) in self.position.iter_mut().zip(size) {
            *at = (*at).min(size.saturating_sub(1));
        }
        let extent = extent(size);
        for (axis, count) in extent.into_iter().enumerate() {
            let last = count.saturating_sub(self.fitting[axis]);
            self.first[axis] = self.first[axis].min(last);
            if let Some(anchor) = &mut self.anchor {
                anchor[axis] = anchor[axis].min(count.saturating_sub(1));
            }
        }
    }

    /// The row and the column of the selected element
    fn at(&self) -> [usize; 2] {
        match self.position[..] {
            [] => [0, 0],
            [row] => [row, 0],
            [.., row, column] => [row, column],
        }
    }

    fn set_at(&mut self, [row, column]: [usize; 2]) {
        match &mut self.position[..] {
            [] => {}
            [at] => *at = row,
            [.., at_row, at_column] => (*at_row, *at_column) = (row, column),
        }
    }

    fn selection(&self) -> [Range<usize>; 2] {
        let at = self.at();
        let other = self.anchor.unwrap_or(at);
        [0, 1].map(|axis| at[axis].min(other[axis])..at[axis].max(other[axis]) + 1)
    }

    /// Scroll to the selected element
    fn reveal(&mut self) {
        for (axis, at) in self.at().into_iter().enumerate() {
            let last = self.fitting[axis].max(1) - 1;
            self.first[axis] = self.first[axis].clamp(at.saturating_sub(last), at);
        }
    }

    fn select(&mut self, at: [usize; 2], extends: bool, cx: &mut Context<Self>) {
        let size = self.size(cx);
        self.anchor = extends.then(|| self.anchor.unwrap_or(self.at()));
        self.set_at(at);
        self.clamp(&size);
        self.reveal();
        cx.notify();
    }

    fn go(&mut self, step: Step, extends: bool, cx: &mut Context<Self>) {
        let [rows, columns] = extent(&self.size(cx)).map(|count| count.saturating_sub(1));
        let [row, column] = self.at();
        let page = self.fitting[0].max(2) - 1;
        let at = match step {
            Step::Up => [row.saturating_sub(1), column],
            Step::Down => [row.saturating_add(1), column],
            Step::Left => [row, column.saturating_sub(1)],
            Step::Right => [row, column.saturating_add(1)],
            Step::PageUp => [row.saturating_sub(page), column],
            Step::PageDown => [row.saturating_add(page), column],
            Step::RowStart => [row, 0],
            Step::RowEnd => [row, columns],
            Step::First => [0, column],
            Step::Last => [rows, column],
        };
        self.select(at, extends, cx);
    }

    /// To the next element, and from the end of a row to the next row
    fn go_on(&mut self, is_back: bool, cx: &mut Context<Self>) {
        let [rows, columns] = extent(&self.size(cx));
        let [row, column] = self.at();
        let at = match is_back {
            false if column + 1 < columns => [row, column + 1],
            false if row + 1 < rows => [row + 1, 0],
            true if column > 0 => [row, column - 1],
            true if row > 0 => [row - 1, columns.saturating_sub(1)],
            _ => [row, column],
        };
        self.select(at, false, cx);
    }

    // Editing

    fn is_editable(&self, cx: &App) -> bool {
        self.parts.store.read(cx).is_editable()
    }

    /// Change the array. What is wrong is shown below the table.
    fn change(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Transaction, NodeId, &str) -> Result<(), binc::error::Error>,
    ) -> bool {
        let (id, name) = (self.id, self.name.clone());
        let change = |store: &mut Store, cx: &mut Context<Store>| {
            store.edit_values(cx, |tx| change(tx, id, &name))
        };
        let result = self.parts.store.update(cx, change);
        self.error = result.err();
        cx.notify();
        self.error.is_none()
    }

    /// Write in the selected element, over its text or after it
    fn start(&mut self, typed: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(array) = self.array(cx).filter(|_| self.is_editable(cx)) else {
            return;
        };
        let [row, column] = self.at();
        let found = texts(
            array,
            &self.position,
            &[row..row + 1, column..column + 1],
            self.digits(cx),
        );
        let Some(now) = found.into_iter().flatten().next() else {
            return;
        };
        let size = array.size().to_vec();
        let field = cx.new(|cx| Field::new("", window, cx));
        field.update(cx, |field, cx| {
            field.set_text(if typed.is_some() { "" } else { &now }, cx);
            field.focus(window, cx);
            if let Some(typed) = typed {
                field.insert(typed, window, cx);
            }
        });
        let subscription =
            cx.subscribe_in(&field, window, |this, _, event, window, cx| match event {
                FieldEvent::Changed => {
                    this.error = None;
                    cx.notify();
                }
                FieldEvent::Finished => {
                    if this.commit(cx) {
                        this.focus_handle.focus(window, cx);
                        this.go(Step::Down, false, cx);
                    }
                }
                FieldEvent::Escaped => {
                    this.editing = None;
                    this.error = None;
                    this.focus_handle.focus(window, cx);
                    cx.notify();
                }
                FieldEvent::Left => _ = this.commit(cx),
            });
        self.anchor = None;
        self.error = None;
        self.editing = Some(Editing {
            field,
            before: now.into(),
            size,
            _subscription: subscription,
        });
        self.reveal();
        cx.notify();
    }

    /// Store what was typed. Returns false if that isn't possible, and then the field stays.
    pub fn commit(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(editing) = &mut self.editing else {
            return true;
        };
        let text = editing.field.read(cx).text().clone();
        if text == editing.before {
            self.editing = None;
            self.error = None;
            cx.notify();
            return true;
        }
        let started = editing.size.clone();
        let size = self.size(cx);
        if size != started {
            if let Some(editing) = &mut self.editing {
                editing.size = size;
            }
            self.error = Some(
                "Somebody has changed the size of this table, so this can be another element now. Press enter to set it."
                    .to_string(),
            );
            cx.notify();
            return false;
        }
        let Some(element) = self.array(cx).map(Array::element) else {
            self.editing = None;
            return true;
        };
        let position = self.position.clone();
        let one = element_bytes(element, &text, self.digits(cx)).and_then(|bytes| {
            Array::from_bytes(element, &vec![1; position.len()], &bytes).map_err(|e| e.to_string())
        });
        let is_done = match one {
            Ok(one) => self.change(cx, |tx, id, name| {
                tx.update_array(id, name, &position, &one)
            }),
            Err(e) => {
                self.error = Some(e);
                false
            }
        };
        if is_done {
            self.editing = None;
        }
        cx.notify();
        is_done
    }

    /// Before another element is selected with a key
    fn commit_and_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let is_done = self.commit(cx);
        if is_done {
            self.focus_handle.focus(window, cx);
        }
        is_done
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let modifiers = event.keystroke.modifiers;
        let is_command = modifiers.control || modifiers.platform;
        let typed = event.keystroke.key_char.as_deref();
        let typed = typed.filter(|t| !is_command && !t.chars().any(char::is_control));
        if let (None, Some(typed)) = (&self.editing, typed) {
            self.start(Some(typed), window, cx);
            cx.stop_propagation();
        }
    }

    fn clear(&mut self, cx: &mut Context<Self>) {
        let Some(element) = self.array(cx).map(Array::element) else {
            return;
        };
        let (start, size) = part(&self.position, &self.selection());
        match zeros(element, &size) {
            Ok(zeros) => {
                _ = self.change(cx, |tx, id, name| tx.update_array(id, name, &start, &zeros))
            }
            Err(e) => self.error = Some(e),
        }
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        let [rows, columns] = self.selection();
        if rows.len().saturating_mul(columns.len()) > MOST_COPIED {
            self.error = Some("This is too much to copy it".to_string());
            return cx.notify();
        }
        let digits = self.digits(cx);
        let lines = self
            .array(cx)
            .map(|a| texts(a, &self.position, &[rows, columns], digits));
        let lines = lines.unwrap_or_default().into_iter().map(|l| l.join("\t"));
        let text = lines.collect::<Vec<_>>().join("\n");
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    /// Lines with tabs, as other programs with tables write them
    fn paste(&mut self, cx: &mut Context<Self>) {
        let text = cx.read_from_clipboard().and_then(|item| item.text());
        let (Some(text), Some(array)) = (text, self.array(cx)) else {
            return;
        };
        let (element, digits) = (array.element(), self.digits(cx));
        let [rows, columns] = extent(array.size());
        let [row, column] = self.at();
        let read = || {
            let lines: Vec<Vec<&str>> = text
                .trim_end_matches(['\n', '\r'])
                .lines()
                .map(|line| line.split('\t').collect())
                .collect();
            let width = lines.first().map_or(0, Vec::len);
            if lines.iter().any(|line| line.len() != width) {
                return Err("The rows in the clipboard have different lengths".to_string());
            }
            if lines.len() > rows - row || width > columns - column {
                let (height, rows, columns) = (lines.len(), rows - row, columns - column);
                return Err(format!(
                    "The clipboard has {height} × {width} elements, and here is only space for {rows} × {columns}"
                ));
            }
            let mut bytes = vec![];
            for text in lines.iter().flatten() {
                bytes.extend(element_bytes(element, text, digits)?);
            }
            let last = [row + lines.len() - 1, column + width - 1];
            let ranges = [row..last[0] + 1, column..last[1] + 1];
            let (start, size) = part(&self.position, &ranges);
            let new = Array::from_bytes(element, &size, &bytes).map_err(|e| e.to_string())?;
            Ok((start, new, last))
        };
        match read() {
            Ok((start, new, last)) => {
                if self.change(cx, |tx, id, name| tx.update_array(id, name, &start, &new)) {
                    self.anchor = Some(last);
                }
            }
            Err(e) => self.error = Some(e),
        }
        cx.notify();
    }

    /// Add a row or a column with zeros
    fn insert(&mut self, axis: usize, at: usize, cx: &mut Context<Self>) {
        let Some(array) = self.array(cx) else {
            return;
        };
        let mut size = array.size().to_vec();
        let in_array = self.axis(axis);
        size[in_array] = 1;
        match zeros(array.element(), &size) {
            Ok(zeros) => {
                let is_done = self.change(cx, |tx, id, name| {
                    tx.splice_array(id, name, in_array, at, 0, &zeros)
                });
                if is_done {
                    let mut new = self.at();
                    new[axis] = at;
                    self.select(new, false, cx);
                }
            }
            Err(e) => self.error = Some(e),
        }
        cx.notify();
    }

    /// Remove the selected rows or columns
    fn cut(&mut self, axis: usize, cx: &mut Context<Self>) {
        let range = self.selection()[axis].clone();
        let in_array = self.axis(axis);
        if self.change(cx, |tx, id, name| tx.cut_array(id, name, in_array, range)) {
            self.anchor = None;
        }
    }

    /// The dimension of the array that has the rows (0) or the columns (1)
    fn axis(&self, axis: usize) -> usize {
        (self.position.len() + axis).saturating_sub(2)
    }

    fn menu(&mut self, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let entity = cx.entity();
        let entry = |text: String, icon, act: Act| {
            let entity = entity.clone();
            Entry::new(text, icon, move |_, cx| entity.update(cx, act))
        };
        let mut entries = vec![entry("Copy".to_string(), Some(Icon::Copy), Grid::copy)];
        if self.is_editable(cx) {
            entries.push(entry("Paste".to_string(), None, Grid::paste));
            entries.push(entry("Set to zero".to_string(), None, Grid::clear));
            let adds: [(&str, usize, Act); 4] = [
                ("Add a row above", 0, |g, cx| {
                    g.insert(0, g.selection()[0].start, cx)
                }),
                ("Add a row below", 0, |g, cx| {
                    g.insert(0, g.selection()[0].end, cx)
                }),
                ("Add a column before", 1, |g, cx| {
                    g.insert(1, g.selection()[1].start, cx)
                }),
                ("Add a column after", 1, |g, cx| {
                    g.insert(1, g.selection()[1].end, cx)
                }),
            ];
            let has_columns = self.position.len() > 1;
            let is_there = |axis: usize| axis == 0 || has_columns;
            entries.push(Entry::Line);
            for (text, _, act) in adds.into_iter().filter(|(_, axis, _)| is_there(*axis)) {
                entries.push(entry(text.to_string(), Some(Icon::Plus), act));
            }
            entries.push(Entry::Line);
            let counts = self.selection().map(|range| range.len());
            let cuts: [(&str, usize, Act); 2] = [
                ("row", 0, |g, cx| g.cut(0, cx)),
                ("column", 1, |g, cx| g.cut(1, cx)),
            ];
            for (what, axis, act) in cuts.into_iter().filter(|(_, axis, _)| is_there(*axis)) {
                let text = match counts[axis] {
                    1 => format!("Remove the {what}"),
                    n => format!("Remove {n} {what}s"),
                };
                entries.push(entry(text, Some(Icon::Close), act));
            }
        }
        self.parts.overlays.update(cx, |overlays, cx| {
            overlays.menu(position, entries, window, cx);
        });
    }

    fn ask_position(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let entity = cx.entity();
        let size = self.size(cx);
        let now = self.position.iter().map(ToString::to_string);
        let input = Input::new("Position", now.collect::<Vec<_>>().join(", "));
        let accept = move |texts: &[SharedString], _: &mut Window, cx: &mut App| {
            let numbers = texts[0].split([',', ' ']).filter(|t| !t.is_empty());
            let numbers: Option<Vec<usize>> = numbers.map(|t| t.parse().ok()).collect();
            let numbers = numbers.filter(|n| n.len() == size.len());
            let position = numbers.ok_or("Write a number for each dimension, such as 1000, 2")?;
            if position.iter().zip(&size).any(|(at, size)| at >= size) {
                let sizes: Vec<_> = size.iter().map(ToString::to_string).collect();
                return Err(format!("The table is only {} large", sizes.join(" × ")));
            }
            entity.update(cx, |this, cx| {
                this.position = position;
                this.select(this.at(), false, cx);
            });
            Ok(())
        };
        let text = "Rows and columns begin with 0. With more dimensions, the last two are the row and the column.";
        self.parts.overlays.update(cx, |overlays, cx| {
            overlays.dialog(
                "Go to an element",
                text,
                vec![input],
                "Go",
                accept,
                window,
                cx,
            );
        });
    }

    // Scrolling

    fn scroll_to(&mut self, axis: usize, first: usize, cx: &mut Context<Self>) {
        let count = extent(&self.size(cx))[axis];
        let first = first.min(count.saturating_sub(self.fitting[axis]));
        if self.first[axis] != first {
            self.first[axis] = first;
            cx.notify();
        }
    }

    fn on_wheel(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let delta = event.delta.pixel_delta(px(ROW));
        let before = self.first;
        for (axis, (delta, unit)) in [(delta.y, ROW), (delta.x, COLUMN)].into_iter().enumerate() {
            self.rest[axis] -= f32::from(delta);
            let steps = (self.rest[axis] / unit).trunc();
            self.rest[axis] -= steps * unit;
            let first = self.first[axis].saturating_add_signed(steps as isize);
            self.scroll_to(axis, first, cx);
            // There is nothing more in this direction
            if steps != 0. && self.first[axis] == before[axis] {
                self.rest[axis] = 0.;
                return;
            }
        }
        // At the end, what is around the table scrolls
        cx.stop_propagation();
    }

    /// Scroll as if the middle of the thumb was at a place in the bar
    fn drag_to(&mut self, axis: usize, position: Point<Pixels>, cx: &mut Context<Self>) {
        let (from, length) = match axis {
            0 => (self.area.top() + px(ROW), self.area.size.height - px(ROW)),
            _ => (self.area.left(), self.area.size.width),
        };
        let at = if axis == 0 { position.y } else { position.x };
        let count = extent(&self.size(cx))[axis];
        let hidden = count.saturating_sub(self.fitting[axis]);
        let thumb = thumb_length(length, self.fitting[axis], count);
        let free = f64::from(length - thumb).max(1.);
        let share = (f64::from(at - from - thumb / 2.) / free).clamp(0., 1.);
        self.scroll_to(axis, (share * hidden as f64).round() as usize, cx);
    }

    fn bar(&self, axis: usize, count: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = cx.global::<Theme>().clone();
        let hidden = count.checked_sub(self.fitting[axis]).filter(|n| *n > 0)?;
        let length = match axis {
            0 => self.area.size.height - px(ROW),
            _ => self.area.size.width,
        };
        let size = thumb_length(length, self.fitting[axis], count);
        let share = self.first[axis] as f64 / hidden as f64;
        let start = (length - size) * share as f32;
        let thumb = div()
            .absolute()
            .rounded_full()
            .bg(theme.muted.opacity(0.5))
            .map(|thumb| match axis {
                0 => thumb.top(start).left(px(2.)).h(size).w(px(BAR - 4.)),
                _ => thumb.left(start).top(px(2.)).w(size).h(px(BAR - 4.)),
            });
        let grid = cx.entity_id();
        let bar = div()
            .id(("scroll", axis))
            .mark(|| format!("scroll {axis}"))
            .absolute()
            .occlude()
            .bg(theme.background)
            .map(|bar| match axis {
                0 => bar.top(px(ROW)).right_0().bottom_0().w(px(BAR)),
                _ => bar.left_0().right_0().bottom_0().h(px(BAR)),
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.drag_to(axis, event.position, cx);
                }),
            )
            .on_drag(Thumb { grid, axis }, |thumb, _, _, cx| cx.new(|_| *thumb))
            .child(thumb);
        Some(bar.into_any_element())
    }

    fn cell(
        &self,
        [row, column]: [usize; 2],
        text: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.global::<Theme>().clone();
        let [rows, columns] = self.selection();
        let is_in = rows.contains(&row) && columns.contains(&column);
        let is_current = self.at() == [row, column];
        let is_focused = self.focus_handle.contains_focused(window, cx);
        let editing = self.editing.as_ref().filter(|_| is_current);
        let is_left = column - self.first[1] <= self.fitting[1] / 2;
        let field = editing.map(|editing| {
            let field = div()
                .absolute()
                .top_0()
                .w(px(2. * COLUMN))
                .px_1()
                .border_1()
                .border_color(theme.accent)
                .bg(theme.background)
                .child(editing.field.clone());
            // Over the elements next to it
            deferred(match is_left {
                true => field.left_0(),
                false => field.right_0(),
            })
        });
        div()
            .id(SharedString::from(format!("cell {row} {column}")))
            .mark(|| format!("cell {row} {column}"))
            .relative()
            .w(px(COLUMN))
            .h(px(ROW))
            .flex_none()
            .px_1()
            .border_1()
            .border_color(match is_current && is_focused {
                true => theme.accent,
                false => theme.border.opacity(0.6),
            })
            .when(is_in && is_focused, |cell| cell.bg(theme.selected))
            .child(div().truncate().text_right().child(text.to_string()))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    let is_here = this.at() == [row, column];
                    if this.editing.is_some() && is_here || !this.commit_and_focus(window, cx) {
                        return;
                    }
                    this.error = None;
                    this.select([row, column], event.modifiers.shift, cx);
                    if event.click_count == 2 {
                        this.start(None, window, cx);
                    }
                    cx.stop_propagation();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    if !this.commit_and_focus(window, cx) {
                        return;
                    }
                    let [rows, columns] = this.selection();
                    if !rows.contains(&row) || !columns.contains(&column) {
                        this.select([row, column], false, cx);
                    }
                    this.menu(event.position, window, cx);
                    cx.stop_propagation();
                }),
            )
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                let is_selecting = event.pressed_button == Some(MouseButton::Left);
                if is_selecting && this.editing.is_none() && this.at() != [row, column] {
                    this.select([row, column], true, cx);
                }
            }))
            .children(field)
            .into_any_element()
    }

    /// The other dimensions, of which one position is shown
    fn layers(&self, size: &[usize], cx: &mut Context<Self>) -> Vec<AnyElement> {
        let count = size.len().saturating_sub(2);
        let layers = (0..count).map(|axis| {
            let (at, last) = (self.position[axis], size[axis].saturating_sub(1));
            let step = |name: &str, kind: Icon, to: usize, cx: &mut Context<Self>| {
                icon_button(SharedString::from(format!("{name} {axis}")), kind, name, cx)
                    .mark(|| format!("{name} {axis}"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.commit(cx) && axis < this.position.len() {
                            this.position[axis] = to;
                            cx.notify();
                        }
                    }))
            };
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(format!("Dimension {axis}: {at} of 0 to {last}"))
                .child(step("Previous", Icon::Back, at.saturating_sub(1), cx))
                .child(step("Next", Icon::Right, (at + 1).min(last), cx))
                .into_any_element()
        });
        layers.collect()
    }
}

/// Long enough to be caught with the mouse
fn thumb_length(bar: Pixels, fitting: usize, count: usize) -> Pixels {
    let share = (fitting as f64 / count.max(1) as f64).min(1.);
    (bar * share as f32).max(px(24.)).min(bar.max(px(0.)))
}

impl Render for Grid {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>().clone();
        let size = self.size(cx);
        self.clamp(&size);
        let [rows, columns] = extent(&size);
        let is_empty = size.contains(&0) || size.is_empty();
        let list = |axis: usize, count: usize| {
            // One more, of which a part is visible
            let end = self.first[axis].saturating_add(self.fitting[axis] + 1);
            self.first[axis]..end.min(count)
        };
        let shown = [list(0, rows), list(1, columns)];
        let array = self.array(cx).filter(|_| !is_empty);
        let digits = self.digits(cx);
        let lines = array.map_or(vec![], |a| texts(a, &self.position, &shown, digits));
        let [row, column] = self.at();
        let current = array.map(|a| {
            let one = texts(
                a,
                &self.position,
                &[row..row + 1, column..column + 1],
                digits,
            );
            one.into_iter().flatten().next().unwrap_or_default()
        });
        let description = array.map(ToString::to_string).unwrap_or_default();

        // As wide as the longest number of a row
        let digits = shown[0].end.max(1).ilog10() + 1;
        let margin = px(10. + 7. * digits as f32);
        let head = div()
            .flex()
            .h(px(ROW))
            .text_color(theme.muted)
            .child(div().w(margin).flex_none())
            .children(shown[1].clone().map(|column| {
                let head = div().w(px(COLUMN)).flex_none().px_1().text_right();
                // A list has only one, without a number
                head.child(if size.len() > 1 {
                    column.to_string()
                } else {
                    String::new()
                })
            }));
        let mut body = vec![];
        for (row, texts) in shown[0].clone().zip(&lines) {
            let cells = shown[1].clone().zip(texts);
            let cells = cells.map(|(column, text)| self.cell([row, column], text, window, cx));
            let cells: Vec<_> = cells.collect();
            let number = div().w(margin).flex_none().pt(px(1.)).pr_1().text_right();
            let number = number.text_color(theme.muted).child(row.to_string());
            body.push(div().flex().h(px(ROW)).child(number).children(cells));
        }

        let entity = cx.entity();
        let has_bar = |axis: usize, count: usize| count > self.fitting[axis];
        let bars = [(0, rows), (1, columns)];
        let space = bars.map(|(axis, count)| if has_bar(axis, count) { BAR } else { 0. });
        let measure = canvas(
            move |area, window, cx| {
                let free = area.size.width - margin - px(space[0]);
                let fitting = [
                    f32::from(area.size.height - px(ROW + space[1])) / ROW,
                    f32::from(free) / COLUMN,
                ];
                let fitting = fitting.map(|n| (n + 0.01).max(1.) as usize);
                if entity.read(cx).area != area || entity.read(cx).fitting != fitting {
                    // Drawing has begun, so this is for the next frame
                    window.defer(cx, move |_, cx| {
                        entity.update(cx, |this, cx| {
                            (this.area, this.fitting) = (area, fitting);
                            cx.notify();
                        });
                    });
                }
            },
            |_, _, _, _| {},
        );
        let few = ROW * (rows.min(FEW_ROWS) + 1) as f32 + space[1] + 1.;
        let table = div()
            .id("elements")
            .mark(|| "table".to_string())
            .relative()
            .overflow_hidden()
            .map(|table| match self.is_large {
                true => table.flex_1().min_h_0(),
                false => table.h(px(few)).flex_none(),
            })
            .on_scroll(cx.listener(Self::on_wheel))
            .child(measure.absolute().size_full())
            .child(head)
            .children(body)
            .children(self.bar(0, rows, cx))
            .children(self.bar(1, columns, cx));

        let is_editable = self.is_editable(cx);
        let add = (rows == 0 && is_editable).then(|| {
            text_button("add row", "Add a row", cx)
                .mark(|| "add row".to_string())
                .on_click(cx.listener(|this, _, _, cx| this.insert(0, 0, cx)))
        });
        let position = current.map(|text| {
            let name = match size.len() {
                1 => format!("Element {row}"),
                _ => format!("Row {row}, column {column}"),
            };
            let position = link("position", name, cx)
                .flex_none()
                .mark(|| "position".to_string())
                .on_click(cx.listener(|this, _, window, cx| this.ask_position(window, cx)));
            let text = div().min_w_0().truncate().child(text);
            div().flex().gap_2().child(position).child(text)
        });
        let (kind, says) = match self.is_large {
            true => (Icon::Close, "Show the tree again"),
            false => (Icon::Large, "Show more of it"),
        };
        let enlarge = icon_button("enlarge", kind, says, cx)
            .mark(|| "enlarge".to_string())
            .on_click(cx.listener(|this, _, window, cx| {
                this.enlarge(!this.is_large, window, cx);
            }));
        let title = match self.is_large {
            true => format!("{}: {description}", self.name),
            false => description,
        };
        div()
            .key_context(CONTEXT)
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key))
            .on_action(cx.listener(|this, action: &Go, window, cx| {
                if this.commit_and_focus(window, cx) {
                    this.go(action.step, action.select, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Next, window, cx| {
                if this.commit_and_focus(window, cx) {
                    this.go_on(false, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Previous, window, cx| {
                if this.commit_and_focus(window, cx) {
                    this.go_on(true, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Edit, window, cx| this.start(None, window, cx)))
            .on_action(cx.listener(|this, _: &Clear, _, cx| this.clear(cx)))
            .on_action(cx.listener(|this, _: &Copy, _, cx| this.copy(cx)))
            .on_action(cx.listener(|this, _: &Paste, _, cx| this.paste(cx)))
            .on_action(cx.listener(|this, _: &SelectAll, _, cx| {
                let extent = extent(&this.size(cx));
                this.anchor = Some([0, 0]);
                this.set_at(extent.map(|count| count.saturating_sub(1)));
                cx.notify();
            }))
            .on_action(
                cx.listener(|this, _: &Leave, window, cx| match this.is_large {
                    true => this.enlarge(false, window, cx),
                    false => cx.propagate(),
                }),
            )
            .on_drag_move(cx.listener(|this, event: &DragMoveEvent<Thumb>, _, cx| {
                let thumb = *event.drag(cx);
                if thumb.grid == cx.entity_id() {
                    this.drag_to(thumb.axis, event.event.position, cx);
                }
            }))
            .flex()
            .flex_col()
            .gap_1()
            .when(self.is_large, |grid| grid.size_full().p_2())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(title)
                    .child(enlarge),
            )
            .children(self.layers(&size, cx))
            .child(table.text_xs())
            .children(add)
            .children(position)
            .children(
                self.error
                    .clone()
                    .map(|e| div().text_xs().text_color(theme.warning).child(e)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_of(element: ElementType, bytes: &[u8]) -> String {
        let array = Array::from_bytes(element, &[1], bytes).unwrap();
        table(&array, 0).rows[0][0].clone()
    }

    #[test]
    fn elements() {
        let bytes = |element, text| element_bytes(element, text, 0);
        assert_eq!(
            bytes(ElementType::F32, " 1.5 ").unwrap(),
            1.5f32.to_be_bytes()
        );
        assert_eq!(bytes(ElementType::Bool, "true").unwrap(), [1]);
        assert_eq!(bytes(ElementType::U24, "16777215").unwrap(), [255; 3]);
        for (element, text) in [
            (ElementType::U8, "300"),
            (ElementType::U24, "16777216"),
            (ElementType::I24, "8388608"),
            (ElementType::I24, "-8388609"),
            (ElementType::F16, "one"),
            (ElementType::Bool, "yes"),
        ] {
            assert!(bytes(element, text).is_err(), "{text}");
        }
        for text in ["-8388608", "-1", "0", "8388607"] {
            assert_eq!(
                text_of(ElementType::I24, &bytes(ElementType::I24, text).unwrap()),
                text
            );
        }
    }

    #[test]
    fn all_numbers_with_16_bits() {
        for bits in 0..=u16::MAX {
            let text = text_of(ElementType::F16, &bits.to_be_bytes());
            let back = element_bytes(ElementType::F16, &text, 0).unwrap();
            match text.as_str() {
                "NaN" => assert_eq!(text_of(ElementType::F16, &back), "NaN"),
                _ => assert_eq!(back, bits.to_be_bytes(), "{text}"),
            }
        }
        // Halfway between two numbers, and too large
        assert_eq!(half(1. + 2f64.powi(-11)), half(1.));
        assert_eq!(half(1. + 3. * 2f64.powi(-11)), half(1. + 2f64.powi(-9)));
        assert_eq!((half(65519.), half(65520.)), (0x7BFF, 0x7C00));
        assert_eq!((half(1e300), half(-1e300)), (0x7C00, 0xFC00));
    }

    #[test]
    fn a_part_of_a_table() {
        let numbers: Vec<u16> = (0..2 * 40 * 20).collect();
        let array = Array::new(&[2, 40, 20], &numbers).unwrap();
        let found = texts(&array, &[1, 0, 0], &[3..40, 2..19], 0);
        assert_eq!((found.len(), found[0].len()), (37, 17));
        for (row, line) in found.iter().enumerate() {
            for (column, text) in line.iter().enumerate() {
                let number = 800 + (row + 3) * 20 + column + 2;
                assert_eq!(*text, number.to_string());
            }
        }
        let list = Array::new(&[100], &numbers[..100]).unwrap();
        assert_eq!(texts(&list, &[0], &[98..100, 0..1], 0), [["98"], ["99"]]);
    }
}
