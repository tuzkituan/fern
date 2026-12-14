//! Git in the editor itself: inline blame on the caret line ("You, 3 days
//! ago • message", as GitLens shows it), the whole file's blame in the
//! gutter (Toggle File Blame), and the change peek a click on a change bar
//! opens, with Stage and Revert for that one change.

use crate::diff::Hunk;
use crate::editor::Editor;
use crate::git::{self, BlameLine};
use adw::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, gio, glib};
use sourceview5::subclass::prelude::*;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

pub struct State {
    lines: RefCell<Vec<BlameLine>>,
    /// The user's email, to say "You".
    me: RefCell<String>,
    timer: RefCell<Option<glib::SourceId>>,
    pub on: Cell<bool>,
    /// Bumped per request, so a slow old blame never overwrites a newer one.
    generation: Cell<u32>,
    /// Something changed in the repository (staged a change): refresh SCM.
    pub on_repo_changed: RefCell<Option<Rc<dyn Fn()>>>,
    /// Toggle File Blame: author and date beside every line.
    gutter: BlameGutter,
}

impl State {
    pub fn new() -> State {
        State {
            lines: RefCell::default(),
            me: RefCell::default(),
            timer: RefCell::default(),
            on: Cell::new(true),
            generation: Cell::new(0),
            on_repo_changed: RefCell::default(),
            gutter: BlameGutter::default(),
        }
    }

    /// The blame of line `line` (from 0), once known.
    pub fn line(&self, line: usize) -> Option<BlameLine> {
        self.lines.borrow().get(line).cloned()
    }
}

/// "Tuan, 3 days ago" at the first line of each run of lines from one
/// commit; the lines after it are blank.
pub fn gutter_texts(lines: &[BlameLine], me: &str) -> Vec<String> {
    let mut out = Vec::with_capacity(lines.len());
    let mut prev: Option<&str> = None;
    for b in lines {
        let key = if b.uncommitted { "" } else { b.hash.as_str() };
        out.push(if prev == Some(key) { String::new() } else { describe_line(b, me).0 });
        prev = Some(key);
    }
    out
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct BlameGutter {
        pub texts: RefCell<Vec<String>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for BlameGutter {
        const NAME: &'static str = "FernBlameGutter";
        type Type = super::BlameGutter;
        type ParentType = sourceview5::GutterRenderer;
    }

    impl ObjectImpl for BlameGutter {}
    impl WidgetImpl for BlameGutter {}

    impl GutterRendererImpl for BlameGutter {
        fn snapshot_line(&self, snapshot: &gtk::Snapshot, lines: &sourceview5::GutterLines, line: u32) {
            let texts = self.texts.borrow();
            let Some(text) = texts.get(line as usize).filter(|t| !t.is_empty()) else { return };
            let obj = self.obj();
            let layout = obj.create_pango_layout(Some(text));
            layout.set_width(((obj.width() - 16).max(0)) * gtk::pango::SCALE);
            layout.set_ellipsize(gtk::pango::EllipsizeMode::End);
            let (y, h) = crate::view::code_yrange(&*self.obj(), lines, line);
            let th = layout.pixel_size().1;
            let c = obj.color();
            snapshot.save();
            snapshot.translate(&gtk::graphene::Point::new(6.0, (y + (h - th) / 2) as f32));
            snapshot.append_layout(&layout, &gdk::RGBA::new(c.red(), c.green(), c.blue(), 0.5));
            snapshot.restore();
        }
    }
}

glib::wrapper! {
    pub struct BlameGutter(ObjectSubclass<imp::BlameGutter>)
        @extends sourceview5::GutterRenderer, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for BlameGutter {
    fn default() -> Self {
        let g: BlameGutter = glib::Object::new();
        g.set_visible(false);
        g
    }
}

/// Toggle File Blame.
pub fn toggle_file_blame(e: &Rc<Editor>) {
    let g = &e.git.gutter;
    g.set_visible(!g.is_visible());
    if g.is_visible() {
        fill_gutter(e);
        refresh(e);
    }
}

fn fill_gutter(e: &Editor) {
    let g = &e.git.gutter;
    if !g.is_visible() {
        return;
    }
    let texts = gutter_texts(&e.git.lines.borrow(), &e.git.me.borrow());
    // As wide as the longest, within reason.
    let widest = texts.iter().map(|t| t.chars().count()).max().unwrap_or(0).min(28);
    let w = g.create_pango_layout(Some(&"M".repeat(widest))).pixel_size().0;
    g.set_size_request(w + 16, -1);
    g.imp().texts.replace(texts);
    g.queue_draw();
}

fn caret_line(e: &Editor) -> i32 {
    e.buffer.iter_at_mark(&e.buffer.get_insert()).line()
}

pub fn install(e: &Rc<Editor>) {
    sourceview5::prelude::ViewExt::gutter(&e.view, gtk::TextWindowType::Left).insert(&e.git.gutter, -100);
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
            e.view.set_line_ends(crate::view::EndSource::Blame, Vec::new());
            schedule(&e);
        }
    });
    // Hovering the inline blame shows the commit, as GitLens does.
    e.view.set_has_tooltip(true);
    let w = Rc::downgrade(e);
    e.view.connect_query_tooltip(move |v, x, y, keyboard, tip| {
        let Some(e) = w.upgrade() else { return false };
        if keyboard || !e.git.on.get() {
            return false;
        }
        let (bx, by) = v.window_to_buffer_coords(gtk::TextWindowType::Widget, x, y);
        let line = caret_line(&e);
        let Some(mut end) = e.buffer.iter_at_line(line) else { return false };
        if !end.ends_line() {
            end.forward_to_line_end();
        }
        let loc = v.iter_location(&end);
        if by < loc.y() || by >= loc.y() + loc.height() || bx <= loc.x() {
            return false;
        }
        let lines = e.git.lines.borrow();
        let Some(b) = lines.get(line as usize) else { return false };
        tip.set_markup(Some(&blame_tooltip(b, &e.git.me.borrow())));
        true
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
pub fn repo_path(path: &std::path::Path) -> Option<(PathBuf, String)> {
    let root = git::toplevel(path.parent()?)?;
    let rel = path.strip_prefix(&root).ok()?.to_string_lossy().replace('\\', "/");
    Some((root, rel))
}

/// Blames the current text in the background.
pub fn refresh(e: &Rc<Editor>) {
    if !e.git.on.get() {
        e.view.set_line_ends(crate::view::EndSource::Blame, Vec::new());
        if !e.git.gutter.is_visible() {
            return;
        }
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
        fill_gutter(&e);
    });
}

/// "You, 3 days ago • Fix the parser" for a line, if blamed.
fn describe(e: &Editor, line: i32) -> Option<(String, String)> {
    let lines = e.git.lines.borrow();
    Some(describe_line(lines.get(line as usize)?, &e.git.me.borrow()))
}

/// ("You, 3 days ago", "You, 3 days ago • Fix the parser") for one blamed
/// line; `me` is the user's email.
pub fn describe_line(b: &BlameLine, me: &str) -> (String, String) {
    if b.uncommitted {
        return ("You, now".into(), "You, now • Uncommitted changes".into());
    }
    let who = if !b.mail.is_empty() && me == b.mail { "You".to_string() } else { b.author.clone() };
    let when = git::relative_time(glib::real_time() / 1_000_000 - b.time);
    let short = format!("{who}, {when}");
    (short.clone(), format!("{short} • {}", b.summary))
}

/// Author, date, commit and message of a blamed line, as Pango markup.
fn blame_tooltip(b: &BlameLine, me: &str) -> String {
    if b.uncommitted {
        return "<b>You</b>\nUncommitted changes".into();
    }
    let esc = |t: &str| glib::markup_escape_text(t).to_string();
    let who = if !b.mail.is_empty() && me == b.mail { format!("{} (you)", b.author) } else { b.author.clone() };
    let when = glib::DateTime::from_unix_local(b.time).and_then(|d| d.format("%B %-d, %Y at %H:%M")).map(|d| d.to_string()).unwrap_or_default();
    let ago = git::relative_time(glib::real_time() / 1_000_000 - b.time);
    let short: String = b.hash.chars().take(7).collect();
    format!(
        "<b>{}</b>  {}\n{} ({})\n\n{}\n\n<span font_family=\"monospace\" alpha=\"70%\">{}</span>",
        esc(&who),
        esc(&format!("<{}>", b.mail)),
        esc(&when),
        esc(&ago),
        esc(&b.summary),
        esc(&short)
    )
}

fn show(e: &Editor) {
    e.view.set_line_ends(crate::view::EndSource::Blame, Vec::new());
    if !e.git.on.get() || e.is_dirty() && e.git.lines.borrow().is_empty() {
        return;
    }
    let line = caret_line(e);
    if let Some((_, long)) = describe(e, line) {
        e.view.set_line_ends(crate::view::EndSource::Blame, vec![(line, long, crate::view::EndTone::Dim)]);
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

#[cfg(test)]
mod tests {
    use super::*;

    fn line(hash: &str) -> BlameLine {
        BlameLine {
            author: "Ann".into(),
            mail: "a@x".into(),
            time: 0,
            summary: String::new(),
            uncommitted: hash.is_empty(),
            hash: hash.into(),
            path: String::new(),
            orig_line: 0,
        }
    }

    #[test]
    fn gutter_names_each_run_once() {
        let t = gutter_texts(&[line("a"), line("a"), line("b"), line(""), line("")], "me@x");
        assert!(t[0].starts_with("Ann, ") && t[1].is_empty() && t[2].starts_with("Ann, "));
        assert_eq!((t[3].as_str(), t[4].as_str()), ("You, now", ""));
    }
}
