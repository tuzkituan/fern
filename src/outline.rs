//! The Explorer's extra sections, as in VS Code: OPEN EDITORS above the
//! folder tree and OUTLINE (the active file's symbols) below it.

use crate::intel::{SYMBOL_KINDS, Sym};
use adw::prelude::*;
use gtk::glib;
use std::cell::RefCell;
use std::rc::Rc;

/// One open tab for the OPEN EDITORS list.
pub struct OpenItem {
    pub title: String,
    pub tooltip: String,
    pub dirty: bool,
    pub active: bool,
    pub child: gtk::Widget,
}

pub struct Sections {
    pub widget: gtk::Box,
    open_list: gtk::ListBox,
    open_box: gtk::Box,
    outline_list: gtk::ListBox,
    outline_empty: gtk::Label,
    outline_scroll: gtk::ScrolledWindow,
    /// (whole range, name range) of each outline row.
    rows: RefCell<Vec<([u32; 4], [u32; 4])>>,
    /// The outline's row handler, replaced with each new file.
    handler: RefCell<Option<glib::SignalHandlerId>>,
}

/// A collapsible section header: chevron and title, VS Code style.
pub fn section(title: &str, expanded: bool, content: &gtk::Widget) -> gtk::Box {
    let header = gtk::Button::new();
    header.add_css_class("flat");
    header.add_css_class("fern-section-header");
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    let chevron = gtk::Image::from_icon_name(if expanded { "pan-down-symbolic" } else { "pan-end-symbolic" });
    row.append(&chevron);
    let label = gtk::Label::builder().label(title).xalign(0.0).build();
    label.add_css_class("heading");
    row.append(&label);
    header.set_child(Some(&row));
    content.set_visible(expanded);
    let c = content.clone();
    header.connect_clicked(move |_| {
        let on = !c.is_visible();
        c.set_visible(on);
        chevron.set_icon_name(Some(if on { "pan-down-symbolic" } else { "pan-end-symbolic" }));
    });
    let bx = gtk::Box::new(gtk::Orientation::Vertical, 0);
    bx.add_css_class("fern-section");
    bx.append(&header);
    bx.append(content);
    bx
}

/// Stacks sidebar parts with draggable dividers between the open ones, as
/// VS Code's split views. A `section()` that is folded keeps only its header
/// and rides along with the open part below it (or above, if it is last).
/// A section whose scroller propagates its natural height starts at that
/// height and leaves the slack to the others.
pub fn split_sections(parts: &[gtk::Widget]) -> gtk::Box {
    let outer = gtk::Box::new(gtk::Orientation::Vertical, 0);
    outer.set_vexpand(true);
    let parts: Rc<Vec<gtk::Widget>> = Rc::new(parts.to_vec());
    // The content whose visibility says whether a section is open.
    let content = |w: &gtk::Widget| w.has_css_class("fern-section").then(|| w.last_child()).flatten();
    let sized = move |w: &gtk::Widget| content(w).and_downcast::<gtk::ScrolledWindow>().is_some_and(|s| s.propagates_natural_height());
    let paneds: Rc<RefCell<Vec<gtk::Paned>>> = Rc::default();
    let layout = {
        let (outer, parts, paneds) = (outer.clone(), parts.clone(), paneds.clone());
        move || {
            for p in paneds.borrow_mut().drain(..) {
                p.set_focus_child(None::<&gtk::Widget>);
            }
            for w in parts.iter() {
                if let Some(b) = w.parent().and_downcast::<gtk::Box>() {
                    b.remove(w);
                }
            }
            while let Some(c) = outer.first_child() {
                outer.remove(&c);
            }
            // Each block, and whether it keeps its natural height.
            let mut blocks: Vec<(gtk::Box, bool)> = Vec::new();
            let mut folded: Vec<&gtk::Widget> = Vec::new();
            for w in parts.iter() {
                let open = content(w).is_none_or(|c| c.is_visible());
                w.set_vexpand(open);
                if !open {
                    folded.push(w);
                    continue;
                }
                let block = gtk::Box::new(gtk::Orientation::Vertical, 0);
                if !blocks.is_empty() {
                    block.add_css_class("fern-split-after");
                }
                for f in folded.drain(..) {
                    block.append(f);
                }
                block.append(w);
                blocks.push((block, sized(w)));
            }
            if blocks.is_empty() {
                blocks.push((gtk::Box::new(gtk::Orientation::Vertical, 0), false));
            }
            let last = &blocks.last().unwrap().0;
            for f in folded {
                last.append(f);
            }
            let mut top: gtk::Widget = blocks.pop().unwrap().0.upcast();
            for (b, keep) in blocks.iter().rev() {
                let p = gtk::Paned::builder()
                    .orientation(gtk::Orientation::Vertical)
                    .start_child(b)
                    .end_child(&top)
                    .resize_start_child(!keep)
                    .shrink_start_child(false)
                    .shrink_end_child(false)
                    .wide_handle(false)
                    .vexpand(true)
                    .build();
                paneds.borrow_mut().push(p.clone());
                top = p.upcast();
            }
            outer.append(&top);
        }
    };
    layout();
    // Relay out after a fold, once the click that caused it is done.
    let layout = Rc::new(layout);
    let queued = Rc::new(std::cell::Cell::new(false));
    for c in parts.iter().filter_map(content) {
        let (layout, queued) = (layout.clone(), queued.clone());
        c.connect_visible_notify(move |_| {
            if !queued.replace(true) {
                let (layout, queued) = (layout.clone(), queued.clone());
                glib::idle_add_local_once(move || {
                    queued.set(false);
                    layout();
                });
            }
        });
    }
    outer
}

/// Short glyph and color class for a symbol kind, after VS Code's icons.
fn kind_glyph(kind: u32) -> (&'static str, &'static str) {
    match kind {
        6 | 9 | 12 => ("ƒ", "fern-sym-fn"),
        5 | 23 => ("◇", "fern-sym-type"),
        10 | 22 => ("E", "fern-sym-type"),
        11 | 26 => ("I", "fern-sym-field"),
        7 | 8 => ("▪", "fern-sym-field"),
        13 | 14 => ("x", "fern-sym-field"),
        2..=4 => ("{}", "fern-sym-other"),
        _ => ("·", "fern-sym-other"),
    }
}

impl Sections {
    /// Wraps the folder tree with the sections.
    pub fn new(tree: &gtk::Widget, timeline: &gtk::Widget) -> Rc<Sections> {
        let open_list = gtk::ListBox::new();
        open_list.add_css_class("navigation-sidebar");
        open_list.set_selection_mode(gtk::SelectionMode::None);
        // Scrolls, so its divider can make it shorter than its rows.
        let open_scroll = gtk::ScrolledWindow::builder()
            .child(&open_list)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(234)
            .build();
        let open_box = section("Open Editors", false, open_scroll.upcast_ref());
        open_box.add_css_class("fern-top-section");

        let outline_list = gtk::ListBox::new();
        outline_list.add_css_class("navigation-sidebar");
        let outline_empty = gtk::Label::builder()
            .label("The active editor has no symbols.")
            .wrap(true)
            .margin_top(8)
            .margin_bottom(8)
            .margin_start(12)
            .margin_end(12)
            .xalign(0.0)
            .build();
        outline_empty.add_css_class("dim-label");
        let outline_content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        outline_content.append(&outline_empty);
        let scroll = gtk::ScrolledWindow::builder()
            .child(&outline_list)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .build();
        outline_content.append(&scroll);
        let scroll = scroll.clone();
        outline_content.set_vexpand(true);
        let outline_box = section("Outline", false, outline_content.upcast_ref());

        let timeline_box = section("Timeline", false, timeline);
        let widget = split_sections(&[open_box.clone().upcast(), tree.clone(), outline_box.upcast(), timeline_box.upcast()]);

        Rc::new(Sections {
            widget,
            open_list,
            open_box,
            outline_list,
            outline_empty,
            outline_scroll: scroll,
            rows: RefCell::default(),
            handler: RefCell::default(),
        })
    }

    pub fn set_open(&self, groups: Vec<Vec<OpenItem>>, select: Rc<dyn Fn(&gtk::Widget)>, close: Rc<dyn Fn(&gtk::Widget)>) {
        self.open_list.remove_all();
        let many = groups.len() > 1;
        for (gi, items) in groups.into_iter().enumerate() {
            if many {
                let l = gtk::Label::builder().label(format!("GROUP {}", gi + 1)).xalign(0.0).margin_start(6).build();
                l.add_css_class("caption-heading");
                l.add_css_class("dim-label");
                let row = gtk::ListBoxRow::builder().child(&l).activatable(false).selectable(false).build();
                self.open_list.append(&row);
            }
            for it in items {
                let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
                let close_btn = gtk::Button::from_icon_name("window-close-symbolic");
                close_btn.add_css_class("flat");
                close_btn.add_css_class("fern-mini");
                close_btn.set_tooltip_text(Some("Close"));
                let c = close.clone();
                let child = it.child.clone();
                close_btn.connect_clicked(move |_| c(&child));
                row.append(&close_btn);
                let name = gtk::Label::builder()
                    .label(if it.dirty { format!("● {}", it.title) } else { it.title.clone() })
                    .xalign(0.0)
                    .hexpand(true)
                    .ellipsize(gtk::pango::EllipsizeMode::End)
                    .tooltip_text(&it.tooltip)
                    .build();
                if it.active {
                    name.add_css_class("heading");
                }
                row.append(&name);
                let r = gtk::ListBoxRow::builder().child(&row).build();
                let s = select.clone();
                let child = it.child.clone();
                let click = gtk::GestureClick::new();
                click.connect_released(move |_, _, _, _| s(&child));
                r.add_controller(click);
                self.open_list.append(&r);
            }
        }
        self.open_box.set_visible(true);
    }

    pub fn set_outline(&self, syms: &[Sym], on_pick: Rc<dyn Fn([u32; 4])>) {
        self.outline_list.remove_all();
        let mut rows = Vec::new();
        fn add(list: &gtk::ListBox, rows: &mut Vec<([u32; 4], [u32; 4])>, syms: &[Sym], depth: i32) {
            for s in syms {
                let b = gtk::Box::new(gtk::Orientation::Horizontal, 6);
                b.set_margin_start(6 + depth * 14);
                let (glyph, class) = kind_glyph(s.kind);
                let g = gtk::Label::builder().label(glyph).width_chars(2).build();
                g.add_css_class(class);
                g.add_css_class("monospace");
                g.set_tooltip_text(Some(SYMBOL_KINDS.get(s.kind as usize).unwrap_or(&"")));
                b.append(&g);
                let n = gtk::Label::builder().label(&s.name).xalign(0.0).hexpand(true).ellipsize(gtk::pango::EllipsizeMode::End).build();
                b.append(&n);
                list.append(&b);
                rows.push((s.range, s.sel));
                add(list, rows, &s.children, depth + 1);
            }
        }
        add(&self.outline_list, &mut rows, syms, 0);
        self.outline_empty.set_visible(rows.is_empty());
        let picks: Vec<[u32; 4]> = rows.iter().map(|r| r.1).collect();
        self.rows.replace(rows);
        if let Some(old) = self.handler.take() {
            self.outline_list.disconnect(old);
        }
        let id = self.outline_list.connect_row_activated(move |_, row| {
            if let Some(r) = picks.get(row.index() as usize) {
                on_pick(*r);
            }
        });
        self.handler.replace(Some(id));
    }

    /// Selects the innermost symbol around the caret, like "Follow Cursor".
    pub fn follow(&self, line: u32, ch: u32) {
        let rows = self.rows.borrow();
        let inside = |r: &[u32; 4]| (line, ch) >= (r[0], r[1]) && (line, ch) <= (r[2], r[3]);
        // Rows are in document order with children after parents: the last
        // match is the innermost.
        match rows.iter().rposition(|(r, _)| inside(r)) {
            Some(i) => {
                if let Some(row) = self.outline_list.row_at_index(i as i32) {
                    self.outline_list.select_row(Some(&row));
                    // Bring it into view without taking focus from the editor.
                    let adj = self.outline_scroll.vadjustment();
                    if let Some(b) = row.compute_bounds(&self.outline_list) {
                        let (y, h) = (b.y() as f64, b.height() as f64);
                        if y < adj.value() || y + h > adj.value() + adj.page_size() {
                            adj.set_value((y - adj.page_size() / 3.0).max(0.0));
                        }
                    }
                }
            }
            None => self.outline_list.unselect_all(),
        }
    }
}
