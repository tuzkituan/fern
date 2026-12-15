//! A file's text and state, shared by every editor view that shows it
//! (split editors): buffer, path, line endings, language server sync,
//! diagnostics and git change markers.

use crate::diff::ChangeGutter;
use crate::editing::BracketColors;
use crate::lsp::{Diag, client::Client, providers, uri_for};
use adw::prelude::*;
use gtk::{glib, pango};
use serde_json::json;
use sourceview5::prelude::*;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

pub struct Document {
    pub buffer: sourceview5::Buffer,
    pub path: RefCell<Option<PathBuf>>,
    pub untitled: u32,
    crlf: Cell<bool>,
    version: Cell<i32>,
    lsp: RefCell<Option<(Rc<Client>, String)>>,
    /// Servers beside the primary one (Tailwind, ESLint): they get the
    /// whole text on each change.
    extras: RefCell<Vec<(Rc<Client>, String)>>,
    change_timer: RefCell<Option<glib::SourceId>>,
    /// Ranged edits not yet sent to an incremental-sync server.
    pending: RefCell<Vec<serde_json::Value>>,
    git_base: RefCell<Option<String>>,
    git_timer: RefCell<Option<glib::SourceId>>,
    diagnostics: RefCell<Vec<Diag>>,
    /// The change-bar gutters of the views showing this document.
    gutters: RefCell<Vec<glib::WeakRef<ChangeGutter>>>,
    pub brackets: Rc<BracketColors>,
    pub brackets_on: Cell<bool>,
}

impl Document {
    pub fn new(untitled: u32) -> Rc<Document> {
        let buffer = sourceview5::Buffer::new(None);
        buffer.set_highlight_matching_brackets(true);
        for (name, underline, color) in [
            ("diag-error", pango::Underline::Error, "#e01b24"),
            ("diag-warning", pango::Underline::Error, "#e5a50a"),
            ("diag-info", pango::Underline::Single, "#3584e4"),
        ] {
            let tag = gtk::TextTag::builder()
                .name(name)
                .underline(underline)
                .underline_rgba(&gtk::gdk::RGBA::parse(color).unwrap())
                .build();
            buffer.tag_table().add(&tag);
        }
        // Ctrl+hover link (editor.rs show_link).
        let blue = gtk::gdk::RGBA::new(0.38, 0.63, 0.92, 1.0);
        buffer.tag_table().add(&gtk::TextTag::builder().name("fern-link").underline(pango::Underline::Single).foreground_rgba(&blue).underline_rgba(&blue).build());
        let brackets = Rc::new(BracketColors::new(&buffer));
        let doc = Rc::new(Document {
            buffer,
            path: RefCell::default(),
            untitled,
            crlf: Cell::new(false),
            version: Cell::new(0),
            lsp: RefCell::default(),
            extras: RefCell::default(),
            change_timer: RefCell::default(),
            pending: RefCell::default(),
            git_base: RefCell::default(),
            git_timer: RefCell::default(),
            diagnostics: RefCell::default(),
            gutters: RefCell::default(),
            brackets,
            brackets_on: Cell::new(true),
        });

        // Record edits as ranges before the buffer applies them, so an
        // incremental server gets only what changed.
        let weak = Rc::downgrade(&doc);
        doc.buffer.connect_insert_text(move |_, iter, text| {
            if let Some(d) = weak.upgrade() {
                d.record_edit(iter, iter, text);
            }
        });
        let weak = Rc::downgrade(&doc);
        doc.buffer.connect_delete_range(move |_, start, end| {
            if let Some(d) = weak.upgrade() {
                d.record_edit(start, end, "");
            }
        });
        let weak = Rc::downgrade(&doc);
        doc.buffer.connect_changed(move |_| {
            if let Some(d) = weak.upgrade() {
                d.schedule_change();
                d.schedule_git();
            }
        });
        doc
    }

    /// The committed text the change bars compare with.
    pub fn git_base(&self) -> Option<String> {
        self.git_base.borrow().clone()
    }

    /// The changes against the committed text, as the change bars show them.
    pub fn hunks(&self) -> Vec<crate::diff::Hunk> {
        let Some(base) = self.git_base() else { return Vec::new() };
        let (start, end) = self.buffer.bounds();
        let mut text = self.buffer.text(&start, &end, true).to_string();
        if base.ends_with('\n') && !text.ends_with('\n') {
            text.push('\n');
        }
        let base = if self.crlf.get() { base.replace("\r\n", "\n") } else { base };
        crate::diff::hunks(&base, &text)
    }

    pub fn add_gutter(&self, g: &ChangeGutter) {
        self.gutters.borrow_mut().push(g.downgrade());
        self.update_git_markers();
    }

    pub fn title(&self) -> String {
        match &*self.path.borrow() {
            Some(p) => p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            None => format!("Untitled-{}", self.untitled),
        }
    }

    pub fn is_dirty(&self) -> bool {
        self.buffer.is_modified()
    }

    pub fn load(&self, path: &Path) -> Result<(), String> {
        let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
        if bytes.iter().take(8192).any(|&b| b == 0) {
            return Err("This looks like a binary file".into());
        }
        let text = String::from_utf8_lossy(&bytes);
        self.crlf.set(text.contains("\r\n"));
        let text = if self.crlf.get() { text.replace("\r\n", "\n") } else { text.into_owned() };
        self.buffer.begin_irreversible_action();
        self.buffer.set_text(&text);
        self.buffer.end_irreversible_action();
        self.buffer.place_cursor(&self.buffer.start_iter());
        self.buffer.set_modified(false);
        self.set_path(path);
        Ok(())
    }

    pub fn set_path(&self, path: &Path) {
        self.path.replace(Some(path.to_path_buf()));
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
        let start = self.buffer.start_iter();
        let mut end = start;
        end.forward_chars(4096);
        let head = self.buffer.text(&start, &end, false);
        let (ctype, _) = gtk::gio::content_type_guess(name.as_deref(), head.as_bytes());
        let manager = sourceview5::LanguageManager::default();
        // An extension's mapping first (`.env.local` as shell).
        let lang = name
            .as_deref()
            .and_then(crate::extensions::current_language_for_name)
            .and_then(|id| manager.language(&id))
            .or_else(|| manager.guess_language(name.as_deref(), Some(&ctype)));
        self.buffer.set_language(lang.as_ref());
    }

    pub fn save(&self) -> Result<(), String> {
        let path = self.path.borrow().clone().ok_or("no path")?;
        let (start, end) = self.buffer.bounds();
        let text = self.buffer.text(&start, &end, true);
        let data = if self.crlf.get() { text.replace('\n', "\r\n") } else { text.to_string() };
        std::fs::write(&path, data).map_err(|e| e.to_string())?;
        self.buffer.set_modified(false);
        self.flush_changes();
        for (client, uri) in self.lsp_clients() {
            client.notify("textDocument/didSave", json!({"textDocument": {"uri": uri}}));
        }
        Ok(())
    }

    pub fn language_name(&self) -> String {
        self.buffer.language().map(|l| l.name().to_string()).unwrap_or_else(|| "Plain Text".into())
    }

    pub fn source_language_id(&self) -> Option<String> {
        self.buffer.language().map(|l| l.id().to_string())
    }

    pub fn is_crlf(&self) -> bool {
        self.crlf.get()
    }

    /// Applies LSP TextEdits (last first, so earlier ranges stay valid).
    pub fn apply_edits(&self, edits: &serde_json::Value, utf8: bool) {
        let Some(list) = edits.as_array() else { return };
        let mut edits: Vec<([u32; 4], String)> = list
            .iter()
            .map(|e| (crate::lsp::parse_range(&e["range"]), e["newText"].as_str().unwrap_or("").to_string()))
            .collect();
        edits.sort_by(|a, b| (b.0[0], b.0[1]).cmp(&(a.0[0], a.0[1])));
        let caret = self.buffer.iter_at_mark(&self.buffer.get_insert());
        let (line, col) = (caret.line(), caret.line_offset());
        self.buffer.begin_user_action();
        for (r, text) in edits {
            let (mut s, mut e) = providers::range_iters(self.buffer.upcast_ref(), r, utf8);
            self.buffer.delete(&mut s, &mut e);
            self.buffer.insert(&mut s, &text);
        }
        self.buffer.end_user_action();
        let line = line.min(self.buffer.line_count() - 1);
        let it = self.buffer.iter_at_line_offset(line, col).or_else(|| self.buffer.iter_at_line(line));
        if let Some(it) = it {
            self.buffer.place_cursor(&it);
        }
    }

    pub fn diagnostics(&self) -> Vec<Diag> {
        self.diagnostics.borrow().clone()
    }

    pub fn lsp_link(&self) -> Option<(Rc<Client>, String)> {
        self.lsp.borrow().clone()
    }

    /// The primary server, then the others.
    pub fn lsp_clients(&self) -> Vec<(Rc<Client>, String)> {
        self.lsp.borrow().iter().chain(self.extras.borrow().iter()).cloned().collect()
    }

    /// Opens the file in a server beside the primary one.
    pub fn attach_extra(&self, client: Rc<Client>, language_id: &str) {
        let Some(path) = self.path.borrow().clone() else { return };
        let uri = uri_for(&path);
        let (start, end) = self.buffer.bounds();
        client.notify(
            "textDocument/didOpen",
            json!({"textDocument": {
                "uri": uri, "languageId": language_id, "version": self.version.get().max(1),
                "text": self.buffer.text(&start, &end, true).as_str()
            }}),
        );
        self.extras.borrow_mut().push((client, uri));
    }

    pub fn attach_lsp(&self, client: Rc<Client>, language_id: &str) {
        self.detach_lsp();
        let Some(path) = self.path.borrow().clone() else { return };
        let uri = uri_for(&path);
        let (start, end) = self.buffer.bounds();
        self.version.set(1);
        client.notify(
            "textDocument/didOpen",
            json!({"textDocument": {
                "uri": uri, "languageId": language_id, "version": 1,
                "text": self.buffer.text(&start, &end, true).as_str()
            }}),
        );
        self.pending.borrow_mut().clear();
        self.lsp.replace(Some((client, uri)));
    }

    fn record_edit(&self, start: &gtk::TextIter, end: &gtk::TextIter, text: &str) {
        let lsp = self.lsp.borrow();
        let Some((client, _)) = lsp.as_ref() else { return };
        if !client.incremental() {
            return;
        }
        let utf8 = client.utf8.get();
        self.pending.borrow_mut().push(json!({
            "range": {"start": crate::lsp::iter_to_pos(start, utf8), "end": crate::lsp::iter_to_pos(end, utf8)},
            "text": text,
        }));
    }

    pub fn detach_lsp(&self) {
        if let Some(id) = self.change_timer.take() {
            id.remove();
        }
        let extras = self.extras.take();
        for (client, uri) in self.lsp.take().into_iter().chain(extras) {
            client.notify("textDocument/didClose", json!({"textDocument": {"uri": uri}}));
        }
    }

    /// Sets the committed text to compare against (None: not tracked).
    pub fn set_git_base(&self, base: Option<String>) {
        self.git_base.replace(base);
        self.update_git_markers();
    }

    fn schedule_git(self: &Rc<Self>) {
        if self.git_base.borrow().is_none() {
            return;
        }
        if let Some(id) = self.git_timer.take() {
            id.remove();
        }
        let weak = Rc::downgrade(self);
        let id = glib::timeout_add_local_once(std::time::Duration::from_millis(300), move || {
            if let Some(e) = weak.upgrade() {
                e.git_timer.take();
                e.update_git_markers();
            }
        });
        self.git_timer.replace(Some(id));
    }

    fn update_git_markers(&self) {
        let lines = match &*self.git_base.borrow() {
            // Diffing multi-megabyte files on every pause costs more than the bars are worth.
            Some(_) if self.buffer.char_count() > 2_000_000 => Default::default(),
            Some(base) => {
                let (start, end) = self.buffer.bounds();
                let mut text = self.buffer.text(&start, &end, true).to_string();
                // Compare like git does: the buffer has no trailing newline marker.
                if base.ends_with('\n') && !text.ends_with('\n') {
                    text.push('\n');
                }
                let base = if self.crlf.get() { base.replace("\r\n", "\n") } else { base.clone() };
                crate::diff::markers(&base, &text)
            }
            None => Default::default(),
        };
        // Every view of this document shows the same bars.
        self.gutters.borrow_mut().retain(|g| match g.upgrade() {
            Some(g) => {
                g.set_lines(lines.clone());
                true
            }
            None => false,
        });
    }

    fn schedule_change(self: &Rc<Self>) {
        if self.lsp.borrow().is_none() && self.extras.borrow().is_empty() {
            return;
        }
        if let Some(id) = self.change_timer.take() {
            id.remove();
        }
        let weak = Rc::downgrade(self);
        let id = glib::timeout_add_local_once(std::time::Duration::from_millis(200), move || {
            if let Some(e) = weak.upgrade() {
                e.change_timer.take();
                e.send_change();
            }
        });
        self.change_timer.replace(Some(id));
    }

    /// Sends pending edits to the server now, so a request sees current text.
    pub fn flush_changes(&self) {
        if let Some(id) = self.change_timer.take() {
            id.remove();
            self.send_change();
        }
    }

    /// The text version the servers have, and whether edits are waiting to
    /// be sent: a reply asked for at another version is stale.
    pub fn synced_version(&self) -> Option<i32> {
        self.change_timer.borrow().is_none().then(|| self.version.get())
    }

    fn send_change(&self) {
        let v = self.version.get() + 1;
        self.version.set(v);
        if !self.extras.borrow().is_empty() {
            let (start, end) = self.buffer.bounds();
            let text = self.buffer.text(&start, &end, true);
            for (client, uri) in self.extras.borrow().iter() {
                client.notify(
                    "textDocument/didChange",
                    json!({"textDocument": {"uri": uri, "version": v}, "contentChanges": [{"text": text.as_str()}]}),
                );
            }
        }
        let Some((client, uri)) = self.lsp_link() else { return };
        let changes = if client.incremental() {
            self.pending.take()
        } else {
            let (start, end) = self.buffer.bounds();
            vec![json!({"text": self.buffer.text(&start, &end, true).as_str()})]
        };
        if changes.is_empty() {
            return;
        }
        client.notify(
            "textDocument/didChange",
            json!({"textDocument": {"uri": uri, "version": v}, "contentChanges": changes}),
        );
    }

    pub fn set_diagnostics(&self, diags: Vec<Diag>) {
        let (start, end) = self.buffer.bounds();
        for tag in ["diag-error", "diag-warning", "diag-info"] {
            self.buffer.remove_tag_by_name(tag, &start, &end);
        }
        for d in &diags {
            let (mut s, mut e) = providers::range_iters(self.buffer.upcast_ref(), d.range, d.utf8);
            if s == e {
                if !e.ends_line() {
                    e.forward_char();
                } else {
                    s.backward_char();
                }
            }
            let tag = match d.severity {
                1 => "diag-error",
                2 => "diag-warning",
                _ => "diag-info",
            };
            self.buffer.apply_tag_by_name(tag, &s, &e);
        }
        self.diagnostics.replace(diags);
    }

    pub fn diagnostics_at(&self, iter: &gtk::TextIter) -> Vec<(u8, String)> {
        let line = iter.line() as u32;
        self.diagnostics
            .borrow()
            .iter()
            .filter(|d| d.range[0] <= line && line <= d.range[2])
            .filter(|d| {
                let (s, e) = providers::range_iters(self.buffer.upcast_ref(), d.range, d.utf8);
                (s.offset()..=e.offset().max(s.offset() + 1)).contains(&iter.offset())
            })
            .map(|d| (d.severity, d.message.clone()))
            .collect()
    }
}
