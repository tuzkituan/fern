//! The Logs panel: a log stream an extension declares (logcat), with a
//! level filter, a text filter, pause and clear.

use crate::extensions::LogSpec;
use gtk::prelude::*;
use gtk::{gio, glib};
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;

/// Lines kept; older ones are dropped.
const MAX_LINES: u32 = 20_000;

pub struct LogsPanel {
    pub widget: gtk::Box,
    sources: gtk::DropDown,
    source_names: gtk::StringList,
    level: gtk::DropDown,
    level_names: gtk::StringList,
    status: gtk::Label,
    store: gtk::StringList,
    filter: gtk::CustomFilter,
    view: gtk::ListView,
    scroll: gtk::ScrolledWindow,
    specs: RefCell<Vec<LogSpec>>,
    /// The stream on show: its level regex and levels.
    current: Rc<RefCell<Option<(regex::Regex, Vec<String>)>>>,
    proc: RefCell<Option<gio::Subprocess>>,
    pending: RefCell<Vec<String>>,
    paused: Cell<bool>,
    /// Keeps the newest line in view until the user scrolls up.
    follow: Rc<Cell<bool>>,
    /// Bumped per stream, so an old stream's reader stops writing.
    generation: Cell<u32>,
}

/// A line's level, as an index into `levels`.
pub fn level_of(re: &regex::Regex, levels: &[String], line: &str) -> Option<usize> {
    let l = re.captures(line)?.get(1)?.as_str();
    levels.iter().position(|x| x == l)
}

fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            for c in chars.by_ref() {
                if c.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

impl LogsPanel {
    /// `start(index)` runs when the user starts the stream at `index`.
    pub fn new(start: impl Fn(usize) + 'static) -> Rc<LogsPanel> {
        let source_names = gtk::StringList::new(&[]);
        let sources = gtk::DropDown::builder().model(&source_names).tooltip_text("Log").build();
        let level_names = gtk::StringList::new(&[]);
        let level = gtk::DropDown::builder().model(&level_names).tooltip_text("Lowest level shown").build();
        let search = gtk::SearchEntry::builder().placeholder_text("Filter").width_chars(18).build();
        let play = gtk::Button::builder().icon_name("media-playback-start-symbolic").tooltip_text("Start").build();
        let stop = gtk::Button::builder().icon_name("media-playback-stop-symbolic").tooltip_text("Stop").build();
        let pause = gtk::ToggleButton::builder().icon_name("media-playback-pause-symbolic").tooltip_text("Pause scrolling and new lines").build();
        let clear = gtk::Button::builder().icon_name("edit-clear-all-symbolic").tooltip_text("Clear").build();
        for b in [play.upcast_ref::<gtk::Widget>(), stop.upcast_ref(), pause.upcast_ref(), clear.upcast_ref()] {
            b.add_css_class("flat");
        }
        let status = gtk::Label::builder().xalign(0.0).hexpand(true).ellipsize(gtk::pango::EllipsizeMode::End).build();
        status.add_css_class("dim-label");
        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        bar.add_css_class("fern-run-bar");
        for w in [sources.upcast_ref::<gtk::Widget>(), level.upcast_ref(), search.upcast_ref(), status.upcast_ref(), play.upcast_ref(), stop.upcast_ref(), pause.upcast_ref(), clear.upcast_ref()] {
            bar.append(w);
        }

        let store = gtk::StringList::new(&[]);
        let current: Rc<RefCell<Option<(regex::Regex, Vec<String>)>>> = Rc::default();
        let (c, lv, se) = (current.clone(), level.clone(), search.clone());
        let filter = gtk::CustomFilter::new(move |o| {
            let line = o.downcast_ref::<gtk::StringObject>().unwrap().string();
            let text = se.text().to_lowercase();
            if !text.is_empty() && !line.to_lowercase().contains(&text) {
                return false;
            }
            let min = lv.selected() as usize;
            match &*c.borrow() {
                Some((re, levels)) if min > 0 => level_of(re, levels, &line).is_none_or(|l| l >= min),
                _ => true,
            }
        });
        let model = gtk::FilterListModel::new(Some(store.clone()), Some(filter.clone()));
        let factory = gtk::SignalListItemFactory::new();
        factory.connect_setup(|_, item| {
            let label = gtk::Label::builder().xalign(0.0).build();
            label.add_css_class("fern-log-line");
            item.downcast_ref::<gtk::ListItem>().unwrap().set_child(Some(&label));
        });
        let c = current.clone();
        factory.connect_bind(move |_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().unwrap();
            let label = item.child().and_downcast::<gtk::Label>().unwrap();
            let line = item.item().and_downcast::<gtk::StringObject>().unwrap().string();
            label.set_text(&line);
            for l in ["V", "D", "I", "W", "E", "F"] {
                label.remove_css_class(&format!("log-{l}"));
            }
            if let Some((re, levels)) = &*c.borrow()
                && let Some(i) = level_of(re, levels, &line)
            {
                label.add_css_class(&format!("log-{}", levels[i]));
            }
        });
        let view = gtk::ListView::new(Some(gtk::NoSelection::new(Some(model))), Some(factory));
        view.add_css_class("fern-logs");
        let scroll = gtk::ScrolledWindow::builder().child(&view).vexpand(true).build();
        let widget = gtk::Box::new(gtk::Orientation::Vertical, 0);
        widget.append(&bar);
        widget.append(&scroll);

        let panel = Rc::new(LogsPanel {
            widget,
            sources,
            source_names,
            level,
            level_names,
            status,
            store,
            filter,
            view,
            scroll,
            specs: RefCell::default(),
            current,
            proc: RefCell::default(),
            pending: RefCell::default(),
            paused: Cell::new(false),
            follow: Rc::new(Cell::new(true)),
            generation: Cell::new(0),
        });
        // Scrolling up stops following; scrolling back to the end resumes.
        let wheel = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        let (follow, sc) = (panel.follow.clone(), panel.scroll.clone());
        wheel.connect_scroll(move |_, _, dy| {
            if dy < 0.0 {
                follow.set(false);
            } else {
                let (follow, sc) = (follow.clone(), sc.clone());
                glib::idle_add_local_once(move || {
                    let a = sc.vadjustment();
                    if a.value() + a.page_size() >= a.upper() - 4.0 {
                        follow.set(true);
                    }
                });
            }
            glib::Propagation::Proceed
        });
        panel.scroll.add_controller(wheel);
        let p = Rc::downgrade(&panel);
        search.connect_search_changed(move |_| {
            if let Some(p) = p.upgrade() {
                p.filter.changed(gtk::FilterChange::Different);
            }
        });
        let p = Rc::downgrade(&panel);
        panel.level.connect_selected_notify(move |_| {
            if let Some(p) = p.upgrade() {
                p.filter.changed(gtk::FilterChange::Different);
            }
        });
        let p = Rc::downgrade(&panel);
        panel.sources.connect_selected_notify(move |d| {
            if let Some(p) = p.upgrade()
                && let Some(spec) = p.spec(d.selected() as usize)
            {
                p.set_levels(&spec);
            }
        });
        let p = Rc::downgrade(&panel);
        play.connect_clicked(move |_| {
            if let Some(p) = p.upgrade() {
                start(p.sources.selected() as usize);
            }
        });
        let p = Rc::downgrade(&panel);
        stop.connect_clicked(move |_| {
            if let Some(p) = p.upgrade() {
                p.stop();
            }
        });
        let p = Rc::downgrade(&panel);
        pause.connect_toggled(move |b| {
            if let Some(p) = p.upgrade() {
                p.paused.set(b.is_active());
                if !b.is_active() {
                    p.flush();
                }
            }
        });
        let p = Rc::downgrade(&panel);
        clear.connect_clicked(move |_| {
            if let Some(p) = p.upgrade() {
                p.store.splice(0, p.store.n_items(), &[] as &[&str]);
                p.pending.borrow_mut().clear();
            }
        });
        panel
    }

    /// The streams the open project's extensions offer.
    pub fn set_sources(&self, specs: Vec<LogSpec>) {
        let names: Vec<&str> = specs.iter().map(|s| s.name.as_str()).collect();
        self.source_names.splice(0, self.source_names.n_items(), &names);
        self.status.set_text(if specs.is_empty() { "No logs for this folder" } else { "" });
        if let Some(first) = specs.first() {
            self.set_levels(first);
        }
        self.specs.replace(specs);
    }

    /// The level filter's choices for `spec`, keeping the choice made.
    fn set_levels(&self, spec: &LogSpec) {
        let re = regex::Regex::new(&spec.level_pattern).ok().filter(|_| !spec.levels.is_empty());
        let mut names = vec!["All levels".to_string()];
        if re.is_some() {
            names.extend(spec.levels.iter().skip(1).map(|l| format!("{l} and up")));
        }
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let picked = self.level.selected();
        self.level_names.splice(0, self.level_names.n_items(), &names);
        self.level.set_selected(if (picked as usize) < names.len() { picked } else { 0 });
        self.current.replace(re.map(|r| (r, spec.levels.clone())));
    }

    pub fn spec(&self, index: usize) -> Option<LogSpec> {
        self.specs.borrow().get(index).cloned()
    }

    pub fn stop(&self) {
        if let Some(p) = self.proc.take() {
            p.force_exit();
        }
        self.generation.set(self.generation.get() + 1);
        self.status.set_text("Stopped");
    }

    /// Starts `argv` in `cwd` as the stream for `spec`.
    pub fn start(self: &Rc<Self>, spec: &LogSpec, argv: &[String], cwd: &Path, label: &str) {
        self.stop();
        let generation = self.generation.get();
        self.set_levels(spec);
        self.store.splice(0, self.store.n_items(), &[] as &[&str]);

        let launcher = gio::SubprocessLauncher::new(gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_MERGE);
        launcher.set_cwd(cwd);
        let args: Vec<&std::ffi::OsStr> = argv.iter().map(std::ffi::OsStr::new).collect();
        let proc = match launcher.spawn(&args) {
            Ok(p) => p,
            Err(e) => {
                self.status.set_text(&format!("Could not start: {e}"));
                return;
            }
        };
        let Some(stdout) = proc.stdout_pipe() else { return };
        self.proc.replace(Some(proc));
        self.status.set_text(label);
        let reader = gio::DataInputStream::new(&stdout);
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            while let Ok(Some(line)) = reader.read_line_utf8_future(glib::Priority::LOW).await {
                let Some(p) = weak.upgrade() else { return };
                if p.generation.get() != generation {
                    return;
                }
                p.pending.borrow_mut().push(strip_ansi(line.trim_end_matches('\r')));
            }
            if let Some(p) = weak.upgrade()
                && p.generation.get() == generation
            {
                p.flush();
                p.proc.take();
                p.status.set_text("Ended");
            }
        });
        // New lines are shown in batches.
        let weak = Rc::downgrade(self);
        glib::timeout_add_local(std::time::Duration::from_millis(150), move || {
            let Some(p) = weak.upgrade() else { return glib::ControlFlow::Break };
            if p.generation.get() != generation {
                return glib::ControlFlow::Break;
            }
            if !p.paused.get() {
                p.flush();
            }
            glib::ControlFlow::Continue
        });
    }

    fn flush(&self) {
        let lines = std::mem::take(&mut *self.pending.borrow_mut());
        if lines.is_empty() {
            return;
        }
        let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
        self.store.splice(self.store.n_items(), 0, &refs);
        let n = self.store.n_items();
        if n > MAX_LINES {
            self.store.splice(0, n - MAX_LINES, &[] as &[&str]);
        }
        if self.follow.get() {
            let shown = self.view.model().map_or(0, |m| m.n_items());
            if shown > 0 {
                self.view.scroll_to(shown - 1, gtk::ListScrollFlags::NONE, None);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_and_ansi() {
        let re = regex::Regex::new(r"^\S+ \S+\s+\d+\s+\d+ ([VDIWEF]) ").unwrap();
        let levels: Vec<String> = ["V", "D", "I", "W", "E", "F"].map(String::from).to_vec();
        assert_eq!(level_of(&re, &levels, "12-10 14:02:11.123  1234  1250 W Flutter: careful"), Some(3));
        assert_eq!(level_of(&re, &levels, "--------- beginning of main"), None);
        assert_eq!(strip_ansi("\x1b[33mwarn\x1b[0m"), "warn");
    }
}
