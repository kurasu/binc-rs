//! What is in a folder, and a look into what is selected

use super::Problem;
use super::place::{Item, Place, Sources};
use super::style::{self, accent, dim, panel, scroll, short};
use binc_repo::{Error, Kind, View};
use binc_view::search::Query;
use ratatui::prelude::*;
use ratatui::widgets::{Paragraph, Wrap};
use std::time::{Duration, Instant};

/// Larger documents are only read for a preview when somebody asks for it
const SMALL: u64 = 4_000_000;
/// The same for documents that have to be received first
const SMALL_ON_SERVER: u64 = 1_000_000;
const PATIENCE: Duration = Duration::from_secs(30);

/// What is shown next to the list
pub enum Preview {
    Loading(Instant),
    /// It would have to be received or read completely, so not without asking
    Ask,
    Folder(Vec<Item>),
    Document(Vec<Line<'static>>),
    Failed(String),
}

impl Preview {
    /// Whether this can be loaded without asking
    fn is_small(place: &Place, item: &Item) -> bool {
        let limit = match place {
            Place::Server(_) if !matches!(item.kind, Kind::Document { .. }) => {
                return item.is_directory;
            }
            Place::Server(_) => SMALL_ON_SERVER,
            _ => SMALL,
        };
        item.is_directory || item.size.is_some_and(|size| size <= limit)
    }

    /// Read what is needed. This takes time.
    pub fn load(sources: &Sources, place: &Place, is_directory: bool) -> Preview {
        if is_directory {
            return match place.list(sources) {
                Ok(items) => Preview::Folder(items),
                Err(Error::LoginNeeded(_)) => {
                    Preview::Failed("This server wants you to log in. Press Enter for that.".into())
                }
                Err(e) => Preview::Failed(e.to_string()),
            };
        }
        match Preview::view(&sources.repo, place) {
            Ok(view) => Preview::Document(document_lines(&view, &place.name())),
            Err(e) => Preview::Failed(e),
        }
    }

    fn view(repo: &binc_repo::Repo, place: &Place) -> Result<View, String> {
        let path = match place {
            Place::Home => return Err("This is not a document".to_string()),
            Place::Local(path) => path,
            Place::Server(url) => {
                let doc = repo.open(url.to_string()).map_err(|e| e.to_string())?;
                doc.wait(PATIENCE).map_err(|e| e.to_string())?;
                return Ok(doc.view());
            }
        };
        // Without opening the file, which would lock it for others
        let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
        if !bytes.starts_with(b"binc") {
            return Err("This is not a binc document".to_string());
        }
        let doc = repo.open_bytes(&bytes).map_err(|e| e.to_string())?;
        Ok(doc.view())
    }
}

fn document_lines(view: &View, title: &str) -> Vec<Line<'static>> {
    let mut lines = vec![Line::styled(
        style::count(view.nodes().len(), "node"),
        dim(),
    )];
    if let Some(kind) = view.document_type() {
        lines.push(Line::styled(short(kind, 200), accent()));
    }
    lines.push(Line::default());
    lines.extend(super::tree::outline(view, &short(title, 100)));
    lines
}

pub struct Folder {
    pub place: Place,
    /// `None` as long as nothing is known about it
    items: Option<Vec<Item>>,
    /// The indexes of those that match the filter
    shown: Vec<usize>,
    pub filter: Query,
    /// Since when it is loading
    loading: Option<Instant>,
    error: Option<String>,
    /// An index in `shown`
    selected: usize,
    /// What to select once it is there
    wanted: Option<String>,
    top: usize,
    /// Where the rows are, for the mouse
    area: Rect,
    preview: Option<(Place, Preview)>,
}

impl Folder {
    /// `items` is what was there earlier, which is shown until the list has arrived
    pub fn new(place: Place, items: Option<Vec<Item>>, wanted: Option<String>) -> Folder {
        let mut folder = Folder {
            place,
            items: None,
            shown: vec![],
            filter: Query::default(),
            loading: Some(Instant::now()),
            error: None,
            selected: 0,
            wanted,
            top: 0,
            area: Rect::ZERO,
            preview: None,
        };
        if let Some(items) = items {
            folder.show(items);
        }
        folder
    }

    /// Where an item is
    pub fn place_of(&self, item: &Item) -> Place {
        let target = item.target.clone();
        target.unwrap_or_else(|| self.place.join(&item.name))
    }

    fn show(&mut self, items: Vec<Item>) {
        let same = self.selected_item().cloned();
        let wanted = self.wanted.take();
        self.items = Some(items);
        self.find(|item| match (&wanted, &same) {
            (Some(name), _) => item.name == *name,
            (None, Some(same)) => item.name == same.name && item.target == same.target,
            (None, None) => false,
        });
    }

    /// Find out what matches the filter, and select something there if it is possible
    fn find(&mut self, is_wanted: impl Fn(&Item) -> bool) {
        let items = self.items.as_deref().unwrap_or_default();
        self.shown = (0..items.len())
            .filter(|i| self.filter.matches(&items[*i].name))
            .collect();
        let same = self.shown.iter().position(|i| is_wanted(&items[*i]));
        let last = self.shown.len().saturating_sub(1);
        self.selected = same.unwrap_or(self.selected).min(last);
    }

    /// Select something by its name, now or when the list is here
    pub fn select_name(&mut self, name: &str) {
        self.find(|item| item.name == name);
        self.wanted = Some(name.to_string());
    }

    /// Only show what has these words in its name
    pub fn set_filter(&mut self, filter: Query) {
        let same = self.selected_item().cloned();
        self.filter = filter;
        self.find(|item| Some(item) == same.as_ref());
    }

    /// The number of items that match, and of all
    pub fn counts(&self) -> (usize, usize) {
        (self.shown.len(), self.items.as_ref().map_or(0, Vec::len))
    }

    pub fn set_result(&mut self, result: Result<Vec<Item>, Problem>) {
        self.loading = None;
        match result {
            Ok(items) => {
                self.show(items);
                self.error = None;
            }
            Err(e) => self.error = Some(e.text),
        }
    }

    pub fn load_again(&mut self) {
        self.loading = Some(Instant::now());
        self.preview = None;
    }

    pub fn selected_item(&self) -> Option<&Item> {
        self.items.as_ref()?.get(*self.shown.get(self.selected)?)
    }

    pub fn go(&mut self, distance: isize) {
        let last = self.shown.len().saturating_sub(1);
        self.selected = self.selected.saturating_add_signed(distance).min(last);
    }

    pub fn page(&self) -> isize {
        isize::from(self.area.height.max(2) as i16) - 1
    }

    /// Returns true if the row was selected already
    pub fn click(&mut self, position: Position) -> bool {
        if !self.area.contains(position) {
            return false;
        }
        let index = self.top + usize::from(position.y - self.area.y);
        if index >= self.shown.len() {
            return false;
        }
        std::mem::replace(&mut self.selected, index) == index
    }

    /// The item whose preview has to be loaded now, if there is one. `is_wanted` is true if somebody asked for it.
    pub fn next_preview(&mut self, is_wanted: bool) -> Option<(Place, bool)> {
        let item = self.selected_item()?;
        let place = self.place_of(item);
        let is_directory = item.is_directory;
        let is_small = Preview::is_small(&place, item);
        let is_other = item.kind == Kind::Other;
        match &self.preview {
            Some((p, Preview::Ask)) if *p == place && !is_wanted => return None,
            Some((p, preview)) if *p == place && !matches!(preview, Preview::Ask) => return None,
            _ => {}
        }
        if is_other {
            let text = "This is not a binc document".to_string();
            self.preview = Some((place, Preview::Failed(text)));
            return None;
        }
        if !is_small && !is_wanted {
            self.preview = Some((place, Preview::Ask));
            return None;
        }
        self.preview = Some((place.clone(), Preview::Loading(Instant::now())));
        Some((place, is_directory))
    }

    pub fn set_preview(&mut self, place: Place, preview: Preview) {
        // Something else may be selected by now
        if self.preview.as_ref().is_some_and(|(p, _)| *p == place) {
            self.preview = Some((place, preview));
        }
    }

    pub fn next_frame(&self) -> Option<Duration> {
        let is_loading = matches!(self.preview, Some((_, Preview::Loading(_))));
        (is_loading || self.loading.is_some()).then_some(style::frame_delay())
    }

    pub fn status_line(&self) -> Line<'static> {
        match (&self.loading, &self.items) {
            (Some(since), _) => Line::styled(style::spinner(since.elapsed()), accent()),
            (None, Some(items)) if self.filter.is_empty() => {
                Line::styled(style::count(items.len(), "item"), dim())
            }
            (None, Some(items)) => {
                let text = format!("{} of {} items", self.shown.len(), items.len());
                Line::styled(text, accent())
            }
            (None, None) => Line::default(),
        }
    }

    pub fn draw(&mut self, frame: &mut Frame, area: Rect) {
        let [left, right] = style::two_panels(area).unwrap_or([area, Rect::ZERO]);
        self.draw_list(frame, left);
        if !right.is_empty() {
            self.draw_preview(frame, right);
        }
    }

    fn draw_list(&mut self, frame: &mut Frame, area: Rect) {
        let block = panel(&short(&self.place.name(), 60));
        self.area = block.inner(area);
        frame.render_widget(block, area);
        let Some(items) = &self.items else {
            if let Some(error) = &self.error {
                message(frame, self.area, error, Color::Red.into());
            }
            return;
        };
        if items.is_empty() {
            message(frame, self.area, "Nothing is here yet", dim());
        } else if self.shown.is_empty() {
            message(frame, self.area, "Nothing has this in its name", dim());
        }
        let mut height = usize::from(self.area.height);
        // The list from before is still shown
        if let Some(error) = &self.error {
            height = height.saturating_sub(1);
            let line = Rect::new(
                self.area.x,
                self.area.bottom().saturating_sub(1),
                area.width - 2,
                1,
            );
            frame.render_widget(Line::styled(short(error, 200), Color::Red), line);
        }
        self.top = scroll(self.top, self.selected, height, self.shown.len());
        let buffer = frame.buffer_mut();
        let columns = Columns::new(items, self.area.width);
        let rows = self.shown.iter().enumerate().skip(self.top).take(height);
        for (y, (index, item)) in (self.area.y..).zip(rows) {
            let line = Rect::new(self.area.x, y, self.area.width, 1);
            draw_item(buffer, line, &items[*item], columns);
            if index == self.selected {
                buffer.set_style(line, style::selected());
            }
        }
    }

    fn draw_preview(&self, frame: &mut Frame, area: Rect) {
        let title = self.selected_item().map(|i| short(&i.name, 60));
        let block = panel(&title.unwrap_or_default());
        let inner = block.inner(area).inner(Margin::new(1, 0));
        frame.render_widget(block, area);
        match self.preview.as_ref().map(|(_, preview)| preview) {
            None => {}
            Some(Preview::Loading(since)) => {
                // No flicker if it is fast
                if since.elapsed() > Duration::from_millis(150) {
                    frame.render_widget(style::spinner(since.elapsed()), inner);
                }
            }
            Some(Preview::Ask) => {
                let size = self.selected_item().and_then(|i| i.size);
                let size = size.map_or(String::new(), style::size);
                let text = "Press space to look inside, or Enter to open";
                frame.render_widget(Paragraph::new(vec![size.into(), text.into()]), inner);
            }
            Some(Preview::Failed(reason)) => message(frame, inner, reason, dim()),
            Some(Preview::Folder(items)) => {
                if items.is_empty() {
                    message(frame, inner, "Nothing is here yet", dim());
                }
                let columns = Columns::new(items, inner.width);
                for (item, y) in items.iter().zip(inner.y..inner.bottom()) {
                    let line = Rect::new(inner.x, y, inner.width, 1);
                    draw_item(frame.buffer_mut(), line, item, columns);
                }
            }
            Some(Preview::Document(lines)) => {
                let lines = lines.iter().take(inner.height.into()).cloned();
                frame.render_widget(Paragraph::new(lines.collect::<Vec<_>>()), inner);
            }
        }
    }
}

pub fn message(frame: &mut Frame, area: Rect, text: &str, style: Style) {
    let text = short(text, 1000);
    let text = Paragraph::new(text).style(style).wrap(Wrap { trim: true });
    frame.render_widget(text, area);
}

/// What is shown next to the names
#[derive(Clone, Copy)]
struct Columns {
    kinds: bool,
    sizes: bool,
}

impl Columns {
    /// Those that there is something for, and space
    fn new(items: &[Item], width: u16) -> Columns {
        Columns {
            kinds: width >= 50 && items.iter().any(|i| i.document_type().is_some()),
            sizes: width >= 30 && items.iter().any(|i| i.size.is_some()),
        }
    }
}

const KIND_WIDTH: u16 = 16;
const SIZE_WIDTH: u16 = 14;

/// A name on the left, and what is known about it on the right
fn draw_item(buffer: &mut Buffer, area: Rect, item: &Item, columns: Columns) {
    let name = short(&item.name, 300);
    let mut name = match (item.is_directory, &item.target) {
        (true, None) => Line::styled(format!(" ▸ {name}/"), accent().add_modifier(Modifier::BOLD)),
        (true, Some(_)) => Line::from(Span::styled(
            format!(" ▸ {name}"),
            accent().add_modifier(Modifier::BOLD),
        )),
        // It can't be opened
        (false, _) if item.kind == Kind::Other => Line::styled(format!("   {name}"), dim()),
        (false, _) => Line::from(format!("   {name}")),
    };
    if !item.about.is_empty() {
        name.push_span(Span::styled(
            format!("  {}", short(&item.about, 200)),
            dim(),
        ));
    }
    let mut right = area.right();
    if columns.sizes {
        right -= SIZE_WIDTH;
        if let Some(size) = item.size {
            let age = item.time.map(style::age).unwrap_or_default();
            let text = Line::styled(format!("{:>8} {age:>4} ", style::size(size)), dim());
            buffer.set_line(right, area.y, &text, SIZE_WIDTH);
        }
    }
    if columns.kinds {
        right -= KIND_WIDTH;
        if let Some(kind) = item.document_type() {
            let text = Line::styled(style::short_type(kind), accent().patch(dim()));
            buffer.set_line(right, area.y, &text, KIND_WIDTH);
        }
    }
    // One column stays empty
    buffer.set_line(area.x, area.y, &name, (right - area.x).saturating_sub(1));
}

/// The places that were used last, next to a folder
pub fn draw_places(frame: &mut Frame, area: Rect, items: &[Item], current: &Place) -> Rect {
    let block = panel("Places");
    let inner = block.inner(area);
    frame.render_widget(block, area);
    // How far above the current place it is. The nearest one is marked.
    let shared = |item: &Item| {
        let target = item.target.as_ref()?;
        let mut above = std::iter::successors(Some(current.clone()), Place::parent);
        above.position(|place| place == *target)
    };
    let nearest = items.iter().filter_map(shared).min();
    let columns = Columns {
        kinds: false,
        sizes: false,
    };
    for (item, y) in items.iter().zip(inner.y..inner.bottom()) {
        let line = Rect::new(inner.x, y, inner.width, 1);
        let item = Item {
            about: String::new(),
            ..item.clone()
        };
        draw_item(frame.buffer_mut(), line, &item, columns);
        if nearest.is_some() && shared(&item) == nearest {
            // Not like a selection, because the keys are for the folder
            frame.buffer_mut().set_string(line.x, line.y, "▌", accent());
        }
    }
    inner
}
