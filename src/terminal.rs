//! Integrated terminals (VTE) in the bottom panel. A tab holds one or more
//! side-by-side terminals (Ctrl+Shift+5) and a find bar (Ctrl+F); URLs
//! and file:line:col links open on Ctrl+click. Tasks run in their own tab.

use adw::prelude::*;
use gtk::{gdk, gio, glib, pango};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use vte4::prelude::*;

pub struct Terminals {
    pub widget: gtk::Box,
    pub view: adw::TabView,
    font: RefCell<String>,
    shell: RefCell<String>,
    scrollback: Cell<u32>,
    dark: Cell<bool>,
    /// Editor theme background, so the terminal blends in.
    background: RefCell<Option<gdk::RGBA>>,
    /// The terminal that last had focus, for split and find.
    last: glib::WeakRef<vte4::Terminal>,
    /// Ctrl+click on a file link: (path, line, column), 1-based, 0 if absent.
    pub on_open: RefCell<Option<Rc<dyn Fn(PathBuf, u32, u32)>>>,
}

const PCRE2_CASELESS: u32 = 0x0000_0008;
const PCRE2_MULTILINE: u32 = 0x0000_0400;
const TAG_URL: &str = "url";
// Paths with a directory part, or any name followed by :line.
const URL_RE: &str = r#"(https?|file)://[^\s<>"'()\[\]]*[^\s<>"'()\[\].,;:!?]"#;
const PATH_RE: &str = r"(?:[\w.~-]*/)+[\w.-]*\w(?::\d+(?::\d+)?)?|[\w.-]*\w\.\w+:\d+(?::\d+)?";

/// "src/lib.rs:3:5" into the path and 1-based line and column (0 if absent).
pub fn split_location(link: &str) -> (&str, u32, u32) {
    let mut parts = link.rsplitn(3, ':').collect::<Vec<_>>();
    parts.reverse();
    let n = |s: &str| s.parse::<u32>().ok();
    match parts.as_slice() {
        [p, l, c] if n(l).is_some() && n(c).is_some() => (p, n(l).unwrap(), n(c).unwrap()),
        [p, l, c] if n(c).is_some() => (&link[..p.len() + 1 + l.len()], n(c).unwrap(), 0),
        [p, l] if n(l).is_some() => (p, n(l).unwrap(), 0),
        _ => (link, 0, 0),
    }
}

/// The terminals inside a widget tree.
fn collect(w: &gtk::Widget, out: &mut Vec<vte4::Terminal>) {
    if let Some(t) = w.downcast_ref::<vte4::Terminal>() {
        out.push(t.clone());
        return;
    }
    let mut c = w.first_child();
    while let Some(child) = c {
        collect(&child, out);
        c = child.next_sibling();
    }
}

/// The tab page box (find bar, then the terminals) around a terminal.
fn page_box(t: &vte4::Terminal) -> Option<gtk::Box> {
    t.ancestor(gtk::Box::static_type()).and_downcast()
}

/// Puts `new` where `old` sits (inside an adw::Bin or a gtk::Paned).
fn replace_child(old: &gtk::Widget, new: Option<&gtk::Widget>) {
    let Some(parent) = old.parent() else { return };
    if let Some(bin) = parent.downcast_ref::<adw::Bin>() {
        bin.set_child(new);
    } else if let Some(p) = parent.downcast_ref::<gtk::Paned>() {
        if p.start_child().as_ref() == Some(old) {
            p.set_start_child(new);
        } else {
            p.set_end_child(new);
        }
    }
}

// Tango-ish palettes that sit well on Adwaita's light and dark backgrounds.
const DARK: [&str; 18] = [
    "#deddda", "#1e1e1e", "#241f31", "#c01c28", "#2ec27e", "#f5c211", "#1e78e4", "#9841bb", "#0ab9dc",
    "#c0bfbc", "#5e5c64", "#ed333b", "#57e389", "#f8e45c", "#51a1ff", "#c061cb", "#4fd2fd", "#f6f5f4",
];
const LIGHT: [&str; 18] = [
    "#241f31", "#fafafa", "#241f31", "#c01c28", "#26a269", "#a2734c", "#1a5fb4", "#813d9c", "#0e7b8c",
    "#c0bfbc", "#5e5c64", "#e01b24", "#2ec27e", "#986a44", "#1c71d8", "#9141ac", "#1093a8", "#f6f5f4",
];

impl Terminals {
    pub fn new() -> Rc<Terminals> {
        let view = adw::TabView::new();
        view.set_vexpand(true);
        // The tab strip only appears once there is more than one terminal.
        let bar = adw::TabBar::builder().view(&view).autohide(true).expand_tabs(false).build();
        let widget = gtk::Box::new(gtk::Orientation::Vertical, 0);
        widget.append(&bar);
        widget.append(&view);
        Rc::new(Terminals {
            widget,
            view,
            font: RefCell::new("Monospace 11".into()),
            shell: RefCell::default(),
            scrollback: Cell::new(10_000),
            dark: Cell::new(false),
            background: RefCell::default(),
            last: glib::WeakRef::new(),
            on_open: RefCell::default(),
        })
    }

    fn style(&self, term: &vte4::Terminal) {
        term.set_font(Some(&pango::FontDescription::from_string(&self.font.borrow())));
        let colors: Vec<gdk::RGBA> = (if self.dark.get() { DARK } else { LIGHT })
            .iter()
            .map(|c| gdk::RGBA::parse(*c).unwrap())
            .collect();
        let palette: Vec<&gdk::RGBA> = colors[2..].iter().collect();
        let bg = self.background.borrow().unwrap_or(colors[1]);
        term.set_colors(Some(&colors[0]), Some(&bg), &palette);
    }

    fn terminals(&self) -> Vec<vte4::Terminal> {
        let mut out = Vec::new();
        for i in 0..self.view.n_pages() {
            collect(&self.view.nth_page(i).child(), &mut out);
        }
        out
    }

    /// The focused terminal of the selected tab (or its first one).
    fn current(&self) -> Option<vte4::Terminal> {
        let page = self.view.selected_page()?.child();
        if let Some(t) = self.last.upgrade()
            && t.is_ancestor(&page) {
                return Some(t);
            }
        let mut all = Vec::new();
        collect(&page, &mut all);
        all.into_iter().next()
    }

    pub fn configure(&self, font: &str, shell: &str, scrollback: u32) {
        self.font.replace(font.to_string());
        self.shell.replace(shell.to_string());
        self.scrollback.set(scrollback);
        for t in self.terminals() {
            self.style(&t);
            t.set_scrollback_lines(scrollback as i64);
        }
    }

    pub fn set_dark(&self, dark: bool, background: Option<gdk::RGBA>) {
        self.dark.set(dark);
        self.background.replace(background);
        for t in self.terminals() {
            self.style(&t);
        }
    }

    pub fn focus(&self) {
        if let Some(t) = self.current() {
            t.grab_focus();
        }
    }

    /// A tab page: a hidden find bar above a holder for the terminals.
    fn new_page(self: &Rc<Self>, title: &str, icon: &str, term: &vte4::Terminal) -> adw::TabPage {
        let holder = adw::Bin::builder().child(term).vexpand(true).build();
        let page_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
        page_box.append(&self.find_bar());
        page_box.append(&holder);
        let page = self.view.append(&page_box);
        page.set_title(title);
        page.set_icon(Some(&gio::ThemedIcon::new(icon)));
        self.view.set_selected_page(&page);
        page
    }

    /// A debug adapter's runInTerminal: the program in a tab of its own.
    pub fn run_in_terminal(self: &Rc<Self>, title: &str, argv: &[String], cwd: &Path, env: &[String]) {
        let term = self.program_terminal_with_env(argv, cwd, env, |_| {});
        self.new_page(title, "fern-debug-symbolic", &term);
    }

    /// Removes a terminal; the tab closes with its last one.
    fn remove(&self, t: &vte4::Terminal) {
        let Some(parent) = t.parent() else { return };
        if let Some(paned) = parent.downcast_ref::<gtk::Paned>() {
            let other = if paned.start_child().as_ref() == Some(t.upcast_ref()) { paned.end_child() } else { paned.start_child() };
            paned.set_start_child(None::<&gtk::Widget>);
            paned.set_end_child(None::<&gtk::Widget>);
            replace_child(paned.upcast_ref(), other.as_ref());
            if let Some(o) = other {
                let mut left = Vec::new();
                collect(&o, &mut left);
                if let Some(first) = left.first() {
                    first.grab_focus();
                }
            }
        } else if let Some(pb) = page_box(t) {
            let page = self.view.page(&pb);
            self.view.close_page(&page);
        }
    }

    /// Ctrl+Shift+5: another shell beside the focused one.
    pub fn split(self: &Rc<Self>, cwd: Option<&Path>) {
        let Some(cur) = self.current() else {
            self.spawn(cwd);
            return;
        };
        // Start where the focused shell is, when it reports it (OSC 7).
        let dir = cur.current_directory_uri().and_then(|u| gio::File::for_uri(&u).path()).or_else(|| cwd.map(Path::to_path_buf));
        let term = self.shell_terminal(dir.as_deref());
        let paned = gtk::Paned::new(gtk::Orientation::Horizontal);
        paned.set_wide_handle(false);
        replace_child(cur.upcast_ref(), Some(paned.upcast_ref()));
        paned.set_start_child(Some(&cur));
        paned.set_end_child(Some(&term));
        let p = paned.clone();
        glib::idle_add_local_once(move || p.set_position(p.width() / 2));
        term.grab_focus();
    }

    pub fn spawn(self: &Rc<Self>, cwd: Option<&Path>) {
        let term = self.shell_terminal(cwd);
        let shell = self.shell_path();
        let name = Path::new(&shell).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        self.new_page(&name, "utilities-terminal-symbolic", &term);
        term.grab_focus();
    }

    fn shell_path(&self) -> String {
        Some(self.shell.borrow().clone())
            .filter(|s| !s.is_empty())
            .or_else(|| std::env::var("SHELL").ok())
            .unwrap_or_else(|| "/bin/bash".into())
    }

    /// A styled terminal with links, focus tracking and Ctrl+F.
    fn base_terminal(self: &Rc<Self>, cwd: Option<&Path>) -> vte4::Terminal {
        let term = vte4::Terminal::new();
        term.set_scrollback_lines(self.scrollback.get() as i64);
        term.set_mouse_autohide(true);
        term.set_audible_bell(false);
        term.set_hexpand(true);
        term.set_vexpand(true);
        self.style(&term);
        // Where relative links point.
        let base = cwd.map(Path::to_path_buf).unwrap_or_else(glib::home_dir);
        unsafe { term.set_data("fern-cwd", base) };

        for re in [URL_RE, PATH_RE] {
            if let Ok(r) = vte4::Regex::for_match(re, PCRE2_MULTILINE) {
                let tag = term.match_add_regex(&r, 0);
                term.match_set_cursor_name(tag, "pointer");
                if re == URL_RE {
                    unsafe { term.set_data(TAG_URL, tag) };
                }
            }
        }
        let click = gtk::GestureClick::new();
        let w = Rc::downgrade(self);
        click.connect_pressed(move |g, _, x, y| {
            let Some(t) = g.widget().and_downcast::<vte4::Terminal>() else { return };
            if !g.current_event_state().contains(gdk::ModifierType::CONTROL_MASK) {
                return;
            }
            let (Some(link), _) = t.check_match_at(x, y) else { return };
            let Some(me) = w.upgrade() else { return };
            if me.open_link(&t, &link) {
                g.set_state(gtk::EventSequenceState::Claimed);
            }
        });
        term.add_controller(click);

        let focus = gtk::EventControllerFocus::new();
        let w = Rc::downgrade(self);
        focus.connect_enter(move |c| {
            if let (Some(me), Some(t)) = (w.upgrade(), c.widget().and_downcast::<vte4::Terminal>()) {
                me.last.set(Some(&t));
            }
        });
        term.add_controller(focus);

        // Ctrl+F: find in this terminal (the editor's Ctrl+F skips terminals).
        // Ctrl+Shift+C / Ctrl+Shift+V copy and paste, as in VS Code on Linux;
        // caught before VTE, which would otherwise send them to the program.
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let w = Rc::downgrade(self);
        keys.connect_key_pressed(move |c, key, _, state| {
            let only_ctrl = state & (gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK | gdk::ModifierType::ALT_MASK)
                == gdk::ModifierType::CONTROL_MASK;
            if only_ctrl && key.to_lower() == gdk::Key::f {
                if let (Some(me), Some(t)) = (w.upgrade(), c.widget().and_downcast::<vte4::Terminal>()) {
                    me.last.set(Some(&t));
                    me.show_find(&t);
                }
                return glib::Propagation::Stop;
            }
            let ctrl_shift = state & (gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK | gdk::ModifierType::ALT_MASK)
                == gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK;
            if ctrl_shift {
                let Some(t) = c.widget().and_downcast::<vte4::Terminal>() else { return glib::Propagation::Proceed };
                match key.to_lower() {
                    gdk::Key::c => {
                        t.copy_clipboard_format(vte4::Format::Text);
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::v => {
                        t.paste_clipboard();
                        return glib::Propagation::Stop;
                    }
                    _ => {}
                }
            }
            glib::Propagation::Proceed
        });
        term.add_controller(keys);
        term
    }

    /// Opens a Ctrl+clicked link: URLs in the browser, files in Fern.
    fn open_link(&self, t: &vte4::Terminal, link: &str) -> bool {
        if link.contains("://") {
            gtk::UriLauncher::new(link).launch(t.root().and_downcast_ref::<gtk::Window>(), gio::Cancellable::NONE, |_| {});
            return true;
        }
        let (path, line, col) = split_location(link);
        let path = if let Some(rest) = path.strip_prefix("~/") { glib::home_dir().join(rest) } else { PathBuf::from(path) };
        let candidates: Vec<PathBuf> = if path.is_absolute() {
            vec![path]
        } else {
            let shell_dir = t.current_directory_uri().and_then(|u| gio::File::for_uri(&u).path());
            let base: Option<PathBuf> = unsafe { t.data::<PathBuf>("fern-cwd").map(|p| p.as_ref().clone()) };
            shell_dir.into_iter().chain(base).map(|d| d.join(&path)).collect()
        };
        let Some(found) = candidates.into_iter().find(|p| p.is_file()) else { return false };
        if let Some(cb) = self.on_open.borrow().clone() {
            cb(found, line, col);
        }
        true
    }

    fn find_bar(self: &Rc<Self>) -> gtk::Box {
        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        bar.add_css_class("fern-term-find");
        bar.set_halign(gtk::Align::End);
        bar.set_visible(false);
        let entry = gtk::SearchEntry::builder().placeholder_text("Find").width_chars(24).build();
        bar.append(&entry);
        let button = |icon: &str, tip: &str| {
            let b = gtk::Button::from_icon_name(icon);
            b.add_css_class("flat");
            b.set_tooltip_text(Some(tip));
            bar.append(&b);
            b
        };
        let prev = button("go-up-symbolic", "Previous Match (Enter)");
        let next = button("go-down-symbolic", "Next Match (Shift+Enter)");
        let close = button("window-close-symbolic", "Close (Escape)");
        let w = Rc::downgrade(self);
        entry.connect_search_changed(move |e| {
            let Some(t) = w.upgrade().and_then(|me| me.current()) else { return };
            let text = e.text();
            if text.is_empty() {
                t.search_set_regex(None, 0);
                return;
            }
            let pattern = glib::Regex::escape_string(&text);
            if let Ok(re) = vte4::Regex::for_search(&pattern, PCRE2_CASELESS | PCRE2_MULTILINE) {
                t.search_set_regex(Some(&re), 0);
                t.search_set_wrap_around(true);
                // From the bottom up, as VS Code's terminal searches.
                t.unselect_all();
                t.search_find_previous();
            }
        });
        let w = Rc::downgrade(self);
        let step = move |up: bool| {
            if let Some(t) = w.upgrade().and_then(|me| me.current()) {
                if up {
                    t.search_find_previous();
                } else {
                    t.search_find_next();
                }
            }
        };
        let s = step.clone();
        prev.connect_clicked(move |_| s(true));
        let s = step.clone();
        next.connect_clicked(move |_| s(false));
        let keys = gtk::EventControllerKey::new();
        let s = step.clone();
        let w = Rc::downgrade(self);
        let b = bar.clone();
        keys.connect_key_pressed(move |_, key, _, state| match key {
            gdk::Key::Return | gdk::Key::KP_Enter => {
                s(!state.contains(gdk::ModifierType::SHIFT_MASK));
                glib::Propagation::Stop
            }
            gdk::Key::Escape => {
                b.set_visible(false);
                if let Some(t) = w.upgrade().and_then(|me| me.current()) {
                    t.search_set_regex(None, 0);
                    t.grab_focus();
                }
                glib::Propagation::Stop
            }
            _ => glib::Propagation::Proceed,
        });
        entry.add_controller(keys);
        let w = Rc::downgrade(self);
        let b = bar.clone();
        close.connect_clicked(move |_| {
            b.set_visible(false);
            if let Some(t) = w.upgrade().and_then(|me| me.current()) {
                t.search_set_regex(None, 0);
                t.grab_focus();
            }
        });
        bar
    }

    fn show_find(&self, t: &vte4::Terminal) {
        let Some(bar) = page_box(t).and_then(|b| b.first_child()).and_downcast::<gtk::Box>() else { return };
        bar.set_visible(true);
        if let Some(entry) = bar.first_child().and_downcast::<gtk::SearchEntry>() {
            if let Some(sel) = t.text_selected(vte4::Format::Text).filter(|s| !s.is_empty() && !s.contains('\n')) {
                entry.set_text(&sel);
            }
            entry.grab_focus();
            entry.select_region(0, -1);
        }
    }

    /// Runs a task in its own tab: output shown as it comes, then `done`
    /// gets success and the whole output (for problem matchers).
    pub fn run_task(self: &Rc<Self>, label: &str, command: &str, cwd: &Path, done: impl Fn(bool, String) + 'static) {
        let term = self.base_terminal(Some(cwd));
        term.set_input_enabled(false);
        term.set_cursor_blink_mode(vte4::CursorBlinkMode::Off);
        let page = self.new_page(&format!("Task - {label}"), "system-run-symbolic", &term);
        page.set_loading(true);
        term.feed(format!("\x1b[1m> Executing task: {command} <\x1b[0m\r\n\r\n").as_bytes());

        let launcher = gio::SubprocessLauncher::new(gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_MERGE);
        launcher.set_cwd(cwd);
        for (k, v) in [("CARGO_TERM_COLOR", "always"), ("FORCE_COLOR", "1"), ("CLICOLOR_FORCE", "1"), ("TERM", "xterm-256color")] {
            launcher.setenv(k, v, true);
        }
        let proc = match launcher.spawn(&[std::ffi::OsStr::new("sh"), "-c".as_ref(), command.as_ref()]) {
            Ok(p) => p,
            Err(e) => {
                term.feed(format!("Could not start the task: {e}\r\n").as_bytes());
                page.set_loading(false);
                done(false, String::new());
                return;
            }
        };
        // Closing the tab stops the task.
        let p = proc.clone();
        term.connect_destroy(move |_| p.force_exit());
        let Some(stdout) = proc.stdout_pipe() else { return };
        let page = page.clone();
        glib::spawn_future_local(async move {
            let mut all = Vec::new();
            loop {
                match stdout.read_bytes_future(16 * 1024, glib::Priority::DEFAULT).await {
                    Ok(b) if !b.is_empty() => {
                        all.extend_from_slice(&b);
                        // Pipes send bare \n; a terminal needs \r\n.
                        let mut fed = Vec::with_capacity(b.len() + 64);
                        for &c in b.iter() {
                            if c == b'\n' {
                                fed.push(b'\r');
                            }
                            fed.push(c);
                        }
                        term.feed(&fed);
                    }
                    _ => break,
                }
            }
            let _ = proc.wait_future().await;
            let ok = proc.is_successful();
            let code = if proc.has_exited() { proc.exit_status() } else { -1 };
            term.feed(format!("\r\n\x1b[2m * The task finished (exit code {code}).\x1b[0m\r\n").as_bytes());
            page.set_loading(false);
            page.set_icon(Some(&gio::ThemedIcon::new(if ok { "object-select-symbolic" } else { "dialog-error-symbolic" })));
            done(ok, String::from_utf8_lossy(&all).into_owned());
        });
    }

    /// A terminal running one program (the Run panel), with links and find;
    /// `on_exit` gets its exit status.
    pub fn program_terminal(self: &Rc<Self>, argv: &[String], cwd: &Path, on_exit: impl Fn(i32) + 'static) -> vte4::Terminal {
        self.program_terminal_with_env(argv, cwd, &[], on_exit)
    }

    /// The same, with `NAME=value` entries added to the environment.
    fn program_terminal_with_env(self: &Rc<Self>, argv: &[String], cwd: &Path, env: &[String], on_exit: impl Fn(i32) + 'static) -> vte4::Terminal {
        let term = self.base_terminal(Some(cwd));
        term.set_scroll_on_keystroke(true);
        let args: Vec<&str> = argv.iter().map(String::as_str).collect();
        let env: Vec<&str> = env.iter().map(String::as_str).collect();
        term.spawn_async(
            vte4::PtyFlags::DEFAULT,
            Some(&cwd.to_string_lossy()),
            &args,
            &env,
            glib::SpawnFlags::SEARCH_PATH,
            || {},
            -1,
            None::<&gio::Cancellable>,
            |_| {},
        );
        term.connect_child_exited(move |_, status| on_exit(status));
        term
    }

    /// An interactive shell terminal.
    fn shell_terminal(self: &Rc<Self>, cwd: Option<&Path>) -> vte4::Terminal {
        let term = self.base_terminal(cwd);
        term.set_scroll_on_keystroke(true);
        let shell = self.shell_path();
        let home = glib::home_dir();
        let dir = cwd.unwrap_or(&home).to_string_lossy().into_owned();
        term.spawn_async(
            vte4::PtyFlags::DEFAULT,
            Some(&dir),
            &[&shell],
            &[],
            glib::SpawnFlags::DEFAULT,
            || {},
            -1,
            None::<&gio::Cancellable>,
            |_| {},
        );

        // Dropping files types their quoted paths, as VS Code's terminal does.
        let drop = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY | gdk::DragAction::MOVE);
        let t = term.clone();
        drop.connect_drop(move |_, value, _, _| {
            let Ok(list) = value.get::<gdk::FileList>() else { return false };
            let text = list
                .files()
                .iter()
                .filter_map(|f| f.path())
                .map(|p| format!("'{}'", p.to_string_lossy().replace('\'', "'\\''")))
                .collect::<Vec<_>>()
                .join(" ");
            t.feed_child(format!("{text} ").as_bytes());
            t.grab_focus();
            true
        });
        term.add_controller(drop);
        let w = Rc::downgrade(self);
        term.connect_child_exited(move |t, _| {
            if let Some(me) = w.upgrade() {
                me.remove(t);
            }
        });
        term
    }

    /// Closes the focused terminal (the tab goes with its last one).
    pub fn kill_current(&self) {
        if let Some(t) = self.current() {
            self.remove(&t);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_locations() {
        assert_eq!(split_location("src/lib.rs:3:5"), ("src/lib.rs", 3, 5));
        assert_eq!(split_location("src/lib.rs:3"), ("src/lib.rs", 3, 0));
        assert_eq!(split_location("./a/b.txt"), ("./a/b.txt", 0, 0));
        let re = regex::Regex::new(PATH_RE).unwrap();
        assert_eq!(re.find("error at src/lib.rs:3:5 here").unwrap().as_str(), "src/lib.rs:3:5");
        assert_eq!(re.find("see main.c:12").unwrap().as_str(), "main.c:12");
        assert!(re.find("just words, v1.2 here").is_none());
    }
}
