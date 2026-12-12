//! The Explorer's TIMELINE, as VS Code's: the active file's Git commits and
//! its local history (a copy kept at each save), newest first. Picking one
//! shows what changed.

use crate::git;
use adw::prelude::*;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

/// Saves kept per file; older ones are dropped.
const KEEP: usize = 50;

#[derive(Clone)]
pub enum Kind {
    Commit { root: PathBuf, commit: git::FileCommit },
    /// A saved copy of `file`, and the save before it.
    Saved { file: PathBuf, copy: PathBuf, before: Option<PathBuf> },
}

#[derive(Clone)]
pub struct Entry {
    /// Unix seconds.
    pub time: i64,
    pub kind: Kind,
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// The folder holding `path`'s saved copies (FNV-1a of the path, which
/// stays the same across builds, unlike std's hasher).
fn history_dir(path: &Path) -> PathBuf {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in path.to_string_lossy().bytes() {
        h = (h ^ b as u64).wrapping_mul(0x100000001b3);
    }
    gtk::glib::user_data_dir().join("fern").join("history").join(format!("{h:016x}"))
}

/// Saved copies of `path`, newest first: (unix seconds, copy).
pub fn saves(path: &Path) -> Vec<(i64, PathBuf)> {
    let mut out: Vec<(i64, PathBuf)> = std::fs::read_dir(history_dir(path))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let millis: i64 = e.file_name().to_str()?.parse().ok()?;
            Some((millis / 1000, e.path()))
        })
        .collect();
    out.sort_by(|a, b| b.cmp(a));
    out
}

/// Keeps a copy of `text` as saved to `path`, unless it equals the last one.
pub fn record(path: &Path, text: &str) {
    let dir = history_dir(path);
    let old = saves(path);
    if old.first().and_then(|(_, p)| std::fs::read_to_string(p).ok()).as_deref() == Some(text) {
        return;
    }
    let millis = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis());
    if std::fs::create_dir_all(&dir).is_ok() {
        let _ = std::fs::write(dir.join(millis.to_string()), text);
    }
    for (_, p) in old.iter().skip(KEEP - 1) {
        let _ = std::fs::remove_file(p);
    }
}

/// The file's saves and commits, newest first. Runs git: call off the UI thread.
pub fn entries(path: &Path) -> Vec<Entry> {
    let saves = saves(path);
    let mut out: Vec<Entry> = saves
        .iter()
        .enumerate()
        .map(|(i, (time, copy))| Entry { time: *time, kind: Kind::Saved { file: path.to_path_buf(), copy: copy.clone(), before: saves.get(i + 1).map(|(_, p)| p.clone()) } })
        .collect();
    if let Some(root) = path.parent().and_then(git::toplevel) {
        let rel = path.strip_prefix(&root).unwrap_or(path).to_string_lossy().into_owned();
        for commit in git::file_log(&root, &rel) {
            out.push(Entry { time: commit.time, kind: Kind::Commit { root: root.clone(), commit } });
        }
    }
    out.sort_by_key(|e| std::cmp::Reverse(e.time));
    out
}

pub struct Timeline {
    pub widget: gtk::Box,
    list: gtk::ListBox,
    empty: gtk::Label,
    entries: RefCell<Vec<Entry>>,
}

impl Timeline {
    pub fn new(pick: impl Fn(&Entry) + 'static) -> Rc<Timeline> {
        let list = gtk::ListBox::new();
        list.add_css_class("navigation-sidebar");
        let empty = gtk::Label::builder()
            .label("The active editor has no history yet.")
            .wrap(true)
            .xalign(0.0)
            .margin_top(8)
            .margin_bottom(8)
            .margin_start(12)
            .margin_end(12)
            .build();
        empty.add_css_class("dim-label");
        let scroll = gtk::ScrolledWindow::builder().child(&list).vexpand(true).hscrollbar_policy(gtk::PolicyType::Never).build();
        let widget = gtk::Box::new(gtk::Orientation::Vertical, 0);
        widget.set_vexpand(true);
        widget.append(&empty);
        widget.append(&scroll);
        let t = Rc::new(Timeline { widget, list: list.clone(), empty, entries: RefCell::default() });
        let w = Rc::downgrade(&t);
        list.connect_row_activated(move |_, row| {
            // Cloned: picking opens a tab, which refills the list.
            let entry = w.upgrade().and_then(|t| t.entries.borrow().get(row.index() as usize).cloned());
            if let Some(e) = entry {
                pick(&e);
            }
        });
        t
    }

    pub fn set(&self, entries: Vec<Entry>) {
        self.list.remove_all();
        let now = now();
        for e in &entries {
            let (icon, title, detail) = match &e.kind {
                Kind::Commit { commit, .. } => ("fern-git-symbolic", commit.subject.clone(), commit.author.clone()),
                Kind::Saved { .. } => ("document-save-symbolic", "File Saved".to_string(), String::new()),
            };
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            row.set_margin_start(6);
            row.append(&gtk::Image::from_icon_name(icon));
            row.append(&gtk::Label::builder().label(&title).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).build());
            let d = gtk::Label::builder().label(&detail).xalign(0.0).hexpand(true).ellipsize(gtk::pango::EllipsizeMode::End).build();
            d.add_css_class("dim-label");
            row.append(&d);
            let when = gtk::Label::new(Some(&git::relative_time(now - e.time)));
            when.add_css_class("dim-label");
            when.add_css_class("caption");
            row.append(&when);
            self.list.append(&gtk::ListBoxRow::builder().child(&row).tooltip_text(&title).build());
        }
        self.empty.set_visible(entries.is_empty());
        self.list.set_visible(!entries.is_empty());
        self.entries.replace(entries);
    }
}
