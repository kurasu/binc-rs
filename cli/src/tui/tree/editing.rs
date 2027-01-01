//! Changing a document. Every action is one transaction, so that undo takes it back as a whole.

use super::details::{Field, details};
use super::{Following, ROOT, Tree, name};
use crate::tui::edit::{Answer, Editor, LONGEST, Target};
use crate::tui::place::Place;
use crate::tui::style::short;
use crate::tui::{Event, is_control};
use crate::values::{now, read_value, typed_path};
use binc::attributes::AttributeValue;
use binc::node_id::NodeId;
use binc::operation::TransactionInfo;
use binc::transaction::Transaction;
use binc_repo::{DocHandle, Location, LoginInfo, Notice, ServerStatus, View};
use binc_view::input::{Typed, parse_attribute, parse_like};
use binc_view::references::reference_target;
use binc_view::units::set_value;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::path::{Path, PathBuf};
use std::thread;

/// Where somebody goes who leaves a document
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exit {
    /// To the folder
    Up,
    Places,
    Quit,
}

/// What only the user can decide
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Question {
    /// There are changes that would be lost, and whether they can be saved
    Leave { exit: Exit, can_save: bool },
    /// Changes of which nobody can tell whether the server has them (SP11)
    Unclear(usize),
    /// The server doesn't have the document any more (SP18)
    Gone,
    /// Whether to open a source that is elsewhere (SP17)
    Follow,
}

/// What a key means for the rest of the program
#[derive(Debug, PartialEq)]
pub enum Wish {
    Nothing,
    GoUp,
    /// Leave without asking again
    Leave(Exit),
    Login(Box<LoginInfo>),
    /// Put the document back on the server
    Restore,
    /// Open another document, and go to a node there
    Follow(Following),
    /// Open this text in the program that the user prefers
    Program(String),
}

/// One step for a node
#[derive(Clone, Copy)]
enum Step {
    Up,
    Down,
    /// Into the node above it
    In,
    /// Out of its parent
    Out,
}

impl Tree {
    /// Whether keys are for a dialog, and not for the tree
    pub fn is_modal(&self) -> bool {
        self.editor.is_some() || self.question.is_some()
    }

    /// Whether somebody has to decide something
    pub fn is_asking(&self) -> bool {
        self.question.is_some()
    }

    /// Whether there are changes that the server doesn't have
    #[cfg(test)]
    pub fn has_pending(&self) -> bool {
        matches!(self.doc.location(), Location::Server { pending, .. } if pending > 0)
    }

    /// Text from the clipboard
    pub fn paste(&mut self, text: &str) {
        if let Some(editor) = self.editor.as_mut().filter(|_| self.question.is_none()) {
            editor.paste(text);
        }
    }

    /// The text comes back from the other program
    pub fn set_text(&mut self, result: Result<String, String>) {
        if let Some(editor) = &mut self.editor {
            match result {
                Ok(text) => editor.set_text(&text),
                Err(reason) => editor.problem = Some(reason),
            }
        }
    }

    pub fn key(&mut self, key: KeyEvent) -> Wish {
        if let Some(question) = self.question {
            return self.answer(question, key.code);
        }
        if let Some(editor) = &mut self.editor {
            match editor.key(key) {
                Answer::Nothing => {}
                Answer::Cancel => {
                    self.editor = None;
                    self.exit = None;
                }
                Answer::Program => return Wish::Program(editor.text()),
                Answer::Save => self.submit(),
            }
            return Wish::Nothing;
        }
        self.info = None;
        self.message = None;
        if self.is_in_history() {
            return self.history_key(key);
        }
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        if is_control(&key) {
            match key.code {
                KeyCode::Char('s') => self.save(None),
                KeyCode::Char('z') => self.undo(),
                KeyCode::Char('r' | 'y') => self.redo(),
                _ => {}
            }
            return Wish::Nothing;
        }
        if self.moving.is_some() {
            match key.code {
                KeyCode::Enter => return self.put(false),
                KeyCode::Char('i') => return self.put(true),
                _ => {}
            }
        }
        let is_plain = self.moving.is_none();
        match key.code {
            KeyCode::Up if shift => self.step(Step::Up),
            KeyCode::Down if shift => self.step(Step::Down),
            KeyCode::Right if shift => self.step(Step::In),
            KeyCode::Left if shift => self.step(Step::Out),
            KeyCode::Tab => self.set_in_details(!self.in_details),
            KeyCode::Home | KeyCode::Char('g') => self.go(isize::MIN),
            KeyCode::End | KeyCode::Char('G') => self.go(isize::MAX),
            KeyCode::Char('J') => self.scroll_details(1),
            KeyCode::Char('K') => self.scroll_details(-1),
            KeyCode::Char('n') => self.next_match(true),
            KeyCode::Char('N') => self.next_match(false),
            KeyCode::Char('!') if self.doc.is_gone() => self.question = Some(Question::Gone),
            KeyCode::Char('!') => self.ask_about_unclear(),
            KeyCode::Char('r') if self.is_offline() => self.doc.retry(),
            KeyCode::Char('H') if self.moving.is_none() => self.open_history(),
            KeyCode::Char('u') => self.undo(),
            KeyCode::Char('U') => self.redo(),
            KeyCode::Char('L') => {
                if let Some(info) = self.login_needed() {
                    return Wish::Login(info);
                }
            }
            KeyCode::Char('c') if is_plain => self.write_comment(None),
            KeyCode::Char('t') if is_plain => self.edit_type(),
            KeyCode::Char('#') if is_plain => self.edit_tag(),
            KeyCode::Char('s') if is_plain => {
                let title = "Name of this version, or nothing";
                self.open_editor(Target::Snapshot, title.to_string(), "", false);
            }
            code if self.in_details => match code {
                KeyCode::Enter => match self.follow() {
                    Some(wish) => return wish,
                    None => self.edit_field(true),
                },
                KeyCode::Char('f') => return self.follow().unwrap_or(Wish::Nothing),
                KeyCode::Char('e' | ' ') => self.edit_field(false),
                KeyCode::Char('a') => self.add_attribute(),
                KeyCode::Char('x') | KeyCode::Delete => self.remove_field(),
                KeyCode::Char('v') => self.resolve_comment(),
                KeyCode::Left | KeyCode::Char('h') => self.set_in_details(false),
                _ => {}
            },
            code => match code {
                KeyCode::Enter | KeyCode::Char(' ') => self.toggle(),
                KeyCode::Right | KeyCode::Char('l') => self.right(),
                KeyCode::Left | KeyCode::Char('h') => {
                    if !self.left() && is_plain {
                        return Wish::GoUp;
                    }
                }
                KeyCode::Char('E') => self.expand_all(),
                KeyCode::Char('C') => self.collapse_all(),
                KeyCode::Char('a') if is_plain => self.add_node(false),
                KeyCode::Char('A') if is_plain => self.add_node(true),
                KeyCode::Char('e') if is_plain => self.edit_name(),
                KeyCode::Char('x') | KeyCode::Delete if is_plain => self.remove_node(),
                KeyCode::Char('m') if is_plain => self.pick_up(),
                _ => {}
            },
        }
        Wish::Nothing
    }

    /// Stop what is going on: moving a node, looking at the details, or a search. Returns false if there is nothing.
    pub fn step_back(&mut self) -> bool {
        self.info = None;
        self.message = None;
        if self.moving.take().is_some() {
            return true;
        }
        if self.in_details {
            self.set_in_details(false);
            return true;
        }
        if self.forget_search() {
            return true;
        }
        let was_in_history = self.is_in_history();
        self.close_history();
        was_in_history
    }

    /// Make a change. The others see it at once, and here it doesn't glow.
    pub(super) fn edit<R>(
        &mut self,
        edit: impl FnOnce(&mut Transaction) -> Result<R, binc::error::Error>,
    ) -> Result<R, String> {
        let result = self.doc.transact(edit).map_err(|e| e.to_string());
        self.refresh();
        if result.is_ok() {
            self.remember_rows();
        }
        result
    }

    /// The same for changes without a dialog, where a problem is shown at the bottom
    fn edit_now<R>(
        &mut self,
        edit: impl FnOnce(&mut Transaction) -> Result<R, binc::error::Error>,
    ) -> Option<R> {
        let result = self.edit(edit);
        result.map_err(|e| self.message = Some(e)).ok()
    }

    fn undo(&mut self) {
        // What changes glows, because it can be anywhere
        if self.doc.can_undo() {
            self.doc.undo();
            self.info = Some("Undone. U does it again".to_string());
        } else {
            self.info = Some("There is nothing to undo".to_string());
        }
        self.update();
    }

    fn redo(&mut self) {
        if self.doc.can_redo() {
            self.doc.redo();
            self.info = Some("Done again".to_string());
        } else {
            self.info = Some("There is nothing to do again".to_string());
        }
        self.update();
    }

    fn open_editor(&mut self, target: Target, title: String, text: &str, is_long: bool) {
        if !self.doc.can_edit() {
            self.message = Some("You may only read this document".to_string());
            return;
        }
        if text.len() > LONGEST {
            self.message = Some("This text is too long to edit it here".to_string());
            return;
        }
        self.editor = Some(Editor::new(target, title, text, is_long));
    }

    /// What the selected node is called
    fn selected_name(&self) -> String {
        let view = self.view();
        let node = self.selected_id().and_then(|id| view.get(id));
        node.map_or(String::new(), |node| match node.id {
            ROOT if node.get_name().is_none() => self.title.clone(),
            _ => short(&name(node), 40),
        })
    }

    /// A new node after the selected one, or in it. It gets the type of its neighbour, because most lists have only one.
    fn add_node(&mut self, is_inside: bool) {
        let Some(id) = self.selected_id() else { return };
        let view = self.view();
        let Some(node) = view.get(id) else { return };
        let (parent, neighbour) = match node.parent.filter(|_| !is_inside) {
            Some(parent) => (parent, Some(id)),
            None => (id, node.children.last().copied()),
        };
        let neighbour = neighbour.and_then(|id| view.get(id));
        let kind = neighbour.and_then(|n| n.type_id);
        let kind = kind.map_or(String::new(), |id| view.type_name(Some(id)));
        let what = match kind.as_str() {
            "" => "New node".to_string(),
            kind => format!("New {}", short(kind, 40)),
        };
        let place = if parent == id { "in" } else { "after" };
        let title = format!("{what} {place} {}", self.selected_name());
        let after = (parent != id).then_some(id);
        let target = Target::NewNode {
            parent,
            after,
            kind,
        };
        self.open_editor(target, title, "", false);
    }

    /// Open the editor for something that is there already
    fn edit_text(&mut self, target: Target, title: String, is_long: bool) {
        let text = current_text(&self.view(), &target).unwrap_or_default();
        self.open_editor(target, title, &text, is_long);
    }

    fn edit_name(&mut self) {
        if let Some(id) = self.selected_id() {
            let title = format!("Name of {}", self.selected_name());
            self.edit_text(Target::Name(id), title, false);
        }
    }

    fn edit_type(&mut self) {
        if let Some(id) = self.selected_id() {
            let title = format!("Type of {}", self.selected_name());
            self.edit_text(Target::Type(id), title, false);
        }
    }

    fn edit_tag(&mut self) {
        if let Some(id) = self.selected_id() {
            let title = "A tag to add, or one to take away".to_string();
            self.open_editor(Target::Tag(id), title, "", false);
        }
    }

    fn add_attribute(&mut self) {
        if let Some(id) = self.selected_id() {
            let title = "New value, such as minutes=40 or photo:image=~/a.jpg".to_string();
            self.open_editor(Target::NewAttribute(id), title, "", false);
        }
    }

    /// Write a comment on the selected node, or answer the selected one
    fn write_comment(&mut self, field: Option<&Field>) {
        let Some(node) = self.selected_id() else {
            return;
        };
        let (parent, title) = match field {
            Some(Field::Comment(id)) => (Some(*id), "Answer".to_string()),
            _ => (None, format!("Comment on {}", self.selected_name())),
        };
        self.open_editor(Target::Comment { node, parent }, title, "", true);
    }

    fn remove_node(&mut self) {
        let Some(id) = self.selected_id() else { return };
        if id == ROOT {
            self.info = Some("The root of a document can't be removed".to_string());
            return;
        }
        let name = self.selected_name();
        let below = {
            let view = self.view();
            let mut count = 0;
            let mut next = vec![id];
            while let Some(node) = next.pop().and_then(|id| view.get(id)) {
                count += node.children.len();
                next.extend(&node.children);
            }
            count
        };
        if self.edit_now(|tx| tx.remove_node(id)).is_some() {
            let more = match below {
                0 => String::new(),
                1 => " and one node in it".to_string(),
                n => format!(" and {n} nodes in it"),
            };
            self.info = Some(format!("Removed {name}{more}. u brings it back"));
        }
    }

    fn pick_up(&mut self) {
        match self.selected_id() {
            Some(ROOT) => self.info = Some("The root of a document can't be moved".to_string()),
            id => {
                self.moving = id;
                self.in_details = false;
            }
        }
    }

    /// Put down the node that is moving, below the selected one or into it
    fn put(&mut self, is_inside: bool) -> Wish {
        let (Some(id), Some(target)) = (self.moving, self.selected_id()) else {
            return Wish::Nothing;
        };
        if id == target {
            self.moving = None;
            return Wish::Nothing;
        }
        let position = {
            let view = self.view();
            let parent = view.get(target).and_then(|node| node.parent);
            // Nothing is next to the root
            let parent = parent.filter(|_| !is_inside).unwrap_or(target);
            view.get(parent).map(|node| {
                // The index counts without the node itself
                let mut others = node.children.iter().filter(|child| **child != id);
                let index = match parent == target {
                    true => others.count(),
                    false => others.position(|c| *c == target).map_or(0, |i| i + 1),
                };
                (parent, index)
            })
        };
        if let Some((parent, index)) = position
            && self
                .edit_now(|tx| tx.move_node(id, parent, index))
                .is_some()
        {
            self.moving = None;
            self.go_to(id);
        }
        Wish::Nothing
    }

    /// Move the selected node by one step
    fn step(&mut self, step: Step) {
        let Some(id) = self.selected_id() else { return };
        let position = next_position(&self.view(), id, step);
        if let Some((parent, index)) = position
            && self
                .edit_now(|tx| tx.move_node(id, parent, index))
                .is_some()
        {
            self.go_to(id);
        }
    }

    /// The parts of the details that can be selected
    fn fields(&self) -> Vec<Field> {
        let view = self.view();
        let node = self.selected_id().and_then(|id| view.get(id));
        let fields = node.map(|node| details(&view, node, 80).fields);
        let fields = fields.into_iter().flatten();
        fields.map(|(field, _)| field).collect()
    }

    /// Let the keys work on the details, or on the tree
    pub fn set_in_details(&mut self, in_details: bool) {
        self.in_details = in_details && self.moving.is_none();
        self.keep_field();
    }

    /// Select another part of the details if the selected one is gone
    pub(super) fn keep_field(&mut self) {
        if !self.in_details {
            self.field = None;
            return;
        }
        let fields = self.fields();
        if !self.field.as_ref().is_some_and(|f| fields.contains(f)) {
            self.field = fields.into_iter().next();
        }
    }

    pub(super) fn go_in_details(&mut self, distance: isize) {
        let fields = self.fields();
        let now = fields.iter().position(|f| Some(f) == self.field.as_ref());
        let next = now.unwrap_or(0).saturating_add_signed(distance);
        self.field = fields
            .get(next.min(fields.len().saturating_sub(1)))
            .cloned();
        self.show_field = true;
    }

    /// Change the selected part of the details. With `is_answer`, a comment gets an answer.
    fn edit_field(&mut self, is_answer: bool) {
        let (Some(id), Some(field)) = (self.selected_id(), self.field.clone()) else {
            return;
        };
        match &field {
            Field::Type => self.edit_type(),
            Field::Tags => self.edit_tag(),
            Field::Source(_) => {
                let text = "To change it, use the command binc source";
                self.info = Some(text.to_string());
            }
            Field::Comment(_) if is_answer => self.write_comment(Some(&field)),
            Field::Comment(comment) => {
                if self.is_own(&field) {
                    let target = Target::CommentText(*comment);
                    self.edit_text(target, "Your comment".to_string(), true);
                } else {
                    self.info = Some("Only its author can change a comment".to_string());
                }
            }
            Field::Attribute(attribute) => {
                let title = short(attribute, 60);
                match value(&self.view(), id, attribute) {
                    Some(AttributeValue::Bool(value)) => {
                        self.edit_now(|tx| tx.set_bool(id, attribute, !value));
                    }
                    Some(AttributeValue::Image(_) | AttributeValue::Binary(_)) => {
                        let text = format!("To replace it, press a and write {title}:image=<path>");
                        self.info = Some(text);
                    }
                    Some(AttributeValue::Array(_)) => {
                        self.info = Some("Arrays can't be changed here".to_string());
                    }
                    Some(AttributeValue::Text(_)) => {
                        self.info = Some("A text with formats can't be changed here".to_string());
                    }
                    Some(value) => {
                        let is_text = matches!(value, AttributeValue::String(_));
                        let target = Target::Attribute(id, attribute.clone());
                        self.edit_text(target, title, is_text);
                    }
                    None => {}
                }
            }
        }
    }

    /// Whether a comment is from this user
    fn is_own(&self, field: &Field) -> bool {
        let Field::Comment(id) = field else {
            return false;
        };
        let view = self.view();
        let comment = view.nodes().comment(*id);
        comment.is_some_and(|c| c.author == self.user)
    }

    fn remove_field(&mut self) {
        let (Some(id), Some(field)) = (self.selected_id(), self.field.clone()) else {
            return;
        };
        match &field {
            Field::Type => _ = self.edit_now(|tx| tx.set_type(id, "")),
            Field::Attribute(name) => _ = self.edit_now(|tx| tx.remove_attribute(id, name)),
            Field::Source(_) => {
                self.info = Some("Sources stay, because references may use them".to_string());
            }
            Field::Tags => {
                let view = self.view();
                let tags = view.get(id).map(|node| node.tags.clone());
                let tags: Vec<_> = tags.into_iter().flatten().collect();
                let only = (tags.len() == 1).then(|| view.tag_name(tags[0]));
                drop(view);
                match only {
                    Some(tag) => _ = self.edit_now(|tx| tx.remove_tag(id, &tag)),
                    None => self.edit_tag(),
                }
            }
            Field::Comment(comment) if self.is_own(&field) => {
                self.edit_now(|tx| tx.remove_comment(*comment));
            }
            Field::Comment(_) => {
                self.info = Some("Only its author can remove a comment".to_string());
            }
        }
        self.keep_field();
    }

    /// Settle the selected comment, or open it again
    fn resolve_comment(&mut self) {
        let Some(Field::Comment(id)) = self.field else {
            return;
        };
        let comment = self.view().nodes().comment(id).map(|c| c.is_resolved);
        if let Some(is_resolved) = comment {
            self.edit_now(|tx| tx.resolve_comment(id, !is_resolved));
        }
    }

    /// Do what the dialog is for. It stays open if that is not possible, so that the text isn't lost.
    fn submit(&mut self) {
        let Some(mut editor) = self.editor.take() else {
            return;
        };
        if let Err(reason) = self.apply(&mut editor) {
            editor.problem = Some(reason);
            self.editor = Some(editor);
        }
    }

    fn apply(&mut self, editor: &mut Editor) -> Result<(), String> {
        let text = editor.text();
        if let Some(now) = current_text(&self.view(), &editor.target) {
            if now != editor.original {
                let shown = short(&now, 60);
                editor.original = now;
                return Err(format!(
                    "Somebody has changed this to “{shown}”. Save again to replace that"
                ));
            }
            if now == text {
                return Ok(());
            }
        }
        let trimmed = text.trim();
        match editor.target.clone() {
            Target::NewNode {
                parent,
                after,
                kind,
            } => {
                let id = self.edit(|tx| {
                    let siblings = tx.nodes().get(parent).map(|n| n.children.as_slice());
                    let siblings = siblings.unwrap_or_default();
                    let index = siblings.iter().position(|id| Some(*id) == after);
                    let index = index.map_or(siblings.len(), |i| i + 1);
                    let id = tx.insert_node(&kind, parent, index)?;
                    if !trimmed.is_empty() {
                        tx.set_name(id, trimmed)?;
                    }
                    Ok(id)
                })?;
                self.go_to(id);
                self.remember_rows();
                Ok(())
            }
            Target::Name(id) => self.edit(|tx| tx.set_name(id, &text)),
            Target::Type(id) => self.edit(|tx| tx.set_type(id, trimmed)),
            Target::Tag(id) => {
                if trimmed.is_empty() {
                    return Ok(());
                }
                let has_it = {
                    let view = self.view();
                    let node = view.get(id);
                    node.is_some_and(|n| n.tags.iter().any(|t| view.tag_name(*t) == trimmed))
                };
                self.edit(|tx| match has_it {
                    true => tx.remove_tag(id, trimmed),
                    false => tx.set_tag(id, trimmed),
                })
            }
            Target::NewAttribute(id) => self.set_new_attribute(id, &text),
            Target::Attribute(id, name) => {
                let old = value(&self.view(), id, &name);
                let old = old.ok_or("Somebody has removed this in the meantime")?;
                if matches!(old, AttributeValue::Reference(_)) {
                    return self.set_reference(id, &name, &text);
                }
                let new = parse_like(&text, &old)?;
                self.edit(|tx| set_value(tx, id, &name, new))
            }
            Target::Comment { node, parent } => {
                if trimmed.is_empty() {
                    return Ok(());
                }
                let user = self.user.clone();
                let id = self.edit(|tx| tx.add_comment(node, parent, now(), &user, trimmed))?;
                if self.in_details {
                    self.field = Some(Field::Comment(id));
                    self.show_field = true;
                }
                Ok(())
            }
            Target::CommentText(id) => self.edit(|tx| tx.set_comment_text(id, now(), trimmed)),
            Target::Snapshot => {
                let info = self.info_for_snapshot(trimmed);
                self.doc.add_snapshot(info).map_err(|e| e.to_string())?;
                self.info = Some("Marked this version".to_string());
                Ok(())
            }
            Target::SaveAs => {
                if trimmed.is_empty() {
                    return Err("Write the path of a new file".to_string());
                }
                self.save_in_background(Some(typed_path(trimmed)));
                Ok(())
            }
        }
    }

    fn set_new_attribute(&mut self, id: NodeId, text: &str) -> Result<(), String> {
        let (name, typed) = {
            let view = self.view();
            // The attribute has the same type everywhere, unless somebody wants another one
            let known = |name: &str| {
                let key = view.nodes().attribute_names.get_index(name)?;
                let mut nodes = view.nodes().nodes();
                nodes.find_map(|node| node.get_attribute(key).cloned())
            };
            parse_attribute(text, known)?
        };
        let field = Field::Attribute(name.clone());
        if let Typed::Value(value) = typed {
            self.edit(|tx| set_value(tx, id, &name, value))?;
        } else if let Typed::Reference(text) = typed {
            self.set_reference(id, &name, &text)?;
        } else {
            // A file can be large, or on a slow disk
            let (doc, sender) = (self.doc.clone(), self.sender.clone());
            thread::spawn(move || {
                let result = read_value(typed).and_then(|value| {
                    let result = doc.transact(|tx| tx.set_attribute(id, &name, value));
                    result.map_err(|e| e.to_string())
                });
                if let Err(reason) = result {
                    _ = sender.send(Event::Failed(reason));
                }
            });
        }
        if self.in_details {
            self.field = Some(field);
            self.show_field = true;
        }
        Ok(())
    }

    fn info_for_snapshot(&self, message: &str) -> TransactionInfo {
        TransactionInfo {
            author: self.user.clone(),
            message: message.to_string(),
            time: now(),
            id: None,
        }
    }

    /// Save a file, and go somewhere afterwards. A document on a server needs that never.
    fn save(&mut self, exit: Option<Exit>) {
        self.exit = exit;
        match self.doc.location() {
            Location::Server { .. } => {
                self.info = Some("The server saves every change at once".to_string());
            }
            _ if self.doc.can_save() => self.save_in_background(None),
            _ => {
                let title = "This file can't be changed. Save as".to_string();
                self.open_editor(Target::SaveAs, title, "", false);
            }
        }
    }

    fn save_in_background(&mut self, path: Option<PathBuf>) {
        let (doc, sender) = (self.doc.clone(), self.sender.clone());
        let info = self.info_for_snapshot("");
        let exit = self.exit.take();
        self.is_saving = true;
        thread::spawn(move || {
            let result = save(&doc, path.as_deref(), info);
            // The handle may be the last one, and has to be gone before somebody opens the file again
            drop(doc);
            _ = sender.send(Event::Saved(result, exit));
        });
    }

    /// Returns the new place of the document, if it has one
    pub fn saved(&mut self, result: &Result<(), String>) -> Option<Place> {
        self.is_saving = false;
        match result {
            Ok(()) => self.info = Some("Saved".to_string()),
            Err(reason) => self.message = Some(format!("Not saved: {reason}")),
        }
        match self.doc.location() {
            Location::File(path) => {
                let place = Place::Local(path);
                self.title = short(&place.name(), 100);
                Some(place)
            }
            _ => None,
        }
    }

    /// Whether there are changes that would be lost with this program
    fn would_lose(&self) -> bool {
        match self.doc.location() {
            Location::Server {
                status, pending, ..
            } => {
                let not_stored = matches!(
                    self.doc.notice(),
                    Some(Notice::NotStored | Notice::CantStore(_))
                );
                // The last changes are still sent if there is a connection
                pending > 0 && status != ServerStatus::Live && (not_stored || !self.is_stored)
            }
            _ => self.doc.has_unsaved_changes(),
        }
    }

    /// Ask before changes get lost. Returns whether there is a question.
    pub fn asks_before(&mut self, exit: Exit) -> bool {
        if self.is_saving {
            self.info = Some("The file is still being saved".to_string());
            return true;
        }
        if self.would_lose() {
            let can_save = !matches!(self.doc.location(), Location::Server { .. });
            self.question = Some(Question::Leave { exit, can_save });
        }
        self.question.is_some()
    }

    fn answer(&mut self, question: Question, code: KeyCode) -> Wish {
        match (question, code) {
            (
                Question::Leave {
                    exit,
                    can_save: true,
                },
                KeyCode::Enter | KeyCode::Char('s'),
            ) => {
                self.question = None;
                self.save(Some(exit));
            }
            (Question::Leave { exit, .. }, KeyCode::Char('d')) => {
                self.question = None;
                return Wish::Leave(exit);
            }
            (Question::Unclear(_), KeyCode::Char('s')) => {
                self.question = None;
                self.doc.send_again();
            }
            (Question::Unclear(_), KeyCode::Char('d')) => {
                self.question = None;
                self.doc.discard_unclear();
            }
            (Question::Gone, KeyCode::Char('b')) => {
                self.question = None;
                return Wish::Restore;
            }
            (Question::Gone, KeyCode::Char('d')) => {
                self.question = None;
                self.doc.discard();
                return Wish::GoUp;
            }
            (Question::Follow, KeyCode::Enter) => return self.allow_following(),
            (_, KeyCode::Esc) => {
                self.question = None;
                self.following = None;
            }
            _ => {}
        }
        Wish::Nothing
    }

    /// Ask about changes of which nobody knows whether the server has them
    pub(super) fn ask_about_unclear(&mut self) {
        let count = self.doc.unclear();
        match self.question {
            _ if count > 0 => self.question = Some(Question::Unclear(count)),
            Some(Question::Unclear(_)) => self.question = None,
            _ => {}
        }
    }

    /// The document, to close it somewhere where that may take time. Also says what the user should know.
    pub fn close(self) -> (DocHandle, Option<String>) {
        let waiting = match self.doc.location() {
            Location::Server {
                status, pending, ..
            } if status != ServerStatus::Live && self.is_stored => pending,
            _ => 0,
        };
        let what = match waiting {
            0 => return (self.doc, None),
            1 => "One change is".to_string(),
            n => format!("{n} changes are"),
        };
        let text = match self.doc.is_gone() {
            true => format!(
                "{what} only on this computer, in the copy of {}",
                self.title
            ),
            false => format!(
                "{what} only on this computer, and will be sent when you open {} again",
                self.title
            ),
        };
        (self.doc, Some(text))
    }
}

fn save(doc: &DocHandle, path: Option<&Path>, info: TransactionInfo) -> Result<(), String> {
    // Every saved version can be found again, as in the explorer
    if doc.view().can_edit() && doc.has_changed_since_snapshot() {
        doc.add_snapshot(info).map_err(|e| e.to_string())?;
    }
    let result = match path {
        Some(path) if path.exists() => return Err("there is a file with this name".to_string()),
        Some(path) => doc.save_as(path),
        None => doc.save(),
    };
    result.map_err(|e| e.to_string())
}

pub(super) fn value(view: &View, node: NodeId, attribute: &str) -> Option<AttributeValue> {
    let key = view.nodes().attribute_names.get_index(attribute)?;
    view.get(node)?.get_attribute(key).cloned()
}

/// What is there now, for those targets that replace something
fn current_text(view: &View, target: &Target) -> Option<String> {
    match target {
        Target::Name(id) => Some(view.get(*id)?.get_name().unwrap_or_default().to_string()),
        Target::Type(id) => {
            let kind = view.get(*id)?.type_id;
            Some(kind.map_or(String::new(), |id| view.type_name(Some(id))))
        }
        Target::Attribute(id, name) => Some(match value(view, *id, name)? {
            // As it can be typed
            AttributeValue::Reference(reference) => reference_target(view.nodes(), &reference),
            value => value.to_string(),
        }),
        Target::CommentText(id) => Some(view.nodes().comment(*id)?.text.clone()),
        _ => None,
    }
}

/// The parent and the index after one step, or `None` if it isn't possible
fn next_position(view: &View, id: NodeId, step: Step) -> Option<(NodeId, usize)> {
    let parent = view.get(view.get(id)?.parent?)?;
    let index = parent.children.iter().position(|child| *child == id)?;
    match step {
        Step::Up => Some((parent.id, index.checked_sub(1)?)),
        Step::Down => (index + 1 < parent.children.len()).then_some((parent.id, index + 1)),
        Step::In => {
            let above = view.get(parent.children[index.checked_sub(1)?])?;
            Some((above.id, above.children.len()))
        }
        Step::Out => {
            let outer = view.get(parent.parent?)?;
            let index = outer.children.iter().position(|c| *c == parent.id)?;
            Some((outer.id, index + 1))
        }
    }
}
