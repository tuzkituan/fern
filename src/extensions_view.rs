//! The Extensions view in the sidebar: every extension, what it adds, and
//! a switch to turn it off. New ones are folders dropped into the
//! extensions folder.

use crate::extensions::Extension;
use adw::prelude::*;
use std::rc::Rc;

pub struct ExtensionsView {
    pub widget: gtk::Box,
    list: gtk::ListBox,
}

/// "2 language servers · runner · 7 snippets"
pub fn summary(e: &Extension) -> String {
    let n = |count: usize, one: &str, many: &str| match count {
        0 => None,
        1 => Some(format!("1 {one}")),
        c => Some(format!("{c} {many}")),
    };
    [
        n(e.language_server.len(), "language server", "language servers"),
        n(e.formatter.len(), "formatter", "formatters"),
        n(e.runner.len(), "runner", "runners"),
        n(e.command.len(), "command", "commands"),
        n(e.log.len(), "log", "logs"),
        n(e.color.len(), "color format", "color formats"),
        n(e.debugger.len(), "debugger", "debuggers"),
        n(e.loaded_snippets.len(), "snippet", "snippets"),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ")
}

impl ExtensionsView {
    pub fn new() -> Rc<ExtensionsView> {
        let title = gtk::Label::builder().label("Extensions").xalign(0.0).hexpand(true).ellipsize(gtk::pango::EllipsizeMode::End).build();
        title.add_css_class("heading");
        let header = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        header.add_css_class("fern-sidebar-header");
        header.append(&title);
        for (icon, tip, action) in [
            ("list-add-symbolic", "New Extension", "win.new-extension"),
            ("view-refresh-symbolic", "Reload Extensions", "win.reload-extensions"),
            ("folder-open-symbolic", "Open Extensions Folder", "win.open-extensions-folder"),
            ("help-browser-symbolic", "Guide to Writing Extensions", "win.extension-guide"),
        ] {
            let b = gtk::Button::builder().icon_name(icon).tooltip_text(tip).action_name(action).build();
            b.add_css_class("flat");
            header.append(&b);
        }
        let list = gtk::ListBox::new();
        list.add_css_class("navigation-sidebar");
        list.set_selection_mode(gtk::SelectionMode::None);
        let scroll = gtk::ScrolledWindow::builder().child(&list).hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).build();
        let hint = gtk::Label::builder()
            .label("An extension is a folder with an extension.toml. Press + to make one, or drop one into the extensions folder and reload. Press ? for the guide.")
            .wrap(true)
            .xalign(0.0)
            .margin_start(14)
            .margin_end(14)
            .margin_top(8)
            .margin_bottom(10)
            .build();
        hint.add_css_class("dim-label");
        hint.add_css_class("caption");
        let widget = gtk::Box::new(gtk::Orientation::Vertical, 0);
        widget.append(&header);
        widget.append(&scroll);
        widget.append(&hint);
        Rc::new(ExtensionsView { widget, list })
    }

    /// Lists the extensions; `toggle(name, on)` runs when a switch flips.
    pub fn set(&self, exts: &[Extension], disabled: &[String], toggle: Rc<dyn Fn(String, bool)>) {
        self.list.remove_all();
        for e in exts {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            row.set_margin_top(4);
            row.set_margin_bottom(4);
            let text = gtk::Box::new(gtk::Orientation::Vertical, 1);
            text.set_hexpand(true);
            let name = gtk::Label::builder().label(&e.name).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).build();
            name.add_css_class("heading");
            text.append(&name);
            if !e.description.is_empty() {
                let d = gtk::Label::builder().label(&e.description).xalign(0.0).wrap(true).lines(3).ellipsize(gtk::pango::EllipsizeMode::End).build();
                d.add_css_class("caption");
                text.append(&d);
            }
            let origin = if e.dir.is_some() { "your extension" } else { "built in" };
            let meta = gtk::Label::builder().label(format!("{} · {origin}", summary(e))).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).build();
            meta.add_css_class("dim-label");
            meta.add_css_class("caption");
            text.append(&meta);
            row.append(&text);
            let switch = gtk::Switch::builder().active(!disabled.contains(&e.name)).valign(gtk::Align::Center).build();
            switch.set_tooltip_text(Some("Enable or disable"));
            let t = toggle.clone();
            let n = e.name.clone();
            switch.connect_state_set(move |_, on| {
                t(n.clone(), on);
                gtk::glib::Propagation::Proceed
            });
            row.append(&switch);
            self.list.append(&row);
        }
    }
}
