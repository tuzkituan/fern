//! Source Control: a thin layer over the `git` CLI plus the sidebar panel.

use adw::prelude::*;
use gtk::{gio, glib};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;

#[derive(Clone, Debug)]
pub struct Change {
    /// Path relative to the repository root.
    pub path: String,
    /// M, A, D, R, C, U (untracked) or ! (conflict).
    pub status: char,
}

#[derive(Clone, Debug, Default)]
pub struct Status {
    pub root: PathBuf,
    /// Commit id of HEAD, empty before the first commit.
    pub head: String,
    pub branch: String,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub staged: Vec<Change>,
    pub unstaged: Vec<Change>,
}

fn git(root: &Path) -> Command {
    let mut c = Command::new("git");
    c.arg("-C").arg(root).env("GIT_TERMINAL_PROMPT", "0").env("GIT_OPTIONAL_LOCKS", "0");
    // Nobody can answer an SSH prompt from here: fail fast instead of hanging.
    if std::env::var_os("GIT_SSH_COMMAND").is_none() {
        c.env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes -o ConnectTimeout=20");
    }
    c
}

pub fn run(root: &Path, args: &[&str]) -> Result<String, String> {
    run_full(root, args).map(|(out, _)| out)
}

/// Like `run`, but also returns stderr, where push and fetch report.
pub fn run_full(root: &Path, args: &[&str]) -> Result<(String, String), String> {
    let out = git(root).args(args).output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok((String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned()))
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        let err = err.trim();
        Err(err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or(err).to_string())
    }
}

pub fn toplevel(dir: &Path) -> Option<PathBuf> {
    run(dir, &["rev-parse", "--show-toplevel"]).ok().map(|s| PathBuf::from(s.trim()))
}

/// File contents at a revision spec such as `HEAD:path` or `:path` (index).
pub fn show(root: &Path, spec: &str) -> Option<String> {
    let out = git(root).args(["show", spec]).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

pub fn status(root: &Path) -> Result<Status, String> {
    let out = run(root, &["status", "--porcelain=v1", "-z", "-b", "--untracked-files=all"])?;
    let head = run(root, &["rev-parse", "HEAD"]).map(|s| s.trim().to_string()).unwrap_or_default();
    let mut st = Status { root: root.to_path_buf(), head, ..Default::default() };
    let mut parts = out.split('\0').filter(|s| !s.is_empty());
    while let Some(entry) = parts.next() {
        if let Some(head) = entry.strip_prefix("## ") {
            parse_branch(head, &mut st);
            continue;
        }
        if entry.len() < 4 {
            continue;
        }
        let (x, y) = (entry.as_bytes()[0] as char, entry.as_bytes()[1] as char);
        let path = entry[3..].to_string();
        if x == 'R' || x == 'C' {
            parts.next(); // the original path
        }
        let conflict = matches!((x, y), ('U', _) | (_, 'U') | ('A', 'A') | ('D', 'D'));
        if conflict {
            st.unstaged.push(Change { path, status: '!' });
        } else if x == '?' {
            st.unstaged.push(Change { path, status: 'U' });
        } else {
            if x != ' ' {
                st.staged.push(Change { path: path.clone(), status: x });
            }
            if y != ' ' {
                st.unstaged.push(Change { path, status: y });
            }
        }
    }
    Ok(st)
}

fn parse_branch(head: &str, st: &mut Status) {
    if let Some(b) = head.strip_prefix("No commits yet on ") {
        st.branch = b.to_string();
        return;
    }
    let (names, counts) = match head.find(" [") {
        Some(i) => (&head[..i], &head[i + 2..head.len().saturating_sub(1)]),
        None => (head, ""),
    };
    match names.split_once("...") {
        Some((b, up)) => {
            st.branch = b.to_string();
            st.upstream = Some(up.to_string());
        }
        None => st.branch = names.to_string(),
    }
    for part in counts.split(", ") {
        if let Some(n) = part.strip_prefix("ahead ") {
            st.ahead = n.parse().unwrap_or(0);
        } else if let Some(n) = part.strip_prefix("behind ") {
            st.behind = n.parse().unwrap_or(0);
        }
    }
}

pub fn branches(root: &Path) -> Vec<String> {
    run(root, &["branch", "--format=%(refname:short)"])
        .map(|s| s.lines().map(str::to_string).collect())
        .unwrap_or_default()
}

fn status_color(c: char) -> &'static str {
    match c {
        'A' | 'U' => "fern-git-added",
        'D' => "fern-git-deleted",
        '!' => "fern-git-conflict",
        'R' | 'C' => "fern-git-renamed",
        _ => "fern-git-modified",
    }
}

pub struct Callbacks {
    pub open_diff: Box<dyn Fn(&Path, &str, bool, char)>,
    pub open_file: Box<dyn Fn(PathBuf)>,
    pub changed: Box<dyn Fn(&Status)>,
    /// A long git command started (with a label) or finished (None).
    pub busy: Box<dyn Fn(Option<&str>)>,
}

pub struct ScmPanel {
    pub widget: gtk::Box,
    stack: gtk::Stack,
    message: gtk::TextView,
    commit: gtk::Button,
    list: gtk::ListBox,
    title: gtk::Label,
    workspace: RefCell<Option<PathBuf>>,
    pub status: RefCell<Option<Status>>,
    rows: RefCell<Vec<Option<(String, bool, char)>>>,
    busy: Cell<bool>,
    progress: gtk::ProgressBar,
    pulse: RefCell<Option<glib::SourceId>>,
    more: RefCell<Option<gtk::MenuButton>>,
    timer: RefCell<Option<glib::SourceId>>,
    pub callbacks: RefCell<Option<Callbacks>>,
    me: RefCell<std::rc::Weak<ScmPanel>>,
}

impl ScmPanel {
    pub fn new() -> Rc<ScmPanel> {
        let title = gtk::Label::builder().label("SOURCE CONTROL").xalign(0.0).hexpand(true).build();
        title.add_css_class("heading");
        let header = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        header.add_css_class("fern-sidebar-header");
        header.append(&title);

        let message = gtk::TextView::builder()
            .wrap_mode(gtk::WrapMode::WordChar)
            .accepts_tab(false)
            .top_margin(8)
            .bottom_margin(8)
            .left_margin(8)
            .right_margin(8)
            .build();
        message.add_css_class("fern-commit-message");
        let placeholder = gtk::Label::builder()
            .label("Message (Ctrl+Enter to commit)")
            .xalign(0.0)
            .yalign(0.0)
            .margin_start(9)
            .margin_top(8)
            .can_target(false)
            .build();
        placeholder.add_css_class("dim-label");
        let p = placeholder.clone();
        message.buffer().connect_changed(move |b| p.set_visible(b.char_count() == 0));
        let overlay = gtk::Overlay::builder().child(&message).build();
        overlay.add_overlay(&placeholder);
        let frame = gtk::Frame::builder().child(&overlay).height_request(64).build();

        let commit = gtk::Button::builder().build();
        let commit_content = adw::ButtonContent::builder().icon_name("object-select-symbolic").label("Commit").build();
        commit.set_child(Some(&commit_content));
        commit.add_css_class("suggested-action");

        let compose = gtk::Box::new(gtk::Orientation::Vertical, 6);
        compose.set_margin_start(10);
        compose.set_margin_end(10);
        compose.set_margin_bottom(6);
        compose.append(&frame);
        compose.append(&commit);

        let list = gtk::ListBox::new();
        list.add_css_class("navigation-sidebar");
        let scrolled = gtk::ScrolledWindow::builder()
            .child(&list)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .build();
        let repo = gtk::Box::new(gtk::Orientation::Vertical, 0);
        repo.append(&compose);
        repo.append(&scrolled);

        let init = gtk::Button::builder().label("Initialize Repository").halign(gtk::Align::Center).build();
        init.add_css_class("pill");
        init.add_css_class("suggested-action");
        let empty = adw::StatusPage::builder()
            .icon_name("fern-folder-symbolic")
            .title("No Repository")
            .description("The open folder is not a git repository")
            .child(&init)
            .vexpand(true)
            .build();
        empty.add_css_class("compact");
        let none = adw::StatusPage::builder()
            .icon_name("fern-folder-symbolic")
            .title("No Folder")
            .description("Open a folder to see its changes")
            .vexpand(true)
            .build();
        none.add_css_class("compact");

        let stack = gtk::Stack::new();
        stack.add_named(&none, Some("none"));
        stack.add_named(&empty, Some("empty"));
        stack.add_named(&repo, Some("repo"));

        let widget = gtk::Box::new(gtk::Orientation::Vertical, 4);
        widget.append(&header);
        // VS Code's thin running bar under the view title.
        // Floats over the top edge of the view, so showing it moves nothing.
        let progress = gtk::ProgressBar::builder()
            .visible(false)
            .pulse_step(0.12)
            .valign(gtk::Align::Start)
            .can_target(false)
            .build();
        progress.add_css_class("fern-progress");
        let body = gtk::Overlay::builder().child(&stack).vexpand(true).build();
        body.add_overlay(&progress);
        widget.append(&body);

        let panel = Rc::new(ScmPanel {
            widget,
            stack,
            message,
            commit,
            list,
            title,
            workspace: RefCell::default(),
            status: RefCell::default(),
            rows: RefCell::default(),
            busy: Cell::new(false),
            progress: progress.clone(),
            pulse: RefCell::default(),
            more: RefCell::default(),
            timer: RefCell::default(),
            callbacks: RefCell::default(),
            me: RefCell::default(),
        });
        panel.me.replace(Rc::downgrade(&panel));

        let refresh = gtk::Button::builder().icon_name("view-refresh-symbolic").tooltip_text("Refresh").build();
        refresh.add_css_class("flat");
        let w = Rc::downgrade(&panel);
        refresh.connect_clicked(move |_| {
            if let Some(p) = w.upgrade() {
                p.refresh();
            }
        });
        header.append(&refresh);

        let menu = gio::Menu::new();
        let sync = gio::Menu::new();
        for (label, action) in [("Pull", "pull"), ("Push", "push"), ("Fetch", "fetch")] {
            sync.append(Some(label), Some(&format!("scm.{action}")));
        }
        menu.append_section(None, &sync);
        let changes = gio::Menu::new();
        for (label, action) in [("Stage All Changes", "stage-all"), ("Unstage All Changes", "unstage-all"), ("Discard All Changes", "discard-all")] {
            changes.append(Some(label), Some(&format!("scm.{action}")));
        }
        menu.append_section(None, &changes);
        let more = gtk::MenuButton::builder().icon_name("view-more-symbolic").menu_model(&menu).tooltip_text("More Actions").build();
        more.add_css_class("flat");
        header.append(&more);
        panel.more.replace(Some(more.clone()));

        let group = gio::SimpleActionGroup::new();
        for name in ["pull", "push", "fetch", "stage-all", "unstage-all", "discard-all"] {
            let a = gio::SimpleAction::new(name, None);
            let w = Rc::downgrade(&panel);
            a.connect_activate(move |_, _| {
                if let Some(p) = w.upgrade() {
                    p.action(name);
                }
            });
            group.add_action(&a);
        }
        panel.widget.insert_action_group("scm", Some(&group));

        let w = Rc::downgrade(&panel);
        panel.commit.connect_clicked(move |_| {
            if let Some(p) = w.upgrade() {
                p.commit();
            }
        });
        let keys = gtk::EventControllerKey::new();
        let w = Rc::downgrade(&panel);
        keys.connect_key_pressed(move |_, key, _, state| {
            if key == gtk::gdk::Key::Return && state.contains(gtk::gdk::ModifierType::CONTROL_MASK) {
                if let Some(p) = w.upgrade() {
                    p.commit();
                }
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        panel.message.add_controller(keys);

        let w = Rc::downgrade(&panel);
        init.connect_clicked(move |_| {
            let Some(p) = w.upgrade() else { return };
            if let Some(ws) = p.workspace.borrow().clone() {
                p.spawn(ws, vec!["init".into()], None);
            }
        });

        let w = Rc::downgrade(&panel);
        panel.list.connect_row_activated(move |_, row| {
            let Some(p) = w.upgrade() else { return };
            let target = p.rows.borrow().get(row.index() as usize).cloned().flatten();
            let root = p.status.borrow().as_ref().map(|s| s.root.clone());
            if let (Some((path, staged, status)), Some(root), Some(cb)) = (target, root, &*p.callbacks.borrow()) {
                (cb.open_diff)(&root, &path, staged, status);
            }
        });
        panel
    }

    pub fn focus_message(&self) {
        self.message.grab_focus();
    }

    pub fn set_workspace(&self, path: &Path) {
        self.workspace.replace(Some(path.to_path_buf()));
        self.refresh();
    }

    /// Refreshes after a short delay, so bursts of saves cost one `git status`.
    pub fn schedule_refresh(self: &Rc<Self>) {
        if let Some(id) = self.timer.take() {
            id.remove();
        }
        let w = Rc::downgrade(self);
        let id = glib::timeout_add_local_once(std::time::Duration::from_millis(250), move || {
            if let Some(p) = w.upgrade() {
                p.timer.take();
                p.refresh();
            }
        });
        self.timer.replace(Some(id));
    }

    pub fn refresh(&self) {
        let Some(ws) = self.workspace.borrow().clone() else {
            self.stack.set_visible_child_name("none");
            return;
        };
        let list = self.list.clone();
        let stack = self.stack.clone();
        let this = self.weak();
        glib::spawn_future_local(async move {
            let st = gio::spawn_blocking(move || toplevel(&ws).map(|root| status(&root))).await.ok().flatten();
            let Some(p) = this.upgrade() else { return };
            match st {
                Some(Ok(st)) => {
                    stack.set_visible_child_name("repo");
                    p.render(&list, &st);
                    if let Some(cb) = &*p.callbacks.borrow() {
                        (cb.changed)(&st);
                    }
                    p.status.replace(Some(st));
                }
                _ => {
                    stack.set_visible_child_name("empty");
                    p.status.replace(None);
                    if let Some(cb) = &*p.callbacks.borrow() {
                        (cb.changed)(&Status::default());
                    }
                }
            }
        });
    }

    fn weak(&self) -> std::rc::Weak<ScmPanel> {
        self.me.borrow().clone()
    }

    fn render(&self, list: &gtk::ListBox, st: &Status) {
        list.remove_all();
        let mut rows = Vec::new();
        let branch = if st.branch.is_empty() { "HEAD".to_string() } else { st.branch.clone() };
        self.commit.set_tooltip_text(Some(&format!("Commit to “{branch}”")));
        self.title.set_label("SOURCE CONTROL");
        for (staged, changes, title) in [(true, &st.staged, "Staged Changes"), (false, &st.unstaged, "Changes")] {
            if changes.is_empty() && (staged || !st.staged.is_empty()) {
                continue;
            }
            list.append(&self.section(title, changes.len(), staged));
            rows.push(None);
            for c in changes {
                list.append(&self.change_row(c, staged));
                rows.push(Some((c.path.clone(), staged, c.status)));
            }
        }
        self.rows.replace(rows);
    }

    fn section(&self, title: &str, count: usize, staged: bool) -> gtk::ListBoxRow {
        let hbox = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        let label = gtk::Label::builder().label(title).xalign(0.0).hexpand(true).build();
        label.add_css_class("heading");
        label.add_css_class("caption");
        hbox.append(&label);
        let actions: &[(&str, &str, &str)] = if staged {
            &[("list-remove-symbolic", "Unstage All Changes", "scm.unstage-all")]
        } else {
            &[("edit-undo-symbolic", "Discard All Changes", "scm.discard-all"), ("list-add-symbolic", "Stage All Changes", "scm.stage-all")]
        };
        for (icon, tip, action) in actions {
            let b = gtk::Button::builder().icon_name(*icon).tooltip_text(*tip).action_name(*action).build();
            b.add_css_class("flat");
            b.add_css_class("fern-row-button");
            hbox.append(&b);
        }
        let badge = gtk::Label::builder().label(count.to_string()).valign(gtk::Align::Center).build();
        badge.add_css_class("fern-count");
        hbox.append(&badge);
        gtk::ListBoxRow::builder().child(&hbox).activatable(false).selectable(false).build()
    }

    fn change_row(&self, c: &Change, staged: bool) -> gtk::ListBoxRow {
        let p = Path::new(&c.path);
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let dir = p.parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
        let hbox = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        hbox.set_margin_start(6);
        hbox.append(&gtk::Image::from_gicon(&crate::explorer::icon_for(p)));
        let n = gtk::Label::builder().label(&name).xalign(0.0).build();
        if c.status == 'D' {
            n.add_css_class("fern-strike");
        }
        hbox.append(&n);
        let d = gtk::Label::builder().label(&dir).xalign(0.0).hexpand(true).ellipsize(gtk::pango::EllipsizeMode::Start).build();
        d.add_css_class("dim-label");
        d.add_css_class("caption");
        hbox.append(&d);

        let root = self.status.borrow().as_ref().map(|s| s.root.clone()).or_else(|| self.workspace.borrow().clone()).unwrap_or_default();
        let abs = root.join(&c.path);
        let mut buttons: Vec<(&str, &str, &str)> = vec![("document-open-symbolic", "Open File", "open")];
        if staged {
            buttons.push(("list-remove-symbolic", "Unstage Changes", "unstage"));
        } else {
            buttons.push(("edit-undo-symbolic", "Discard Changes", "discard"));
            buttons.push(("list-add-symbolic", "Stage Changes", "stage"));
        }
        for (icon, tip, what) in buttons {
            let b = gtk::Button::builder().icon_name(icon).tooltip_text(tip).build();
            b.add_css_class("flat");
            b.add_css_class("fern-row-button");
            let w = self.weak();
            let path = c.path.clone();
            let abs = abs.clone();
            let status = c.status;
            b.connect_clicked(move |_| {
                let Some(p) = w.upgrade() else { return };
                match what {
                    "open" => {
                        if let Some(cb) = &*p.callbacks.borrow() {
                            (cb.open_file)(abs.clone());
                        }
                    }
                    "stage" => p.git_paths(&["add", "--"], &path),
                    "unstage" => p.git_paths(&["restore", "--staged", "--"], &path),
                    "discard" => p.discard(&path, status),
                    _ => {}
                }
            });
            hbox.append(&b);
        }
        let letter = gtk::Label::new(Some(&c.status.to_string()));
        letter.add_css_class(status_color(c.status));
        letter.add_css_class("fern-git-letter");
        letter.set_tooltip_text(Some(match c.status {
            'M' => "Modified",
            'A' => "Added",
            'D' => "Deleted",
            'R' => "Renamed",
            'U' => "Untracked",
            '!' => "Conflict",
            _ => "Changed",
        }));
        hbox.append(&letter);
        gtk::ListBoxRow::builder().child(&hbox).tooltip_text(&c.path).build()
    }

    fn root(&self) -> Option<PathBuf> {
        self.status.borrow().as_ref().map(|s| s.root.clone())
    }

    fn git_paths(&self, args: &[&str], path: &str) {
        let Some(root) = self.root() else { return };
        let mut v: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        v.push(path.to_string());
        self.spawn(root, v, None);
    }

    fn discard(&self, path: &str, status: char) {
        let Some(root) = self.root() else { return };
        let untracked = status == 'U';
        let (heading, body) = if untracked {
            (format!("Move “{path}” to Trash?"), "This file is not tracked by git.")
        } else {
            (format!("Discard changes in “{path}”?"), "Your changes will be lost.")
        };
        let dialog = adw::AlertDialog::new(Some(&heading), Some(body));
        dialog.add_responses(&[("cancel", "Cancel"), ("discard", if untracked { "Move to Trash" } else { "Discard" })]);
        dialog.set_response_appearance("discard", adw::ResponseAppearance::Destructive);
        dialog.set_close_response("cancel");
        let w = self.weak();
        let path = path.to_string();
        dialog.connect_response(None, move |_, resp| {
            let Some(p) = w.upgrade() else { return };
            if resp != "discard" {
                return;
            }
            if untracked {
                if let Err(e) = gio::File::for_path(root.join(&path)).trash(None::<&gio::Cancellable>) {
                    toast(&p.widget, e.message());
                }
                p.refresh();
            } else {
                p.spawn(root.clone(), vec!["restore".into(), "--".into(), path.clone()], None);
            }
        });
        dialog.present(Some(&self.widget));
    }

    fn action(&self, name: &str) {
        let Some(root) = self.root() else { return };
        let args: Vec<&str> = match name {
            "pull" => vec!["pull", "--ff-only"],
            "fetch" => vec!["fetch", "--all", "--prune"],
            "push" => {
                let has_upstream = self.status.borrow().as_ref().is_some_and(|s| s.upstream.is_some());
                if has_upstream { vec!["push"] } else { vec!["push", "-u", "origin", "HEAD"] }
            }
            "stage-all" => vec!["add", "-A"],
            "unstage-all" => vec!["reset", "-q"],
            "discard-all" => {
                let dialog = adw::AlertDialog::new(
                    Some("Discard all changes?"),
                    Some("Changes to tracked files are lost. Untracked files are kept."),
                );
                dialog.add_responses(&[("cancel", "Cancel"), ("discard", "Discard All")]);
                dialog.set_response_appearance("discard", adw::ResponseAppearance::Destructive);
                dialog.set_close_response("cancel");
                let w = self.weak();
                dialog.connect_response(None, move |_, resp| {
                    if let (Some(p), "discard") = (w.upgrade(), resp) {
                        p.spawn(root.clone(), vec!["restore".into(), "--staged".into(), "--worktree".into(), "--".into(), ".".into()], None);
                    }
                });
                dialog.present(Some(&self.widget));
                return;
            }
            _ => return,
        };
        let done = match name {
            "pull" => Some("Pulled"),
            "push" => Some("Pushed"),
            "fetch" => Some("Fetched"),
            _ => None,
        };
        self.spawn(root, args.into_iter().map(String::from).collect(), done);
    }

    fn commit(&self) {
        let Some(st) = self.status.borrow().clone() else { return };
        let buffer = self.message.buffer();
        let msg = buffer.text(&buffer.start_iter(), &buffer.end_iter(), false).trim().to_string();
        if msg.is_empty() {
            toast(&self.widget, "Enter a commit message");
            self.message.grab_focus();
            return;
        }
        if st.staged.is_empty() && st.unstaged.is_empty() {
            toast(&self.widget, "Nothing to commit");
            return;
        }
        let w = self.weak();
        let go = move |stage_all: bool| {
            let Some(p) = w.upgrade() else { return };
            let root = st.root.clone();
            let msg = msg.clone();
            let buffer = p.message.buffer();
            p.set_busy(Some("Committing…"));
            let w = p.weak();
            glib::spawn_future_local(async move {
                let r = gio::spawn_blocking(move || {
                    if stage_all {
                        run(&root, &["add", "-A"])?;
                    }
                    run(&root, &["commit", "-q", "-m", &msg])
                })
                .await
                .unwrap_or_else(|_| Err("git failed".into()));
                let Some(p) = w.upgrade() else { return };
                p.set_busy(None);
                match r {
                    Ok(_) => {
                        buffer.set_text("");
                        toast(&p.widget, "Committed");
                    }
                    Err(e) => toast(&p.widget, &e),
                }
                p.refresh();
            });
        };
        if self.status.borrow().as_ref().is_some_and(|s| s.staged.is_empty()) {
            let dialog = adw::AlertDialog::new(
                Some("There are no staged changes"),
                Some("Stage all your changes and commit them directly?"),
            );
            dialog.add_responses(&[("cancel", "Cancel"), ("yes", "Stage All and Commit")]);
            dialog.set_response_appearance("yes", adw::ResponseAppearance::Suggested);
            dialog.set_close_response("cancel");
            dialog.connect_response(None, move |_, resp| {
                if resp == "yes" {
                    go(true);
                }
            });
            dialog.present(Some(&self.widget));
        } else {
            go(false);
        }
    }

    /// Shows or clears the running state: progress bar, disabled actions,
    /// and the status bar spinner (through the `busy` callback).
    fn set_busy(&self, label: Option<&str>) {
        let on = label.is_some();
        self.busy.set(on);
        self.progress.set_visible(on);
        self.commit.set_sensitive(!on);
        if let Some(m) = &*self.more.borrow() {
            m.set_sensitive(!on);
        }
        if let Some(id) = self.pulse.take() {
            id.remove();
        }
        if on {
            let bar = self.progress.clone();
            let id = glib::timeout_add_local(std::time::Duration::from_millis(80), move || {
                bar.pulse();
                glib::ControlFlow::Continue
            });
            self.pulse.replace(Some(id));
        }
        if let Some(cb) = &*self.callbacks.borrow() {
            (cb.busy)(label);
        }
    }

    /// Runs git in the background with visible progress, then refreshes.
    /// `done` is toasted on success unless git said something more useful.
    fn spawn(&self, root: PathBuf, args: Vec<String>, done: Option<&'static str>) {
        if self.busy.get() {
            toast(&self.widget, "Git is still working on the previous command");
            return;
        }
        let label = match args.first().map(String::as_str) {
            Some("pull") => "Pulling…",
            Some("push") => "Pushing…",
            Some("fetch") => "Fetching…",
            Some("commit") => "Committing…",
            Some("init") => "Initializing…",
            Some("restore") | Some("reset") => "Discarding…",
            _ => "Running git…",
        };
        self.set_busy(Some(label));
        let op = args.first().cloned().unwrap_or_default();
        let w = self.weak();
        glib::spawn_future_local(async move {
            let r = gio::spawn_blocking(move || {
                let args: Vec<&str> = args.iter().map(String::as_str).collect();
                run_full(&root, &args)
            })
            .await
            .unwrap_or_else(|_| Err("git failed".into()));
            let Some(p) = w.upgrade() else { return };
            p.set_busy(None);
            match r {
                Ok((out, err)) => {
                    let said = |text: &str, needle: &str| text.lines().any(|l| l.contains(needle));
                    let msg = match op.as_str() {
                        "pull" if said(&out, "Already up to date") => Some("Already up to date".to_string()),
                        "pull" => out.lines().rev().find(|l| l.contains("changed")).map(|l| format!("Pulled: {}", l.trim())),
                        "push" if said(&err, "Everything up-to-date") => Some("Everything up to date".to_string()),
                        _ => None,
                    };
                    if let Some(m) = msg.or(done.map(String::from)) {
                        toast(&p.widget, &m);
                    }
                }
                Err(e) => toast(&p.widget, &e),
            }
            p.refresh();
        });
    }
}

fn toast(widget: &impl IsA<gtk::Widget>, text: &str) {
    crate::explorer::toast(widget, text);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn branch_header() {
        let mut st = Status::default();
        parse_branch("main...origin/main [ahead 2, behind 1]", &mut st);
        assert_eq!((st.branch.as_str(), st.upstream.as_deref(), st.ahead, st.behind), ("main", Some("origin/main"), 2, 1));
        let mut st = Status::default();
        parse_branch("No commits yet on dev", &mut st);
        assert_eq!(st.branch, "dev");
        let mut st = Status::default();
        parse_branch("feature", &mut st);
        assert_eq!((st.branch.as_str(), st.upstream), ("feature", None));
    }
}
