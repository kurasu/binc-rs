//! What is in a folder, and a look into what is selected

use super::place::{Item, Place};
use super::style::{self, accent, dim, panel, scroll, short};
use binc_repo::{Repo, View};
use ratatui::prelude::*;
use ratatui::widgets::{Paragraph, Wrap};
use std::time::{Duration, Instant};

/// Larger documents are only read for a preview when somebody asks for it
const SMALL: u64 = 4_000_000;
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
    pub fn is_small(place: &Place, item: &Item) -> bool {
        let is_small = item.details.is_some_and(|(size, _)| size <= SMALL);
        item.is_directory || (is_small && !place.is_on_server())
    }

    /// Read what is needed. This takes time.
    pub fn load(repo: &Repo, place: &Place, is_directory: bool) -> Preview {
        if is_directory {
            return match place.list(repo) {
                Ok(items) => Preview::Folder(items),
                Err(e) => Preview::Failed(e.to_string()),
            };
        }
        match Preview::view(repo, place) {
            Ok(view) => Preview::Document(document_lines(&view, &place.name())),
            Err(e) => Preview::Failed(e),
        }
    }

    fn view(repo: &Repo, place: &Place) -> Result<View, String> {
        let path = match place {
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
    let mut lines = vec![Line::styled(format!("{} nodes", view.nodes().len()), dim())];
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
    /// Since when it is loading
    loading: Option<Instant>,
    error: Option<String>,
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

    fn show(&mut self, items: Vec<Item>) {
        let name = self.wanted.take();
        let name = name.or_else(|| Some(self.selected_item()?.name.clone()));
        let same = name.and_then(|name| items.iter().position(|i| i.name == name));
        let last = items.len().saturating_sub(1);
        self.selected = same.unwrap_or(self.selected).min(last);
        self.items = Some(items);
    }

    pub fn set_result(&mut self, result: Result<Vec<Item>, String>) {
        self.loading = None;
        match result {
            Ok(items) => {
                self.show(items);
                self.error = None;
            }
            Err(e) => self.error = Some(e),
        }
    }

    pub fn load_again(&mut self) {
        self.loading = Some(Instant::now());
        self.preview = None;
    }

    pub fn selected_item(&self) -> Option<&Item> {
        self.items.as_ref()?.get(self.selected)
    }

    pub fn go(&mut self, distance: isize) {
        let last = self.items.as_ref().map_or(0, Vec::len).saturating_sub(1);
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
        let count = self.items.as_ref().map_or(0, Vec::len);
        if index >= count {
            return false;
        }
        std::mem::replace(&mut self.selected, index) == index
    }

    /// The item whose preview has to be loaded now, if there is one. `is_wanted` is true if somebody asked for it.
    pub fn next_preview(&mut self, is_wanted: bool) -> Option<(Place, bool)> {
        let item = self.selected_item()?;
        let place = self.place.join(&item.name);
        let is_directory = item.is_directory;
        let is_small = Preview::is_small(&place, item);
        match &self.preview {
            Some((p, Preview::Ask)) if *p == place && !is_wanted => return None,
            Some((p, preview)) if *p == place && !matches!(preview, Preview::Ask) => return None,
            _ => {}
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
        (is_loading || self.loading.is_some()).then_some(Duration::from_millis(80))
    }

    pub fn status_line(&self) -> Line<'static> {
        match (&self.loading, &self.items) {
            (Some(since), _) => Line::styled(style::spinner(since.elapsed()), accent()),
            (None, Some(items)) => Line::styled(format!("{} items", items.len()), dim()),
            (None, None) => Line::default(),
        }
    }

    pub fn draw(&mut self, frame: &mut Frame, area: Rect) {
        let [left, right] = match area.width {
            0..70 => [area, Rect::ZERO],
            _ => Layout::horizontal([Constraint::Fill(1), Constraint::Fill(1)]).areas(area),
        };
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
        self.top = scroll(self.top, self.selected, height, items.len());
        let buffer = frame.buffer_mut();
        let rows = items.iter().enumerate().skip(self.top).take(height);
        for (y, (index, item)) in (self.area.y..).zip(rows) {
            let line = Rect::new(self.area.x, y, self.area.width, 1);
            draw_item(buffer, line, item);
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
                let size = self.selected_item().and_then(|i| i.details);
                let size = size.map_or(String::new(), |(size, _)| style::size(size));
                let text = "Press space to look inside, or Enter to open";
                frame.render_widget(Paragraph::new(vec![size.into(), text.into()]), inner);
            }
            Some(Preview::Failed(reason)) => message(frame, inner, reason, dim()),
            Some(Preview::Folder(items)) => {
                if items.is_empty() {
                    message(frame, inner, "Nothing is here yet", dim());
                }
                for (item, y) in items.iter().zip(inner.y..inner.bottom()) {
                    let line = Rect::new(inner.x, y, inner.width, 1);
                    draw_item(frame.buffer_mut(), line, item);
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

/// A name on the left, and the size and the age on the right if there is space for them
fn draw_item(buffer: &mut Buffer, area: Rect, item: &Item) {
    let name = short(&item.name, 300);
    let name = match item.is_directory {
        true => Line::styled(format!(" ▸ {name}/"), accent().add_modifier(Modifier::BOLD)),
        false => Line::from(format!("   {name}")),
    };
    let details = item.details.filter(|_| area.width >= 30);
    let width = if details.is_some() { 14 } else { 0 };
    buffer.set_line(area.x, area.y, &name, area.width - width);
    if let Some((size, time)) = details {
        let text = format!("{:>8} {:>4} ", style::size(size), style::age(time));
        buffer.set_line(
            area.right() - width,
            area.y,
            &Line::styled(text, dim()),
            width,
        );
    }
}
