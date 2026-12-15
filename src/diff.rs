//! Side-by-side diff tab and the live change bars in the editor gutter.

use adw::prelude::*;
use gtk::{gdk, gio, glib, graphene, subclass::prelude::*};
use similar::{DiffOp, TextDiff};
use sourceview5::prelude::{BufferExt as _, SearchSettingsExt as _};
use sourceview5::subclass::prelude::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Added,
    Modified,
    /// Lines were removed right after this line.
    Deleted,
}

fn diff_lines<'a>(old: &'a str, new: &'a str) -> TextDiff<'a, 'a, str> {
    TextDiff::configure().timeout(Duration::from_millis(200)).diff_lines(old, new)
}

/// Gutter markers for `new` compared with `old`, keyed by 0-based line.
pub fn markers(old: &str, new: &str) -> HashMap<u32, Kind> {
    let mut out = HashMap::new();
    for op in diff_lines(old, new).ops() {
        match *op {
            DiffOp::Insert { new_index, new_len, .. } => {
                for l in new_index..new_index + new_len {
                    out.insert(l as u32, Kind::Added);
                }
            }
            DiffOp::Replace { new_index, new_len, .. } => {
                for l in new_index..new_index + new_len {
                    out.insert(l as u32, Kind::Modified);
                }
            }
            DiffOp::Delete { new_index, .. } => {
                out.entry(new_index.saturating_sub(1) as u32).or_insert(Kind::Deleted);
            }
            DiffOp::Equal { .. } => {}
        }
    }
    out
}

/// One change between the committed text and the editor's: the old lines
/// it replaced and where the new lines are (0-based lines).
#[derive(Clone, Debug, PartialEq)]
pub struct Hunk {
    pub old_start: usize,
    pub old_lines: Vec<String>,
    pub new_start: usize,
    pub new_len: usize,
}

impl Hunk {
    /// The gutter line that shows this change (a deletion marks the line above).
    pub fn marker_line(&self) -> usize {
        if self.new_len == 0 { self.new_start.saturating_sub(1) } else { self.new_start }
    }

    pub fn covers(&self, line: usize) -> bool {
        if self.new_len == 0 { line == self.marker_line() } else { (self.new_start..self.new_start + self.new_len).contains(&line) }
    }
}

pub fn hunks(old: &str, new: &str) -> Vec<Hunk> {
    let ol: Vec<&str> = old.lines().collect();
    diff_lines(old, new)
        .ops()
        .iter()
        .filter_map(|op| {
            let (o, olen, n, nlen) = match *op {
                DiffOp::Equal { .. } => return None,
                DiffOp::Delete { old_index, old_len, new_index } => (old_index, old_len, new_index, 0),
                DiffOp::Insert { old_index, new_index, new_len } => (old_index, 0, new_index, new_len),
                DiffOp::Replace { old_index, old_len, new_index, new_len } => (old_index, old_len, new_index, new_len),
            };
            Some(Hunk { old_start: o, old_lines: ol[o..o + olen].iter().map(|s| s.to_string()).collect(), new_start: n, new_len: nlen })
        })
        .collect()
}

/// Line edits turning `old` into `new`, as (start char, end char, text) in
/// `old`, last first: applying them in order keeps earlier offsets valid.
/// Only changed lines are touched, so the caret and undo stay sensible.
pub fn line_edits(old: &str, new: &str) -> Vec<(usize, usize, String)> {
    let mut starts = vec![0usize];
    for l in old.split_inclusive('\n') {
        starts.push(starts.last().unwrap() + l.chars().count());
    }
    let new_lines: Vec<&str> = new.split_inclusive('\n').collect();
    let mut out: Vec<(usize, usize, String)> = diff_lines(old, new)
        .ops()
        .iter()
        .filter_map(|op| {
            let (o, olen, n, nlen) = match *op {
                DiffOp::Equal { .. } => return None,
                DiffOp::Delete { old_index, old_len, new_index } => (old_index, old_len, new_index, 0),
                DiffOp::Insert { old_index, new_index, new_len } => (old_index, 0, new_index, new_len),
                DiffOp::Replace { old_index, old_len, new_index, new_len } => (old_index, old_len, new_index, new_len),
            };
            let last = starts.len() - 1;
            Some((starts[o.min(last)], starts[(o + olen).min(last)], new_lines[n..(n + nlen).min(new_lines.len())].concat()))
        })
        .collect();
    out.reverse();
    out
}

/// `old` with one hunk's old lines replaced by `new_lines`: what the index
/// holds once that change alone is staged.
pub fn apply_hunk(old: &str, h: &Hunk, new_lines: &[String]) -> String {
    let mut lines: Vec<String> = old.lines().map(String::from).collect();
    let end = (h.old_start + h.old_lines.len()).min(lines.len());
    lines.splice(h.old_start.min(lines.len())..end, new_lines.iter().cloned());
    let mut out = lines.join("\n");
    if old.ends_with('\n') || old.is_empty() {
        out.push('\n');
    }
    out
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Side {
    Same,
    Changed,
    Filler,
}

/// Both sides padded with filler lines so line N on the left lines up with
/// line N on the right.
pub fn align(old: &str, new: &str) -> (String, Vec<Side>, String, Vec<Side>) {
    let ol: Vec<&str> = old.lines().collect();
    let nl: Vec<&str> = new.lines().collect();
    let (mut l, mut lk, mut r, mut rk) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for op in diff_lines(old, new).ops() {
        let (o, olen, n, nlen, same) = match *op {
            DiffOp::Equal { old_index, new_index, len } => (old_index, len, new_index, len, true),
            DiffOp::Delete { old_index, old_len, new_index } => (old_index, old_len, new_index, 0, false),
            DiffOp::Insert { old_index, new_index, new_len } => (old_index, 0, new_index, new_len, false),
            DiffOp::Replace { old_index, old_len, new_index, new_len } => (old_index, old_len, new_index, new_len, false),
        };
        let kind = if same { Side::Same } else { Side::Changed };
        for i in 0..olen.max(nlen) {
            match ol.get(o + i).filter(|_| i < olen) {
                Some(line) => {
                    l.push(*line);
                    lk.push(kind);
                }
                None => {
                    l.push("");
                    lk.push(Side::Filler);
                }
            }
            match nl.get(n + i).filter(|_| i < nlen) {
                Some(line) => {
                    r.push(*line);
                    rk.push(kind);
                }
                None => {
                    r.push("");
                    rk.push(Side::Filler);
                }
            }
        }
    }
    (l.join("\n"), lk, r.join("\n"), rk)
}

/// Space below the last line, so it can scroll clear of the scrollbar.
const BOTTOM_MARGIN: i32 = 200;

/// The overview ruler at the right edge, as in VS Code's diff: every change
/// in the file (removed lines red, added green) and a box for the visible
/// part, which can be dragged; clicking elsewhere centres the box there.
fn overview(left: &[Side], right: &[Side], adj: &gtk::Adjustment) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::builder().width_request(28).vexpand(true).build();
    area.add_css_class("fern-overview");
    let (left, right) = (left.to_vec(), right.to_vec());
    // The box's top and height in the strip, scaled like the marks.
    let slider = |adj: &gtk::Adjustment, h: f64| {
        let upper = adj.upper().max(1.0);
        (adj.value() / upper * h, (adj.page_size() / upper * h).max(8.0))
    };
    let a = adj.clone();
    area.set_draw_func(move |_, cr, w, h| {
        let (w, h) = (w as f64, h as f64);
        // Lines take the content's share of the strip: the margin below the
        // last line counts in the box's scale too.
        let upper = a.upper().max(1.0);
        let n = left.len().max(1) as f64;
        let line = (upper - BOTTOM_MARGIN as f64).max(1.0) / n / upper * h;
        let (top, len) = slider(&a, h);
        cr.set_source_rgba(0.5, 0.5, 0.5, 0.22);
        cr.rectangle(0.0, top, w, len);
        let _ = cr.fill();
        for (side, x, color) in [(&left, w * 0.5, (0.88, 0.11, 0.14)), (&right, w * 0.75, (0.18, 0.76, 0.49))] {
            cr.set_source_rgba(color.0, color.1, color.2, 0.9);
            for (i, k) in side.iter().enumerate() {
                if *k == Side::Changed {
                    cr.rectangle(x, i as f64 * line, w * 0.25, line.max(2.0));
                }
            }
            let _ = cr.fill();
        }
    });
    for signal in ["value-changed", "changed"] {
        let ar = area.clone();
        adj.connect_local(signal, false, move |_| {
            ar.queue_draw();
            None
        });
    }
    // Where in the box the pointer holds it.
    let grab = Rc::new(std::cell::Cell::new(0.0));
    let place = |area: &gtk::DrawingArea, adj: &gtk::Adjustment, top: f64| {
        let h = area.height().max(1) as f64;
        adj.set_value((top / h * adj.upper()).clamp(adj.lower(), adj.upper() - adj.page_size()));
    };
    let drag = gtk::GestureDrag::new();
    let (ar, a, g) = (area.clone(), adj.clone(), grab.clone());
    drag.connect_drag_begin(move |_, _, y| {
        let (top, len) = slider(&a, ar.height() as f64);
        if y >= top && y <= top + len {
            g.set(y - top);
        } else {
            g.set(len / 2.0);
            place(&ar, &a, y - len / 2.0);
        }
    });
    let (ar, a, g) = (area.clone(), adj.clone(), grab.clone());
    drag.connect_drag_update(move |d, _, dy| {
        if let Some((_, y)) = d.start_point() {
            place(&ar, &a, y + dy - g.get());
        }
    });
    area.add_controller(drag);
    area
}

/// Inline blame on the caret line of a diff side, as the editor shows it.
/// `text` is the side's real text; `kinds` maps its lines (filler lines
/// have no blame).
fn blame_side(view: &crate::view::FernView, buffer: &sourceview5::Buffer, path: &Path, text: &str, kinds: &[Side], rev: Option<&str>) {
    let Some((root, rel)) = crate::editor_git::repo_path(path) else { return };
    let mut n = 0;
    let real: Rc<Vec<Option<usize>>> = Rc::new(
        kinds
            .iter()
            .map(|k| {
                (*k != Side::Filler).then(|| {
                    n += 1;
                    n - 1
                })
            })
            .collect(),
    );
    let blame: Rc<RefCell<(Vec<crate::git::BlameLine>, String)>> = Rc::default();
    let show = {
        let (view, buffer, real, blame) = (view.downgrade(), buffer.clone(), real.clone(), blame.clone());
        move || {
            let Some(view) = view.upgrade() else { return };
            let line = buffer.iter_at_mark(&buffer.get_insert()).line();
            let (lines, me) = &*blame.borrow();
            let ends = real
                .get(line as usize)
                .copied()
                .flatten()
                .and_then(|i| lines.get(i))
                .map(|b| vec![(line, crate::editor_git::describe_line(b, me).1, crate::view::EndTone::Dim)])
                .unwrap_or_default();
            view.set_line_ends(crate::view::EndSource::Blame, ends);
        }
    };
    let s = show.clone();
    buffer.connect_mark_set(move |b, _, mark| {
        if *mark == b.get_insert() {
            s();
        }
    });
    let (text, rev) = (text.to_string(), rev.map(str::to_string));
    glib::spawn_future_local(async move {
        let found = gio::spawn_blocking(move || {
            let me = crate::git::run(&root, &["config", "user.email"]).unwrap_or_default().trim().to_string();
            let lines = match rev {
                Some(rev) => crate::git::blame_at(&root, &rev, &rel),
                None => crate::git::blame(&root, &rel, &text),
            };
            (lines.unwrap_or_default(), me)
        })
        .await
        .unwrap_or_default();
        blame.replace(found);
        show();
    });
}

pub struct DiffView {
    pub root: gtk::Box,
    pub key: (PathBuf, bool),
    buffers: [sourceview5::Buffer; 2],
    /// The right side's view, and for each line of its file, its row.
    right: (sourceview5::View, Vec<usize>),
    find: Rc<DiffFind>,
}

/// Ctrl+F in a diff: searches the side that last had focus.
struct DiffFind {
    revealer: gtk::Revealer,
    entry: gtk::SearchEntry,
    count: gtk::Label,
    settings: sourceview5::SearchSettings,
    contexts: [sourceview5::SearchContext; 2],
    views: [sourceview5::View; 2],
    side: std::cell::Cell<usize>,
}

impl DiffFind {
    fn new(buffers: &[sourceview5::Buffer; 2], views: [sourceview5::View; 2], side: usize) -> Rc<DiffFind> {
        let settings = sourceview5::SearchSettings::new();
        settings.set_wrap_around(true);
        let contexts = buffers.clone().map(|b| {
            let c = sourceview5::SearchContext::new(&b, Some(&settings));
            c.set_highlight(false);
            c
        });
        let entry = gtk::SearchEntry::builder().placeholder_text("Find").width_chars(22).build();
        let count = gtk::Label::new(None);
        count.add_css_class("dim-label");
        count.add_css_class("caption");
        count.set_width_chars(10);
        let button = |icon: &str, tip: &str| {
            let b = gtk::Button::builder().icon_name(icon).tooltip_text(tip).build();
            b.add_css_class("flat");
            b
        };
        let prev = button("go-up-symbolic", "Previous match (Shift+Enter)");
        let next = button("go-down-symbolic", "Next match (Enter)");
        let close = button("window-close-symbolic", "Close (Escape)");
        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        bar.add_css_class("fern-find");
        for w in [entry.upcast_ref::<gtk::Widget>(), count.upcast_ref(), prev.upcast_ref(), next.upcast_ref(), close.upcast_ref()] {
            bar.append(w);
        }
        let revealer = gtk::Revealer::builder()
            .child(&bar)
            .transition_type(gtk::RevealerTransitionType::SlideDown)
            .halign(gtk::Align::End)
            .valign(gtk::Align::Start)
            .margin_end(30)
            .build();
        let find = Rc::new(DiffFind { revealer, entry, count, settings, contexts, views, side: std::cell::Cell::new(side) });

        for (i, view) in find.views.iter().enumerate() {
            let focus = gtk::EventControllerFocus::new();
            let w = Rc::downgrade(&find);
            focus.connect_enter(move |_| {
                if let Some(f) = w.upgrade() {
                    f.side.set(i);
                }
            });
            view.add_controller(focus);
        }
        let w = Rc::downgrade(&find);
        find.entry.connect_search_changed(move |entry| {
            let Some(f) = w.upgrade() else { return };
            let text = entry.text();
            f.settings.set_search_text((!text.is_empty()).then_some(text.as_str()));
            let (start, _) = f.selection();
            f.step_from(&start, true);
        });
        let step = |forward: bool| {
            let w = Rc::downgrade(&find);
            move || {
                if let Some(f) = w.upgrade() {
                    f.step(forward);
                }
            }
        };
        let n = step(true);
        find.entry.connect_activate(move |_| n());
        let n = step(true);
        next.connect_clicked(move |_| n());
        let p = step(false);
        prev.connect_clicked(move |_| p());
        let p = step(false);
        let keys = gtk::EventControllerKey::new();
        keys.connect_key_pressed(move |_, key, _, state| {
            if key == gdk::Key::Return && state.contains(gdk::ModifierType::SHIFT_MASK) {
                p();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        find.entry.add_controller(keys);
        let w = Rc::downgrade(&find);
        find.entry.connect_stop_search(move |_| {
            if let Some(f) = w.upgrade() {
                f.hide();
            }
        });
        let w = Rc::downgrade(&find);
        close.connect_clicked(move |_| {
            if let Some(f) = w.upgrade() {
                f.hide();
            }
        });
        find
    }

    fn selection(&self) -> (gtk::TextIter, gtk::TextIter) {
        let b = self.views[self.side.get()].buffer();
        b.selection_bounds().unwrap_or_else(|| {
            let i = b.iter_at_mark(&b.get_insert());
            (i, i)
        })
    }

    fn show(&self) {
        let b = self.views[self.side.get()].buffer();
        if let Some((s, e)) = b.selection_bounds()
            && s.line() == e.line() {
                self.entry.set_text(&b.text(&s, &e, false));
            }
        self.revealer.set_reveal_child(true);
        self.contexts.iter().for_each(|c| c.set_highlight(true));
        self.entry.grab_focus();
        self.entry.select_region(0, -1);
    }

    fn hide(&self) {
        self.revealer.set_reveal_child(false);
        self.contexts.iter().for_each(|c| c.set_highlight(false));
        self.views[self.side.get()].grab_focus();
    }

    fn step(&self, forward: bool) {
        if self.settings.search_text().is_none() {
            self.show();
            return;
        }
        let (s, e) = self.selection();
        self.step_from(if forward { &e } else { &s }, forward);
    }

    fn step_from(&self, iter: &gtk::TextIter, forward: bool) {
        let (i, view) = (self.side.get(), &self.views[self.side.get()]);
        let context = &self.contexts[i];
        let found = if forward { context.forward(iter) } else { context.backward(iter) };
        if let Some((s, e, _)) = found {
            view.buffer().select_range(&s, &e);
            view.scroll_to_iter(&mut s.clone(), 0.0, true, 0.0, 0.3);
        }
        let total = context.occurrences_count();
        let (s, e) = self.selection();
        let text = match total {
            n if n <= 0 && self.entry.text().is_empty() => String::new(),
            -1 => String::new(),
            0 => "No results".into(),
            n => match context.occurrence_position(&s, &e) {
                p if p > 0 => format!("{p} of {n}"),
                _ => format!("{n} found"),
            },
        };
        self.count.set_text(&text);
    }
}

impl DiffView {
    /// `revs`: the commits the left and right sides are from (None: text
    /// not in a commit, the index or working tree), for their inline blame.
    pub fn new(
        path: &Path,
        staged: bool,
        old: &str,
        new: &str,
        labels: (&str, &str),
        revs: (Option<&str>, Option<&str>),
        on_open: impl Fn() + 'static,
    ) -> Rc<DiffView> {
        let (lt, mut lk, rt, mut rk) = align(old, new);
        // A new or deleted file: show just that side, untinted, as VS Code does.
        let (only_new, only_old) = (old.is_empty() && !new.is_empty(), new.is_empty() && !old.is_empty());
        if only_new || only_old {
            lk.iter_mut().chain(rk.iter_mut()).for_each(|k| *k = Side::Same);
        }
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
        let lang = sourceview5::LanguageManager::default().guess_language(name.as_deref(), None::<&str>);

        let make = |text: &str, kinds: &[Side], changed_color: &str| {
            let buffer = sourceview5::Buffer::new(None);
            buffer.set_language(lang.as_ref());
            buffer.set_text(text);
            let changed = gtk::TextTag::builder()
                .paragraph_background_rgba(&gdk::RGBA::parse(changed_color).unwrap())
                .build();
            let filler = gtk::TextTag::builder()
                .paragraph_background_rgba(&gdk::RGBA::new(0.5, 0.5, 0.5, 0.10))
                .build();
            buffer.tag_table().add(&changed);
            buffer.tag_table().add(&filler);
            for (i, k) in kinds.iter().enumerate() {
                let tag = match k {
                    Side::Same => continue,
                    Side::Changed => &changed,
                    Side::Filler => &filler,
                };
                if let Some(s) = buffer.iter_at_line(i as i32) {
                    let mut e = s;
                    e.forward_line();
                    buffer.apply_tag(tag, &s, &e);
                }
            }
            let view = crate::view::FernView::with_buffer(&buffer);
            // Line numbers of the real file: filler lines get none.
            let numbers = LineNumbers::new();
            let mut n = 0;
            numbers.set_numbers(
                kinds
                    .iter()
                    .map(|k| match k {
                        Side::Filler => None,
                        _ => {
                            n += 1;
                            Some(n)
                        }
                    })
                    .collect(),
            );
            sourceview5::prelude::ViewExt::gutter(&view, gtk::TextWindowType::Left).insert(&numbers, 0);
            view.set_editable(false);
            sourceview5::prelude::ViewExt::set_highlight_current_line(&view, true);
            view.set_monospace(true);
            view.set_left_margin(8);
            view.set_bottom_margin(BOTTOM_MARGIN);
            view.add_css_class("fern-editor");
            let scrolled = gtk::ScrolledWindow::builder().child(&view).hexpand(true).vexpand(true).build();
            (buffer, scrolled)
        };
        let first_change = rk.iter().position(|k| *k != Side::Same);
        let (lb, ls) = make(&lt, &lk, "rgba(224,27,36,0.20)");
        let (rb, rs) = make(&rt, &rk, "rgba(46,194,126,0.20)");
        // Same line count on both sides, so one vertical adjustment keeps them in step.
        rs.set_vadjustment(Some(&ls.vadjustment()));

        let header = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        header.add_css_class("fern-findbar");
        let captions = gtk::Box::builder().hexpand(true).build();
        let caption = |t: &str| {
            let l = gtk::Label::builder().label(t).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).build();
            l.add_css_class("caption-heading");
            l.add_css_class("dim-label");
            l
        };
        let left_caption = caption(labels.0);
        let right_caption = caption(labels.1);
        right_caption.set_hexpand(true);
        left_caption.set_visible(!only_new);
        right_caption.set_visible(!only_old);
        left_caption.set_hexpand(only_old);
        captions.append(&left_caption);
        captions.append(&right_caption);
        header.append(&captions);
        let open = gtk::Button::builder().icon_name("document-open-symbolic").tooltip_text("Open File").build();
        open.add_css_class("flat");
        open.connect_clicked(move |_| on_open());
        header.append(&open);

        // A hidden side leaves the other the whole width and no divider.
        let sides = gtk::Paned::builder()
            .start_child(&ls)
            .end_child(&rs)
            .shrink_start_child(false)
            .shrink_end_child(false)
            .wide_handle(false)
            .hexpand(true)
            .build();
        ls.set_visible(!only_new);
        rs.set_visible(!only_old);
        if !only_new && !only_old {
            // The old side's caption ends where the divider is (less the header's padding).
            sides.connect_position_notify(move |p| left_caption.set_width_request((p.position() - 6).max(0)));
            // Half each once the view has a width.
            sides.add_tick_callback(|p, _| {
                if p.width() == 0 {
                    return glib::ControlFlow::Continue;
                }
                p.set_position(p.width() / 2);
                glib::ControlFlow::Break
            });
        }
        let body = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        body.append(&sides);
        body.append(&overview(&lk, &rk, &ls.vadjustment()));
        let views = [&ls, &rs].map(|s| s.child().and_downcast::<sourceview5::View>().unwrap());
        let find = DiffFind::new(&[lb.clone(), rb.clone()], views, if only_old { 0 } else { 1 });
        let overlay = gtk::Overlay::builder().child(&body).vexpand(true).build();
        overlay.add_overlay(&find.revealer);

        for (shown, scroll, buffer, text, kinds, rev) in [(!only_new, &ls, &lb, old, &lk, revs.0), (!only_old, &rs, &rb, new, &rk, revs.1)] {
            if shown {
                let view = scroll.child().and_downcast::<crate::view::FernView>().unwrap();
                blame_side(&view, buffer, path, text, kinds, rev);
            }
        }

        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.append(&header);
        root.append(&overlay);
        // Jump to the first change once the view has a size, like VS Code.
        if let Some(line) = first_change {
            let view = rs.child().and_downcast::<sourceview5::View>().unwrap();
            let buffer = rb.clone();
            glib::idle_add_local_once(move || {
                if let Some(mut iter) = buffer.iter_at_line(line as i32) {
                    buffer.place_cursor(&iter);
                    view.scroll_to_iter(&mut iter, 0.0, true, 0.0, 0.2);
                }
            });
        }
        
        let right_view = rs.child().and_downcast::<sourceview5::View>().unwrap();
        let rows = rk.iter().enumerate().filter(|(_, k)| **k != Side::Filler).map(|(i, _)| i).collect();
        Rc::new(DiffView { root, key: (path.to_path_buf(), staged), buffers: [lb, rb], right: (right_view, rows), find })
    }

    /// Ctrl+F, F3 and Shift+F3.
    pub fn find(&self, action: &str) {
        match action {
            "find-next" => self.find.step(true),
            "find-prev" => self.find.step(false),
            _ => self.find.show(),
        }
    }

    /// Puts the caret on line `line` (from 0) of the right side's file and
    /// scrolls it to the middle, once the view has a size.
    pub fn reveal(&self, line: usize) {
        let (view, rows) = &self.right;
        let Some(&row) = rows.get(line).or(rows.last()) else { return };
        let (view, buffer) = (view.clone(), self.buffers[1].clone());
        // After the jump to the first change, which is also deferred.
        glib::timeout_add_local_once(std::time::Duration::from_millis(50), move || {
            if let Some(mut it) = buffer.iter_at_line(row as i32) {
                buffer.place_cursor(&it);
                view.scroll_to_iter(&mut it, 0.0, true, 0.0, 0.5);
            }
        });
    }

    pub fn set_scheme(&self, id: &str) {
        let scheme = sourceview5::StyleSchemeManager::default().scheme(id);
        for b in &self.buffers {
            b.set_style_scheme(scheme.as_ref());
        }
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct ChangeGutter {
        pub lines: RefCell<HashMap<u32, Kind>>,
        /// Clicking a change bar (the hunk peek).
        pub on_activate: RefCell<Option<Box<dyn Fn(u32)>>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ChangeGutter {
        const NAME: &'static str = "FernChangeGutter";
        type Type = super::ChangeGutter;
        type ParentType = sourceview5::GutterRenderer;
    }

    impl ObjectImpl for ChangeGutter {
        fn constructed(&self) {
            self.parent_constructed();
            self.obj().set_size_request(4, -1);
        }
    }

    impl WidgetImpl for ChangeGutter {}

    impl GutterRendererImpl for ChangeGutter {
        fn query_activatable(&self, iter: &gtk::TextIter, _area: &gdk::Rectangle) -> bool {
            self.lines.borrow().contains_key(&(iter.line() as u32))
        }

        fn activate(&self, iter: &gtk::TextIter, _area: &gdk::Rectangle, _button: u32, _state: gdk::ModifierType, _n: i32) {
            if let Some(cb) = &*self.on_activate.borrow() {
                cb(iter.line() as u32);
            }
        }

        fn snapshot_line(&self, snapshot: &gtk::Snapshot, lines: &sourceview5::GutterLines, line: u32) {
            let Some(kind) = self.lines.borrow().get(&line).copied() else { return };
            let (y, h) = lines.line_yrange(line, sourceview5::GutterRendererAlignmentMode::Cell);
            let (color, rect) = match kind {
                Kind::Added => ("#2ec27e", graphene::Rect::new(0.0, y as f32, 3.0, h as f32)),
                Kind::Modified => ("#3584e4", graphene::Rect::new(0.0, y as f32, 3.0, h as f32)),
                Kind::Deleted => ("#e01b24", graphene::Rect::new(0.0, (y + h) as f32 - 2.0, 4.0, 4.0)),
            };
            snapshot.append_color(&gdk::RGBA::parse(color).unwrap(), &rect);
        }
    }
}

mod numbers_imp {
    use super::*;
    use std::cell::Cell;

    #[derive(Default)]
    pub struct LineNumbers {
        pub numbers: RefCell<Vec<Option<u32>>>,
        pub width: Cell<i32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for LineNumbers {
        const NAME: &'static str = "FernLineNumbers";
        type Type = super::LineNumbers;
        type ParentType = sourceview5::GutterRenderer;
    }

    impl ObjectImpl for LineNumbers {}
    impl WidgetImpl for LineNumbers {}

    impl GutterRendererImpl for LineNumbers {
        fn snapshot_line(&self, snapshot: &gtk::Snapshot, lines: &sourceview5::GutterLines, line: u32) {
            let Some(Some(n)) = self.numbers.borrow().get(line as usize).copied() else { return };
            let obj = self.obj();
            let layout = obj.create_pango_layout(Some(&n.to_string()));
            let (w, h) = layout.pixel_size();
            let (y, lh) = lines.line_yrange(line, sourceview5::GutterRendererAlignmentMode::Cell);
            let mut color = obj.color();
            color.set_alpha(0.5);
            snapshot.save();
            snapshot.translate(&graphene::Point::new((self.width.get() - w - 10) as f32, (y + (lh - h) / 2) as f32));
            snapshot.append_layout(&layout, &color);
            snapshot.restore();
        }
    }
}

glib::wrapper! {
    pub struct LineNumbers(ObjectSubclass<numbers_imp::LineNumbers>)
        @extends sourceview5::GutterRenderer, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl LineNumbers {
    pub fn new() -> Self {
        glib::Object::new()
    }

    pub fn set_numbers(&self, numbers: Vec<Option<u32>>) {
        let digits = numbers.iter().flatten().max().map_or(1, |m| m.to_string().len()).max(2);
        let (w, _) = self.create_pango_layout(Some(&"9".repeat(digits))).pixel_size();
        self.imp().width.set(w + 20);
        self.set_size_request(w + 20, -1);
        self.imp().numbers.replace(numbers);
        self.queue_draw();
    }
}

glib::wrapper! {
    pub struct ChangeGutter(ObjectSubclass<imp::ChangeGutter>)
        @extends sourceview5::GutterRenderer, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl ChangeGutter {
    pub fn new() -> Self {
        glib::Object::new()
    }

    pub fn set_on_activate(&self, cb: Box<dyn Fn(u32)>) {
        self.imp().on_activate.replace(Some(cb));
    }

    pub fn set_lines(&self, lines: HashMap<u32, Kind>) {
        self.imp().lines.replace(lines);
        self.queue_draw();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markers_cover_add_change_delete() {
        let m = markers("a\nb\nc\nd\n", "a\nB\nc\nnew\n");
        assert_eq!(m.get(&1), Some(&Kind::Modified));
        assert!(matches!(m.get(&3), Some(Kind::Modified) | Some(Kind::Added)));
        let m = markers("a\nb\nc\n", "a\nc\n");
        assert_eq!(m.get(&0), Some(&Kind::Deleted));
        let m = markers("a\n", "a\nb\n");
        assert_eq!(m.get(&1), Some(&Kind::Added));
    }

    #[test]
    fn line_edits_rebuild_the_new_text() {
        for (old, new) in [("a\nb\nc\n", "a\nB\nc\nd\n"), ("x = 1;\ny=2\n", "x = 1;\ny = 2;\n"), ("a\nb", "b\n"), ("", "z\n")] {
            let mut text: Vec<char> = old.chars().collect();
            for (s, e, t) in line_edits(old, new) {
                text.splice(s..e, t.chars());
            }
            assert_eq!(text.into_iter().collect::<String>(), new);
        }
    }

    #[test]
    fn hunks_and_staging_one_change() {
        let old = "a\nb\nc\nd\n";
        let new = "a\nB\nc\nd\ne\n";
        let hs = hunks(old, new);
        assert_eq!(hs.len(), 2);
        assert_eq!(hs[0], Hunk { old_start: 1, old_lines: vec!["b".into()], new_start: 1, new_len: 1 });
        assert!(hs[1].covers(4) && hs[1].old_lines.is_empty());
        // Staging only the first change leaves the addition unstaged.
        assert_eq!(apply_hunk(old, &hs[0], &["B".into()]), "a\nB\nc\nd\n");
        // A deletion marks the line above it.
        let d = &hunks("a\nb\nc\n", "a\nc\n")[0];
        assert_eq!((d.marker_line(), d.new_len), (0, 0));
        assert_eq!(apply_hunk("a\nb\nc\n", d, &[]), "a\nc\n");
    }

    #[test]
    fn aligned_sides_have_equal_length() {
        let (l, lk, r, rk) = align("a\nb\nc\n", "a\nx\ny\nc\nd\n");
        assert_eq!(lk.len(), rk.len());
        assert_eq!(l.lines().count().max(lk.len()), r.lines().count().max(rk.len()));
        assert!(lk.contains(&Side::Filler));
    }
}
