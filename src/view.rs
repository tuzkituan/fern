//! `FernView`: the source view with the extras GtkSourceView lacks, drawn
//! for the visible lines only: indent guides, secondary cursors and their
//! selections, the "⋯" marker after a folded line, and the text shown after
//! a line's end (inlay hints, closing labels, problems, blame), one after
//! another right beside the code.

use adw::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib, graphene, gsk};
use sourceview5::prelude::*;
use sourceview5::subclass::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

/// Who put text after a line's end; also the order they show in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum EndSource {
    Inlay,
    Closing,
    Problem,
    Blame,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EndTone {
    Dim,
    Error,
    Warning,
    Info,
}

pub type LineEnd = (i32, String, EndTone);

/// A secondary cursor: insert point and selection bound.
pub type Cursor = (gtk::TextMark, gtk::TextMark);

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct FernView {
        pub cursors: RefCell<Vec<Cursor>>,
        pub guides: Cell<bool>,
        /// Marks at the start of each folded header line.
        pub folds: RefCell<Vec<gtk::TextMark>>,
        pub line_ends: RefCell<BTreeMap<EndSource, Vec<LineEnd>>>,
        /// CodeLens: a mark at the start of the line each one sits above.
        pub lenses: RefCell<Vec<(gtk::TextMark, String)>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for FernView {
        const NAME: &'static str = "FernView";
        type Type = super::FernView;
        type ParentType = sourceview5::View;
    }

    impl ObjectImpl for FernView {
        fn constructed(&self) {
            self.parent_constructed();
            // I-beam over the text, as any editor.
            self.obj().set_cursor_from_name(Some("text"));
        }
    }
    impl WidgetImpl for FernView {}
    impl ViewImpl for FernView {}

    impl TextViewImpl for FernView {
        fn snapshot_layer(&self, layer: gtk::TextViewLayer, snapshot: gtk::Snapshot) {
            self.parent_snapshot_layer(layer, snapshot.clone());
            let view = self.obj();
            match layer {
                gtk::TextViewLayer::BelowText => {
                    if self.guides.get() {
                        draw_guides(&view, &snapshot);
                    }
                    draw_selections(&view, &self.cursors.borrow(), &snapshot);
                }
                gtk::TextViewLayer::AboveText => {
                    draw_carets(&view, &self.cursors.borrow(), &snapshot);
                    draw_folds(&view, &self.folds.borrow(), &snapshot);
                    draw_line_ends(&view, &self.line_ends.borrow(), &self.folds.borrow(), &snapshot);
                    draw_lenses(&view, &self.lenses.borrow(), &snapshot);
                }
                _ => {}
            }
        }
    }
}

glib::wrapper! {
    pub struct FernView(ObjectSubclass<imp::FernView>)
        @extends sourceview5::View, gtk::TextView, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Scrollable;
}

impl FernView {
    pub fn with_buffer(buffer: &sourceview5::Buffer) -> Self {
        glib::Object::builder().property("buffer", buffer).build()
    }

    pub fn set_guides(&self, on: bool) {
        self.imp().guides.set(on);
        self.queue_draw();
    }

    pub fn cursors(&self) -> std::cell::Ref<'_, Vec<Cursor>> {
        self.imp().cursors.borrow()
    }

    pub fn cursors_mut(&self) -> std::cell::RefMut<'_, Vec<Cursor>> {
        self.imp().cursors.borrow_mut()
    }

    /// Replaces what `source` shows after line ends.
    pub fn set_line_ends(&self, source: EndSource, entries: Vec<LineEnd>) {
        let mut map = self.imp().line_ends.borrow_mut();
        if map.get(&source).map_or(entries.is_empty(), |e| *e == entries) {
            return;
        }
        map.insert(source, entries);
        drop(map);
        self.queue_draw();
    }

    /// Shows `text` above each line given (CodeLens), in room made with
    /// the lines' top spacing.
    pub fn set_lenses(&self, entries: Vec<(i32, String)>) {
        let buffer = self.buffer();
        let current: Vec<(i32, String)> =
            self.imp().lenses.borrow().iter().map(|(m, t)| (buffer.iter_at_mark(m).line(), t.clone())).collect();
        if current == entries {
            return;
        }
        let table = buffer.tag_table();
        let tag = table.lookup("fern-lens").unwrap_or_else(|| {
            let t = gtk::TextTag::builder().name("fern-lens").build();
            table.add(&t);
            t
        });
        tag.set_pixels_above_lines(lens_height(self));
        let (start, end) = buffer.bounds();
        buffer.remove_tag(&tag, &start, &end);
        for (m, _) in self.imp().lenses.take() {
            buffer.delete_mark(&m);
        }
        let mut lenses = Vec::new();
        for (line, text) in entries {
            let Some(a) = buffer.iter_at_line(line) else { continue };
            let mut b = a;
            if !b.ends_line() {
                b.forward_char();
            }
            buffer.apply_tag(&tag, &a, &b);
            lenses.push((buffer.create_mark(None, &a, true), text));
        }
        self.imp().lenses.replace(lenses);
        self.queue_draw();
    }

    /// Room above `line` taken by its lens (0 without one).
    pub fn lens_offset(&self, line: i32) -> i32 {
        let buffer = self.buffer();
        let has = self.imp().lenses.borrow().iter().any(|(m, _)| buffer.iter_at_mark(m).line() == line);
        if has { lens_height(self) } else { 0 }
    }

    /// The line whose lens is at buffer point (x, y), if any.
    pub fn lens_at(&self, x: i32, y: i32) -> Option<i32> {
        let buffer = self.buffer();
        let h = lens_height(self);
        self.imp().lenses.borrow().iter().find_map(|(m, text)| {
            let it = buffer.iter_at_mark(m);
            let (top, _) = self.line_yrange(&it);
            let x0 = lens_x(self, &it);
            let (w, _) = lens_layout(self, text).pixel_size();
            (y >= top && y < top + h && x >= x0 && x < x0 + w).then(|| it.line())
        })
    }

    pub fn set_folds(&self, headers: Vec<gtk::TextMark>) {
        self.imp().folds.replace(headers);
        self.queue_draw();
    }
}

/// Width of one space in the view's font.
pub fn char_width(view: &impl IsA<gtk::Widget>) -> f32 {
    let layout = view.create_pango_layout(Some("          "));
    layout.pixel_size().0 as f32 / 10.0
}

/// Indentation of the line at `it` in columns, or None for a blank line.
pub fn line_indent(it: &gtk::TextIter, tab: usize) -> Option<usize> {
    let mut i = *it;
    i.set_line_offset(0);
    let mut col = 0;
    loop {
        if i.ends_line() {
            return None;
        }
        match i.char() {
            ' ' => col += 1,
            '\t' => col += tab - col % tab,
            _ => return Some(col),
        }
        if !i.forward_char() {
            return None;
        }
    }
}

fn fg(view: &FernView, alpha: f32) -> gdk::RGBA {
    let c = view.color();
    gdk::RGBA::new(c.red(), c.green(), c.blue(), alpha)
}

fn draw_guides(view: &FernView, snapshot: &gtk::Snapshot) {
    let buffer = view.buffer();
    let tab = view.tab_width().max(1) as usize;
    let unit = if view.indent_width() > 0 { view.indent_width() as usize } else { tab };
    let cw = char_width(view);
    let rect = view.visible_rect();
    let (first, _) = view.line_at_y(rect.y());
    let (last, _) = view.line_at_y(rect.y() + rect.height());
    let (a, b) = (first.line(), last.line());
    // Look a little past both ends so blank lines at the edges resolve.
    let lo = (a - 50).max(0);
    let hi = (b + 50).min(buffer.line_count() - 1);
    let raw: Vec<Option<usize>> =
        (lo..=hi).map(|l| buffer.iter_at_line(l).and_then(|it| line_indent(&it, tab))).collect();
    let resolved = resolve_blank(&raw);

    // The innermost block around the caret gets the brighter guide.
    let caret = buffer.iter_at_mark(&buffer.get_insert()).line();
    let mut active: Option<(usize, i32, i32)> = None;
    if (lo..=hi).contains(&caret) {
        let ci = (caret - lo) as usize;
        let mut ind = resolved[ci];
        if let Some(next) = resolved.get(ci + 1)
            && raw[ci].is_some() && *next > ind {
                ind = *next;
            }
        if ind > 0 {
            let col = (ind - 1) / unit * unit;
            let inside = |i: usize| resolved[i] > col;
            let (mut s, mut e) = (ci, ci);
            if raw[ci].is_some() && resolved[ci] <= col {
                s = ci + 1;
                e = ci + 1;
            }
            while s > 0 && inside(s - 1) {
                s -= 1;
            }
            while e + 1 < resolved.len() && inside(e + 1) {
                e += 1;
            }
            active = Some((col, lo + s as i32, lo + e as i32));
        }
    }

    let dim = fg(view, 0.13);
    let bright = fg(view, 0.42);
    for line in a..=b {
        let Some(start) = buffer.iter_at_line(line) else { continue };
        let indent = resolved[(line - lo) as usize];
        if indent == 0 {
            continue;
        }
        let x0 = view.iter_location(&start).x() as f32;
        let (y, h) = view.line_yrange(&start);
        let mut col = 0;
        while col < indent {
            let on = active.is_some_and(|(c, s, e)| c == col && line >= s && line <= e);
            let r = graphene::Rect::new(x0 + col as f32 * cw, y as f32, 1.0, h as f32);
            snapshot.append_color(if on { &bright } else { &dim }, &r);
            col += unit;
        }
    }
}

/// Blank lines take the smaller indent of their nearest non-blank neighbours.
pub fn resolve_blank(raw: &[Option<usize>]) -> Vec<usize> {
    let n = raw.len();
    let mut prev = vec![0; n];
    let mut next = vec![0; n];
    let mut p = 0;
    for i in 0..n {
        if let Some(v) = raw[i] {
            p = v;
        }
        prev[i] = p;
    }
    let mut q = 0;
    for i in (0..n).rev() {
        if let Some(v) = raw[i] {
            q = v;
        }
        next[i] = q;
    }
    (0..n).map(|i| raw[i].unwrap_or(prev[i].min(next[i]))).collect()
}

fn selection_color() -> gdk::RGBA {
    let a = adw::StyleManager::default().accent_color_rgba();
    gdk::RGBA::new(a.red(), a.green(), a.blue(), 0.3)
}

fn draw_selections(view: &FernView, cursors: &[Cursor], snapshot: &gtk::Snapshot) {
    let buffer = view.buffer();
    let color = selection_color();
    for (ins, sel) in cursors {
        let (mut s, mut e) = (buffer.iter_at_mark(ins), buffer.iter_at_mark(sel));
        if s == e {
            continue;
        }
        if s > e {
            std::mem::swap(&mut s, &mut e);
        }
        let mut cur = s;
        loop {
            let mut line_end = cur;
            if !line_end.ends_line() {
                line_end.forward_to_line_end();
            }
            let stop = if line_end > e { e } else { line_end };
            let a = view.iter_location(&cur);
            let b = view.iter_location(&stop);
            let (y, h) = view.line_yrange(&cur);
            // Show the newline as a little extra width, like a real selection.
            let extra = if stop == line_end && stop < e { 6 } else { 0 };
            let w = (b.x() - a.x() + extra).max(1);
            snapshot.append_color(&color, &graphene::Rect::new(a.x() as f32, y as f32, w as f32, h as f32));
            if stop >= e || !cur.forward_line() {
                break;
            }
        }
    }
}

fn draw_carets(view: &FernView, cursors: &[Cursor], snapshot: &gtk::Snapshot) {
    let buffer = view.buffer();
    let color = fg(view, 1.0);
    for (ins, _) in cursors {
        let loc = view.iter_location(&buffer.iter_at_mark(ins));
        snapshot.append_color(&color, &graphene::Rect::new(loc.x() as f32, loc.y() as f32, 2.0, loc.height() as f32));
    }
}

fn draw_folds(view: &FernView, folds: &[gtk::TextMark], snapshot: &gtk::Snapshot) {
    let buffer = view.buffer();
    let rect = view.visible_rect();
    let cw = char_width(view);
    for mark in folds {
        let mut it = buffer.iter_at_mark(mark);
        if !it.ends_line() {
            it.forward_to_line_end();
        }
        let loc = view.iter_location(&it);
        let (y, h) = view.line_yrange(&it);
        if y + h < rect.y() || y > rect.y() + rect.height() {
            continue;
        }
        let x = loc.x() as f32 + cw;
        let pill = graphene::Rect::new(x, y as f32 + 2.0, cw * 3.0, h as f32 - 4.0);
        snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(pill, 3.0));
        snapshot.append_color(&fg(view, 0.14), &pill);
        snapshot.pop();
        let layout = view.create_pango_layout(Some("⋯"));
        let (tw, th) = layout.pixel_size();
        snapshot.save();
        snapshot.translate(&graphene::Point::new(x + (cw * 3.0 - tw as f32) / 2.0, y as f32 + (h - th) as f32 / 2.0));
        snapshot.append_layout(&layout, &fg(view, 0.75));
        snapshot.restore();
    }
}

/// The visible lines' parts, by line, in source order.
pub fn ends_by_line(map: &BTreeMap<EndSource, Vec<LineEnd>>, first: i32, last: i32) -> BTreeMap<i32, Vec<(&str, EndTone)>> {
    let mut out: BTreeMap<i32, Vec<(&str, EndTone)>> = BTreeMap::new();
    for entries in map.values() {
        for (line, text, tone) in entries {
            if (first..=last).contains(line) && !text.is_empty() {
                out.entry(*line).or_default().push((text, *tone));
            }
        }
    }
    out
}

fn draw_line_ends(view: &FernView, map: &BTreeMap<EndSource, Vec<LineEnd>>, folds: &[gtk::TextMark], snapshot: &gtk::Snapshot) {
    if map.values().all(Vec::is_empty) {
        return;
    }
    let buffer = view.buffer();
    let rect = view.visible_rect();
    let (first, _) = view.line_at_y(rect.y());
    let (last, _) = view.line_at_y(rect.y() + rect.height());
    let cw = char_width(view);
    let folded: Vec<i32> = folds.iter().map(|m| buffer.iter_at_mark(m).line()).collect();
    let color = |tone| match tone {
        EndTone::Dim => fg(view, 0.42),
        EndTone::Error => gdk::RGBA::new(0.94, 0.33, 0.33, 0.85),
        EndTone::Warning => gdk::RGBA::new(0.91, 0.71, 0.25, 0.85),
        EndTone::Info => gdk::RGBA::new(0.40, 0.62, 0.93, 0.85),
    };
    for (line, parts) in ends_by_line(map, first.line(), last.line()) {
        let Some(mut it) = buffer.iter_at_line(line) else { continue };
        if !it.ends_line() {
            it.forward_to_line_end();
        }
        let loc = view.iter_location(&it);
        // Past the "⋯" of a folded line.
        let fold = if folded.contains(&line) { cw * 4.0 } else { 0.0 };
        let mut x = loc.x() as f32 + fold + cw * 3.0;
        for (text, tone) in parts {
            let layout = view.create_pango_layout(Some(text));
            let (tw, th) = layout.pixel_size();
            snapshot.save();
            snapshot.translate(&graphene::Point::new(x, loc.y() as f32 + (loc.height() - th) as f32 / 2.0));
            snapshot.append_layout(&layout, &color(tone));
            snapshot.restore();
            x += tw as f32 + cw * 3.0;
        }
    }
}

/// A gutter cell's y range less the lens above the line, so gutter marks
/// line up with the code rather than with code and lens together.
pub fn code_yrange(r: &impl IsA<sourceview5::GutterRenderer>, lines: &sourceview5::GutterLines, line: u32) -> (i32, i32) {
    let (y, h) = lines.line_yrange(line, sourceview5::GutterRendererAlignmentMode::Cell);
    let off = r.view().downcast::<FernView>().map_or(0, |v| v.lens_offset(line as i32));
    (y + off, h - off)
}

fn lens_layout(view: &FernView, text: &str) -> gtk::pango::Layout {
    let layout = view.create_pango_layout(Some(text));
    let attrs = gtk::pango::AttrList::new();
    attrs.insert(gtk::pango::AttrFloat::new_scale(0.85));
    layout.set_attributes(Some(&attrs));
    layout
}

fn lens_height(view: &FernView) -> i32 {
    lens_layout(view, "Ag").pixel_size().1 + 2
}

/// Lenses line up with the code under them.
fn lens_x(view: &FernView, line_start: &gtk::TextIter) -> i32 {
    let mut it = *line_start;
    while !it.ends_line() && it.char().is_whitespace() {
        it.forward_char();
    }
    view.iter_location(&it).x()
}

fn draw_lenses(view: &FernView, lenses: &[(gtk::TextMark, String)], snapshot: &gtk::Snapshot) {
    if lenses.is_empty() {
        return;
    }
    let buffer = view.buffer();
    let rect = view.visible_rect();
    let color = fg(view, 0.5);
    for (m, text) in lenses {
        let it = buffer.iter_at_mark(m);
        let (top, h) = view.line_yrange(&it);
        if top + h < rect.y() || top > rect.y() + rect.height() {
            continue;
        }
        let layout = lens_layout(view, text);
        snapshot.save();
        snapshot.translate(&graphene::Point::new(lens_x(view, &it) as f32, top as f32 + 1.0));
        snapshot.append_layout(&layout, &color);
        snapshot.restore();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_ends_keep_source_order() {
        let mut map = BTreeMap::new();
        map.insert(EndSource::Blame, vec![(3, "You, now".to_string(), EndTone::Dim)]);
        map.insert(EndSource::Closing, vec![(3, "// Foo".to_string(), EndTone::Dim), (9, "// Bar".to_string(), EndTone::Dim)]);
        map.insert(EndSource::Problem, vec![(3, "oops".to_string(), EndTone::Error)]);
        let by = ends_by_line(&map, 0, 5);
        assert_eq!(by.len(), 1);
        assert_eq!(by[&3], vec![("// Foo", EndTone::Dim), ("oops", EndTone::Error), ("You, now", EndTone::Dim)]);
    }

    #[test]
    fn blank_lines_take_the_smaller_neighbour() {
        let raw = [Some(0), Some(4), None, Some(8), None, Some(0)];
        assert_eq!(resolve_blank(&raw), vec![0, 4, 4, 8, 0, 0]);
    }
}
