//! Language-server views in the editor, VS Code style: breadcrumbs and
//! sticky scroll from the document symbols, inlay hints, signature help,
//! the code action lightbulb and menu, the problems peek, the definition
//! peek and the references list.

use crate::editor::Editor;
use crate::lsp;
use adw::prelude::*;
use gtk::{gdk, glib};
use serde_json::{Value, json};
use sourceview5::prelude::*;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq)]
pub struct Sym {
    pub name: String,
    pub kind: u32,
    /// Whole extent, then the name's range: [line, char, line, char].
    pub range: [u32; 4],
    pub sel: [u32; 4],
    pub children: Vec<Sym>,
}

/// Parses a documentSymbol reply: the tree form, or the flat
/// SymbolInformation form (which becomes a one-level tree).
pub fn parse_symbols(v: &Value) -> Vec<Sym> {
    let Some(list) = v.as_array() else { return Vec::new() };
    list.iter()
        .map(|s| {
            let (range, sel) = if s.get("range").is_some() {
                (lsp::parse_range(&s["range"]), lsp::parse_range(&s["selectionRange"]))
            } else {
                let r = lsp::parse_range(&s["location"]["range"]);
                (r, r)
            };
            Sym {
                name: s["name"].as_str().unwrap_or("").to_string(),
                kind: s["kind"].as_u64().unwrap_or(0) as u32,
                range,
                sel,
                children: parse_symbols(&s["children"]),
            }
        })
        .collect()
}

fn contains(r: &[u32; 4], line: u32, ch: u32) -> bool {
    (line, ch) >= (r[0], r[1]) && (line, ch) <= (r[2], r[3])
}

/// The symbols enclosing a position, outermost first.
pub fn chain_at(syms: &[Sym], line: u32, ch: u32) -> Vec<Sym> {
    let mut out = Vec::new();
    let mut level = syms;
    while let Some(s) = level.iter().find(|s| contains(&s.range, line, ch)) {
        out.push(s.clone());
        level = &s.children;
    }
    out
}

/// Header lines to pin above `top`: the ranges enclosing the first line
/// that the pinned rows themselves do not cover. At most five.
pub fn sticky_headers(ranges: &[(i32, i32)], top: i32) -> Vec<i32> {
    let mut headers: Vec<i32> = Vec::new();
    for _ in 0..6 {
        let line = top + headers.len() as i32;
        let mut next: Vec<i32> = ranges.iter().filter(|(a, b)| *a < line && *b >= line).map(|(a, _)| *a).collect();
        next.sort();
        next.dedup();
        next.truncate(5);
        if next == headers {
            break;
        }
        headers = next;
    }
    headers
}

/// Symbol kind names, indexed by the LSP SymbolKind number.
pub const SYMBOL_KINDS: [&str; 27] = [
    "", "file", "module", "namespace", "package", "class", "method", "property", "field", "constructor", "enum",
    "interface", "function", "variable", "constant", "string", "number", "boolean", "array", "object", "key",
    "null", "enum member", "struct", "event", "operator", "type parameter",
];

/// Per-editor state for these views.
pub struct State {
    pub symbols: RefCell<Vec<Sym>>,
    /// Workspace folder, for the path part of the breadcrumbs.
    pub root_dir: RefCell<Option<PathBuf>>,
    /// Opens a file in the workbench (breadcrumb pickers).
    pub on_open: RefCell<Option<Rc<dyn Fn(&Path)>>>,
    /// Applies a chosen code action (edit and/or command).
    pub on_code_action: RefCell<Option<Rc<dyn Fn(Value)>>>,
    /// Symbols arrived (the Outline refreshes).
    pub on_symbols: RefCell<Option<Rc<dyn Fn()>>>,
    /// The caret settled somewhere new (the Outline follows it).
    pub on_caret: RefCell<Option<Rc<dyn Fn()>>>,
    pub crumbs: gtk::Box,
    crumbs_key: RefCell<String>,
    pub sticky: gtk::Box,
    sticky_lines: RefCell<Vec<i32>>,
    pub sticky_on: Cell<bool>,
    pub inlays_on: Cell<bool>,
    pub lenses_on: Cell<bool>,
    /// Reference counts by symbol, kept between runs so lenses show at once.
    lens_counts: RefCell<std::collections::HashMap<(String, u32), usize>>,
    /// Bumped by each lens run: an older run stops.
    lens_run: Cell<u32>,
    inlay_timer: RefCell<Option<glib::SourceId>>,
    /// Popovers that close when the caret leaves their line.
    popups: RefCell<Vec<(gtk::Popover, i32)>>,
    pub bulb: gtk::Button,
    /// The overlay over the text, which holds the inline peek panel.
    pub text_overlay: RefCell<Option<gtk::Overlay>>,
    peek_panel: RefCell<Option<(gtk::Widget, i32)>>,
    bulb_actions: RefCell<Vec<Value>>,
    caret_timer: RefCell<Option<glib::SourceId>>,
    retries: Cell<u8>,
}

impl State {
    pub fn new() -> State {
        // Hidden until update_crumbs says there is a path to show.
        let crumbs = gtk::Box::builder().orientation(gtk::Orientation::Horizontal).visible(false).build();
        crumbs.add_css_class("fern-crumbs");
        let sticky = gtk::Box::builder().orientation(gtk::Orientation::Vertical).valign(gtk::Align::Start).visible(false).build();
        sticky.add_css_class("fern-sticky");
        let bulb = gtk::Button::builder()
            .label("💡")
            .tooltip_text("Show Code Actions (Ctrl+.)")
            .halign(gtk::Align::Start)
            .valign(gtk::Align::Start)
            .visible(false)
            .build();
        bulb.add_css_class("flat");
        bulb.add_css_class("fern-bulb");
        State {
            symbols: RefCell::default(),
            root_dir: RefCell::default(),
            on_open: RefCell::default(),
            on_code_action: RefCell::default(),
            on_symbols: RefCell::default(),
            on_caret: RefCell::default(),
            crumbs,
            crumbs_key: RefCell::default(),
            sticky,
            sticky_lines: RefCell::default(),
            sticky_on: Cell::new(true),
            inlays_on: Cell::new(true),
            lenses_on: Cell::new(true),
            lens_counts: RefCell::default(),
            lens_run: Cell::new(0),
            inlay_timer: RefCell::default(),
            popups: RefCell::default(),
            bulb,
            text_overlay: RefCell::default(),
            peek_panel: RefCell::default(),
            bulb_actions: RefCell::default(),
            caret_timer: RefCell::default(),
            retries: Cell::new(0),
        }
    }
}

fn window_of(e: &Editor) -> Option<adw::ApplicationWindow> {
    e.root.root().and_downcast::<adw::ApplicationWindow>()
}

fn caret(e: &Editor) -> gtk::TextIter {
    e.buffer.iter_at_mark(&e.buffer.get_insert())
}

/// Wires the caret, scroll and typing signals. Called once per editor.
pub fn install(e: &Rc<Editor>, vadj: &gtk::Adjustment) {
    let w = Rc::downgrade(e);
    e.buffer.connect_mark_set(move |b, _, mark| {
        let Some(e) = w.upgrade() else { return };
        if mark != &b.get_insert() {
            return;
        }
        let line = caret(&e).line();
        if e.intel.peek_panel.borrow().as_ref().is_some_and(|(_, l)| *l != line) {
            close_peek(&e);
        }
        e.intel.popups.borrow_mut().retain(|(p, l)| {
            let keep = *l == line && p.is_visible();
            if !keep {
                p.popdown();
            }
            keep
        });
        if let Some(id) = e.intel.caret_timer.take() {
            id.remove();
        }
        let w = Rc::downgrade(&e);
        let id = glib::timeout_add_local_once(Duration::from_millis(150), move || {
            let Some(e) = w.upgrade() else { return };
            e.intel.caret_timer.take();
            update_crumbs(&e);
            update_bulb(&e);
            update_occurrences(&e);
            let cb = e.intel.on_caret.borrow().clone();
            if let Some(cb) = cb {
                cb();
            }
        });
        e.intel.caret_timer.replace(Some(id));
    });

    let w = Rc::downgrade(e);
    vadj.connect_value_changed(move |_| {
        let Some(e) = w.upgrade() else { return };
        update_sticky(&e);
        place_bulb(&e);
        schedule_inlays(&e);
    });

    // A click on a lens lists the symbol's references.
    let click = gtk::GestureClick::new();
    click.set_propagation_phase(gtk::PropagationPhase::Capture);
    let w = Rc::downgrade(e);
    click.connect_pressed(move |g, _, x, y| {
        let Some(e) = w.upgrade() else { return };
        let (bx, by) = e.view.window_to_buffer_coords(gtk::TextWindowType::Widget, x as i32, y as i32);
        let Some(line) = e.view.lens_at(bx, by) else { return };
        g.set_state(gtk::EventSequenceState::Claimed);
        let syms = e.intel.symbols.borrow().clone();
        let Some(sym) = lens_symbols(&syms).into_iter().find(|s| s.sel[0] as i32 == line) else { return };
        let Some((client, _)) = e.lsp_link() else { return };
        let it = lsp::pos_to_iter(e.buffer.upcast_ref(), sym.sel[0], sym.sel[1], client.utf8.get());
        e.buffer.place_cursor(&it);
        let _ = e.view.activate_action("win.find-references", None);
    });
    e.view.add_controller(click);

    let w = Rc::downgrade(e);
    e.intel.bulb.connect_clicked(move |_| {
        if let Some(e) = w.upgrade() {
            let actions = e.intel.bulb_actions.borrow().clone();
            show_actions(&e, actions);
        }
    });
}

/// Called with each typed insertion: `(` and `,` ask for signature help.
pub fn typed(e: &Rc<Editor>, text: &str) {
    if text.starts_with('(') || text == "," {
        let w = Rc::downgrade(e);
        glib::idle_add_local_once(move || {
            if let Some(e) = w.upgrade() {
                signature_help(&e);
            }
        });
    } else if text == ")" {
        close_popups(e);
    }
}

fn close_peek(e: &Editor) -> bool {
    let Some((w, _)) = e.intel.peek_panel.take() else { return false };
    if let Some(o) = &*e.intel.text_overlay.borrow() {
        o.remove_overlay(&w);
    }
    true
}

pub fn close_popups(e: &Editor) -> bool {
    let peek = close_peek(e);
    let list: Vec<_> = e.intel.popups.borrow_mut().drain(..).collect();
    let any = peek || list.iter().any(|(p, _)| p.is_visible());
    for (p, _) in list {
        p.popdown();
    }
    any
}

/// A popover pointing at `iter`, removed from the view once closed.
fn popover_at(e: &Editor, iter: &gtk::TextIter, above: bool, autohide: bool) -> gtk::Popover {
    let loc = e.view.iter_location(iter);
    let (x, y) = e.view.buffer_to_window_coords(gtk::TextWindowType::Widget, loc.x(), loc.y());
    let pop = gtk::Popover::builder()
        .autohide(autohide)
        .has_arrow(false)
        .position(if above { gtk::PositionType::Top } else { gtk::PositionType::Bottom })
        .pointing_to(&gdk::Rectangle::new(x, y, 1, loc.height().max(1)))
        .build();
    pop.add_css_class("fern-peek");
    pop.set_parent(&e.view);
    pop.connect_closed(|p| {
        let p = p.clone();
        glib::idle_add_local_once(move || p.unparent());
    });
    if !autohide {
        e.intel.popups.borrow_mut().push((pop.clone(), iter.line()));
    }
    pop
}

// ---- document symbols, breadcrumbs, sticky scroll ----

pub fn update_symbols(e: &Rc<Editor>) {
    let Some((client, uri)) = e.lsp_link().filter(|(c, _)| c.has_capability("documentSymbolProvider")) else {
        update_crumbs(e);
        return;
    };
    let w = Rc::downgrade(e);
    glib::spawn_future_local(async move {
        let reply = client.request("textDocument/documentSymbol", json!({"textDocument": {"uri": uri}})).await;
        let Some(e) = w.upgrade() else { return };
        // While a server is still loading it answers empty or with an error;
        // ask again for a while. (An empty file just costs a few requests.)
        let empty = reply.as_ref().is_ok_and(|v| v.as_array().is_none_or(|a| a.is_empty()));
        match reply {
            Ok(v) if !empty || e.intel.retries.get() >= 30 => {
                e.intel.retries.set(0);
                e.intel.symbols.replace(parse_symbols(&v));
                update_crumbs(&e);
                update_semantic(&e);
                update_lenses(&e);
                let cb = e.intel.on_symbols.borrow().clone();
                if let Some(cb) = cb {
                    cb();
                }
            }
            // Servers answer "content modified" while indexing: try again.
            _ if e.intel.retries.get() < 30 => {
                e.intel.retries.set(e.intel.retries.get() + 1);
                let w = Rc::downgrade(&e);
                glib::timeout_add_local_once(Duration::from_millis(2000), move || {
                    if let Some(e) = w.upgrade() {
                        update_symbols(&e);
                    }
                });
            }
            _ => {}
        }
    });
}

fn crumb_button(label: &str) -> gtk::Button {
    let b = gtk::Button::builder().label(label).build();
    b.add_css_class("flat");
    b.add_css_class("fern-crumb");
    b
}

pub fn update_crumbs(e: &Rc<Editor>) {
    let path = e.path.borrow().clone();
    let root = e.intel.root_dir.borrow().clone();
    // Path segments: (label, the folder or file it stands for).
    let mut parts: Vec<(String, PathBuf)> = Vec::new();
    match &path {
        Some(p) => {
            let rel = root.as_ref().and_then(|r| p.strip_prefix(r).ok().map(|rel| (r.clone(), rel.to_path_buf())));
            match rel {
                Some((r, rel)) => {
                    let mut acc = r;
                    for c in rel.components() {
                        acc = acc.join(c);
                        parts.push((c.as_os_str().to_string_lossy().into_owned(), acc.clone()));
                    }
                }
                None => parts.push((e.title(), p.clone())),
            }
        }
        None => parts.push((e.title(), PathBuf::new())),
    }
    let it = caret(e);
    let syms = e.intel.symbols.borrow().clone();
    let chain = chain_at(&syms, it.line() as u32, it.line_offset() as u32);
    let key = format!(
        "{}|{}",
        parts.iter().map(|p| p.0.as_str()).collect::<Vec<_>>().join("/"),
        chain.iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join(".")
    );
    if *e.intel.crumbs_key.borrow() == key {
        return;
    }
    e.intel.crumbs_key.replace(key);
    let bar = &e.intel.crumbs;
    // The file's name alone is in the title already.
    bar.set_visible(parts.len() > 1 || !chain.is_empty());
    while let Some(c) = bar.first_child() {
        bar.remove(&c);
    }
    let sep = || {
        let l = gtk::Label::new(Some("›"));
        l.add_css_class("fern-crumb-sep");
        l
    };
    let n = parts.len();
    for (i, (label, target)) in parts.into_iter().enumerate() {
        if i > 0 {
            bar.append(&sep());
        }
        let b = crumb_button(&label);
        let w = Rc::downgrade(e);
        let is_file = i + 1 == n;
        b.connect_clicked(move |_| {
            let Some(e) = w.upgrade() else { return };
            if is_file {
                let top = e.intel.symbols.borrow().clone();
                pick_symbol(&e, top);
            } else {
                pick_in_dir(&e, target.clone());
            }
        });
        bar.append(&b);
    }
    for (i, s) in chain.iter().enumerate() {
        bar.append(&sep());
        let b = crumb_button(&s.name);
        b.set_tooltip_text(Some(SYMBOL_KINDS.get(s.kind as usize).unwrap_or(&"")));
        let siblings = if i == 0 { syms.clone() } else { chain[i - 1].children.clone() };
        let w = Rc::downgrade(e);
        b.connect_clicked(move |_| {
            if let Some(e) = w.upgrade() {
                pick_symbol(&e, siblings.clone());
            }
        });
        bar.append(&b);
    }
}

fn pick_in_dir(e: &Rc<Editor>, dir: PathBuf) {
    let Some(win) = window_of(e) else { return };
    let mut entries: Vec<(bool, String, PathBuf)> = std::fs::read_dir(&dir)
        .map(|rd| {
            rd.flatten()
                .map(|d| {
                    let p = d.path();
                    (!p.is_dir(), d.file_name().to_string_lossy().into_owned(), p)
                })
                .filter(|(_, n, _)| n != ".git")
                .collect()
        })
        .unwrap_or_default();
    entries.sort();
    let items = entries.iter().map(|(file, n, _)| (if *file { n.clone() } else { format!("{n}/") }, String::new())).collect();
    let w = Rc::downgrade(e);
    crate::palette::pick(&win, &dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), items, move |i| {
        let Some(e) = w.upgrade() else { return };
        let (file, _, p) = &entries[i];
        if *file {
            let open = e.intel.on_open.borrow().clone();
            if let Some(open) = open {
                open(p);
            }
        } else {
            let (e, p) = (e.clone(), p.clone());
            // Let the closing dialog go first.
            glib::idle_add_local_once(move || pick_in_dir(&e, p));
        }
    });
}

fn pick_symbol(e: &Rc<Editor>, syms: Vec<Sym>) {
    let Some(win) = window_of(e) else { return };
    if syms.is_empty() {
        return;
    }
    let items = syms.iter().map(|s| (s.name.clone(), SYMBOL_KINDS.get(s.kind as usize).unwrap_or(&"").to_string())).collect();
    let w = Rc::downgrade(e);
    crate::palette::pick(&win, "Go to symbol", items, move |i| {
        if let Some(e) = w.upgrade() {
            let r = syms[i].sel;
            let utf8 = e.lsp_link().is_some_and(|(c, _)| c.utf8.get());
            let it = lsp::pos_to_iter(e.buffer.upcast_ref(), r[0], r[1], utf8);
            e.goto(it.line(), it.line_offset());
        }
    });
}

fn is_comment_line(text: &str) -> bool {
    let t = text.trim_start();
    t.starts_with("//") || t.starts_with('#') || t.starts_with("/*") || t.starts_with('*') || t.starts_with("--")
}

fn line_text(b: &sourceview5::Buffer, line: i32) -> String {
    let Some(s) = b.iter_at_line(line) else { return String::new() };
    let mut end = s;
    if !end.ends_line() {
        end.forward_to_line_end();
    }
    b.text(&s, &end, false).to_string()
}

pub fn update_sticky(e: &Rc<Editor>) {
    if !e.intel.sticky_on.get() {
        e.intel.sticky.set_visible(false);
        return;
    }
    let rect = e.view.visible_rect();
    let (first, _) = e.view.line_at_y(rect.y());
    let top = first.line();
    // Only ranges that can cover the top few lines: reading every header's
    // text on each scroll step made large files lag.
    let ranges: Vec<(i32, i32)> = e
        .folding
        .ranges()
        .into_iter()
        .filter(|(a, b)| *a < top + 6 && *b >= top && !is_comment_line(&line_text(&e.buffer, *a)))
        .collect();
    let headers = sticky_headers(&ranges, top);
    if *e.intel.sticky_lines.borrow() == headers {
        return;
    }
    e.intel.sticky_lines.replace(headers.clone());
    let bx = &e.intel.sticky;
    while let Some(c) = bx.first_child() {
        bx.remove(&c);
    }
    bx.set_visible(!headers.is_empty());
    let gutter = sourceview5::prelude::ViewExt::gutter(e.view.upcast_ref::<sourceview5::View>(), gtk::TextWindowType::Left);
    let margin = gutter.width() + e.view.left_margin();
    for line in headers {
        let buf = sourceview5::Buffer::new(None);
        buf.set_language(e.buffer.language().as_ref());
        buf.set_style_scheme(e.buffer.style_scheme().as_ref());
        buf.set_highlight_matching_brackets(false);
        buf.set_text(line_text(&e.buffer, line).trim_end());
        let v = sourceview5::View::builder()
            .buffer(&buf)
            .editable(false)
            .cursor_visible(false)
            .monospace(true)
            .can_focus(false)
            .left_margin(margin)
            .build();
        v.add_css_class("fern-editor");
        v.set_cursor_from_name(Some("pointer"));
        // A fresh text view measures 0 high until laid out; use the line's height.
        if let Some(it) = e.buffer.iter_at_line(line) {
            v.set_height_request(e.view.line_yrange(&it).1);
        }
        let click = gtk::GestureClick::new();
        let w = Rc::downgrade(e);
        click.connect_released(move |_, _, _, _| {
            if let Some(e) = w.upgrade() {
                let col = line_text(&e.buffer, line).chars().take_while(|c| c.is_whitespace()).count() as i32;
                e.goto(line, col);
            }
        });
        v.add_controller(click);
        bx.append(&v);
    }
}

// ---- code lens ----

/// Functions, methods and types, at any depth: the symbols that get a lens.
fn lens_symbols(syms: &[Sym]) -> Vec<Sym> {
    let mut out = Vec::new();
    for s in syms {
        if matches!(s.kind, 5 | 6 | 9 | 10 | 11 | 12 | 23) {
            out.push(s.clone());
        }
        out.extend(lens_symbols(&s.children));
    }
    out
}

fn lens_text(n: usize) -> String {
    if n == 1 { "1 reference".into() } else { format!("{n} references") }
}

/// Counts each symbol's references and shows them above it, as VS Code's
/// reference CodeLens. Counts from the last run show until new ones arrive.
pub fn update_lenses(e: &Rc<Editor>) {
    if !e.intel.lenses_on.get() {
        return;
    }
    let Some((client, uri)) = e.lsp_link().filter(|(c, _)| c.has_capability("referencesProvider")) else { return };
    let syms: Vec<Sym> = lens_symbols(&e.intel.symbols.borrow()).into_iter().take(200).collect();
    let key = |s: &Sym| (s.name.clone(), s.kind);
    let shown = move |e: &Editor, syms: &[Sym]| {
        let counts = e.intel.lens_counts.borrow();
        let mut lenses: Vec<(i32, String)> = syms.iter().filter_map(|s| Some((s.sel[0] as i32, lens_text(*counts.get(&key(s))?)))).collect();
        // One lens a line: the outer symbol's.
        lenses.dedup_by_key(|(line, _)| *line);
        e.view.set_lenses(lenses);
    };
    shown(e, &syms);
    e.flush_changes();
    let Some(version) = e.synced_version() else { return };
    let run = e.intel.lens_run.get() + 1;
    e.intel.lens_run.set(run);
    let w = Rc::downgrade(e);
    glib::spawn_future_local(async move {
        for (i, s) in syms.iter().enumerate() {
            let params = json!({
                "textDocument": {"uri": uri},
                "position": {"line": s.sel[0], "character": s.sel[1]},
                "context": {"includeDeclaration": false},
            });
            let reply = client.request("textDocument/references", params).await;
            let Some(e) = w.upgrade() else { return };
            if e.intel.lens_run.get() != run || e.synced_version() != Some(version) {
                return;
            }
            if let Ok(v) = reply {
                e.intel.lens_counts.borrow_mut().insert(key(s), v.as_array().map_or(0, Vec::len));
            }
            if i % 10 == 9 || i + 1 == syms.len() {
                shown(&e, &syms);
            }
        }
    });
}

// ---- semantic coloring ----

/// The token types Fern colors, each with the style scheme style it takes
/// its color from.
pub const SEMANTIC_TYPES: [&str; 12] =
    ["namespace", "type", "class", "enum", "interface", "struct", "typeParameter", "enumMember", "function", "method", "macro", "decorator"];

fn semantic_style(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "namespace" | "type" | "class" | "enum" | "interface" | "struct" | "typeParameter" => "def:type",
        "enumMember" => "def:constant",
        "function" | "method" => "def:function",
        "macro" | "decorator" => "def:preprocessor",
        _ => return None,
    })
}

/// Colors names by what the language server says they are (a type, a
/// function), where the syntax highlighter cannot tell.
pub fn update_semantic(e: &Rc<Editor>) {
    let Some((client, uri)) = e.lsp_link().filter(|(c, _)| c.has_capability("semanticTokensProvider")) else { return };
    let legend: Vec<String> = client.capabilities.borrow()["semanticTokensProvider"]["legend"]["tokenTypes"]
        .as_array()
        .map(|a| a.iter().map(|t| t.as_str().unwrap_or_default().to_string()).collect())
        .unwrap_or_default();
    e.flush_changes();
    let Some(version) = e.synced_version() else { return };
    let w = Rc::downgrade(e);
    glib::spawn_future_local(async move {
        let reply = client.request("textDocument/semanticTokens/full", json!({"textDocument": {"uri": uri}})).await;
        let Some(e) = w.upgrade() else { return };
        let Ok(v) = reply else { return };
        let Some(data) = v["data"].as_array() else { return };
        // Edits since the request moved the text under the positions.
        if e.synced_version() != Some(version) {
            return;
        }
        let scheme = e.buffer.style_scheme();
        let table = e.buffer.tag_table();
        let top = table.size() - 1;
        let tags: Vec<Option<gtk::TextTag>> = legend
            .iter()
            .map(|kind| {
                let name = format!("fern-sem-{kind}");
                let color = semantic_style(kind).and_then(|s| scheme.as_ref()?.style(s)).and_then(|st| st.foreground());
                let tag = table.lookup(&name);
                let Some(color) = color else {
                    if let Some(t) = &tag {
                        table.remove(t);
                    }
                    return None;
                };
                let tag = tag.unwrap_or_else(|| {
                    let t = gtk::TextTag::builder().name(name.as_str()).build();
                    table.add(&t);
                    t
                });
                tag.set_foreground(Some(&color));
                // Above the syntax highlighting, which made its tags later.
                tag.set_priority(top);
                Some(tag)
            })
            .collect();
        let (start, end) = e.buffer.bounds();
        for t in tags.iter().flatten() {
            e.buffer.remove_tag(t, &start, &end);
        }
        let utf8 = client.utf8.get();
        let (mut line, mut col) = (0u64, 0u64);
        for t in data.as_chunks::<5>().0 {
            let n = |i: usize| t[i].as_u64().unwrap_or(0);
            if n(0) > 0 {
                line += n(0);
                col = n(1);
            } else {
                col += n(1);
            }
            let Some(Some(tag)) = tags.get(n(3) as usize) else { continue };
            let a = lsp::pos_to_iter(e.buffer.upcast_ref(), line as u32, col as u32, utf8);
            let b = lsp::pos_to_iter(e.buffer.upcast_ref(), line as u32, (col + n(2)) as u32, utf8);
            e.buffer.apply_tag(tag, &a, &b);
        }
    });
}

// ---- occurrences ----

/// Marks the other uses of the symbol under the caret, as VS Code: the
/// language server's document highlights, else the same whole word.
fn update_occurrences(e: &Rc<Editor>) {
    let table = e.buffer.tag_table();
    let tag = table.lookup("fern-occurrence").unwrap_or_else(|| {
        let t = gtk::TextTag::builder().name("fern-occurrence").background_rgba(&gdk::RGBA::new(0.5, 0.5, 0.5, 0.25)).build();
        table.add(&t);
        t
    });
    let (start, end) = e.buffer.bounds();
    e.buffer.remove_tag(&tag, &start, &end);
    if e.buffer.has_selection() {
        return;
    }
    let at = caret(e);
    let Some((word_start, word_end)) = word_at(&at) else { return };
    let offset = at.offset();
    let Some((client, uri)) = e.lsp_link().filter(|(c, _)| c.has_capability("documentHighlightProvider")) else {
        let word = word_start.text(&word_end).to_string();
        for (a, b) in word_matches(e.buffer.upcast_ref(), &word) {
            e.buffer.apply_tag(&tag, &a, &b);
        }
        return;
    };
    let utf8 = client.utf8.get();
    let pos = lsp::iter_to_pos(&at, utf8);
    e.flush_changes();
    let w = Rc::downgrade(e);
    glib::spawn_future_local(async move {
        let reply = client.request("textDocument/documentHighlight", json!({"textDocument": {"uri": uri}, "position": pos})).await;
        let Some(e) = w.upgrade() else { return };
        let Ok(Value::Array(list)) = reply else { return };
        if caret(&e).offset() != offset || e.buffer.has_selection() {
            return;
        }
        for h in &list {
            let (a, b) = lsp::providers::range_iters(e.buffer.upcast_ref(), lsp::parse_range(&h["range"]), utf8);
            e.buffer.apply_tag(&tag, &a, &b);
        }
    });
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The identifier the caret touches, if any.
fn word_at(at: &gtk::TextIter) -> Option<(gtk::TextIter, gtk::TextIter)> {
    let (mut start, mut end) = (*at, *at);
    while start.backward_char() {
        if !is_word_char(start.char()) {
            start.forward_char();
            break;
        }
    }
    while is_word_char(end.char()) && end.forward_char() {}
    (start != end).then_some((start, end))
}

/// Whole-word matches of `word`, at most a few hundred.
fn word_matches(buffer: &gtk::TextBuffer, word: &str) -> Vec<(gtk::TextIter, gtk::TextIter)> {
    let mut out = Vec::new();
    let mut from = buffer.start_iter();
    while let Some((a, b)) = from.forward_search(word, gtk::TextSearchFlags::TEXT_ONLY, None) {
        let mut before = a;
        let left_ok = !before.backward_char() || !is_word_char(before.char());
        if left_ok && !is_word_char(b.char()) {
            out.push((a, b));
            if out.len() >= 500 {
                break;
            }
        }
        from = b;
    }
    out
}

// ---- inlay hints ----

pub fn schedule_inlays(e: &Rc<Editor>) {
    if let Some(id) = e.intel.inlay_timer.take() {
        id.remove();
    }
    let w = Rc::downgrade(e);
    let id = glib::timeout_add_local_once(Duration::from_millis(300), move || {
        if let Some(e) = w.upgrade() {
            e.intel.inlay_timer.take();
            refresh_inlays(&e);
        }
    });
    e.intel.inlay_timer.replace(Some(id));
}

pub fn clear_inlays(e: &Editor) {
    e.view.set_line_ends(crate::view::EndSource::Inlay, Vec::new());
}

fn refresh_inlays(e: &Rc<Editor>) {
    if !e.intel.inlays_on.get() {
        clear_inlays(e);
        return;
    }
    let Some((client, uri)) = e.lsp_link().filter(|(c, _)| c.has_capability("inlayHintProvider")) else { return };
    let rect = e.view.visible_rect();
    let (mut s, _) = e.view.line_at_y(rect.y());
    let (mut end, _) = e.view.line_at_y(rect.y() + rect.height());
    s.backward_lines(30);
    end.forward_lines(30);
    let utf8 = client.utf8.get();
    let range = json!({"start": lsp::iter_to_pos(&s, utf8), "end": lsp::iter_to_pos(&end, utf8)});
    e.flush_changes();
    let w = Rc::downgrade(e);
    glib::spawn_future_local(async move {
        let reply = client.request("textDocument/inlayHint", json!({"textDocument": {"uri": uri}, "range": range})).await;
        let Some(e) = w.upgrade() else { return };
        let Ok(Value::Array(hints)) = reply else { return };
        // GtkSourceView shows annotations at the end of the line, so each
        // type hint is written with the name it belongs to: "rate: u64".
        let mut per_line: std::collections::BTreeMap<i32, Vec<String>> = Default::default();
        for h in &hints {
            if h["kind"].as_u64() == Some(2) {
                continue; // Parameter names make no sense away from their argument.
            }
            let label = match &h["label"] {
                Value::String(s) => s.clone(),
                Value::Array(parts) => parts.iter().filter_map(|p| p["value"].as_str()).collect(),
                _ => continue,
            };
            let pos = &h["position"];
            let it = lsp::pos_to_iter(
                e.buffer.upcast_ref(),
                pos["line"].as_u64().unwrap_or(0) as u32,
                pos["character"].as_u64().unwrap_or(0) as u32,
                utf8,
            );
            let mut word_start = it;
            if !word_start.starts_word() {
                word_start.backward_word_start();
            }
            let word = word_start.text(&it).to_string();
            let label = label.trim().to_string();
            let text = if label.starts_with(':') && !word.trim().is_empty() { format!("{}{label}", word.trim()) } else { label };
            per_line.entry(it.line()).or_default().push(text);
        }
        let ends = per_line.into_iter().map(|(line, texts)| (line, texts.join("  "), crate::view::EndTone::Dim)).collect();
        e.view.set_line_ends(crate::view::EndSource::Inlay, ends);
    });
}

// ---- signature help ----

fn signature_markup(v: &Value) -> Option<String> {
    let sigs = v["signatures"].as_array()?;
    let sig = sigs.get(v["activeSignature"].as_u64().unwrap_or(0) as usize).or(sigs.first())?;
    let label = sig["label"].as_str()?;
    let active = sig["activeParameter"].as_u64().or(v["activeParameter"].as_u64()).unwrap_or(0) as usize;
    let chars: Vec<char> = label.chars().collect();
    let span = sig["parameters"].as_array().and_then(|ps| ps.get(active)).and_then(|p| match &p["label"] {
        Value::Array(o) => Some((o.first()?.as_u64()? as usize, o.get(1)?.as_u64()? as usize)),
        Value::String(s) => label.find(s.as_str()).map(|b| {
            let start = label[..b].chars().count();
            (start, start + s.chars().count())
        }),
        _ => None,
    });
    let esc = |s: &str| glib::markup_escape_text(s).to_string();
    let mut out = String::from("<tt>");
    match span {
        Some((a, b)) if a <= b && b <= chars.len() => {
            out.push_str(&esc(&chars[..a].iter().collect::<String>()));
            out.push_str(&format!("<b><u>{}</u></b>", esc(&chars[a..b].iter().collect::<String>())));
            out.push_str(&esc(&chars[b..].iter().collect::<String>()));
        }
        _ => out.push_str(&esc(label)),
    }
    out.push_str("</tt>");
    let doc = match &sig["documentation"] {
        Value::String(s) => s.clone(),
        d => d["value"].as_str().unwrap_or("").to_string(),
    };
    let first = doc.split("\n\n").next().unwrap_or("").trim();
    if !first.is_empty() {
        out.push_str(&format!("\n<small>{}</small>", esc(first)));
    }
    Some(out)
}

pub fn signature_help(e: &Rc<Editor>) {
    let Some((client, uri)) = e.lsp_link().filter(|(c, _)| c.has_capability("signatureHelpProvider")) else { return };
    e.flush_changes();
    let pos = lsp::iter_to_pos(&caret(e), client.utf8.get());
    let w = Rc::downgrade(e);
    glib::spawn_future_local(async move {
        let reply = client.request("textDocument/signatureHelp", json!({"textDocument": {"uri": uri}, "position": pos})).await;
        let Some(e) = w.upgrade() else { return };
        close_popups(&e);
        let Some(markup) = reply.ok().as_ref().and_then(signature_markup) else { return };
        let label = gtk::Label::builder().use_markup(true).label(&markup).wrap(true).max_width_chars(80).xalign(0.0).build();
        let pop = popover_at(&e, &caret(&e), true, false);
        pop.set_child(Some(&label));
        pop.popup();
    });
}

// ---- code actions ----

fn caret_diagnostics(e: &Editor) -> Vec<Value> {
    caret_diagnostics_of(e, None)
}

/// The caret line's diagnostics, from one server if given.
fn caret_diagnostics_of(e: &Editor, server: Option<&str>) -> Vec<Value> {
    let line = caret(e).line() as u32;
    e.diagnostics()
        .into_iter()
        .filter(|d| d.range[0] <= line && line <= d.range[2] && server.is_none_or(|s| d.server == s))
        .map(|d| d.raw)
        .collect()
}

/// Requests the code actions at the caret.
/// Requests the code actions at the caret from every server of the file
/// (ESLint's fixes beside TypeScript's); each is tagged with its server.
async fn code_actions(e: &Rc<Editor>) -> Vec<Value> {
    e.flush_changes();
    let (s, end) = e.buffer.selection_bounds().unwrap_or_else(|| (caret(e), caret(e)));
    let mut list = Vec::new();
    for (client, uri) in e.lsp_clients() {
        if !client.has_capability("codeActionProvider") {
            continue;
        }
        let utf8 = client.utf8.get();
        let params = json!({
            "textDocument": {"uri": uri},
            "range": {"start": lsp::iter_to_pos(&s, utf8), "end": lsp::iter_to_pos(&end, utf8)},
            "context": {"diagnostics": caret_diagnostics_of(e, Some(&client.name)), "triggerKind": 1},
        });
        if let Ok(Value::Array(a)) = client.request("textDocument/codeAction", params).await {
            list.extend(a.into_iter().map(|mut a| {
                a["fernServer"] = Value::String(client.name.clone());
                a
            }));
        }
    }
    // Preferred and quick fixes first, as VS Code orders them.
    list.sort_by_key(|a| {
        let preferred = a["isPreferred"].as_bool() == Some(true);
        let quickfix = a["kind"].as_str().is_some_and(|k| k.starts_with("quickfix"));
        (!preferred, !quickfix)
    });
    list
}

/// Ctrl+.: the code action menu at the caret.
pub fn quick_fix(e: &Rc<Editor>) {
    let w = Rc::downgrade(e);
    glib::spawn_future_local(async move {
        let Some(e) = w.upgrade() else { return };
        let actions = code_actions(&e).await;
        show_actions(&e, actions);
    });
}

fn show_actions(e: &Rc<Editor>, actions: Vec<Value>) {
    let pop = popover_at(e, &caret(e), false, true);
    if actions.is_empty() {
        let l = gtk::Label::new(Some("No code actions available"));
        l.add_css_class("dim-label");
        pop.set_child(Some(&l));
        pop.popup();
        glib::timeout_add_local_once(Duration::from_millis(1500), move || pop.popdown());
        return;
    }
    let list = gtk::ListBox::new();
    list.add_css_class("navigation-sidebar");
    for a in &actions {
        let title = a["title"].as_str().unwrap_or("");
        let l = gtk::Label::builder().label(title).xalign(0.0).build();
        if a["isPreferred"].as_bool() == Some(true) {
            l.add_css_class("heading");
        }
        list.append(&l);
    }
    let scroll = gtk::ScrolledWindow::builder()
        .child(&list)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .max_content_height(320)
        .build();
    pop.set_child(Some(&scroll));
    let w = Rc::downgrade(e);
    let p = pop.clone();
    list.connect_row_activated(move |_, row| {
        p.popdown();
        let Some(e) = w.upgrade() else { return };
        let action = actions[row.index() as usize].clone();
        let cb = e.intel.on_code_action.borrow().clone();
        if let Some(cb) = cb {
            cb(action);
        }
    });
    pop.popup();
    list.select_row(list.row_at_index(0).as_ref());
    if let Some(r) = list.row_at_index(0) {
        r.grab_focus();
    }
}

/// Shows the lightbulb when the caret line has fixes on offer.
fn update_bulb(e: &Rc<Editor>) {
    e.intel.bulb.set_visible(false);
    if caret_diagnostics(e).is_empty() {
        return;
    }
    let line = caret(e).line();
    let w = Rc::downgrade(e);
    glib::spawn_future_local(async move {
        let Some(e) = w.upgrade() else { return };
        let actions = code_actions(&e).await;
        if caret(&e).line() != line || actions.is_empty() {
            return;
        }
        e.intel.bulb_actions.replace(actions);
        e.intel.bulb.set_visible(true);
        place_bulb(&e);
    });
}

fn place_bulb(e: &Editor) {
    // Moving it relayouts the editor overlay: skip that while it is hidden.
    if !e.intel.bulb.is_visible() {
        return;
    }
    let (y, h) = e.view.line_yrange(&caret(e));
    let (_, wy) = e.view.buffer_to_window_coords(gtk::TextWindowType::Widget, 0, y);
    let gutter = sourceview5::prelude::ViewExt::gutter(e.view.upcast_ref::<sourceview5::View>(), gtk::TextWindowType::Left);
    e.intel.bulb.set_margin_top((wy + h / 2 - 12).max(0));
    e.intel.bulb.set_margin_start((gutter.width() - 22).max(0));
}

// ---- problems peek ----

/// F8 / Shift+F8: the problem under its line, with "n of m" and arrows.
pub fn show_problem(e: &Rc<Editor>, d: &lsp::Diag, index: usize, total: usize) {
    close_popups(e);
    let it = lsp::pos_to_iter(e.buffer.upcast_ref(), d.range[0], d.range[1], d.utf8);
    let pop = popover_at(e, &it, false, false);
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    let (icon, class) = match d.severity {
        1 => ("dialog-error-symbolic", "error"),
        2 => ("dialog-warning-symbolic", "warning"),
        _ => ("dialog-information-symbolic", "accent"),
    };
    let img = gtk::Image::from_icon_name(icon);
    img.add_css_class(class);
    img.set_valign(gtk::Align::Start);
    row.append(&img);
    let text = gtk::Box::new(gtk::Orientation::Vertical, 4);
    let msg = gtk::Label::builder().label(&d.message).wrap(true).max_width_chars(90).xalign(0.0).selectable(true).build();
    msg.set_can_focus(false);
    text.append(&msg);
    let source = d.raw["source"].as_str().unwrap_or("");
    let code = match &d.raw["code"] {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    };
    let meta = [source, code.as_str()].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" ");
    if !meta.is_empty() {
        let l = gtk::Label::builder().label(&meta).xalign(0.0).build();
        l.add_css_class("dim-label");
        l.add_css_class("caption");
        text.append(&l);
    }
    text.set_hexpand(true);
    row.append(&text);
    let count = gtk::Label::new(Some(&format!("{} of {}", index + 1, total)));
    count.add_css_class("dim-label");
    count.set_valign(gtk::Align::Start);
    row.append(&count);
    for (icon, action, tip) in [
        ("go-up-symbolic", "win.prev-problem", "Previous Problem (Shift+F8)"),
        ("go-down-symbolic", "win.next-problem", "Next Problem (F8)"),
    ] {
        let b = gtk::Button::builder().icon_name(icon).action_name(action).tooltip_text(tip).valign(gtk::Align::Start).build();
        b.add_css_class("flat");
        b.set_can_focus(false);
        row.append(&b);
    }
    let close = gtk::Button::builder().icon_name("window-close-symbolic").valign(gtk::Align::Start).build();
    close.add_css_class("flat");
    close.set_can_focus(false);
    let p = pop.clone();
    close.connect_clicked(move |_| p.popdown());
    row.append(&close);
    pop.add_css_class(class);
    pop.set_child(Some(&row));
    pop.popup();
}

// ---- definition peek ----

/// Shows `panel` inline under the caret line (above it when there is
/// little room below), like VS Code's peek views. It closes when the caret
/// leaves the line, on Escape, or when another panel opens.
pub fn show_inline(e: &Rc<Editor>, panel: &gtk::Box, max_height: i32) {
    close_popups(e);
    let Some(overlay) = e.intel.text_overlay.borrow().clone() else { return };
    let loc = e.view.iter_location(&caret(e));
    let (_, y) = e.view.buffer_to_window_coords(gtk::TextWindowType::Widget, 0, loc.y());
    let below = e.view.height() - (y + loc.height());
    let height = max_height.min(below.max(y) - 8).max(80);
    let gutter = sourceview5::prelude::ViewExt::gutter(e.view.upcast_ref::<sourceview5::View>(), gtk::TextWindowType::Left);
    panel.set_valign(gtk::Align::Start);
    panel.set_size_request(-1, -1);
    panel.set_height_request(height);
    panel.set_margin_start(gutter.width());
    panel.set_margin_end(16);
    panel.set_margin_top(if below >= height + 8 { y + loc.height() + 2 } else { (y - height - 2).max(0) });
    overlay.add_overlay(panel);
    e.intel.peek_panel.replace(Some((panel.clone().upcast(), caret(e).line())));
}

pub fn close_inline(e: &Editor) {
    close_peek(e);
}

/// Alt+F12: the definition in a small read-only editor shown inline under
/// the caret line, like VS Code's peek. Enter opens the file, Escape closes.
pub fn peek(e: &Rc<Editor>, path: &Path, text: &str, line: i32, col: i32, open: Rc<dyn Fn()>) {
    if e.intel.text_overlay.borrow().is_none() {
        return;
    }
    let buf = sourceview5::Buffer::new(None);
    let lm = sourceview5::LanguageManager::default();
    buf.set_language(lm.guess_language(Some(path), None::<&str>).as_ref());
    buf.set_style_scheme(e.buffer.style_scheme().as_ref());
    buf.set_text(text);
    let view = sourceview5::View::builder()
        .buffer(&buf)
        .editable(false)
        .monospace(true)
        .show_line_numbers(true)
        .highlight_current_line(true)
        .build();
    view.add_css_class("fern-editor");
    let scroll = gtk::ScrolledWindow::builder().child(&view).vexpand(true).build();

    let header = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    header.add_css_class("fern-peek-header");
    let title = gtk::Label::builder()
        .label(format!("{}:{}", path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default(), line + 1))
        .xalign(0.0)
        .tooltip_text(path.to_string_lossy().as_ref())
        .build();
    title.add_css_class("heading");
    header.append(&title);
    let dir = gtk::Label::builder()
        .label({
            let root = e.intel.root_dir.borrow().clone();
            path.parent()
                .map(|d| root.as_ref().and_then(|r| d.strip_prefix(r).ok()).unwrap_or(d).display().to_string())
                .unwrap_or_default()
        })
        .xalign(0.0)
        .hexpand(true)
        .ellipsize(gtk::pango::EllipsizeMode::Start)
        .build();
    dir.add_css_class("dim-label");
    header.append(&dir);
    let open_btn = gtk::Button::with_label("Open");
    open_btn.add_css_class("flat");
    header.append(&open_btn);
    let close = gtk::Button::from_icon_name("window-close-symbolic");
    close.add_css_class("flat");
    close.set_tooltip_text(Some("Close (Escape)"));
    header.append(&close);

    let panel = gtk::Box::new(gtk::Orientation::Vertical, 0);
    panel.add_css_class("fern-peek-panel");
    panel.append(&header);
    panel.append(&scroll);

    show_inline(e, &panel, 320);

    let w = Rc::downgrade(e);
    let o = open.clone();
    open_btn.connect_clicked(move |_| {
        if let Some(e) = w.upgrade() {
            close_peek(&e);
        }
        o();
    });
    let w = Rc::downgrade(e);
    close.connect_clicked(move |_| {
        if let Some(e) = w.upgrade() {
            close_peek(&e);
            e.view.grab_focus();
        }
    });
    let keys = gtk::EventControllerKey::new();
    let w = Rc::downgrade(e);
    keys.connect_key_pressed(move |_, key, _, _| {
        let Some(e) = w.upgrade() else { return glib::Propagation::Proceed };
        match key {
            gdk::Key::Return | gdk::Key::KP_Enter => {
                close_peek(&e);
                open();
            }
            gdk::Key::Escape => {
                close_peek(&e);
                e.view.grab_focus();
            }
            _ => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
    });
    panel.add_controller(keys);

    if let Some(it) = buf.iter_at_line_offset(line, col) {
        buf.place_cursor(&it);
    }
    let v = view.clone();
    // Scroll by the line start, so the view does not scroll sideways; wait
    // for the panel's first layout, or the scroll lands short.
    glib::timeout_add_local_once(Duration::from_millis(80), move || {
        if let Some(mut start) = v.buffer().iter_at_line(line) {
            v.scroll_to_iter(&mut start, 0.0, true, 0.0, 0.3);
        }
        v.grab_focus();
    });
}

// ---- references ----

/// The references list for the bottom panel: files with counts, then lines.
/// `text_of` gives a file's current text (open buffer or disk).
pub fn references_view(
    root: Option<&Path>,
    locations: &[(PathBuf, [u32; 4])],
    text_of: impl Fn(&Path) -> Option<String>,
    open: Rc<dyn Fn(&Path, u32, u32)>,
) -> gtk::Widget {
    let list = gtk::ListBox::new();
    list.add_css_class("navigation-sidebar");
    let mut targets: Vec<Option<(PathBuf, u32, u32)>> = Vec::new();
    let mut files: Vec<(PathBuf, Vec<[u32; 4]>)> = Vec::new();
    for (p, r) in locations {
        match files.iter_mut().find(|(f, _)| f == p) {
            Some((_, v)) => v.push(*r),
            None => files.push((p.clone(), vec![*r])),
        }
    }
    for (path, mut ranges) in files {
        ranges.sort();
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let name = gtk::Label::new(Some(&path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
        name.add_css_class("heading");
        head.append(&name);
        let dir = path
            .parent()
            .map(|d| root.and_then(|r| d.strip_prefix(r).ok()).unwrap_or(d).display().to_string())
            .unwrap_or_default();
        let dl = gtk::Label::builder().label(&dir).hexpand(true).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::Middle).build();
        dl.add_css_class("dim-label");
        head.append(&dl);
        let count = gtk::Label::new(Some(&ranges.len().to_string()));
        count.add_css_class("fern-count");
        head.append(&count);
        list.append(&head);
        targets.push(None);
        let lines: Vec<String> = text_of(&path).map(|t| t.lines().map(String::from).collect()).unwrap_or_default();
        for r in ranges {
            let text = lines.get(r[0] as usize).cloned().unwrap_or_default();
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            row.set_margin_start(18);
            let ln = gtk::Label::new(Some(&(r[0] + 1).to_string()));
            ln.add_css_class("dim-label");
            ln.add_css_class("monospace");
            ln.set_width_chars(5);
            ln.set_xalign(1.0);
            row.append(&ln);
            // Highlight the reference itself within its line (ASCII-safe).
            let chars: Vec<char> = text.chars().collect();
            let (a, b) = (r[1] as usize, if r[2] == r[0] { r[3] as usize } else { chars.len() });
            let markup = if a <= b && b <= chars.len() {
                let s = |x: &[char]| glib::markup_escape_text(&x.iter().collect::<String>()).to_string();
                format!("{}<b>{}</b>{}", s(&chars[..a]).trim_start(), s(&chars[a..b]), s(&chars[b..]))
            } else {
                glib::markup_escape_text(text.trim()).to_string()
            };
            let tl = gtk::Label::builder().use_markup(true).label(&markup).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).build();
            tl.add_css_class("monospace");
            row.append(&tl);
            list.append(&row);
            targets.push(Some((path.clone(), r[0], r[1])));
        }
    }
    list.connect_row_activated(move |_, row| {
        if let Some(Some((p, l, c))) = targets.get(row.index() as usize) {
            open(p, *l, *c);
        }
    });
    gtk::ScrolledWindow::builder().child(&list).vexpand(true).build().upcast()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symbol_chain_and_sticky_headers() {
        let v = json!([{
            "name": "Limiter", "kind": 23,
            "range": {"start": {"line": 1, "character": 0}, "end": {"line": 9, "character": 1}},
            "selectionRange": {"start": {"line": 1, "character": 4}, "end": {"line": 1, "character": 11}},
            "children": [{
                "name": "new", "kind": 6,
                "range": {"start": {"line": 2, "character": 4}, "end": {"line": 5, "character": 5}},
                "selectionRange": {"start": {"line": 2, "character": 11}, "end": {"line": 2, "character": 14}}
            }]
        }]);
        let syms = parse_symbols(&v);
        let names: Vec<String> = chain_at(&syms, 3, 8).into_iter().map(|s| s.name).collect();
        assert_eq!(names, ["Limiter", "new"]);
        assert_eq!(chain_at(&syms, 7, 0).len(), 1);
        assert!(chain_at(&syms, 12, 0).is_empty());

        // impl 10..40 { fn 12..20 { if 14..18 } }: at line 15 all three pin.
        let ranges = [(10, 40), (12, 20), (14, 18)];
        assert_eq!(sticky_headers(&ranges, 15), vec![10, 12, 14]);
        // One pinned row leaves the fn header itself as the first visible line.
        assert_eq!(sticky_headers(&ranges, 11), vec![10]);
        // Pinned rows cover lines too: at 13, two rows hide the if header (14).
        assert_eq!(sticky_headers(&ranges, 13), vec![10, 12, 14]);
        assert!(sticky_headers(&ranges, 5).is_empty());
    }

    #[test]
    fn signature_marks_active_parameter() {
        let v = json!({"signatures": [{"label": "new(rate: u64) -> Self", "parameters": [{"label": [4, 13]}]}], "activeParameter": 0});
        let m = signature_markup(&v).unwrap();
        assert!(m.contains("<b><u>rate: u64</u></b>"), "{m}");
    }
}
