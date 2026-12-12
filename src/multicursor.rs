//! Multiple cursors, VS Code style. The primary cursor is the buffer's own
//! insert/selection pair; the others are mark pairs kept by `FernView`, and
//! while any exist, typing and movement keys go through here.

use crate::view::FernView;
use adw::prelude::*;
use gtk::gdk;

fn buffer(view: &FernView) -> gtk::TextBuffer {
    view.buffer()
}

pub fn active(view: &FernView) -> bool {
    !view.cursors().is_empty()
}

pub fn clear(view: &FernView) {
    let b = buffer(view);
    for (i, s) in view.cursors_mut().drain(..) {
        b.delete_mark(&i);
        b.delete_mark(&s);
    }
    view.queue_draw();
}

fn add(view: &FernView, ins: &gtk::TextIter, sel: &gtk::TextIter) {
    let b = buffer(view);
    let taken = all(view).iter().any(|(i, _, _)| b.iter_at_mark(i).offset() == ins.offset());
    if taken {
        return;
    }
    let pair = (b.create_mark(None, ins, false), b.create_mark(None, sel, false));
    view.cursors_mut().push(pair);
    view.queue_draw();
}

/// Every cursor, primary first: (insert mark, bound mark, is primary).
fn all(view: &FernView) -> Vec<(gtk::TextMark, gtk::TextMark, bool)> {
    let b = buffer(view);
    let mut v = vec![(b.get_insert(), b.selection_bound(), true)];
    v.extend(view.cursors().iter().map(|(i, s)| (i.clone(), s.clone(), false)));
    v
}

fn set(view: &FernView, ins_m: &gtk::TextMark, sel_m: &gtk::TextMark, primary: bool, ins: &gtk::TextIter, sel: &gtk::TextIter) {
    let b = buffer(view);
    if primary {
        b.select_range(ins, sel);
    } else {
        b.move_mark(ins_m, ins);
        b.move_mark(sel_m, sel);
    }
}

/// Merges cursors that ended up in the same place.
fn dedupe(view: &FernView) {
    let b = buffer(view);
    let primary = b.iter_at_mark(&b.get_insert()).offset();
    let mut seen = vec![primary];
    let mut keep = Vec::new();
    for (i, s) in view.cursors_mut().drain(..) {
        let off = b.iter_at_mark(&i).offset();
        if seen.contains(&off) {
            b.delete_mark(&i);
            b.delete_mark(&s);
        } else {
            seen.push(off);
            keep.push((i, s));
        }
    }
    *view.cursors_mut() = keep;
    view.scroll_mark_onscreen(&b.get_insert());
    view.queue_draw();
}

/// Runs `f` on each cursor's (start, end) inside one undo step. `f` returns
/// where the caret should go.
fn edit_all(view: &FernView, f: impl Fn(&gtk::TextBuffer, &mut gtk::TextIter, &mut gtk::TextIter) -> gtk::TextIter) {
    let b = buffer(view);
    b.begin_user_action();
    for (im, sm, primary) in all(view) {
        let mut s = b.iter_at_mark(&im);
        let mut e = b.iter_at_mark(&sm);
        if s > e {
            std::mem::swap(&mut s, &mut e);
        }
        let caret = f(&b, &mut s, &mut e);
        set(view, &im, &sm, primary, &caret, &caret);
    }
    b.end_user_action();
    dedupe(view);
}

/// Inserts `text` at every cursor, replacing selections; with `back`, the
/// caret ends that many characters before the end (inside a bracket pair).
pub fn insert(view: &FernView, text: &str, back: i32) {
    edit_all(view, |b, s, e| {
        if s != e {
            b.delete(s, e);
        }
        b.insert(s, text);
        let mut c = *s;
        c.backward_chars(back);
        c
    });
}

fn line_indent_text(it: &gtk::TextIter) -> String {
    let mut s = *it;
    s.set_line_offset(0);
    let mut e = s;
    while !e.ends_line() && (e.char() == ' ' || e.char() == '\t') {
        e.forward_char();
    }
    s.visible_text(&e).to_string()
}

fn first_nonspace(it: &gtk::TextIter) -> gtk::TextIter {
    let mut s = *it;
    s.set_line_offset(0);
    while !s.ends_line() && s.char().is_whitespace() {
        s.forward_char();
    }
    s
}

fn moved(view: &FernView, it: &gtk::TextIter, sel: &gtk::TextIter, key: gdk::Key, ctrl: bool, shift: bool) -> gtk::TextIter {
    let mut n = *it;
    let (lo, hi) = if it < sel { (*it, *sel) } else { (*sel, *it) };
    match key {
        gdk::Key::Left | gdk::Key::KP_Left => {
            if !shift && it != sel {
                return lo;
            }
            if ctrl {
                n.backward_word_start();
            } else {
                n.backward_cursor_position();
            }
        }
        gdk::Key::Right | gdk::Key::KP_Right => {
            if !shift && it != sel {
                return hi;
            }
            if ctrl {
                n.forward_word_end();
            } else {
                n.forward_cursor_position();
            }
        }
        gdk::Key::Up | gdk::Key::KP_Up | gdk::Key::Down | gdk::Key::KP_Down => {
            let up = matches!(key, gdk::Key::Up | gdk::Key::KP_Up);
            let target = it.line() + if up { -1 } else { 1 };
            let b = view.buffer();
            if target < 0 {
                return b.start_iter();
            }
            if target >= b.line_count() {
                return b.end_iter();
            }
            let col = it.line_offset();
            n = b.iter_at_line(target).unwrap();
            if !n.ends_line() {
                let mut end = n;
                end.forward_to_line_end();
                n.set_line_offset(col.min(end.line_offset()));
            }
        }
        gdk::Key::Home | gdk::Key::KP_Home => {
            let f = first_nonspace(it);
            if *it == f {
                n.set_line_offset(0);
            } else {
                n = f;
            }
        }
        gdk::Key::End | gdk::Key::KP_End
            if !n.ends_line() => {
                n.forward_to_line_end();
            }
        _ => {}
    }
    n
}

/// Handles a key while several cursors exist. Returns true when consumed.
pub fn handle_key(view: &FernView, key: gdk::Key, state: gdk::ModifierType, indent_unit: &str, auto_close: bool) -> bool {
    let ctrl = state.contains(gdk::ModifierType::CONTROL_MASK);
    let shift = state.contains(gdk::ModifierType::SHIFT_MASK);
    let alt = state.contains(gdk::ModifierType::ALT_MASK);
    match key {
        gdk::Key::Escape => {
            clear(view);
            true
        }
        gdk::Key::Left | gdk::Key::Right | gdk::Key::Up | gdk::Key::Down | gdk::Key::Home | gdk::Key::End
        | gdk::Key::KP_Left | gdk::Key::KP_Right | gdk::Key::KP_Up | gdk::Key::KP_Down | gdk::Key::KP_Home
        | gdk::Key::KP_End
            if !alt =>
        {
            let b = buffer(view);
            for (im, sm, primary) in all(view) {
                let i = b.iter_at_mark(&im);
                let s = b.iter_at_mark(&sm);
                let n = moved(view, &i, &s, key, ctrl, shift);
                set(view, &im, &sm, primary, &n, if shift { &s } else { &n });
            }
            dedupe(view);
            true
        }
        gdk::Key::BackSpace => {
            edit_all(view, |b, s, e| {
                if s == e {
                    if ctrl {
                        s.backward_word_start();
                    } else {
                        s.backward_cursor_position();
                    }
                }
                b.delete(s, e);
                *s
            });
            true
        }
        gdk::Key::Delete | gdk::Key::KP_Delete => {
            edit_all(view, |b, s, e| {
                if s == e {
                    if ctrl {
                        e.forward_word_end();
                    } else {
                        e.forward_cursor_position();
                    }
                }
                b.delete(s, e);
                *s
            });
            true
        }
        gdk::Key::Return | gdk::Key::KP_Enter if !ctrl && !alt => {
            edit_all(view, |b, s, e| {
                let indent = line_indent_text(s);
                if s != e {
                    b.delete(s, e);
                }
                b.insert(s, &format!("\n{indent}"));
                *s
            });
            true
        }
        gdk::Key::Tab | gdk::Key::ISO_Left_Tab if !ctrl && !alt && !shift => {
            insert(view, indent_unit, 0);
            true
        }
        _ if ctrl && !alt && (key == gdk::Key::a || key == gdk::Key::A) => {
            clear(view);
            false
        }
        _ if !ctrl && !alt => {
            let Some(c) = key.to_unicode().filter(|c| !c.is_control()) else { return false };
            let close = match c {
                '(' => Some(')'),
                '[' => Some(']'),
                '{' => Some('}'),
                _ => None,
            };
            match close.filter(|_| auto_close) {
                Some(cl) => insert(view, &format!("{c}{cl}"), 1),
                None => insert(view, &c.to_string(), 0),
            }
            true
        }
        _ => false,
    }
}

/// Alt+click: add a cursor there, or remove the one already there.
pub fn toggle_at(view: &FernView, it: &gtk::TextIter) {
    let b = buffer(view);
    let existing = view.cursors().iter().position(|(i, _)| b.iter_at_mark(i).offset() == it.offset());
    if let Some(idx) = existing {
        let (i, s) = view.cursors_mut().remove(idx);
        b.delete_mark(&i);
        b.delete_mark(&s);
        view.queue_draw();
    } else {
        add(view, it, it);
    }
}

/// Shift+Alt+drag: a selection on each line between buffer points `from`
/// and `to`, spanning their columns. The line under the pointer holds the
/// primary cursor.
pub fn box_select(view: &FernView, from: (i32, i32), to: (i32, i32)) {
    clear(view);
    let b = buffer(view);
    let (first, _) = view.line_at_y(from.1.min(to.1));
    let (last, _) = view.line_at_y(from.1.max(to.1));
    let (pointer_line, _) = view.line_at_y(to.1);
    for line in first.line()..=last.line() {
        let Some(start) = b.iter_at_line(line) else { continue };
        let (y, _) = view.line_yrange(&start);
        let (Some(a), Some(z)) = (view.iter_at_location(from.0, y), view.iter_at_location(to.0, y)) else { continue };
        if line == pointer_line.line() {
            b.select_range(&z, &a);
        } else {
            add(view, &z, &a);
        }
    }
    view.queue_draw();
}

/// Shift+Alt+Up/Down: a new cursor on the line above the topmost cursor
/// (or below the bottom one), same column.
pub fn add_vertical(view: &FernView, up: bool) {
    let b = buffer(view);
    let iters: Vec<gtk::TextIter> = all(view).iter().map(|(i, _, _)| b.iter_at_mark(i)).collect();
    let edge = if up { iters.iter().min() } else { iters.iter().max() };
    let Some(edge) = edge else { return };
    let line = edge.line() + if up { -1 } else { 1 };
    if line < 0 || line >= b.line_count() {
        return;
    }
    // Keep the primary cursor's column, like VS Code's remembered column.
    let col = b.iter_at_mark(&b.get_insert()).line_offset();
    let mut it = b.iter_at_line(line).unwrap();
    if !it.ends_line() {
        let mut end = it;
        end.forward_to_line_end();
        it.set_line_offset(col.min(end.line_offset()));
    }
    add(view, &it, &it);
    view.scroll_to_iter(&mut it, 0.0, false, 0.0, 0.0);
}

fn selected(view: &FernView) -> Option<(gtk::TextIter, gtk::TextIter, String)> {
    let b = buffer(view);
    let (s, e) = b.selection_bounds()?;
    let text = s.visible_text(&e).to_string();
    Some((s, e, text))
}

/// Ctrl+D with a selection: the current selection becomes a secondary
/// cursor and the next occurrence becomes the primary one.
pub fn add_next_match(view: &FernView) -> bool {
    let Some((s, e, needle)) = selected(view) else { return false };
    let b = buffer(view);
    let flags = gtk::TextSearchFlags::TEXT_ONLY;
    let taken = |off: i32| {
        all(view).iter().any(|(i, m, _)| b.iter_at_mark(i).offset().min(b.iter_at_mark(m).offset()) == off)
    };
    let mut from = e;
    let mut wrapped = false;
    loop {
        let hit = from.forward_search(&needle, flags, None);
        let (ms, me) = match hit {
            Some(h) => h,
            None if !wrapped => {
                wrapped = true;
                from = b.start_iter();
                continue;
            }
            None => return true,
        };
        if ms == s {
            return true; // Back at the start: every occurrence has a cursor.
        }
        if taken(ms.offset()) {
            from = me;
            continue;
        }
        let (im, sm) = (b.get_insert(), b.selection_bound());
        let (ci, cs) = (b.iter_at_mark(&im), b.iter_at_mark(&sm));
        // Primary first: add() skips a spot a cursor already holds, and the
        // primary still held the old selection.
        b.select_range(&me, &ms);
        add(view, &ci, &cs);
        view.scroll_to_iter(&mut ms.clone(), 0.1, false, 0.0, 0.0);
        view.queue_draw();
        return true;
    }
}

/// Ctrl+Shift+L: a cursor on every occurrence of the selection.
pub fn select_all_matches(view: &FernView) {
    if selected(view).is_none() {
        select_word(view);
    }
    let Some((s, e, needle)) = selected(view) else { return };
    let b = buffer(view);
    let mut from = b.start_iter();
    while let Some((ms, me)) = from.forward_search(&needle, gtk::TextSearchFlags::TEXT_ONLY, None) {
        if ms != s {
            add(view, &me, &ms);
        }
        from = me;
    }
    b.select_range(&e, &s);
}

fn select_word(view: &FernView) {
    let b = buffer(view);
    let mut s = b.iter_at_mark(&b.get_insert());
    if !(s.inside_word() || s.ends_word()) {
        return;
    }
    if !s.starts_word() {
        s.backward_word_start();
    }
    let mut e = s;
    e.forward_word_end();
    b.select_range(&e, &s);
}

/// Ctrl+U: undo the last cursor added (the previous primary comes back).
pub fn undo_last(view: &FernView) {
    let b = buffer(view);
    let Some((i, s)) = view.cursors_mut().pop() else { return };
    let (ii, si) = (b.iter_at_mark(&i), b.iter_at_mark(&s));
    b.select_range(&ii, &si);
    b.delete_mark(&i);
    b.delete_mark(&s);
    view.scroll_mark_onscreen(&b.get_insert());
    view.queue_draw();
}

/// Shift+Alt+I: a cursor at the end of every selected line.
pub fn cursors_at_line_ends(view: &FernView) {
    let Some((s, e, _)) = selected(view) else { return };
    let b = buffer(view);
    let mut lines = Vec::new();
    for l in s.line()..=e.line() {
        if l == e.line() && e.line_offset() == 0 && l > s.line() {
            break;
        }
        let mut it = b.iter_at_line(l).unwrap();
        if !it.ends_line() {
            it.forward_to_line_end();
        }
        lines.push(it);
    }
    let Some(first) = lines.first().copied() else { return };
    b.select_range(&first, &first);
    for it in &lines[1..] {
        add(view, it, it);
    }
}

/// Selected text of each cursor in document order, for copy and cut.
pub fn texts(view: &FernView) -> Vec<String> {
    let b = buffer(view);
    let mut v: Vec<(i32, String)> = all(view)
        .iter()
        .map(|(i, s, _)| {
            let (a, c) = (b.iter_at_mark(i), b.iter_at_mark(s));
            let (lo, hi) = if a < c { (a, c) } else { (c, a) };
            (lo.offset(), lo.visible_text(&hi).to_string())
        })
        .collect();
    v.sort_by_key(|(o, _)| *o);
    v.into_iter().map(|(_, t)| t).collect()
}

pub fn delete_selections(view: &FernView) {
    edit_all(view, |b, s, e| {
        b.delete(s, e);
        *s
    });
}

/// Paste: one line per cursor when the counts match, else everything at each.
pub fn paste(view: &FernView, text: &str) {
    let b = buffer(view);
    let lines: Vec<&str> = text.trim_end_matches('\n').split('\n').collect();
    let mut cursors = all(view);
    cursors.sort_by_key(|(i, _, _)| b.iter_at_mark(i).offset());
    let per_cursor = lines.len() == cursors.len() && lines.len() > 1;
    b.begin_user_action();
    for (n, (im, sm, primary)) in cursors.iter().enumerate() {
        let mut s = b.iter_at_mark(im);
        let mut e = b.iter_at_mark(sm);
        if s > e {
            std::mem::swap(&mut s, &mut e);
        }
        if s != e {
            b.delete(&mut s, &mut e);
        }
        b.insert(&mut s, if per_cursor { lines[n] } else { text });
        set(view, im, sm, *primary, &s, &s);
    }
    b.end_user_action();
    dedupe(view);
}
