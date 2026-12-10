//! Integrated terminals (VTE) in the bottom panel.

use adw::prelude::*;
use gtk::{gdk, gio, glib, pango};
use std::cell::{Cell, RefCell};
use std::path::Path;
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
        (0..self.view.n_pages())
            .filter_map(|i| self.view.nth_page(i).child().downcast::<vte4::Terminal>().ok())
            .collect()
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
        if let Some(page) = self.view.selected_page() {
            page.child().grab_focus();
        }
    }

    pub fn spawn(&self, cwd: Option<&Path>) {
        let term = vte4::Terminal::new();
        term.set_scrollback_lines(self.scrollback.get() as i64);
        term.set_scroll_on_keystroke(true);
        term.set_mouse_autohide(true);
        term.set_audible_bell(false);
        term.set_hexpand(true);
        term.set_vexpand(true);
        self.style(&term);

        let shell = Some(self.shell.borrow().clone())
            .filter(|s| !s.is_empty())
            .or_else(|| std::env::var("SHELL").ok())
            .unwrap_or_else(|| "/bin/bash".into());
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

        let name = Path::new(&shell).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let page = self.view.append(&term);
        page.set_title(&name);

        // Ctrl+Shift+C / Ctrl+Shift+V copy and paste, as in VS Code on Linux.
        let keys = gtk::EventControllerKey::new();
        keys.connect_key_pressed(|c, key, _, state| {
            let want = gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK;
            if !state.contains(want) {
                return glib::Propagation::Proceed;
            }
            let Some(t) = c.widget().and_downcast::<vte4::Terminal>() else { return glib::Propagation::Proceed };
            match key.to_lower() {
                gdk::Key::c => {
                    t.copy_clipboard_format(vte4::Format::Text);
                    glib::Propagation::Stop
                }
                gdk::Key::v => {
                    t.paste_clipboard();
                    glib::Propagation::Stop
                }
                _ => glib::Propagation::Proceed,
            }
        });
        term.add_controller(keys);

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
        page.set_icon(Some(&gio::ThemedIcon::new("utilities-terminal-symbolic")));
        let view = self.view.clone();
        term.connect_child_exited(move |t, _| {
            let page = view.page(t);
            view.close_page(&page);
        });
        self.view.set_selected_page(&page);
        term.grab_focus();
    }
}
