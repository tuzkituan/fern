// Callback fields are `RefCell<Option<Box<dyn Fn(..)>>>`; aliasing each one adds noise.
#![allow(clippy::type_complexity)]

mod diff;
mod document;
mod editing;
mod editor;
mod editor_git;
mod explorer;
mod folding;
mod git;
mod intel;
mod keymap;
mod lsp;
mod tasks;
mod markdown;
mod multicursor;
mod outline;
mod palette;
mod search;
mod scroll_lock;
mod settings;
mod settings_page;
mod terminal;
mod view;
mod window;

use adw::prelude::*;
use gtk::{gio, glib};
use std::cell::RefCell;
use std::rc::Rc;
use window::Workbench;

const APP_ID: &str = "io.github.tuzkituan.Fern";

thread_local! {
    static WORKBENCH: RefCell<Option<Rc<Workbench>>> = const { RefCell::new(None) };
}

fn workbench(app: &adw::Application, restore: bool) -> Rc<Workbench> {
    if let Some(wb) = WORKBENCH.with_borrow(|w| w.clone()) {
        return wb;
    }
    let wb = Workbench::new(app);
    wb.restore_session(restore);
    WORKBENCH.with_borrow_mut(|w| *w = Some(wb.clone()));
    wb
}

fn main() -> glib::ExitCode {
    let app = adw::Application::builder()
        .application_id(APP_ID)
        .flags(if std::env::var_os("FERN_NON_UNIQUE").is_some() {
            // Development aid: run beside an already open Fern instead of handing over to it.
            gio::ApplicationFlags::HANDLES_OPEN | gio::ApplicationFlags::NON_UNIQUE
        } else {
            gio::ApplicationFlags::HANDLES_OPEN
        })
        .build();
    app.connect_startup(|_| {
        sourceview5::init();
        install_icons();
        gtk::Window::set_default_icon_name(APP_ID);
    });
    app.connect_activate(|app| {
        let wb = workbench(app, true);
        wb.window.present();
    });
    app.connect_open(|app, files, _| {
        let wb = workbench(app, false);
        for f in files {
            let Some(path) = f.path() else { continue };
            if path.is_dir() {
                wb.open_folder(&path);
            } else if path.exists() {
                wb.open_file(&path);
            } else {
                // A new file: create it on first save.
                let e = wb.new_editor();
                e.set_path(&path);
            }
        }
        wb.window.present();
    });
    app.connect_shutdown(|_| {
        WORKBENCH.with_borrow_mut(|w| w.take());
    });
    app.run()
}

/// Puts the bundled icons where the icon theme can find (and recolor) them.
fn install_icons() {
    let base = glib::user_cache_dir().join("fern").join("icons");
    let files = [
        ("hicolor/scalable/actions/fern-git-symbolic.svg", include_str!("../data/icons/fern-git-symbolic.svg")),
        ("hicolor/scalable/actions/fern-folder-symbolic.svg", include_str!("../data/icons/fern-folder-symbolic.svg")),
        ("hicolor/scalable/apps/io.github.tuzkituan.Fern.svg", include_str!("../data/icons/io.github.tuzkituan.Fern.svg")),
    ];
    for (rel, svg) in files {
        let path = base.join(rel);
        if std::fs::read_to_string(&path).ok().as_deref() != Some(svg) {
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::write(&path, svg);
        }
    }
    if let Some(display) = gtk::gdk::Display::default() {
        gtk::IconTheme::for_display(&display).add_search_path(&base);
    }
}
