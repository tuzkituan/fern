//! Expand / Shrink Selection (Shift+Alt+Right / Shift+Alt+Left), as in VS
//! Code: the language server's selection ranges around the caret, from the
//! word out to the whole file; word, line and file without a server.

use crate::editor::Editor;
use crate::lsp;
use gtk::glib;
use gtk::prelude::*;
use serde_json::{json, Value};
use std::cell::RefCell;
use std::rc::Rc;

/// Char offsets, start and end.
type Span = (i32, i32);

#[derive(Default)]
pub struct State {
    /// The ranges around where expanding began, innermost first.
    chain: RefCell<Vec<Span>>,
    /// Selections to return to on shrink.
    stack: RefCell<Vec<Span>>,
    /// The selection the last expand or shrink made: any other means the
    /// user moved on, and the chain starts over.
    last: RefCell<Option<Span>>,
}

/// The smallest range in `chain` that holds `sel` and is larger than it.
pub fn next_range(chain: &[Span], sel: Span) -> Option<Span> {
    chain.iter().copied().find(|&(s, e)| s <= sel.0 && e >= sel.1 && (s, e) != sel)
}

fn selection(e: &Editor) -> Span {
    let (a, b) = e.buffer.selection_bounds().unwrap_or_else(|| {
        let i = e.buffer.iter_at_mark(&e.buffer.get_insert());
        (i, i)
    });
    (a.offset(), b.offset())
}

fn select(e: &Editor, (s, end): Span) {
    let a = e.buffer.iter_at_offset(s);
    let b = e.buffer.iter_at_offset(end);
    e.buffer.select_range(&b, &a);
    e.view.scroll_mark_onscreen(&e.buffer.get_insert());
    e.smart.last.replace(Some((s, end)));
}

/// Word, trimmed line and whole file around the caret, for files no server
/// covers.
fn fallback(e: &Editor) -> Vec<Span> {
    let caret = e.buffer.iter_at_mark(&e.buffer.get_insert());
    let mut out = Vec::new();
    if caret.inside_word() || caret.ends_word() {
        let (mut a, mut b) = (caret, caret);
        if !a.starts_word() {
            a.backward_word_start();
        }
        if !b.ends_word() {
            b.forward_word_end();
        }
        out.push((a.offset(), b.offset()));
    }
    let mut a = caret;
    a.set_line_offset(0);
    while !a.ends_line() && a.char().is_whitespace() {
        a.forward_char();
    }
    let mut b = caret;
    if !b.ends_line() {
        b.forward_to_line_end();
    }
    out.push((a.offset(), b.offset()));
    out.push((0, e.buffer.end_iter().offset()));
    out
}

async fn server_chain(e: &Rc<Editor>) -> Option<Vec<Span>> {
    let (client, uri) = e.lsp_clients().into_iter().find(|(c, _)| c.has_capability("selectionRangeProvider"))?;
    e.flush_changes();
    let utf8 = client.utf8.get();
    let caret = e.buffer.iter_at_mark(&e.buffer.get_insert());
    let params = json!({"textDocument": {"uri": uri}, "positions": [lsp::iter_to_pos(&caret, utf8)]});
    let reply = client.request("textDocument/selectionRange", params).await.ok()?;
    let mut node = reply.get(0)?.clone();
    let mut out = Vec::new();
    let buffer = e.buffer.upcast_ref::<gtk::TextBuffer>();
    let at = |p: &Value| lsp::pos_to_iter(buffer, p["line"].as_u64().unwrap_or(0) as u32, p["character"].as_u64().unwrap_or(0) as u32, utf8).offset();
    loop {
        let r = &node["range"];
        out.push((at(&r["start"]), at(&r["end"])));
        match node.get("parent") {
            Some(p) if p.is_object() => node = p.clone(),
            _ => break,
        }
    }
    out.push((0, e.buffer.end_iter().offset()));
    Some(out)
}

pub fn expand(e: &Rc<Editor>) {
    let sel = selection(e);
    if *e.smart.last.borrow() == Some(sel) && !e.smart.chain.borrow().is_empty() {
        let next = next_range(&e.smart.chain.borrow(), sel);
        if let Some(next) = next {
            e.smart.stack.borrow_mut().push(sel);
            select(e, next);
        }
        return;
    }
    // Starting over from here.
    e.smart.stack.borrow_mut().clear();
    let e = e.clone();
    glib::spawn_future_local(async move {
        let chain = match server_chain(&e).await {
            Some(c) => c,
            None => fallback(&e),
        };
        // The user moved on while the server answered.
        if selection(&e) != sel {
            return;
        }
        let next = next_range(&chain, sel);
        e.smart.chain.replace(chain);
        if let Some(next) = next {
            e.smart.stack.borrow_mut().push(sel);
            select(&e, next);
        }
    });
}

pub fn shrink(e: &Editor) {
    if *e.smart.last.borrow() != Some(selection(e)) {
        return;
    }
    let prev = e.smart.stack.borrow_mut().pop();
    if let Some(prev) = prev {
        select(e, prev);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_smallest_larger_range() {
        let chain = [(4, 7), (2, 10), (0, 20)];
        assert_eq!(next_range(&chain, (5, 5)), Some((4, 7)));
        assert_eq!(next_range(&chain, (4, 7)), Some((2, 10)));
        assert_eq!(next_range(&chain, (3, 8)), Some((2, 10)));
        assert_eq!(next_range(&chain, (0, 20)), None);
    }
}
