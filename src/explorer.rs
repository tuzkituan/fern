//! The Explorer sidebar: a lazily expanded file tree of the open folder.

use adw::prelude::*;
use gtk::{gio, glib};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};

pub struct Explorer {
    pub widget: gtk::Box,
    title: gtk::Label,
    stack: gtk::Stack,
    list: gtk::ListView,
    root: Rc<RefCell<Option<PathBuf>>>,
    tree: RefCell<Option<gtk::TreeListModel>>,
    /// Opens a file; `true` when it should stay open (double-click), not preview.
    pub on_open: RefCell<Option<Box<dyn Fn(PathBuf, bool)>>>,
    /// Called after files are created, renamed or deleted.
    pub on_changed: RefCell<Option<Box<dyn Fn()>>>,
    /// View File History for a file.
    pub on_history: RefCell<Option<Box<dyn Fn(PathBuf)>>>,
    exclude: Rc<RefCell<Vec<String>>>,
    header_buttons: RefCell<Vec<gtk::Button>>,
    /// git status letter per changed file (absolute path).
    git: Rc<RefCell<HashMap<PathBuf, char>>>,
    /// Rows on screen, so git colors can be updated without a rebuild.
    bound: Rc<RefCell<Vec<(glib::WeakRef<gtk::Box>, PathBuf)>>>,
}

fn dir_store(dir: &Path, exclude: &[String]) -> gio::ListStore {
    let mut entries: Vec<(bool, String, PathBuf)> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter(|e| !exclude.iter().any(|x| e.file_name() == x.as_str()))
                .map(|e| {
                    let p = e.path();
                    (p.is_dir(), e.file_name().to_string_lossy().to_lowercase(), p)
                })
                .collect()
        })
        .unwrap_or_default();
    entries.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let store = gio::ListStore::new::<gio::File>();
    for (_, _, p) in entries {
        store.append(&gio::File::for_path(p));
    }
    store
}

fn row_path(item: Option<glib::Object>) -> Option<PathBuf> {
    item?.downcast::<gtk::TreeListRow>().ok()?.item()?.downcast::<gio::File>().ok()?.path()
}

/// A bundled icon by its Material Icon Theme name.
fn bundled(id: &'static str) -> gio::Icon {
    thread_local! {
        static CACHE: RefCell<HashMap<&'static str, gio::Icon>> = RefCell::default();
    }
    CACHE.with_borrow_mut(|cache| {
        cache
            .entry(id)
            .or_insert_with(|| {
                let svg = crate::file_icons::SVGS.iter().find(|(n, _)| *n == id).map_or(&[][..], |(_, b)| *b);
                gio::BytesIcon::new(&glib::Bytes::from_static(svg)).upcast()
            })
            .clone()
    })
}

/// The icon name for a file called `name`: by whole name, then by its
/// longest known extension ("x.g.dart" tries "g.dart" before "dart").
pub fn file_icon_id(name: &str) -> &'static str {
    let name = name.to_lowercase();
    if let Some(id) = crate::file_icons::by_name(&name) {
        return id;
    }
    name.char_indices()
        .filter(|&(i, c)| c == '.' && i > 0)
        .find_map(|(i, _)| crate::file_icons::by_extension(&name[i + 1..]))
        .unwrap_or(crate::file_icons::FILE)
}

pub fn folder_icon(path: &Path, open: bool) -> gio::Icon {
    let name = path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    let (closed, opened) = crate::file_icons::folder(&name).unwrap_or(crate::file_icons::FOLDER);
    bundled(if open { opened } else { closed })
}

pub fn icon_for(path: &Path) -> gio::Icon {
    if path.is_dir() {
        return folder_icon(path, false);
    }
    bundled(file_icon_id(&path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()))
}

impl Explorer {
    pub fn new() -> Rc<Explorer> {
        let title = gtk::Label::builder().xalign(0.0).hexpand(true).ellipsize(gtk::pango::EllipsizeMode::End).build();
        title.add_css_class("heading");
        let header = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        header.add_css_class("fern-sidebar-header");
        header.append(&title);

        let list = // Not single_click_activate: it selects the row under the pointer, so the
        // selection could not follow the active file. A click opens it instead.
        gtk::ListView::builder().vexpand(true).build();
        list.add_css_class("navigation-sidebar");
        let scrolled = gtk::ScrolledWindow::builder()
            .child(&list)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .build();

        let open = gtk::Button::builder()
            .label("Open Folder")
            .action_name("win.open-folder")
            .halign(gtk::Align::Center)
            .build();
        open.add_css_class("pill");
        open.add_css_class("suggested-action");
        let empty = adw::StatusPage::builder()
            .icon_name("fern-folder-symbolic")
            .title("No Folder")
            .description("Open a folder to browse its files")
            .child(&open)
            .vexpand(true)
            .build();
        empty.add_css_class("compact");

        let stack = gtk::Stack::new();
        stack.add_named(&empty, Some("empty"));
        stack.add_named(&scrolled, Some("tree"));

        let widget = gtk::Box::new(gtk::Orientation::Vertical, 0);
        widget.append(&header);
        widget.append(&stack);

        let explorer = Rc::new(Explorer {
            widget,
            title: title.clone(),
            stack,
            list,
            root: Rc::default(),
            tree: RefCell::default(),
            on_open: RefCell::default(),
            on_changed: RefCell::default(),
            on_history: RefCell::default(),
            exclude: Rc::new(RefCell::new(vec![".git".into()])),
            header_buttons: RefCell::default(),
            git: Rc::default(),
            bound: Rc::default(),
        });
        title.set_label("Explorer");

        for (icon, tip, action) in [
            ("document-new-symbolic", "New File", "new-file"),
            ("folder-new-symbolic", "New Folder", "new-folder"),
            ("view-refresh-symbolic", "Refresh", "refresh"),
            ("view-restore-symbolic", "Collapse All", "collapse"),
        ] {
            let b = gtk::Button::builder().icon_name(icon).tooltip_text(tip).build();
            b.add_css_class("flat");
            let w = Rc::downgrade(&explorer);
            b.connect_clicked(move |_| {
                let Some(e) = w.upgrade() else { return };
                let Some(root) = e.root.borrow().clone() else { return };
                match action {
                    "refresh" => e.refresh(),
                    "collapse" => e.set_root(&root),
                    _ => e.run(action, e.selected_dir().unwrap_or(root)),
                }
            });
            b.set_visible(false);
            header.append(&b);
            explorer.header_buttons.borrow_mut().push(b);
        }

        explorer.setup_factory();
        explorer.setup_actions();
        let w = Rc::downgrade(&explorer);
        explorer.list.connect_activate(move |_, pos| {
            if let Some(e) = w.upgrade() {
                e.activate(pos);
            }
        });
        explorer
    }

    /// Opens the file at `pos` as a preview, or folds or unfolds the folder.
    fn activate(&self, pos: u32) {
        let Some(tree) = self.tree.borrow().clone() else { return };
        let Some(row) = tree.item(pos).and_downcast::<gtk::TreeListRow>() else { return };
        let Some(path) = row.item().and_downcast::<gio::File>().and_then(|f| f.path()) else { return };
        if path.is_dir() {
            row.set_expanded(!row.is_expanded());
        } else if let Some(cb) = &*self.on_open.borrow() {
            cb(path, false);
        }
    }

    fn setup_factory(self: &Rc<Self>) {
        let factory = gtk::SignalListItemFactory::new();
        let weak: Weak<Explorer> = Rc::downgrade(self);
        factory.connect_setup(move |_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().unwrap();
            let icon = gtk::Image::new();
            let label = gtk::Label::builder().xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::Middle).build();
            let hbox = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            hbox.append(&icon);
            hbox.append(&label);
            let letter = gtk::Label::builder().hexpand(true).halign(gtk::Align::End).build();
            letter.add_css_class("fern-git-letter");
            hbox.append(&letter);
            let expander = gtk::TreeExpander::new();
            expander.set_child(Some(&hbox));
            expander.set_indent_for_icon(true);
            item.set_child(Some(&expander));

            let click = gtk::GestureClick::builder().button(3).build();
            let item_weak = item.downgrade();
            let w = weak.clone();
            click.connect_pressed(move |g, _, x, y| {
                let (Some(e), Some(item)) = (w.upgrade(), item_weak.upgrade()) else { return };
                if let Some(path) = row_path(item.item()) {
                    e.context_menu(&g.widget().unwrap(), x, y, &path);
                }
            });
            expander.add_controller(click);

            let single = gtk::GestureClick::builder().button(1).build();
            let item_weak = item.downgrade();
            let w = weak.clone();
            single.connect_released(move |_, n, _, _| {
                if n == 1
                    && let (Some(e), Some(item)) = (w.upgrade(), item_weak.upgrade())
                {
                    e.activate(item.position());
                }
            });
            expander.add_controller(single);

            // Double-click keeps the file open instead of previewing it.
            let dbl = gtk::GestureClick::new();
            let item_weak = item.downgrade();
            let w = weak.clone();
            dbl.connect_pressed(move |_, n, _, _| {
                if n != 2 {
                    return;
                }
                let (Some(e), Some(item)) = (w.upgrade(), item_weak.upgrade()) else { return };
                if let Some(path) = row_path(item.item()).filter(|p| p.is_file())
                    && let Some(cb) = &*e.on_open.borrow() {
                        cb(path, true);
                    }
            });
            expander.add_controller(dbl);

            // Drag a row to the editor area to open it, or onto a folder to move it.
            let drag = gtk::DragSource::new();
            drag.set_actions(gtk::gdk::DragAction::COPY | gtk::gdk::DragAction::MOVE);
            let item_weak = item.downgrade();
            drag.connect_prepare(move |_, _, _| {
                let item = item_weak.upgrade()?;
                let file = item.item().and_downcast::<gtk::TreeListRow>()?.item().and_downcast::<gio::File>()?;
                let list = gtk::gdk::FileList::from_array(&[file]);
                Some(gtk::gdk::ContentProvider::for_value(&list.to_value()))
            });
            // A small name pill follows the pointer, like VS Code's drag label.
            let item_weak = item.downgrade();
            drag.connect_drag_begin(move |_, drag| {
                let name = item_weak
                    .upgrade()
                    .and_then(|i| row_path(i.item()))
                    .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
                    .unwrap_or_default();
                let pill = gtk::Label::new(Some(&name));
                pill.add_css_class("fern-drag-pill");
                gtk::DragIcon::for_drag(drag).set_child(Some(&pill));
                drag.set_hotspot(-12, -10);
            });
            expander.add_controller(drag);

            let drop = gtk::DropTarget::new(gtk::gdk::FileList::static_type(), gtk::gdk::DragAction::MOVE);
            let item_weak = item.downgrade();
            let w = weak.clone();
            drop.connect_drop(move |_, value, _, _| {
                let (Some(e), Some(item)) = (w.upgrade(), item_weak.upgrade()) else { return false };
                let Some(target) = row_path(item.item()) else { return false };
                let dir = if target.is_dir() { target } else { target.parent().map(Path::to_path_buf).unwrap_or(target) };
                let Ok(list) = value.get::<gtk::gdk::FileList>() else { return false };
                let sources: Vec<PathBuf> = list.files().iter().filter_map(|f| f.path()).collect();
                e.confirm_move(sources, dir);
                true
            });
            expander.add_controller(drop);
        });
        let git = self.git.clone();
        let bound = self.bound.clone();
        let root_cell = self.root_handle();
        factory.connect_bind(move |_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().unwrap();
            let row = item.item().and_downcast::<gtk::TreeListRow>().unwrap();
            let expander = item.child().and_downcast::<gtk::TreeExpander>().unwrap();
            expander.set_list_row(Some(&row));
            let hbox = expander.child().and_downcast::<gtk::Box>().unwrap();
            let icon = hbox.first_child().and_downcast::<gtk::Image>().unwrap();
            let label = icon.next_sibling().and_downcast::<gtk::Label>().unwrap();
            if let Some(path) = row.item().and_downcast::<gio::File>().and_then(|f| f.path()) {
                // Folders show their open icon while expanded.
                let old: Option<(glib::WeakRef<gtk::TreeListRow>, glib::SignalHandlerId)> = unsafe { icon.steal_data("fern-expanded") };
                if let Some((r, id)) = old
                    && let Some(r) = r.upgrade()
                {
                    r.disconnect(id);
                }
                if row.is_expandable() {
                    icon.set_from_gicon(&folder_icon(&path, row.is_expanded()));
                    let (i, p) = (icon.clone(), path.clone());
                    let id = row.connect_expanded_notify(move |r| i.set_from_gicon(&folder_icon(&p, r.is_expanded())));
                    unsafe { icon.set_data("fern-expanded", (row.downgrade(), id)) };
                } else {
                    icon.set_from_gicon(&icon_for(&path));
                }
                label.set_label(&path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
                let rel = root_cell.borrow().as_ref().and_then(|r| path.strip_prefix(r).ok().map(|p| p.to_path_buf()));
                let _ = rel;
                decorate(&hbox, &path, &git.borrow());
                let mut b = bound.borrow_mut();
                b.retain(|(w, _)| w.upgrade().is_some_and(|h| h != hbox));
                b.push((hbox.downgrade(), path));
            }
        });
        self.list.set_factory(Some(&factory));
    }

    pub fn root(&self) -> Option<PathBuf> {
        self.root.borrow().clone()
    }

    fn root_handle(&self) -> Rc<RefCell<Option<PathBuf>>> {
        self.root.clone()
    }

    pub fn set_exclude(&self, exclude: Vec<String>) {
        if *self.exclude.borrow() != exclude {
            self.exclude.replace(exclude);
            self.refresh();
        }
    }

    /// Colors changed files (and folders holding them) like VS Code.
    pub fn set_git(&self, changes: HashMap<PathBuf, char>) {
        self.git.replace(changes);
        let git = self.git.borrow();
        self.bound.borrow_mut().retain(|(w, path)| match w.upgrade() {
            Some(hbox) => {
                decorate(&hbox, path, &git);
                true
            }
            None => false,
        });
    }

    pub fn set_root(&self, root: &Path) {
        self.root.replace(Some(root.to_path_buf()));
        for b in self.header_buttons.borrow().iter() {
            b.set_visible(true);
        }
        self.title.set_label(
            &root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        );
        let exclude = self.exclude.clone();
        let top = dir_store(root, &self.exclude.borrow());
        let tree = gtk::TreeListModel::new(top, false, false, move |obj| {
            let path = obj.downcast_ref::<gio::File>()?.path()?;
            path.is_dir().then(|| dir_store(&path, &exclude.borrow()).upcast())
        });
        let selection = gtk::SingleSelection::builder().model(&tree).autoselect(false).can_unselect(true).build();
        selection.set_selected(gtk::INVALID_LIST_POSITION);
        self.list.set_model(Some(&selection));
        self.tree.replace(Some(tree));
        self.stack.set_visible_child_name("tree");
    }

    /// Rebuilds the tree, keeping expanded folders expanded.
    pub fn refresh(&self) {
        let Some(root) = self.root() else { return };
        let expanded: HashSet<PathBuf> = match &*self.tree.borrow() {
            Some(tree) => (0..tree.n_items())
                .filter_map(|i| tree.item(i).and_downcast::<gtk::TreeListRow>())
                .filter(|r| r.is_expanded())
                .filter_map(|r| r.item().and_downcast::<gio::File>()?.path())
                .collect(),
            None => HashSet::new(),
        };
        self.set_root(&root);
        let tree = self.tree.borrow().clone().unwrap();
        let mut i = 0;
        while i < tree.n_items() {
            if let Some(row) = tree.item(i).and_downcast::<gtk::TreeListRow>()
                && row.item().and_downcast::<gio::File>().and_then(|f| f.path()).is_some_and(|p| expanded.contains(&p)) {
                    row.set_expanded(true);
                }
            i += 1;
        }
    }

    /// Expands the folders down to `path`, then selects and scrolls to it;
    /// `focus` also moves the keyboard focus there.
    pub fn reveal(&self, path: &Path, focus: bool) {
        let (Some(root), Some(tree)) = (self.root(), self.tree.borrow().clone()) else { return };
        let Ok(rel) = path.strip_prefix(&root) else { return };
        let mut target = root;
        let mut pos = None;
        for part in rel.components() {
            target.push(part);
            // Children follow their parent, so search on from it.
            let from = pos.map_or(0, |p| p + 1);
            let Some(i) = (from..tree.n_items()).find(|&i| row_path(tree.item(i)).as_deref() == Some(target.as_path())) else { return };
            pos = Some(i);
            if target != path
                && let Some(row) = tree.item(i).and_downcast::<gtk::TreeListRow>()
            {
                row.set_expanded(true);
            }
        }
        if let Some(i) = pos {
            let flags = if focus { gtk::ListScrollFlags::SELECT | gtk::ListScrollFlags::FOCUS } else { gtk::ListScrollFlags::SELECT };
            self.list.scroll_to(i, flags, None);
        }
    }

    fn selected_dir(&self) -> Option<PathBuf> {
        let sel = self.list.model()?.downcast::<gtk::SingleSelection>().ok()?;
        let path = row_path(sel.selected_item())?;
        Some(if path.is_dir() { path } else { path.parent()?.to_path_buf() })
    }

    /// Moves files into `dir` after asking, like VS Code's explorer drag.
    fn confirm_move(self: &Rc<Self>, sources: Vec<PathBuf>, dir: PathBuf) {
        let sources: Vec<PathBuf> = sources
            .into_iter()
            .filter(|s| s.parent() != Some(dir.as_path()) && !dir.starts_with(s))
            .collect();
        if sources.is_empty() {
            return;
        }
        let names: Vec<String> = sources.iter().filter_map(|s| s.file_name().map(|n| n.to_string_lossy().into_owned())).collect();
        let dir_name = self
            .root()
            .and_then(|r| dir.strip_prefix(&r).ok().map(|p| p.display().to_string()))
            .filter(|p| !p.is_empty())
            .unwrap_or_else(|| dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
        let heading = if names.len() == 1 {
            format!("Move “{}” into “{dir_name}”?", names[0])
        } else {
            format!("Move {} items into “{dir_name}”?", names.len())
        };
        let dialog = adw::AlertDialog::new(Some(&heading), None);
        dialog.add_responses(&[("cancel", "Cancel"), ("move", "Move")]);
        dialog.set_response_appearance("move", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("move"));
        dialog.set_close_response("cancel");
        let w = Rc::downgrade(self);
        dialog.connect_response(None, move |_, resp| {
            let Some(e) = w.upgrade() else { return };
            if resp != "move" {
                return;
            }
            for src in &sources {
                let Some(name) = src.file_name() else { continue };
                let target = dir.join(name);
                if target.exists() {
                    toast(&e.widget, &format!("“{}” already exists there", name.to_string_lossy()));
                    continue;
                }
                if let Err(err) = std::fs::rename(src, &target) {
                    toast(&e.widget, &err.to_string());
                }
            }
            e.changed();
        });
        dialog.present(Some(&self.widget));
    }

    fn changed(&self) {
        self.refresh();
        if let Some(cb) = &*self.on_changed.borrow() {
            cb();
        }
    }

    fn setup_actions(self: &Rc<Self>) {
        let group = gio::SimpleActionGroup::new();
        for name in ["new-file", "new-folder", "rename", "delete", "copy-path", "copy-relative-path", "open-containing", "history"] {
            let action = gio::SimpleAction::new(name, Some(glib::VariantTy::STRING));
            let w = Rc::downgrade(self);
            action.connect_activate(move |_, param| {
                let (Some(e), Some(p)) = (w.upgrade(), param.and_then(|v| v.get::<String>())) else { return };
                e.run(name, PathBuf::from(p));
            });
            group.add_action(&action);
        }
        self.widget.insert_action_group("explorer", Some(&group));
    }

    fn context_menu(&self, widget: &gtk::Widget, x: f64, y: f64, path: &Path) {
        let menu = gio::Menu::new();
        let item = |label: &str, action: &str| {
            let i = gio::MenuItem::new(Some(label), None);
            i.set_action_and_target_value(Some(&format!("explorer.{action}")), Some(&path.to_string_lossy().to_variant()));
            i
        };
        let create = gio::Menu::new();
        create.append_item(&item("New File…", "new-file"));
        create.append_item(&item("New Folder…", "new-folder"));
        menu.append_section(None, &create);
        let edit = gio::Menu::new();
        edit.append_item(&item("Rename…", "rename"));
        edit.append_item(&item("Move to Trash", "delete"));
        menu.append_section(None, &edit);
        let other = gio::Menu::new();
        other.append_item(&item("Copy Path", "copy-path"));
        other.append_item(&item("Copy Relative Path", "copy-relative-path"));
        other.append_item(&item("Open Containing Folder", "open-containing"));
        menu.append_section(None, &other);
        if !path.is_dir() {
            let git = gio::Menu::new();
            git.append_item(&item("View File History", "history"));
            menu.append_section(None, &git);
        }

        let popover = gtk::PopoverMenu::from_model(Some(&menu));
        popover.set_parent(widget);
        popover.set_has_arrow(false);
        popover.set_halign(gtk::Align::Start);
        popover.set_pointing_to(Some(&gtk::gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        popover.connect_closed(|p| {
            let p = p.clone();
            glib::idle_add_local_once(move || p.unparent());
        });
        popover.popup();
    }

    fn run(self: &Rc<Self>, action: &str, path: PathBuf) {
        let dir = if path.is_dir() { path.clone() } else { path.parent().map(Path::to_path_buf).unwrap_or_default() };
        let w = Rc::downgrade(self);
        match action {
            "new-file" | "new-folder" => {
                let folder = action == "new-folder";
                let where_ = self
                    .root()
                    .and_then(|r| dir.strip_prefix(&r).ok().map(|p| p.display().to_string()))
                    .map(|p| if p.is_empty() { "In the folder root. Use / to create subfolders.".to_string() } else { format!("In {p}/. Use / to create subfolders.") });
                prompt(&self.widget, if folder { "New Folder" } else { "New File" }, where_.as_deref(), "", "Create", move |name| {
                    let Some(me) = w.upgrade() else { return };
                    let target = dir.join(&name);
                    let res = if folder {
                        std::fs::create_dir_all(&target)
                    } else {
                        if let Some(p) = target.parent() {
                            let _ = std::fs::create_dir_all(p);
                        }
                        std::fs::OpenOptions::new().write(true).create_new(true).open(&target).map(|_| ())
                    };
                    match res {
                        Ok(()) => {
                            me.changed();
                            if !folder
                                && let Some(cb) = &*me.on_open.borrow() {
                                    cb(target, true);
                                }
                        }
                        Err(e) => toast(&me.widget, &e.to_string()),
                    }
                });
            }
            "rename" => {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                prompt(&self.widget, "Rename", None, &name, "Rename", move |new| {
                    let Some(me) = w.upgrade() else { return };
                    let target = path.with_file_name(new);
                    match std::fs::rename(&path, &target) {
                        Ok(()) => me.changed(),
                        Err(e) => toast(&me.widget, &e.to_string()),
                    }
                });
            }
            "delete" => {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let dialog = adw::AlertDialog::new(Some(&format!("Move “{name}” to Trash?")), None);
                dialog.add_responses(&[("cancel", "Cancel"), ("trash", "Move to Trash")]);
                dialog.set_response_appearance("trash", adw::ResponseAppearance::Destructive);
                dialog.set_close_response("cancel");
                dialog.connect_response(None, move |_, resp| {
                    let Some(me) = w.upgrade() else { return };
                    if resp == "trash" {
                        match gio::File::for_path(&path).trash(None::<&gio::Cancellable>) {
                            Ok(()) => me.changed(),
                            Err(e) => toast(&me.widget, e.message()),
                        }
                    }
                });
                dialog.present(Some(&self.widget));
            }
            "copy-path" => self.widget.clipboard().set_text(&path.to_string_lossy()),
            "copy-relative-path" => {
                let root = self.root.borrow().clone();
                let rel = root.as_deref().and_then(|r| path.strip_prefix(r).ok()).unwrap_or(&path);
                self.widget.clipboard().set_text(&rel.to_string_lossy());
            }
            "history" => {
                if let Some(cb) = &*self.on_history.borrow() {
                    cb(path);
                }
            }
            "open-containing" => {
                let uri = gio::File::for_path(&dir).uri();
                let _ = gio::AppInfo::launch_default_for_uri(&uri, None::<&gio::AppLaunchContext>);
            }
            _ => {}
        }
    }
}

pub fn prompt(parent: &impl IsA<gtk::Widget>, heading: &str, body: Option<&str>, initial: &str, ok: &str, done: impl Fn(String) + 'static) {
    let entry = gtk::Entry::builder().text(initial).activates_default(true).build();
    let dialog = adw::AlertDialog::new(Some(heading), body);
    dialog.add_responses(&[("cancel", "Cancel"), ("ok", ok)]);
    dialog.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("ok"));
    dialog.set_close_response("cancel");
    dialog.set_extra_child(Some(&entry));
    let e = entry.clone();
    dialog.connect_response(None, move |_, resp| {
        let text = e.text().trim().to_string();
        if resp == "ok" && !text.is_empty() {
            done(text);
        }
    });
    dialog.present(Some(parent));
    // Select the name without its extension, like Files does.
    let stem = initial.rfind('.').filter(|&i| i > 0).unwrap_or(initial.len());
    entry.grab_focus();
    entry.select_region(0, stem as i32);
}

pub fn toast(widget: &impl IsA<gtk::Widget>, text: &str) {
    if let Some(overlay) = widget.ancestor(adw::ToastOverlay::static_type()).and_downcast::<adw::ToastOverlay>() {
        overlay.add_toast(adw::Toast::new(text));
    }
}

fn decorate(hbox: &gtk::Box, path: &Path, git: &HashMap<PathBuf, char>) {
    let Some(label) = hbox.first_child().and_then(|i| i.next_sibling()).and_downcast::<gtk::Label>() else { return };
    let Some(letter) = hbox.last_child().and_downcast::<gtk::Label>() else { return };
    for c in ["fern-git-added", "fern-git-modified", "fern-git-deleted", "fern-git-conflict", "fern-git-renamed"] {
        label.remove_css_class(c);
        letter.remove_css_class(c);
    }
    let status = git.get(path).copied().or_else(|| {
        // A folder takes the color of the changes inside it, without a letter.
        git.iter().find(|(p, _)| p.starts_with(path) && p.as_path() != path).map(|_| '•')
    });
    let class = match status {
        Some('A') | Some('U') => "fern-git-added",
        Some('D') => "fern-git-deleted",
        Some('!') => "fern-git-conflict",
        Some('R') => "fern-git-renamed",
        Some(_) => "fern-git-modified",
        None => {
            letter.set_label("");
            return;
        }
    };
    label.add_css_class(class);
    letter.add_css_class(class);
    letter.set_label(&status.map(|c| c.to_string()).unwrap_or_default());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_icons_by_name_then_longest_extension() {
        assert_eq!(file_icon_id("main.dart"), "dart");
        assert_eq!(file_icon_id("contacts.g.dart"), crate::file_icons::by_extension("g.dart").unwrap());
        assert_eq!(file_icon_id(".gitignore"), "git");
        assert_eq!(file_icon_id("Cargo.toml"), "rust");
        assert_eq!(file_icon_id("noext"), crate::file_icons::FILE);
    }
}
