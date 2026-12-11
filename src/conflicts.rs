//! Merge conflicts in the editor, as VS Code shows them: the current and
//! incoming sides tinted, and Accept Current | Accept Incoming | Accept Both
//! at the end of each `<<<<<<<` line.

use crate::editor::Editor;
use gtk::prelude::*;
use gtk::{gdk, glib};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

/// Line numbers of one conflict's markers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Conflict {
    pub start: usize,
    /// `|||||||`, in diff3 style: the common ancestor follows it.
    pub base: Option<usize>,
    pub sep: usize,
    pub end: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Keep {
    Current,
    Incoming,
    Both,
}

pub fn find(lines: &[&str]) -> Vec<Conflict> {
    let mut out = Vec::new();
    let (mut start, mut base, mut sep) = (None, None, None);
    for (i, l) in lines.iter().enumerate() {
        if l.starts_with("<<<<<<<") {
            (start, base, sep) = (Some(i), None, None);
        } else if l.starts_with("|||||||") && start.is_some() && sep.is_none() {
            base = Some(i);
        } else if l.starts_with("=======") && start.is_some() && sep.is_none() {
            sep = Some(i);
        } else if l.starts_with(">>>>>>>")
            && let (Some(s), Some(m)) = (start, sep)
        {
            out.push(Conflict { start: s, base, sep: m, end: i });
            (start, base, sep) = (None, None, None);
        }
    }
    out
}

/// The lines that replace the conflict, markers included.
pub fn resolve<'a>(lines: &[&'a str], c: &Conflict, keep: Keep) -> Vec<&'a str> {
    let current = &lines[c.start + 1..c.base.unwrap_or(c.sep)];
    let incoming = &lines[c.sep + 1..c.end];
    match keep {
        Keep::Current => current.to_vec(),
        Keep::Incoming => incoming.to_vec(),
        Keep::Both => current.iter().chain(incoming).copied().collect(),
    }
}

#[derive(Default)]
pub struct State {
    actions: RefCell<Vec<gtk::Widget>>,
    timer: RefCell<Option<glib::SourceId>>,
}

pub fn install(e: &Rc<Editor>) {
    let table = e.buffer.tag_table();
    for (name, rgba) in [("conflict-current", (0.18, 0.76, 0.49, 0.16)), ("conflict-incoming", (0.21, 0.52, 0.89, 0.16)), ("conflict-marker", (0.5, 0.5, 0.5, 0.16))] {
        if table.lookup(name).is_none() {
            let tag = gtk::TextTag::builder()
                .name(name)
                .paragraph_background_rgba(&gdk::RGBA::new(rgba.0, rgba.1, rgba.2, rgba.3))
                .build();
            table.add(&tag);
        }
    }
    let w = Rc::downgrade(e);
    e.buffer.connect_changed(move |_| {
        if let Some(e) = w.upgrade() {
            schedule(&e);
        }
    });
    schedule(e);
}

fn schedule(e: &Rc<Editor>) {
    if let Some(id) = e.conflicts.timer.take() {
        id.remove();
    }
    let w = Rc::downgrade(e);
    let id = glib::timeout_add_local_once(Duration::from_millis(250), move || {
        if let Some(e) = w.upgrade() {
            e.conflicts.timer.take();
            refresh(&e);
        }
    });
    e.conflicts.timer.replace(Some(id));
}

fn line_range(e: &Editor, from: usize, to: usize) -> (gtk::TextIter, gtk::TextIter) {
    let s = e.buffer.iter_at_line(from as i32).unwrap_or_else(|| e.buffer.end_iter());
    let mut end = e.buffer.iter_at_line(to as i32).unwrap_or_else(|| e.buffer.end_iter());
    end.forward_line();
    (s, end)
}

fn refresh(e: &Rc<Editor>) {
    for w in e.conflicts.actions.take() {
        e.view.remove(&w);
    }
    let (s, end) = e.buffer.bounds();
    for tag in ["conflict-current", "conflict-incoming", "conflict-marker"] {
        e.buffer.remove_tag_by_name(tag, &s, &end);
    }
    let text = e.buffer.text(&s, &end, true);
    if !text.contains("<<<<<<<") {
        return;
    }
    let lines: Vec<&str> = text.split('\n').collect();
    for c in find(&lines) {
        for (from, to, tag) in [
            (c.start, c.start, "conflict-marker"),
            (c.start + 1, c.base.unwrap_or(c.sep).saturating_sub(1), "conflict-current"),
            (c.sep, c.sep, "conflict-marker"),
            (c.sep + 1, c.end.saturating_sub(1), "conflict-incoming"),
            (c.end, c.end, "conflict-marker"),
        ] {
            if to >= from {
                let (a, b) = line_range(e, from, to);
                e.buffer.apply_tag_by_name(tag, &a, &b);
            }
        }
        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        bar.add_css_class("fern-conflict-actions");
        for (label, keep) in [("Accept Current", Keep::Current), ("Accept Incoming", Keep::Incoming), ("Accept Both", Keep::Both)] {
            let b = gtk::Button::builder().label(label).build();
            b.add_css_class("flat");
            let w = Rc::downgrade(e);
            b.connect_clicked(move |_| {
                if let Some(e) = w.upgrade() {
                    accept(&e, c, keep);
                }
            });
            bar.append(&b);
        }
        let Some(line) = e.buffer.iter_at_line(c.start as i32) else { continue };
        let mut eol = line;
        if !eol.ends_line() {
            eol.forward_to_line_end();
        }
        let x = e.view.iter_location(&eol).x() + 24;
        let (y, _) = e.view.line_yrange(&line);
        e.view.add_overlay(&bar, x, y);
        e.conflicts.actions.borrow_mut().push(bar.upcast());
    }
}

fn accept(e: &Rc<Editor>, c: Conflict, keep: Keep) {
    let (s, end) = e.buffer.bounds();
    let text = e.buffer.text(&s, &end, true);
    let lines: Vec<&str> = text.split('\n').collect();
    // Only if the conflict is still where it was drawn.
    if !find(&lines).contains(&c) {
        return;
    }
    let mut keep_text = resolve(&lines, &c, keep).join("\n");
    let (mut a, mut b) = line_range(e, c.start, c.end);
    // The block took its last newline with it (unless it ends the file).
    if !keep_text.is_empty() && b.line() as usize > c.end {
        keep_text.push('\n');
    }
    e.buffer.begin_user_action();
    e.buffer.delete(&mut a, &mut b);
    e.buffer.insert(&mut a, &keep_text);
    e.buffer.end_user_action();
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "a\n<<<<<<< HEAD\nmine\n=======\ntheirs\n>>>>>>> branch\nz";

    #[test]
    fn finds_conflicts() {
        let lines: Vec<&str> = TEXT.split('\n').collect();
        assert_eq!(find(&lines), vec![Conflict { start: 1, base: None, sep: 3, end: 5 }]);
    }

    #[test]
    fn finds_diff3_conflicts() {
        let lines = ["<<<<<<< ours", "x", "||||||| base", "o", "=======", "y", ">>>>>>> theirs"];
        assert_eq!(find(&lines), vec![Conflict { start: 0, base: Some(2), sep: 4, end: 6 }]);
        assert_eq!(resolve(&lines, &find(&lines)[0], Keep::Current), vec!["x"]);
    }

    #[test]
    fn resolves_each_way() {
        let lines: Vec<&str> = TEXT.split('\n').collect();
        let c = find(&lines)[0];
        assert_eq!(resolve(&lines, &c, Keep::Current), vec!["mine"]);
        assert_eq!(resolve(&lines, &c, Keep::Incoming), vec!["theirs"]);
        assert_eq!(resolve(&lines, &c, Keep::Both), vec!["mine", "theirs"]);
    }

    #[test]
    fn ignores_unfinished_conflicts() {
        assert!(find(&["<<<<<<< a", "x", "======="]).is_empty());
    }
}
