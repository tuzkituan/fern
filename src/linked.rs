//! Linked tag editing, as VS Code's for HTML and JSX: renaming an opening
//! tag renames its closing tag as you type, and the other way round.

use crate::editor::Editor;
use adw::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const LANGUAGES: [&str; 9] = ["html", "xml", "xslt", "mxml", "php", "erb-html", "js", "jsx", "typescript-jsx"];

fn is_name_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | ':')
}

/// Char ranges of a tag name and its partner's in `text`, when `at` (a char
/// offset) is in or at the end of a tag name.
pub fn pair_at(text: &[char], at: usize) -> Option<[(usize, usize); 2]> {
    let mut start = at.min(text.len());
    while start > 0 && is_name_char(text[start - 1]) {
        start -= 1;
    }
    let mut end = at.min(text.len());
    while end < text.len() && is_name_char(text[end]) {
        end += 1;
    }
    let closing = start >= 2 && text[start - 1] == '/' && text[start - 2] == '<';
    let opening = start >= 1 && text[start - 1] == '<' && !closing;
    if !opening && !closing {
        return None;
    }
    let name: String = text[start..end].iter().collect();
    // Every tag of this name, in order: (name start, name end, is closing,
    // is self-closing).
    let mut tags = Vec::new();
    let mut i = 0;
    while i < text.len() {
        if text[i] == '<' {
            let close = text.get(i + 1) == Some(&'/');
            let ns = i + 1 + close as usize;
            let mut ne = ns;
            while ne < text.len() && is_name_char(text[ne]) {
                ne += 1;
            }
            if ne > ns && text[ns..ne].iter().copied().eq(name.chars()) {
                // Self-closing: "/>" ends the tag.
                let mut j = ne;
                while j < text.len() && text[j] != '>' && text[j] != '<' {
                    j += 1;
                }
                let self_closing = j < text.len() && text[j] == '>' && text[j - 1] == '/';
                tags.push((ns, ne, close, self_closing));
            }
            i = ne.max(i + 1);
        } else {
            i += 1;
        }
    }
    let me = tags.iter().position(|t| t.0 == start)?;
    if tags[me].3 {
        return None;
    }
    let mut depth = 0i32;
    let partner = if opening {
        tags[me + 1..].iter().find(|t| {
            if t.3 {
                return false;
            }
            depth += if t.2 { -1 } else { 1 };
            depth < 0
        })
    } else {
        tags[..me].iter().rev().find(|t| {
            if t.3 {
                return false;
            }
            depth += if t.2 { 1 } else { -1 };
            depth < 0
        })
    }?;
    Some([(start, end), (partner.0, partner.1)])
}

/// Marks around both names: start (left gravity) and end (right gravity), so
/// typing at either edge stays inside.
type Pair = [(gtk::TextMark, gtk::TextMark); 2];

pub fn install(e: &Rc<Editor>) {
    let pair: Rc<RefCell<Option<Pair>>> = Rc::default();
    let syncing = Rc::new(Cell::new(false));
    let drop_pair = |b: &gtk::TextBuffer, pair: &RefCell<Option<Pair>>| {
        for (s, t) in pair.take().into_iter().flatten() {
            b.delete_mark(&s);
            b.delete_mark(&t);
        }
    };

    // The caret moved: link the tag name it is on, if any.
    let (w, p, sync) = (Rc::downgrade(e), pair.clone(), syncing.clone());
    e.buffer.connect_mark_set(move |b, _, mark| {
        let Some(e) = w.upgrade() else { return };
        if sync.get() || mark != &b.get_insert() {
            return;
        }
        let at = b.iter_at_mark(mark).offset();
        let inside = p.borrow().as_ref().is_some_and(|pr| {
            pr.iter().any(|(s, t)| (b.iter_at_mark(s).offset()..=b.iter_at_mark(t).offset()).contains(&at))
        });
        if inside {
            return;
        }
        drop_pair(b.upcast_ref(), &p);
        if !e.source_language_id().is_some_and(|l| LANGUAGES.contains(&l.as_str())) {
            return;
        }
        let (start, end) = b.bounds();
        let text: Vec<char> = b.text(&start, &end, true).chars().collect();
        let Some(ranges) = pair_at(&text, at as usize) else { return };
        let marks = ranges.map(|(s, t)| {
            (b.create_mark(None, &b.iter_at_offset(s as i32), true), b.create_mark(None, &b.iter_at_offset(t as i32), false))
        });
        p.replace(Some(marks));
    });

    // An edit in one name is copied to the other once the keystroke's
    // action ends: editing during it would break GTK's iterators. Before
    // the default handler closes the undo step, so one undo takes both.
    let edited = Rc::new(Cell::new(false));
    let (ed, sync) = (edited.clone(), syncing.clone());
    e.buffer.connect_changed(move |_| {
        if !sync.get() {
            ed.set(true);
        }
    });
    let (p, sync) = (pair, syncing);
    e.buffer.connect_end_user_action(move |b| {
        if !edited.replace(false) {
            return;
        }
        let Some([(a0, a1), (b0, b1)]) = p.borrow().clone() else { return };
        let caret = b.iter_at_mark(&b.get_insert()).offset();
        let range = |s: &gtk::TextMark, t: &gtk::TextMark| (b.iter_at_mark(s), b.iter_at_mark(t));
        let (mut ra, mut rb) = (range(&a0, &a1), range(&b0, &b1));
        if !(ra.0.offset()..=ra.1.offset()).contains(&caret) {
            std::mem::swap(&mut ra, &mut rb);
        }
        let name = ra.0.text(&ra.1).to_string();
        // A space or ">" ends the name: the link is over.
        if !name.chars().all(is_name_char) {
            drop_pair(b.upcast_ref(), &p);
            return;
        }
        if rb.0.text(&rb.1) == name {
            return;
        }
        sync.set(true);
        b.delete(&mut rb.0, &mut rb.1);
        b.insert(&mut rb.0, &name);
        sync.set(false);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(s: &str, at: usize) -> Option<[(usize, usize); 2]> {
        pair_at(&s.chars().collect::<Vec<_>>(), at)
    }

    #[test]
    fn opening_finds_its_closing_tag_past_nested_ones() {
        let s = "<div><div></div><br/></div>";
        assert_eq!(pair(s, 2), Some([(1, 4), (23, 26)]));
        // From the closing tag back to its opening one.
        assert_eq!(pair(s, 24), Some([(23, 26), (1, 4)]));
    }

    #[test]
    fn not_in_a_tag_name_or_self_closing() {
        assert_eq!(pair("<a href='x'>y</a>", 5), None);
        assert_eq!(pair("<br/>", 2), None);
        assert_eq!(pair("a < b", 3), None);
    }
}
