//! Typing helpers from VS Code: auto-closing brackets and quotes (with
//! overtype and pair delete), and bracket pair colorization.

use adw::prelude::*;
use gtk::{gdk, glib};
use sourceview5::prelude::*;
use std::cell::RefCell;

const OPEN: [char; 3] = ['(', '[', '{'];
const CLOSE: [char; 3] = [')', ']', '}'];

fn closer(c: char) -> Option<char> {
    match c {
        '(' => Some(')'),
        '[' => Some(']'),
        '{' => Some('}'),
        '"' | '\'' | '`' => Some(c),
        _ => None,
    }
}

/// Languages where a quote character is not auto-closed (lifetimes, chars
/// as words, Lisp quoting...).
fn closes_quote(q: char, lang: &str) -> bool {
    match q {
        '\'' => !matches!(lang, "rust" | "commonlisp" | "scheme" | "clojure" | "ocaml" | "markdown" | "latex"),
        '`' => matches!(lang, "js" | "javascript" | "typescript" | "typescript-jsx" | "jsx" | "markdown" | "sh" | "go" | "kotlin"),
        _ => true,
    }
}

/// VS Code's `autoCloseBefore`: only close when the next character is one
/// of these (or the line ends).
fn may_close_before(next: &gtk::TextIter) -> bool {
    next.ends_line() || next.char().is_whitespace() || ";:.,=}])>".contains(next.char())
}

fn in_context(b: &sourceview5::Buffer, it: &gtk::TextIter, class: &str) -> bool {
    b.iter_has_context_class(it, class)
}

/// Closers the editor typed itself; only these are typed over.
#[derive(Default)]
pub struct AutoClose {
    marks: RefCell<Vec<gtk::TextMark>>,
}

impl AutoClose {
    fn remember(&self, b: &sourceview5::Buffer, at: &gtk::TextIter) {
        let mut m = self.marks.borrow_mut();
        if m.len() > 32 {
            let old = m.remove(0);
            b.delete_mark(&old);
        }
        m.push(b.create_mark(None, at, false));
    }

    /// Finds (and forgets) a remembered closer at `at`.
    fn take(&self, b: &sourceview5::Buffer, at: &gtk::TextIter, c: char) -> bool {
        let mut m = self.marks.borrow_mut();
        let caret_line = at.line();
        // Forget closers on other lines or ones that were deleted.
        m.retain(|mark| {
            let it = b.iter_at_mark(mark);
            let ch = it.char();
            let keep = it.line() == caret_line && (CLOSE.contains(&ch) || matches!(ch, '"' | '\'' | '`'));
            if !keep {
                b.delete_mark(mark);
            }
            keep
        });
        if let Some(i) = m.iter().position(|mark| b.iter_at_mark(mark).offset() == at.offset() && at.char() == c) {
            let mark = m.remove(i);
            b.delete_mark(&mark);
            return true;
        }
        false
    }

    /// Handles a typed key. Returns true when it did the edit itself.
    pub fn key(&self, b: &sourceview5::Buffer, key: gdk::Key, state: gdk::ModifierType, lang: &str) -> bool {
        if state.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK | gdk::ModifierType::SUPER_MASK) {
            return false;
        }
        if key == gdk::Key::BackSpace {
            return self.backspace(b);
        }
        let Some(c) = key.to_unicode() else { return false };

        // Wrap a selection: (selection) "selection"
        if let (Some(cl), Some((s, e))) = (closer(c), b.selection_bounds()) {
            if c == '`' && !closes_quote(c, lang) {
                return false;
            }
            let (so, eo) = (s.offset(), e.offset());
            b.begin_user_action();
            let mut end = b.iter_at_offset(eo);
            b.insert(&mut end, &cl.to_string());
            let mut start = b.iter_at_offset(so);
            b.insert(&mut start, &c.to_string());
            b.end_user_action();
            b.select_range(&b.iter_at_offset(so + 1), &b.iter_at_offset(eo + 1));
            return true;
        }

        let caret = b.iter_at_mark(&b.get_insert());
        let quote = matches!(c, '"' | '\'' | '`');

        // Type over a closer we inserted.
        if (CLOSE.contains(&c) || quote) && caret.char() == c && self.take(b, &caret, c) {
            let mut next = caret;
            next.forward_char();
            b.place_cursor(&next);
            return true;
        }

        let Some(cl) = closer(c) else { return false };
        if !may_close_before(&caret) {
            return false;
        }
        if quote {
            if !closes_quote(c, lang) || in_context(b, &caret, "string") || in_context(b, &caret, "comment") {
                return false;
            }
            let mut prev = caret;
            if prev.backward_char() && (prev.char().is_alphanumeric() || prev.char() == '_' || prev.char() == c) {
                return false;
            }
        } else if !OPEN.contains(&c) {
            return false;
        }
        b.begin_user_action();
        let mut it = caret;
        b.insert(&mut it, &format!("{c}{cl}"));
        it.backward_char();
        b.place_cursor(&it);
        b.end_user_action();
        self.remember(b, &it);
        true
    }

    /// Backspace between an empty pair deletes both halves.
    fn backspace(&self, b: &sourceview5::Buffer) -> bool {
        if b.has_selection() {
            return false;
        }
        let caret = b.iter_at_mark(&b.get_insert());
        let mut prev = caret;
        if !prev.backward_char() {
            return false;
        }
        let pair = closer(prev.char()).is_some_and(|cl| cl == caret.char());
        if !pair {
            return false;
        }
        let mut end = caret;
        end.forward_char();
        b.begin_user_action();
        b.delete(&mut prev, &mut end);
        b.end_user_action();
        true
    }
}

/// Bracket pair colorization: depth-cycled colors on (), [] and {},
/// skipping strings and comments.
pub struct BracketColors {
    tags: [gtk::TextTag; 3],
    /// (char offset, depth) of every bracket, from the last full scan.
    found: RefCell<Vec<(i32, u8)>>,
    timer: RefCell<Option<glib::SourceId>>,
    /// Offsets already painted, so scrolling within them does nothing.
    painted: std::cell::Cell<(i32, i32)>,
}

const DARK: [&str; 3] = ["#ffd700", "#da70d6", "#179fff"];
const LIGHT: [&str; 3] = ["#0431fa", "#319331", "#7b3814"];

impl BracketColors {
    pub fn new(b: &sourceview5::Buffer) -> BracketColors {
        let tags = [0, 1, 2].map(|i| {
            let t = gtk::TextTag::new(Some(&format!("fern-bracket-{i}")));
            b.tag_table().add(&t);
            t
        });
        BracketColors { tags, found: RefCell::default(), timer: RefCell::default(), painted: std::cell::Cell::new((0, -1)) }
    }

    pub fn set_dark(&self, dark: bool) {
        for (t, c) in self.tags.iter().zip(if dark { DARK } else { LIGHT }) {
            t.set_foreground(Some(c));
        }
    }

    pub fn clear(&self, b: &sourceview5::Buffer) {
        self.found.borrow_mut().clear();
        self.painted.set((0, -1));
        let (s, e) = b.bounds();
        for t in &self.tags {
            b.remove_tag(t, &s, &e);
        }
    }

    /// Scans the whole buffer, debounced, then colors what is visible.
    pub fn schedule(self: &std::rc::Rc<Self>, view: &impl IsA<gtk::TextView>) {
        if let Some(id) = self.timer.take() {
            id.remove();
        }
        let me = std::rc::Rc::downgrade(self);
        let view = view.as_ref().clone();
        let id = glib::timeout_add_local_once(std::time::Duration::from_millis(150), move || {
            let Some(me) = me.upgrade() else { return };
            me.timer.take();
            me.scan(&view);
            me.paint(&view);
        });
        self.timer.replace(Some(id));
    }

    fn scan(&self, view: &gtk::TextView) {
        let b = view.buffer().downcast::<sourceview5::Buffer>().unwrap();
        let mut found = self.found.borrow_mut();
        found.clear();
        if b.char_count() > 2_000_000 {
            return;
        }
        let (s, e) = b.bounds();
        let text = b.text(&s, &e, true);
        let mut depth: Vec<u8> = Vec::new();
        for (off, ch) in text.chars().enumerate() {
            let open = OPEN.contains(&ch);
            if !open && !CLOSE.contains(&ch) {
                continue;
            }
            let it = b.iter_at_offset(off as i32);
            if in_context(&b, &it, "string") || in_context(&b, &it, "comment") {
                continue;
            }
            if open {
                found.push((off as i32, (depth.len() % 3) as u8));
                depth.push(0);
            } else if depth.pop().is_some() {
                found.push((off as i32, (depth.len() % 3) as u8));
            }
        }
    }

    /// After scrolling: paint only if the view left the painted region.
    pub fn scrolled(&self, view: &gtk::TextView) {
        if self.found.borrow().is_empty() {
            return;
        }
        let r = view.visible_rect();
        let (s, _) = view.line_at_y(r.y());
        let (e, _) = view.line_at_y(r.y() + r.height());
        let (ps, pe) = self.painted.get();
        if s.offset() < ps || e.offset() > pe {
            self.paint(view);
        }
    }

    /// Applies the colors to the visible part of the buffer (and a margin).
    pub fn paint(&self, view: &gtk::TextView) {
        let b = view.buffer();
        let r = view.visible_rect();
        let (mut s, _) = view.line_at_y(r.y());
        let (mut e, _) = view.line_at_y(r.y() + r.height());
        s.backward_lines(80);
        e.forward_lines(80);
        if !e.ends_line() {
            e.forward_to_line_end();
        }
        for t in &self.tags {
            b.remove_tag(t, &s, &e);
            // Above the syntax colors, which are added later.
            t.set_priority(b.tag_table().size() - 1);
        }
        self.painted.set((s.offset(), e.offset()));
        let found = self.found.borrow();
        let first = found.partition_point(|(o, _)| *o < s.offset());
        for &(off, d) in found[first..].iter().take_while(|(o, _)| *o < e.offset()) {
            let a = b.iter_at_offset(off);
            let mut z = a;
            z.forward_char();
            b.apply_tag(&self.tags[d as usize], &a, &z);
        }
    }
}
