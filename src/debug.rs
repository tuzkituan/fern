//! Debugging UI: breakpoints in the gutter, the Run and Debug view
//! (variables, call stack, breakpoints) and the Debug Console.

use adw::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, gio, glib};
use sourceview5::subclass::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::rc::Rc;

/// Breakpoint lines (0-based) by file.
pub type Breakpoints = BTreeMap<PathBuf, BTreeSet<u32>>;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct BreakpointGutter {
        pub lines: RefCell<BTreeSet<u32>>,
        /// The line the debugger is stopped at.
        pub current: Cell<Option<u32>>,
        pub on_toggle: RefCell<Option<Box<dyn Fn(u32)>>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for BreakpointGutter {
        const NAME: &'static str = "FernBreakpointGutter";
        type Type = super::BreakpointGutter;
        type ParentType = sourceview5::GutterRenderer;
    }

    impl ObjectImpl for BreakpointGutter {
        fn constructed(&self) {
            self.parent_constructed();
            self.obj().set_size_request(16, -1);
        }
    }

    impl WidgetImpl for BreakpointGutter {}

    impl GutterRendererImpl for BreakpointGutter {
        fn query_activatable(&self, _iter: &gtk::TextIter, _area: &gdk::Rectangle) -> bool {
            true
        }

        fn activate(&self, iter: &gtk::TextIter, _area: &gdk::Rectangle, _button: u32, _state: gdk::ModifierType, _n: i32) {
            if let Some(cb) = &*self.on_toggle.borrow() {
                cb(iter.line() as u32);
            }
        }

        fn snapshot_line(&self, snapshot: &gtk::Snapshot, lines: &sourceview5::GutterLines, line: u32) {
            let (y, h) = lines.line_yrange(line, sourceview5::GutterRendererAlignmentMode::Cell);
            let cy = y as f32 + h as f32 / 2.0;
            if self.lines.borrow().contains(&line) {
                let d = 10.0f32.min(h as f32 - 2.0);
                let rect = gtk::graphene::Rect::new(8.0 - d / 2.0, cy - d / 2.0, d, d);
                snapshot.push_rounded_clip(&gtk::gsk::RoundedRect::from_rect(rect, d / 2.0));
                snapshot.append_color(&gdk::RGBA::new(0.89, 0.16, 0.16, 1.0), &rect);
                snapshot.pop();
            }
            if self.current.get() == Some(line) {
                let path = gtk::gsk::PathBuilder::new();
                path.move_to(3.0, cy - 5.0);
                path.line_to(13.0, cy);
                path.line_to(3.0, cy + 5.0);
                path.close();
                snapshot.append_fill(&path.to_path(), gtk::gsk::FillRule::Winding, &gdk::RGBA::new(0.96, 0.76, 0.07, 1.0));
            }
        }
    }
}

glib::wrapper! {
    pub struct BreakpointGutter(ObjectSubclass<imp::BreakpointGutter>)
        @extends sourceview5::GutterRenderer, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for BreakpointGutter {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl BreakpointGutter {
    pub fn set_lines(&self, lines: BTreeSet<u32>) {
        self.imp().lines.replace(lines);
        self.queue_draw();
    }

    pub fn set_current(&self, line: Option<u32>) {
        self.imp().current.set(line);
        self.queue_draw();
    }

    pub fn connect_toggle(&self, f: impl Fn(u32) + 'static) {
        self.imp().on_toggle.replace(Some(Box::new(f)));
    }
}

/// A row in the variables tree: a scope or a variable.
pub struct Var {
    pub name: String,
    pub value: String,
    pub reference: i64,
}

/// Fills a store with a variable's children (by DAP reference).
pub type Fetch = Rc<dyn Fn(i64, &gio::ListStore)>;

pub struct DebugView {
    pub widget: gtk::Box,
    pub status: gtk::Label,
    vars_root: gio::ListStore,
    vars_model: gtk::TreeListModel,
    fetch: Rc<RefCell<Option<Fetch>>>,
    stack: gtk::ListBox,
    pick_frame: Rc<RefCell<Option<Box<dyn Fn(usize)>>>>,
    breakpoints: gtk::ListBox,
    /// The console: output, and an entry to evaluate in the paused frame.
    pub console: gtk::Box,
    output: gtk::TextView,
    pub eval: gtk::Entry,
}

fn section(title: &str) -> gtk::Label {
    let l = gtk::Label::builder().label(title).xalign(0.0).margin_start(10).margin_top(8).margin_bottom(2).build();
    l.add_css_class("heading");
    l.add_css_class("caption");
    l
}

impl DebugView {
    pub fn new() -> Rc<DebugView> {
        let title = gtk::Label::builder().label("RUN AND DEBUG").xalign(0.0).hexpand(true).build();
        title.add_css_class("heading");
        let header = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        header.add_css_class("fern-sidebar-header");
        header.append(&title);
        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        bar.set_margin_start(6);
        for (icon, tip, action) in [
            ("media-playback-start-symbolic", "Start Debugging / Continue (F5)", "win.debug-continue"),
            ("media-playback-pause-symbolic", "Pause (F6)", "win.debug-pause"),
            ("go-next-symbolic", "Step Over (F10)", "win.debug-step-over"),
            ("go-down-symbolic", "Step Into (F11)", "win.debug-step-into"),
            ("go-up-symbolic", "Step Out (Shift+F11)", "win.debug-step-out"),
            ("system-reboot-symbolic", "Restart (Ctrl+Shift+F5)", "win.run-restart"),
            ("media-playback-stop-symbolic", "Stop (Shift+F5)", "win.stop-app"),
        ] {
            let b = gtk::Button::builder().icon_name(icon).tooltip_text(tip).action_name(action).build();
            b.add_css_class("flat");
            bar.append(&b);
        }
        let status = gtk::Label::builder()
            .label("Not debugging. Press F5 to debug with the project's extension, F9 for a breakpoint.")
            .xalign(0.0)
            .wrap(true)
            .margin_start(10)
            .margin_end(10)
            .margin_bottom(4)
            .build();
        status.add_css_class("dim-label");
        status.add_css_class("caption");

        let vars_root = gio::ListStore::new::<glib::BoxedAnyObject>();
        let fetch: Rc<RefCell<Option<Fetch>>> = Rc::default();
        let f = fetch.clone();
        let vars_model = gtk::TreeListModel::new(vars_root.clone(), false, false, move |o| {
            let reference = o.downcast_ref::<glib::BoxedAnyObject>()?.borrow::<Var>().reference;
            if reference <= 0 {
                return None;
            }
            let store = gio::ListStore::new::<glib::BoxedAnyObject>();
            if let Some(fetch) = &*f.borrow() {
                fetch(reference, &store);
            }
            Some(store.upcast())
        });
        let factory = gtk::SignalListItemFactory::new();
        factory.connect_setup(|_, item| {
            let label = gtk::Label::builder().xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).build();
            label.add_css_class("fern-var");
            let expander = gtk::TreeExpander::builder().child(&label).build();
            item.downcast_ref::<gtk::ListItem>().unwrap().set_child(Some(&expander));
        });
        factory.connect_bind(|_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().unwrap();
            let expander = item.child().and_downcast::<gtk::TreeExpander>().unwrap();
            let row = item.item().and_downcast::<gtk::TreeListRow>().unwrap();
            expander.set_list_row(Some(&row));
            let label = expander.child().and_downcast::<gtk::Label>().unwrap();
            let obj = row.item().and_downcast::<glib::BoxedAnyObject>().unwrap();
            let v = obj.borrow::<Var>();
            let esc = |s: &str| glib::markup_escape_text(s).to_string();
            if v.value.is_empty() {
                label.set_markup(&format!("<b>{}</b>", esc(&v.name)));
            } else {
                label.set_markup(&format!("{}: <span alpha=\"70%\">{}</span>", esc(&v.name), esc(&v.value)));
            }
            label.set_tooltip_text(Some(&v.value));
        });
        let vars = gtk::ListView::new(Some(gtk::NoSelection::new(Some(vars_model.clone()))), Some(factory));
        vars.add_css_class("navigation-sidebar");
        let vars_scroll = gtk::ScrolledWindow::builder().child(&vars).vexpand(true).hscrollbar_policy(gtk::PolicyType::Never).build();
        let stack = gtk::ListBox::new();
        stack.add_css_class("navigation-sidebar");
        let stack_scroll = gtk::ScrolledWindow::builder().child(&stack).min_content_height(120).hscrollbar_policy(gtk::PolicyType::Never).build();
        let breakpoints = gtk::ListBox::new();
        breakpoints.add_css_class("navigation-sidebar");
        breakpoints.set_selection_mode(gtk::SelectionMode::None);
        let bp_scroll = gtk::ScrolledWindow::builder().child(&breakpoints).min_content_height(90).hscrollbar_policy(gtk::PolicyType::Never).build();

        let widget = gtk::Box::new(gtk::Orientation::Vertical, 0);
        widget.append(&header);
        widget.append(&bar);
        widget.append(&status);
        widget.append(&section("VARIABLES"));
        widget.append(&vars_scroll);
        widget.append(&section("CALL STACK"));
        widget.append(&stack_scroll);
        widget.append(&section("BREAKPOINTS"));
        widget.append(&bp_scroll);

        let output = gtk::TextView::builder().editable(false).cursor_visible(false).monospace(true).wrap_mode(gtk::WrapMode::WordChar).build();
        output.set_left_margin(12);
        output.set_right_margin(12);
        output.set_top_margin(4);
        let out_scroll = gtk::ScrolledWindow::builder().child(&output).vexpand(true).build();
        let eval = gtk::Entry::builder().placeholder_text("Evaluate an expression while paused").build();
        eval.add_css_class("fern-eval");
        let console = gtk::Box::new(gtk::Orientation::Vertical, 0);
        console.append(&out_scroll);
        console.append(&eval);

        let pick_frame: Rc<RefCell<Option<Box<dyn Fn(usize)>>>> = Rc::default();
        let p = pick_frame.clone();
        stack.connect_row_activated(move |_, row| {
            if let Some(f) = &*p.borrow() {
                f(row.index() as usize);
            }
        });
        Rc::new(DebugView { widget, status, vars_root, vars_model, fetch, stack, pick_frame, breakpoints, console, output, eval })
    }

    pub fn set_fetch(&self, f: Option<Fetch>) {
        self.fetch.replace(f);
    }

    /// Shows a frame's scopes; the first one opens.
    pub fn set_scopes(&self, scopes: Vec<Var>) {
        let items: Vec<glib::BoxedAnyObject> = scopes.into_iter().map(glib::BoxedAnyObject::new).collect();
        self.vars_root.splice(0, self.vars_root.n_items(), &items);
        if let Some(row) = self.vars_model.row(0) {
            row.set_expanded(true);
        }
    }

    /// The call stack; `pick(index)` runs when a frame is clicked.
    pub fn set_stack(&self, frames: &[(String, String)], pick: impl Fn(usize) + 'static) {
        self.stack.remove_all();
        for (name, place) in frames {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            let n = gtk::Label::builder().label(name).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).build();
            let p = gtk::Label::builder().label(place).xalign(1.0).hexpand(true).ellipsize(gtk::pango::EllipsizeMode::Start).build();
            p.add_css_class("dim-label");
            p.add_css_class("caption");
            row.append(&n);
            row.append(&p);
            self.stack.append(&row);
        }
        if let Some(first) = self.stack.row_at_index(0) {
            self.stack.select_row(Some(&first));
        }
        self.pick_frame.replace(Some(Box::new(pick)));
    }

    pub fn clear(&self) {
        self.vars_root.remove_all();
        self.stack.remove_all();
    }

    /// The breakpoint list; `remove(path, line)` for a row's button,
    /// `open(path, line)` for a click.
    pub fn set_breakpoints(&self, bps: &Breakpoints, root: Option<&std::path::Path>, open: Rc<dyn Fn(PathBuf, u32)>, remove: Rc<dyn Fn(PathBuf, u32)>) {
        self.breakpoints.remove_all();
        for (path, lines) in bps {
            let shown = root.and_then(|r| path.strip_prefix(r).ok()).unwrap_or(path);
            for &line in lines {
                let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
                let dot = gtk::Label::new(Some("●"));
                dot.add_css_class("fern-bp-dot");
                let l = gtk::Label::builder().label(format!("{}:{}", shown.display(), line + 1)).xalign(0.0).hexpand(true).ellipsize(gtk::pango::EllipsizeMode::Start).build();
                let x = gtk::Button::builder().icon_name("window-close-symbolic").tooltip_text("Remove Breakpoint").build();
                x.add_css_class("flat");
                let (r, p) = (remove.clone(), path.clone());
                x.connect_clicked(move |_| r(p.clone(), line));
                let click = gtk::GestureClick::new();
                let (o, p) = (open.clone(), path.clone());
                click.connect_released(move |_, _, _, _| o(p.clone(), line));
                l.add_controller(click);
                row.append(&dot);
                row.append(&l);
                row.append(&x);
                self.breakpoints.append(&row);
            }
        }
    }

    /// Adds text to the console (`kind`: "stderr", "input" or other).
    pub fn print(&self, text: &str, kind: &str) {
        let buf = self.output.buffer();
        let tag = match kind {
            "stderr" | "error" => Some(buf.tag_table().lookup("err").unwrap_or_else(|| {
                let t = gtk::TextTag::builder().name("err").foreground("#e01b24").build();
                buf.tag_table().add(&t);
                t
            })),
            "input" => Some(buf.tag_table().lookup("in").unwrap_or_else(|| {
                let t = gtk::TextTag::builder().name("in").weight(700).build();
                buf.tag_table().add(&t);
                t
            })),
            _ => None,
        };
        let mut end = buf.end_iter();
        match tag {
            Some(t) => buf.insert_with_tags(&mut end, text, &[&t]),
            None => buf.insert(&mut end, text),
        }
        // Keep the console from growing without end.
        if buf.line_count() > 5000 {
            let mut s = buf.start_iter();
            let mut e = buf.iter_at_line(buf.line_count() - 5000).unwrap_or(buf.start_iter());
            buf.delete(&mut s, &mut e);
        }
        let mark = buf.create_mark(None, &buf.end_iter(), false);
        self.output.scroll_mark_onscreen(&mark);
        buf.delete_mark(&mark);
    }

    pub fn clear_console(&self) {
        self.output.buffer().set_text("");
    }
}
