//! The Settings tab (Ctrl+,) and its Keyboard Shortcuts view, in the spirit
//! of VS Code's settings editor: searchable, applied as you change them.

use crate::keymap::{self, When};
use crate::palette::Command;
use crate::settings::Settings;
use adw::prelude::*;
use gtk::pango;
use std::cell::RefCell;
use std::rc::Rc;

pub type Change = Box<dyn FnOnce(&mut Settings)>;

pub struct SettingsPage {
    pub root: gtk::Box,
    pub search: gtk::SearchEntry,
    stack: gtk::Stack,
    switcher_settings: gtk::ToggleButton,
    switcher_keys: gtk::ToggleButton,
}

struct Searchable {
    rows: RefCell<Vec<(gtk::Widget, adw::PreferencesGroup, String)>>,
    groups: RefCell<Vec<adw::PreferencesGroup>>,
}

const WHITESPACE: [(&str, &str); 3] = [("none", "None"), ("trailing", "Trailing"), ("all", "All")];
const UPDATES: [(&str, &str); 3] = [("auto", "Install Automatically"), ("notify", "Only Notify"), ("off", "Off")];
const AUTO_SAVE: [(&str, &str); 3] = [("off", "Off"), ("after_delay", "After Delay"), ("focus_change", "On Focus Change")];

/// A language server as the Settings page lists it.
pub struct ServerInfo {
    pub name: String,
    pub languages: String,
    pub extension: String,
    pub found: bool,
    pub install: String,
}

impl SettingsPage {
    pub fn new(
        s: &Settings,
        commands: &'static [Command],
        servers: Vec<ServerInfo>,
        change: impl Fn(Change) + 'static,
        open_toml: impl Fn() + 'static,
    ) -> Rc<SettingsPage> {
        let change: Rc<dyn Fn(Change)> = Rc::new(change);
        let index = Rc::new(Searchable { rows: RefCell::default(), groups: RefCell::default() });

        let search = gtk::SearchEntry::builder().placeholder_text("Search settings").hexpand(true).build();
        let switcher_settings = gtk::ToggleButton::builder().label("Settings").active(true).build();
        let switcher_keys = gtk::ToggleButton::builder().label("Keyboard Shortcuts").group(&switcher_settings).build();
        let switcher = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        switcher.add_css_class("linked");
        switcher.append(&switcher_settings);
        switcher.append(&switcher_keys);
        let toml = gtk::Button::builder().icon_name("text-x-generic-symbolic").tooltip_text("Open settings.toml").build();
        toml.add_css_class("flat");
        toml.connect_clicked(move |_| open_toml());
        let top = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        top.append(&search);
        top.append(&switcher);
        top.append(&toml);

        // ---- settings ----
        let content = gtk::Box::new(gtk::Orientation::Vertical, 24);
        content.set_margin_top(12);
        content.set_margin_bottom(32);

        let group = |title: &str, description: Option<&str>| {
            let g = adw::PreferencesGroup::builder().title(title).build();
            if let Some(d) = description {
                g.set_description(Some(d));
            }
            content.append(&g);
            index.groups.borrow_mut().push(g.clone());
            g
        };
        let add = |g: &adw::PreferencesGroup, row: &gtk::Widget, title: &str, subtitle: &str| {
            g.add(row);
            index.rows.borrow_mut().push((row.clone(), g.clone(), format!("{} {} {}", g.title(), title, subtitle).to_lowercase()));
        };
        let switch = |g: &adw::PreferencesGroup, title: &str, subtitle: &str, value: bool, set: fn(&mut Settings, bool)| {
            let row = adw::SwitchRow::builder().title(title).subtitle(subtitle).active(value).build();
            let c = change.clone();
            row.connect_active_notify(move |r| {
                let v = r.is_active();
                c(Box::new(move |s| set(s, v)));
            });
            add(g, row.upcast_ref(), title, subtitle);
        };
        let spin = |g: &adw::PreferencesGroup, title: &str, subtitle: &str, value: u32, range: (f64, f64, f64), set: fn(&mut Settings, u32)| {
            let row = adw::SpinRow::with_range(range.0, range.1, range.2);
            row.set_title(title);
            row.set_subtitle(subtitle);
            row.set_value(value as f64);
            let c = change.clone();
            row.connect_value_notify(move |r| {
                let v = r.value() as u32;
                c(Box::new(move |s| set(s, v)));
            });
            add(g, row.upcast_ref(), title, subtitle);
        };
        let combo = |g: &adw::PreferencesGroup, title: &str, subtitle: &str, options: &[(&'static str, &'static str)], value: &str, set: fn(&mut Settings, String)| {
            let labels: Vec<&str> = options.iter().map(|(_, l)| *l).collect();
            let row = adw::ComboRow::builder().title(title).subtitle(subtitle).model(&gtk::StringList::new(&labels)).build();
            row.set_selected(options.iter().position(|(k, _)| *k == value).unwrap_or(0) as u32);
            let keys: Vec<&'static str> = options.iter().map(|(k, _)| *k).collect();
            let c = change.clone();
            row.connect_selected_notify(move |r| {
                let v = keys.get(r.selected() as usize).unwrap_or(&keys[0]).to_string();
                c(Box::new(move |s| set(s, v)));
            });
            add(g, row.upcast_ref(), title, subtitle);
        };
        // Each list offers only the schemes made for its mode (and those that don't say).
        // `dark` limits the list to that kind; None lists every theme.
        let scheme_row = |title: &str, subtitle: &str, dark: Option<bool>, value: &str, set: fn(&mut Settings, String)| {
            let ids: Vec<String> = sourceview5::StyleSchemeManager::default()
                .scheme_ids()
                .iter()
                .map(|s| s.to_string())
                .filter(|id| id == value || dark.is_none_or(|dark| crate::settings::scheme_is_dark(id).is_none_or(|d| d == dark)))
                .collect();
            let names: Vec<String> = ids
                .iter()
                .map(|id| {
                    let name = sourceview5::StyleSchemeManager::default().scheme(id).map(|s| s.name().to_string()).unwrap_or(id.clone());
                    // The full list says each theme's kind, as VS Code's does.
                    match (dark, crate::settings::theme_kind(id)) {
                        (None, kind) => format!("{name} ({kind})"),
                        _ => name,
                    }
                })
                .collect();
            let refs: Vec<&str> = names.iter().map(String::as_str).collect();
            let row = adw::ComboRow::builder().title(title).subtitle(subtitle).model(&gtk::StringList::new(&refs)).build();
            row.set_selected(ids.iter().position(|i| i == value).unwrap_or(0) as u32);
            let c = change.clone();
            row.connect_selected_notify(move |r| {
                if let Some(v) = ids.get(r.selected() as usize).cloned() {
                    c(Box::new(move |s| set(s, v)));
                }
            });
            row
        };
        let font = |g: &adw::PreferencesGroup, title: &str, subtitle: &str, value: &str, set: fn(&mut Settings, String)| {
            let button = gtk::FontDialogButton::new(Some(gtk::FontDialog::builder().title(title).build()));
            button.set_font_desc(&pango::FontDescription::from_string(value));
            button.set_valign(gtk::Align::Center);
            button.set_use_size(false);
            button.add_css_class("flat");
            button.add_css_class("fern-font-button");
            let c = change.clone();
            button.connect_font_desc_notify(move |b| {
                if let Some(d) = b.font_desc() {
                    let v = d.to_string();
                    c(Box::new(move |s| set(s, v)));
                }
            });
            let row = adw::ActionRow::builder().title(title).subtitle(subtitle).build();
            row.add_suffix(&button);
            add(g, row.upcast_ref(), title, subtitle);
        };
        // The interface font, with its size; reset goes back to the system's.
        let app_font = |g: &adw::PreferencesGroup, value: &str| {
            let (title, subtitle) = ("App Font", "Font of menus, sidebars and tabs");
            let button = gtk::FontDialogButton::new(Some(gtk::FontDialog::builder().title(title).build()));
            let shown = if value.is_empty() { crate::settings::system_font() } else { value.to_string() };
            button.set_font_desc(&pango::FontDescription::from_string(&shown));
            button.set_valign(gtk::Align::Center);
            button.add_css_class("flat");
            button.add_css_class("fern-font-button");
            let c = change.clone();
            button.connect_font_desc_notify(move |b| {
                if let Some(d) = b.font_desc() {
                    let v = d.to_string();
                    // Picking the system font itself keeps following it.
                    let v = if v == crate::settings::system_font() { String::new() } else { v };
                    c(Box::new(move |s| s.app_font = v));
                }
            });
            let reset = gtk::Button::builder().icon_name("edit-undo-symbolic").tooltip_text("Use the System Font").valign(gtk::Align::Center).build();
            reset.add_css_class("flat");
            let b = button.clone();
            reset.connect_clicked(move |_| b.set_font_desc(&pango::FontDescription::from_string(&crate::settings::system_font())));
            let row = adw::ActionRow::builder().title(title).subtitle(subtitle).build();
            row.add_suffix(&button);
            row.add_suffix(&reset);
            add(g, row.upcast_ref(), title, subtitle);
        };
        let entry = |g: &adw::PreferencesGroup, title: &str, subtitle: &str, value: &str, set: fn(&mut Settings, String)| {
            let row = adw::EntryRow::builder().title(format!("{title}{}", if subtitle.is_empty() { String::new() } else { format!(" ({subtitle})") })).text(value).show_apply_button(true).build();
            let c = change.clone();
            row.connect_apply(move |r| {
                let v = r.text().to_string();
                c(Box::new(move |s| set(s, v)));
            });
            add(g, row.upcast_ref(), title, subtitle);
        };

        let g = group("Appearance", None);
        let (title, subtitle) = ("Color Theme", "Colors of the editor and the interface; a dark theme makes the interface dark");
        let theme = scheme_row(title, subtitle, None, &s.color_theme, |s, v| s.color_theme = v);
        // Auto Detect picks one of its two themes instead, so it greys this out.
        theme.set_sensitive(!s.auto_detect_color_scheme);
        add(&g, theme.upcast_ref(), title, subtitle);
        // Auto Detect holds the two themes it switches between.
        let (title, subtitle) = ("Auto Detect Color Scheme", "Follow the system's light or dark mode");
        let auto = adw::ExpanderRow::builder()
            .title(title)
            .subtitle(subtitle)
            .show_enable_switch(true)
            .enable_expansion(s.auto_detect_color_scheme)
            .expanded(s.auto_detect_color_scheme)
            .build();
        auto.add_row(&scheme_row("Light Theme", "When the system is light", Some(false), &s.editor_scheme_light, |s, v| s.editor_scheme_light = v));
        auto.add_row(&scheme_row("Dark Theme", "When the system is dark", Some(true), &s.editor_scheme_dark, |s, v| s.editor_scheme_dark = v));
        let c = change.clone();
        auto.connect_enable_expansion_notify(move |r| {
            let v = r.enables_expansion();
            theme.set_sensitive(!v);
            c(Box::new(move |s| s.auto_detect_color_scheme = v));
        });
        add(&g, auto.upcast_ref(), title, "preferred light dark theme");
        app_font(&g, &s.app_font);

        let g = group("Editor", None);
        font(&g, "Font", "Family and size of editor text", &s.font, |s, v| s.font = v);
        spin(&g, "Tab Size", "Number of spaces a tab equals", s.tab_width, (1.0, 16.0, 1.0), |s, v| s.tab_width = v);
        switch(&g, "Insert Spaces", "Insert spaces when pressing Tab", s.insert_spaces, |s, v| s.insert_spaces = v);
        switch(&g, "Word Wrap", "Wrap long lines at the window edge (Alt+Z)", s.word_wrap, |s, v| s.word_wrap = v);
        switch(&g, "Minimap", "Show a scaled outline of the file", s.minimap, |s, v| s.minimap = v);
        switch(&g, "Line Numbers", "Show line numbers in the gutter", s.line_numbers, |s, v| s.line_numbers = v);
        switch(&g, "Highlight Current Line", "", s.highlight_current_line, |s, v| s.highlight_current_line = v);
        switch(&g, "Bracket Matching", "Highlight the matching bracket", s.bracket_matching, |s, v| s.bracket_matching = v);
        switch(&g, "Auto Close Brackets", "Type the closing bracket or quote for you", s.auto_close_brackets, |s, v| s.auto_close_brackets = v);
        switch(&g, "Bracket Pair Colors", "Color nested brackets by depth", s.bracket_pair_colors, |s, v| s.bracket_pair_colors = v);
        switch(&g, "Indent Guides", "Vertical lines at each indentation level", s.indent_guides, |s, v| s.indent_guides = v);
        switch(&g, "Sticky Scroll", "Keep the enclosing scopes visible at the top", s.sticky_scroll, |s, v| s.sticky_scroll = v);
        switch(&g, "Inlay Hints", "Show types and parameter names from the language server", s.inlay_hints, |s, v| s.inlay_hints = v);
        switch(&g, "Code Lens", "Show how many references each function and type has; click to list them", s.code_lens, |s, v| s.code_lens = v);
        switch(&g, "Color Swatches", "Show colors in the gutter; click one to pick a new color", s.color_swatches, |s, v| s.color_swatches = v);
        switch(&g, "Line Labels", "Labels language servers put at line ends, like which widget a bracket closes in Dart", s.line_labels, |s, v| s.line_labels = v);
        switch(&g, "Reload on Save", "Saving a file reloads the running program when it can, like Flutter's hot reload", s.reload_on_save, |s, v| s.reload_on_save = v);
        switch(&g, "Inline Blame", "Show who last changed the current line", s.inline_blame, |s, v| s.inline_blame = v);
        switch(&g, "Preview Tabs", "A single click opens a tab the next one replaces", s.preview_tabs, |s, v| s.preview_tabs = v);
        combo(&g, "Render Whitespace", "Draw spaces and tabs", &WHITESPACE, &s.render_whitespace, |s, v| s.render_whitespace = v);
        spin(&g, "Ruler", "Vertical line at this column, 0 hides it", s.ruler, (0.0, 200.0, 1.0), |s, v| s.ruler = v);

        let g = group("Files", None);
        combo(&g, "Auto Save", "Save edited files automatically", &AUTO_SAVE, &s.auto_save, |s, v| s.auto_save = v);
        spin(&g, "Auto Save Delay", "Milliseconds after the last edit", s.auto_save_delay_ms, (100.0, 10000.0, 100.0), |s, v| s.auto_save_delay_ms = v);
        switch(&g, "Format on Save", "Format with the project's formatter (Prettier, Biome) or the language server when saving", s.format_on_save, |s, v| s.format_on_save = v);
        entry(&g, "Code Actions on Save", "comma separated kinds, like source.fixAll.eslint, source.organizeImports", &s.code_actions_on_save.join(", "), |s, v| {
            s.code_actions_on_save = v.split(',').map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect();
        });
        switch(&g, "Trim Trailing Whitespace", "Remove trailing spaces when saving", s.trim_trailing_whitespace, |s, v| s.trim_trailing_whitespace = v);
        switch(&g, "Insert Final Newline", "End files with a newline when saving", s.insert_final_newline, |s, v| s.insert_final_newline = v);
        switch(&g, "Restore Session", "Reopen the last folder and files on start", s.restore_session, |s, v| s.restore_session = v);
        entry(&g, "Exclude", "comma separated names", &s.exclude.join(", "), |s, v| {
            s.exclude = v.split(',').map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect();
        });

        let g = group("Updates", None);
        combo(&g, "Updates", "On start, look for a new release of Fern and install it, or only say so", &UPDATES, &s.updates, |s, v| s.updates = v);

        let g = group("Terminal", None);
        font(&g, "Font", "Family and size of terminal text", &s.terminal_font, |s, v| s.terminal_font = v);
        entry(&g, "Shell", "empty uses $SHELL", &s.terminal_shell, |s, v| s.terminal_shell = v);
        spin(&g, "Scrollback", "Lines kept in each terminal", s.terminal_scrollback, (100.0, 1_000_000.0, 1000.0), |s, v| s.terminal_scrollback = v);

        let g = group(
            "Language Servers",
            Some("From extensions; a project's own copy in node_modules wins. To use another command for a language, set it under [lsp] in settings.toml."),
        );
        for server in servers {
            let row = adw::ActionRow::builder().title(&server.name).subtitle(format!("{} · {}", server.languages, server.extension)).build();
            if server.found {
                let icon = gtk::Image::from_icon_name("object-select-symbolic");
                icon.set_tooltip_text(Some("Installed"));
                icon.add_css_class("success");
                row.add_suffix(&icon);
            } else if !server.install.is_empty() {
                let b = gtk::Button::builder()
                    .label("Install")
                    .valign(gtk::Align::Center)
                    .tooltip_text(&server.install)
                    .action_name("win.install-server")
                    .action_target(&server.name.to_variant())
                    .build();
                row.add_suffix(&b);
            } else {
                let icon = gtk::Image::from_icon_name("dialog-warning-symbolic");
                icon.set_tooltip_text(Some("Not found on PATH"));
                icon.add_css_class("warning");
                row.add_suffix(&icon);
            }
            add(&g, row.upcast_ref(), &server.name, "language server");
        }
        let folder = gtk::Button::builder()
            .label("Open Extensions Folder")
            .halign(gtk::Align::Start)
            .margin_top(12)
            .action_name("win.open-extensions-folder")
            .build();
        g.add(&folder);

        let clamp = adw::Clamp::builder().maximum_size(760).child(&content).build();
        let settings_scroll = gtk::ScrolledWindow::builder().child(&clamp).vexpand(true).hscrollbar_policy(gtk::PolicyType::Never).build();

        // ---- keyboard shortcuts ----
        let keys_list = gtk::ListBox::new();
        keys_list.add_css_class("boxed-list");
        keys_list.set_selection_mode(gtk::SelectionMode::None);
        let key_rows: KeyRows = Rc::default();
        fill_keys(&keys_list, commands, &key_rows, &search);
        let keys_box = gtk::Box::new(gtk::Orientation::Vertical, 12);
        keys_box.set_margin_top(12);
        keys_box.set_margin_bottom(32);
        let note = gtk::Label::builder()
            .label("Fern uses VS Code's default keybindings. Ctrl+K starts a chord: press it, release, then press the second key. Click a command to change its keys; your changes go in keybindings.toml.")
            .wrap(true)
            .xalign(0.0)
            .build();
        note.add_css_class("dim-label");
        keys_box.append(&note);
        keys_box.append(&keys_list);
        let keys_clamp = adw::Clamp::builder().maximum_size(760).child(&keys_box).build();
        let keys_scroll = gtk::ScrolledWindow::builder().child(&keys_clamp).vexpand(true).hscrollbar_policy(gtk::PolicyType::Never).build();

        let stack = gtk::Stack::new();
        stack.add_named(&settings_scroll, Some("settings"));
        stack.add_named(&keys_scroll, Some("keys"));

        let header = adw::Clamp::builder().maximum_size(760).child(&top).build();
        header.set_margin_top(12);
        header.set_margin_bottom(6);
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.append(&header);
        root.append(&stack);
        root.add_css_class("fern-settings");
        for w in [&settings_scroll, &keys_scroll] {
            w.set_margin_start(12);
            w.set_margin_end(12);
        }
        header.set_margin_start(12);
        header.set_margin_end(12);

        let page = Rc::new(SettingsPage { root, search, stack, switcher_settings, switcher_keys });
        let st = page.stack.clone();
        let sr = page.search.clone();
        page.switcher_settings.connect_toggled(move |b| {
            if b.is_active() {
                st.set_visible_child_name("settings");
                sr.set_placeholder_text(Some("Search settings"));
                sr.set_text("");
            }
        });
        let st = page.stack.clone();
        let sr = page.search.clone();
        page.switcher_keys.connect_toggled(move |b| {
            if b.is_active() {
                st.set_visible_child_name("keys");
                sr.set_placeholder_text(Some("Search keybindings"));
                sr.set_text("");
            }
        });
        let stack = page.stack.clone();
        page.search.connect_search_changed(move |e| {
            let q = e.text().to_lowercase();
            if stack.visible_child_name().as_deref() == Some("keys") {
                for (row, text) in key_rows.borrow().iter() {
                    row.set_visible(q.is_empty() || q.split_whitespace().all(|w| text.contains(w)));
                }
                return;
            }
            for (row, _, text) in index.rows.borrow().iter() {
                row.set_visible(q.is_empty() || q.split_whitespace().all(|w| text.contains(w)));
            }
            for g in index.groups.borrow().iter() {
                let any = index.rows.borrow().iter().any(|(r, gg, _)| gg == g && r.is_visible());
                g.set_visible(any);
            }
        });
        page
    }

    pub fn show_shortcuts(&self) {
        self.switcher_keys.set_active(true);
        self.search.grab_focus();
    }

    pub fn show_settings(&self) {
        self.switcher_settings.set_active(true);
        self.search.grab_focus();
    }
}

type KeyRows = Rc<RefCell<Vec<(adw::ActionRow, String)>>>;

/// One row per binding in effect, then the commands without keys; a click
/// on a row asks for new keys.
fn fill_keys(list: &gtk::ListBox, commands: &'static [Command], rows: &KeyRows, search: &gtk::SearchEntry) {
    list.remove_all();
    rows.borrow_mut().clear();
    let title_of = |action: &str| commands.iter().find(|c| c.action == action).map(|c| c.title.to_string()).unwrap_or_else(|| humanize(action));
    let bound = keymap::bindings();
    let mut entries: Vec<(String, String, Option<When>)> = bound.iter().map(|b| (b.action.clone(), b.keys.clone(), Some(b.when))).collect();
    for c in commands {
        if !bound.iter().any(|b| b.action == c.action) {
            entries.push((c.action.to_string(), String::new(), None));
        }
    }
    for (action, keys, when) in entries {
        let title = title_of(&action);
        let when = match when {
            Some(When::Global) => "everywhere",
            Some(When::NotTerminal) => "not in terminal",
            Some(When::Editor) => "editor has focus",
            None => "no keys",
        };
        let changed = keymap::is_user(&action);
        let row = adw::ActionRow::builder()
            .title(&title)
            .subtitle(if changed { format!("{when} · changed") } else { when.to_string() })
            .activatable(true)
            .build();
        let k = gtk::Label::new(Some(&keymap::label(&keys)));
        k.add_css_class("fern-keys");
        row.add_suffix(&k);
        let text = format!("{title} {} {keys}", keymap::label(&keys)).to_lowercase();
        let (l, r, se) = (list.clone(), rows.clone(), search.clone());
        row.connect_activated(move |row| record_keys(row, &title, &action, l.clone(), commands, r.clone(), se.clone()));
        list.append(&row);
        rows.borrow_mut().push((row, text));
    }
}

/// Asks for a key press for `action`, VS Code's "Press desired key
/// combination", and saves it to keybindings.toml.
fn record_keys(row: &adw::ActionRow, title: &str, action: &str, list: gtk::ListBox, commands: &'static [Command], rows: KeyRows, search: gtk::SearchEntry) {
    let shown = gtk::Label::builder().label("Press the keys, then Save").build();
    shown.add_css_class("title-2");
    let dialog = adw::AlertDialog::builder().heading(title).extra_child(&shown).build();
    dialog.add_responses(&[("cancel", "Cancel"), ("remove", "Remove Keys"), ("reset", "Reset to Default"), ("save", "Save")]);
    dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
    dialog.set_response_appearance("remove", adw::ResponseAppearance::Destructive);
    dialog.set_response_enabled("save", false);
    dialog.set_response_enabled("reset", keymap::is_user(action));
    let recorded: Rc<RefCell<Option<String>>> = Rc::default();
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let (rec, label, d) = (recorded.clone(), shown.clone(), dialog.clone());
    keys.connect_key_pressed(move |c, keyval, keycode, state| {
        // Escape still cancels; a bare Enter still picks the default.
        if matches!(keyval, gtk::gdk::Key::Escape) || (matches!(keyval, gtk::gdk::Key::Return) && (state & gtk::gdk::ModifierType::CONTROL_MASK).is_empty()) {
            return gtk::glib::Propagation::Proceed;
        }
        if let Some(k) = keymap::stroke_keys(c, keyval, keycode, state) {
            label.set_label(&keymap::label(&k));
            rec.replace(Some(k));
            d.set_response_enabled("save", true);
            d.set_default_response(Some("save"));
        }
        gtk::glib::Propagation::Stop
    });
    dialog.add_controller(keys);
    keymap::set_recording(true);
    let action = action.to_string();
    dialog.connect_response(None, move |_, response| {
        keymap::set_recording(false);
        let result = match response {
            "save" => recorded.borrow().clone().map(|k| keymap::set_user(&action, Some(&k))),
            "remove" => Some(keymap::set_user(&action, Some(""))),
            "reset" => Some(keymap::set_user(&action, None)),
            _ => None,
        };
        if result.is_some() {
            fill_keys(&list, commands, &rows, &search);
            // The new rows follow the search still typed.
            search.emit_by_name::<()>("search-changed", &[]);
        }
    });
    dialog.present(Some(row));
}

fn humanize(action: &str) -> String {
    let mut s = action.replace('-', " ");
    if let Some(f) = s.get_mut(0..1) {
        f.make_ascii_uppercase();
    }
    s
}
