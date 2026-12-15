// Callback fields are `RefCell<Option<Box<dyn Fn(..)>>>`; aliasing each one adds noise.
#![allow(clippy::type_complexity)]

mod calls;
mod colors;
mod conflicts;
mod dap;
mod debug;
mod diff;
mod document;
mod editing;
mod editor;
mod editor_git;
mod explorer;
mod extensions;
mod extensions_view;
mod file_icons;
mod folding;
mod git;
mod intel;
mod keymap;
mod linked;
mod logs;
mod lsp;
mod tasks;
mod markdown;
mod multicursor;
mod nav;
mod outline;
mod palette;
mod project_settings;
mod search;
mod runbar;
mod runnables;
mod scroll_lock;
mod settings;
mod settings_page;
mod smart_select;
mod terminal;
mod timeline;
mod view;
mod viewer;
mod update;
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
    wb.check_for_updates(false);
    WORKBENCH.with_borrow_mut(|w| *w = Some(wb.clone()));
    wb
}

/// Runs a login shell and returns its environment (NUL-separated pairs).
fn read_shell_env() -> Option<String> {
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/bash".into());
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let out = std::process::Command::new(&shell)
            .args(["-i", "-l", "-c", "printf '\\n__FERN_ENV__'; env -0"])
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output();
        let _ = tx.send(out);
    });
    let out = rx.recv_timeout(std::time::Duration::from_secs(4)).ok()?.ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    text.split_once("__FERN_ENV__").map(|(_, env)| env.to_string())
}

/// Started from the app grid, Fern does not get what your shell's startup
/// files add (PATH to flutter, bun, node…). It takes the environment of a
/// login shell, as VS Code does: from a cache made on the last launch, so
/// startup does not wait for the shell; the cache is refreshed in the
/// background for next time. Only the first launch waits.
fn import_shell_env() {
    if std::env::var_os("TERM").is_some() || std::env::var_os("FERN_SHELL_ENV").is_some() {
        return;
    }
    let cache = glib::user_cache_dir().join("fern").join("shell-env");
    let cached = std::fs::read_to_string(&cache).ok();
    let was_cached = cached.is_some();
    let env = cached.or_else(|| {
        let fresh = read_shell_env();
        if let Some(f) = &fresh {
            write_private(&cache, f);
        }
        fresh
    });
    let Some(env) = env else { return };
    const SKIP: [&str; 6] = ["TERM", "SHLVL", "PWD", "OLDPWD", "_", "PS1"];
    for pair in env.split('\0') {
        let Some((key, value)) = pair.split_once('=') else { continue };
        if key.is_empty() || SKIP.contains(&key) {
            continue;
        }
        if key == "PATH" || std::env::var_os(key).is_none() {
            // SAFETY: first thing in main; the only other thread (the shell
            // reader) is done or only waits on its child.
            unsafe { std::env::set_var(key, value) };
        }
    }
    // Children (terminals, servers) already have it: do not read it again.
    unsafe { std::env::set_var("FERN_SHELL_ENV", "1") };
    // Refresh the cache for the next launch; this thread never touches the
    // environment.
    if was_cached {
        std::thread::spawn(move || {
            if let Some(fresh) = read_shell_env() {
                write_private(&cache, &fresh);
            }
        });
    }
}

/// Writes a file only you can read: a shell's environment may hold tokens.
fn write_private(path: &std::path::Path, text: &str) {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path) {
        let _ = f.write_all(text.as_bytes());
    }
}

/// The Vulkan loader opens every installed driver to list the GPUs, and
/// lavapipe (software) and RADV (AMD) pull in LLVM, about 45 MB, even when
/// they drive nothing. Skips them for Fern's own window when they cannot be
/// needed; GTK falls back to GL if no Vulkan driver is left.
fn skip_unused_vulkan_drivers() -> bool {
    const VAR: &str = "VK_LOADER_DRIVERS_DISABLE";
    if std::env::var_os(VAR).is_some() {
        return false;
    }
    let amd = std::fs::read_dir("/sys/class/drm")
        .map(|d| d.flatten().any(|e| std::fs::read_to_string(e.path().join("device/vendor")).is_ok_and(|v| v.trim() == "0x1002")))
        .unwrap_or(false);
    unsafe { std::env::set_var(VAR, if amd { "*lvp*" } else { "*lvp*,*radeon*" }) };
    true
}

/// Once the window has its renderer, terminals and tasks get the usual drivers.
fn restore_vulkan_drivers(skipped: bool) {
    if skipped {
        unsafe { std::env::remove_var("VK_LOADER_DRIVERS_DISABLE") };
    }
}

fn main() -> glib::ExitCode {
    import_shell_env();
    let vk = skip_unused_vulkan_drivers();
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
        install_schemes();
        install_icons();
        gtk::Window::set_default_icon_name(APP_ID);
    });
    app.connect_activate(move |app| {
        let wb = workbench(app, true);
        wb.window.present();
        restore_vulkan_drivers(vk);
    });
    app.connect_open(move |app, files, _| {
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
        restore_vulkan_drivers(vk);
    });
    app.connect_shutdown(|_| {
        WORKBENCH.with_borrow_mut(|w| w.take());
    });
    app.run()
}

/// Puts the bundled editor color schemes where GtkSourceView finds them.
fn install_schemes() {
    let dir = glib::user_cache_dir().join("fern").join("styles");
    let path = dir.join("fern-dark.xml");
    let xml = include_str!("../data/styles/fern-dark.xml");
    if std::fs::read_to_string(&path).ok().as_deref() != Some(xml) {
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(&path, xml);
    }
    sourceview5::StyleSchemeManager::default().prepend_search_path(&dir.to_string_lossy());
}

/// Puts the bundled icons where the icon theme can find (and recolor) them.
fn install_icons() {
    let base = glib::user_cache_dir().join("fern").join("icons");
    let files = [
        ("hicolor/scalable/actions/fern-git-symbolic.svg", include_str!("../data/icons/fern-git-symbolic.svg")),
        ("hicolor/scalable/actions/fern-debug-symbolic.svg", include_str!("../data/icons/fern-debug-symbolic.svg")),
        ("hicolor/scalable/actions/fern-extensions-symbolic.svg", include_str!("../data/icons/fern-extensions-symbolic.svg")),
        ("hicolor/scalable/actions/fern-folder-symbolic.svg", include_str!("../data/icons/fern-folder-symbolic.svg")),
        ("hicolor/scalable/actions/fern-code-symbolic.svg", include_str!("../data/icons/fern-code-symbolic.svg")),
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
