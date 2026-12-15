//! The workbench: one title bar, a column of switches for the sidebar's
//! views, the sidebar, editor tabs, the bottom panel and a status bar,
//! plus every window action.

use crate::multicursor;
use crate::editor::Editor;
use crate::diff::DiffView;
use crate::explorer::{Explorer, toast};
use crate::git::{self, ScmPanel};
use crate::keymap::{self, Keymap};
use crate::settings_page::{Change, SettingsPage};
use crate::lsp::{self, Lsp, providers};
use crate::palette::{self, Command};
use crate::search::SearchPanel;
use crate::settings::Settings;
use crate::terminal::Terminals;
use adw::prelude::*;
use gtk::{gio, glib};
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use sourceview5::prelude::ViewExt as _;

fn initialize_args(kind: &str) -> Value {
    json!({"clientID": "fern", "clientName": "Fern", "adapterID": kind, "linesStartAt1": true, "columnsStartAt1": true,
           "pathFormat": "path", "supportsVariableType": true, "supportsStartDebuggingRequest": true})
}

/// A debug session: the adapter and where the program is paused.
struct DebugSession {
    /// Tells this session's events from its parent's.
    id: u32,
    /// For TCP adapters: their port, where child sessions connect.
    port: Option<u16>,
    /// The session that asked for this one (js-debug); kept alive with it.
    parent: Option<Rc<DebugSession>>,
    adapter: Rc<crate::dap::Adapter>,
    spec: crate::extensions::DebuggerSpec,
    thread: Cell<i64>,
    stopped: Cell<bool>,
    frames: RefCell<Vec<Value>>,
    frame: Cell<Option<i64>>,
    configured: Cell<bool>,
}

pub const COMMANDS: &[Command] = &[
    Command { title: "File: New Untitled File", action: "new-file" },
    Command { title: "File: Open File…", action: "open-file" },
    Command { title: "File: Open Folder…", action: "open-folder" },
    Command { title: "File: Open Recent…", action: "open-recent" },
    Command { title: "File: Save", action: "save" },
    Command { title: "File: Copy Path of Active File", action: "copy-file-path" },
    Command { title: "File: Copy Relative Path of Active File", action: "copy-relative-file-path" },
    Command { title: "File: Save As…", action: "save-as" },
    Command { title: "File: Save All", action: "save-all" },
    Command { title: "View: Close Editor", action: "close-tab" },
    Command { title: "View: Close All Editors", action: "close-all" },
    Command { title: "View: Reopen Closed Editor", action: "reopen-closed" },
    Command { title: "View: Open Next Editor", action: "next-tab" },
    Command { title: "View: Open Previous Editor", action: "prev-tab" },
    Command { title: "Go to File…", action: "quick-open" },
    Command { title: "Go to Line/Column…", action: "goto-line" },
    Command { title: "Go to Symbol in Editor…", action: "goto-symbol" },
    Command { title: "Go to Definition", action: "goto-definition" },
    Command { title: "Go Back", action: "nav-back" },
    Command { title: "Go Forward", action: "nav-forward" },
    Command { title: "Go to Next Problem", action: "next-problem" },
    Command { title: "Go to Previous Problem", action: "prev-problem" },
    Command { title: "Go to Bracket", action: "jump-to-bracket" },
    Command { title: "Show All Commands", action: "command-palette" },
    Command { title: "Find", action: "find" },
    Command { title: "Replace", action: "replace" },
    Command { title: "Find Next", action: "find-next" },
    Command { title: "Find Previous", action: "find-prev" },
    Command { title: "Search: Find in Files", action: "show-search" },
    Command { title: "Search: Replace in Files", action: "replace-in-files" },
    Command { title: "Toggle Line Comment", action: "toggle-comment" },
    Command { title: "Add Line Comment", action: "add-comment" },
    Command { title: "Remove Line Comment", action: "remove-comment" },
    Command { title: "Delete Line", action: "delete-line" },
    Command { title: "Insert Line Below", action: "insert-line-below" },
    Command { title: "Insert Line Above", action: "insert-line-above" },
    Command { title: "Move Line Up", action: "move-line-up" },
    Command { title: "Move Line Down", action: "move-line-down" },
    Command { title: "Copy Line Up", action: "copy-line-up" },
    Command { title: "Copy Line Down", action: "copy-line-down" },
    Command { title: "Expand Selection", action: "expand-selection" },
    Command { title: "Shrink Selection", action: "shrink-selection" },
    Command { title: "Expand Line Selection", action: "select-line" },
    Command { title: "Add Selection to Next Find Match", action: "select-next-match" },
    Command { title: "Add Cursor Above", action: "add-cursor-above" },
    Command { title: "Add Cursor Below", action: "add-cursor-below" },
    Command { title: "Select All Occurrences of Find Match", action: "select-all-matches" },
    Command { title: "Cursor Undo", action: "cursor-undo" },
    Command { title: "Add Cursors to Line Ends", action: "cursors-line-ends" },
    Command { title: "Peek Definition", action: "peek-definition" },
    Command { title: "Find All References", action: "find-references" },
    Command { title: "Calls: Show Call Hierarchy", action: "call-hierarchy" },
    Command { title: "Go to Symbol in Workspace", action: "workspace-symbols" },
    Command { title: "Quick Fix", action: "quick-fix" },
    Command { title: "Trigger Parameter Hints", action: "signature-help" },
    Command { title: "View: Split Editor", action: "split-editor" },
    Command { title: "Debug: Start Debugging / Continue", action: "debug-continue" },
    Command { title: "Debug: Select and Start Debugging", action: "debug-select" },
    Command { title: "Debug: Toggle Breakpoint", action: "toggle-breakpoint" },
    Command { title: "Debug: Step Over", action: "debug-step-over" },
    Command { title: "Debug: Step Into", action: "debug-step-into" },
    Command { title: "Debug: Step Out", action: "debug-step-out" },
    Command { title: "Debug: Pause", action: "debug-pause" },
    Command { title: "View: Show Run and Debug", action: "show-debug" },
    Command { title: "View: Show Debug Console", action: "show-debug-console" },
    Command { title: "Run: Start Without Debugging", action: "run-app" },
    Command { title: "Run: Stop", action: "stop-app" },
    Command { title: "Run: Reload (Flutter Hot Reload)", action: "run-reload" },
    Command { title: "Run: Restart (Flutter Hot Restart)", action: "run-restart" },
    Command { title: "Run: Select Device", action: "run-select-device" },
    Command { title: "View: Show Logs", action: "show-logs" },
    Command { title: "Extensions: Open Extensions Folder", action: "open-extensions-folder" },
    Command { title: "Extensions: Show Extensions", action: "show-extensions" },
    Command { title: "Extensions: New Extension", action: "new-extension" },
    Command { title: "Extensions: Reload Extensions", action: "reload-extensions" },
    Command { title: "Extensions: Open Guide", action: "extension-guide" },
    Command { title: "Help: Check for Updates", action: "check-for-updates" },
    Command { title: "Markdown: Open Preview", action: "markdown-preview" },
    Command { title: "Markdown: Open Preview to the Side", action: "markdown-preview-side" },
    Command { title: "View: Toggle Zen Mode", action: "zen-mode" },
    Command { title: "View: Focus First Editor Group", action: "focus-group-1" },
    Command { title: "View: Focus Second Editor Group", action: "focus-group-2" },
    Command { title: "View: Focus Third Editor Group", action: "focus-group-3" },
    Command { title: "View: Move Editor into Next Group", action: "move-editor-right" },
    Command { title: "View: Move Editor into Previous Group", action: "move-editor-left" },
    Command { title: "Fold", action: "fold" },
    Command { title: "Unfold", action: "unfold" },
    Command { title: "Fold All", action: "fold-all" },
    Command { title: "Unfold All", action: "unfold-all" },
    Command { title: "Fold Recursively", action: "fold-recursive" },
    Command { title: "Unfold Recursively", action: "unfold-recursive" },
    Command { title: "Indent Line", action: "indent" },
    Command { title: "Outdent Line", action: "outdent" },
    Command { title: "Trim Trailing Whitespace", action: "trim-whitespace" },
    Command { title: "Format Document", action: "format" },
    Command { title: "Rename Symbol", action: "rename" },
    Command { title: "Trigger Suggest", action: "complete" },
    Command { title: "Redo", action: "redo" },
    Command { title: "View: Toggle Primary Side Bar Visibility", action: "toggle-sidebar" },
    Command { title: "View: Toggle Panel Visibility", action: "toggle-panel" },
    Command { title: "View: Toggle Terminal", action: "toggle-terminal" },
    Command { title: "Terminal: Create New Terminal", action: "new-terminal" },
    Command { title: "View: Show Explorer", action: "show-explorer" },
    Command { title: "View: Show Source Control", action: "show-scm" },
    Command { title: "View: Show Problems", action: "show-problems" },
    Command { title: "View: Toggle Minimap", action: "toggle-minimap" },
    Command { title: "View: Toggle Word Wrap", action: "toggle-wrap" },
    Command { title: "View: Zoom In", action: "zoom-in" },
    Command { title: "View: Zoom Out", action: "zoom-out" },
    Command { title: "View: Reset Zoom", action: "zoom-reset" },
    Command { title: "Preferences: Open Settings", action: "settings" },
    Command { title: "Preferences: Open Settings (TOML)", action: "settings-toml" },
    Command { title: "Preferences: Keyboard Shortcuts", action: "shortcuts" },
    Command { title: "Preferences: Color Theme", action: "color-theme" },
    Command { title: "Git: View File History", action: "file-history" },
    Command { title: "Git: Open on Remote", action: "git-open-remote" },
    Command { title: "Git: Open Line Changes with Previous Revision", action: "git-line-changes-previous" },
    Command { title: "Git: Open Line Changes with Working File", action: "git-line-changes-working" },
    Command { title: "Git: Open Changes with Previous Revision", action: "git-file-changes-previous" },
    Command { title: "Git: Open Changes with Revision…", action: "git-file-changes-revision" },
    Command { title: "Git: Open Changes with Branch or Tag…", action: "git-file-changes-ref" },
    Command { title: "Git: Quick Show Line Commit", action: "git-quick-show-line-commit" },
    Command { title: "Git: Inspect Line Commit Details", action: "git-inspect-line-commit" },
    Command { title: "Git: View Line History", action: "git-line-history" },
    Command { title: "Git: Toggle File Blame", action: "git-toggle-file-blame" },
    Command { title: "Git: Copy Remote Link", action: "git-copy-remote-link" },
    Command { title: "Git: Continue Rebase", action: "git-rebase-continue" },
    Command { title: "Git: Abort Rebase", action: "git-rebase-abort" },
    Command { title: "Git: Abort Merge", action: "git-merge-abort" },
    Command { title: "Git: Checkout to…", action: "checkout" },
    Command { title: "Go to Next Change", action: "next-change" },
    Command { title: "Go to Previous Change", action: "prev-change" },
    Command { title: "Tasks: Run Task", action: "run-task" },
    Command { title: "Tasks: Run Build Task", action: "run-build-task" },
    Command { title: "Tasks: Run Test Task", action: "run-test-task" },
    Command { title: "Tasks: Rerun Last Task", action: "rerun-task" },
    Command { title: "Terminal: Split Terminal", action: "split-terminal" },
    Command { title: "Terminal: Kill the Active Terminal", action: "kill-terminal" },
    Command { title: "Git: Sync", action: "git-sync" },
    Command { title: "Git: Stash", action: "git-stash" },
    Command { title: "Git: Stash (Include Untracked)", action: "git-stash-untracked" },
    Command { title: "Git: Pop Latest Stash", action: "git-stash-pop" },
    Command { title: "Git: Apply Stash…", action: "git-stash-apply" },
    Command { title: "Git: Pull", action: "git-pull" },
    Command { title: "Git: Push", action: "git-push" },
    Command { title: "Git: Fetch", action: "git-fetch" },
    Command { title: "Git: Commit", action: "git-commit" },
    Command { title: "File: Refresh Explorer", action: "refresh" },
    Command { title: "Help: About", action: "about" },
];

const CSS: &str = "
.fern-statusbar { background-color: var(--fern-bg); box-shadow: inset 0 1px var(--fern-line); min-height: 28px; padding: 1px 8px; font-size: 0.85em; }
.fern-statusbar button { min-height: 24px; min-width: 28px; padding: 0 6px; border-radius: 8px; font-weight: normal; }
.fern-statusbar label { margin: 0 6px; }
.fern-activitybar { background-color: var(--fern-bg); box-shadow: inset -1px 0 var(--fern-line); padding: 6px 5px; }
.fern-activitybar button { min-width: 38px; min-height: 38px; padding: 0; border-radius: 8px; }
.fern-row-actions { padding-left: 16px; background-image: linear-gradient(to right, transparent, alpha(currentColor, 0.07) 16px), linear-gradient(to right, alpha(var(--fern-bg), 0), var(--fern-bg) 16px); }
.fern-activitybar button.active { background-color: alpha(var(--accent-bg-color), 0.18); color: var(--accent-color); }
/* Sidebar text a step below the code's, as in VS Code. */
.fern-sidebar { background-color: var(--fern-bg); color: alpha(var(--window-fg-color), 0.8); }
.fern-sidebar list, .fern-sidebar listview { background: transparent; }
/* Row content starts 14px in, under the view's title (6px margin, 8px padding). */
.fern-sidebar .navigation-sidebar > row { min-height: 26px; padding: 0 8px; margin: 0 6px; }
.fern-headerbar { background-color: var(--fern-bg); box-shadow: inset 0 -1px var(--fern-line); }
.fern-body { background-color: var(--fern-bg); }
.fern-body > separator, .fern-body paned > separator { background: none; min-width: 1px; min-height: 1px; }
/* Drawn as the other borders are (an inset line), or it comes out brighter. */
.fern-body.horizontal > separator, .fern-body paned.horizontal > separator { box-shadow: inset 1px 0 var(--fern-line); }
.fern-body.vertical > separator, .fern-body paned.vertical > separator { box-shadow: inset 0 1px var(--fern-line); }
/* As tall as its buttons, so titles line up whether a view has buttons or not. */
.fern-sidebar-header { padding: 6px 6px 6px 14px; min-height: 34px; }
.fern-sidebar-header .heading { font-size: 0.95em; }
.fern-panel { background-color: var(--fern-bg); }
.fern-panel-header { padding: 2px 6px; }
.fern-panel vte-terminal { padding: 4px 12px; }
.fern-run-bar { padding: 2px 6px 2px 12px; }
.fern-panel-switcher { margin: 2px 0; }
.fern-panel-switcher > toggle:not(.text-button):not(.image-button):not(.image-text-button) { padding-left: 8px; padding-right: 8px; }
.fern-viewer-bar { padding: 2px 8px 2px 14px; border-bottom: 1px solid var(--fern-line); }
.fern-viewer { background-color: var(--fern-bg); }
.fern-viewer-page { background-color: alpha(currentColor, 0.06); }
.fern-table-head, .fern-table-cell { padding: 3px 10px; border-right: 1px solid var(--fern-line); border-bottom: 1px solid var(--fern-line); }
.fern-table-head { font-weight: bold; background-color: alpha(currentColor, 0.06); }
.fern-table-cell { font-family: monospace; }
.fern-findbar { padding: 6px; background-color: var(--fern-bg); border-bottom: 1px solid var(--fern-line); }
.fern-minimap { border-left: 1px solid var(--fern-line); }
.fern-conflict-actions button { min-height: 0; padding: 0 6px; font-size: 0.85em; }
.fern-overview { border-left: 1px solid var(--fern-line); }
.fern-tabbar, .fern-tabbar > revealer > box { background-color: var(--fern-bg); box-shadow: inset 0 -1px var(--fern-line); }
.fern-settings { background-color: var(--fern-bg); }
.fern-logs { font-family: monospace; background: none; }
.fern-log-line { padding: 0 12px; }
.log-V, .log-D { opacity: 0.65; }
.log-W { color: var(--warning-color); }
.log-E, .log-F { color: var(--error-color); }
.log-F { font-weight: bold; }
.fern-var { font-family: monospace; }
.fern-bp-dot { color: #e01b24; font-size: 0.8em; }
.fern-eval { border-radius: 0; font-family: monospace; }
.fern-runbar { margin-right: 6px; }
.fern-runbar button { min-width: 28px; padding: 4px 6px; }
.fern-run-stop { color: var(--error-color); }
.fern-badge { background-color: var(--accent-bg-color); color: var(--accent-fg-color); border-radius: 99px; font-size: 0.65em; font-weight: bold; min-width: 12px; padding: 0 3px; margin: 1px 1px; }
.fern-crumbs { min-height: 22px; padding: 0 8px; border-bottom: 1px solid var(--fern-line); }
.fern-crumb { min-height: 20px; padding: 0 4px; font-size: 0.85em; font-weight: normal; border-radius: 4px; }
.fern-crumb-sep { opacity: 0.5; font-size: 0.85em; }
.fern-sticky { background-color: var(--fern-bg); box-shadow: 0 3px 4px -2px rgba(0,0,0,0.3); }
.fern-peek-panel { background-color: var(--fern-bg); border: 1px solid alpha(var(--accent-bg-color), 0.6); border-width: 2px 0; box-shadow: 0 4px 10px rgba(0,0,0,0.25); }
.fern-peek-header { padding: 2px 8px; background-color: alpha(var(--accent-bg-color), 0.12); }
.fern-bulb { min-height: 20px; min-width: 20px; padding: 0; font-size: 0.8em; }
popover.fern-peek.error > contents { border-top: 2px solid #e01b24; }
popover.fern-peek.warning > contents { border-top: 2px solid #e5a50a; }
.fern-group-active .fern-tabbar { box-shadow: inset 0 2px 0 alpha(var(--accent-bg-color), 0.7); }
.fern-section { border-top: 1px solid var(--fern-line); }
/* The divider above draws this line already. */
.fern-split-after > .fern-section:first-child { border-top: none; }
.fern-section-header { border-radius: 0; padding: 2px 6px 2px 14px; min-height: 22px; }
.fern-section-header label { font-size: 0.9em; font-weight: bold; }
.fern-mini { min-height: 18px; min-width: 18px; padding: 0; }
.fern-font-button label { font-weight: normal; }
.fern-sym-fn { color: #b180d7; }
.fern-sym-type { color: #ee9d28; }
.fern-sym-field { color: #75beff; }
.fern-sym-other { opacity: 0.7; }
.fern-markdown { font-size: 1.05em; }
.fern-markdown-page, .fern-markdown-page > viewport { background-color: var(--view-bg-color); }
.fern-count { background-color: alpha(currentColor, 0.15); border-radius: 99px; font-size: 0.8em; min-width: 18px; padding: 0 4px; }
.fern-row-button { min-width: 24px; min-height: 24px; padding: 0; }
.fern-git-letter { font-weight: bold; font-size: 0.85em; min-width: 14px; margin-right: 6px; }
.fern-git-added { color: var(--success-color); }
.fern-git-modified { color: var(--warning-color); }
.fern-git-deleted { color: var(--error-color); }
.fern-git-renamed { color: var(--accent-color); }
.fern-git-conflict { color: var(--error-color); }
.fern-strike { text-decoration: line-through; }
.fern-commit-message { background: transparent; }
.fern-keys { font-size: 0.85em; opacity: 0.7; }
.fern-find { background-color: var(--popover-bg-color); border-radius: 10px; padding: 4px; margin: 6px 18px 0 0; box-shadow: 0 2px 8px rgba(0,0,0,0.25), 0 0 0 1px var(--border-color); }
.fern-find button { min-width: 26px; min-height: 26px; padding: 0 4px; }
.fern-find entry { min-height: 28px; }
.fern-message { font-style: italic; }
.fern-drop-zone { background-color: alpha(var(--accent-bg-color), 0.16); box-shadow: inset 0 0 0 1px alpha(var(--accent-bg-color), 0.5); }
.fern-drop-hint { background-color: var(--popover-bg-color); color: var(--popover-fg-color); border-radius: 6px; padding: 4px 10px; box-shadow: 0 1px 4px rgba(0,0,0,0.3); font-size: 0.9em; }
.fern-drag-pill { background-color: var(--popover-bg-color); color: var(--popover-fg-color); border-radius: 99px; padding: 2px 10px; box-shadow: 0 0 0 1px alpha(currentColor, 0.15), 0 1px 3px rgba(0,0,0,0.3); font-size: 0.85em; }
.fern-progress { min-height: 2px; margin: 0; }
.fern-progress trough, .fern-progress progress { min-height: 2px; border-radius: 0; }
.fern-start-keys { font-family: monospace; padding: 1px 6px; border-radius: 5px; background-color: alpha(currentColor, 0.08); }
";

/// What a status bar would show, placed the GNOME way: `widget` is the
/// pill floating over the editor's corner (cursor, indent, encoding,
/// language); `git` sits under the Git view's header and `activity` in
/// the header bar.
struct StatusBar {
    widget: gtk::Box,
    git: gtk::Box,
    activity: gtk::Box,
    sync_button: gtk::Button,
    sync: gtk::Box,
    sync_label: gtk::Label,
    branch: gtk::Button,
    problems: gtk::Button,
    lsp: gtk::Label,
    position: gtk::Button,
    indent: gtk::Label,
    eol: gtk::Label,
    language: gtk::Label,
    utf8: gtk::Label,
    message: gtk::Label,
}

/// The Git part of the editor's right-click menu, as GitLens has it.
fn git_editor_menu() -> gio::Menu {
    let sub = |sections: &[&[(&str, &str)]]| {
        let m = gio::Menu::new();
        for items in sections {
            let s = gio::Menu::new();
            for (label, action) in *items {
                s.append(Some(label), Some(&format!("win.{action}")));
            }
            m.append_section(None, &s);
        }
        m
    };
    let changes = sub(&[
        &[
            ("Open Line Changes with Previous Revision", "git-line-changes-previous"),
            ("Open Line Changes with Working File", "git-line-changes-working"),
        ],
        &[
            ("Open Changes with Previous Revision", "git-file-changes-previous"),
            ("Open Changes with Revision…", "git-file-changes-revision"),
            ("Open Changes with Branch or Tag…", "git-file-changes-ref"),
        ],
        &[("Quick Show Line Commit", "git-quick-show-line-commit"), ("Inspect Line Commit Details", "git-inspect-line-commit")],
    ]);
    let remote = sub(&[&[("Open File on Remote", "git-open-remote"), ("Copy Remote Link", "git-copy-remote-link")]]);
    let annotations = sub(&[&[("Toggle File Blame", "git-toggle-file-blame")]]);
    let history = sub(&[&[("View File History", "file-history"), ("View Line History", "git-line-history")]]);
    let menu = gio::Menu::new();
    let s = gio::Menu::new();
    s.append(Some("Format Document"), Some("win.format"));
    menu.append_section(None, &s);
    let s = gio::Menu::new();
    s.append_submenu(Some("Open Changes"), &changes);
    s.append_submenu(Some("Open on Remote (Web)"), &remote);
    menu.append_section(None, &s);
    let s = gio::Menu::new();
    s.append_submenu(Some("File Annotations"), &annotations);
    s.append_submenu(Some("File History"), &history);
    menu.append_section(None, &s);
    menu
}

pub struct Workbench {
    pub window: adw::ApplicationWindow,
    title: adw::WindowTitle,
    /// The active editor group's tabs.
    tabs: RefCell<adw::TabView>,
    /// Editor groups, left to right: tabs and the box holding tab bar and tabs.
    groups: RefCell<Vec<(adw::TabView, gtk::Box)>>,
    groups_host: adw::Bin,
    editor_stack: gtk::Stack,
    editors: RefCell<Vec<Rc<Editor>>>,
    sidebar: gtk::Box,
    sidebar_stack: gtk::Stack,
    sections: Rc<crate::outline::Sections>,
    timeline: Rc<crate::timeline::Timeline>,
    previews: RefCell<Vec<Rc<crate::markdown::Preview>>>,
    /// Tabs showing images and PDFs.
    viewers: RefCell<Vec<Rc<crate::viewer::Viewer>>>,
    /// The tab being dragged, and the group and side it would land on.
    tab_drag: RefCell<Option<gtk::gdk::Drag>>,
    tab_hover: RefCell<Option<(adw::TabView, DropSide)>>,
    /// The diff tab Source Control opened last, until it is kept: the next
    /// one replaces it, as VS Code's preview diffs do.
    diff_preview: RefCell<Option<glib::WeakRef<gtk::Box>>>,
    /// Problems the last task's output named, beside the language servers'.
    task_problems: RefCell<Vec<(PathBuf, lsp::Diag)>>,
    last_task: RefCell<Option<crate::tasks::Task>>,
    toolbar: adw::ToolbarView,
    /// Zen mode: what to restore (sidebar shown, panel shown).
    zen: RefCell<Option<(bool, bool)>>,
    last_escape: Cell<i64>,
    /// Go Back / Go Forward places; `nav_quiet` while a jump must not record.
    nav: RefCell<crate::nav::History>,
    nav_quiet: Cell<bool>,
    /// The preview tab, replaced by the next single-click open.
    preview: RefCell<Option<std::rc::Weak<Editor>>>,
    activity: Vec<(String, gtk::Button)>,
    explorer: Rc<Explorer>,
    search: Rc<SearchPanel>,
    scm: Rc<ScmPanel>,
    scm_badge: gtk::Label,
    diffs: RefCell<Vec<Rc<DiffView>>>,
    git_head: RefCell<Option<String>>,
    /// Changed files by repository, for the Explorer's colors: in a folder
    /// of repositories, those of each one Source Control has shown.
    git_marks: RefCell<std::collections::HashMap<PathBuf, std::collections::HashMap<PathBuf, char>>>,
    panel: gtk::Box,
    panel_stack: gtk::Stack,
    panel_switcher: adw::ToggleGroup,
    references: gtk::Box,
    /// The Run panel: a Flutter app's output and controls.
    run_status: gtk::Label,
    run_holder: adw::Bin,
    run_term: RefCell<Option<vte4::Terminal>>,
    /// The running program (F5) and whether it is still alive.
    run_session: RefCell<Option<(crate::extensions::RunnerSpec, Rc<Cell<bool>>)>>,
    run_device: RefCell<Option<crate::extensions::Device>>,
    run_bar: crate::runbar::RunBar,
    extensions_view: Rc<crate::extensions_view::ExtensionsView>,
    logs: Rc<crate::logs::LogsPanel>,
    debug: Rc<crate::debug::DebugView>,
    debug_session: RefCell<Option<Rc<DebugSession>>>,
    debug_ids: Cell<u32>,
    breakpoints: RefCell<crate::debug::Breakpoints>,
    v_paned: gtk::Paned,
    h_paned: gtk::Paned,
    terminals: Rc<Terminals>,
    problems: gtk::ListBox,
    problems_badge: gtk::Label,
    problem_rows: RefCell<Vec<(PathBuf, i32, i32)>>,
    problems_timer: RefCell<Option<glib::SourceId>>,
    status: StatusBar,
    settings: RefCell<Settings>,
    lsp: Rc<Lsp>,
    extensions: RefCell<Vec<crate::extensions::Extension>>,
    /// Missing servers already offered for install this session.
    install_offered: RefCell<std::collections::HashSet<String>>,
    workspace: RefCell<Option<PathBuf>>,
    files: RefCell<Option<Rc<Vec<String>>>>,
    /// The launch configuration picked for each project, by name.
    launch_choice: RefCell<std::collections::HashMap<PathBuf, String>>,
    /// Each project's .vscode/settings.json, with the file's time when read.
    project_settings: RefCell<std::collections::HashMap<PathBuf, (Option<std::time::SystemTime>, Rc<crate::project_settings::ProjectSettings>)>>,
    untitled: Cell<u32>,
    css: gtk::CssProvider,
    zoom: Cell<i32>,
    force_close: Cell<bool>,
    settings_page: RefCell<Option<Rc<SettingsPage>>>,
    settings_save: RefCell<Option<glib::SourceId>>,
    closed: RefCell<Vec<PathBuf>>,
    recent: RefCell<Vec<PathBuf>>,
    closing_all: Cell<bool>,
}

fn session_path() -> PathBuf {
    let state = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| glib::home_dir().join(".local/state"));
    state.join("fern").join("session.json")
}

fn flat_button(icon: &str, tip: &str) -> gtk::Button {
    let b = gtk::Button::builder().icon_name(icon).tooltip_text(tip).build();
    b.add_css_class("flat");
    b
}

impl Workbench {
    pub fn new(app: &adw::Application) -> Rc<Workbench> {
        let style = gtk::CssProvider::new();
        style.load_from_string(CSS);
        let display = gtk::gdk::Display::default().unwrap();
        gtk::style_context_add_provider_for_display(&display, &style, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
        let css = gtk::CssProvider::new();
        gtk::style_context_add_provider_for_display(&display, &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);

        let (settings, settings_error) = Settings::load();
        let (extensions, extension_errors) = crate::extensions::load();


        // ---- header bar ----
        let title = adw::WindowTitle::new("Fern", "");
        let title_button = gtk::Button::builder()
            .child(&title)
            .action_name("win.quick-open")
            .tooltip_text("Go to File (Ctrl+P), Show All Commands (Ctrl+Shift+P)")
            .build();
        title_button.add_css_class("flat");
        let header = adw::HeaderBar::builder().title_widget(&title_button).build();
        header.add_css_class("fern-headerbar");
        let sidebar_toggle = gtk::ToggleButton::builder()
            .icon_name("sidebar-show-symbolic")
            .tooltip_text("Toggle Primary Side Bar (Ctrl+B)")
            .build();
        header.pack_start(&sidebar_toggle);
        // Folder icon opens a folder; the arrow offers the other ways to open.
        let open_menu = gio::Menu::new();
        for (label, action) in [("Open File…", "open-file"), ("Open Folder…", "open-folder"), ("Open Recent…", "open-recent")] {
            let item = gio::MenuItem::new(Some(label), Some(&format!("win.{action}")));
            if let Some(keys) = keymap::keys_for(action).filter(|k| !k.contains(' ')) {
                item.set_attribute_value("accel", Some(&to_accel(&keys).to_variant()));
            }
            open_menu.append_item(&item);
        }
        let open_button = adw::SplitButton::builder()
            .icon_name("fern-folder-symbolic")
            .action_name("win.open-folder")
            .menu_model(&open_menu)
            .tooltip_text("Open Folder (Ctrl+K Ctrl+O)")
            .dropdown_tooltip("Open File, Folder or Recent")
            .build();
        open_button.add_css_class("flat");
        header.pack_start(&open_button);

        let menu = gio::Menu::new();
        let section = |items: &[(&str, &str)]| {
            let m = gio::Menu::new();
            for (label, action) in items {
                let item = gio::MenuItem::new(Some(label), Some(action));
                // Show the VS Code key next to the item; the keymap does the work.
                if let Some(keys) = keymap::keys_for(action.trim_start_matches("win.")).filter(|k| !k.contains(' ')) {
                    item.set_attribute_value("accel", Some(&to_accel(&keys).to_variant()));
                }
                m.append_item(&item);
            }
            m
        };
        menu.append_section(None, &section(&[("New File", "win.new-file"), ("Open File…", "win.open-file"), ("Open Folder…", "win.open-folder"), ("Open Recent…", "win.open-recent")]));
        menu.append_section(None, &section(&[("Save", "win.save"), ("Save As…", "win.save-as"), ("Save All", "win.save-all")]));
        menu.append_section(None, &section(&[("Command Palette", "win.command-palette"), ("New Terminal", "win.new-terminal")]));
        menu.append_section(None, &section(&[("Settings", "win.settings"), ("Keyboard Shortcuts", "win.shortcuts"), ("Color Theme", "win.color-theme")]));
        menu.append_section(None, &section(&[("Check for Updates", "win.check-for-updates"), ("About Fern", "win.about")]));
        let menu_button = gtk::MenuButton::builder().icon_name("open-menu-symbolic").menu_model(&menu).primary(true).build();
        header.pack_end(&menu_button);
        let palette_button = flat_button("system-search-symbolic", "Command Palette (Ctrl+Shift+P)");
        palette_button.set_action_name(Some("win.command-palette"));
        header.pack_end(&palette_button);
        let title_run = crate::runbar::RunBar::new();
        header.pack_end(&title_run.widget);

        // ---- activity bar + sidebar ----
        let explorer = Explorer::new();
        let search = SearchPanel::new();
        let scm = ScmPanel::new();
        let sidebar_stack = gtk::Stack::new();
        // Only the page on show limits how narrow the sidebar can get.
        sidebar_stack.set_hhomogeneous(false);
        let timeline_pick: Rc<RefCell<Option<Box<dyn Fn(&crate::timeline::Entry)>>>> = Rc::default();
        let tp = timeline_pick.clone();
        let timeline = crate::timeline::Timeline::new(move |e| {
            if let Some(f) = &*tp.borrow() {
                f(e);
            }
        });
        let sections = crate::outline::Sections::new(explorer.widget.upcast_ref(), timeline.widget.upcast_ref());
        sidebar_stack.add_named(&sections.widget, Some("explorer"));
        sidebar_stack.add_named(&search.widget, Some("search"));
        sidebar_stack.add_named(&scm.widget, Some("scm"));
        let extensions_view = crate::extensions_view::ExtensionsView::new();
        sidebar_stack.add_named(&extensions_view.widget, Some("extensions"));
        let debug_view = crate::debug::DebugView::new();
        sidebar_stack.add_named(&debug_view.widget, Some("debug"));
        // The views' switches: a column along the window's left edge.
        let switcher = gtk::Box::new(gtk::Orientation::Vertical, 4);
        switcher.add_css_class("fern-activitybar");
        sidebar_stack.set_vexpand(true);
        let sidebar = gtk::Box::new(gtk::Orientation::Vertical, 0);
        sidebar.add_css_class("fern-sidebar");
        sidebar.set_width_request(200);
        sidebar.append(&sidebar_stack);

        let mut activity = Vec::new();
        let scm_badge = gtk::Label::builder().halign(gtk::Align::End).valign(gtk::Align::Start).can_target(false).visible(false).build();
        scm_badge.add_css_class("fern-badge");
        for (name, icon, tip) in [
            ("explorer", "folder-symbolic", "Explorer (Ctrl+Shift+E)"),
            ("search", "edit-find-symbolic", "Search (Ctrl+Shift+F)"),
            ("scm", "fern-git-symbolic", "Source Control (Ctrl+Shift+G)"),
            ("debug", "fern-debug-symbolic", "Run and Debug (Ctrl+Shift+D)"),
            ("extensions", "fern-extensions-symbolic", "Extensions (Ctrl+Shift+X)"),
        ] {
            let b = flat_button(icon, tip);
            if name == "scm" {
                let overlay = gtk::Overlay::builder().child(&b).build();
                overlay.add_overlay(&scm_badge);
                switcher.append(&overlay);
            } else {
                switcher.append(&b);
            }
            activity.push((name.to_string(), b));
        }
        // Settings, at the bottom as in VS Code.
        switcher.append(&gtk::Box::builder().vexpand(true).build());
        let settings_button = flat_button("emblem-system-symbolic", "Settings (Ctrl+,)");
        settings_button.set_action_name(Some("win.settings"));
        switcher.append(&settings_button);

        // ---- editors ----
        let (tabs, group_box) = make_group();
        let groups_host = adw::Bin::builder().child(&group_box).build();
        // VS Code style start page: commands on the left, keys on the right.
        let hints = gtk::Grid::builder().column_spacing(16).row_spacing(8).halign(gtk::Align::Center).build();
        for (i, (label, action)) in [
            ("Show All Commands", "command-palette"),
            ("Go to File", "quick-open"),
            ("Open Folder", "open-folder"),
            ("Open Recent", "open-recent"),
            ("Toggle Terminal", "toggle-terminal"),
        ]
        .iter()
        .enumerate()
        {
            let l = gtk::Label::builder().label(*label).halign(gtk::Align::End).build();
            l.add_css_class("dim-label");
            let k = gtk::Label::builder().label(keymap::keys_for(action).map(|k| keymap::label(&k)).unwrap_or_default()).halign(gtk::Align::Start).build();
            k.add_css_class("fern-start-keys");
            hints.attach(&l, 0, i as i32, 1, 1);
            hints.attach(&k, 1, i as i32, 1, 1);
        }
        let empty = adw::StatusPage::builder()
            .icon_name("fern-code-symbolic")
            .title("Fern")
            .child(&hints)
            .vexpand(true)
            .build();
        let editor_stack = gtk::Stack::new();
        editor_stack.add_named(&empty, Some("empty"));
        editor_stack.add_named(&groups_host, Some("tabs"));
        // Files dropped on the editor area (from Files, or dragged from the
        // explorer) open; a folder opens as the workspace. Capture phase, so
        // this wins over the text view inserting the path as text.
        let file_drop = gtk::DropTarget::new(gtk::gdk::FileList::static_type(), gtk::gdk::DragAction::COPY | gtk::gdk::DragAction::MOVE);
        file_drop.set_propagation_phase(gtk::PropagationPhase::Capture);
        // VS Code style drop feedback: tint the editor area, and over an open
        // editor say that Shift drops the path into the text instead.
        let drop_zone = gtk::Box::builder().can_target(false).visible(false).hexpand(true).vexpand(true).build();
        drop_zone.add_css_class("fern-drop-zone");
        let drop_hint = gtk::Label::builder()
            .use_markup(true)
            .label("Hold <span font_family=\"monospace\" background=\"#80808040\"> Shift </span> to drop into editor")
            .halign(gtk::Align::End)
            .valign(gtk::Align::Start)
            .margin_top(48)
            .margin_end(24)
            .can_target(false)
            .visible(false)
            .build();
        drop_hint.add_css_class("fern-drop-hint");
        let editor_area = gtk::Overlay::builder().child(&editor_stack).build();
        editor_area.add_overlay(&drop_zone);
        editor_area.add_overlay(&drop_hint);
        editor_area.add_controller(file_drop.clone());

        // ---- bottom panel ----
        let terminals = Terminals::new();
        let problems = gtk::ListBox::new();
        problems.add_css_class("navigation-sidebar");
        let problems_scroll = gtk::ScrolledWindow::builder().child(&problems).vexpand(true).build();
        let problems_empty = adw::StatusPage::builder()
            .icon_name("emblem-ok-symbolic")
            .title("No Problems")
            .build();
        problems_empty.add_css_class("compact");
        let problems_stack = gtk::Stack::new();
        problems_stack.add_named(&problems_empty, Some("empty"));
        problems_stack.add_named(&problems_scroll, Some("list"));

        let panel_stack = gtk::Stack::new();
        panel_stack.add_named(&terminals.widget, Some("terminal"));
        panel_stack.add_named(&problems_stack, Some("problems"));
        let references = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let no_refs = adw::StatusPage::builder().icon_name("edit-find-symbolic").title("No References").description("Shift+F12 on a symbol lists its references here").build();
        no_refs.add_css_class("compact");
        no_refs.set_vexpand(true);
        references.append(&no_refs);
        panel_stack.add_named(&references, Some("references"));
        // Run: a Flutter app's output, with reload, restart and stop.
        let run_status = gtk::Label::builder().label("Not running").xalign(0.0).hexpand(true).ellipsize(gtk::pango::EllipsizeMode::End).build();
        run_status.add_css_class("dim-label");
        let run_bar = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        run_bar.add_css_class("fern-run-bar");
        // Run, reload, restart and stop live in the title bar.
        run_bar.append(&run_status);
        let run_empty = adw::StatusPage::builder()
            .icon_name("media-playback-start-symbolic")
            .title("Nothing Running")
            .description("Press F5 to run the project with its extension's runner (Flutter apps, for one)")
            .build();
        run_empty.add_css_class("compact");
        let run_holder = adw::Bin::builder().child(&run_empty).vexpand(true).build();
        let run_page = gtk::Box::new(gtk::Orientation::Vertical, 0);
        run_page.append(&run_bar);
        run_page.append(&run_holder);
        panel_stack.add_named(&run_page, Some("run"));
        let logs_start: Rc<RefCell<Option<Box<dyn Fn(usize)>>>> = Rc::default();
        let ls = logs_start.clone();
        let logs = crate::logs::LogsPanel::new(move |i| {
            if let Some(f) = &*ls.borrow() {
                f(i);
            }
        });
        panel_stack.add_named(&logs.widget, Some("logs"));
        panel_stack.add_named(&debug_view.console, Some("debug-console"));
        let panel_header = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        panel_header.add_css_class("fern-panel-header");
        // GNOME's segmented switcher, as in Settings and Files.
        let panel_switcher = adw::ToggleGroup::new();
        panel_switcher.add_css_class("fern-panel-switcher");
        panel_header.append(&panel_switcher);
        // VS Code's order, with the tabs it lacks at the end.
        // Problems carries its count, as in VS Code.
        let problems_badge = gtk::Label::builder().valign(gtk::Align::Center).visible(false).build();
        problems_badge.add_css_class("fern-badge");
        let problems_tab = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        problems_tab.append(&gtk::Label::new(Some("Problems")));
        problems_tab.append(&problems_badge);
        panel_switcher.add(adw::Toggle::builder().name("problems").child(&problems_tab).build());
        for (name, label) in [("logs", "Logs"), ("debug-console", "Debug Console"), ("terminal", "Terminal"), ("run", "Run"), ("references", "References")] {
            panel_switcher.add(adw::Toggle::builder().name(name).label(label).build());
        }
        panel_header.append(&gtk::Box::builder().hexpand(true).build());
        let new_term = flat_button("list-add-symbolic", "New Terminal (Ctrl+Shift+`)");
        let kill_term = flat_button("user-trash-symbolic", "Kill Terminal");
        new_term.set_action_name(Some("win.new-terminal"));
        panel_header.append(&new_term);
        panel_header.append(&kill_term);
        let close_panel = flat_button("window-close-symbolic", "Close Panel (Ctrl+J)");
        close_panel.set_action_name(Some("win.toggle-panel"));
        panel_header.append(&close_panel);
        let panel = gtk::Box::new(gtk::Orientation::Vertical, 0);
        panel.add_css_class("fern-panel");
        panel.set_height_request(120);
        let tv = terminals.view.clone();
        kill_term.connect_clicked(move |_| {
            if let Some(p) = tv.selected_page() {
                tv.close_page(&p);
            }
        });
        let term_widgets: [gtk::Widget; 2] = [new_term.clone().upcast(), kill_term.clone().upcast()];
        panel_stack.connect_visible_child_name_notify(move |st| {
            let on = st.visible_child_name().as_deref() == Some("terminal");
            for w in &term_widgets {
                w.set_visible(on);
            }
        });
        panel.append(&panel_header);
        panel.append(&panel_stack);
        panel.set_visible(false);

        let v_paned = gtk::Paned::builder()
            .orientation(gtk::Orientation::Vertical)
            .start_child(&editor_area)
            .end_child(&panel)
            .resize_end_child(false)
            .shrink_end_child(false)
            .shrink_start_child(false)
            .wide_handle(false)
            .build();
        let h_paned = gtk::Paned::builder()
            .start_child(&sidebar)
            .end_child(&v_paned)
            .resize_start_child(false)
            .shrink_start_child(false)
            .shrink_end_child(false)
            .position(260)
            .hexpand(true)
            .build();
        h_paned.add_css_class("fern-body");

        // ---- one title bar on top, the status bar below ----
        let status = Self::status_bar();
        scm.set_branch_bar(&status.git);
        header.pack_start(&status.branch);
        status.widget.prepend(&status.activity);
        let body = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        body.append(&switcher);
        body.append(&h_paned);
        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&header);
        toolbar.add_bottom_bar(&status.widget);
        toolbar.set_content(Some(&body));

        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&toolbar));

        let window = adw::ApplicationWindow::builder()
            .application(app)
            .default_width(1280)
            .default_height(820)
            .content(&toasts)
            .title("Fern")
            .icon_name("io.github.tuzkituan.Fern")
            .build();
        window.add_css_class("fern");

        let file_drop_target = file_drop;
        let wb = Rc::new(Workbench {
            window,
            title,
            tabs: RefCell::new(tabs.clone()),
            groups: RefCell::new(vec![(tabs, group_box)]),
            groups_host,
            editor_stack,
            editors: RefCell::default(),
            sidebar,
            sidebar_stack,
            sections,
            timeline,
            previews: RefCell::default(),
            viewers: RefCell::default(),
            tab_drag: RefCell::default(),
            tab_hover: RefCell::default(),
            diff_preview: RefCell::default(),
            task_problems: RefCell::default(),
            last_task: RefCell::default(),
            toolbar: toolbar.clone(),
            zen: RefCell::default(),
            last_escape: Cell::new(0),
            nav: RefCell::default(),
            nav_quiet: Cell::new(false),
            preview: RefCell::default(),
            activity,
            explorer,
            search,
            scm,
            scm_badge,
            diffs: RefCell::default(),
            git_head: RefCell::default(),
            git_marks: RefCell::default(),
            panel,
            panel_stack,
            panel_switcher,
            references,
            run_status: run_status.clone(),
            run_holder: run_holder.clone(),
            run_term: RefCell::default(),
            run_session: RefCell::default(),
            run_device: RefCell::default(),
            run_bar: title_run,
            extensions_view: extensions_view.clone(),
            logs: logs.clone(),
            debug: debug_view.clone(),
            debug_session: RefCell::default(),
            debug_ids: Cell::new(0),
            breakpoints: RefCell::default(),
            v_paned,
            h_paned,
            terminals,
            problems,
            problems_badge,
            problem_rows: RefCell::default(),
            problems_timer: RefCell::default(),
            status,
            settings: RefCell::new(settings),
            lsp: Lsp::new(),
            extensions: RefCell::new(extensions),
            install_offered: RefCell::default(),
            workspace: RefCell::default(),
            files: RefCell::default(),
            launch_choice: RefCell::default(),
            project_settings: RefCell::default(),
            untitled: Cell::new(0),
            css,
            zoom: Cell::new(0),
            force_close: Cell::new(false),
            settings_page: RefCell::default(),
            settings_save: RefCell::default(),
            closed: RefCell::default(),
            recent: RefCell::default(),
            closing_all: Cell::new(false),
        });

        let feedback = {
            let zone = drop_zone.clone();
            let hint = drop_hint.clone();
            let w = Rc::downgrade(&wb);
            let area = editor_area.clone();
            move |state: Option<(gtk::gdk::ModifierType, f64, f64)>| {
                let Some(wb) = w.upgrade() else { return };
                let over_editor = wb.active_editor().is_some();
                match state {
                    Some((m, x, y)) => {
                        let shift = m.contains(gtk::gdk::ModifierType::SHIFT_MASK) && over_editor;
                        // Shift: text drop, so no tint (the caret shows where it goes).
                        zone.set_visible(!shift);
                        hint.set_visible(over_editor && !shift);
                        // Tint where the file will go: a group, or the half
                        // of it a split would take.
                        let (zx, zy, zw, zh) = match wb.drop_spot(&area, x, y) {
                            Some((_, side, (gx, gy, gw, gh))) => match side {
                                -1 => (gx, gy, gw / 2, gh),
                                1 => (gx + gw / 2, gy, gw - gw / 2, gh),
                                _ => (gx, gy, gw, gh),
                            },
                            None => (0, 0, area.width(), area.height()),
                        };
                        zone.set_margin_start(zx);
                        zone.set_margin_top(zy);
                        zone.set_margin_end((area.width() - zx - zw).max(0));
                        zone.set_margin_bottom((area.height() - zy - zh).max(0));
                    }
                    None => {
                        zone.set_visible(false);
                        hint.set_visible(false);
                    }
                }
            }
        };
        let f = feedback.clone();
        file_drop_target.connect_enter(move |t, x, y| {
            f(Some((t.current_event_state(), x, y)));
            gtk::gdk::DragAction::COPY
        });
        let f = feedback.clone();
        file_drop_target.connect_motion(move |t, x, y| {
            f(Some((t.current_event_state(), x, y)));
            gtk::gdk::DragAction::COPY
        });
        let f = feedback.clone();
        file_drop_target.connect_leave(move |_| f(None));
        let w = Rc::downgrade(&wb);
        let area = editor_area.clone();
        file_drop_target.connect_drop(move |t, value, x, y| {
            feedback(None);
            let (Some(wb), Ok(list)) = (w.upgrade(), value.get::<gtk::gdk::FileList>()) else { return false };
            let paths: Vec<PathBuf> = list.files().iter().filter_map(|f| f.path()).collect();
            // Shift over an editor: insert the paths (workspace-relative) at the drop point.
            if t.current_event_state().contains(gtk::gdk::ModifierType::SHIFT_MASK)
                && let Some(e) = wb.active_editor() {
                    let root = wb.workspace.borrow().clone();
                    let text = paths
                        .iter()
                        .map(|p| root.as_ref().and_then(|r| p.strip_prefix(r).ok()).unwrap_or(p).to_string_lossy().into_owned())
                        .collect::<Vec<_>>()
                        .join(" ");
                    if let Some(pt) = area.compute_point(&e.view, &gtk::graphene::Point::new(x as f32, y as f32)) {
                        let (bx, by) = e.view.window_to_buffer_coords(gtk::TextWindowType::Widget, pt.x() as i32, pt.y() as i32);
                        if let Some(mut it) = e.view.iter_at_location(bx, by) {
                            e.buffer.begin_user_action();
                            e.buffer.insert(&mut it, &text);
                            e.buffer.end_user_action();
                            e.view.grab_focus();
                            return true;
                        }
                    }
                }
            // On a group's left or right edge: open in a new group there.
            let spot = wb.drop_spot(&area, x, y);
            if let Some((group, side, _)) = &spot
                && paths.iter().any(|p| p.is_file()) {
                    wb.set_active_group(group);
                    if *side != 0 {
                        wb.add_group_beside(*side > 0);
                    }
                }
            let split = spot.is_some_and(|s| s.1 != 0);
            for path in paths {
                if path.is_dir() {
                    wb.open_folder(&path);
                } else if split {
                    wb.open_in_active_group(&path);
                } else {
                    wb.open_file(&path);
                }
            }
            true
        });
        sidebar_toggle.bind_property("active", &wb.sidebar, "visible").bidirectional().sync_create().build();
        sidebar_toggle.set_active(true);
        wb.setup_actions(app);
        wb.connect_signals();
        wb.apply_settings();
        wb.show_sidebar_page("explorer");
        wb.update_status();
        let w = Rc::downgrade(&wb);
        wb.debug.eval.connect_activate(move |entry| {
            if let Some(wb) = w.upgrade() {
                let text = entry.text().to_string();
                entry.set_text("");
                wb.debug_evaluate(&text);
            }
        });
        let w = Rc::downgrade(&wb);
        timeline_pick.replace(Some(Box::new(move |e| {
            if let Some(wb) = w.upgrade() {
                wb.open_timeline_entry(e);
            }
        })));
        // Filled while open only: it runs git.
        let w = Rc::downgrade(&wb);
        wb.timeline.widget.connect_map(move |_| {
            if let Some(wb) = w.upgrade() {
                wb.refresh_timeline();
            }
        });
        let w = Rc::downgrade(&wb);
        logs_start.replace(Some(Box::new(move |i| {
            if let Some(wb) = w.upgrade() {
                wb.start_log(i);
            }
        })));
        wb.extensions_changed();
        for e in extension_errors {
            wb.toast(&format!("Extension not loaded: {e}"));
        }
        if let Some(e) = settings_error {
            wb.toast(&format!("Settings file has an error, using defaults: {e}"));
        }
        wb
    }

    fn status_bar() -> StatusBar {
        let label = || {
            let l = gtk::Label::new(None);
            l.set_margin_start(6);
            l.set_margin_end(6);
            l
        };
        // Under the Git view's header: branch, sync and the git spinner.
        let git = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        git.set_margin_start(8);
        git.set_margin_end(8);
        // The branch goes in the title bar.
        let branch = gtk::Button::builder().action_name("win.checkout").tooltip_text("Checkout Branch").visible(false).build();
        branch.add_css_class("flat");
        let sync = gtk::Box::builder().spacing(6).visible(false).margin_start(6).margin_end(6).build();
        sync.append(&adw::Spinner::new());
        let sync_label = gtk::Label::new(None);
        sync_label.add_css_class("dim-label");
        sync.append(&sync_label);
        git.append(&sync);
        // Pull then push, with the counts.
        let sync_button = gtk::Button::builder().tooltip_text("Synchronize Changes").visible(false).build();
        sync_button.add_css_class("flat");
        sync_button.connect_clicked(|b| {
            let _ = b.activate_action("win.git-sync", None);
        });
        git.append(&sync_button);

        // After the views' switches: problems, language server progress, task messages.
        let activity = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        let lsp = label();
        lsp.add_css_class("dim-label");
        // Long progress text must never widen the window.
        lsp.set_ellipsize(gtk::pango::EllipsizeMode::End);
        lsp.set_max_width_chars(32);
        lsp.set_width_chars(1);
        let message = label();
        message.add_css_class("fern-message");
        message.set_ellipsize(gtk::pango::EllipsizeMode::End);
        message.set_max_width_chars(40);
        // Shown only when there is something to fix.
        let problems = gtk::Button::builder()
            .child(&adw::ButtonContent::builder().icon_name("dialog-warning-symbolic").build())
            .action_name("win.show-problems")
            .visible(false)
            .build();
        problems.add_css_class("flat");
        activity.append(&problems);
        activity.append(&lsp);
        activity.append(&message);

        // The status bar; the views' switches and `activity` go in front.
        let widget = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        widget.add_css_class("fern-statusbar");
        widget.append(&gtk::Box::builder().hexpand(true).build());
        let position = gtk::Button::builder().action_name("win.goto-line").tooltip_text("Go to Line").build();
        position.add_css_class("flat");
        widget.append(&position);
        let indent = label();
        widget.append(&indent);
        let utf8 = label();
        utf8.set_text("UTF-8");
        widget.append(&utf8);
        let eol = label();
        widget.append(&eol);
        let language = label();
        widget.append(&language);
        let panel = gtk::Button::builder().icon_name("utilities-terminal-symbolic").tooltip_text("Toggle Panel (Ctrl+J)").action_name("win.toggle-panel").margin_start(4).build();
        panel.add_css_class("flat");
        widget.append(&panel);
        StatusBar { widget, git, activity, sync_button, sync, sync_label, branch, problems, lsp, position, indent, eol, language, utf8, message }
    }

    fn setup_actions(self: &Rc<Self>, _app: &adw::Application) {
        // Zen mode: Escape twice in quick succession leaves it.
        let esc = gtk::EventControllerKey::new();
        esc.set_propagation_phase(gtk::PropagationPhase::Capture);
        let w = Rc::downgrade(self);
        esc.connect_key_pressed(move |_, key, _, _| {
            let Some(wb) = w.upgrade() else { return glib::Propagation::Proceed };
            if key != gtk::gdk::Key::Escape || wb.zen.borrow().is_none() {
                return glib::Propagation::Proceed;
            }
            let now = glib::monotonic_time();
            if now - wb.last_escape.replace(now) < 600_000 {
                wb.toggle_zen();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        self.window.add_controller(esc);
        let mut names: Vec<&str> = COMMANDS.iter().map(|c| c.action).collect();
        names.extend(keymap::BINDINGS.iter().map(|b| b.action));
        names.sort();
        names.dedup();
        for name in names {
            let action = gio::SimpleAction::new(name, None);
            let w = Rc::downgrade(self);
            action.connect_activate(move |a, _| {
                if let Some(wb) = w.upgrade() {
                    wb.run_action(a.name().as_str());
                }
            });
            self.window.add_action(&action);
        }
        // Install button on a "server not installed" toast or in Settings.
        let install = gio::SimpleAction::new("install-server", Some(glib::VariantTy::STRING));
        let w = Rc::downgrade(self);
        install.connect_activate(move |_, v| {
            if let (Some(wb), Some(name)) = (w.upgrade(), v.and_then(|v| v.get::<String>())) {
                wb.install_server(&name);
            }
        });
        self.window.add_action(&install);
        let ext_cmd = gio::SimpleAction::new("extension-command", Some(glib::VariantTy::STRING));
        let w = Rc::downgrade(self);
        ext_cmd.connect_activate(move |_, v| {
            if let (Some(wb), Some(title)) = (w.upgrade(), v.and_then(|v| v.get::<String>())) {
                wb.run_extension_command(&title);
            }
        });
        self.window.add_action(&ext_cmd);
        let w = Rc::downgrade(self);
        let w2 = Rc::downgrade(self);
        let w3 = Rc::downgrade(self);
        Keymap::install(
            &self.window,
            move || {
                let Some(wb) = w.upgrade() else { return keymap::Context { in_terminal: false, in_editor: false } };
                let focus = gtk::prelude::GtkWindowExt::focus(&wb.window);
                let in_terminal = focus.as_ref().is_some_and(|f| f.is::<vte4::Terminal>() || f.ancestor(vte4::Terminal::static_type()).is_some());
                let in_editor = match (&focus, wb.active_editor()) {
                    (Some(f), Some(e)) => f == e.view.upcast_ref::<gtk::Widget>(),
                    _ => false,
                };
                keymap::Context { in_terminal, in_editor }
            },
            move |action| w2.upgrade().is_some_and(|wb| wb.run_action(action)),
            move |text| {
                if let Some(wb) = w3.upgrade() {
                    wb.status.message.set_text(text.as_deref().unwrap_or(""));
                }
            },
        );
        // The mouse's back and forward side buttons.
        let side = gtk::GestureClick::builder().button(0).build();
        side.set_propagation_phase(gtk::PropagationPhase::Capture);
        let w = Rc::downgrade(self);
        side.connect_pressed(move |g, _, _, _| {
            let forward = match g.current_button() {
                8 => false,
                9 => true,
                _ => return,
            };
            if let Some(wb) = w.upgrade() {
                wb.navigate(forward);
                g.set_state(gtk::EventSequenceState::Claimed);
            }
        });
        self.window.add_controller(side);
    }

    /// Runs a command. Returns false when it does not apply here (an editor
    /// command with no editor, Ctrl+C with a selection), so the key falls
    /// through to the focused widget.
    fn run_action(self: &Rc<Self>, name: &str) -> bool {
        let editor = self.active_editor();
        // Editor commands need an editor.
        let editor_cmds = [
            "toggle-comment", "add-comment", "remove-comment", "delete-line", "insert-line-below", "insert-line-above",
            "move-line-up", "move-line-down", "copy-line-up", "copy-line-down", "select-line", "select-next-match",
            "indent", "outdent", "jump-to-bracket", "cut-line", "copy-line", "redo", "trim-whitespace", "format",
            "rename", "complete", "find", "replace", "find-next", "find-prev", "goto-symbol", "goto-definition",
            "next-problem", "prev-problem", "save", "save-as", "add-cursor-above", "add-cursor-below",
            "select-all-matches", "cursor-undo", "cursors-line-ends", "paste", "fold", "unfold", "fold-all",
            "unfold-all", "fold-recursive", "unfold-recursive", "quick-fix", "signature-help", "find-references", "call-hierarchy",
            "peek-definition", "next-change", "prev-change", "expand-selection", "shrink-selection",
        ];
        if editor.is_none() && matches!(name, "find" | "find-next" | "find-prev") {
            let child = self.tabs().selected_page().map(|p| p.child());
            let diff = self.diffs.borrow().iter().find(|d| child.as_ref() == Some(d.root.upcast_ref())).cloned();
            if let Some(d) = diff {
                d.find(name);
                return true;
            }
        }
        if editor_cmds.contains(&name) && editor.is_none() {
            return false;
        }
        if let Some(e) = &editor {
            let handled = match name {
                "toggle-comment" => { e.comment_lines(None); true }
                "expand-selection" => { crate::smart_select::expand(e); true }
                "shrink-selection" => { crate::smart_select::shrink(e); true }
                "add-comment" => { e.comment_lines(Some(true)); true }
                "remove-comment" => { e.comment_lines(Some(false)); true }
                "delete-line" => { e.delete_line(); true }
                "insert-line-below" => { e.insert_line(true); true }
                "insert-line-above" => { e.insert_line(false); true }
                "move-line-up" => { e.shift_lines(false, false); true }
                "move-line-down" => { e.shift_lines(true, false); true }
                "copy-line-up" => { e.shift_lines(false, true); true }
                "copy-line-down" => { e.shift_lines(true, true); true }
                "select-line" => { e.select_line(); true }
                "select-next-match" => {
                    if !multicursor::add_next_match(&e.view) {
                        e.select_next_match();
                    }
                    true
                }
                "add-cursor-above" => { multicursor::add_vertical(&e.view, true); true }
                "add-cursor-below" => { multicursor::add_vertical(&e.view, false); true }
                "select-all-matches" => { multicursor::select_all_matches(&e.view); true }
                "cursor-undo" => { multicursor::undo_last(&e.view); true }
                "cursors-line-ends" => { multicursor::cursors_at_line_ends(&e.view); true }
                "cut-line" | "copy-line" if multicursor::active(&e.view) => {
                    let text = multicursor::texts(&e.view).join("\n");
                    e.view.clipboard().set_text(&text);
                    if name == "cut-line" {
                        multicursor::delete_selections(&e.view);
                    }
                    true
                }
                "paste" if multicursor::active(&e.view) => {
                    let view = e.view.clone();
                    glib::spawn_future_local(async move {
                        if let Ok(Some(text)) = view.clipboard().read_text_future().await {
                            multicursor::paste(&view, &text);
                        }
                    });
                    true
                }
                "quick-fix" => { crate::intel::quick_fix(e); true }
                "next-change" | "prev-change" => {
                    if !crate::editor_git::step_change(e, name == "next-change") {
                        self.toast("No changes in this file");
                    }
                    true
                }
                "signature-help" => { crate::intel::signature_help(e); true }
                "fold" => { e.folding.fold_at_caret(); true }
                "unfold" => { e.folding.unfold_at_caret(); true }
                "fold-all" => { e.folding.fold_all(); true }
                "unfold-all" => { e.folding.unfold_all(); true }
                "fold-recursive" => { e.folding.fold_recursive(true); true }
                "unfold-recursive" => { e.folding.fold_recursive(false); true }
                "indent" => { e.indent(true); true }
                "outdent" => { e.indent(false); true }
                "jump-to-bracket" => { e.jump_to_bracket(); true }
                "cut-line" => return e.cut_or_copy_line(true),
                "copy-line" => return e.cut_or_copy_line(false),
                "redo" => { e.redo(); true }
                "trim-whitespace" => { e.trim_trailing_whitespace(); true }
                "find-next" => { e.find_step(true); true }
                "find-prev" => { e.find_step(false); true }
                _ => false,
            };
            if handled {
                return true;
            }
        }
        if let Some(n) = name.strip_prefix("tab-").and_then(|n| n.parse::<i32>().ok()) {
            if n <= self.tabs().n_pages() {
                { let t = self.tabs(); t.set_selected_page(&t.nth_page(n - 1)) };
            }
            return true;
        }
        match name {
            "new-file" => {
                self.new_editor();
            }
            "open-file" => self.choose_file(),
            "open-folder" => self.choose_folder(),
            "save" => {
                if let Some(e) = editor {
                    self.save(&e, false);
                }
            }
            "save-as" => {
                if let Some(e) = editor {
                    self.save(&e, true);
                }
            }
            "save-all" => {
                for e in self.editors.borrow().clone() {
                    if e.is_dirty() && e.path.borrow().is_some() {
                        self.save(&e, false);
                    }
                }
            }
            "close-tab" => {
                if let Some(page) = self.tabs().selected_page() {
                    self.tabs().close_page(&page);
                }
            }
            "find" | "replace" => {
                if let Some(e) = editor {
                    e.show_find(name == "replace");
                }
            }
            "goto-line" => self.palette(":"),
            "quick-open" => self.palette(""),
            "command-palette" => self.palette(">"),
            "goto-definition" => self.goto_definition(),
            "peek-definition" => self.peek_definition(),
            "find-references" => self.find_references(),
            "call-hierarchy" => self.call_hierarchy(),
            "workspace-symbols" => self.workspace_symbols(),
            "split-editor" => self.split_editor(),
            "run-app" => self.run_app(),
            "stop-app" => match self.debug_session.borrow().is_some() {
                true => self.stop_debug(),
                false => self.run_stop(),
            },
            "run-reload" | "run-restart" => match self.debug_session.borrow().is_some() {
                true => self.debug_reload(name == "run-restart"),
                false => self.run_reload(name == "run-restart"),
            },
            "debug-continue" => self.start_debug(),
            "debug-select" => {
                if let Some(root) = self.active_root() {
                    self.launch_choice.borrow_mut().remove(&root);
                }
                self.start_debug();
            }
            "debug-pause" => self.debug_step("pause"),
            "debug-step-over" => self.debug_step("next"),
            "debug-step-into" => self.debug_step("stepIn"),
            "debug-step-out" => self.debug_step("stepOut"),
            "toggle-breakpoint" => {
                if let Some(e) = self.active_editor()
                    && let Some(path) = e.path.borrow().clone()
                {
                    self.toggle_breakpoint(&path, e.cursor().0 as u32);
                }
            }
            "show-debug" => self.show_sidebar_page("debug"),
            "show-debug-console" => self.show_panel_page("debug-console"),
            "run-select-device" => self.select_device(None),
            "show-logs" => self.show_panel_page("logs"),
            "new-extension" => self.new_extension(),
            "extension-guide" => self.extension_guide(),
            "check-for-updates" => self.check_for_updates(true),
            "open-extensions-folder" => {
                let dir = crate::extensions::user_dir();
                let _ = std::fs::create_dir_all(&dir);
                gtk::FileLauncher::new(Some(&gio::File::for_path(&dir))).launch(Some(&self.window), gio::Cancellable::NONE, |_| {});
            }
            "git-sync" => self.scm.run_action("sync"),
            "git-stash" => self.scm.run_action("stash"),
            "git-stash-untracked" => self.scm.run_action("stash-untracked"),
            "git-stash-pop" => self.scm.run_action("stash-pop"),
            "git-stash-apply" => self.scm.run_action("stash-apply"),
            "markdown-preview" => self.markdown_preview(false),
            "markdown-preview-side" => self.markdown_preview(true),
            "zen-mode" => self.toggle_zen(),
            "copy-file-path" | "copy-relative-file-path" => {
                let Some(path) = self.active_editor().and_then(|e| e.path.borrow().clone()) else { return false };
                let root = self.workspace.borrow().clone();
                let shown = match root.as_deref().and_then(|r| path.strip_prefix(r).ok()) {
                    Some(rel) if name == "copy-relative-file-path" => rel.to_path_buf(),
                    _ => path.clone(),
                };
                self.window.clipboard().set_text(&shown.to_string_lossy());
                self.toast(&format!("Copied {}", shown.display()));
            }
            "file-history" => self.file_history(None),
            "git-open-remote" => self.remote_link(true),
            n if n.starts_with("git-line-") || n.starts_with("git-file-changes-") || n.ends_with("-line-commit") || n == "git-toggle-file-blame" => {
                self.git_line_command(n)
            }
            "git-copy-remote-link" => self.remote_link(false),
            "git-rebase-continue" | "git-rebase-abort" | "git-merge-abort" => {
                let Some(root) = self.scm.status.borrow().as_ref().map(|s| s.root.clone()) else { return false };
                let (args, done): (&[&str], &'static str) = match name {
                    // No editor to open for the message: keep git's.
                    "git-rebase-continue" => (&["-c", "core.editor=true", "rebase", "--continue"], "Rebase continued"),
                    "git-rebase-abort" => (&["rebase", "--abort"], "Rebase aborted"),
                    _ => (&["merge", "--abort"], "Merge aborted"),
                };
                self.git_then_refresh(root, args.iter().map(|a| a.to_string()).collect(), done);
            }
            "nav-back" => self.navigate(false),
            "nav-forward" => self.navigate(true),
            "focus-group-1" => self.focus_group(0),
            "focus-group-2" => self.focus_group(1),
            "focus-group-3" => self.focus_group(2),
            "move-editor-right" => self.move_editor(true),
            "move-editor-left" => self.move_editor(false),
            "goto-symbol" => self.goto_symbol(),
            "next-problem" => self.step_problem(true),
            "prev-problem" => self.step_problem(false),
            "format" => {
                if let Some(e) = editor {
                    self.format(&e, None);
                }
            }
            "rename" => self.rename_symbol(),
            "open-recent" => self.open_recent(),
            "close-all" => self.close_all(),
            "reopen-closed" => {
                let path = self.closed.borrow_mut().pop();
                if let Some(p) = path {
                    self.open_file(&p);
                }
            }
            "replace-in-files" => {
                self.show_sidebar_page("search");
                self.search.show_replace(true);
                self.search.entry.grab_focus();
            }
            "git-commit" => {
                self.show_sidebar_page("scm");
                self.scm.focus_message();
            }
            "color-theme" => self.pick_color_theme(),
            "settings-toml" => {
                self.open_file(&Settings::path());
            }
            "complete" => {
                if let Some(e) = editor {
                    sourceview5::prelude::ViewExt::completion(&e.view).show();
                }
            }
            "toggle-sidebar" => self.sidebar.set_visible(!self.sidebar.is_visible()),
            "toggle-panel" => {
                let show = !self.panel.is_visible();
                self.show_panel(show);
                if show && self.panel_stack.visible_child_name().as_deref() == Some("terminal") {
                    self.ensure_terminal();
                }
            }
            "toggle-terminal" => {
                let on_terminal = self.panel_stack.visible_child_name().as_deref() == Some("terminal");
                if self.panel.is_visible() && on_terminal {
                    self.show_panel(false);
                } else {
                    self.show_panel_page("terminal");
                    self.ensure_terminal();
                    self.terminals.focus();
                }
            }
            "split-terminal" => {
                self.show_panel_page("terminal");
                self.terminals.split(self.active_root().as_deref());
            }
            "kill-terminal" => self.terminals.kill_current(),
            "run-task" => self.pick_task(None),
            "run-build-task" => self.pick_task(Some(crate::tasks::Group::Build)),
            "run-test-task" => self.pick_task(Some(crate::tasks::Group::Test)),
            "rerun-task" => match self.last_task.borrow().clone() {
                Some(t) => self.run_task(t),
                None => self.pick_task(None),
            },
            "new-terminal" => {
                self.show_panel_page("terminal");
                self.terminals.spawn(self.active_root().as_deref());
            }
            "show-explorer" => self.show_sidebar_page("explorer"),
            "show-extensions" => self.show_sidebar_page("extensions"),
            "reload-extensions" => {
                let (exts, errors) = crate::extensions::load();
                self.extensions.replace(exts);
                for e in errors {
                    self.toast(&format!("Extension not loaded: {e}"));
                }
                self.extensions_changed();
                self.toast("Extensions reloaded");
            }
            "show-search" => {
                self.show_sidebar_page("search");
                if let Some(e) = &editor
                    && let Some((s, end)) = e.buffer.selection_bounds()
                        && s.line() == end.line() {
                            self.search.entry.set_text(&e.buffer.text(&s, &end, false));
                        }
                self.search.entry.grab_focus();
            }
            "show-problems" => self.show_panel_page("problems"),
            "show-scm" => {
                self.show_sidebar_page("scm");
                self.scm.refresh();
            }
            "checkout" => self.pick_branch(),
            "git-pull" | "git-push" | "git-fetch" => {
                let _ = WidgetExt::activate_action(&self.scm.widget, &format!("scm.{}", &name[4..]), None);
            }
            "toggle-minimap" => self.change_setting(Box::new(|s| s.minimap = !s.minimap)),
            "toggle-wrap" => self.change_setting(Box::new(|s| s.word_wrap = !s.word_wrap)),
            "zoom-in" => self.set_zoom(self.zoom.get() + 1),
            "zoom-out" => self.set_zoom(self.zoom.get() - 1),
            "zoom-reset" => self.set_zoom(0),
            "next-tab" => {
                self.tabs().select_next_page();
            }
            "prev-tab" => {
                self.tabs().select_previous_page();
            }
            "settings" => self.open_settings(false),
            "refresh" => {
                self.explorer.refresh();
                self.files.take();
            }
            "shortcuts" => self.open_settings(true),
            "about" => {
                let about = adw::AboutDialog::builder()
                    .application_name("Fern")
                    .application_icon("io.github.tuzkituan.Fern")
                    .version(env!("CARGO_PKG_VERSION"))
                    .developer_name("Tuan Nguyen")
                    .comments("A code editor for GNOME")
                    .license_type(gtk::License::MitX11)
                    .build();
                about.present(Some(&self.window));
            }
            _ => return false,
        }
        true
    }

    fn connect_signals(self: &Rc<Self>) {
        for (name, b) in &self.activity {
            let w = Rc::downgrade(self);
            let name = name.clone();
            b.connect_clicked(move |_| {
                let Some(wb) = w.upgrade() else { return };
                let current = wb.sidebar_stack.visible_child_name();
                if wb.sidebar.is_visible() && current.as_deref() == Some(name.as_str()) {
                    wb.sidebar.set_visible(false);
                } else {
                    wb.show_sidebar_page(&name);
                }
            });
        }
        let w = Rc::downgrade(self);
        self.panel_switcher.connect_active_name_notify(move |g| {
            let (Some(wb), Some(name)) = (w.upgrade(), g.active_name()) else { return };
            wb.panel_stack.set_visible_child_name(&name);
            if name == "terminal" {
                wb.ensure_terminal();
            }
        });

        let w = Rc::downgrade(self);
        *self.explorer.on_open.borrow_mut() = Some(Box::new(move |path, keep| {
            if let Some(wb) = w.upgrade() {
                wb.open_from_explorer(&path, keep);
            }
        }));
        let w = Rc::downgrade(self);
        *self.explorer.on_history.borrow_mut() = Some(Box::new(move |path| {
            if let Some(wb) = w.upgrade() {
                wb.file_history(Some(path));
            }
        }));
        let w = Rc::downgrade(self);
        *self.explorer.on_changed.borrow_mut() = Some(Box::new(move || {
            if let Some(wb) = w.upgrade() {
                wb.files.take();
            }
        }));
        let w = Rc::downgrade(self);
        *self.search.on_open.borrow_mut() = Some(Box::new(move |path, line, col| {
            if let Some(wb) = w.upgrade()
                && let Some(e) = wb.open_from_explorer(&path, false) {
                    e.goto(line, col);
                }
        }));

        let w = Rc::downgrade(self);
        *self.search.on_replaced.borrow_mut() = Some(Box::new(move |files| {
            let Some(wb) = w.upgrade() else { return };
            for e in wb.editors.borrow().iter() {
                let path = e.path.borrow().clone();
                if let Some(p) = path.filter(|p| files.contains(p)) {
                    if e.is_dirty() {
                        wb.toast(&format!("{} has unsaved changes and was not reloaded", e.title()));
                    } else {
                        let (l, c) = e.cursor();
                        if e.load(&p).is_ok() {
                            e.goto(l, c);
                        }
                    }
                }
            }
            wb.scm.schedule_refresh();
        }));

        let w = Rc::downgrade(self);
        let w2 = Rc::downgrade(self);
        let w3 = Rc::downgrade(self);
        let w4 = Rc::downgrade(self);
        let w5 = Rc::downgrade(self);
        let w6 = Rc::downgrade(self);
        *self.scm.callbacks.borrow_mut() = Some(git::Callbacks {
            open_diff: Box::new(move |root, rel, staged, status| {
                if let Some(wb) = w.upgrade() {
                    wb.open_diff(root, rel, staged, status);
                }
            }),
            open_file: Box::new(move |path| {
                if let Some(wb) = w2.upgrade() {
                    wb.open_file(&path);
                }
            }),
            changed: Box::new(move |st| {
                if let Some(wb) = w3.upgrade() {
                    wb.git_changed(st);
                }
            }),
            worktree: Box::new(move || {
                if let Some(wb) = w5.upgrade() {
                    wb.reload_unmodified();
                }
            }),
            open_commit_file: Box::new(move |root, hash, status, rel| {
                if let Some(wb) = w6.upgrade() {
                    wb.open_commit_diff(root, hash, status, rel, rel, None);
                }
            }),
            busy: Box::new(move |label| {
                if let Some(wb) = w4.upgrade() {
                    wb.status.sync.set_visible(label.is_some());
                    wb.status.sync_label.set_text(label.unwrap_or(""));
                }
            }),
        });
        let w = Rc::downgrade(self);
        self.window.connect_is_active_notify(move |win| {
            let Some(wb) = w.upgrade() else { return };
            if win.is_active() {
                wb.scm.schedule_refresh();
            } else if wb.settings.borrow().auto_save == "focus_change" {
                wb.save_all_quietly();
            }
        });

        let w = Rc::downgrade(self);
        self.problems.connect_row_activated(move |_, row| {
            let Some(wb) = w.upgrade() else { return };
            let target = wb.problem_rows.borrow().get(row.index() as usize).cloned();
            if let Some((path, line, col)) = target {
                wb.open_location(&path, line, col);
            }
        });

        let w = Rc::downgrade(self);
        *self.lsp.on_diagnostics.borrow_mut() = Some(Box::new(move |uri| {
            if let Some(wb) = w.upgrade() {
                wb.diagnostics_changed(uri);
            }
        }));
        let w = Rc::downgrade(self);
        let w2 = Rc::downgrade(self);
        // Edits a server sends itself (from code action commands).
        *self.lsp.on_apply_edit.borrow_mut() = Some(Box::new(move |edit, utf8| {
            w2.upgrade().is_some_and(|wb| wb.apply_workspace_edit(edit, utf8) > 0)
        }));
        let w3 = Rc::downgrade(self);
        *self.lsp.on_notification.borrow_mut() = Some(Box::new(move |server, method, params| {
            if let Some(wb) = w3.upgrade() {
                wb.lsp_notification(server, method, params);
            }
        }));
        *self.lsp.on_status.borrow_mut() = Some(Box::new(move |text| {
            if let Some(wb) = w.upgrade() {
                wb.status.lsp.set_text(&text);
            }
        }));

        let (first, first_box) = self.groups.borrow()[0].clone();
        self.wire_group(&first, &first_box);

        let w = Rc::downgrade(self);
        self.terminals.on_open.replace(Some(Rc::new(move |path, line, col| {
            let Some(wb) = w.upgrade() else { return };
            if let Some(e) = wb.open_file(&path)
                && line > 0 {
                    e.goto(line as i32 - 1, col.saturating_sub(1) as i32);
                    e.view.grab_focus();
                }
        })));
        let w = Rc::downgrade(self);
        self.terminals.view.connect_n_pages_notify(move |v| {
            let Some(wb) = w.upgrade() else { return };
            if v.n_pages() == 0 && wb.panel_stack.visible_child_name().as_deref() == Some("terminal") {
                wb.show_panel(false);
            }
        });

        let w = Rc::downgrade(self);
        adw::StyleManager::default().connect_dark_notify(move |_| {
            if let Some(wb) = w.upgrade() {
                wb.apply_theme();
            }
        });

        let w = Rc::downgrade(self);
        self.window.connect_close_request(move |_| {
            let Some(wb) = w.upgrade() else { return glib::Propagation::Proceed };
            wb.close_request()
        });
    }

    // ---- layout ----

    fn show_sidebar_page(&self, name: &str) {
        self.sidebar.set_visible(true);
        self.sidebar_stack.set_visible_child_name(name);
        for (n, b) in &self.activity {
            if n == name {
                b.add_css_class("active");
            } else {
                b.remove_css_class("active");
            }
        }
    }

    fn show_panel(&self, show: bool) {
        if show && !self.panel.is_visible() {
            self.panel.set_visible(true);
            let h = self.v_paned.height();
            if h > 0 && (self.v_paned.position() <= 0 || self.v_paned.position() >= h - 60) {
                self.v_paned.set_position((h * 2 / 3).max(h - 300));
            }
        } else if !show {
            self.panel.set_visible(false);
            if let Some(e) = self.active_editor() {
                e.view.grab_focus();
            }
        }
    }

    fn show_panel_page(&self, name: &str) {
        self.show_panel(true);
        self.panel_switcher.set_active_name(Some(name));
        self.panel_stack.set_visible_child_name(name);
    }

    fn ensure_terminal(&self) {
        if self.terminals.view.n_pages() == 0 {
            self.terminals.spawn(self.active_root().as_deref());
        }
    }

    fn toast(&self, text: &str) {
        toast(&self.status.widget, text);
    }

    // ---- settings and theme ----

    fn apply_settings(&self) {
        let s = self.settings.borrow().clone();
        // The color theme's kind sets the interface's, as in VS Code.
        adw::StyleManager::default().set_color_scheme(if s.auto_detect_color_scheme {
            adw::ColorScheme::Default
        } else if crate::settings::theme_dark(&s.color_theme) {
            adw::ColorScheme::ForceDark
        } else {
            adw::ColorScheme::ForceLight
        });
        crate::settings::apply_app_font(&s.app_font);
        for e in self.editors.borrow().iter() {
            e.apply_settings(&self.effective_settings(e));
        }
        self.terminals.configure(&s.terminal_font, &s.terminal_shell, s.terminal_scrollback);
        self.explorer.set_exclude(s.exclude.clone());
        self.search.set_exclude(s.exclude.clone());
        self.apply_font();
        self.apply_theme();
        self.update_status();
    }

    /// Applies a change from the Settings tab (or a toggle command), then
    /// saves the file shortly after.
    fn change_setting(self: &Rc<Self>, change: Change) {
        let before = self.settings.borrow().clone();
        change(&mut self.settings.borrow_mut());
        if *self.settings.borrow() == before {
            return;
        }
        if before.exclude != self.settings.borrow().exclude {
            self.files.take();
        }
        self.apply_settings();
        if let Some(id) = self.settings_save.take() {
            id.remove();
        }
        let w = Rc::downgrade(self);
        let id = glib::timeout_add_local_once(std::time::Duration::from_millis(300), move || {
            let Some(wb) = w.upgrade() else { return };
            wb.settings_save.take();
            wb.settings.borrow().save();
            // Keep an open, unedited settings.toml tab in step with the file.
            let open = wb.editors.borrow().iter().find(|e| e.path.borrow().as_deref() == Some(Settings::path().as_path())).cloned();
            if let Some(e) = open.filter(|e| !e.is_dirty()) {
                let _ = e.load(&Settings::path());
            }
        });
        self.settings_save.replace(Some(id));
    }

    fn open_settings(self: &Rc<Self>, shortcuts: bool) {
        let existing = self.settings_page.borrow().clone();
        let page = match existing {
            Some(p) => p,
            None => {
                let w = Rc::downgrade(self);
                let w2 = Rc::downgrade(self);
                let p = SettingsPage::new(
                    &self.settings.borrow(),
                    COMMANDS,
                    self.server_infos(),
                    move |change| {
                        if let Some(wb) = w.upgrade() {
                            wb.change_setting(change);
                        }
                    },
                    move || {
                        if let Some(wb) = w2.upgrade() {
                            wb.open_file(&Settings::path());
                        }
                    },
                );
                let tab = self.tabs().append(&p.root);
                tab.set_title("Settings");
                tab.set_icon(Some(&gio::ThemedIcon::new("emblem-system-symbolic")));
                self.settings_page.replace(Some(p.clone()));
                p
            }
        };
        self.select_widget(&page.root);
        if shortcuts {
            page.show_shortcuts();
        } else {
            page.show_settings();
        }
    }

    fn apply_font(&self) {
        let desc = gtk::pango::FontDescription::from_string(&self.settings.borrow().font);
        let family = desc.family().map(|f| f.to_string()).unwrap_or_else(|| "Monospace".into());
        let size = if desc.size() > 0 { desc.size() / gtk::pango::SCALE } else { 11 };
        let size = (size + self.zoom.get()).max(6);
        // Panels share the editor theme's background, so the window reads as one
        // surface; separators are a faint line in the theme's text color.
        let scheme = sourceview5::StyleSchemeManager::default().scheme(&self.scheme_id());
        let text = scheme.as_ref().and_then(|s| s.style("text"));
        // Only when the scheme suits the interface's mode: a light scheme's
        // background under dark mode's light text would hide the text.
        let suits = crate::settings::scheme_is_dark(&self.scheme_id()).is_none_or(|d| d == adw::StyleManager::default().is_dark());
        let bg = text.as_ref().and_then(|t| t.background()).map(|c| c.to_string()).filter(|_| suits);
        let vars = match bg {
            Some(bg) => format!("window.fern {{ --fern-bg: {bg}; --fern-line: alpha(currentColor, 0.09); }}"),
            None => "window.fern { --fern-bg: var(--view-bg-color); --fern-line: alpha(currentColor, 0.09); }".to_string(),
        };
        self.css.load_from_string(&format!(
            "{vars}\n.fern-editor {{ font-family: \"{family}\", monospace; font-size: {size}pt; line-height: 1.4; }}"
        ));
    }

    fn set_zoom(&self, z: i32) {
        self.zoom.set(z.clamp(-6, 24));
        self.apply_font();
    }

    fn scheme_id(&self) -> String {
        let s = self.settings.borrow();
        s.active_theme(adw::StyleManager::default().is_dark())
    }

    fn apply_theme(&self) {
        self.apply_font();
        let dark = adw::StyleManager::default().is_dark();
        let scheme = self.scheme_id();
        for e in self.editors.borrow().iter() {
            e.set_scheme(&scheme);
            crate::intel::update_semantic(e);
        }
        let bg = sourceview5::StyleSchemeManager::default()
            .scheme(&self.scheme_id())
            .and_then(|s| s.style("text"))
            .and_then(|t| t.background())
            .and_then(|c| gtk::gdk::RGBA::parse(c.as_str()).ok())
            .filter(|_| crate::settings::scheme_is_dark(&scheme).is_none_or(|d| d == dark));
        self.terminals.set_dark(dark, bg);
        for d in self.diffs.borrow().iter() {
            d.set_scheme(&scheme);
        }
    }

    // ---- editors ----

    fn tabs(&self) -> adw::TabView {
        self.tabs.borrow().clone()
    }

    /// Connects an editor group's tab signals.
    fn wire_group(self: &Rc<Self>, tabs: &adw::TabView, group_box: &gtk::Box) {
        self.wire_tab_drop(tabs, group_box);
        let w = Rc::downgrade(self);
        tabs.connect_selected_page_notify(move |t| {
            if let Some(wb) = w.upgrade() {
                if t.selected_page().is_some() {
                    wb.set_active_group(t);
                }
                // The Explorer follows the active file, as VS Code's does.
                if let Some(path) = wb.active_editor().and_then(|e| e.path.borrow().clone()) {
                    wb.explorer.reveal(&path, false);
                    wb.follow_repo(&path);
                }
                // Run and debug follow the file's project.
                wb.refresh_run_bar();
                wb.refresh_outline();
                wb.refresh_timeline();
                if wb.settings.borrow().auto_save == "focus_change" {
                    wb.save_all_quietly();
                }
                wb.update_status();
            }
        });
        let w = Rc::downgrade(self);
        tabs.connect_n_pages_notify(move |t| {
            if let Some(wb) = w.upgrade() {
                wb.group_emptied(t);
                let total: i32 = wb.groups.borrow().iter().map(|(v, _)| v.n_pages()).sum();
                wb.editor_stack.set_visible_child_name(if total == 0 { "empty" } else { "tabs" });
                wb.update_status();
            }
        });
        let w = Rc::downgrade(self);
        tabs.connect_close_page(move |tabs, page| {
            let Some(wb) = w.upgrade() else { return glib::Propagation::Proceed };
            wb.confirm_close(tabs, page);
            glib::Propagation::Stop
        });
        let w = Rc::downgrade(self);
        tabs.connect_page_detached(move |_, page, _| {
            let Some(wb) = w.upgrade() else { return };
            let child = page.child();
            // A tab dragged to another group is detached here and attached
            // there; only clean up when it is gone from every group.
            let w = Rc::downgrade(&wb);
            glib::idle_add_local_once(move || {
                if let Some(wb) = w.upgrade()
                    && wb.group_of(&child).is_none() {
                        wb.forget_tab(&child);
                    }
            });
        });
        // The preview marker keeps the tab open when clicked.
        let w = Rc::downgrade(self);
        tabs.connect_indicator_activated(move |_, page| {
            let Some(wb) = w.upgrade() else { return };
            let child = page.child();
            let e = wb.editors.borrow().iter().find(|e| e.root.upcast_ref::<gtk::Widget>() == &child).cloned();
            if let Some(e) = e {
                wb.pin(&e);
            }
            let is_diff_preview = wb.diff_preview.borrow().as_ref().and_then(|r| r.upgrade()).is_some_and(|b| b.upcast_ref::<gtk::Widget>() == &child);
            if is_diff_preview {
                wb.diff_preview.take();
                page.set_indicator_icon(None::<&gio::Icon>);
            }
        });
        // The group the user works in is the active one.
        let focus = gtk::EventControllerFocus::new();
        let w = Rc::downgrade(self);
        let t = tabs.clone();
        focus.connect_enter(move |_| {
            if let Some(wb) = w.upgrade() {
                wb.set_active_group(&t);
            }
        });
        group_box.add_controller(focus);
    }

    fn set_active_group(self: &Rc<Self>, tabs: &adw::TabView) {
        if *self.tabs.borrow() == *tabs {
            return;
        }
        self.tabs.replace(tabs.clone());
        let many = self.groups.borrow().len() > 1;
        for (v, b) in self.groups.borrow().iter() {
            if many && v == tabs {
                b.add_css_class("fern-group-active");
            } else {
                b.remove_css_class("fern-group-active");
            }
        }
        self.update_status();
    }

    /// The group showing `child`, if any.
    fn group_of(&self, child: &impl IsA<gtk::Widget>) -> Option<adw::TabView> {
        let child = child.as_ref();
        self.groups
            .borrow()
            .iter()
            .find(|(v, _)| (0..v.n_pages()).any(|i| &v.nth_page(i).child() == child))
            .map(|(v, _)| v.clone())
    }

    /// Selects the tab showing `child`, in whichever group holds it.
    fn select_widget(self: &Rc<Self>, child: &impl IsA<gtk::Widget>) {
        if let Some(v) = self.group_of(child) {
            self.set_active_group(&v);
            v.set_selected_page(&v.page(child));
        }
    }

    fn close_widget(&self, child: &impl IsA<gtk::Widget>) {
        if let Some(v) = self.group_of(child) {
            v.close_page(&v.page(child));
        }
    }

    /// Cleans up after a closed tab.
    fn forget_tab(&self, child: &gtk::Widget) {
        self.previews.borrow_mut().retain(|p| p.root.upcast_ref::<gtk::Widget>() != child);
        self.viewers.borrow_mut().retain(|v| v.root.upcast_ref::<gtk::Widget>() != child);
        self.diffs.borrow_mut().retain(|d| d.root.upcast_ref::<gtk::Widget>() != child);
        let is_settings = self.settings_page.borrow().as_ref().is_some_and(|p| p.root.upcast_ref::<gtk::Widget>() == child);
        if is_settings {
            self.settings_page.take();
        }
        let mut editors = self.editors.borrow_mut();
        if let Some(i) = editors.iter().position(|e| e.root.upcast_ref::<gtk::Widget>() == child) {
            let e = editors.remove(i);
            // The language server keeps the file while another view shows it.
            if !editors.iter().any(|o| Rc::ptr_eq(&o.doc, &e.doc)) {
                e.detach_lsp();
                if let Some(p) = e.path.borrow().clone() {
                    let mut closed = self.closed.borrow_mut();
                    closed.retain(|c| c != &p);
                    closed.push(p);
                }
            }
        }
    }

    /// An emptied group closes, as in VS Code, unless it is the last one.
    fn group_emptied(self: &Rc<Self>, tabs: &adw::TabView) {
        if tabs.n_pages() > 0 || self.groups.borrow().len() < 2 {
            return;
        }
        let w = Rc::downgrade(self);
        let tabs = tabs.clone();
        // Not during the tab view's own signal handling.
        glib::idle_add_local_once(move || {
            let Some(wb) = w.upgrade() else { return };
            if tabs.n_pages() > 0 {
                return;
            }
            let idx = wb.groups.borrow().iter().position(|(v, _)| *v == tabs);
            let Some(idx) = idx else { return };
            if wb.groups.borrow().len() < 2 {
                return;
            }
            wb.detach_groups();
            wb.groups.borrow_mut().remove(idx);
            wb.relayout();
            let next = wb.groups.borrow()[idx.saturating_sub(1)].0.clone();
            wb.tabs.replace(tabs.clone());
            wb.set_active_group(&next);
            if let Some(e) = wb.active_editor() {
                e.view.grab_focus();
            }
        });
    }

    fn detach_groups(&self) {
        for (_, b) in self.groups.borrow().iter() {
            match b.parent() {
                Some(p) if p.is::<gtk::Paned>() => {
                    let paned = p.downcast::<gtk::Paned>().unwrap();
                    // Clear the remembered focus first, or GTK warns later.
                    paned.set_focus_child(None::<&gtk::Widget>);
                    if paned.start_child().as_ref() == Some(b.upcast_ref()) {
                        paned.set_start_child(None::<&gtk::Widget>);
                    } else {
                        paned.set_end_child(None::<&gtk::Widget>);
                    }
                }
                Some(p) if p.is::<adw::Bin>() => p.downcast::<adw::Bin>().unwrap().set_child(None::<&gtk::Widget>),
                _ => {}
            }
        }
    }

    /// Lays the groups out left to right in resizable panes of equal width.
    fn relayout(&self) {
        let groups = self.groups.borrow();
        let n = groups.len() as i32;
        let mut w: gtk::Widget = groups.last().unwrap().1.clone().upcast();
        let mut panes = Vec::new();
        for (_, b) in groups.iter().rev().skip(1) {
            let p = gtk::Paned::builder()
                .orientation(gtk::Orientation::Horizontal)
                .start_child(b)
                .end_child(&w)
                .shrink_start_child(false)
                .shrink_end_child(false)
                .wide_handle(false)
                .build();
            panes.push(p.clone());
            w = p.upcast();
        }
        self.groups_host.set_child(Some(&w));
        // Equal widths once the panes have a size.
        let host = self.groups_host.clone();
        glib::idle_add_local_once(move || {
            // Each pane's first child is one group wide.
            let width = host.width();
            for p in &panes {
                p.set_position(width / n);
            }
        });
        if n == 1 {
            groups[0].1.remove_css_class("fern-group-active");
        }
    }

    /// A single click in the Explorer or Search opens a preview tab that the
    /// next one replaces; a double-click (`keep`) opens it for good.
    fn open_from_explorer(self: &Rc<Self>, path: &Path, keep: bool) -> Option<Rc<Editor>> {
        let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        let already = self.editors.borrow().iter().any(|e| e.path.borrow().as_deref() == Some(&path));
        if keep || already || !self.settings.borrow().preview_tabs {
            let e = self.open_file(&path);
            if let Some(e) = e.as_ref().filter(|_| keep) {
                self.pin(e);
            }
            return e;
        }
        let old = self.preview.borrow().as_ref().and_then(std::rc::Weak::upgrade);
        let old_pos = old.as_ref().filter(|o| !o.is_dirty()).and_then(|o| {
            let v = self.group_of(&o.root)?;
            Some((v.clone(), v.page_position(&v.page(&o.root))))
        });
        let e = self.open_file(&path)?;
        if let Some(old) = old.filter(|o| !o.is_dirty() && !Rc::ptr_eq(o, &e)) {
            // The new preview takes the old one's place in the tab strip.
            if let Some((v, pos)) = old_pos
                && v.n_pages() > pos
                    && let Some(nv) = self.group_of(&e.root).filter(|nv| *nv == v) {
                        nv.reorder_page(&nv.page(&e.root), pos);
                    }
            self.close_widget(&old.root);
        }
        self.preview.replace(Some(Rc::downgrade(&e)));
        let page = self.page_of(&e);
        page.set_indicator_icon(Some(&gio::ThemedIcon::new("view-reveal-symbolic")));
        page.set_indicator_tooltip("Preview: edit the file, double-click it or click here to keep it open");
        page.set_indicator_activatable(true);
        Some(e)
    }

    /// Turns a preview tab into a normal one.
    fn pin(&self, e: &Rc<Editor>) {
        let is_preview = self.preview.borrow().as_ref().and_then(std::rc::Weak::upgrade).is_some_and(|p| Rc::ptr_eq(&p, e));
        if !is_preview {
            return;
        }
        self.preview.take();
        if self.group_of(&e.root).is_some() {
            self.page_of(e).set_indicator_icon(None::<&gio::Icon>);
        }
    }

    /// TIMELINE shows the active file's saves and commits.
    fn refresh_timeline(self: &Rc<Self>) {
        if !self.timeline.widget.is_mapped() {
            return;
        }
        // A diff or settings tab in front keeps the last file's timeline.
        let Some(path) = self.active_editor().and_then(|e| e.path.borrow().clone()) else { return };
        let w = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let p = path.clone();
            let entries = gio::spawn_blocking(move || crate::timeline::entries(&p)).await.unwrap_or_default();
            let Some(wb) = w.upgrade() else { return };
            // Another file came forward meanwhile.
            if wb.active_editor().and_then(|e| e.path.borrow().clone()) == Some(path) {
                wb.timeline.set(entries);
            }
        });
    }

    fn open_timeline_entry(self: &Rc<Self>, e: &crate::timeline::Entry) {
        match &e.kind {
            crate::timeline::Kind::Commit { root, commit: c } => self.open_commit_diff(root, &c.hash, c.status, &c.old, &c.new, None),
            // What that save changed: against the save before it, or the
            // last commit for the first one.
            crate::timeline::Kind::Saved { file: path, copy, before } => {
                let new = std::fs::read_to_string(copy).unwrap_or_default();
                let old = match before {
                    Some(b) => std::fs::read_to_string(b).unwrap_or_default(),
                    None => path
                        .parent()
                        .and_then(git::toplevel)
                        .and_then(|root| {
                            let rel = path.strip_prefix(&root).ok()?.to_string_lossy().into_owned();
                            git::show(&root, &format!("HEAD:{rel}"))
                        })
                        .unwrap_or_default(),
                };
                self.show_diff(path, &old, &new, ("Before", "Saved"), (None, None), "Local History", None);
            }
        }
    }

    /// OUTLINE shows the active editor's symbols.
    fn refresh_outline(self: &Rc<Self>) {
        let editor = self.active_editor();
        let syms = editor.as_ref().map(|e| e.intel.symbols.borrow().clone()).unwrap_or_default();
        let w = Rc::downgrade(self);
        self.sections.set_outline(
            &syms,
            Rc::new(move |r| {
                let Some(e) = w.upgrade().and_then(|wb| wb.active_editor()) else { return };
                let utf8 = e.lsp_link().is_some_and(|(c, _)| c.utf8.get());
                let it = lsp::pos_to_iter(e.buffer.upcast_ref(), r[0], r[1], utf8);
                e.goto(it.line(), it.line_offset());
            }),
        );
        if let Some(e) = editor {
            let (line, col) = e.cursor();
            self.sections.follow(line as u32, col as u32);
        }
    }

    /// Ctrl+\: opens the current file in a new group to the right.
    fn split_editor(self: &Rc<Self>) {
        if self.groups.borrow().len() >= 3 {
            self.toast("Fern shows at most three editor groups");
            return;
        }
        let cur = self.active_editor();
        self.add_group_right();
        if let Some(e) = cur {
            let view = e.split(&self.settings.borrow());
            self.add_editor(view.clone());
            let (line, col) = e.cursor();
            view.goto(line, col);
            crate::intel::update_symbols(&view);
        }
    }

    /// Where a file dragged over the editor area at (x, y) would go: the
    /// group under it, the side (-1 left edge, 1 right edge, 0 middle), and
    /// the group's bounds in `area` coordinates. Edges split only while
    /// there is room for another group.
    fn drop_spot(&self, area: &gtk::Overlay, x: f64, y: f64) -> Option<(adw::TabView, i32, (i32, i32, i32, i32))> {
        let groups = self.groups.borrow();
        if self.editor_stack.visible_child_name().as_deref() != Some("tabs") {
            return None;
        }
        let can_split = groups.len() < 3;
        for (view, b) in groups.iter() {
            let Some(r) = b.compute_bounds(area) else { continue };
            let (gx, gy, gw, gh) = (r.x() as f64, r.y() as f64, r.width() as f64, r.height() as f64);
            if x < gx || x > gx + gw || y < gy || y > gy + gh {
                continue;
            }
            // VS Code splits on the outer third of a group.
            let side = match (x - gx) / gw.max(1.0) {
                f if can_split && f < 0.3 => -1,
                f if can_split && f > 0.7 => 1,
                _ => 0,
            };
            return Some((view.clone(), side, (gx as i32, gy as i32, gw as i32, gh as i32)));
        }
        None
    }

    /// Opens `path` in the active group even when another group has it:
    /// then this is a second view of the same file, as after Ctrl+\.
    fn open_in_active_group(self: &Rc<Self>, path: &Path) {
        let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        let existing = self.editors.borrow().iter().find(|e| e.path.borrow().as_deref() == Some(&path)).cloned();
        match existing {
            Some(e) => {
                let view = e.split(&self.settings.borrow());
                self.add_editor(view.clone());
                crate::intel::update_symbols(&view);
                view.view.grab_focus();
            }
            None => {
                self.open_file(&path);
            }
        }
    }

    /// A new, active group to the right of the active one.
    fn add_group_right(self: &Rc<Self>) -> adw::TabView {
        self.add_group_beside(true)
    }

    /// Dragging a tab over a group's content splits or moves it there.
    /// The drop itself never reaches Fern (libadwaita's tab bar ends the
    /// drag), so the pointer's last group and side are kept while it moves
    /// and the tab is placed once the drag is over.
    fn wire_tab_drop(self: &Rc<Self>, tabs: &adw::TabView, group_box: &gtk::Box) {
        let Some(content) = group_box.last_child().and_downcast::<gtk::Overlay>() else { return };
        let Some(hint) = content.last_child() else { return };
        let motion = gtk::DropControllerMotion::new();
        let w = Rc::downgrade(self);
        let (h, c, view) = (hint.clone(), content.clone(), tabs.clone());
        motion.connect_motion(move |m, x, _| {
            let Some(wb) = w.upgrade() else { return };
            // Only tabs being dragged, not files from the file manager.
            let Some(drag) = m.drop().and_then(|d| d.drag()) else { return };
            if !drag.formats().contains_type(adw::TabPage::static_type()) {
                return;
            }
            let side = drop_side(x, c.width() as f64);
            show_drop_hint(&h, Some(side), c.width());
            wb.tab_hover.replace(Some((view.clone(), side)));
            wb.watch_tab_drag(&drag);
        });
        let w = Rc::downgrade(self);
        let (h, view) = (hint.clone(), tabs.clone());
        motion.connect_leave(move |_| {
            show_drop_hint(&h, None, 0);
            if let Some(wb) = w.upgrade() {
                let mut hover = wb.tab_hover.borrow_mut();
                if hover.as_ref().is_some_and(|(v, _)| *v == view) {
                    *hover = None;
                }
            }
        });
        content.add_controller(motion);
    }

    /// Places the dragged tab where the pointer last was, when `drag` ends.
    fn watch_tab_drag(self: &Rc<Self>, drag: &gtk::gdk::Drag) {
        if self.tab_drag.borrow().as_ref() == Some(drag) {
            return;
        }
        self.tab_drag.replace(Some(drag.clone()));
        let done = {
            let w = Rc::downgrade(self);
            move |drag: &gtk::gdk::Drag| {
                let Some(wb) = w.upgrade() else { return };
                if wb.tab_drag.borrow().as_ref() != Some(drag) {
                    return;
                }
                wb.tab_drag.take();
                let Some((view, side)) = wb.tab_hover.take() else { return };
                let Ok(page) = drag.content().value(adw::TabPage::static_type()).and_then(|v| v.get::<adw::TabPage>().map_err(|_| glib::Error::new(gio::IOErrorEnum::Failed, ""))) else { return };
                // After the tab bar has put the tab back.
                let w = Rc::downgrade(&wb);
                glib::idle_add_local_once(move || {
                    if let Some(wb) = w.upgrade() {
                        wb.drop_tab(&page, &view, side);
                    }
                });
            }
        };
        let d = done.clone();
        drag.connect_cancel(move |drag, _| d(drag));
        drag.connect_dnd_finished(move |drag| done(drag));
    }

    fn drop_tab(self: &Rc<Self>, page: &adw::TabPage, onto: &adw::TabView, side: DropSide) {
        let source = self.groups.borrow().iter().map(|(v, _)| v.clone()).find(|v| (0..v.n_pages()).any(|i| v.nth_page(i) == *page));
        let Some(source) = source else { return };
        let full = self.groups.borrow().len() >= 3;
        let dest = match side {
            // A split needs room; with three groups it joins this one.
            DropSide::Left | DropSide::Right if !full => {
                // Splitting a group's only tab off itself changes nothing.
                if source == *onto && onto.n_pages() == 1 {
                    return;
                }
                self.set_active_group(onto);
                self.add_group_beside(side == DropSide::Right)
            }
            _ => onto.clone(),
        };
        if source != dest {
            source.transfer_page(page, &dest, dest.n_pages());
        }
        self.set_active_group(&dest);
        dest.set_selected_page(page);
    }

    /// A new, active group beside the active one.
    fn add_group_beside(self: &Rc<Self>, right: bool) -> adw::TabView {
        let (tabs, group_box) = make_group();
        let cur = self.groups.borrow().iter().position(|(v, _)| *v == self.tabs());
        let idx = match cur {
            Some(i) if right => i + 1,
            Some(i) => i,
            None => 0,
        };
        self.detach_groups();
        self.groups.borrow_mut().insert(idx, (tabs.clone(), group_box.clone()));
        self.wire_group(&tabs, &group_box);
        self.relayout();
        self.set_active_group(&tabs);
        if self.zen.borrow().is_some()
            && let Some(bar) = group_box.first_child() {
                bar.set_visible(false);
            }
        tabs
    }

    /// Ctrl+Shift+V (here) or Ctrl+K V (to the side): the Markdown preview.
    fn markdown_preview(self: &Rc<Self>, side: bool) {
        let Some(e) = self.active_editor() else { return };
        let is_md = e.source_language_id().is_some_and(|l| l == "markdown")
            || e.path.borrow().as_ref().is_some_and(|p| p.extension().is_some_and(|x| x == "md" || x == "markdown"));
        if !is_md {
            self.toast("The Markdown preview works on Markdown files");
            return;
        }
        if side {
            if self.groups.borrow().len() >= 3 {
                self.toast("Fern shows at most three editor groups");
                return;
            }
            self.add_group_right();
        }
        let w = Rc::downgrade(self);
        let preview = crate::markdown::Preview::new(
            &e,
            Rc::new(move |p| {
                if let Some(wb) = w.upgrade() {
                    wb.open_file(&p);
                }
            }),
        );
        let tabs = self.tabs();
        let page = tabs.append(&preview.root);
        page.set_title(&preview.title());
        page.set_icon(Some(&gio::ThemedIcon::new("view-reveal-symbolic")));
        tabs.set_selected_page(&page);
        self.previews.borrow_mut().push(preview);
        // Typing goes on in the source when the preview is beside it.
        if side {
            e.view.grab_focus();
        }
    }

    /// Ctrl+K Z: only the text, full screen and centered. Escape twice leaves.
    fn toggle_zen(self: &Rc<Self>) {
        let on = self.zen.borrow().is_none();
        if on {
            self.zen.replace(Some((self.sidebar.is_visible(), self.panel.is_visible())));
            self.sidebar.set_visible(false);
            self.show_panel(false);
        } else if let Some((sidebar, panel)) = self.zen.take() {
            self.sidebar.set_visible(sidebar);
            self.show_panel(panel);
        }
        self.toolbar.set_reveal_top_bars(!on);
        self.toolbar.set_reveal_bottom_bars(!on);
        if let Some(bar) = self.activity.first().and_then(|(_, b)| b.parent()) {
            bar.set_visible(!on);
        }
        for (_, b) in self.groups.borrow().iter() {
            if let Some(bar) = b.first_child() {
                bar.set_visible(!on);
            }
        }
        if on {
            self.window.fullscreen();
            let w = Rc::downgrade(self);
            // Center once the window has its fullscreen size.
            glib::timeout_add_local_once(std::time::Duration::from_millis(250), move || {
                if let Some(wb) = w.upgrade()
                    && wb.zen.borrow().is_some() {
                        let m = ((wb.window.width() - 1000) / 2).max(0);
                        wb.editor_stack.set_margin_start(m);
                        wb.editor_stack.set_margin_end(m);
                    }
            });
            self.toast("Zen Mode: press Escape twice to leave");
        } else {
            self.window.unfullscreen();
            self.editor_stack.set_margin_start(0);
            self.editor_stack.set_margin_end(0);
        }
        if let Some(e) = self.active_editor() {
            e.view.grab_focus();
        }
    }

    /// Focuses group `n` (Ctrl+1/2/3).
    fn focus_group(self: &Rc<Self>, n: usize) {
        let g = self.groups.borrow().get(n).map(|(v, _)| v.clone());
        if let Some(v) = g {
            self.set_active_group(&v);
            if let Some(e) = self.active_editor() {
                e.view.grab_focus();
            }
        }
    }

    /// Moves the active tab to the neighbouring group, making one if needed.
    fn move_editor(self: &Rc<Self>, right: bool) {
        let tabs = self.tabs();
        let Some(page) = tabs.selected_page() else { return };
        let idx = self.groups.borrow().iter().position(|(v, _)| *v == tabs).unwrap_or(0);
        let target = if right { idx + 1 } else { idx.wrapping_sub(1) };
        let existing = self.groups.borrow().get(target).map(|(v, _)| v.clone());
        let dest = match existing {
            Some(v) => v,
            None if right && self.groups.borrow().len() < 3 => {
                let (v, b) = make_group();
                self.detach_groups();
                self.groups.borrow_mut().push((v.clone(), b.clone()));
                self.wire_group(&v, &b);
                self.relayout();
                v
            }
            None => return,
        };
        tabs.transfer_page(&page, &dest, dest.n_pages());
        self.set_active_group(&dest);
        dest.set_selected_page(&page);
    }

    pub fn active_editor(&self) -> Option<Rc<Editor>> {
        let child = self.tabs().selected_page()?.child();
        self.editors.borrow().iter().find(|e| e.root.upcast_ref::<gtk::Widget>() == &child).cloned()
    }

    fn page_of(&self, editor: &Editor) -> adw::TabPage {
        self.group_of(&editor.root).unwrap_or_else(|| self.tabs()).page(&editor.root)
    }

    fn add_editor(self: &Rc<Self>, editor: Rc<Editor>) {
        editor.set_scheme(&self.scheme_id());
        editor.view.set_extra_menu(Some(&git_editor_menu()));
        let w = Rc::downgrade(self);
        editor.runnables.on_run.replace(Some(Rc::new(move |e, r| {
            if let Some(wb) = w.upgrade() {
                wb.run_runnable(e, r);
            }
        })));
        if let Some(path) = editor.path.borrow().clone() {
            let lang = editor.source_language_id().map(|l| lsp::language_id(&l).to_string()).unwrap_or_default();
            let root = self.project_root(&path);
            let spec = crate::extensions::test_for(&self.extensions.borrow(), &path, &lang, &root);
            if spec.is_some() {
                editor.runnables.tests.replace(spec);
                crate::runnables::schedule(&editor);
            }
        }
        let w = Rc::downgrade(self);
        let ew = Rc::downgrade(&editor);
        editor.on_jump.replace(Some(Rc::new(move || {
            if let (Some(wb), Some(e)) = (w.upgrade(), ew.upgrade()) {
                wb.record_jump(&e);
            }
        })));
        editor.intel.root_dir.replace(self.workspace.borrow().clone());
        // The project's own tab size and the like.
        editor.apply_settings(&self.effective_settings(&editor));
        // Before the tab shows, so the breadcrumbs do not pop in after it.
        crate::intel::update_crumbs(&editor);
        let w = Rc::downgrade(self);
        editor.git.on_repo_changed.replace(Some(Rc::new(move || {
            if let Some(wb) = w.upgrade() {
                wb.scm.refresh();
            }
        })));
        let w = Rc::downgrade(self);
        let ew = Rc::downgrade(&editor);
        editor.intel.on_symbols.replace(Some(Rc::new(move || {
            if let (Some(wb), Some(e)) = (w.upgrade(), ew.upgrade())
                && wb.active_editor().is_some_and(|a| Rc::ptr_eq(&a, &e)) {
                    wb.refresh_outline();
                }
        })));
        let w = Rc::downgrade(self);
        let ew = Rc::downgrade(&editor);
        editor.intel.on_caret.replace(Some(Rc::new(move || {
            if let (Some(wb), Some(e)) = (w.upgrade(), ew.upgrade()) {
                let (line, col) = e.cursor();
                if wb.active_editor().is_some_and(|a| Rc::ptr_eq(&a, &e)) {
                    wb.sections.follow(line as u32, col as u32);
                }
            }
        })));
        let w = Rc::downgrade(self);
        let ew = Rc::downgrade(&editor);
        editor.buffer.connect_modified_changed(move |b| {
            if let Some(wb) = w.upgrade() {
                // Editing a preview keeps it, as in VS Code.
                if b.is_modified()
                    && let Some(e) = ew.upgrade() {
                        wb.pin(&e);
                    }
            }
        });
        let w = Rc::downgrade(self);
        editor.intel.on_open.replace(Some(Rc::new(move |p: &Path| {
            if let Some(wb) = w.upgrade() {
                wb.open_file(p);
            }
        })));
        let w = Rc::downgrade(self);
        let ew = Rc::downgrade(&editor);
        editor.intel.on_code_action.replace(Some(Rc::new(move |a: Value| {
            if let (Some(wb), Some(e)) = (w.upgrade(), ew.upgrade()) {
                wb.run_code_action(&e, a);
            }
        })));
        let w = Rc::downgrade(self);
        let ew = Rc::downgrade(&editor);
        editor.breakpoints.connect_toggle(move |line| {
            if let (Some(wb), Some(e)) = (w.upgrade(), ew.upgrade())
                && let Some(path) = e.path.borrow().clone()
            {
                wb.toggle_breakpoint(&path, line);
            }
        });
        if let Some(path) = editor.path.borrow().as_ref() {
            editor.breakpoints.set_lines(self.breakpoints.borrow().get(path).cloned().unwrap_or_default());
        }
        // Register first: appending the first tab selects it, which refreshes the status bar.
        self.editors.borrow_mut().push(editor.clone());
        let page = self.tabs().append(&editor.root);
        page.set_title(&editor.title());
        match &*editor.path.borrow() {
            Some(p) => {
                page.set_tooltip(&glib::markup_escape_text(&p.to_string_lossy()));
                page.set_icon(Some(&crate::explorer::icon_for(p)));
            }
            None => page.set_icon(Some(&gio::ThemedIcon::new("text-x-generic-symbolic"))),
        }

        // Auto save after a pause in typing.
        let timer: Rc<RefCell<Option<glib::SourceId>>> = Rc::default();
        let w = Rc::downgrade(self);
        let we = Rc::downgrade(&editor);
        editor.buffer.connect_changed(move |_| {
            let (Some(wb), Some(e)) = (w.upgrade(), we.upgrade()) else { return };
            let (mode, delay) = {
                let s = wb.settings.borrow();
                (s.auto_save.clone(), s.auto_save_delay_ms)
            };
            if mode != "after_delay" || e.path.borrow().is_none() {
                return;
            }
            if let Some(id) = timer.take() {
                id.remove();
            }
            let t = timer.clone();
            let w = Rc::downgrade(&wb);
            let we = Rc::downgrade(&e);
            let id = glib::timeout_add_local_once(std::time::Duration::from_millis(delay as u64), move || {
                t.take();
                if let (Some(wb), Some(e)) = (w.upgrade(), we.upgrade())
                    && e.is_dirty() {
                        wb.write(&e);
                    }
            });
            timer.replace(Some(id));
        });

        let w = Rc::downgrade(self);
        let we = Rc::downgrade(&editor);
        editor.buffer.connect_modified_changed(move |_| {
            if let (Some(wb), Some(e)) = (w.upgrade(), we.upgrade()) {
                wb.update_tab(&e);
            }
        });
        let w = Rc::downgrade(self);
        editor.buffer.connect_cursor_position_notify(move |_| {
            if let Some(wb) = w.upgrade() {
                wb.update_position();
            }
        });
        // Ctrl+click opens a link, or jumps to the definition.
        let click = gtk::GestureClick::new();
        let w = Rc::downgrade(self);
        let we = Rc::downgrade(&editor);
        click.connect_released(move |g, _, x, y| {
            let (Some(wb), Some(e)) = (w.upgrade(), we.upgrade()) else { return };
            if !g.current_event_state().contains(gtk::gdk::ModifierType::CONTROL_MASK) {
                return;
            }
            let (bx, by) = e.view.window_to_buffer_coords(gtk::TextWindowType::Widget, x as i32, y as i32);
            let Some(iter) = e.view.iter_at_location(bx, by) else { return };
            if let Some((_, _, url)) = e.url_at(&iter) {
                gtk::UriLauncher::new(&url).launch(Some(&wb.window), None::<&gio::Cancellable>, |_| {});
                return;
            }
            e.buffer.place_cursor(&iter);
            wb.goto_definition();
        });
        editor.view.add_controller(click);

        self.tabs().set_selected_page(&page);
        self.update_status();
        editor.view.grab_focus();
    }

    fn update_tab(&self, editor: &Editor) {
        let page = self.page_of(editor);
        let title = editor.title();
        page.set_title(&if editor.is_dirty() { format!("● {title}") } else { title });
        if let Some(p) = &*editor.path.borrow() {
            page.set_tooltip(&glib::markup_escape_text(&p.to_string_lossy()));
            page.set_icon(Some(&crate::explorer::icon_for(p)));
        }
        self.update_status();
    }

    pub fn new_editor(self: &Rc<Self>) -> Rc<Editor> {
        let n = self.untitled.get() + 1;
        self.untitled.set(n);
        let editor = Editor::new(&self.settings.borrow(), n);
        self.add_editor(editor.clone());
        editor
    }

    pub fn open_file(self: &Rc<Self>, path: &Path) -> Option<Rc<Editor>> {
        let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        // Leaving a file is a jump Go Back returns from; the caller's `goto`
        // in the new file right after is part of the same jump.
        if let Some(cur) = self.active_editor()
            && cur.path.borrow().as_deref() != Some(&path) {
                self.record_jump(&cur);
                self.quiet_nav();
            }
        // Images and PDFs open in a viewer, not as text.
        if let Some(kind) = crate::viewer::kind(&path) {
            self.open_viewer(&path, kind);
            return None;
        }
        self.open_text(&path)
    }

    /// Opens a file as text, even one a viewer would show (an SVG's source).
    fn open_text(self: &Rc<Self>, path: &Path) -> Option<Rc<Editor>> {
        let path = path.to_path_buf();
        let existing = self.editors.borrow().iter().find(|e| e.path.borrow().as_deref() == Some(&path)).cloned();
        if let Some(e) = existing {
            self.select_widget(&e.root);
            e.view.grab_focus();
            return Some(e);
        }
        let editor = Editor::new(&self.settings.borrow(), 0);
        if let Err(err) = editor.load(&path) {
            self.toast(&format!("Could not open {}: {err}", path.display()));
            return None;
        }
        // Replace an untouched empty Untitled tab, like VS Code does.
        if let Some(cur) = self.active_editor()
            && cur.path.borrow().is_none() && !cur.is_dirty() && cur.buffer.char_count() == 0 {
                self.close_widget(&cur.root);
            }
        self.add_editor(editor.clone());
        self.attach_lsp(&editor);
        self.load_git_base(&editor);
        Some(editor)
    }

    fn open_viewer(self: &Rc<Self>, path: &Path, kind: crate::viewer::Kind) {
        let existing = self.viewers.borrow().iter().find(|v| v.path == path).cloned();
        if let Some(v) = existing {
            self.select_widget(&v.root);
            return;
        }
        let w = Rc::downgrade(self);
        let viewer = crate::viewer::Viewer::new(path, kind, move |p| {
            if let Some(wb) = w.upgrade() {
                wb.open_text(&p);
            }
        });
        let page = self.tabs().append(&viewer.root);
        page.set_title(&path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
        page.set_tooltip(&glib::markup_escape_text(&path.to_string_lossy()));
        let icon = match kind {
            crate::viewer::Kind::Pdf => "x-office-document-symbolic",
            crate::viewer::Kind::Media => "video-x-generic-symbolic",
            crate::viewer::Kind::Table => "x-office-spreadsheet-symbolic",
            _ => "image-x-generic-symbolic",
        };
        page.set_icon(Some(&gio::ThemedIcon::new(icon)));
        self.viewers.borrow_mut().push(viewer.clone());
        self.tabs().set_selected_page(&page);
    }

    /// Notes `editor`'s caret as a place Go Back returns to.
    fn record_jump(&self, editor: &Editor) {
        if self.nav_quiet.get() {
            return;
        }
        if let Some(path) = editor.path.borrow().clone() {
            let (line, col) = editor.cursor();
            self.nav.borrow_mut().record((path, line, col));
        }
    }

    /// Jumps until the main loop next idles are not recorded.
    fn quiet_nav(self: &Rc<Self>) {
        if self.nav_quiet.replace(true) {
            return;
        }
        let w = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            if let Some(wb) = w.upgrade() {
                wb.nav_quiet.set(false);
            }
        });
    }

    /// Go Back (`forward` false) or Go Forward.
    fn navigate(self: &Rc<Self>, forward: bool) {
        let mut current = self.active_editor().and_then(|e| {
            let path = e.path.borrow().clone()?;
            let (line, col) = e.cursor();
            Some((path, line, col))
        });
        loop {
            let to = {
                let mut nav = self.nav.borrow_mut();
                if forward { nav.forward(current.take()) } else { nav.back(current.take()) }
            };
            let Some((path, line, col)) = to else { return };
            // A place in a deleted file is skipped.
            if !path.exists() {
                continue;
            }
            self.quiet_nav();
            self.open_location(&path, line, col);
            return;
        }
    }

    pub fn open_location(self: &Rc<Self>, path: &Path, line: i32, col: i32) {
        if let Some(e) = self.open_file(path) {
            e.goto(line, col);
        }
    }

    fn save(self: &Rc<Self>, editor: &Rc<Editor>, save_as: bool) {
        if save_as || editor.path.borrow().is_none() {
            let dialog = gtk::FileDialog::builder().title("Save As").initial_name(editor.title()).build();
            if let Some(dir) = self.workspace.borrow().as_ref() {
                dialog.set_initial_folder(Some(&gio::File::for_path(dir)));
            }
            let w = Rc::downgrade(self);
            let e = editor.clone();
            dialog.save(Some(&self.window), None::<&gio::Cancellable>, move |res| {
                let (Some(wb), Ok(file)) = (w.upgrade(), res) else { return };
                let Some(path) = file.path() else { return };
                e.set_path(&path);
                wb.write(&e);
                wb.attach_lsp(&e);
                wb.explorer.refresh();
                wb.files.take();
            });
        } else {
            self.write(editor);
        }
    }

    /// Saves through the on-save pipeline: format (if enabled and supported),
    /// trim whitespace, final newline, then write.
    /// Saves: code actions on save, then formatting, then the file.
    fn write(self: &Rc<Self>, editor: &Rc<Editor>) {
        let kinds = self.save_action_kinds(editor);
        if !kinds.is_empty() && editor.lsp_clients().iter().any(|(c, _)| c.has_capability("codeActionProvider")) {
            let (wb, e) = (self.clone(), editor.clone());
            glib::spawn_future_local(async move {
                wb.code_actions_on_save(&e, &kinds).await;
                wb.format_and_write(&e);
            });
            return;
        }
        self.format_and_write(editor);
    }

    fn save_action_kinds(&self, editor: &Editor) -> Vec<String> {
        self.effective_settings(editor).code_actions_on_save
    }

    /// The user's settings with the file's project's .vscode/settings.json
    /// over them, read again when that file changes.
    fn effective_settings(&self, e: &Editor) -> crate::settings::Settings {
        let user = self.settings.borrow().clone();
        let Some(path) = e.path.borrow().clone() else { return user };
        let root = self.project_root(&path);
        let modified = std::fs::metadata(root.join(".vscode/settings.json")).and_then(|m| m.modified()).ok();
        let cached = self.project_settings.borrow().get(&root).filter(|(t, _)| *t == modified).map(|(_, p)| p.clone());
        let project = cached.unwrap_or_else(|| {
            let p = Rc::new(crate::project_settings::load(&root));
            self.project_settings.borrow_mut().insert(root, (modified, p.clone()));
            p
        });
        let lang = e.source_language_id().map(|l| lsp::language_id(&l).to_string()).unwrap_or_default();
        project.apply(&user, &lang)
    }

    /// Code actions of each kind from every server of the file (ESLint's fix
    /// all beside TypeScript's organize imports), applied in turn. A server
    /// gets a second per request, so a slow one never holds up saving.
    async fn code_actions_on_save(self: &Rc<Self>, e: &Rc<Editor>, kinds: &[String]) {
        const WAIT: std::time::Duration = std::time::Duration::from_secs(1);
        for kind in kinds {
            for (client, uri) in e.lsp_clients() {
                if !client.has_capability("codeActionProvider") {
                    continue;
                }
                e.flush_changes();
                let utf8 = client.utf8.get();
                let (s, end) = e.buffer.bounds();
                let diagnostics: Vec<Value> = e.diagnostics().into_iter().filter(|d| d.server == client.name).map(|d| d.raw).collect();
                let params = json!({
                    "textDocument": {"uri": uri},
                    "range": {"start": lsp::iter_to_pos(&s, utf8), "end": lsp::iter_to_pos(&end, utf8)},
                    "context": {"diagnostics": diagnostics, "only": [kind], "triggerKind": 2},
                });
                let Ok(Ok(Value::Array(actions))) = glib::future_with_timeout(WAIT, client.request("textDocument/codeAction", params)).await else { continue };
                for mut a in actions {
                    // Only actions of the kind asked for: servers may add others.
                    let k = a["kind"].as_str().unwrap_or("");
                    if !(k == kind || k.starts_with(&format!("{kind}."))) {
                        continue;
                    }
                    if a.get("edit").is_none() && a.get("command").is_none() && client.capabilities.borrow()["codeActionProvider"]["resolveProvider"] == true {
                        if let Ok(Ok(r)) = glib::future_with_timeout(WAIT, client.request("codeAction/resolve", a.clone())).await {
                            a = r;
                        }
                    }
                    if a.get("edit").is_some() {
                        self.apply_workspace_edit(&a["edit"], utf8);
                    }
                    if let Some(name) = a["command"]["command"].as_str() {
                        let params = json!({"command": name, "arguments": a["command"].get("arguments").cloned().unwrap_or(json!([]))});
                        // The server answers with workspace/applyEdit before it replies.
                        let _ = glib::future_with_timeout(WAIT, client.request("workspace/executeCommand", params)).await;
                    }
                }
            }
        }
    }

    fn format_and_write(self: &Rc<Self>, editor: &Rc<Editor>) {
        let format = self.effective_settings(editor).format_on_save
            && (self.project_formatter(editor).is_some()
                || editor.lsp_link().is_some_and(|(c, _)| c.has_capability("documentFormattingProvider")));
        if format {
            let w = Rc::downgrade(self);
            let e = editor.clone();
            self.format(editor, Some(Box::new(move || {
                if let Some(wb) = w.upgrade() {
                    wb.write_now(&e);
                }
            })));
        } else {
            self.write_now(editor);
        }
    }

    fn write_now(self: &Rc<Self>, editor: &Editor) {
        {
            let s = self.effective_settings(editor);
            if s.trim_trailing_whitespace {
                editor.trim_trailing_whitespace();
            }
            if s.insert_final_newline {
                editor.ensure_final_newline();
            }
        }
        if let Err(err) = editor.save() {
            self.toast(&format!("Could not save: {err}"));
            return;
        }
        if let Some(path) = editor.path.borrow().clone() {
            let (start, end) = editor.buffer.bounds();
            crate::timeline::record(&path, &editor.buffer.text(&start, &end, true));
        }
        self.refresh_timeline();
        self.update_tab(editor);
        self.scm.schedule_refresh();
        // A project's settings apply to its open files at once.
        if editor.path.borrow().as_ref().is_some_and(|p| p.ends_with(".vscode/settings.json")) {
            self.apply_settings();
        }
        let lang = editor.source_language_id().map(|l| lsp::language_id(&l).to_string()).unwrap_or_default();
        let reloads = self
            .run_session
            .borrow()
            .as_ref()
            .is_some_and(|(r, alive)| alive.get() && !r.reload.is_empty() && r.reload_on_save.contains(&lang));
        if reloads && self.settings.borrow().reload_on_save {
            self.run_reload(false);
        }
        let debug_reloads = self.debug_session.borrow().as_ref().is_some_and(|s| !s.spec.reload_request.is_empty() && s.spec.reload_on_save.contains(&lang));
        if debug_reloads && self.settings.borrow().reload_on_save {
            self.debug_reload(false);
        }
        if editor.path.borrow().as_deref() == Some(Settings::path().as_path()) {
            let (settings, error) = Settings::load();
            self.settings.replace(settings);
            self.apply_settings();
            self.toast(&error.map_or("Settings applied".into(), |e| format!("Settings error: {e}")));
        }
    }

    fn confirm_close(self: &Rc<Self>, tabs: &adw::TabView, page: &adw::TabPage) {
        if self.closing_all.get() {
            tabs.close_page_finish(page, true);
            return;
        }
        let child = page.child();
        let editor = self.editors.borrow().iter().find(|e| e.root.upcast_ref::<gtk::Widget>() == &child).cloned();
        let shared = editor.as_ref().is_some_and(|e| {
            self.editors.borrow().iter().filter(|o| Rc::ptr_eq(&o.doc, &e.doc)).count() > 1
        });
        let Some(editor) = editor.filter(|e| e.is_dirty() && !shared) else {
            tabs.close_page_finish(page, true);
            return;
        };
        let dialog = adw::AlertDialog::new(
            Some(&format!("Save changes to “{}”?", editor.title())),
            Some("Your changes will be lost if you don't save them."),
        );
        dialog.add_responses(&[("cancel", "Cancel"), ("discard", "Don't Save"), ("save", "Save")]);
        dialog.set_response_appearance("discard", adw::ResponseAppearance::Destructive);
        dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("save"));
        dialog.set_close_response("cancel");
        let w = Rc::downgrade(self);
        let tabs = tabs.clone();
        let page = page.clone();
        dialog.connect_response(None, move |_, resp| {
            let Some(wb) = w.upgrade() else { return };
            match resp {
                "discard" => tabs.close_page_finish(&page, true),
                "save" if editor.path.borrow().is_some() => {
                    wb.write_now(&editor);
                    tabs.close_page_finish(&page, !editor.is_dirty());
                }
                "save" => {
                    // Untitled: ask for a name; the tab stays open so nothing is lost.
                    tabs.close_page_finish(&page, false);
                    wb.save(&editor, true);
                }
                _ => tabs.close_page_finish(&page, false),
            }
        });
        dialog.present(Some(&self.window));
    }

    fn close_request(self: &Rc<Self>) -> glib::Propagation {
        if self.force_close.get() {
            return glib::Propagation::Proceed;
        }
        let dirty: Vec<Rc<Editor>> = self.editors.borrow().iter().filter(|e| e.is_dirty()).cloned().collect();
        if dirty.is_empty() {
            self.save_session();
            self.lsp.shutdown();
            self.end_debug();
            return glib::Propagation::Proceed;
        }
        let names = dirty.iter().map(|e| e.title()).collect::<Vec<_>>().join(", ");
        let dialog = adw::AlertDialog::new(Some("Save changes before closing?"), Some(&names));
        dialog.add_responses(&[("cancel", "Cancel"), ("discard", "Discard All"), ("save", "Save All")]);
        dialog.set_response_appearance("discard", adw::ResponseAppearance::Destructive);
        dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
        dialog.set_close_response("cancel");
        let w = Rc::downgrade(self);
        dialog.connect_response(None, move |_, resp| {
            let Some(wb) = w.upgrade() else { return };
            match resp {
                "save" => {
                    for e in &dirty {
                        if e.path.borrow().is_some() {
                            wb.write_now(e);
                        }
                    }
                    if let Some(e) = dirty.iter().find(|e| e.is_dirty()) {
                        wb.select_widget(&e.root);
                        wb.toast("Save this file first, or discard it");
                        return;
                    }
                }
                "discard" => {}
                _ => return,
            }
            wb.save_session();
            wb.lsp.shutdown();
            wb.end_debug();
            wb.force_close.set(true);
            wb.window.close();
        });
        dialog.present(Some(&self.window));
        glib::Propagation::Stop
    }

    // ---- workspace ----

    /// In a folder of repositories, shows the one holding `file` in Source
    /// Control; false when none does.
    fn follow_repo(&self, file: &Path) -> bool {
        let repo = self.scm.repos().into_iter().filter(|r| file.starts_with(r)).max_by_key(|r| r.as_os_str().len());
        let Some(repo) = repo else { return false };
        if self.scm.workspace().as_ref() != Some(&repo) {
            self.scm.set_workspace(&repo);
        }
        true
    }

    pub fn open_folder(self: &Rc<Self>, path: &Path) {
        let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        self.workspace.replace(Some(path.clone()));
        for e in self.editors.borrow().iter() {
            e.intel.root_dir.replace(Some(path.clone()));
            crate::intel::update_crumbs(e);
        }
        self.explorer.set_root(&path);
        self.search.set_root(&path);
        self.git_marks.borrow_mut().clear();
        self.scm.set_repos(&path, Vec::new());
        self.scm.set_workspace(&path);
        // A folder of repositories: Source Control shows one at a time.
        let w = Rc::downgrade(self);
        let dir = path.clone();
        glib::spawn_future_local(async move {
            let d = dir.clone();
            let repos = gio::spawn_blocking(move || if git::toplevel(&d).is_some() { Vec::new() } else { git::repos_in(&d) }).await.unwrap_or_default();
            let Some(wb) = w.upgrade() else { return };
            if repos.is_empty() || wb.workspace.borrow().as_deref() != Some(dir.as_path()) {
                return;
            }
            let first = repos[0].clone();
            wb.scm.set_repos(&dir, repos);
            match wb.active_editor().and_then(|e| e.path.borrow().clone()) {
                Some(p) if wb.follow_repo(&p) => {}
                _ => wb.scm.set_workspace(&first),
            }
        });
        self.files.take();
        {
            let mut recent = self.recent.borrow_mut();
            recent.retain(|p| p != &path);
            recent.insert(0, path.clone());
            recent.truncate(15);
        }
        self.show_sidebar_page("explorer");
        self.update_status();
        self.update_device_button();
        self.start_folder_servers(&path);
    }

    fn choose_file(self: &Rc<Self>) {
        let dialog = gtk::FileDialog::builder().title("Open File").build();
        if let Some(dir) = self.workspace.borrow().as_ref() {
            dialog.set_initial_folder(Some(&gio::File::for_path(dir)));
        }
        let w = Rc::downgrade(self);
        dialog.open_multiple(Some(&self.window), None::<&gio::Cancellable>, move |res| {
            let (Some(wb), Ok(files)) = (w.upgrade(), res) else { return };
            for f in files.iter::<gio::File>().flatten() {
                if let Some(p) = f.path() {
                    wb.open_file(&p);
                }
            }
        });
    }

    fn choose_folder(self: &Rc<Self>) {
        let dialog = gtk::FileDialog::builder().title("Open Folder").build();
        let w = Rc::downgrade(self);
        dialog.select_folder(Some(&self.window), None::<&gio::Cancellable>, move |res| {
            let (Some(wb), Ok(file)) = (w.upgrade(), res) else { return };
            if let Some(p) = file.path() {
                wb.open_folder(&p);
            }
        });
    }

    fn palette(self: &Rc<Self>, prefix: &str) {
        let w = Rc::downgrade(self);
        let w2 = Rc::downgrade(self);
        let w3 = Rc::downgrade(self);
        let root = self.workspace.borrow().clone();
        let root2 = root.clone();
        let callbacks = palette::Callbacks {
            open_file: Box::new(move |rel| {
                if let (Some(wb), Some(root)) = (w.upgrade(), &root) {
                    wb.open_file(&root.join(rel));
                }
            }),
            reveal_folder: Box::new(move |rel| {
                if let (Some(wb), Some(root)) = (w3.upgrade(), &root2) {
                    wb.show_sidebar_page("explorer");
                    wb.explorer.reveal(&root.join(rel), true);
                }
            }),
            goto_line: Box::new(move |line, col| {
                if let Some(e) = w2.upgrade().and_then(|wb| wb.active_editor()) {
                    e.goto(line, col);
                }
            }),
        };
        if let Some(files) = self.files.borrow().clone() {
            palette::show(&self.window, prefix, files, COMMANDS, self.extension_command_titles(), callbacks);
            return;
        }
        let Some(root) = self.workspace.borrow().clone() else {
            palette::show(&self.window, prefix, Rc::default(), COMMANDS, self.extension_command_titles(), callbacks);
            return;
        };
        let w = Rc::downgrade(self);
        let prefix = prefix.to_string();
        let exclude = self.settings.borrow().exclude.clone();
        glib::spawn_future_local(async move {
            let files = gio::spawn_blocking(move || list_files(&root, &exclude)).await.unwrap_or_default();
            let Some(wb) = w.upgrade() else { return };
            let files = Rc::new(files);
            wb.files.replace(Some(files.clone()));
            palette::show(&wb.window, &prefix, files, COMMANDS, wb.extension_command_titles(), callbacks);
        });
    }

    // ---- language servers ----

    /// Starts (or reuses) the servers the extensions name for the file's
    /// language: the primary one, then the ones beside it.
    fn attach_lsp(self: &Rc<Self>, editor: &Rc<Editor>) {
        let Some(source_id) = editor.source_language_id() else { return };
        let Some(path) = editor.path.borrow().clone() else { return };
        let lang = lsp::language_id(&source_id).to_string();
        let root = self.project_root(&path);
        let custom = self.settings.borrow().lsp.get(&lang).cloned();
        let servers = crate::extensions::servers_for(&self.active_extensions(), &lang, &path, &root, custom.as_ref(), |p| {
            glib::find_program_in_path(p).is_some()
        });
        editor.detach_lsp();
        for r in servers {
            let Some(argv) = &r.argv else {
                self.offer_install(&r.spec);
                continue;
            };
            let Some(client) = self.lsp.client(argv, &root, &r.spec) else { continue };
            if r.spec.primary && editor.lsp_link().is_none() {
                editor.attach_lsp(client, &lang);
            } else {
                editor.attach_extra(client, &lang);
            }
        }
        let uri = lsp::uri_for(&path);
        if let Some(d) = self.lsp.diagnostics.borrow().get(&uri) {
            editor.show_diagnostics(d.clone());
        }
    }

    /// Starts the servers marked `with_folder` whose root marker is in the
    /// folder, so their problems show before any file is opened.
    fn start_folder_servers(self: &Rc<Self>, root: &Path) {
        let exts = self.active_extensions();
        for spec in exts.iter().flat_map(|e| &e.language_server).filter(|s| s.with_folder) {
            let Some(lang) = spec.languages.first() else { continue };
            let Some(marker) = spec.root_markers.iter().map(|m| root.join(m)).find(|p| p.exists()) else { continue };
            let custom = self.settings.borrow().lsp.get(lang).cloned();
            let servers = crate::extensions::servers_for(&exts, lang, &marker, root, custom.as_ref(), |p| glib::find_program_in_path(p).is_some());
            for r in servers.iter().filter(|r| r.spec.with_folder) {
                if let Some(argv) = &r.argv {
                    self.lsp.client(argv, root, &r.spec);
                }
            }
        }
    }

    /// Once per session: say a server is missing, with Install when the
    /// extension knows how.
    fn offer_install(&self, spec: &crate::extensions::ServerSpec) {
        if !self.install_offered.borrow_mut().insert(spec.name.clone()) {
            return;
        }
        let program = spec.command.first().cloned().unwrap_or_default();
        let Some(overlay) = self.status.widget.ancestor(adw::ToastOverlay::static_type()).and_downcast::<adw::ToastOverlay>() else { return };
        let toast = adw::Toast::builder().timeout(8).build();
        if spec.install.is_empty() {
            toast.set_title(&format!("The {} language server ({program}) is not installed", spec.name));
        } else {
            toast.set_title(&format!("The {} language server is not installed", spec.name));
            toast.set_button_label(Some("Install"));
            toast.set_action_name(Some("win.install-server"));
            toast.set_action_target_value(Some(&spec.name.to_variant()));
        }
        overlay.add_toast(toast);
    }

    /// Runs an extension's install command in a task terminal, then starts
    /// the server for the open files.
    fn install_server(self: &Rc<Self>, name: &str) {
        let install = {
            let exts = self.extensions.borrow();
            let server = exts.iter().flat_map(|e| e.language_server.iter()).find(|s| s.name == name).map(|s| s.install.clone());
            server.or_else(|| exts.iter().flat_map(|e| e.debugger.iter()).find(|d| d.name == name).map(|d| d.install.clone()))
        };
        let Some(install) = install.filter(|i| !i.is_empty()) else { return };
        let cwd = self.workspace.borrow().clone().unwrap_or_else(glib::home_dir);
        self.show_panel_page("terminal");
        let w = Rc::downgrade(self);
        let name = name.to_string();
        self.terminals.run_task(&format!("Install {name}"), &install, &cwd, move |ok, _| {
            let Some(wb) = w.upgrade() else { return };
            if !ok {
                wb.toast(&format!("Installing {name} failed: see the terminal"));
                return;
            }
            wb.toast(&format!("Installed {name}"));
            wb.install_offered.borrow_mut().remove(&name);
            wb.reattach_all_lsp();
        });
    }

    /// Attaches every open file again (after an install or a settings change).
    fn reattach_all_lsp(self: &Rc<Self>) {
        let mut seen: Vec<*const crate::document::Document> = Vec::new();
        for e in self.editors.borrow().clone() {
            let doc = Rc::as_ptr(&e.doc);
            if !seen.contains(&doc) {
                seen.push(doc);
                self.attach_lsp(&e);
            }
        }
    }

    /// The Language Servers list on the Settings page.
    fn server_infos(&self) -> Vec<crate::settings_page::ServerInfo> {
        let exts = self.extensions.borrow();
        exts.iter()
            .flat_map(|e| {
                e.language_server.iter().map(move |s| crate::settings_page::ServerInfo {
                    name: s.name.clone(),
                    languages: s.languages.join(", "),
                    extension: e.name.clone(),
                    found: s.command.first().is_some_and(|p| glib::find_program_in_path(p).is_some()),
                    install: s.install.clone(),
                })
            })
            .collect()
    }

    /// Line labels a server sends (Dart's "// Padding" closing labels), as
    /// its extension describes them.
    fn lsp_notification(&self, server: &str, method: &str, params: &Value) {
        let spec = self
            .active_extensions()
            .iter()
            .flat_map(|e| e.language_server.iter())
            .find(|s| s.name == server)
            .and_then(|s| s.line_labels.clone())
            .filter(|l| l.notification == method);
        let Some(spec) = spec else { return };
        let Some(path) = params["uri"].as_str().and_then(lsp::path_for) else { return };
        let labels = if self.settings.borrow().line_labels { crate::extensions::line_labels(&spec, params) } else { Vec::new() };
        for e in self.editors.borrow().iter() {
            if e.path.borrow().as_deref() == Some(path.as_path()) {
                e.set_closing_labels(&labels);
            }
        }
    }

    /// The open folder if the file is inside it, else the nearest folder with
    /// a project marker, else the file's folder.
    fn project_root(&self, file: &Path) -> PathBuf {
        let mut markers = crate::extensions::root_markers(&self.active_extensions());
        markers.push(".git".into());
        crate::extensions::project_root(file, self.workspace.borrow().as_deref(), &markers)
    }

    /// The active file's project, else the workspace: where F5, tasks,
    /// extension commands and new terminals run, so each service of a
    /// folder of services runs in its own folder.
    fn active_root(&self) -> Option<PathBuf> {
        match self.active_editor().and_then(|e| e.path.borrow().clone()) {
            Some(p) => Some(self.project_root(&p)),
            None => self.workspace.borrow().clone(),
        }
    }

    fn diagnostics_changed(self: &Rc<Self>, uri: &str) {
        let diags = self.lsp.diagnostics.borrow().get(uri).cloned().unwrap_or_default();
        if let Some(path) = lsp::path_for(uri) {
            for e in self.editors.borrow().iter() {
                if e.path.borrow().as_deref() == Some(path.as_path()) {
                    e.show_diagnostics(diags.clone());
                }
            }
        }
        // Servers publish per file in bursts; rebuild the list once per burst.
        if let Some(id) = self.problems_timer.take() {
            id.remove();
        }
        let w = Rc::downgrade(self);
        let id = glib::timeout_add_local_once(std::time::Duration::from_millis(150), move || {
            if let Some(wb) = w.upgrade() {
                wb.problems_timer.take();
                wb.rebuild_problems();
            }
        });
        self.problems_timer.replace(Some(id));
    }

    /// Tasks: Run Task (or Ctrl+Shift+B, the default build task).
    fn pick_task(self: &Rc<Self>, group: Option<crate::tasks::Group>) {
        let Some(root) = self.active_root() else {
            self.toast("Open a folder to run its tasks");
            return;
        };
        let tasks: Vec<crate::tasks::Task> =
            crate::tasks::detect(&root).into_iter().filter(|t| group.is_none_or(|g| t.group == g)).collect();
        if tasks.is_empty() {
            self.toast("No tasks found (Cargo, package.json, pubspec.yaml, Makefile or .vscode/tasks.json)");
            return;
        }
        if group == Some(crate::tasks::Group::Build)
            && let Some(t) = tasks.iter().find(|t| t.default) {
                self.run_task(t.clone());
                return;
            }
        let items = tasks.iter().map(|t| (t.label.clone(), if t.label == t.command { String::new() } else { t.command.clone() })).collect();
        let w = Rc::downgrade(self);
        palette::pick(&self.window, "Select the task to run", items, move |i| {
            if let Some(wb) = w.upgrade() {
                wb.run_task(tasks[i].clone());
            }
        });
    }

    fn run_task(self: &Rc<Self>, task: crate::tasks::Task) {
        let Some(root) = self.active_root() else { return };
        self.save_all_quietly();
        self.last_task.replace(Some(task.clone()));
        self.show_panel_page("terminal");
        self.status.message.set_text(&format!("⟳ {}", task.label));
        let w = Rc::downgrade(self);
        let label = task.label.clone();
        let cwd = root.clone();
        self.terminals.run_task(&task.label, &task.command, &root, move |ok, output| {
            let Some(wb) = w.upgrade() else { return };
            wb.status.message.set_text("");
            let found = crate::tasks::problems(&output, &cwd);
            let errors = found.iter().filter(|(_, d)| d.severity == 1).count();
            wb.task_problems.replace(found);
            wb.rebuild_problems();
            let msg = match (ok, errors) {
                (true, 0) => format!("{label} finished"),
                (_, 0) => format!("{label} failed"),
                (_, n) => format!("{label}: {n} error{} (see Problems)", if n == 1 { "" } else { "s" }),
            };
            wb.toast(&msg);
        });
    }

    /// A gutter play mark: runs the test (or group) in a terminal, or offers
    /// Run and Debug for `main()`.
    fn run_runnable(self: &Rc<Self>, e: &Rc<Editor>, r: &crate::runnables::Runnable) {
        use crate::runnables::{package_dir, shell_quote, Kind};
        use crate::tasks::{Group, Task};
        let Some(path) = e.path.borrow().clone() else { return };
        let spec = e.runnables.tests.borrow().clone();
        if let (Some(spec), Kind::Test(name)) = (spec, &r.kind) {
            self.offer_test(e, r.line, spec, path, name.clone());
            return;
        }
        let lang = e.source_language_id().unwrap_or_default();
        let marker = if lang == "rust" { "Cargo.toml" } else { "pubspec.yaml" };
        let Some(dir) = package_dir(&path, marker) else {
            self.toast(&format!("No {marker} above this file"));
            return;
        };
        let rel = path.strip_prefix(&dir).unwrap_or(&path).to_string_lossy().into_owned();
        let cd = format!("cd {} && ", shell_quote(&dir.to_string_lossy()));
        let tool = if std::fs::read_to_string(dir.join("pubspec.yaml")).is_ok_and(|p| p.contains("sdk: flutter")) { "flutter" } else { "dart" };
        let task = |label: String, cmd: String, group| Task { label, command: format!("{cd}{cmd}"), group, default: false };
        let task = match (lang.as_str(), &r.kind) {
            ("rust", Kind::Test(name)) => task(format!("cargo test {name}"), format!("cargo test {}", shell_quote(name)), Group::Test),
            ("rust", Kind::Main) => task("cargo run".into(), "cargo run".into(), Group::Other),
            (_, Kind::Test(name)) => task(
                format!("test: {name}"),
                format!("{tool} test {} --plain-name {}", shell_quote(&rel), shell_quote(name)),
                Group::Test,
            ),
            (_, Kind::Main) if rel.ends_with("_test.dart") => {
                task(format!("{tool} test {rel}"), format!("{tool} test {}", shell_quote(&rel)), Group::Test)
            }
            (_, Kind::Main) => {
                self.offer_run_debug(e, r.line);
                return;
            }
        };
        self.run_task(task);
    }

    /// Run or Debug beside an extension test's play mark: Run in a task
    /// terminal, Debug as a launch configuration of the test's debug type.
    fn offer_test(self: &Rc<Self>, e: &Rc<Editor>, line: u32, spec: crate::extensions::TestSpec, path: PathBuf, name: String) {
        use crate::runnables::shell_quote;
        let root = self.project_root(&path);
        let line_cmd = crate::extensions::test_command(&spec.command, &path, &name).iter().map(|a| shell_quote(a)).collect::<Vec<_>>().join(" ");
        let run = {
            let (cmd, label) = (format!("cd {} && {line_cmd}", shell_quote(&root.to_string_lossy())), format!("{}: {name}", spec.name));
            Box::new(move |wb: &Rc<Self>| {
                wb.run_task(crate::tasks::Task { label: label.clone(), command: cmd.clone(), group: crate::tasks::Group::Test, default: false })
            }) as Box<dyn Fn(&Rc<Self>)>
        };
        let debug = Box::new(move |wb: &Rc<Self>| {
            let Some((dbg, _)) = wb.debugger() else {
                wb.toast("No debugger for this project");
                return;
            };
            let config = json!({"type": spec.debug_type, "request": "launch", "name": name, "command": line_cmd, "cwd": root});
            wb.launch_with(dbg, root.clone(), Some(config));
        }) as Box<dyn Fn(&Rc<Self>)>;
        self.offer_at(e, line, vec![("Run", run), ("Debug", debug)]);
    }

    /// Run or Debug, beside `main()`'s play mark, through the project's runner.
    fn offer_run_debug(self: &Rc<Self>, e: &Rc<Editor>, line: u32) {
        let choices = [("Run", "run-app"), ("Debug", "debug-continue")]
            .into_iter()
            .map(|(label, action)| (label, Box::new(move |wb: &Rc<Self>| { wb.run_action(action); }) as Box<dyn Fn(&Rc<Self>)>))
            .collect();
        self.offer_at(e, line, choices);
    }

    /// A popover of choices beside a play mark.
    fn offer_at(self: &Rc<Self>, e: &Rc<Editor>, line: u32, choices: Vec<(&str, Box<dyn Fn(&Rc<Self>)>)>) {
        let Some(it) = e.buffer.iter_at_line(line as i32) else { return };
        let (y, h) = e.view.line_yrange(&it);
        let (_, wy) = e.view.buffer_to_window_coords(gtk::TextWindowType::Widget, 0, y);
        let pop = gtk::Popover::new();
        pop.set_parent(&e.view);
        pop.set_position(gtk::PositionType::Right);
        pop.set_pointing_to(Some(&gtk::gdk::Rectangle::new(0, wy, 1, h)));
        let bx = gtk::Box::new(gtk::Orientation::Vertical, 0);
        for (label, act) in choices {
            let b = gtk::Button::builder().label(label).build();
            b.add_css_class("flat");
            let (w, p) = (Rc::downgrade(self), pop.clone());
            b.connect_clicked(move |_| {
                p.popdown();
                if let Some(wb) = w.upgrade() {
                    act(&wb);
                }
            });
            bx.append(&b);
        }
        pop.set_child(Some(&bx));
        pop.connect_closed(|p| {
            let p = p.clone();
            glib::idle_add_local_once(move || p.unparent());
        });
        pop.popup();
    }

    fn rebuild_problems(&self) {
        const MAX_ROWS: usize = 1000;
        self.problems.remove_all();
        let mut rows = Vec::new();
        let (mut errors, mut warnings, mut total) = (0, 0, 0);
        let root = self.workspace.borrow().clone();
        let lsp_diags = self.lsp.diagnostics.borrow();
        let task_diags = self.task_problems.borrow();
        let mut by_file: Vec<(PathBuf, Vec<&lsp::Diag>)> = lsp_diags
            .iter()
            .filter_map(|(uri, diags)| Some((lsp::path_for(uri)?, diags.iter().collect())))
            .collect();
        for (path, d) in task_diags.iter() {
            match by_file.iter_mut().find(|(p, _)| p == path) {
                // The language server already says the same thing.
                Some((_, v)) if v.iter().any(|o| o.range[..2] == d.range[..2] && o.message.lines().next() == d.message.lines().next()) => {}
                Some((_, v)) => v.push(d),
                None => by_file.push((path.clone(), vec![d])),
            }
        }
        for (path, diags) in by_file {
            let shown = root.as_ref().and_then(|r| path.strip_prefix(r).ok()).unwrap_or(&path).to_string_lossy().into_owned();
            for d in diags {
                total += 1;
                match d.severity {
                    1 => errors += 1,
                    2 => warnings += 1,
                    _ => {}
                }
                let icon = match d.severity {
                    1 => "dialog-error-symbolic",
                    2 => "dialog-warning-symbolic",
                    _ => "dialog-information-symbolic",
                };
                if rows.len() >= MAX_ROWS {
                    continue;
                }
                let hbox = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                let image = gtk::Image::from_icon_name(icon);
                image.add_css_class(if d.severity == 1 { "error" } else { "warning" });
                hbox.append(&image);
                let msg = gtk::Label::builder()
                    .label(d.message.lines().next().unwrap_or(""))
                    .xalign(0.0)
                    .ellipsize(gtk::pango::EllipsizeMode::End)
                    .tooltip_text(&d.message)
                    .build();
                hbox.append(&msg);
                let loc = gtk::Label::new(Some(&format!("{shown}:{}:{}", d.range[0] + 1, d.range[1] + 1)));
                loc.add_css_class("dim-label");
                loc.set_hexpand(true);
                loc.set_xalign(0.0);
                hbox.append(&loc);
                self.problems.append(&hbox);
                rows.push((path.clone(), d.range[0] as i32, d.range[1] as i32));
            }
        }
        if let Some(stack) = self.problems.ancestor(gtk::Stack::static_type()).and_downcast::<gtk::Stack>() {
            stack.set_visible_child_name(if rows.is_empty() { "empty" } else { "list" });
        }
        self.problem_rows.replace(rows);
        self.problems_badge.set_label(&total.to_string());
        self.problems_badge.set_visible(total > 0);
        let plural = |n: usize, w: &str| format!("{n} {w}{}", if n == 1 { "" } else { "s" });
        self.status.problems.set_tooltip_text(Some(&format!("{}, {}", plural(errors, "error"), plural(warnings, "warning"))));
        self.status.problems.set_visible(errors + warnings > 0);
        if let Some(c) = self.status.problems.child().and_downcast::<adw::ButtonContent>() {
            c.set_icon_name(if errors > 0 { "dialog-error-symbolic" } else { "dialog-warning-symbolic" });
            c.set_label(&(errors + warnings).to_string());
        }
    }

    fn goto_definition(self: &Rc<Self>) {
        let Some(editor) = self.active_editor() else { return };
        let Some((client, uri)) = editor.lsp_link() else {
            self.toast("No language server for this file");
            return;
        };
        editor.flush_changes();
        let iter = editor.buffer.iter_at_mark(&editor.buffer.get_insert());
        let pos = lsp::iter_to_pos(&iter, client.utf8.get());
        let w = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let reply = client
                .request("textDocument/definition", json!({"textDocument": {"uri": uri}, "position": pos}))
                .await;
            let Some(wb) = w.upgrade() else { return };
            let Some((uri, range)) = reply.ok().as_ref().and_then(providers::first_location) else {
                wb.toast("No definition found");
                return;
            };
            let Some(path) = lsp::path_for(&uri) else { return };
            let Some(target) = wb.open_file(&path) else { return };
            let iter = lsp::pos_to_iter(target.buffer.upcast_ref(), range[0], range[1], client.utf8.get());
            target.goto(iter.line(), iter.line_offset());
        });
    }

    /// Runs a code action: its edit, then its command.
    fn run_code_action(self: &Rc<Self>, e: &Rc<Editor>, a: Value) {
        // The server that offered it (code_actions tags each one).
        let server = a["fernServer"].as_str().map(String::from);
        let clients = e.lsp_clients();
        let Some((client, _)) = clients.iter().find(|(c, _)| server.as_deref().is_none_or(|s| c.name == s)).cloned() else { return };
        if a.get("edit").is_some() {
            self.apply_workspace_edit(&a["edit"], client.utf8.get());
        }
        // A bare Command, or a CodeAction that carries one.
        let cmd = if a["command"].is_string() { a.clone() } else { a["command"].clone() };
        if let Some(name) = cmd["command"].as_str() {
            let params = json!({"command": name, "arguments": cmd.get("arguments").cloned().unwrap_or(json!([]))});
            let w = Rc::downgrade(self);
            glib::spawn_future_local(async move {
                if let Err(err) = client.request("workspace/executeCommand", params).await
                    && let Some(wb) = w.upgrade() {
                        wb.toast(&err);
                    }
            });
        }
    }

    /// Text of a file: the open editor's buffer if any, else the disk copy.
    fn text_of(&self, path: &Path) -> Option<String> {
        let open = self.editors.borrow().iter().find(|e| e.path.borrow().as_deref() == Some(path)).cloned();
        match open {
            Some(e) => {
                let (s, end) = e.buffer.bounds();
                Some(e.buffer.text(&s, &end, true).to_string())
            }
            None => std::fs::read_to_string(path).ok(),
        }
    }

    fn peek_definition(self: &Rc<Self>) {
        let Some(editor) = self.active_editor() else { return };
        let Some((client, uri)) = editor.lsp_link() else {
            self.toast("No language server for this file");
            return;
        };
        editor.flush_changes();
        let iter = editor.buffer.iter_at_mark(&editor.buffer.get_insert());
        let pos = lsp::iter_to_pos(&iter, client.utf8.get());
        let w = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let reply = client
                .request("textDocument/definition", json!({"textDocument": {"uri": uri}, "position": pos}))
                .await;
            let Some(wb) = w.upgrade() else { return };
            let Some((uri, range)) = reply.ok().as_ref().and_then(providers::first_location) else {
                wb.toast("No definition found");
                return;
            };
            let Some(path) = lsp::path_for(&uri) else { return };
            let Some(text) = wb.text_of(&path) else { return };
            let w = Rc::downgrade(&wb);
            let p = path.clone();
            let open: Rc<dyn Fn()> = Rc::new(move || {
                let Some(wb) = w.upgrade() else { return };
                if let Some(t) = wb.open_file(&p) {
                    let it = lsp::pos_to_iter(t.buffer.upcast_ref(), range[0], range[1], client.utf8.get());
                    t.goto(it.line(), it.line_offset());
                }
            });
            crate::intel::peek(&editor, &path, &text, range[0] as i32, range[1] as i32, open);
        });
    }

    fn find_references(self: &Rc<Self>) {
        let Some(editor) = self.active_editor() else { return };
        let Some((client, uri)) = editor.lsp_link().filter(|(c, _)| c.has_capability("referencesProvider")) else {
            self.toast("References are not available for this file");
            return;
        };
        editor.flush_changes();
        let iter = editor.buffer.iter_at_mark(&editor.buffer.get_insert());
        let utf8 = client.utf8.get();
        let pos = lsp::iter_to_pos(&iter, utf8);
        let w = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let params = json!({"textDocument": {"uri": uri}, "position": pos, "context": {"includeDeclaration": true}});
            let reply = client.request("textDocument/references", params).await;
            let Some(wb) = w.upgrade() else { return };
            let locs: Vec<(PathBuf, [u32; 4])> = match reply {
                Ok(Value::Array(list)) => list
                    .iter()
                    .filter_map(|l| Some((lsp::path_for(l["uri"].as_str()?)?, lsp::parse_range(&l["range"]))))
                    .collect(),
                _ => Vec::new(),
            };
            if locs.is_empty() {
                wb.toast("No references found");
                return;
            }
            let files = {
                let mut f: Vec<&PathBuf> = locs.iter().map(|(p, _)| p).collect();
                f.sort();
                f.dedup();
                f.len()
            };
            let root = wb.workspace.borrow().clone();
            let w2 = Rc::downgrade(&wb);
            let open: Rc<dyn Fn(&Path, u32, u32)> = Rc::new(move |p, l, c| {
                let Some(wb) = w2.upgrade() else { return };
                if let Some(t) = wb.open_file(p) {
                    let it = lsp::pos_to_iter(t.buffer.upcast_ref(), l, c, utf8);
                    t.goto(it.line(), it.line_offset());
                }
            });
            let wb2 = wb.clone();
            let list = crate::intel::references_view(root.as_deref(), &locs, move |p| wb2.text_of(p), open);
            while let Some(c) = wb.references.first_child() {
                wb.references.remove(&c);
            }
            let summary = gtk::Label::builder()
                .label(format!("{} results in {} files", locs.len(), files))
                .xalign(0.0)
                .margin_start(12)
                .margin_top(4)
                .margin_bottom(4)
                .build();
            summary.add_css_class("dim-label");
            wb.references.append(&summary);
            wb.references.append(&list);
            wb.show_panel_page("references");
        });
    }

    fn call_hierarchy(self: &Rc<Self>) {
        let Some(editor) = self.active_editor() else { return };
        let Some((client, uri)) = editor.lsp_link().filter(|(c, _)| c.has_capability("callHierarchyProvider")) else {
            self.toast("Call hierarchy is not available for this file");
            return;
        };
        editor.flush_changes();
        let iter = editor.buffer.iter_at_mark(&editor.buffer.get_insert());
        let utf8 = client.utf8.get();
        let pos = lsp::iter_to_pos(&iter, utf8);
        let w = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let reply = client.request("textDocument/prepareCallHierarchy", json!({"textDocument": {"uri": uri}, "position": pos})).await;
            let Some(wb) = w.upgrade() else { return };
            let Some(item) = reply.ok().and_then(|v| v.as_array()?.first().cloned()) else {
                wb.toast("No call hierarchy here");
                return;
            };
            let w2 = Rc::downgrade(&wb);
            let open: Rc<dyn Fn(&Path, u32, u32)> = Rc::new(move |p, l, c| {
                let Some(wb) = w2.upgrade() else { return };
                if let Some(t) = wb.open_file(p) {
                    let it = lsp::pos_to_iter(t.buffer.upcast_ref(), l, c, utf8);
                    t.goto(it.line(), it.line_offset());
                }
            });
            while let Some(c) = wb.references.first_child() {
                wb.references.remove(&c);
            }
            wb.references.append(&crate::calls::view(client, item, open));
            wb.show_panel_page("references");
        });
    }

    fn workspace_symbols(self: &Rc<Self>) {
        let client = self
            .editors
            .borrow()
            .iter()
            .filter_map(|e| e.lsp_link())
            .map(|(c, _)| c)
            .find(|c| c.has_capability("workspaceSymbolProvider"));
        let Some(client) = client else {
            self.toast("Open a file with a language server to search its symbols");
            return;
        };
        let found: Rc<RefCell<Vec<(PathBuf, [u32; 4])>>> = Rc::default();
        let f = found.clone();
        let root = self.workspace.borrow().clone();
        let c = client.clone();
        let search = move |q: String, deliver: Rc<dyn Fn(Vec<(String, String)>) -> bool>| {
            if q.trim().is_empty() {
                f.borrow_mut().clear();
                deliver(Vec::new());
                return;
            }
            let (c, f, root) = (c.clone(), f.clone(), root.clone());
            glib::spawn_future_local(async move {
                let Ok(Value::Array(list)) = c.request("workspace/symbol", json!({"query": q})).await else { return };
                let mut rows = Vec::new();
                let mut locs = Vec::new();
                for s in list.iter().take(300) {
                    let Some(path) = s["location"]["uri"].as_str().and_then(lsp::path_for) else { continue };
                    let kind = crate::intel::SYMBOL_KINDS.get(s["kind"].as_u64().unwrap_or(0) as usize).unwrap_or(&"");
                    let rel = root.as_ref().and_then(|r| path.strip_prefix(r).ok()).unwrap_or(&path).display().to_string();
                    let container = s["containerName"].as_str().unwrap_or("");
                    let sub = [kind.to_string(), container.to_string(), rel].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join("  ·  ");
                    rows.push((s["name"].as_str().unwrap_or("").to_string(), sub));
                    locs.push((path, lsp::parse_range(&s["location"]["range"])));
                }
                // Kept only with the rows shown, so a pick indexes the right one.
                if deliver(rows) {
                    f.replace(locs);
                }
            });
        };
        let w = Rc::downgrade(self);
        let utf8 = client.utf8.get();
        palette::pick_dynamic(&self.window, "Go to symbol in workspace", search, move |i| {
            let Some(wb) = w.upgrade() else { return };
            let Some((p, r)) = found.borrow().get(i).cloned() else { return };
            if let Some(t) = wb.open_file(&p) {
                let it = lsp::pos_to_iter(t.buffer.upcast_ref(), r[0], r[1], utf8);
                t.goto(it.line(), it.line_offset());
            }
        });
    }

    // ---- source control ----

    fn git_changed(self: &Rc<Self>, st: &git::Status) {
        let n = st.staged.len() + st.unstaged.len();
        self.scm_badge.set_label(&n.to_string());
        self.scm_badge.set_visible(n > 0);
        let in_repo = !st.root.as_os_str().is_empty();
        self.status.branch.set_visible(in_repo);
        if in_repo {
            let label = format!("⎇ {}", if st.branch.is_empty() { "HEAD" } else { &st.branch });
            self.status.branch.set_label(&label);
            let mut counts = String::new();
            if st.behind > 0 {
                counts += &format!(" {}↓", st.behind);
            }
            if st.ahead > 0 {
                counts += &format!(" {}↑", st.ahead);
            }
            // Only when there is something to pull or push, so it isn't
            // taken for a second Refresh.
            self.status.sync_button.set_label(&format!("Sync Changes{counts}"));
            self.status.sync_button.set_visible(st.upstream.is_some() && !counts.is_empty());
        }
        let mut marks = std::collections::HashMap::new();
        for c in st.unstaged.iter().chain(st.staged.iter()) {
            marks.entry(st.root.join(&c.path)).or_insert(c.status);
        }
        if in_repo {
            self.git_marks.borrow_mut().insert(st.root.clone(), marks);
        }
        let all = self.git_marks.borrow().values().flatten().map(|(p, c)| (p.clone(), *c)).collect();
        self.explorer.set_git(all);
        // HEAD moved (commit, checkout, pull): the gutter bases are stale.
        let head = Some(st.head.clone());
        if *self.git_head.borrow() != head {
            self.git_head.replace(head);
            for e in self.editors.borrow().clone() {
                self.load_git_base(&e);
            }
        }
    }

    /// Loads the file's committed text so the gutter can show changed lines.
    fn load_git_base(self: &Rc<Self>, editor: &Rc<Editor>) {
        let Some(path) = editor.path.borrow().clone() else { return };
        let Some(dir) = path.parent().map(Path::to_path_buf) else { return };
        let weak = Rc::downgrade(editor);
        glib::spawn_future_local(async move {
            let base = gio::spawn_blocking(move || {
                let root = git::toplevel(&dir)?;
                let rel = path.strip_prefix(&root).ok()?.to_string_lossy().replace('\\', "/");
                git::show(&root, &format!("HEAD:{rel}"))
            })
            .await
            .ok()
            .flatten();
            if let Some(e) = weak.upgrade() {
                e.set_git_base(base);
                crate::editor_git::refresh(&e);
            }
        });
    }

    fn open_diff(self: &Rc<Self>, root: &Path, rel: &str, staged: bool, status: char) {
        let path = root.join(rel);
        let root = root.to_path_buf();
        let rel = rel.to_string();
        let w = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let p = path.clone();
            let (old, new) = gio::spawn_blocking(move || {
                let head = || git::show(&root, &format!("HEAD:{rel}")).unwrap_or_default();
                let index = || git::show(&root, &format!(":{rel}")).unwrap_or_default();
                let work = || std::fs::read(&p).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
                match (staged, status) {
                    (true, _) => (head(), index()),
                    (false, 'U') => (String::new(), work()),
                    (false, _) => (index(), work()),
                }
            })
            .await
            .unwrap_or_default();
            let Some(wb) = w.upgrade() else { return };
            let labels = if staged { ("HEAD", "Staged") } else if status == 'U' { ("", "Untracked") } else { ("Index", "Working Tree") };
            let w2 = Rc::downgrade(&wb);
            let p = path.clone();
            // Staged: HEAD against the index; otherwise the index against the file.
            let revs = (staged.then_some("HEAD"), None);
            let view = DiffView::new(&path, staged, &old, &new, labels, revs, move || {
                if let Some(wb) = w2.upgrade() {
                    wb.open_file(&p);
                }
            });
            // Same diff open: refresh it in place. Otherwise take the place
            // of the preview diff, if there is one.
            let existing = wb.diffs.borrow().iter().find(|d| d.key == (path.clone(), staged)).map(|d| d.root.clone());
            let preview = wb.diff_preview.borrow().as_ref().and_then(|r| r.upgrade()).filter(|b| wb.group_of(b).is_some());
            let was_preview = existing.is_some() && existing == preview;
            let replace = existing.clone().or_else(|| preview.clone());
            let page = match replace.as_ref().and_then(|old| wb.group_of(old).map(|v| (v.clone(), v.page_position(&v.page(old))))) {
                Some((v, pos)) => {
                    wb.set_active_group(&v);
                    v.insert(&view.root, pos + 1)
                }
                None => wb.tabs().append(&view.root),
            };
            if let Some(old) = &replace {
                wb.close_widget(old);
            }
            // A kept diff stays kept when refreshed.
            if existing.is_none() || was_preview {
                page.set_indicator_icon(Some(&gio::ThemedIcon::new("view-reveal-symbolic")));
                page.set_indicator_tooltip("Preview: click to keep this tab open");
                wb.diff_preview.replace(Some(view.root.downgrade()));
            }
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            page.set_title(&format!("{name} ({})", labels.1));
            page.set_tooltip(&glib::markup_escape_text(&path.to_string_lossy()));
            page.set_icon(Some(&gio::ThemedIcon::new("fern-git-symbolic")));
            view.set_scheme(&wb.scheme_id());
            wb.diffs.borrow_mut().push(view);
            wb.tabs().set_selected_page(&page);
            // Replacing the preview selected this page before it had a title.
            wb.update_status();
        });
    }

    /// Runs a git command for the branch picker, then refreshes.
    fn git_then_refresh(self: &Rc<Self>, root: PathBuf, args: Vec<String>, done: &'static str) {
        let w = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let r = gio::spawn_blocking(move || {
                let a: Vec<&str> = args.iter().map(String::as_str).collect();
                git::run(&root, &a)
            })
            .await
            .unwrap_or_else(|_| Err("git failed".into()));
            let Some(wb) = w.upgrade() else { return };
            match r {
                Ok(_) => wb.toast(done),
                Err(e) => wb.toast(&e),
            }
            wb.scm.refresh();
            wb.reload_unmodified();
        });
    }

    /// The branch picker: switch, create (here or from another branch),
    /// rename, delete, and merge or rebase onto another branch.
    fn pick_branch(self: &Rc<Self>) {
        let Some(root) = self.scm.status.borrow().as_ref().map(|s| s.root.clone()) else {
            self.toast("Not a git repository");
            return;
        };
        let current = self.scm.status.borrow().as_ref().map(|s| s.branch.clone()).unwrap_or_default();
        let branches = git::branches(&root);
        const ACTIONS: [&str; 6] = [
            "+ Create new branch…",
            "+ Create new branch from…",
            "Rename current branch…",
            "Delete branch…",
            "Merge branch into current…",
            "Rebase current branch onto…",
        ];
        let mut items: Vec<(String, String)> = ACTIONS.iter().map(|a| (a.to_string(), String::new())).collect();
        items.extend(branches.iter().map(|b| (b.clone(), if *b == current { "current".to_string() } else { String::new() })));
        let w = Rc::downgrade(self);
        palette::pick(&self.window, "Select a branch to check out", items, move |i| {
            let Some(wb) = w.upgrade() else { return };
            let root = root.clone();
            let ask_name = {
                let wb = wb.clone();
                let root = root.clone();
                move |from: Option<String>| {
                    let root = root.clone();
                    let w = Rc::downgrade(&wb);
                    crate::explorer::prompt(&wb.window, "Create Branch", from.as_deref().map(|f| format!("From {f}")).as_deref(), "", "Create", move |name| {
                        let Some(wb) = w.upgrade() else { return };
                        let name = name.trim().replace(' ', "-");
                        if name.is_empty() {
                            return;
                        }
                        let mut args = vec!["checkout".to_string(), "-q".into(), "-b".into(), name];
                        args.extend(from.clone());
                        wb.git_then_refresh(root.clone(), args, "Branch created");
                    });
                }
            };
            match i {
                0 => ask_name(None),
                1 => {
                    let others = branches.clone();
                    let items = others.iter().map(|b| (b.clone(), String::new())).collect();
                    let wb2 = wb.clone();
                    // After this picker closes.
                    glib::idle_add_local_once(move || {
                        palette::pick(&wb2.window, "Select a branch to create the new one from", items, move |j| ask_name(Some(others[j].clone())));
                    });
                }
                2 => {
                    let w = Rc::downgrade(&wb);
                    let old = current.clone();
                    let body = format!("Rename {old}");
                    crate::explorer::prompt(&wb.window, "Rename Branch", Some(&body), &current, "Rename", move |name| {
                        let name = name.trim().replace(' ', "-");
                        if let Some(wb) = w.upgrade()
                            && !name.is_empty() && name != old {
                                wb.git_then_refresh(root.clone(), vec!["branch".into(), "-m".into(), name], "Branch renamed");
                            }
                    });
                }
                3..=5 => {
                    let others: Vec<String> = branches.iter().filter(|b| **b != current).cloned().collect();
                    let items = others.iter().map(|b| (b.clone(), String::new())).collect();
                    let (title, run): (&str, fn(String) -> (Vec<String>, &'static str)) = match i {
                        // -d refuses unmerged branches; git says why.
                        3 => ("Select a branch to delete", |b| (vec!["branch".into(), "-d".into(), b], "Branch deleted")),
                        4 => ("Select a branch to merge into the current one", |b| (vec!["merge".into(), "--no-edit".into(), b], "Merged")),
                        _ => ("Select a branch to rebase onto", |b| (vec!["rebase".into(), b], "Rebased")),
                    };
                    let wb2 = wb.clone();
                    // After this picker closes.
                    glib::idle_add_local_once(move || {
                        let w = Rc::downgrade(&wb2);
                        palette::pick(&wb2.window, title, items, move |j| {
                            if let Some(wb) = w.upgrade() {
                                let (args, done) = run(others[j].clone());
                                wb.git_then_refresh(root.clone(), args, done);
                            }
                        });
                    });
                }
                _ => {
                    let branch = branches[i - ACTIONS.len()].clone();
                    wb.git_then_refresh(root, vec!["checkout".into(), "-q".into(), branch], "Switched branch");
                }
            }
        });
    }

    /// A commit from COMMITS: pick one of its files, see what it changed.
    fn open_commit(self: &Rc<Self>, root: &Path, hash: &str, subject: &str) {
        let files = git::commit_files(root, hash);
        let short = hash[..7.min(hash.len())].to_string();
        let items = files.iter().map(|(st, p)| (p.clone(), format!("{st}  {short} {subject}"))).collect();
        let w = Rc::downgrade(self);
        let root = root.to_path_buf();
        let hash = hash.to_string();
        palette::pick(&self.window, &format!("Files changed in {short}"), items, move |i| {
            let Some(wb) = w.upgrade() else { return };
            let (st, rel) = files[i].clone();
            wb.open_commit_diff(&root, &hash, st, &rel, &rel, None);
        });
    }

    /// One file as a commit changed it, in a diff tab. `old` and `new` are
    /// its paths before and after (they differ on a rename).
    /// `line`: a line (from 0) of the commit's version to scroll to.
    fn open_commit_diff(self: &Rc<Self>, root: &Path, hash: &str, st: char, old: &str, new: &str, line: Option<usize>) {
        let short = hash[..7.min(hash.len())].to_string();
        let (root, hash, old_rel, rel) = (root.to_path_buf(), hash.to_string(), old.to_string(), new.to_string());
        let w = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let (r2, h2, o2, rel2) = (root.clone(), hash.clone(), old_rel.clone(), rel.clone());
            let (old, new) = gio::spawn_blocking(move || {
                let old = if st == 'A' { String::new() } else { git::show(&r2, &format!("{h2}^:{o2}")).unwrap_or_default() };
                let new = if st == 'D' { String::new() } else { git::show(&r2, &format!("{h2}:{rel2}")).unwrap_or_default() };
                (old, new)
            })
            .await
            .unwrap_or_default();
            let Some(wb) = w.upgrade() else { return };
            let left = format!("{short}^");
            wb.show_diff(&root.join(&rel), &old, &new, (&left, &short), (Some(&left), Some(&hash)), &short, line);
        });
    }

    /// A diff of two texts of `path` in a new tab titled "name (what)".
    /// `revs` name each side's commit for its blame (None: the working file).
    #[allow(clippy::too_many_arguments)]
    fn show_diff(
        self: &Rc<Self>,
        path: &Path,
        old: &str,
        new: &str,
        labels: (&str, &str),
        revs: (Option<&str>, Option<&str>),
        what: &str,
        line: Option<usize>,
    ) {
        let w = Rc::downgrade(self);
        let p = path.to_path_buf();
        let view = DiffView::new(path, false, old, new, labels, revs, move || {
            if let Some(wb) = w.upgrade() {
                wb.open_file(&p);
            }
        });
        let page = self.tabs().append(&view.root);
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        page.set_title(&format!("{name} ({what})"));
        page.set_tooltip(&glib::markup_escape_text(&path.to_string_lossy()));
        page.set_icon(Some(&gio::ThemedIcon::new("fern-git-symbolic")));
        view.set_scheme(&self.scheme_id());
        if let Some(l) = line {
            view.reveal(l);
        }
        self.diffs.borrow_mut().push(view);
        self.tabs().set_selected_page(&page);
    }

    /// The open file's repository, path in it and caret line (from 0).
    fn git_file(self: &Rc<Self>) -> Option<(Rc<Editor>, PathBuf, String, usize)> {
        let e = self.active_editor()?;
        let path = e.path.borrow().clone()?;
        let Some(root) = path.parent().and_then(git::toplevel) else {
            self.toast("This file is not in a Git repository");
            return None;
        };
        let rel = path.strip_prefix(&root).unwrap_or(&path).to_string_lossy().replace('\\', "/");
        let line = e.cursor().0 as usize;
        Some((e, root, rel, line))
    }

    /// The commit that last changed the caret line, from the blame.
    fn line_commit(self: &Rc<Self>, e: &Editor, line: usize) -> Option<git::BlameLine> {
        match e.git.line(line) {
            Some(b) if !b.uncommitted && !b.hash.is_empty() => Some(b),
            Some(_) => {
                self.toast("This line has changes that are not committed yet");
                None
            }
            None => {
                self.toast("Blame is not ready for this file yet");
                None
            }
        }
    }

    /// `rev`'s version of the open file against its text in the editor.
    fn diff_with_working(self: &Rc<Self>, rev: String, line: Option<usize>) {
        let Some((e, root, rel, _)) = self.git_file() else { return };
        let path = root.join(&rel);
        let (s, end) = e.buffer.bounds();
        let working = e.buffer.text(&s, &end, false).to_string();
        let w = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let (r, spec) = (root.clone(), format!("{rev}:{rel}"));
            let old = gio::spawn_blocking(move || git::show(&r, &spec)).await.ok().flatten();
            let Some(wb) = w.upgrade() else { return };
            let Some(old) = old else {
                wb.toast(&format!("The file is not in {rev}"));
                return;
            };
            let label = if rev.len() == 40 { rev[..7].to_string() } else { rev.clone() };
            wb.show_diff(&path, &old, &working, (&label, "Working File"), (Some(&rev), None), &label, line);
        });
    }

    /// The editor's Git commands (its right-click menu and the palette).
    fn git_line_command(self: &Rc<Self>, name: &str) {
        let Some((e, root, rel, line)) = self.git_file() else { return };
        match name {
            "git-line-changes-previous" => {
                let Some(b) = self.line_commit(&e, line) else { return };
                self.open_commit_diff(&root, &b.hash, 'M', &b.path, &b.path, Some(b.orig_line));
            }
            "git-line-changes-working" => {
                let Some(b) = self.line_commit(&e, line) else { return };
                self.diff_with_working(b.hash, Some(line));
            }
            "git-file-changes-previous" => {
                let log = git::file_log(&root, &rel);
                let Some(c) = log.first() else {
                    return self.toast("No commits for this file yet");
                };
                self.open_commit_diff(&root, &c.hash, c.status, &c.old, &c.new, None);
            }
            "git-file-changes-revision" => {
                let log = git::file_log(&root, &rel);
                if log.is_empty() {
                    return self.toast("No commits for this file yet");
                }
                let items = log.iter().map(|c| (c.subject.clone(), format!("{}  ·  {}  ·  {}", &c.hash[..7.min(c.hash.len())], c.author, c.date))).collect();
                let w = Rc::downgrade(self);
                palette::pick(&self.window, "Select a revision to compare the file with", items, move |i| {
                    if let Some(wb) = w.upgrade() {
                        wb.diff_with_working(log[i].hash.clone(), None);
                    }
                });
            }
            "git-file-changes-ref" => {
                let refs = git::refs(&root);
                let items = refs.iter().map(|r| (r.clone(), String::new())).collect();
                let w = Rc::downgrade(self);
                palette::pick(&self.window, "Select a branch or tag to compare the file with", items, move |i| {
                    if let Some(wb) = w.upgrade() {
                        wb.diff_with_working(refs[i].clone(), None);
                    }
                });
            }
            "git-quick-show-line-commit" => {
                let Some(b) = self.line_commit(&e, line) else { return };
                let msg = git::run(&root, &["log", "-1", "--format=%B", &b.hash]).unwrap_or_default();
                let me = git::run(&root, &["config", "user.email"]).unwrap_or_default();
                let (who, _) = crate::editor_git::describe_line(&b, me.trim());
                let short = b.hash[..7].to_string();
                let dialog = adw::AlertDialog::new(Some(&format!("{short}  ·  {who}")), Some(msg.trim_end()));
                dialog.add_responses(&[("copy", "Copy Hash"), ("files", "Show Files"), ("changes", "Open Changes"), ("close", "Close")]);
                dialog.set_default_response(Some("close"));
                dialog.set_close_response("close");
                let w = Rc::downgrade(self);
                dialog.connect_response(None, move |_, resp| {
                    let Some(wb) = w.upgrade() else { return };
                    match resp {
                        "copy" => {
                            wb.window.clipboard().set_text(&b.hash);
                            wb.toast(&format!("Copied {short}"));
                        }
                        "files" => wb.open_commit(&root, &b.hash, &b.summary),
                        "changes" => wb.open_commit_diff(&root, &b.hash, 'M', &b.path, &b.path, Some(b.orig_line)),
                        _ => {}
                    }
                });
                dialog.present(Some(&self.window));
            }
            "git-inspect-line-commit" => {
                let Some(b) = self.line_commit(&e, line) else { return };
                self.open_commit(&root, &b.hash, &b.summary);
            }
            "git-line-history" => {
                let w = Rc::downgrade(self);
                glib::spawn_future_local(async move {
                    let (r, f) = (root.clone(), rel.clone());
                    let log = gio::spawn_blocking(move || git::line_log(&r, &f, line + 1)).await.unwrap_or_default();
                    let Some(wb) = w.upgrade() else { return };
                    if log.is_empty() {
                        return wb.toast("No commits for this line yet");
                    }
                    let items = log.iter().map(|(h, a, d, s)| (s.clone(), format!("{}  ·  {a}  ·  {d}", &h[..7.min(h.len())]))).collect();
                    let w = Rc::downgrade(&wb);
                    palette::pick(&wb.window, &format!("History of line {}", line + 1), items, move |i| {
                        if let Some(wb) = w.upgrade() {
                            wb.open_commit_diff(&root, &log[i].0, 'M', &rel, &rel, None);
                        }
                    });
                });
            }
            "git-toggle-file-blame" => crate::editor_git::toggle_file_blame(&e),
            _ => {}
        }
    }

    /// Git: Open on Remote / Copy Remote Link: the file and selected lines
    /// on GitHub (GitLab, Bitbucket) at the current commit, a permalink.
    fn remote_link(self: &Rc<Self>, open: bool) {
        let Some(e) = self.active_editor() else { return };
        let Some(path) = e.path.borrow().clone() else { return };
        let Some(root) = path.parent().and_then(git::toplevel) else {
            self.toast("This file is not in a Git repository");
            return;
        };
        let rel = path.strip_prefix(&root).unwrap_or(&path).to_string_lossy().replace('\\', "/");
        let (a, b) = match e.buffer.selection_bounds() {
            Some((s, mut end)) => {
                // A selection ending at a line's start does not take that line.
                if end.line_offset() == 0 && end.line() > s.line() {
                    end.backward_line();
                }
                (s.line() as u32 + 1, end.line() as u32 + 1)
            }
            None => {
                let l = e.cursor().0 as u32 + 1;
                (l, l)
            }
        };
        let remote = git::run(&root, &["remote", "get-url", "origin"]).unwrap_or_default();
        let rev = git::run(&root, &["rev-parse", "HEAD"]).unwrap_or_default();
        let Some(url) = git::web_link(&remote, rev.trim(), &rel, (a, b)) else {
            self.toast("The origin remote is not on GitHub, GitLab or Bitbucket");
            return;
        };
        if open {
            let _ = gio::AppInfo::launch_default_for_uri(&url, None::<&gio::AppLaunchContext>);
        } else {
            self.window.clipboard().set_text(&url);
            self.toast("Copied the link");
        }
    }

    /// Git: View File History: the commits that touched the current file;
    /// picking one shows what it changed there.
    /// `path`: the file (None: the open one).
    fn file_history(self: &Rc<Self>, path: Option<PathBuf>) {
        let Some(path) = path.or_else(|| self.active_editor().and_then(|e| e.path.borrow().clone())) else {
            self.toast("Open a file to see its history");
            return;
        };
        let Some(root) = path.parent().and_then(git::toplevel) else {
            self.toast("This file is not in a Git repository");
            return;
        };
        let rel = path.strip_prefix(&root).unwrap_or(&path).to_string_lossy().into_owned();
        let w = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let (r, f) = (root.clone(), rel.clone());
            let log = gio::spawn_blocking(move || git::file_log(&r, &f)).await.unwrap_or_default();
            let Some(wb) = w.upgrade() else { return };
            if log.is_empty() {
                wb.toast("No commits for this file yet");
                return;
            }
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let items = log.iter().map(|c| (c.subject.clone(), format!("{}  ·  {}  ·  {}", &c.hash[..7.min(c.hash.len())], c.author, c.date))).collect();
            let w = Rc::downgrade(&wb);
            palette::pick(&wb.window, &format!("History of {name}"), items, move |i| {
                if let Some(wb) = w.upgrade() {
                    let c = &log[i];
                    wb.open_commit_diff(&root, &c.hash, c.status, &c.old, &c.new, None);
                }
            });
        });
    }

    /// After a checkout or pull, reload open files that have no local edits.
    fn reload_unmodified(&self) {
        for e in self.editors.borrow().iter() {
            let Some(path) = e.path.borrow().clone() else { continue };
            if !e.is_dirty() && path.exists() {
                let (line, col) = e.cursor();
                if e.load(&path).is_ok() {
                    e.goto(line, col);
                }
            }
        }
    }

    // ---- more commands ----

    fn save_all_quietly(self: &Rc<Self>) {
        for e in self.editors.borrow().clone() {
            if e.is_dirty() && e.path.borrow().is_some() {
                self.write(&e);
            }
        }
    }

    fn close_all(self: &Rc<Self>) {
        let dirty: Vec<Rc<Editor>> = self.editors.borrow().iter().filter(|e| e.is_dirty()).cloned().collect();
        let close = {
            let w = Rc::downgrade(self);
            move || {
                let Some(wb) = w.upgrade() else { return };
                wb.closing_all.set(true);
                let groups: Vec<adw::TabView> = wb.groups.borrow().iter().map(|(v, _)| v.clone()).collect();
                for t in groups {
                    while t.n_pages() > 0 {
                        t.close_page(&t.nth_page(0));
                    }
                }
                wb.closing_all.set(false);
            }
        };
        if dirty.is_empty() {
            close();
            return;
        }
        let dialog = adw::AlertDialog::new(
            Some(&format!("Save changes to {} files?", dirty.len())),
            Some(&dirty.iter().map(|e| e.title()).collect::<Vec<_>>().join(", ")),
        );
        dialog.add_responses(&[("cancel", "Cancel"), ("discard", "Don't Save"), ("save", "Save All")]);
        dialog.set_response_appearance("discard", adw::ResponseAppearance::Destructive);
        dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
        dialog.set_close_response("cancel");
        let w = Rc::downgrade(self);
        dialog.connect_response(None, move |_, resp| {
            let Some(wb) = w.upgrade() else { return };
            match resp {
                "save" => {
                    for e in &dirty {
                        if e.path.borrow().is_some() {
                            wb.write_now(e);
                        }
                    }
                    if dirty.iter().any(|e| e.is_dirty()) {
                        wb.toast("Untitled files were left open");
                        wb.closing_all.set(true);
                        for e in wb.editors.borrow().clone().iter().filter(|e| !e.is_dirty()) {
                            wb.close_widget(&e.root);
                        }
                        wb.closing_all.set(false);
                        return;
                    }
                    close();
                }
                "discard" => close(),
                _ => {}
            }
        });
        dialog.present(Some(&self.window));
    }

    fn open_recent(self: &Rc<Self>) {
        let recent: Vec<PathBuf> = self.recent.borrow().iter().filter(|p| p.is_dir()).cloned().collect();
        if recent.is_empty() {
            self.toast("No recent folders");
            return;
        }
        let home = glib::home_dir();
        let items = recent
            .iter()
            .map(|p| {
                let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let dir = p.parent().map(|d| match d.strip_prefix(&home) {
                    Ok(rel) => format!("~/{}", rel.display()),
                    Err(_) => d.display().to_string(),
                });
                (name, dir.unwrap_or_default())
            })
            .collect();
        let w = Rc::downgrade(self);
        palette::pick(&self.window, "Select a folder to open", items, move |i| {
            if let Some(wb) = w.upgrade() {
                wb.open_folder(&recent[i]);
            }
        });
    }

    /// VS Code's Color Theme picker: light themes, then dark ones.
    fn pick_color_theme(self: &Rc<Self>) {
        let mgr = sourceview5::StyleSchemeManager::default();
        let mut ids: Vec<String> = mgr.scheme_ids().iter().map(|s| s.to_string()).collect();
        ids.sort_by_key(|id| crate::settings::theme_dark(id));
        let current = self.scheme_id();
        let items = ids
            .iter()
            .map(|id| {
                let name = mgr.scheme(id).map(|s| s.name().to_string()).unwrap_or(id.clone());
                let kind = crate::settings::theme_kind(id);
                (name, if *id == current { format!("{kind} · current") } else { kind.to_string() })
            })
            .collect();
        let w = Rc::downgrade(self);
        palette::pick(&self.window, "Select Color Theme", items, move |i| {
            let Some(wb) = w.upgrade() else { return };
            let id = ids[i].clone();
            wb.change_setting(Box::new(move |s| {
                // With auto detect, the pick becomes the preferred theme of its kind.
                if !s.auto_detect_color_scheme {
                    s.color_theme = id;
                } else if crate::settings::theme_dark(&id) {
                    s.editor_scheme_dark = id;
                } else {
                    s.editor_scheme_light = id;
                }
            }));
        });
    }

    // ---- extensions ----

    /// The extensions that are switched on.
    fn active_extensions(&self) -> Vec<crate::extensions::Extension> {
        let disabled = self.settings.borrow().disabled_extensions.clone();
        self.extensions.borrow().iter().filter(|e| !disabled.contains(&e.name)).cloned().collect()
    }

    /// After extensions are switched, added or removed: snippets, servers,
    /// runner and the Extensions view follow.
    fn extensions_changed(self: &Rc<Self>) {
        crate::extensions::use_snippets(&self.active_extensions());
        for e in self.editors.borrow().iter() {
            e.update_colors();
        }
        let w = Rc::downgrade(self);
        let toggle: Rc<dyn Fn(String, bool)> = Rc::new(move |name, on| {
            let Some(wb) = w.upgrade() else { return };
            wb.change_setting(Box::new(move |s| {
                s.disabled_extensions.retain(|n| *n != name);
                if !on {
                    s.disabled_extensions.push(name);
                }
            }));
            crate::extensions::use_snippets(&wb.active_extensions());
            // Labels from a server that is going away.
            for e in wb.editors.borrow().iter() {
                e.set_closing_labels(&[]);
                e.update_colors();
            }
            wb.reattach_all_lsp();
            wb.update_device_button();
        });
        self.extensions_view.set(&self.extensions.borrow(), &self.settings.borrow().disabled_extensions, toggle);
        self.reattach_all_lsp();
        self.update_device_button();
    }

    /// Asks for a name, then makes an extension folder from the template,
    /// for the open file's language, and opens its manifest.
    fn new_extension(self: &Rc<Self>) {
        let lang = self.active_editor().and_then(|e| e.source_language_id()).map(|l| lsp::language_id(&l).to_string()).unwrap_or_else(|| "plaintext".into());
        let w = Rc::downgrade(self);
        let body = format!("A folder in your extensions folder, for {lang} files to start with");
        let initial = lang.clone();
        crate::explorer::prompt(&self.window, "New Extension", Some(&body), &initial, "Create", move |name| {
            let Some(wb) = w.upgrade() else { return };
            let name: String = name.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' }).collect();
            let dir = crate::extensions::user_dir().join(&name);
            if dir.exists() {
                wb.toast(&format!("There is already an extension called {name}"));
                return;
            }
            let manifest = include_str!("../data/extension-template.toml").replace("{name}", &name).replace("{lang}", &lang);
            let snippets = format!(
                "{{\n  \"Example\": {{\n    \"prefix\": \"{name}\",\n    \"body\": [\"${{1:hello}} from {name}$0\"],\n    \"description\": \"An example snippet\"\n  }}\n}}\n"
            );
            let made = std::fs::create_dir_all(dir.join("snippets"))
                .and_then(|_| std::fs::write(dir.join("extension.toml"), manifest))
                .and_then(|_| std::fs::write(dir.join("snippets").join(format!("{name}.json")), snippets));
            if let Err(e) = made {
                wb.toast(&format!("Could not create the extension: {e}"));
                return;
            }
            wb.run_action("reload-extensions");
            wb.open_file(&dir.join("extension.toml"));
            wb.toast("Edit it, save, then Reload Extensions");
        });
    }

    /// The guide to writing extensions, EXTENSIONS.md, in a tab of its own.
    fn extension_guide(self: &Rc<Self>) {
        let open = self.previews.borrow().iter().find(|p| p.root.widget_name() == "extension-guide").map(|p| p.root.clone());
        if let Some(root) = open {
            self.select_widget(&root);
            return;
        }
        let guide = crate::markdown::Preview::document(include_str!("../EXTENSIONS.md"));
        guide.root.set_widget_name("extension-guide");
        let tabs = self.tabs();
        let page = tabs.append(&guide.root);
        page.set_title("Extension Guide");
        page.set_icon(Some(&gio::ThemedIcon::new("help-browser-symbolic")));
        tabs.set_selected_page(&page);
        self.previews.borrow_mut().push(guide);
    }

    /// Looks for a new release: on start as the Updates setting says, or
    /// when asked (`manual`), which always reports and never installs.
    pub fn check_for_updates(self: &Rc<Self>, manual: bool) {
        let mode = self.settings.borrow().updates.clone();
        if !manual && (mode == "off" || crate::update::is_dev_build()) {
            return;
        }
        let w = Rc::downgrade(self);
        crate::update::check(!manual && mode == "auto" && !crate::update::is_packaged(), move |o| {
            if let Some(wb) = w.upgrade() {
                wb.update_outcome(o, manual);
            }
        });
    }

    fn update_outcome(self: &Rc<Self>, o: crate::update::Outcome, manual: bool) {
        use crate::update::Outcome;
        match o {
            Outcome::UpToDate if manual => self.toast(&format!("Fern {} is the latest version", crate::update::current())),
            Outcome::Installed(v) => self.toast(&format!("Fern {v} is installed: restart Fern to use it")),
            Outcome::Failed(e) if manual => self.toast(&format!("Could not update Fern: {e}")),
            Outcome::Available(r) if crate::update::is_packaged() => {
                self.toast(&format!("Fern {} is available: update it with your package manager", r.version));
            }
            Outcome::Available(r) => {
                let Some(overlay) = self.status.widget.ancestor(adw::ToastOverlay::static_type()).and_downcast::<adw::ToastOverlay>() else { return };
                let toast = adw::Toast::builder().title(format!("Fern {} is available", r.version)).button_label("Update").timeout(0).build();
                let w = Rc::downgrade(self);
                let r = std::cell::Cell::new(Some(r));
                toast.connect_button_clicked(move |_| {
                    let (Some(wb), Some(r)) = (w.upgrade(), r.take()) else { return };
                    wb.toast(&format!("Downloading Fern {}…", r.version));
                    let w = Rc::downgrade(&wb);
                    crate::update::install_release(r, move |o| {
                        if let Some(wb) = w.upgrade() {
                            wb.update_outcome(o, true);
                        }
                    });
                });
                overlay.add_toast(toast);
            }
            _ => {}
        }
    }

    // ---- debugging ----

    fn debugger(&self) -> Option<(crate::extensions::DebuggerSpec, PathBuf)> {
        let root = self.active_root()?;
        crate::extensions::debugger_for(&self.active_extensions(), &root).map(|d| (d, root))
    }

    /// F5: continues when paused, else starts debugging with the project's
    /// debugger, else runs it.
    fn start_debug(self: &Rc<Self>) {
        let session = self.debug_session.borrow().clone();
        if let Some(s) = session {
            if s.stopped.get() {
                self.debug_step("continue");
            } else {
                self.show_sidebar_page("debug");
            }
            return;
        }
        let Some((spec, root)) = self.debugger() else {
            self.run_app();
            return;
        };
        let configs = self.launch_configs(&spec, &root);
        let remembered = self.launch_choice.borrow().get(&root).cloned();
        let chosen = match configs.len() {
            0 => Some(None),
            1 => Some(configs.first().cloned()),
            _ => remembered.and_then(|n| configs.iter().find(|c| c["name"] == n.as_str()).cloned()).map(Some),
        };
        match chosen {
            Some(config) => self.launch_with(spec, root, config),
            None => self.pick_launch_config(spec, root, configs),
        }
    }

    /// The project's launch.json configurations the debugger runs.
    fn launch_configs(&self, spec: &crate::extensions::DebuggerSpec, root: &Path) -> Vec<Value> {
        let launch = std::fs::read_to_string(root.join(".vscode/launch.json")).ok().and_then(|t| crate::dap::parse_jsonc(&t));
        launch.as_ref().and_then(|l| l["configurations"].as_array()).into_iter().flatten().filter(|c| c["type"].as_str().is_some_and(|t| spec.runs(t))).cloned().collect()
    }

    /// Several configurations: asks which, and remembers it for the project.
    fn pick_launch_config(self: &Rc<Self>, spec: crate::extensions::DebuggerSpec, root: PathBuf, configs: Vec<Value>) {
        let items = configs.iter().map(|c| (c["name"].as_str().unwrap_or("Unnamed").to_string(), c["command"].as_str().or(c["program"].as_str()).unwrap_or("").to_string())).collect();
        let w = Rc::downgrade(self);
        palette::pick(&self.window, "Select the launch configuration", items, move |i| {
            let Some(wb) = w.upgrade() else { return };
            let config = configs[i].clone();
            wb.launch_choice.borrow_mut().insert(root.clone(), config["name"].as_str().unwrap_or("").to_string());
            wb.launch_with(spec.clone(), root.clone(), Some(config));
        });
    }

    fn launch_with(self: &Rc<Self>, spec: crate::extensions::DebuggerSpec, root: PathBuf, config: Option<Value>) {
        if spec.device {
            self.with_device(move |wb, id| wb.launch_debug(spec, root, id, config));
        } else {
            self.launch_debug(spec, root, String::new(), config);
        }
    }

    /// Launch arguments: a launch.json configuration of the debugger's own
    /// type over the extension's, one of another type (node-terminal) as
    /// it is; with variables filled in. `request` says launch or attach.
    fn debug_arguments(&self, spec: &crate::extensions::DebuggerSpec, root: &Path, device: &str, config: Option<&Value>) -> Value {
        let own = config.is_none_or(|c| c["type"] == spec.kind.as_str());
        let adapt = config.and_then(|c| Some((spec.adapt.get(c["type"].as_str()?)?, c)));
        let args = if let Some((template, c)) = adapt {
            let vars: Vec<(String, String)> =
                c.as_object().into_iter().flatten().filter_map(|(k, v)| Some((format!("config:{k}"), v.as_str()?.to_string()))).collect();
            let vars: Vec<(&str, &str)> = vars.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
            let mut a = crate::dap::substitute(template, &vars);
            a["cwd"] = c.get("cwd").cloned().unwrap_or(json!("${workspaceFolder}"));
            if let Some(env) = c.get("env") {
                a["env"] = env.clone();
            }
            a
        } else {
            let mut a = if own && spec.arguments.is_object() { spec.arguments.clone() } else { json!({"cwd": "${workspaceFolder}"}) };
            if let Some(Value::Object(c)) = config {
                for (k, v) in c {
                    if k != "name" && !(own && k == "type") {
                        a[k.as_str()] = v.clone();
                    }
                }
            }
            a
        };
        let file = self.active_editor().and_then(|e| e.path.borrow().clone()).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        let root = root.to_string_lossy();
        crate::dap::substitute(&args, &[("workspaceFolder", &root), ("file", &file), ("device", device)])
    }

    fn launch_debug(self: &Rc<Self>, spec: crate::extensions::DebuggerSpec, root: PathBuf, device: String, config: Option<Value>) {
        let home = glib::home_dir().to_string_lossy().into_owned();
        let requires = spec.requires.replace("${home}", &home);
        if !requires.is_empty() && !Path::new(&requires).exists() {
            let Some(overlay) = self.status.widget.ancestor(adw::ToastOverlay::static_type()).and_downcast::<adw::ToastOverlay>() else { return };
            let toast = adw::Toast::builder().title(format!("The {} debugger is not installed", spec.name)).timeout(8).build();
            if !spec.install.is_empty() {
                toast.set_button_label(Some("Install"));
                toast.set_action_name(Some("win.install-server"));
                toast.set_action_target_value(Some(&spec.name.to_variant()));
            }
            overlay.add_toast(toast);
            return;
        }
        let args = self.debug_arguments(&spec, &root, &device, config.as_ref());
        self.save_all_quietly();
        self.debug.clear_console();
        self.show_sidebar_page("debug");
        self.show_panel_page("debug-console");
        let id = self.debug_ids.get() + 1;
        self.debug_ids.set(id);
        let w = Rc::downgrade(self);
        let on_event = move |ev: &str, body: &Value| {
            if let Some(wb) = w.upgrade() {
                wb.debug_event(id, ev, body);
            }
        };
        let port = (spec.connect == "tcp").then(crate::dap::free_port).flatten();
        let command: Vec<String> =
            spec.command.iter().map(|a| a.replace("${home}", &home).replace("${port}", &port.map(|p| p.to_string()).unwrap_or_default())).collect();
        let started = match port {
            Some(p) => crate::dap::Adapter::start_tcp(&command, &root, p, on_event),
            None => crate::dap::Adapter::start(&command, &root, on_event),
        };
        let adapter = match started {
            Ok(a) => a,
            Err(e) => {
                self.toast(&format!("Could not start {}: {e}", spec.command.join(" ")));
                return;
            }
        };
        let session = Rc::new(DebugSession {
            id,
            port,
            parent: None,
            adapter: adapter.clone(),
            spec: spec.clone(),
            thread: Cell::new(1),
            stopped: Cell::new(false),
            frames: RefCell::default(),
            frame: Cell::new(None),
            configured: Cell::new(false),
        });
        self.debug_session.replace(Some(session));
        self.refresh_run_bar();
        let w = Rc::downgrade(self);
        self.debug.set_fetch(Some(Rc::new(move |reference, store: &gio::ListStore| {
            let Some(a) = w.upgrade().and_then(|wb| wb.debug_session.borrow().as_ref().map(|s| s.adapter.clone())) else { return };
            let store = store.clone();
            glib::spawn_future_local(async move {
                let Ok(r) = a.request("variables", json!({"variablesReference": reference})).await else { return };
                let vars: Vec<glib::BoxedAnyObject> = r["variables"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|v| {
                        glib::BoxedAnyObject::new(crate::debug::Var {
                            name: v["name"].as_str().unwrap_or("").to_string(),
                            value: v["value"].as_str().unwrap_or("").to_string(),
                            reference: v["variablesReference"].as_i64().unwrap_or(0),
                        })
                    })
                    .collect();
                store.splice(0, store.n_items(), &vars);
            });
        })));
        self.debug.status.set_text(&format!("Starting {}…", spec.name));
        let w = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let init = adapter.request("initialize", initialize_args(&spec.kind)).await;
            let Some(wb) = w.upgrade() else { return };
            match init {
                Ok(caps) => {
                    adapter.capabilities.replace(caps);
                }
                Err(e) => {
                    wb.toast(&format!("{} did not start: {e}", spec.name));
                    wb.end_debug();
                    return;
                }
            }
            // The launch reply may come after configurationDone.
            let request = args["request"].as_str().unwrap_or("launch").to_string();
            let reply = adapter.request(&request, args).await;
            if let (Err(e), Some(wb)) = (reply, w.upgrade()) {
                wb.debug.print(&format!("Launch failed: {e}\n"), "stderr");
                wb.toast(&format!("Launch failed: {e}"));
                wb.end_debug();
            }
        });
    }

    /// A child session a TCP adapter asks for (js-debug runs the program
    /// in one): a new connection that becomes the session on show.
    fn start_child_session(self: &Rc<Self>, parent: &Rc<DebugSession>, args: &Value) {
        let Some(port) = parent.port else { return };
        let id = self.debug_ids.get() + 1;
        self.debug_ids.set(id);
        let w = Rc::downgrade(self);
        let adapter = crate::dap::Adapter::connect_to(None, port, move |ev, body| {
            if let Some(wb) = w.upgrade() {
                wb.debug_event(id, ev, body);
            }
        });
        let child = Rc::new(DebugSession {
            id,
            port: Some(port),
            parent: Some(parent.clone()),
            adapter: adapter.clone(),
            spec: parent.spec.clone(),
            thread: Cell::new(0),
            stopped: Cell::new(false),
            frames: RefCell::default(),
            frame: Cell::new(None),
            configured: Cell::new(false),
        });
        self.debug_session.replace(Some(child));
        let kind = parent.spec.kind.clone();
        let request = args["request"].as_str().unwrap_or("launch").to_string();
        let config = args["configuration"].clone();
        let w = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            if let Ok(caps) = adapter.request("initialize", initialize_args(&kind)).await {
                adapter.capabilities.replace(caps);
            }
            if let (Err(e), Some(wb)) = (adapter.request(&request, config).await, w.upgrade()) {
                wb.debug.print(&format!("Could not start the program: {e}\n"), "stderr");
            }
        });
    }

    fn debug_event(self: &Rc<Self>, id: u32, ev: &str, body: &Value) {
        let Some(active) = self.debug_session.borrow().clone() else { return };
        let s = if active.id == id {
            active.clone()
        } else if let Some(p) = active.parent.clone().filter(|p| p.id == id) {
            p
        } else {
            return;
        };
        // A parent that handed over to a child: only its output and end matter.
        if !Rc::ptr_eq(&s, &active) && !matches!(ev, "output" | "terminated" | "fern.exit" | "fern.startDebugging" | "fern.runInTerminal") {
            return;
        }
        match ev {
            "fern.startDebugging" => self.start_child_session(&s, body),
            "fern.runInTerminal" => {
                let mut argv: Vec<String> = body["args"].as_array().into_iter().flatten().filter_map(|a| a.as_str().map(String::from)).collect();
                // A command line, as js-debug's node-terminal sends "npm run start:dev".
                if body["argsCanBeInterpretedByShell"] == true {
                    argv = vec!["/bin/sh".into(), "-c".into(), argv.join(" ")];
                }
                let cwd = body["cwd"].as_str().map(PathBuf::from).or_else(|| self.active_root()).unwrap_or_else(glib::home_dir);
                // Null values unset a variable; VTE only adds, so they are left out.
                let env: Vec<String> = body["env"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter_map(|(k, v)| v.as_str().map(|v| format!("{k}={v}")))
                    .collect();
                if !argv.is_empty() {
                    self.show_panel_page("terminal");
                    self.terminals.run_in_terminal(body["title"].as_str().unwrap_or("Debug"), &argv, &cwd, &env);
                }
            }
            "initialized" if s.configured.get() => {}
            "initialized" => {
                let files: Vec<PathBuf> = self.breakpoints.borrow().keys().cloned().collect();
                for f in files {
                    self.send_breakpoints(&s, &f);
                }
                // The adapter's default exception filters (uncaught ones).
                let filters: Vec<Value> = s.adapter.capabilities.borrow()["exceptionBreakpointFilters"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|f| f["default"].as_bool() == Some(true))
                    .map(|f| f["filter"].clone())
                    .collect();
                s.adapter.send("setExceptionBreakpoints", json!({"filters": filters}));
                s.adapter.send("configurationDone", json!({}));
                s.configured.set(true);
                self.debug.status.set_text(&format!("{}: running", s.spec.name));
            }
            "output" => {
                let category = body["category"].as_str().unwrap_or("console");
                if category != "telemetry" {
                    self.debug.print(body["output"].as_str().unwrap_or(""), category);
                }
            }
            "thread" if body["reason"] == "started" => {
                if let Some(t) = body["threadId"].as_i64() {
                    s.thread.set(t);
                }
            }
            "stopped" => {
                if let Some(t) = body["threadId"].as_i64() {
                    s.thread.set(t);
                }
                s.stopped.set(true);
                let what = match body["description"].as_str() {
                    Some(d) => d.to_string(),
                    None => format!("Paused on {}", body["reason"].as_str().unwrap_or("pause")),
                };
                self.debug.status.set_text(&format!("{}: {what}", s.spec.name));
                self.refresh_run_bar();
                self.load_stack(&s);
            }
            "continued" => {
                s.stopped.set(false);
                s.frame.set(None);
                self.debug.clear();
                self.clear_debug_line();
                self.debug.status.set_text(&format!("{}: running", s.spec.name));
                self.refresh_run_bar();
            }
            "exited" => {
                let code = body["exitCode"].as_i64().unwrap_or(0);
                self.debug.print(&format!("Exited with code {code}.\n"), if code == 0 { "console" } else { "stderr" });
            }
            "terminated" | "fern.exit" => self.end_debug(),
            _ => {}
        }
    }

    fn load_stack(self: &Rc<Self>, s: &Rc<DebugSession>) {
        let w = Rc::downgrade(self);
        let s = s.clone();
        glib::spawn_future_local(async move {
            let Ok(r) = s.adapter.request("stackTrace", json!({"threadId": s.thread.get(), "startFrame": 0, "levels": 50})).await else { return };
            let Some(wb) = w.upgrade() else { return };
            let frames: Vec<Value> = r["stackFrames"].as_array().cloned().unwrap_or_default();
            let rows: Vec<(String, String)> = frames
                .iter()
                .map(|f| {
                    let place = f["source"]["path"]
                        .as_str()
                        .map(|p| format!("{}:{}", Path::new(p).file_name().map(|n| n.to_string_lossy()).unwrap_or_default(), f["line"]))
                        .or_else(|| f["source"]["name"].as_str().map(String::from))
                        .unwrap_or_default();
                    (f["name"].as_str().unwrap_or("?").to_string(), place)
                })
                .collect();
            s.frames.replace(frames.clone());
            let w2 = Rc::downgrade(&wb);
            wb.debug.set_stack(&rows, move |i| {
                if let Some(wb) = w2.upgrade() {
                    wb.select_frame(i);
                }
            });
            // The first frame in the project's files; SDK frames only open
            // when clicked.
            let root = wb.workspace.borrow().clone();
            let ours = frames.iter().position(|f| {
                f["source"]["path"].as_str().is_some_and(|p| root.as_ref().is_some_and(|r| Path::new(p).starts_with(r)))
            });
            if let Some(i) = ours {
                wb.select_frame(i);
            }
        });
    }

    fn select_frame(self: &Rc<Self>, index: usize) {
        let Some(s) = self.debug_session.borrow().clone() else { return };
        let Some(frame) = s.frames.borrow().get(index).cloned() else { return };
        let id = frame["id"].as_i64();
        s.frame.set(id);
        self.clear_debug_line();
        if let Some(path) = frame["source"]["path"].as_str().map(PathBuf::from).filter(|p| p.is_file()) {
            let line = frame["line"].as_i64().unwrap_or(1) as i32 - 1;
            let col = frame["column"].as_i64().unwrap_or(1) as i32 - 1;
            self.open_location(&path, line, col.max(0));
            let path = path.canonicalize().unwrap_or(path);
            for e in self.editors.borrow().iter() {
                if e.path.borrow().as_deref() == Some(path.as_path()) {
                    e.set_debug_line(Some(line as u32));
                }
            }
        }
        let Some(id) = id else { return };
        let w = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let Ok(r) = s.adapter.request("scopes", json!({"frameId": id})).await else { return };
            let Some(wb) = w.upgrade() else { return };
            let scopes = r["scopes"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|sc| crate::debug::Var {
                    name: sc["name"].as_str().unwrap_or("").to_string(),
                    value: String::new(),
                    reference: sc["variablesReference"].as_i64().unwrap_or(0),
                })
                .collect();
            wb.debug.set_scopes(scopes);
        });
    }

    fn clear_debug_line(&self) {
        for e in self.editors.borrow().iter() {
            e.set_debug_line(None);
        }
    }

    /// continue, next, stepIn, stepOut or pause.
    fn debug_step(self: &Rc<Self>, command: &str) {
        let Some(s) = self.debug_session.borrow().clone() else {
            if command == "continue" {
                self.start_debug();
            } else {
                self.toast("Not debugging: press F5");
            }
            return;
        };
        if command == "pause" {
            if !s.stopped.get() {
                s.adapter.send("pause", json!({"threadId": s.thread.get()}));
            }
            return;
        }
        if !s.stopped.get() {
            return;
        }
        s.adapter.send(command, json!({"threadId": s.thread.get()}));
    }

    fn debug_reload(&self, full: bool) {
        let Some(s) = self.debug_session.borrow().clone() else { return };
        let request = if full { &s.spec.restart_request } else { &s.spec.reload_request };
        if request.is_empty() {
            self.toast(&format!("{} cannot {}", s.spec.name, if full { "restart" } else { "reload" }));
            return;
        }
        s.adapter.send(request, json!({}));
        self.debug.status.set_text(&format!("{}: {}", s.spec.name, if full { "restarting…" } else { "reloading…" }));
    }

    fn stop_debug(self: &Rc<Self>) {
        let Some(s) = self.debug_session.borrow().clone() else { return };
        s.adapter.send("disconnect", json!({"terminateDebuggee": true}));
        if let Some(p) = &s.parent {
            p.adapter.send("disconnect", json!({"terminateDebuggee": true}));
        }
        self.debug.status.set_text(&format!("{}: stopping…", s.spec.name));
        // An adapter that does not end on its own is stopped.
        let w = Rc::downgrade(self);
        let weak = Rc::downgrade(&s);
        glib::timeout_add_local_once(std::time::Duration::from_secs(3), move || {
            if let (Some(wb), Some(s)) = (w.upgrade(), weak.upgrade())
                && wb.debug_session.borrow().as_ref().is_some_and(|c| Rc::ptr_eq(c, &s))
            {
                wb.end_debug();
            }
        });
    }

    fn end_debug(&self) {
        if self.debug_session.take().is_none() {
            return;
        }
        self.debug.set_fetch(None);
        self.debug.clear();
        self.clear_debug_line();
        self.debug.status.set_text("Not debugging. Press F5 to start.");
        self.refresh_run_bar();
    }

    fn debug_evaluate(self: &Rc<Self>, expression: &str) {
        if expression.trim().is_empty() {
            return;
        }
        let Some(s) = self.debug_session.borrow().clone() else {
            self.toast("Not debugging: press F5");
            return;
        };
        self.debug.print(&format!("> {expression}\n"), "input");
        let w = Rc::downgrade(self);
        let expression = expression.to_string();
        glib::spawn_future_local(async move {
            let mut args = json!({"expression": expression, "context": "repl"});
            if let Some(f) = s.frame.get() {
                args["frameId"] = json!(f);
            }
            let r = s.adapter.request("evaluate", args).await;
            let Some(wb) = w.upgrade() else { return };
            match r {
                Ok(v) => wb.debug.print(&format!("{}\n", v["result"].as_str().unwrap_or("")), "console"),
                Err(e) => wb.debug.print(&format!("{e}\n"), "stderr"),
            }
        });
    }

    fn send_breakpoints(&self, s: &DebugSession, path: &Path) {
        let lines: Vec<Value> = self.breakpoints.borrow().get(path).into_iter().flatten().map(|l| json!({"line": l + 1})).collect();
        s.adapter.send("setBreakpoints", json!({"source": {"path": path, "name": path.file_name().map(|n| n.to_string_lossy())}, "breakpoints": lines}));
    }

    fn toggle_breakpoint(self: &Rc<Self>, path: &Path, line: u32) {
        {
            let mut bps = self.breakpoints.borrow_mut();
            let set = bps.entry(path.to_path_buf()).or_default();
            if !set.remove(&line) {
                set.insert(line);
            }
            if set.is_empty() {
                bps.remove(path);
            }
        }
        self.breakpoints_changed(path);
    }

    fn breakpoints_changed(self: &Rc<Self>, path: &Path) {
        let lines = self.breakpoints.borrow().get(path).cloned().unwrap_or_default();
        for e in self.editors.borrow().iter() {
            if e.path.borrow().as_deref() == Some(path) {
                e.breakpoints.set_lines(lines.clone());
            }
        }
        let s = self.debug_session.borrow().clone();
        if let Some(s) = s.filter(|s| s.configured.get()) {
            self.send_breakpoints(&s, path);
        }
        let (w, w2) = (Rc::downgrade(self), Rc::downgrade(self));
        self.debug.set_breakpoints(
            &self.breakpoints.borrow(),
            self.workspace.borrow().as_deref(),
            Rc::new(move |p, l| {
                if let Some(wb) = w.upgrade() {
                    wb.open_location(&p, l as i32, 0);
                }
            }),
            Rc::new(move |p, l| {
                if let Some(wb) = w2.upgrade() {
                    wb.toggle_breakpoint(&p, l);
                }
            }),
        );
    }

    // ---- run (F5) ----

    /// The open folder's runner, from the extensions.
    fn runner(&self) -> Option<(crate::extensions::RunnerSpec, PathBuf)> {
        let root = self.active_root()?;
        crate::extensions::runner_for(&self.active_extensions(), &root).map(|r| (r, root))
    }

    /// The open folder's device list, from the extensions.
    fn device_list(&self) -> Option<(crate::extensions::DeviceList, PathBuf)> {
        let root = self.active_root()?;
        crate::extensions::device_list_for(&self.active_extensions(), &root).map(|d| (d, root))
    }

    fn extension_command_titles(&self) -> Vec<String> {
        let Some(root) = self.active_root() else { return Vec::new() };
        crate::extensions::commands_for(&self.active_extensions(), &root).into_iter().map(|c| c.title).collect()
    }

    /// Runs `then` with the picked device's id, asking for one if needed.
    fn with_device(self: &Rc<Self>, then: impl FnOnce(&Rc<Self>, String) + 'static) {
        if let Some(d) = self.run_device.borrow().clone() {
            then(self, d.id);
            return;
        }
        self.select_device(Some(Box::new(move |wb| {
            if let Some(d) = wb.run_device.borrow().clone() {
                then(wb, d.id);
            }
        })));
    }

    /// An extension's palette command, run as a task.
    fn run_extension_command(self: &Rc<Self>, title: &str) {
        let Some(root) = self.active_root() else { return };
        let Some(cmd) = crate::extensions::commands_for(&self.active_extensions(), &root).into_iter().find(|c| c.title == title) else { return };
        let needs_device = cmd.device;
        let go = move |wb: &Rc<Self>, device: String| {
            let script = cmd.run.replace("{device}", &device).replace("{root}", &root.to_string_lossy());
            let w = Rc::downgrade(wb);
            let title = cmd.title.clone();
            wb.terminals.run_task(&cmd.title, &script, &root, move |ok, _| {
                if let (false, Some(wb)) = (ok, w.upgrade()) {
                    wb.toast(&format!("{title} failed: see its terminal"));
                }
            });
            wb.show_panel_page("terminal");
        };
        if needs_device {
            self.with_device(go);
        } else {
            go(self, String::new());
        }
    }

    /// Starts the Logs panel's stream `index`.
    fn start_log(self: &Rc<Self>, index: usize) {
        let (Some(spec), Some(root)) = (self.logs.spec(index), self.active_root()) else {
            self.toast("No logs for this folder");
            return;
        };
        let needs_device = spec.device;
        let go = move |wb: &Rc<Self>, device: String| {
            let argv: Vec<String> = spec.command.iter().map(|a| a.replace("{device}", &device).replace("{root}", &root.to_string_lossy())).collect();
            let on = wb.run_device.borrow().as_ref().filter(|_| spec.device).map(|d| format!(" · {}", d.name)).unwrap_or_default();
            wb.logs.start(&spec, &argv, &root, &format!("{}{on}", spec.name));
            wb.show_panel_page("logs");
        };
        if needs_device {
            self.with_device(go);
        } else {
            go(self, String::new());
        }
    }

    fn update_device_button(&self) {
        if let Some(root) = self.active_root() {
            self.logs.set_sources(crate::extensions::logs_for(&self.active_extensions(), &root));
        }
        self.refresh_run_bar();
    }

    /// The title bar's run controls follow what can run and what runs.
    fn refresh_run_bar(&self) {
        let session = self.debug_session.borrow().clone();
        let runner = self.run_session.borrow().clone().filter(|(_, alive)| alive.get()).map(|(r, _)| r);
        let device = self.device_list().map(|_| self.run_device.borrow().as_ref().map_or("No Device".to_string(), |d| d.name.clone()));
        self.run_bar.set(&crate::runbar::State {
            can_run: self.runner().is_some(),
            can_debug: self.debugger().is_some(),
            device,
            running: runner.is_some(),
            debugging: session.is_some(),
            paused: session.as_ref().is_some_and(|s| s.stopped.get()),
            can_reload: session.as_ref().is_some_and(|s| !s.spec.reload_request.is_empty()) || runner.is_some_and(|r| !r.reload.is_empty()),
        });
    }

    /// Picks a device from the runner's device list (`then` runs after).
    fn select_device(self: &Rc<Self>, then: Option<Box<dyn FnOnce(&Rc<Self>)>>) {
        let Some((list, root)) = self.device_list() else {
            self.toast("No extension has devices for this folder");
            return;
        };
        self.status.message.set_text("Finding devices…");
        let w = Rc::downgrade(self);
        let cmd = list.command.clone();
        glib::spawn_future_local(async move {
            let out = gio::spawn_blocking(move || crate::git::run_program(&cmd, &root, "")).await;
            let Some(wb) = w.upgrade() else { return };
            wb.status.message.set_text("");
            let devices = match out {
                Ok(Ok(json)) => crate::extensions::parse_devices(&json, &list),
                Ok(Err(e)) => {
                    wb.toast(&format!("Could not list devices: {e}"));
                    return;
                }
                Err(_) => return,
            };
            if devices.is_empty() {
                wb.toast("No devices found: connect a phone or start an emulator");
                return;
            }
            let items = devices.iter().map(|d| (d.name.clone(), d.detail.clone())).collect();
            let w = Rc::downgrade(&wb);
            let then = RefCell::new(then);
            palette::pick(&wb.window, "Select a device to run on", items, move |i| {
                let Some(wb) = w.upgrade() else { return };
                wb.run_device.replace(Some(devices[i].clone()));
                wb.update_device_button();
                if let Some(f) = then.borrow_mut().take() {
                    f(&wb);
                }
            });
        });
    }

    fn running(&self) -> bool {
        self.run_session.borrow().as_ref().is_some_and(|(_, alive)| alive.get())
    }

    /// F5: runs the project with its extension's runner, in the Run panel's
    /// terminal (where its own keys work too).
    fn run_app(self: &Rc<Self>) {
        let Some((runner, root)) = self.runner() else {
            self.toast("Nothing to run here: no extension has a runner for this folder; use Tasks: Run Task");
            return;
        };
        if self.running() {
            self.show_panel_page("run");
            self.toast("Already running: save to reload, Ctrl+Shift+F5 to restart");
            return;
        }
        let device = self.run_device.borrow().clone();
        if runner.devices.is_some() && device.is_none() {
            self.select_device(Some(Box::new(|wb| wb.run_app())));
            return;
        }
        let id = device.as_ref().map(|d| d.id.clone()).unwrap_or_default();
        let argv: Vec<String> = runner.command.iter().map(|a| a.replace("{device}", &id)).collect();
        self.save_all_quietly();
        self.show_panel_page("run");
        let alive = Rc::new(Cell::new(true));
        let w = Rc::downgrade(self);
        let a = alive.clone();
        let term = self.terminals.program_terminal(&argv, &root, move |status| {
            a.set(false);
            if let Some(wb) = w.upgrade() {
                wb.refresh_run_bar();
                wb.run_status.set_text(&format!("Stopped (exit status {status})"));
            }
        });
        self.run_holder.set_child(Some(&term));
        self.run_term.replace(Some(term));
        let on = device.as_ref().map(|d| format!(" on {}", d.name)).unwrap_or_default();
        let hint = if runner.reload.is_empty() { String::new() } else { " · save to reload".to_string() };
        self.run_status.set_text(&format!("{}{on}{hint}", runner.name));
        self.run_session.replace(Some((runner, alive)));
        self.refresh_run_bar();
    }

    /// Types the runner's reload (or restart) key into the program.
    fn run_reload(&self, full: bool) {
        let session = self.run_session.borrow().clone().filter(|(_, alive)| alive.get());
        let Some((runner, _)) = session else {
            self.toast("Nothing is running: press F5");
            return;
        };
        let key = if full { &runner.restart } else { &runner.reload };
        if key.is_empty() {
            self.toast(&format!("{} cannot {}", runner.name, if full { "restart" } else { "reload" }));
            return;
        }
        if let Some(t) = &*self.run_term.borrow() {
            vte4::prelude::TerminalExt::feed_child(t, key.as_bytes());
        }
    }

    fn run_stop(&self) {
        let session = self.run_session.borrow().clone().filter(|(_, alive)| alive.get());
        let Some((runner, _)) = session else {
            self.toast("Nothing is running");
            return;
        };
        // The runner's own quit key, else Ctrl+C.
        let key = if runner.stop.is_empty() { "\x03".to_string() } else { runner.stop.clone() };
        if let Some(t) = &*self.run_term.borrow() {
            vte4::prelude::TerminalExt::feed_child(t, key.as_bytes());
        }
    }

    /// The project's own formatter for this file (Prettier, Biome).
    fn project_formatter(&self, editor: &Editor) -> Option<(String, Vec<String>, PathBuf)> {
        let lang = lsp::language_id(&editor.source_language_id()?).to_string();
        let path = editor.path.borrow().clone()?;
        let root = self.project_root(&path);
        let (name, argv) =
            crate::extensions::formatter_for(&self.active_extensions(), &lang, &path, &root, |p| glib::find_program_in_path(p).is_some())?;
        Some((name, argv, root))
    }

    /// Runs the project's formatter on the text and applies the result as
    /// line edits.
    fn format_with(self: &Rc<Self>, editor: &Rc<Editor>, name: String, argv: Vec<String>, root: PathBuf, then: Option<Box<dyn FnOnce()>>) {
        let (s, e) = editor.buffer.bounds();
        let text = editor.buffer.text(&s, &e, true).to_string();
        let input = text.clone();
        let w = Rc::downgrade(self);
        let ed = Rc::downgrade(editor);
        glib::spawn_future_local(async move {
            let out = gio::spawn_blocking(move || crate::git::run_program(&argv, &root, &input)).await.unwrap_or_else(|_| Err("failed".into()));
            let (Some(wb), Some(e)) = (w.upgrade(), ed.upgrade()) else { return };
            match out {
                // Only when the text did not change meanwhile.
                Ok(formatted) => {
                    let (s, end) = e.buffer.bounds();
                    if e.buffer.text(&s, &end, true) == text && formatted != text {
                        e.buffer.begin_user_action();
                        for (a, b, t) in crate::diff::line_edits(&text, &formatted) {
                            let mut si = e.buffer.iter_at_offset(a as i32);
                            let mut ei = e.buffer.iter_at_offset(b as i32);
                            e.buffer.delete(&mut si, &mut ei);
                            e.buffer.insert(&mut si, &t);
                        }
                        e.buffer.end_user_action();
                    }
                }
                Err(err) => wb.toast(&format!("{name}: {err}")),
            }
            if let Some(f) = then {
                f();
            }
        });
    }

    /// Formats the editor with the project's formatter or its language
    /// server, then runs `then`.
    fn format(self: &Rc<Self>, editor: &Rc<Editor>, then: Option<Box<dyn FnOnce()>>) {
        if let Some((name, argv, root)) = self.project_formatter(editor) {
            self.format_with(editor, name, argv, root, then);
            return;
        }
        let Some((client, uri)) = editor.lsp_link().filter(|(c, _)| c.has_capability("documentFormattingProvider")) else {
            if then.is_none() {
                self.toast("No formatter for this file");
            }
            if let Some(f) = then {
                f();
            }
            return;
        };
        editor.flush_changes();
        let (tab, spaces) = (editor.view.tab_width(), editor.view.is_insert_spaces_instead_of_tabs());
        let e = editor.clone();
        let w = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let reply = client
                .request(
                    "textDocument/formatting",
                    json!({"textDocument": {"uri": uri}, "options": {"tabSize": tab, "insertSpaces": spaces}}),
                )
                .await;
            match reply {
                Ok(edits) => e.apply_edits(&edits, client.utf8.get()),
                Err(err) => {
                    if let Some(wb) = w.upgrade() {
                        wb.toast(&format!("Format failed: {err}"));
                    }
                }
            }
            if let Some(f) = then {
                f();
            }
        });
    }

    fn rename_symbol(self: &Rc<Self>) {
        let Some(editor) = self.active_editor() else { return };
        let Some((client, uri)) = editor.lsp_link().filter(|(c, _)| c.has_capability("renameProvider")) else {
            self.toast("Rename is not available for this file");
            return;
        };
        let iter = editor.buffer.iter_at_mark(&editor.buffer.get_insert());
        let (mut ws, mut we) = (iter, iter);
        if !ws.starts_word() {
            ws.backward_word_start();
        }
        if !we.ends_word() {
            we.forward_word_end();
        }
        let word = editor.buffer.text(&ws, &we, false).to_string();
        let pos = lsp::iter_to_pos(&iter, client.utf8.get());
        let w = Rc::downgrade(self);
        crate::explorer::prompt(&self.window, "Rename Symbol", None, &word, "Rename", move |new_name| {
            let Some(wb) = w.upgrade() else { return };
            editor.flush_changes();
            let client = client.clone();
            let uri = uri.clone();
            let pos = pos.clone();
            let w = Rc::downgrade(&wb);
            glib::spawn_future_local(async move {
                let reply = client
                    .request("textDocument/rename", json!({"textDocument": {"uri": uri}, "position": pos, "newName": new_name}))
                    .await;
                let Some(wb) = w.upgrade() else { return };
                match reply {
                    Ok(edit) => {
                        let n = wb.apply_workspace_edit(&edit, client.utf8.get());
                        wb.toast(&format!("Renamed in {n} file{}", if n == 1 { "" } else { "s" }));
                    }
                    Err(e) => wb.toast(&e),
                }
            });
        });
    }

    /// Applies a WorkspaceEdit by opening each file and editing its buffer
    /// (left unsaved, as VS Code does). Returns the number of files touched.
    fn apply_workspace_edit(self: &Rc<Self>, edit: &Value, utf8: bool) -> usize {
        let mut per_file: Vec<(String, Value)> = Vec::new();
        if let Some(changes) = edit["changes"].as_object() {
            for (uri, edits) in changes {
                per_file.push((uri.clone(), edits.clone()));
            }
        }
        if let Some(docs) = edit["documentChanges"].as_array() {
            for d in docs {
                if let Some(uri) = d["textDocument"]["uri"].as_str() {
                    per_file.push((uri.to_string(), d["edits"].clone()));
                }
            }
        }
        let current = self.tabs().selected_page();
        let mut n = 0;
        for (uri, edits) in per_file {
            let Some(path) = lsp::path_for(&uri) else { continue };
            if let Some(e) = self.open_file(&path) {
                e.apply_edits(&edits, utf8);
                n += 1;
            }
        }
        if let Some(p) = current {
            self.tabs().set_selected_page(&p);
        }
        n
    }

    fn goto_symbol(self: &Rc<Self>) {
        let Some(editor) = self.active_editor() else { return };
        let Some((client, uri)) = editor.lsp_link().filter(|(c, _)| c.has_capability("documentSymbolProvider")) else {
            self.toast("No symbols for this file");
            return;
        };
        editor.flush_changes();
        let w = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let reply = client.request("textDocument/documentSymbol", json!({"textDocument": {"uri": uri}})).await;
            let Some(wb) = w.upgrade() else { return };
            let mut symbols = Vec::new();
            if let Ok(Value::Array(list)) = reply {
                flatten_symbols(&list, "", &mut symbols);
            }
            if symbols.is_empty() {
                wb.toast("No symbols found");
                return;
            }
            let items = symbols.iter().map(|(name, kind, container, _)| (name.clone(), format!("{kind}  {container}"))).collect();
            let utf8 = client.utf8.get();
            let w = Rc::downgrade(&wb);
            palette::pick(&wb.window, "Go to symbol in editor", items, move |i| {
                let Some(e) = w.upgrade().and_then(|wb| wb.active_editor()) else { return };
                let r = symbols[i].3;
                let it = lsp::pos_to_iter(e.buffer.upcast_ref(), r[0], r[1], utf8);
                e.goto(it.line(), it.line_offset());
            });
        });
    }

    fn step_problem(&self, forward: bool) {
        let Some(e) = self.active_editor() else { return };
        let mut diags = e.diagnostics();
        if diags.is_empty() {
            self.toast("No problems in this file");
            return;
        }
        diags.sort_by_key(|d| (d.range[0], d.range[1]));
        let (line, col) = e.cursor();
        let here = (line as u32, col as u32);
        let pick = if forward {
            diags.iter().find(|d| (d.range[0], d.range[1]) > here).or(diags.first())
        } else {
            diags.iter().rev().find(|d| (d.range[0], d.range[1]) < here).or(diags.last())
        };
        if let Some(d) = pick {
            let it = lsp::pos_to_iter(e.buffer.upcast_ref(), d.range[0], d.range[1], d.utf8);
            e.goto(it.line(), it.line_offset());
            let index = diags.iter().position(|x| std::ptr::eq(x, d)).unwrap_or(0);
            crate::intel::show_problem(&e, d, index, diags.len());
        }
    }

    // ---- status ----

    fn update_status(&self) {
        let editor = self.active_editor();
        let ws_name = self
            .workspace
            .borrow()
            .as_ref()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .unwrap_or_default();
        match &editor {
            Some(e) => {
                let t = e.title();
                self.title.set_title(&if e.is_dirty() { format!("● {t}") } else { t.clone() });
                self.window.set_title(Some(&format!("{t} - Fern")));
            }
            None => {
                // Settings or a diff tab: use the tab's own title.
                let t = self.tabs().selected_page().map(|p| p.title().to_string()).filter(|t| !t.is_empty());
                match t {
                    Some(t) => {
                        self.title.set_title(&t);
                        self.window.set_title(Some(&format!("{t} - Fern")));
                    }
                    // Nothing open: the project is the title, in full size.
                    None => {
                        let t = if ws_name.is_empty() { "Fern".to_string() } else { ws_name.clone() };
                        self.title.set_title(&t);
                        self.window.set_title(Some(&if t == "Fern" { t.clone() } else { format!("{t} - Fern") }));
                        self.title.set_subtitle("");
                        self.repaint_title();
                        return self.update_status_rest(editor);
                    }
                }
            }
        }
        self.title.set_subtitle(&ws_name);
        self.repaint_title();
        self.update_status_rest(editor);
    }

    /// The title going between one and two lines left bits of the old text
    /// on screen (GTK repainted only part of it): repaint the whole bar.
    fn repaint_title(&self) {
        if let Some(bar) = self.title.ancestor(adw::HeaderBar::static_type()) {
            bar.queue_draw();
        }
    }

    fn update_status_rest(&self, editor: Option<Rc<Editor>>) {

        let visible = editor.is_some();
        for w in [
            self.status.position.upcast_ref::<gtk::Widget>(),
            self.status.indent.upcast_ref(),
            self.status.eol.upcast_ref(),
            self.status.language.upcast_ref(),
            self.status.utf8.upcast_ref(),
        ] {
            w.set_visible(visible);
        }
        if let Some(e) = editor {
            let (tab, spaces) = (e.view.tab_width(), e.view.is_insert_spaces_instead_of_tabs());
            self.status.indent.set_text(&if spaces { format!("Spaces: {tab}") } else { format!("Tab Size: {tab}") });
            self.status.eol.set_text(if e.is_crlf() { "CRLF" } else { "LF" });
            self.status.language.set_text(&e.language_name());
        }
        self.update_position();
    }

    fn update_position(&self) {
        if let Some(e) = self.active_editor() {
            let (line, col) = e.cursor();
            let sel = e.buffer.selection_bounds().map(|(s, end)| end.offset() - s.offset());
            let text = match sel {
                Some(n) if n > 0 => format!("Ln {}, Col {} ({n} selected)", line + 1, col + 1),
                _ => format!("Ln {}, Col {}", line + 1, col + 1),
            };
            self.status.position.set_label(&text);
        }
    }

    // ---- session ----

    fn save_session(&self) {
        let pages: Vec<adw::TabPage> =
            self.groups.borrow().iter().flat_map(|(v, _)| (0..v.n_pages()).map(|i| v.nth_page(i)).collect::<Vec<_>>()).collect();
        let files: Vec<Value> = pages
            .iter()
            .filter_map(|page| {
                let child = page.child();
                let editors = self.editors.borrow();
                let e = editors.iter().find(|e| e.root.upcast_ref::<gtk::Widget>() == &child)?;
                let path = e.path.borrow().clone()?;
                let (line, col) = e.cursor();
                Some(json!({"path": path, "line": line, "col": col}))
            })
            .collect();
        let active = self.tabs().selected_page().and_then(|p| pages.iter().position(|q| *q == p)).unwrap_or(0);
        let session = json!({
            "workspace": self.workspace.borrow().clone(),
            "files": files,
            "active": active,
            "sidebar": self.sidebar.is_visible(),
            "sidebar_width": self.h_paned.position(),
            "width": self.window.default_width(),
            "height": self.window.default_height(),
            "maximized": self.window.is_maximized(),
            "zoom": self.zoom.get(),
            "recent": self.recent.borrow().clone(),
        });
        let path = session_path();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, serde_json::to_string_pretty(&session).unwrap());
    }

    pub fn restore_session(self: &Rc<Self>, open_files: bool) {
        let Ok(text) = std::fs::read_to_string(session_path()) else { return };
        let Ok(s) = serde_json::from_str::<Value>(&text) else { return };
        if let (Some(w), Some(h)) = (s["width"].as_i64(), s["height"].as_i64()) {
            self.window.set_default_size(w as i32, h as i32);
        }
        if s["maximized"].as_bool() == Some(true) {
            self.window.maximize();
        }
        if let Some(p) = s["sidebar_width"].as_i64() {
            self.h_paned.set_position(p as i32);
        }
        if let Some(z) = s["zoom"].as_i64() {
            self.set_zoom(z as i32);
        }
        if let Some(r) = s["recent"].as_array() {
            self.recent.replace(r.iter().filter_map(|v| v.as_str()).map(PathBuf::from).collect());
        }
        if !open_files || !self.settings.borrow().restore_session {
            return;
        }
        if let Some(ws) = s["workspace"].as_str().map(PathBuf::from).filter(|p| p.is_dir()) {
            self.open_folder(&ws);
        }
        for f in s["files"].as_array().into_iter().flatten() {
            let Some(path) = f["path"].as_str().map(PathBuf::from).filter(|p| p.is_file()) else { continue };
            if let Some(e) = self.open_file(&path) {
                e.goto(f["line"].as_i64().unwrap_or(0) as i32, f["col"].as_i64().unwrap_or(0) as i32);
            }
        }
        if let Some(i) = s["active"].as_i64()
            && (i as i32) < self.tabs().n_pages() {
                let t = self.tabs();
                t.set_selected_page(&t.nth_page(i as i32));
            }
        if s["sidebar"].as_bool() == Some(false) {
            self.sidebar.set_visible(false);
        }
    }
}

fn list_files(root: &Path, exclude: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let exclude = exclude.to_vec();
    let walker = ignore::WalkBuilder::new(root)
        .hidden(false)
        .filter_entry(move |e| !exclude.iter().any(|x| e.file_name() == x.as_str()))
        .build();
    for entry in walker.flatten() {
        let Some(t) = entry.file_type() else { continue };
        // Folders end in `/` so quick open can tell them apart.
        let slash = if t.is_dir() { "/" } else if t.is_file() { "" } else { continue };
        if let Ok(rel) = entry.path().strip_prefix(root) && !rel.as_os_str().is_empty() {
            out.push(format!("{}{slash}", rel.to_string_lossy()));
            if out.len() >= 100_000 {
                break;
            }
        }
    }
    out.sort();
    out
}


/// DocumentSymbol trees or SymbolInformation lists into (name, kind, container, range).
fn flatten_symbols(list: &[Value], container: &str, out: &mut Vec<(String, String, String, [u32; 4])>) {
    for s in list {
        let name = s["name"].as_str().unwrap_or("").to_string();
        let kind = crate::intel::SYMBOL_KINDS.get(s["kind"].as_u64().unwrap_or(0) as usize).unwrap_or(&"").to_string();
        let range = if s.get("selectionRange").is_some() {
            lsp::parse_range(&s["selectionRange"])
        } else {
            lsp::parse_range(&s["location"]["range"])
        };
        let parent = s["containerName"].as_str().unwrap_or(container).to_string();
        out.push((name.clone(), kind, parent, range));
        if let Some(children) = s["children"].as_array() {
            flatten_symbols(children, &name, out);
        }
    }
}

/// "ctrl+shift+s" -> "<Control><Shift>s" for menu labels.
fn to_accel(keys: &str) -> String {
    let mut out = String::new();
    for part in keys.split('+') {
        match part {
            "ctrl" => out.push_str("<Control>"),
            "shift" => out.push_str("<Shift>"),
            "alt" => out.push_str("<Alt>"),
            "`" => out.push_str("grave"),
            "," => out.push_str("comma"),
            "/" => out.push_str("slash"),
            "=" => out.push_str("equal"),
            "-" => out.push_str("minus"),
            k if k.len() > 1 && k.starts_with('f') => out.push_str(&k.to_uppercase()),
            k => out.push_str(k),
        }
    }
    out
}

/// An editor group: a tab bar over its tabs.
fn make_group() -> (adw::TabView, gtk::Box) {
    let tabs = adw::TabView::new();
    tabs.set_vexpand(true);
    let tab_bar = adw::TabBar::builder().view(&tabs).autohide(false).expand_tabs(false).build();
    tab_bar.add_css_class("fern-tabbar");
    // Shows where a dragged tab will go: a side (split) or the whole group.
    let hint = gtk::Box::builder().can_target(false).visible(false).build();
    hint.add_css_class("fern-drop-zone");
    let content = gtk::Overlay::builder().child(&tabs).vexpand(true).build();
    content.add_overlay(&hint);
    let group_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
    group_box.add_css_class("fern-group");
    group_box.append(&tab_bar);
    group_box.append(&content);
    (tabs, group_box)
}

/// Where a tab dropped at `x` of a group `width` wide goes, as VS Code
/// does: the outer quarters split to that side, the middle joins the group.
#[derive(Clone, Copy, PartialEq, Debug)]
enum DropSide {
    Left,
    Middle,
    Right,
}

/// Tints the side (or the whole group) a dragged tab would go to; None hides it.
fn show_drop_hint(hint: &gtk::Widget, side: Option<DropSide>, width: i32) {
    hint.set_visible(side.is_some());
    let (align, w) = match side {
        Some(DropSide::Left) => (gtk::Align::Start, width / 2),
        Some(DropSide::Right) => (gtk::Align::End, width / 2),
        _ => (gtk::Align::Fill, -1),
    };
    hint.set_halign(align);
    hint.set_width_request(w);
}

fn drop_side(x: f64, width: f64) -> DropSide {
    if x < width / 4.0 {
        DropSide::Left
    } else if x > width * 3.0 / 4.0 {
        DropSide::Right
    } else {
        DropSide::Middle
    }
}
