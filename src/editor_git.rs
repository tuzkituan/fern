//! Git in the editor itself: inline blame on the caret line ("You, 3 days
//! ago • message", as GitLens shows it) and the change peek a click on a
//! change bar opens, with Stage and Revert for that one change.

use crate::diff::Hunk;
use crate::editor::Editor;
use crate::git::{self, BlameLine};
use adw::prelude::*;
use gtk::{gio, glib};
use sourceview5::prelude::*;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

pub struct State {
    provider: sourceview5::AnnotationProvider,
    lines: RefCell<Vec<BlameLine>>,
    /// The user's email, to say "You".
    me: RefCell<String>,
    timer: RefCell<Option<glib::SourceId>>,
    pub on: Cell<bool>,
    /// Bumped per request, so a slow old blame never overwrites a newer one.
    generation: Cell<u32>,
    /// Something changed in the repository (staged a change): refresh SCM.
    pub on_repo_changed: RefCell<Option<Rc<dyn Fn()>>>,
}

impl State {
    pub fn new(view: &impl IsA<sourceview5::View>) -> State {
        let provider = sourceview5::AnnotationProvider::new();
        sourceview5::prelude::ViewExt::annotations(view.as_ref()).add_provider(&provider);
        State {
            provider,
            lines: RefCell::default(),
            me: RefCell::default(),
            timer: RefCell::default(),
            on: Cell::new(true),
            generation: Cell::new(0),
            on_repo_changed: RefCell::default(),
        }
    }
}

fn caret_line(e: &Editor) -> i32 {
    e.buffer.iter_at_mark(&e.buffer.get_insert()).line()
}

pub fn install(e: &Rc<Editor>) {
    let w = Rc::downgrade(e);
    e.buffer.connect_mark_set(move |b, _, mark| {
        if mark == &b.get_insert()
            && let Some(e) = w.upgrade() {
                show(&e);
            }
    });
    let w = Rc::downgrade(e);
    e.buffer.connect_changed(move |_| {
        if let Some(e) = w.upgrade() {
            // The line under the caret is being edited: hide its blame now.
            e.git.provider.remove_all();
            schedule(&e);
        }
    });
    let w = Rc::downgrade(e);
    e.change_gutter_activate(Box::new(move |line| {
        if let Some(e) = w.upgrade() {
            peek_change(&e, line as usize);
        }
    }));
}

pub fn schedule(e: &Rc<Editor>) {
    if let Some(id) = e.git.timer.take() {
        id.remove();
    }
    let w = Rc::downgrade(e);
    let id = glib::timeout_add_local_once(Duration::from_millis(1200), move || {
        if let Some(e) = w.upgrade() {
            e.git.timer.take();
            refresh(&e);
        }
    });
    e.git.timer.replace(Some(id));
}

/// Where the file sits in its repository: (root, path relative to it).
fn repo_path(path: &std::path::Path) -> Option<(PathBuf, String)> {
    let root = git::toplevel(path.parent()?)?;
    let rel = path.strip_prefix(&root).ok()?.to_string_lossy().replace('\\', "/");
    Some((root, rel))
}

/// Blames the current text in the background.
pub fn refresh(e: &Rc<Editor>) {
    if !e.git.on.get() {
        e.git.provider.remove_all();
        return;
    }
    let Some(path) = e.path.borrow().clone() else { return };
    let (s, end) = e.buffer.bounds();
    let text = e.buffer.text(&s, &end, true).to_string();
    let g = e.git.generation.get() + 1;
    e.git.generation.set(g);
    let w = Rc::downgrade(e);
    glib::spawn_future_local(async move {
        let r = gio::spawn_blocking(move || {
            let (root, rel) = repo_path(&path)?;
            let me = git::run(&root, &["config", "user.email"]).unwrap_or_default().trim().to_string();
            Some((git::blame(&root, &rel, &text).ok()?, me))
        })
        .await
        .ok()
        .flatten();
        let Some(e) = w.upgrade() else { return };
        if e.git.generation.get() != g {
            return;
        }
        let (lines, me) = r.unwrap_or_default();
        e.git.lines.replace(lines);
        e.git.me.replace(me);
        show(&e);
    });
}

/// "You, 3 days ago • Fix the parser" for a line, if blamed.
fn describe(e: &Editor, line: i32) -> Option<(String, String)> {
    let lines = e.git.lines.borrow();
    let b = lines.get(line as usize)?;
    if b.uncommitted {
        return Some(("You, now".into(), "You, now • Uncommitted changes".into()));
    }
    let who = if !b.mail.is_empty() && *e.git.me.borrow() == b.mail { "You".to_string() } else { b.author.clone() };
    let when = git::relative_time(glib::real_time() / 1_000_000 - b.time);
    let short = format!("{who}, {when}");
    Some((short.clone(), format!("{short} • {}", b.summary)))
}

/// Short blame of the caret line for the status bar.
pub fn status_text(e: &Editor) -> Option<String> {
    if !e.git.on.get() {
        return None;
    }
    describe(e, caret_line(e)).map(|d| d.0)
}

fn show(e: &Editor) {
    e.git.provider.remove_all();
    if !e.git.on.get() || e.is_dirty() && e.git.lines.borrow().is_empty() {
        return;
    }
    let line = caret_line(e);
    if let Some((_, long)) = describe(e, line) {
        let a = sourceview5::Annotation::new(Some(&long), None::<gio::Icon>, line, sourceview5::AnnotationStyle::None);
        e.git.provider.add_annotation(&a);
    }
}

// ---- change peek ----

fn hunk_lines(e: &Editor, h: &Hunk) -> Vec<String> {
    (h.new_start..h.new_start + h.new_len)
        .map(|l| {
            let Some(s) = e.buffer.iter_at_line(l as i32) else { return String::new() };
            let mut end = s;
            if !end.ends_line() {
                end.forward_to_line_end();
            }
            e.buffer.text(&s, &end, true).to_string()
        })
        .collect()
}

/// Alt+F3 / Shift+Alt+F3: the next or previous change after the caret.
pub fn step_change(e: &Rc<Editor>, forward: bool) -> bool {
    let hunks = e.hunks();
    if hunks.is_empty() {
        return false;
    }
    let line = caret_line(e) as usize;
    let index = if forward {
        hunks.iter().position(|h| h.marker_line() > line).unwrap_or(0)
    } else {
        hunks.iter().rposition(|h| h.marker_line() < line).unwrap_or(hunks.len() - 1)
    };
    show_hunk(e, &hunks, index);
    true
}

/// A click on a change bar: the old and new lines of that change inline,
/// with Stage, Revert and next/previous change.
pub fn peek_change(e: &Rc<Editor>, line: usize) {
    let hunks = e.hunks();
    let Some(index) = hunks.iter().position(|h| h.covers(line)) else { return };
    show_hunk(e, &hunks, index);
}

fn show_hunk(e: &Rc<Editor>, hunks: &[Hunk], index: usize) {
    let h = hunks[index].clone();
    // The panel opens under the change.
    if let Some(it) = e.buffer.iter_at_line(h.marker_line() as i32) {
        e.buffer.place_cursor(&it);
        e.view.scroll_to_iter(&mut it.clone(), 0.2, false, 0.0, 0.0);
    }

    let header = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    header.add_css_class("fern-peek-header");
    let title = gtk::Label::builder()
        .label(format!("Change {} of {}", index + 1, hunks.len()))
        .xalign(0.0)
        .hexpand(true)
        .build();
    title.add_css_class("heading");
    header.append(&title);
    let button = |label: &str, tip: &str| {
        let b = gtk::Button::with_label(label);
        b.add_css_class("flat");
        b.set_tooltip_text(Some(tip));
        header.append(&b);
        b
    };
    let stage = button("Stage", "Stage this change only");
    let revert = button("Revert", "Put back the committed lines");
    let icon = |name: &str, tip: &str| {
        let b = gtk::Button::from_icon_name(name);
        b.add_css_class("flat");
        b.set_tooltip_text(Some(tip));
        header.append(&b);
        b
    };
    let prev = icon("go-up-symbolic", "Previous Change");
    let next = icon("go-down-symbolic", "Next Change");
    let close = icon("window-close-symbolic", "Close (Escape)");

    // The change as a small diff: removed lines, then added lines.
    let view = gtk::TextView::builder().editable(false).cursor_visible(false).monospace(true).left_margin(8).build();
    let buf = view.buffer();
    let del = gtk::TextTag::builder().name("del").paragraph_background("rgba(224,27,36,0.18)").build();
    let add = gtk::TextTag::builder().name("add").paragraph_background("rgba(46,194,126,0.18)").build();
    buf.tag_table().add(&del);
    buf.tag_table().add(&add);
    let new_lines = hunk_lines(e, &h);
    let mut it = buf.end_iter();
    for l in &h.old_lines {
        buf.insert_with_tags(&mut it, &format!("- {l}\n"), &[&del]);
    }
    for l in &new_lines {
        buf.insert_with_tags(&mut it, &format!("+ {l}\n"), &[&add]);
    }
    let scroll = gtk::ScrolledWindow::builder().child(&view).vexpand(true).build();
    let panel = gtk::Box::new(gtk::Orientation::Vertical, 0);
    panel.add_css_class("fern-peek-panel");
    panel.append(&header);
    panel.append(&scroll);
    let rows = (h.old_lines.len() + new_lines.len()) as i32;
    crate::intel::show_inline(e, &panel, (rows * 20 + 48).clamp(80, 260));

    let n = hunks.len();
    for (b, step) in [(&prev, n - 1), (&next, 1)] {
        let w = Rc::downgrade(e);
        b.connect_clicked(move |_| {
            if let Some(e) = w.upgrade() {
                let hunks = e.hunks();
                if !hunks.is_empty() {
                    show_hunk(&e, &hunks, (index + step) % hunks.len());
                }
            }
        });
    }
    let w = Rc::downgrade(e);
    close.connect_clicked(move |_| {
        if let Some(e) = w.upgrade() {
            crate::intel::close_inline(&e);
            e.view.grab_focus();
        }
    });

    let w = Rc::downgrade(e);
    let hr = h.clone();
    revert.connect_clicked(move |_| {
        let Some(e) = w.upgrade() else { return };
        crate::intel::close_inline(&e);
        let b = &e.buffer;
        let old = hr.old_lines.join("\n");
        b.begin_user_action();
        let start = b.iter_at_line(hr.new_start as i32);
        match start {
            Some(mut s) if hr.new_len > 0 => {
                let mut end = b.iter_at_line((hr.new_start + hr.new_len - 1) as i32).unwrap_or(b.end_iter());
                if !end.ends_line() {
                    end.forward_to_line_end();
                }
                b.delete(&mut s, &mut end);
                b.insert(&mut s, &old);
            }
            // A deletion: put the lines back at the start of the next line.
            Some(mut s) => b.insert(&mut s, &format!("{old}\n")),
            None => {
                let mut end = b.end_iter();
                b.insert(&mut end, &format!("\n{old}"));
            }
        }
        b.end_user_action();
        e.view.grab_focus();
    });

    let w = Rc::downgrade(e);
    stage.connect_clicked(move |_| {
        let Some(e) = w.upgrade() else { return };
        let (Some(path), Some(base)) = (e.path.borrow().clone(), e.git_base()) else { return };
        let new_lines = hunk_lines(&e, &h);
        let staged = crate::diff::apply_hunk(&base, &h, &new_lines);
        let w = Rc::downgrade(&e);
        glib::spawn_future_local(async move {
            let r = gio::spawn_blocking(move || {
                let (root, rel) = repo_path(&path).ok_or("Not in a git repository")?;
                // The change is relative to HEAD; only stage onto an index
                // that still matches it, or the result would be wrong.
                let index = git::show(&root, &format!(":{rel}"));
                if index.is_some_and(|i| i != base) {
                    return Err("This file already has staged changes: stage the whole file from Source Control".to_string());
                }
                git::stage_blob(&root, &rel, &staged)
            })
            .await
            .unwrap_or_else(|_| Err("git failed".into()));
            let Some(e) = w.upgrade() else { return };
            crate::intel::close_inline(&e);
            match r {
                Ok(()) => {
                    let cb = e.git.on_repo_changed.borrow().clone();
                    if let Some(cb) = cb {
                        cb();
                    }
                    crate::explorer::toast(&e.root, "Change staged");
                }
                Err(err) => crate::explorer::toast(&e.root, &err),
            }
        });
    });
}
