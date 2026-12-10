//! Code folding: ranges from the language server or from indentation, a
//! gutter with VS Code's chevrons, and folds as invisible text.

use crate::view::{FernView, line_indent};
use adw::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib, gsk};
use sourceview5::prelude::*;
use sourceview5::subclass::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

/// Foldable line ranges `(header, last)` from indentation: a header line
/// owns the following lines that are indented deeper.
pub fn indent_ranges(indents: &[Option<usize>]) -> Vec<(i32, i32)> {
    let mut out = Vec::new();
    let mut stack: Vec<(usize, i32)> = Vec::new();
    let mut last_text: i32 = -1;
    for (i, ind) in indents.iter().enumerate() {
        let Some(d) = *ind else { continue };
        let line = i as i32;
        while let Some(&(top, header)) = stack.last() {
            if top < d {
                break;
            }
            stack.pop();
            if last_text > header {
                out.push((header, last_text));
            }
        }
        stack.push((d, line));
        last_text = line;
    }
    while let Some((_, header)) = stack.pop() {
        if last_text > header {
            out.push((header, last_text));
        }
    }
    out.sort();
    out
}

pub struct Folding {
    buffer: sourceview5::Buffer,
    view: FernView,
    tag: gtk::TextTag,
    pub gutter: FoldGutter,
    ranges: RefCell<Vec<(i32, i32)>>,
    /// Folded regions: (end of header line, end of last line).
    folds: RefCell<Vec<(gtk::TextMark, gtk::TextMark)>>,
    pending_check: Cell<bool>,
}

impl Folding {
    pub fn new(buffer: &sourceview5::Buffer, view: &FernView) -> Rc<Folding> {
        // One tag per buffer, shared by the views of a split.
        let tag = buffer.tag_table().lookup("fern-fold").unwrap_or_else(|| {
            let t = gtk::TextTag::builder().name("fern-fold").invisible(true).build();
            buffer.tag_table().add(&t);
            t
        });
        let f = Rc::new(Folding {
            buffer: buffer.clone(),
            view: view.clone(),
            tag,
            gutter: FoldGutter::new(),
            ranges: RefCell::default(),
            folds: RefCell::default(),
            pending_check: Cell::new(false),
        });
        sourceview5::prelude::ViewExt::gutter(view.upcast_ref::<sourceview5::View>(), gtk::TextWindowType::Left)
            .insert(&f.gutter, 110);

        // Chevrons show while the pointer is over the gutter, as in VS Code.
        let gutter_widget = sourceview5::prelude::ViewExt::gutter(view.upcast_ref::<sourceview5::View>(), gtk::TextWindowType::Left);
        let motion = gtk::EventControllerMotion::new();
        let g = f.gutter.clone();
        motion.connect_enter(move |_, _, _| g.set_hover(true));
        let g = f.gutter.clone();
        motion.connect_leave(move |_| g.set_hover(false));
        gutter_widget.add_controller(motion);

        let w = Rc::downgrade(&f);
        f.gutter.imp().on_toggle.replace(Some(Box::new(move |line| {
            if let Some(f) = w.upgrade() {
                f.toggle(line as i32);
            }
        })));

        // A caret landing inside a fold (go to line, find, a click on the
        // "⋯") opens it.
        let w = Rc::downgrade(&f);
        buffer.connect_mark_set(move |b, it, mark| {
            let Some(f) = w.upgrade() else { return };
            if mark == &b.get_insert() {
                f.unfold_containing(it.offset(), false);
            }
        });
        // So does an edit inside one; checked once the edit is done.
        let w = Rc::downgrade(&f);
        buffer.connect_changed(move |_| {
            let Some(f) = w.upgrade() else { return };
            if f.folds.borrow().is_empty() || f.pending_check.replace(true) {
                return;
            }
            let w = Rc::downgrade(&f);
            glib::idle_add_local_once(move || {
                if let Some(f) = w.upgrade() {
                    f.pending_check.set(false);
                    f.check_folds();
                }
            });
        });
        f
    }

    pub fn ranges(&self) -> Vec<(i32, i32)> {
        self.ranges.borrow().clone()
    }

    pub fn set_ranges(&self, mut ranges: Vec<(i32, i32)>) {
        ranges.retain(|(a, b)| b > a);
        ranges.sort();
        ranges.dedup();
        self.gutter.set_starts(ranges.iter().map(|(a, _)| *a as u32).collect());
        self.ranges.replace(ranges);
    }

    /// Ranges from indentation; used when no language server offers them.
    pub fn compute_indent_ranges(&self) {
        let tab = self.view.tab_width().max(1) as usize;
        let n = self.buffer.line_count();
        if self.buffer.char_count() > 2_000_000 {
            return;
        }
        let indents: Vec<Option<usize>> =
            (0..n).map(|l| self.buffer.iter_at_line(l).and_then(|it| line_indent(&it, tab))).collect();
        self.set_ranges(indent_ranges(&indents));
    }

    fn header_folded(&self, line: i32) -> Option<usize> {
        self.folds.borrow().iter().position(|(s, _)| self.buffer.iter_at_mark(s).line() == line)
    }

    fn apply(&self, header: i32, last: i32) {
        if self.header_folded(header).is_some() {
            return;
        }
        let Some(mut s) = self.buffer.iter_at_line(header) else { return };
        if !s.ends_line() {
            s.forward_to_line_end();
        }
        let Some(mut e) = self.buffer.iter_at_line(last) else { return };
        if !e.ends_line() {
            e.forward_to_line_end();
        }
        if e <= s {
            return;
        }
        // Keep the caret visible: move it to the header line first.
        let caret = self.buffer.iter_at_mark(&self.buffer.get_insert());
        if caret > s && caret <= e {
            self.buffer.place_cursor(&s);
        }
        self.buffer.apply_tag(&self.tag, &s, &e);
        let sm = self.buffer.create_mark(None, &s, false);
        let em = self.buffer.create_mark(None, &e, true);
        self.folds.borrow_mut().push((sm, em));
        self.sync();
    }

    fn remove(&self, index: usize) {
        let (sm, em) = self.folds.borrow_mut().remove(index);
        let (s, e) = (self.buffer.iter_at_mark(&sm), self.buffer.iter_at_mark(&em));
        self.buffer.remove_tag(&self.tag, &s, &e);
        self.buffer.delete_mark(&sm);
        self.buffer.delete_mark(&em);
    }

    fn sync(&self) {
        let folds = self.folds.borrow();
        self.gutter.set_folded(folds.iter().map(|(s, _)| self.buffer.iter_at_mark(s).line() as u32).collect());
        self.view.set_folds(folds.iter().map(|(s, _)| s.clone()).collect());
    }

    /// Drops folds that an edit emptied or reached into.
    fn check_folds(&self) {
        let mut i = 0;
        let mut changed = false;
        while i < self.folds.borrow().len() {
            let (s, e) = {
                let f = self.folds.borrow();
                (self.buffer.iter_at_mark(&f[i].0), self.buffer.iter_at_mark(&f[i].1))
            };
            // Every character in the range must still be hidden.
            let mut probe = s;
            let intact = e > s && {
                let mut ok = true;
                while probe < e {
                    if !probe.has_tag(&self.tag) {
                        ok = false;
                        break;
                    }
                    if !probe.forward_to_tag_toggle(Some(&self.tag)) {
                        break;
                    }
                }
                ok && probe >= e
            };
            if intact {
                i += 1;
            } else {
                self.remove(i);
                changed = true;
            }
        }
        if changed {
            self.sync();
        }
    }

    fn unfold_containing(&self, offset: i32, include_header: bool) {
        let mut changed = false;
        let mut i = 0;
        while i < self.folds.borrow().len() {
            let (s, e) = {
                let f = self.folds.borrow();
                (self.buffer.iter_at_mark(&f[i].0), self.buffer.iter_at_mark(&f[i].1))
            };
            let hit = (offset > s.offset() && offset <= e.offset()) || (include_header && s.line() == self.buffer.iter_at_offset(offset).line());
            if hit {
                self.remove(i);
                changed = true;
            } else {
                i += 1;
            }
        }
        if changed {
            self.sync();
        }
    }

    pub fn toggle(&self, line: i32) {
        if let Some(i) = self.header_folded(line) {
            self.remove(i);
            self.sync();
        } else if let Some(&(a, b)) = self.ranges.borrow().iter().find(|(a, _)| *a == line) {
            self.apply(a, b);
        }
    }

    fn innermost(&self, line: i32) -> Option<(i32, i32)> {
        self.ranges.borrow().iter().filter(|(a, b)| *a <= line && line <= *b).max_by_key(|(a, _)| *a).copied()
    }

    /// Ctrl+Shift+[: fold the innermost unfolded range around the caret.
    pub fn fold_at_caret(&self) {
        let line = self.buffer.iter_at_mark(&self.buffer.get_insert()).line();
        let ranges = self.ranges.borrow().clone();
        let target = ranges
            .iter()
            .filter(|(a, b)| *a <= line && line <= *b && self.header_folded(*a).is_none())
            .max_by_key(|(a, _)| *a);
        if let Some(&(a, b)) = target {
            self.apply(a, b);
        }
    }

    /// Ctrl+Shift+]: open the fold on the caret line.
    pub fn unfold_at_caret(&self) {
        let it = self.buffer.iter_at_mark(&self.buffer.get_insert());
        self.unfold_containing(it.offset(), true);
    }

    pub fn fold_all(&self) {
        let ranges = self.ranges.borrow().clone();
        // Outermost only: nested ranges are hidden by their parent anyway.
        let mut end = -1;
        for (a, b) in ranges {
            if a > end {
                self.apply(a, b);
                end = b;
            }
        }
    }

    pub fn unfold_all(&self) {
        while !self.folds.borrow().is_empty() {
            self.remove(0);
        }
        self.sync();
    }

    /// Ctrl+K Ctrl+[ / Ctrl+K Ctrl+]: the range at the caret and all inside it.
    pub fn fold_recursive(&self, fold: bool) {
        let line = self.buffer.iter_at_mark(&self.buffer.get_insert()).line();
        let Some((a, b)) = self.innermost(line) else { return };
        let inner: Vec<(i32, i32)> = self.ranges.borrow().iter().filter(|(x, y)| *x >= a && *y <= b).copied().collect();
        if fold {
            // Innermost first, so each parent fold covers already-folded children.
            for (x, y) in inner.into_iter().rev() {
                self.apply(x, y);
            }
        } else {
            for (x, _) in inner {
                if let Some(i) = self.header_folded(x) {
                    self.remove(i);
                }
            }
            self.sync();
        }
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct FoldGutter {
        pub starts: RefCell<HashSet<u32>>,
        pub folded: RefCell<HashSet<u32>>,
        pub hover: Cell<bool>,
        pub on_toggle: RefCell<Option<Box<dyn Fn(u32)>>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for FoldGutter {
        const NAME: &'static str = "FernFoldGutter";
        type Type = super::FoldGutter;
        type ParentType = sourceview5::GutterRenderer;
    }

    impl ObjectImpl for FoldGutter {
        fn constructed(&self) {
            self.parent_constructed();
            self.obj().set_size_request(16, -1);
        }
    }

    impl WidgetImpl for FoldGutter {}

    impl GutterRendererImpl for FoldGutter {
        fn query_activatable(&self, iter: &gtk::TextIter, _area: &gdk::Rectangle) -> bool {
            let line = iter.line() as u32;
            self.starts.borrow().contains(&line) || self.folded.borrow().contains(&line)
        }

        fn activate(&self, iter: &gtk::TextIter, _area: &gdk::Rectangle, _button: u32, _state: gdk::ModifierType, _n: i32) {
            if let Some(cb) = &*self.on_toggle.borrow() {
                cb(iter.line() as u32);
            }
        }

        fn snapshot_line(&self, snapshot: &gtk::Snapshot, lines: &sourceview5::GutterLines, line: u32) {
            let folded = self.folded.borrow().contains(&line);
            if !folded && !(self.hover.get() && self.starts.borrow().contains(&line)) {
                return;
            }
            let (y, h) = lines.line_yrange(line, sourceview5::GutterRendererAlignmentMode::Cell);
            let cy = y as f32 + h as f32 / 2.0;
            let cx = 8.0;
            let path = gsk::PathBuilder::new();
            if folded {
                path.move_to(cx - 2.0, cy - 4.0);
                path.line_to(cx + 2.0, cy);
                path.line_to(cx - 2.0, cy + 4.0);
            } else {
                path.move_to(cx - 4.0, cy - 2.0);
                path.line_to(cx, cy + 2.0);
                path.line_to(cx + 4.0, cy - 2.0);
            }
            let c = self.obj().color();
            let color = gdk::RGBA::new(c.red(), c.green(), c.blue(), if folded { 0.9 } else { 0.6 });
            let stroke = gsk::Stroke::new(1.5);
            stroke.set_line_cap(gsk::LineCap::Round);
            stroke.set_line_join(gsk::LineJoin::Round);
            snapshot.append_stroke(&path.to_path(), &stroke, &color);
        }
    }
}

glib::wrapper! {
    pub struct FoldGutter(ObjectSubclass<imp::FoldGutter>)
        @extends sourceview5::GutterRenderer, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl FoldGutter {
    pub fn new() -> Self {
        glib::Object::new()
    }

    fn set_hover(&self, on: bool) {
        self.imp().hover.set(on);
        self.queue_draw();
    }

    fn set_starts(&self, s: HashSet<u32>) {
        self.imp().starts.replace(s);
        self.queue_draw();
    }

    fn set_folded(&self, s: HashSet<u32>) {
        self.imp().folded.replace(s);
        self.queue_draw();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indentation_ranges_nest_and_skip_blank_tails() {
        // fn a() {
        //     x
        //
        //     if y {
        //         z
        //     }
        // }
        let ind = [Some(0), Some(4), None, Some(4), Some(8), Some(4), Some(0)];
        assert_eq!(indent_ranges(&ind), vec![(0, 5), (3, 4)]);
        // Lines at the same depth fold nothing.
        assert!(indent_ranges(&[Some(0), Some(0), Some(0)]).is_empty());
        // A trailing block runs to the last text line, not the blank after it.
        assert_eq!(indent_ranges(&[Some(0), Some(2), None]), vec![(0, 1)]);
    }
}
