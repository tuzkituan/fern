//! Call Hierarchy (Shift+Alt+H), as VS Code's: who calls the symbol, and
//! who calls those, unfolded one level at a time. A button flips it to what
//! the symbol calls.

use crate::lsp::{self, client::Client};
use adw::prelude::*;
use gtk::glib;
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;

type Open = Rc<dyn Fn(&Path, u32, u32)>;

struct Tree {
    client: Rc<Client>,
    list: gtk::ListBox,
    /// Each row in list order, with its depth and call hierarchy item.
    rows: RefCell<Vec<(gtk::ListBoxRow, usize, Value)>>,
    incoming: Cell<bool>,
    open: Open,
}

/// The panel for `item`, a CallHierarchyItem from prepareCallHierarchy.
pub fn view(client: Rc<Client>, item: Value, open: Open) -> gtk::Widget {
    let list = gtk::ListBox::new();
    list.add_css_class("navigation-sidebar");
    let tree = Rc::new(Tree { client, list: list.clone(), rows: RefCell::default(), incoming: Cell::new(true), open });

    let title = gtk::Label::builder().xalign(0.0).hexpand(true).build();
    title.add_css_class("dim-label");
    let flip = gtk::Button::builder().icon_name("object-flip-horizontal-symbolic").build();
    flip.add_css_class("flat");
    let header = gtk::Box::builder().spacing(6).margin_start(12).margin_end(6).margin_top(2).build();
    header.append(&title);
    header.append(&flip);

    let fill = {
        let (tree, title, flip, item) = (tree.clone(), title.clone(), flip.clone(), item.clone());
        move || {
            let incoming = tree.incoming.get();
            let name = item["name"].as_str().unwrap_or_default();
            title.set_label(&format!("{} calls of {name}", if incoming { "Incoming" } else { "Outgoing" }));
            flip.set_tooltip_text(Some(if incoming { "Show Outgoing Calls" } else { "Show Incoming Calls" }));
            for (row, _, _) in tree.rows.take() {
                tree.list.remove(&row);
            }
            let row = add_row(&tree, 0, 0, item.clone());
            toggle(&tree, &row);
        }
    };
    fill();
    let t = tree.clone();
    flip.connect_clicked(move |_| {
        t.incoming.set(!t.incoming.get());
        fill();
    });
    let t = tree.clone();
    list.connect_row_activated(move |_, row| {
        let item = t.rows.borrow().iter().find(|(r, _, _)| r == row).map(|(_, _, i)| i.clone());
        if let Some(item) = item
            && let Some(path) = item["uri"].as_str().and_then(lsp::path_for)
        {
            let r = lsp::parse_range(&item["selectionRange"]);
            (t.open)(&path, r[0], r[1]);
        }
    });

    let scroll = gtk::ScrolledWindow::builder().child(&list).vexpand(true).hscrollbar_policy(gtk::PolicyType::Never).build();
    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    root.append(&header);
    root.append(&scroll);
    root.upcast()
}

/// Puts `item` at list position `at`, `depth` levels in.
fn add_row(tree: &Rc<Tree>, at: usize, depth: usize, item: Value) -> gtk::ListBoxRow {
    let chevron = gtk::Button::builder().icon_name("pan-end-symbolic").build();
    chevron.add_css_class("flat");
    chevron.add_css_class("fern-mini");
    let name = gtk::Label::builder().label(item["name"].as_str().unwrap_or_default()).xalign(0.0).build();
    let detail = item["detail"].as_str().map(str::to_string).or_else(|| {
        let path = item["uri"].as_str().and_then(lsp::path_for)?;
        Some(path.file_name()?.to_string_lossy().into_owned())
    });
    let detail = gtk::Label::builder()
        .label(detail.unwrap_or_default())
        .xalign(0.0)
        .hexpand(true)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build();
    detail.add_css_class("dim-label");
    let bx = gtk::Box::builder().spacing(6).margin_start(depth as i32 * 16).build();
    bx.append(&chevron);
    bx.append(&name);
    bx.append(&detail);
    let row = gtk::ListBoxRow::builder().child(&bx).build();
    tree.list.insert(&row, at as i32);
    tree.rows.borrow_mut().insert(at, (row.clone(), depth, item));
    let (t, r) = (Rc::downgrade(tree), row.clone());
    chevron.connect_clicked(move |_| {
        if let Some(t) = t.upgrade() {
            toggle(&t, &r);
        }
    });
    row
}

/// Unfolds a row (asking the server for its calls) or folds it again.
fn toggle(tree: &Rc<Tree>, row: &gtk::ListBoxRow) {
    let Some(i) = tree.rows.borrow().iter().position(|(r, _, _)| r == row) else { return };
    let (depth, item) = {
        let rows = tree.rows.borrow();
        (rows[i].1, rows[i].2.clone())
    };
    let chevron = row.child().and_then(|b| b.first_child()).and_downcast::<gtk::Button>();
    let open = tree.rows.borrow().get(i + 1).is_some_and(|(_, d, _)| *d > depth);
    if open {
        let mut rows = tree.rows.borrow_mut();
        while rows.get(i + 1).is_some_and(|(_, d, _)| *d > depth) {
            tree.list.remove(&rows.remove(i + 1).0);
        }
        if let Some(c) = chevron {
            c.set_icon_name("pan-end-symbolic");
        }
        return;
    }
    let incoming = tree.incoming.get();
    let method = if incoming { "callHierarchy/incomingCalls" } else { "callHierarchy/outgoingCalls" };
    let (t, row) = (Rc::downgrade(tree), row.clone());
    glib::spawn_future_local(async move {
        let reply = {
            let Some(t) = t.upgrade() else { return };
            t.client.clone()
        }
        .request(method, json!({"item": item}))
        .await;
        let Some(t) = t.upgrade() else { return };
        // The direction flipped or the row went away meanwhile.
        if t.incoming.get() != incoming {
            return;
        }
        let Some(i) = t.rows.borrow().iter().position(|(r, _, _)| *r == row) else { return };
        let calls = match reply {
            Ok(Value::Array(a)) => a,
            _ => Vec::new(),
        };
        let key = if incoming { "from" } else { "to" };
        for (n, call) in calls.iter().enumerate() {
            add_row(&t, i + 1 + n, depth + 1, call[key].clone());
        }
        if let Some(c) = chevron {
            c.set_icon_name("pan-down-symbolic");
            c.set_sensitive(!calls.is_empty());
        }
    });
}
