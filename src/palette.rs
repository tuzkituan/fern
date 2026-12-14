//! Quick open (Ctrl+P), command palette (`>` prefix), go to line (`:`), and
//! the symbol pickers (`@` this file, `#` workspace).

use adw::prelude::*;
use gtk::glib;
use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher};
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

pub struct Command {
    pub title: &'static str,
    /// Window action name, without the "win." prefix.
    pub action: &'static str,
}

enum Item {
    File(String),
    Folder(String),
    Command(&'static str),
    /// An extension's command, by title.
    Extension(String),
    Line(i32, i32),
}

pub struct Callbacks {
    pub open_file: Box<dyn Fn(&str)>,
    pub reveal_folder: Box<dyn Fn(&str)>,
    pub goto_line: Box<dyn Fn(i32, i32)>,
}

fn row(title: &str, subtitle: &str, icon: Option<&gtk::gio::Icon>) -> gtk::ListBoxRow {
    row_with_keys(title, subtitle, icon, "")
}

fn row_with_keys(title: &str, subtitle: &str, icon: Option<&gtk::gio::Icon>, keys: &str) -> gtk::ListBoxRow {
    let hbox = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    hbox.set_margin_top(4);
    hbox.set_margin_bottom(4);
    hbox.set_margin_start(6);
    hbox.set_margin_end(6);
    if let Some(icon) = icon {
        hbox.append(&gtk::Image::from_gicon(icon));
    }
    let t = gtk::Label::builder().label(title).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).build();
    hbox.append(&t);
    let s = gtk::Label::builder()
        .label(subtitle)
        .xalign(0.0)
        .hexpand(true)
        .ellipsize(gtk::pango::EllipsizeMode::Start)
        .build();
    s.add_css_class("dim-label");
    s.add_css_class("caption");
    hbox.append(&s);
    if !keys.is_empty() {
        let k = gtk::Label::new(Some(keys));
        k.add_css_class("fern-keys");
        hbox.append(&k);
    }
    gtk::ListBoxRow::builder().child(&hbox).build()
}

/// Closes the dialog when a click lands outside its content. A floating
/// dialog spans the window, its content in the middle, so the click is
/// checked against the content's bounds.
fn close_on_click_outside(dialog: &adw::Dialog, _window: &adw::ApplicationWindow) {
    let click = gtk::GestureClick::new();
    click.set_propagation_phase(gtk::PropagationPhase::Capture);
    let d = dialog.clone();
    click.connect_pressed(move |g, _, x, y| {
        let inside = d.child().and_then(|c| c.compute_bounds(&d)).is_none_or(|b| b.contains_point(&gtk::graphene::Point::new(x as f32, y as f32)));
        if !inside {
            g.set_state(gtk::EventSequenceState::Claimed);
            d.close();
        }
    });
    dialog.add_controller(click);
}

fn accel_label(action: &str) -> String {
    crate::keymap::keys_for(action).map(|k| crate::keymap::label(&k)).unwrap_or_default()
}

pub fn show(
    window: &adw::ApplicationWindow,
    initial: &str,
    files: Rc<Vec<String>>,
    commands: &'static [Command],
    extension_commands: Vec<String>,
    callbacks: Callbacks,
) {
    let dialog = adw::Dialog::builder().content_width(640).content_height(440).build();
    let entry = gtk::SearchEntry::builder().text(initial).hexpand(true).build();
    entry.set_placeholder_text(Some("Search files by name  (> commands, : line, @ symbol, # workspace symbol)"));
    let list = gtk::ListBox::new();
    list.add_css_class("navigation-sidebar");
    let scrolled = gtk::ScrolledWindow::builder()
        .child(&list)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .build();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
    content.set_margin_top(12);
    content.set_margin_bottom(12);
    content.set_margin_start(12);
    content.set_margin_end(12);
    content.append(&entry);
    content.append(&scrolled);
    dialog.set_child(Some(&content));

    let items: Rc<RefCell<Vec<Item>>> = Rc::default();
    let matcher = Rc::new(RefCell::new(Matcher::new(Config::DEFAULT.match_paths())));

    let update = {
        let list = list.clone();
        let items = items.clone();
        let (dialog, window) = (dialog.clone(), window.clone());
        move |query: &str| {
            // `@` and `#` hand over to the symbol pickers, as in VS Code.
            let picker = match query {
                "@" => Some("goto-symbol"),
                "#" => Some("workspace-symbols"),
                _ => None,
            };
            if let Some(action) = picker {
                dialog.close();
                let window = window.clone();
                glib::idle_add_local_once(move || {
                    let _ = WidgetExt::activate_action(&window, &format!("win.{action}"), None);
                });
                return;
            }
            list.remove_all();
            let mut new_items = Vec::new();
            if let Some(q) = query.strip_prefix('>') {
                let titles: Vec<&str> = commands.iter().map(|c| c.title).chain(extension_commands.iter().map(String::as_str)).collect();
                let q = q.trim().to_lowercase();
                let picked: Vec<&str> = if q.is_empty() {
                    titles
                } else {
                    // Like VS Code: titles containing every word first, fuzzy matches only as a fallback.
                    let words: Vec<&str> = q.split_whitespace().collect();
                    let exact: Vec<&str> = titles.iter().copied().filter(|t| {
                        let t = t.to_lowercase();
                        words.iter().all(|w| t.contains(w))
                    }).collect();
                    if !exact.is_empty() {
                        exact
                    } else {
                        Pattern::parse(&q, CaseMatching::Ignore, Normalization::Smart)
                            .match_list(titles, &mut matcher.borrow_mut())
                            .into_iter()
                            .map(|(t, _)| t)
                            .collect()
                    }
                };
                for title in picked {
                    match commands.iter().find(|c| c.title == title) {
                        Some(c) => {
                            list.append(&row_with_keys(c.title, "", None, &accel_label(c.action)));
                            new_items.push(Item::Command(c.action));
                        }
                        None => {
                            list.append(&row(title, "", None));
                            new_items.push(Item::Extension(title.to_string()));
                        }
                    }
                }
            } else if let Some(q) = query.strip_prefix(':') {
                let mut parts = q.split(':').map(|p| p.trim().parse::<i32>().ok());
                if let Some(Some(line)) = parts.next() {
                    let col = parts.next().flatten().unwrap_or(1);
                    list.append(&row(&format!("Go to line {line}, column {col}"), "", None));
                    new_items.push(Item::Line(line - 1, col - 1));
                }
            } else {
                let picked: Vec<&String> = if query.trim().is_empty() {
                    files.iter().take(60).collect()
                } else {
                    Pattern::parse(query.trim(), CaseMatching::Smart, Normalization::Smart)
                        .match_list(files.iter(), &mut matcher.borrow_mut())
                        .into_iter()
                        .take(60)
                        .map(|(f, _)| f)
                        .collect()
                };
                for f in picked {
                    let folder = f.strip_suffix('/');
                    let p = Path::new(folder.unwrap_or(f));
                    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    let dir = p.parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
                    match folder {
                        Some(folder) => {
                            list.append(&row(&name, &dir, Some(&crate::explorer::folder_icon(p, false))));
                            new_items.push(Item::Folder(folder.to_string()));
                        }
                        None => {
                            list.append(&row(&name, &dir, Some(&crate::explorer::icon_for(p))));
                            new_items.push(Item::File(f.clone()));
                        }
                    }
                }
            }
            items.replace(new_items);
            list.select_row(list.row_at_index(0).as_ref());
        }
    };
    update(initial);
    let u = update.clone();
    entry.connect_search_changed(move |e| u(&e.text()));
    let d = dialog.clone();
    entry.connect_stop_search(move |_| {
        d.close();
    });

    let callbacks = Rc::new(callbacks);
    let activate = {
        let dialog = dialog.clone();
        let window = window.clone();
        move |index: i32| {
            let Some(item) = items.borrow_mut().drain(..).nth(index.max(0) as usize) else { return };
            dialog.close();
            match item {
                Item::File(f) => (callbacks.open_file)(&f),
                Item::Folder(f) => (callbacks.reveal_folder)(&f),
                Item::Command(action) => {
                    // Run after the dialog is gone so focus is back on the window.
                    let window = window.clone();
                    glib::idle_add_local_once(move || {
                        let _ = WidgetExt::activate_action(&window, &format!("win.{action}"), None);
                    });
                }
                Item::Extension(title) => {
                    let window = window.clone();
                    glib::idle_add_local_once(move || {
                        let _ = WidgetExt::activate_action(&window, "win.extension-command", Some(&title.to_variant()));
                    });
                }
                Item::Line(l, c) => (callbacks.goto_line)(l, c),
            }
        }
    };
    let a = activate.clone();
    let l = list.clone();
    entry.connect_activate(move |_| a(l.selected_row().map_or(0, |r| r.index())));
    list.connect_row_activated(move |_, r| activate(r.index()));

    let keys = gtk::EventControllerKey::new();
    let l = list.clone();
    let adj = scrolled.vadjustment();
    keys.connect_key_pressed(move |_, key, _, _| {
        let delta = match key {
            gtk::gdk::Key::Down => 1,
            gtk::gdk::Key::Up => -1,
            _ => return glib::Propagation::Proceed,
        };
        let cur = l.selected_row().map_or(0, |r| r.index());
        if let Some(row) = l.row_at_index((cur + delta).max(0)) {
            l.select_row(Some(&row));
            // Keep the selected row in view without moving focus off the entry.
            if let Some(b) = row.compute_bounds(&l) {
                let (y, h) = (b.y() as f64, b.height() as f64);
                if y < adj.value() {
                    adj.set_value(y);
                } else if y + h > adj.value() + adj.page_size() {
                    adj.set_value(y + h - adj.page_size());
                }
            }
        }
        glib::Propagation::Stop
    });
    entry.add_controller(keys);

    close_on_click_outside(&dialog, window);
    dialog.present(Some(window));
    // The dialog focuses the entry with everything selected; put the caret at
    // the end instead so a prefix like ":" survives typing.
    let e = entry.clone();
    glib::timeout_add_local_once(std::time::Duration::from_millis(60), move || {
        e.grab_focus();
        e.select_region(-1, -1);
    });
}

/// A fuzzy list picker (branches, symbols, recent folders, themes).
/// `on_pick` gets the index into `items`.
pub fn pick(
    window: &adw::ApplicationWindow,
    placeholder: &str,
    items: Vec<(String, String)>,
    on_pick: impl Fn(usize) + 'static,
) {
    let dialog = adw::Dialog::builder().content_width(560).content_height(400).build();
    let entry = gtk::SearchEntry::builder().placeholder_text(placeholder).hexpand(true).build();
    let list = gtk::ListBox::new();
    list.add_css_class("navigation-sidebar");
    let scrolled = gtk::ScrolledWindow::builder()
        .child(&list)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .build();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
    content.set_margin_top(12);
    content.set_margin_bottom(12);
    content.set_margin_start(12);
    content.set_margin_end(12);
    content.append(&entry);
    content.append(&scrolled);
    dialog.set_child(Some(&content));

    let shown: Rc<RefCell<Vec<usize>>> = Rc::default();
    let items = Rc::new(items);
    let update = {
        let list = list.clone();
        let shown = shown.clone();
        let items = items.clone();
        move |q: &str| {
            list.remove_all();
            let picked: Vec<usize> = if q.trim().is_empty() {
                (0..items.len()).collect()
            } else {
                let titles: Vec<(usize, &str)> = items.iter().enumerate().map(|(i, (t, _))| (i, t.as_str())).collect();
                let mut m = Matcher::new(Config::DEFAULT);
                let pattern = Pattern::parse(q.trim(), CaseMatching::Ignore, Normalization::Smart);
                let mut scored: Vec<(usize, u32)> = titles
                    .iter()
                    .filter_map(|(i, t)| {
                        let mut buf = Vec::new();
                        pattern.score(nucleo_matcher::Utf32Str::new(t, &mut buf), &mut m).map(|s| (*i, s))
                    })
                    .collect();
                scored.sort_by_key(|s| std::cmp::Reverse(s.1));
                scored.into_iter().map(|(i, _)| i).collect()
            };
            for &i in picked.iter().take(500) {
                list.append(&row(&items[i].0, &items[i].1, None));
            }
            shown.replace(picked);
            list.select_row(list.row_at_index(0).as_ref());
        }
    };
    update("");
    entry.connect_search_changed(move |e| update(&e.text()));
    let d = dialog.clone();
    entry.connect_stop_search(move |_| {
        d.close();
    });
    let on_pick = Rc::new(on_pick);
    let choose = {
        let dialog = dialog.clone();
        move |row: i32| {
            let Some(i) = shown.borrow().get(row.max(0) as usize).copied() else { return };
            dialog.close();
            on_pick(i);
        }
    };
    let c = choose.clone();
    let l = list.clone();
    entry.connect_activate(move |_| c(l.selected_row().map_or(0, |r| r.index())));
    list.connect_row_activated(move |_, r| choose(r.index()));
    let keys = gtk::EventControllerKey::new();
    let l = list.clone();
    keys.connect_key_pressed(move |_, key, _, _| {
        let delta = match key {
            gtk::gdk::Key::Down => 1,
            gtk::gdk::Key::Up => -1,
            _ => return glib::Propagation::Proceed,
        };
        let cur = l.selected_row().map_or(0, |r| r.index());
        if let Some(row) = l.row_at_index((cur + delta).max(0)) {
            l.select_row(Some(&row));
            row.grab_focus();
        }
        glib::Propagation::Stop
    });
    entry.add_controller(keys);
    close_on_click_outside(&dialog, window);
    dialog.present(Some(window));
    let e = entry.clone();
    glib::timeout_add_local_once(std::time::Duration::from_millis(60), move || {
        e.grab_focus();
    });
}

/// A picker whose results come from `search` as the query changes (for
/// workspace symbols). `search` gets the query and a callback to deliver
/// rows, which returns false for a reply to an older query. `on_pick` gets the index in
/// the last delivered rows.
pub fn pick_dynamic(
    window: &adw::ApplicationWindow,
    placeholder: &str,
    search: impl Fn(String, Rc<dyn Fn(Vec<(String, String)>) -> bool>) + 'static,
    on_pick: impl Fn(usize) + 'static,
) {
    let dialog = adw::Dialog::builder().content_width(620).content_height(420).build();
    let entry = gtk::SearchEntry::builder().placeholder_text(placeholder).hexpand(true).build();
    let list = gtk::ListBox::new();
    list.add_css_class("navigation-sidebar");
    let scrolled = gtk::ScrolledWindow::builder()
        .child(&list)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .build();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
    content.set_margin_top(12);
    content.set_margin_bottom(12);
    content.set_margin_start(12);
    content.set_margin_end(12);
    content.append(&entry);
    content.append(&scrolled);
    dialog.set_child(Some(&content));

    let generation = Rc::new(std::cell::Cell::new(0u32));
    let search = Rc::new(search);
    let timer: Rc<RefCell<Option<glib::SourceId>>> = Rc::default();
    let run = {
        let list = list.clone();
        let generation = generation.clone();
        move |q: String| {
            let g = generation.get() + 1;
            generation.set(g);
            let list = list.clone();
            let gen2 = generation.clone();
            search(
                q,
                Rc::new(move |rows: Vec<(String, String)>| {
                    if gen2.get() != g {
                        return false;
                    }
                    list.remove_all();
                    for (t, s) in rows.iter().take(500) {
                        list.append(&row(t, s, None));
                    }
                    list.select_row(list.row_at_index(0).as_ref());
                    true
                }),
            );
        }
    };
    let run = Rc::new(run);
    let r = run.clone();
    entry.connect_search_changed(move |e| {
        if let Some(id) = timer.take() {
            id.remove();
        }
        let q = e.text().to_string();
        let r = r.clone();
        let t = timer.clone();
        let id = glib::timeout_add_local_once(std::time::Duration::from_millis(150), move || {
            t.take();
            r(q);
        });
        timer.replace(Some(id));
    });
    let d = dialog.clone();
    entry.connect_stop_search(move |_| {
        d.close();
    });
    let on_pick = Rc::new(on_pick);
    let choose = {
        let dialog = dialog.clone();
        move |row: i32| {
            dialog.close();
            on_pick(row.max(0) as usize);
        }
    };
    let c = choose.clone();
    let l = list.clone();
    entry.connect_activate(move |_| {
        if let Some(r) = l.selected_row() {
            c(r.index());
        }
    });
    list.connect_row_activated(move |_, r| choose(r.index()));
    let keys = gtk::EventControllerKey::new();
    let l = list.clone();
    keys.connect_key_pressed(move |_, key, _, _| {
        let delta = match key {
            gtk::gdk::Key::Down => 1,
            gtk::gdk::Key::Up => -1,
            _ => return glib::Propagation::Proceed,
        };
        let cur = l.selected_row().map_or(0, |r| r.index());
        if let Some(row) = l.row_at_index((cur + delta).max(0)) {
            l.select_row(Some(&row));
        }
        glib::Propagation::Stop
    });
    entry.add_controller(keys);
    close_on_click_outside(&dialog, window);
    dialog.present(Some(window));
    let e = entry.clone();
    glib::timeout_add_local_once(std::time::Duration::from_millis(60), move || {
        e.grab_focus();
    });
}
