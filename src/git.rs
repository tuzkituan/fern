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

/// Runs git with `input` on stdin.
pub fn run_input(root: &Path, args: &[&str], input: &str) -> Result<String, String> {
    use std::io::Write;
    let mut child = git(root)
        .args(args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut stdin = child.stdin.take().ok_or("no stdin")?;
    let data = input.as_bytes().to_vec();
    // Write from another thread: git may fill stdout before reading it all.
    let writer = std::thread::spawn(move || stdin.write_all(&data));
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let _ = writer.join();
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().lines().last().unwrap_or("git failed").to_string())
    }
}

/// Runs a program in `cwd` with `input` on stdin; its stdout, or the first
/// line of its errors.
pub fn run_program(argv: &[String], cwd: &Path, input: &str) -> Result<String, String> {
    use std::io::Write;
    let (program, args) = argv.split_first().ok_or("no command")?;
    let mut child = Command::new(program)
        .args(args)
        .current_dir(cwd)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut stdin = child.stdin.take().ok_or("no stdin")?;
    let data = input.as_bytes().to_vec();
    let writer = std::thread::spawn(move || stdin.write_all(&data));
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let _ = writer.join();
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        Err(err.lines().find(|l| !l.trim().is_empty()).unwrap_or("failed").trim().to_string())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct BlameLine {
    pub author: String,
    pub mail: String,
    /// Unix seconds.
    pub time: i64,
    pub summary: String,
    /// Not committed yet (edited or new lines).
    pub uncommitted: bool,
    /// The commit that last changed the line.
    pub hash: String,
    /// The file's path and the line's number (from 0) in that commit.
    pub path: String,
    pub orig_line: usize,
}

/// Who last changed each line of `contents` (the editor's text, which may
/// have unsaved edits): `git blame --contents -`.
pub fn blame(root: &Path, rel: &str, contents: &str) -> Result<Vec<BlameLine>, String> {
    run_input(root, &["blame", "--porcelain", "--contents", "-", "--", rel], contents).map(|o| parse_blame(&o))
}

/// Who last changed each line of `rel` as it was at commit `rev`.
pub fn blame_at(root: &Path, rev: &str, rel: &str) -> Result<Vec<BlameLine>, String> {
    run(root, &["blame", "--porcelain", rev, "--", rel]).map(|o| parse_blame(&o))
}

impl BlameLine {
    fn empty() -> BlameLine {
        BlameLine {
            author: String::new(),
            mail: String::new(),
            time: 0,
            summary: String::new(),
            uncommitted: false,
            hash: String::new(),
            path: String::new(),
            orig_line: 0,
        }
    }
}

pub fn parse_blame(out: &str) -> Vec<BlameLine> {
    let mut commits: std::collections::HashMap<String, BlameLine> = Default::default();
    let mut lines: Vec<(usize, BlameLine)> = Vec::new();
    let mut cur: Option<(String, usize)> = None;
    // Final line -> line in the blamed commit (it differs per line, not per commit).
    let mut orig: std::collections::HashMap<usize, usize> = Default::default();
    for l in out.lines() {
        if l.starts_with('\t') {
            if let Some((sha, n)) = &cur
                && let Some(c) = commits.get(sha) {
                    let mut b = c.clone();
                    b.orig_line = orig.get(n).copied().unwrap_or(*n);
                    lines.push((*n, b));
                }
            continue;
        }
        let mut parts = l.split(' ');
        let first = parts.next().unwrap_or("");
        if first.len() == 40 && first.chars().all(|c| c.is_ascii_hexdigit()) {
            let orig_line: usize = parts.next().and_then(|n| n.parse().ok()).unwrap_or(1);
            let final_line: usize = parts.next().and_then(|n| n.parse().ok()).unwrap_or(1);
            let uncommitted = first.chars().all(|c| c == '0');
            commits.entry(first.to_string()).or_insert_with(|| BlameLine { hash: first.to_string(), uncommitted, ..BlameLine::empty() });
            orig.insert(final_line.saturating_sub(1), orig_line.saturating_sub(1));
            cur = Some((first.to_string(), final_line.saturating_sub(1)));
            continue;
        }
        let Some((sha, _)) = &cur else { continue };
        let Some(c) = commits.get_mut(sha) else { continue };
        let rest = l.split_once(' ').map(|x| x.1).unwrap_or("");
        match first {
            "author" => c.author = rest.to_string(),
            "author-mail" => c.mail = rest.trim_matches(|ch| ch == '<' || ch == '>').to_string(),
            "author-time" => c.time = rest.parse().unwrap_or(0),
            "summary" => c.summary = rest.to_string(),
            "filename" => c.path = rest.to_string(),
            _ => {}
        }
    }
    let n = lines.iter().map(|(i, _)| i + 1).max().unwrap_or(0);
    let mut out = vec![None; n];
    for (i, b) in lines {
        out[i] = Some(b);
    }
    out.into_iter()
        .map(|b| b.unwrap_or(BlameLine { uncommitted: true, ..BlameLine::empty() }))
        .collect()
}

/// "now", "5 minutes ago", "3 days ago", "2 years ago".
pub fn relative_time(seconds_ago: i64) -> String {
    let s = seconds_ago.max(0);
    let (n, unit) = match s {
        0..=59 => return "now".into(),
        60..=3599 => (s / 60, "minute"),
        3600..=86_399 => (s / 3600, "hour"),
        86_400..=604_799 => (s / 86_400, "day"),
        604_800..=2_629_799 => (s / 604_800, "week"),
        2_629_800..=31_557_599 => (s / 2_629_800, "month"),
        _ => (s / 31_557_600, "year"),
    };
    format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
}

/// Puts `text` into the index as the staged content of `rel`.
pub fn stage_blob(root: &Path, rel: &str, text: &str) -> Result<(), String> {
    let hash = run_input(root, &["hash-object", "-w", "--stdin"], text)?;
    let mode = run(root, &["ls-files", "-s", "--", rel])
        .ok()
        .and_then(|o| o.split_whitespace().next().map(String::from))
        .unwrap_or_else(|| "100644".into());
    run(root, &["update-index", "--cacheinfo", &format!("{mode},{},{rel}", hash.trim())]).map(|_| ())
}

/// `git stash list`: (ref, description).
pub fn stash_list(root: &Path) -> Vec<(String, String)> {
    run(root, &["stash", "list", "--format=%gd%x1f%s"])
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split_once('\x1f').map(|(a, b)| (a.to_string(), b.to_string())))
        .collect()
}

/// Recent commits: (hash, author, relative date, subject).
pub fn log(root: &Path, n: usize) -> Vec<(String, String, String, String)> {
    run(root, &["log", &format!("-{n}"), "--format=%H%x1f%an%x1f%ar%x1f%s"])
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let mut p = l.split('\x1f');
            Some((p.next()?.into(), p.next()?.into(), p.next()?.into(), p.next()?.into()))
        })
        .collect()
}

/// One commit in a file's history.
#[derive(Clone, Debug, PartialEq)]
pub struct FileCommit {
    pub hash: String,
    pub author: String,
    pub date: String,
    /// Unix seconds.
    pub time: i64,
    pub subject: String,
    /// A, M, D or R.
    pub status: char,
    /// The file's path before and after the commit (they differ on a rename).
    pub old: String,
    pub new: String,
}

/// The commits that touched `rel`, newest first, following renames.
pub fn file_log(root: &Path, rel: &str) -> Vec<FileCommit> {
    let out = run(root, &["log", "--follow", "-200", "--name-status", "--format=%x1e%H%x1f%an%x1f%ar%x1f%at%x1f%s", "--", rel]);
    parse_file_log(&out.unwrap_or_default())
}

pub fn parse_file_log(out: &str) -> Vec<FileCommit> {
    out.split('\x1e')
        .filter_map(|rec| {
            let mut lines = rec.lines();
            let mut head = lines.next()?.split('\x1f');
            let (hash, author, date, time, subject) = (head.next()?, head.next()?, head.next()?, head.next()?, head.next()?);
            let change = lines.find(|l| !l.trim().is_empty())?;
            let mut f = change.split('\t');
            let status = f.next()?.chars().next()?;
            let old = f.next()?.to_string();
            let new = f.next().map_or_else(|| old.clone(), str::to_string);
            let time = time.parse().unwrap_or(0);
            Some(FileCommit { hash: hash.into(), author: author.into(), date: date.into(), time, subject: subject.into(), status, old, new })
        })
        .collect()
}

/// A link to `rel` at commit `rev` on the remote's website, with lines
/// `lines` (1-based, first and last) marked; None for hosts it does not know.
/// SSH host aliases like `github.com-work` count as their host.
pub fn web_link(remote: &str, rev: &str, rel: &str, lines: (u32, u32)) -> Option<String> {
    let remote = remote.trim().trim_end_matches('/').trim_end_matches(".git");
    // https://host/owner/repo, ssh://git@host[:port]/owner/repo, git@host:owner/repo
    let (host, path) = if let Some(rest) = remote.split_once("://").map(|(_, r)| r) {
        let rest = rest.rsplit_once('@').map_or(rest, |(_, r)| r);
        let (host, path) = rest.split_once('/')?;
        (host.split(':').next()?, path)
    } else {
        let rest = remote.rsplit_once('@').map_or(remote, |(_, r)| r);
        rest.split_once(':')?
    };
    let (a, b) = lines;
    let known = |name: &str| host == name || host.starts_with(&format!("{name}-"));
    if known("github.com") {
        let anchor = if a == b { format!("L{a}") } else { format!("L{a}-L{b}") };
        Some(format!("https://github.com/{path}/blob/{rev}/{rel}#{anchor}"))
    } else if known("gitlab.com") {
        let anchor = if a == b { format!("L{a}") } else { format!("L{a}-{b}") };
        Some(format!("https://gitlab.com/{path}/-/blob/{rev}/{rel}#{anchor}"))
    } else if known("bitbucket.org") {
        let anchor = if a == b { format!("lines-{a}") } else { format!("lines-{a}:{b}") };
        Some(format!("https://bitbucket.org/{path}/src/{rev}/{rel}#{anchor}"))
    } else {
        None
    }
}

/// The commits that changed line `line` (from 1) of `rel`, newest first:
/// (hash, author, relative date, subject).
pub fn line_log(root: &Path, rel: &str, line: usize) -> Vec<(String, String, String, String)> {
    let range = format!("-L{line},{line}:{rel}");
    run(root, &["log", "-s", "-100", &range, "--format=%x1e%H%x1f%an%x1f%ar%x1f%s"])
        .unwrap_or_default()
        .split('\x1e')
        .filter_map(|rec| {
            let mut p = rec.lines().next()?.split('\x1f');
            Some((p.next()?.into(), p.next()?.into(), p.next()?.into(), p.next()?.into()))
        })
        .collect()
}

/// Branches (local and remote) and tags, for comparing against.
pub fn refs(root: &Path) -> Vec<String> {
    run(root, &["for-each-ref", "--format=%(refname:short)", "refs/heads", "refs/remotes", "refs/tags"])
        .unwrap_or_default()
        .lines()
        .filter(|r| !r.ends_with("/HEAD"))
        .map(String::from)
        .collect()
}

/// A commit message naming the changed files by what happened to them,
/// as "Update a.rs and b.rs, add c.rs".
pub fn describe(changes: &[Change]) -> String {
    let mut groups: Vec<(&str, Vec<&str>)> = Vec::new();
    for c in changes {
        let verb = match c.status {
            'A' | 'C' | 'U' => "add",
            'D' => "delete",
            'R' => "rename",
            _ => "update",
        };
        let name = Path::new(&c.path).file_name().and_then(|n| n.to_str()).unwrap_or(&c.path);
        match groups.iter_mut().find(|(v, _)| *v == verb) {
            Some((_, names)) => names.push(name),
            None => groups.push((verb, vec![name])),
        }
    }
    let msg = groups
        .iter()
        .map(|(verb, names)| match names.as_slice() {
            [a] => format!("{verb} {a}"),
            [a, b] => format!("{verb} {a} and {b}"),
            n => format!("{verb} {} files", n.len()),
        })
        .collect::<Vec<_>>()
        .join(", ");
    let mut chars = msg.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

/// A file a commit changed, as a row under that commit in COMMITS.
fn commit_file_row(status: char, path: &str) -> gtk::ListBoxRow {
    let p = Path::new(path);
    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let dir = p.parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
    let hbox = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    hbox.set_margin_start(18);
    hbox.append(&gtk::Image::from_gicon(&crate::explorer::icon_for(p)));
    let esc = |t: &str| glib::markup_escape_text(t).to_string();
    let shown = if status == 'D' { format!("<s>{}</s>", esc(&name)) } else { esc(&name) };
    let text = gtk::Label::builder()
        .label(format!("{shown}  <span size=\"smaller\" alpha=\"55%\">{}</span>", esc(&dir)))
        .use_markup(true)
        .xalign(0.0)
        .hexpand(true)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build();
    hbox.append(&text);
    let letter = gtk::Label::new(Some(&status.to_string()));
    letter.add_css_class("dim-label");
    hbox.append(&letter);
    hbox.set_tooltip_text(Some(path));
    gtk::ListBoxRow::builder().child(&hbox).build()
}

/// Files a commit changed: (status letter, path).
pub fn commit_files(root: &Path, hash: &str) -> Vec<(char, String)> {
    run(root, &["show", "--name-status", "--format=", "--no-renames", hash])
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let (st, path) = l.split_once('\t')?;
            Some((st.chars().next()?, path.to_string()))
        })
        .collect()
}

/// The repositories in a folder that is not one: its folders, and theirs,
/// that hold a `.git`.
pub fn repos_in(dir: &Path) -> Vec<PathBuf> {
    let subdirs = |d: &Path| -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = std::fs::read_dir(d)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()) && !e.file_name().to_string_lossy().starts_with('.'))
            .map(|e| e.path())
            .collect();
        v.sort();
        v
    };
    let mut out = Vec::new();
    for d in subdirs(dir) {
        if d.join(".git").exists() {
            out.push(d);
        } else if d.file_name().is_none_or(|n| n != "node_modules") {
            out.extend(subdirs(&d).into_iter().filter(|s| s.join(".git").exists()));
        }
    }
    out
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
    /// Git changed files on disk (pull, stash): reload what is open.
    pub worktree: Box<dyn Fn()>,
    /// A file under a commit in COMMITS was chosen: (root, hash, status, path).
    pub open_commit_file: Box<dyn Fn(&Path, &str, char, &str)>,
}

/// A row of COMMITS: a commit, or one of the files it changed shown under it.
enum CommitRow {
    Commit { hash: String, open: bool },
    File { hash: String, status: char, path: String },
}

pub struct ScmPanel {
    pub widget: gtk::Box,
    stack: gtk::Stack,
    message: gtk::TextView,
    commit: gtk::Button,
    list: gtk::ListBox,
    title: gtk::Label,
    workspace: RefCell<Option<PathBuf>>,
    /// The repositories of a folder of them, to switch between.
    repos: RefCell<Vec<PathBuf>>,
    repo_picker: gtk::DropDown,
    /// Set while the picker is changed from code.
    picking: Cell<bool>,
    pub status: RefCell<Option<Status>>,
    rows: RefCell<Vec<Option<(String, bool, char)>>>,
    busy: Cell<bool>,
    progress: gtk::ProgressBar,
    pulse: RefCell<Option<glib::SourceId>>,
    more: RefCell<Option<gtk::MenuButton>>,
    timer: RefCell<Option<glib::SourceId>>,
    pub callbacks: RefCell<Option<Callbacks>>,
    me: RefCell<std::rc::Weak<ScmPanel>>,
    commits: gtk::ListBox,
    commits_box: gtk::Box,
    commit_rows: RefCell<Vec<CommitRow>>,
    /// Collapsed sections: true for Staged Changes, false for Changes.
    collapsed: RefCell<Vec<bool>>,
}

impl ScmPanel {
    pub fn new() -> Rc<ScmPanel> {
        let title = gtk::Label::builder().label("Source Control").xalign(0.0).hexpand(true).ellipsize(gtk::pango::EllipsizeMode::End).build();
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
            .right_margin(36)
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
        let generate = gtk::Button::builder()
            .icon_name("document-edit-symbolic")
            .tooltip_text("Generate Commit Message")
            .halign(gtk::Align::End)
            .valign(gtk::Align::Start)
            .margin_top(4)
            .margin_end(4)
            .build();
        generate.add_css_class("flat");
        overlay.add_overlay(&generate);
        let frame = gtk::Frame::builder().child(&overlay).height_request(64).build();

        let commit = gtk::Button::builder().build();
        let commit_content = adw::ButtonContent::builder().icon_name("object-select-symbolic").label("Commit").build();
        commit.set_child(Some(&commit_content));
        commit.add_css_class("suggested-action");

        let compose = gtk::Box::new(gtk::Orientation::Vertical, 6);
        compose.set_margin_start(14);
        compose.set_margin_end(14);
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
        // COMMITS: the recent history, as VS Code's Source Control Graph.
        let commits = gtk::ListBox::new();
        commits.add_css_class("navigation-sidebar");
        let commits_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
        commits_box.append(
            &gtk::ScrolledWindow::builder()
                .child(&commits)
                .hscrollbar_policy(gtk::PolicyType::Never)
                .vexpand(true)
                .build(),
        );
        let commits_section = crate::outline::section("Commits", true, commits_box.upcast_ref());
        repo.append(&crate::outline::split_sections(&[scrolled.upcast(), commits_section.upcast()]));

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
        // Only the page on show sets the width.
        stack.set_hhomogeneous(false);
        stack.add_named(&none, Some("none"));
        stack.add_named(&empty, Some("empty"));
        stack.add_named(&repo, Some("repo"));

        let widget = gtk::Box::new(gtk::Orientation::Vertical, 4);
        widget.append(&header);
        // A folder of repositories: which one the view shows.
        let repo_picker = gtk::DropDown::builder()
            .model(&gtk::StringList::new(&[]))
            .enable_search(true)
            .tooltip_text("Repository")
            .margin_start(14)
            .margin_end(6)
            .visible(false)
            .build();
        repo_picker.set_expression(Some(gtk::PropertyExpression::new(gtk::StringObject::static_type(), None::<gtk::Expression>, "string")));
        widget.append(&repo_picker);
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
            repos: RefCell::default(),
            repo_picker: repo_picker.clone(),
            picking: Cell::new(false),
            status: RefCell::default(),
            rows: RefCell::default(),
            busy: Cell::new(false),
            progress: progress.clone(),
            pulse: RefCell::default(),
            more: RefCell::default(),
            timer: RefCell::default(),
            callbacks: RefCell::default(),
            me: RefCell::default(),
            commits: commits.clone(),
            commits_box: commits_box.clone(),
            commit_rows: RefCell::default(),
            collapsed: RefCell::default(),
        });
        panel.me.replace(Rc::downgrade(&panel));
        let w = Rc::downgrade(&panel);
        repo_picker.connect_selected_notify(move |d| {
            let Some(p) = w.upgrade() else { return };
            let repo = p.repos.borrow().get(d.selected() as usize).cloned();
            if let (false, Some(repo)) = (p.picking.get(), repo) {
                p.set_workspace(&repo);
            }
        });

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
        for (label, action) in [("Sync", "sync"), ("Pull", "pull"), ("Push", "push"), ("Fetch", "fetch")] {
            sync.append(Some(label), Some(&format!("scm.{action}")));
        }
        menu.append_section(None, &sync);
        let commit_menu = gio::Menu::new();
        for (label, action) in [("Commit (Amend)", "commit-amend"), ("Commit & Push", "commit-push"), ("Undo Last Commit", "undo-commit")] {
            commit_menu.append(Some(label), Some(&format!("scm.{action}")));
        }
        menu.append_section(None, &commit_menu);
        let changes = gio::Menu::new();
        for (label, action) in [("Stage All Changes", "stage-all"), ("Unstage All Changes", "unstage-all"), ("Discard All Changes", "discard-all")] {
            changes.append(Some(label), Some(&format!("scm.{action}")));
        }
        menu.append_section(None, &changes);
        let stash = gio::Menu::new();
        for (label, action) in [
            ("Stash", "stash"),
            ("Stash (Include Untracked)", "stash-untracked"),
            ("Pop Latest Stash", "stash-pop"),
            ("Apply Stash…", "stash-apply"),
        ] {
            stash.append(Some(label), Some(&format!("scm.{action}")));
        }
        menu.append_section(None, &stash);
        let more = gtk::MenuButton::builder().icon_name("view-more-symbolic").menu_model(&menu).tooltip_text("More Actions").build();
        more.add_css_class("flat");
        header.append(&more);
        panel.more.replace(Some(more.clone()));

        let group = gio::SimpleActionGroup::new();
        for name in [
            "sync", "pull", "push", "fetch", "stage-all", "unstage-all", "discard-all", "stash", "stash-untracked", "stash-pop",
            "stash-apply", "commit-amend", "commit-push", "undo-commit",
        ] {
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
        commits_box.connect_visible_notify(move |b| {
            if b.is_visible()
                && let Some(p) = w.upgrade() {
                    p.load_commits();
                }
        });
        // Right-click a commit: its actions.
        let menu_click = gtk::GestureClick::builder().button(3).build();
        let w = Rc::downgrade(&panel);
        menu_click.connect_pressed(move |g, _, x, y| {
            let Some(p) = w.upgrade() else { return };
            let Some(row) = p.commits.row_at_y(y as i32) else { return };
            let hash = match p.commit_rows.borrow().get(row.index() as usize) {
                Some(CommitRow::Commit { hash, .. }) => hash.clone(),
                _ => return,
            };
            g.set_state(gtk::EventSequenceState::Claimed);
            p.commit_menu(x, y, &hash);
        });
        commits.add_controller(menu_click);
        let group = gio::SimpleActionGroup::new();
        for name in ["copy-hash", "copy-message", "checkout", "branch-here", "cherry-pick", "revert", "reset"] {
            let a = gio::SimpleAction::new(name, Some(glib::VariantTy::STRING));
            let w = Rc::downgrade(&panel);
            a.connect_activate(move |_, v| {
                if let (Some(p), Some(hash)) = (w.upgrade(), v.and_then(|v| v.get::<String>())) {
                    p.commit_action(name, hash);
                }
            });
            group.add_action(&a);
        }
        commits.insert_action_group("commit", Some(&group));

        let w = Rc::downgrade(&panel);
        commits.connect_row_activated(move |_, row| {
            let Some(p) = w.upgrade() else { return };
            let i = row.index() as usize;
            let file = match p.commit_rows.borrow().get(i) {
                Some(CommitRow::File { hash, status, path }) => Some((hash.clone(), *status, path.clone())),
                _ => None,
            };
            match file {
                Some((hash, status, path)) => {
                    let (Some(root), Some(cb)) = (p.root(), &*p.callbacks.borrow()) else { return };
                    (cb.open_commit_file)(&root, &hash, status, &path);
                }
                None => p.toggle_commit(i),
            }
        });

        let w = Rc::downgrade(&panel);
        generate.connect_clicked(move |_| {
            let Some(p) = w.upgrade() else { return };
            let Some(st) = p.status.borrow().clone() else { return };
            // What Commit would take: the staged files, or all of them when none are.
            let changes = if st.staged.is_empty() { &st.unstaged } else { &st.staged };
            if changes.is_empty() {
                toast(&p.widget, "Nothing to commit");
                return;
            }
            p.message.buffer().set_text(&describe(changes));
        });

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
        if let Some(i) = self.repos.borrow().iter().position(|r| r == path) {
            self.picking.set(true);
            self.repo_picker.set_selected(i as u32);
            self.picking.set(false);
        }
        self.refresh();
    }

    pub fn repos(&self) -> Vec<PathBuf> {
        self.repos.borrow().clone()
    }

    /// The folder the view shows the repository of.
    pub fn workspace(&self) -> Option<PathBuf> {
        self.workspace.borrow().clone()
    }

    /// A folder's repositories, named relative to `base`; the picker shows
    /// when there are several.
    pub fn set_repos(&self, base: &Path, repos: Vec<PathBuf>) {
        let names: Vec<String> = repos.iter().map(|r| r.strip_prefix(base).unwrap_or(r).to_string_lossy().into_owned()).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        self.picking.set(true);
        self.repo_picker.set_model(Some(&gtk::StringList::new(&names)));
        self.picking.set(false);
        self.repo_picker.set_visible(repos.len() > 1);
        self.repos.replace(repos);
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
                    p.load_commits();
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

    fn commit_menu(&self, x: f64, y: f64, hash: &str) {
        let menu = gio::Menu::new();
        let section = |items: &[(&str, &str)]| {
            let s = gio::Menu::new();
            for (label, action) in items {
                let i = gio::MenuItem::new(Some(label), None);
                i.set_action_and_target_value(Some(&format!("commit.{action}")), Some(&hash.to_variant()));
                s.append_item(&i);
            }
            menu.append_section(None, &s);
        };
        section(&[("Copy Commit Hash", "copy-hash"), ("Copy Commit Message", "copy-message")]);
        section(&[("Checkout (Detached)", "checkout"), ("Create Branch Here…", "branch-here")]);
        section(&[("Cherry-pick", "cherry-pick"), ("Revert", "revert"), ("Reset Current Branch to Here…", "reset")]);
        let pop = gtk::PopoverMenu::from_model(Some(&menu));
        pop.set_parent(&self.commits);
        pop.set_has_arrow(false);
        pop.set_pointing_to(Some(&gtk::gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        pop.connect_closed(|p| {
            let p = p.clone();
            glib::idle_add_local_once(move || p.unparent());
        });
        pop.popup();
    }

    fn commit_action(&self, name: &str, hash: String) {
        let Some(root) = self.root() else { return };
        let short = hash[..7.min(hash.len())].to_string();
        let args: Vec<String> = match name {
            "copy-hash" => {
                self.widget.clipboard().set_text(&hash);
                return toast(&self.widget, &format!("Copied {short}"));
            }
            "copy-message" => {
                let msg = run(&root, &["log", "-1", "--format=%B", &hash]).unwrap_or_default();
                self.widget.clipboard().set_text(msg.trim_end());
                return toast(&self.widget, "Copied the commit message");
            }
            "checkout" => vec!["checkout".into(), "-q".into(), hash],
            "cherry-pick" => vec!["cherry-pick".into(), hash],
            "revert" => vec!["revert".into(), "--no-edit".into(), hash],
            "branch-here" => {
                let w = self.weak();
                crate::explorer::prompt(&self.widget, "Create Branch", Some(&format!("At {short}")), "", "Create", move |name| {
                    let name = name.trim().replace(' ', "-");
                    if let (Some(p), false) = (w.upgrade(), name.is_empty()) {
                        p.spawn(root.clone(), vec!["checkout".into(), "-q".into(), "-b".into(), name, hash.clone()], Some("Branch created"));
                    }
                });
                return;
            }
            "reset" => {
                let dialog = adw::AlertDialog::new(
                    Some(&format!("Reset the current branch to {short}?")),
                    Some("Commits after it leave the branch. Keep Changes leaves their changes in your files; Discard Changes throws them away."),
                );
                dialog.add_responses(&[("cancel", "Cancel"), ("hard", "Discard Changes"), ("mixed", "Keep Changes")]);
                dialog.set_response_appearance("hard", adw::ResponseAppearance::Destructive);
                dialog.set_default_response(Some("mixed"));
                dialog.set_close_response("cancel");
                let w = self.weak();
                dialog.connect_response(None, move |_, resp| {
                    if let (Some(p), "hard" | "mixed") = (w.upgrade(), resp) {
                        p.spawn(root.clone(), vec!["reset".into(), format!("--{resp}"), "-q".into(), hash.clone()], Some("Branch reset"));
                    }
                });
                dialog.present(Some(&self.widget));
                return;
            }
            _ => return,
        };
        let done = match name {
            "checkout" => "Checked out",
            "cherry-pick" => "Cherry-picked",
            _ => "Reverted",
        };
        self.spawn(root, args, Some(done));
    }

    /// Fills COMMITS, only while it is open.
    fn load_commits(&self) {
        if !self.commits_box.is_visible() {
            return;
        }
        let Some(root) = self.root() else { return };
        let w = self.weak();
        glib::spawn_future_local(async move {
            let list = gio::spawn_blocking(move || log(&root, 100)).await.unwrap_or_default();
            let Some(p) = w.upgrade() else { return };
            // Commits open before the reload stay open.
            let open: Vec<String> = p
                .commit_rows
                .borrow()
                .iter()
                .filter_map(|r| match r {
                    CommitRow::Commit { hash, open: true } => Some(hash.clone()),
                    _ => None,
                })
                .collect();
            p.commits.remove_all();
            let mut ids = Vec::new();
            for (hash, author, when, subject) in list {
                let row = gtk::Box::new(gtk::Orientation::Vertical, 2);
                row.set_margin_top(4);
                row.set_margin_bottom(4);
                let s = gtk::Label::builder().label(&subject).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).build();
                row.append(&s);
                let m = gtk::Label::builder()
                    .label(format!("{author} · {when} · {}", &hash[..7.min(hash.len())]))
                    .xalign(0.0)
                    .ellipsize(gtk::pango::EllipsizeMode::End)
                    .build();
                m.add_css_class("dim-label");
                m.add_css_class("caption");
                row.append(&m);
                row.set_tooltip_text(Some(&subject));
                p.commits.append(&row);
                ids.push(CommitRow::Commit { hash, open: false });
            }
            p.commit_rows.replace(ids);
            for hash in open {
                let i = p.commit_rows.borrow().iter().position(|r| matches!(r, CommitRow::Commit { hash: h, .. } if *h == hash));
                if let Some(i) = i {
                    p.toggle_commit(i);
                }
            }
        });
    }

    /// Shows or hides the files changed by the commit at row `i`, under it.
    fn toggle_commit(&self, i: usize) {
        let Some(root) = self.root() else { return };
        let mut rows = self.commit_rows.borrow_mut();
        let Some(CommitRow::Commit { hash, open }) = rows.get_mut(i) else { return };
        let hash = hash.clone();
        if *open {
            *open = false;
            while let Some(CommitRow::File { .. }) = rows.get(i + 1) {
                rows.remove(i + 1);
                if let Some(r) = self.commits.row_at_index(i as i32 + 1) {
                    self.commits.remove(&r);
                }
            }
            return;
        }
        *open = true;
        for (n, (status, path)) in commit_files(&root, &hash).into_iter().enumerate() {
            let at = i + 1 + n;
            self.commits.insert(&commit_file_row(status, &path), at as i32);
            rows.insert(at, CommitRow::File { hash: hash.clone(), status, path });
        }
    }

    /// Puts `bar` (branch and sync) right under the view's header.
    pub fn set_branch_bar(&self, bar: &impl IsA<gtk::Widget>) {
        self.widget.insert_child_after(bar, self.widget.first_child().as_ref());
    }

    pub fn run_action(&self, name: &str) {
        self.action(name);
    }

    fn weak(&self) -> std::rc::Weak<ScmPanel> {
        self.me.borrow().clone()
    }

    fn render(&self, list: &gtk::ListBox, st: &Status) {
        list.remove_all();
        let mut rows = Vec::new();
        let branch = if st.branch.is_empty() { "HEAD".to_string() } else { st.branch.clone() };
        self.commit.set_tooltip_text(Some(&format!("Commit to “{branch}”")));
        self.title.set_label("Source Control");
        for (staged, changes, title) in [(true, &st.staged, "Staged Changes"), (false, &st.unstaged, "Changes")] {
            // Changes always shows, even with nothing in it; Staged Changes only when used.
            if staged && changes.is_empty() {
                continue;
            }
            list.append(&self.section(title, changes.len(), staged));
            rows.push(None);
            if self.collapsed.borrow().contains(&staged) {
                continue;
            }
            for c in changes {
                list.append(&self.change_row(c, staged));
                rows.push(Some((c.path.clone(), staged, c.status)));
            }
        }
        self.rows.replace(rows);
    }

    fn section(&self, title: &str, count: usize, staged: bool) -> gtk::ListBoxRow {
        let hbox = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        let collapsed = self.collapsed.borrow().contains(&staged);
        let chevron = gtk::Image::from_icon_name(if collapsed { "pan-end-symbolic" } else { "pan-down-symbolic" });
        hbox.append(&chevron);
        // A click on the header (not its buttons) folds the section.
        let click = gtk::GestureClick::new();
        let w = self.weak();
        click.connect_released(move |_, _, _, _| {
            let Some(p) = w.upgrade() else { return };
            {
                let mut c = p.collapsed.borrow_mut();
                match c.iter().position(|s| *s == staged) {
                    Some(i) => {
                        c.remove(i);
                    }
                    None => c.push(staged),
                }
            }
            let st = p.status.borrow().clone();
            if let Some(st) = st {
                p.render(&p.list, &st);
            }
        });
        hbox.add_controller(click);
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
        // One line, name first: the folder after it is what gets cut.
        let esc = |t: &str| glib::markup_escape_text(t).to_string();
        let shown = if c.status == 'D' { format!("<s>{}</s>", esc(&name)) } else { esc(&name) };
        let text = gtk::Label::builder()
            .label(format!("{shown}  <span size=\"smaller\" alpha=\"55%\">{}</span>", esc(&dir)))
            .use_markup(true)
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        hbox.append(&text);
        // Row actions show on hover, over the end of the line, as in VS Code.
        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        actions.set_visible(false);
        actions.add_css_class("fern-row-actions");
        actions.set_halign(gtk::Align::End);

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
            actions.append(&b);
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
        // The buttons float over the end of the line (before the letter):
        // showing them must not lay the row out again mid-click.
        let overlay = gtk::Overlay::builder().child(&hbox).build();
        actions.set_margin_end(letter.preferred_size().1.width() + 6);
        overlay.add_overlay(&actions);
        let row = gtk::ListBoxRow::builder().child(&overlay).tooltip_text(&c.path).build();
        let hover = gtk::EventControllerMotion::new();
        let a = actions.clone();
        hover.connect_enter(move |_, _, _| a.set_visible(true));
        let a = actions.clone();
        hover.connect_leave(move |_| a.set_visible(false));
        row.add_controller(hover);
        row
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
            // Pull, then push; spawn() knows this marker.
            "sync" => vec!["sync"],
            "stash" => vec!["stash", "push"],
            "stash-untracked" => vec!["stash", "push", "--include-untracked"],
            "stash-pop" => vec!["stash", "pop"],
            "stash-apply" => {
                let stashes = stash_list(&root);
                if stashes.is_empty() {
                    toast(&self.widget, "There are no stashes");
                    return;
                }
                let Some(win) = self.widget.root().and_downcast::<adw::ApplicationWindow>() else { return };
                let items = stashes.iter().map(|(r, d)| (d.clone(), r.clone())).collect();
                let w = self.weak();
                crate::palette::pick(&win, "Pick a stash to apply", items, move |i| {
                    if let Some(p) = w.upgrade() {
                        p.spawn(root.clone(), vec!["stash".into(), "apply".into(), stashes[i].0.clone()], Some("Stash applied"));
                    }
                });
                return;
            }
            "commit-amend" => return self.commit_with(true, false),
            "commit-push" => return self.commit_with(false, true),
            "undo-commit" => {
                // The message comes back for editing, as in VS Code.
                let msg = run(&root, &["log", "-1", "--format=%B"]).unwrap_or_default();
                let w = self.weak();
                glib::spawn_future_local(async move {
                    let r = gio::spawn_blocking(move || run(&root, &["reset", "--soft", "HEAD~1"])).await.unwrap_or_else(|_| Err("git failed".into()));
                    let Some(p) = w.upgrade() else { return };
                    match r {
                        Ok(_) => {
                            p.message.buffer().set_text(msg.trim_end());
                            toast(&p.widget, "Last commit undone; its changes are staged");
                        }
                        Err(e) => toast(&p.widget, &e),
                    }
                    p.refresh();
                });
                return;
            }
            "stage-all" => vec!["add", "-A"],
            "unstage-all" => vec!["reset", "-q"],
            "discard-all" => {
                let dialog = adw::AlertDialog::new(
                    Some("Discard all changes?"),
                    Some("Unstaged changes to tracked files are lost. Staged changes and untracked files are kept."),
                );
                dialog.add_responses(&[("cancel", "Cancel"), ("discard", "Discard All")]);
                dialog.set_response_appearance("discard", adw::ResponseAppearance::Destructive);
                dialog.set_close_response("cancel");
                let w = self.weak();
                dialog.connect_response(None, move |_, resp| {
                    if let (Some(p), "discard") = (w.upgrade(), resp) {
                        p.spawn(root.clone(), vec!["restore".into(), "--".into(), ".".into()], None);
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
            "sync" => Some("Synced"),
            "stash" | "stash-untracked" => Some("Changes stashed"),
            "stash-pop" => Some("Stash popped"),
            _ => None,
        };
        self.spawn(root, args.into_iter().map(String::from).collect(), done);
    }

    fn commit(&self) {
        self.commit_with(false, false);
    }

    /// `amend`: fold into the last commit (an empty message keeps its own,
    /// and nothing staged just rewords it). `push`: push once committed.
    fn commit_with(&self, amend: bool, push: bool) {
        let Some(st) = self.status.borrow().clone() else { return };
        let buffer = self.message.buffer();
        let msg = buffer.text(&buffer.start_iter(), &buffer.end_iter(), false).trim().to_string();
        if msg.is_empty() && !amend {
            toast(&self.widget, "Enter a commit message");
            self.message.grab_focus();
            return;
        }
        if st.staged.is_empty() && st.unstaged.is_empty() && !amend {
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
                    let mut args = vec!["commit", "-q"];
                    if amend {
                        args.push("--amend");
                    }
                    if msg.is_empty() {
                        args.push("--no-edit");
                    } else {
                        args.extend(["-m", &msg]);
                    }
                    run(&root, &args)
                })
                .await
                .unwrap_or_else(|_| Err("git failed".into()));
                let Some(p) = w.upgrade() else { return };
                p.set_busy(None);
                match r {
                    Ok(_) => {
                        buffer.set_text("");
                        if push {
                            p.action("push");
                            return;
                        }
                        toast(&p.widget, if amend { "Amended" } else { "Committed" });
                    }
                    Err(e) => toast(&p.widget, &e),
                }
                p.refresh();
            });
        };
        if !amend && self.status.borrow().as_ref().is_some_and(|s| s.staged.is_empty()) {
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
            Some("sync") => "Syncing…",
            Some("stash") => "Stashing…",
            Some("commit") => "Committing…",
            Some("init") => "Initializing…",
            Some("restore") | Some("reset") => "Discarding…",
            _ => "Running git…",
        };
        self.set_busy(Some(label));
        let op = args.first().cloned().unwrap_or_default();
        let has_upstream = self.status.borrow().as_ref().is_some_and(|s| s.upstream.is_some());
        let w = self.weak();
        glib::spawn_future_local(async move {
            let r = gio::spawn_blocking(move || {
                if args.first().map(String::as_str) == Some("sync") {
                    run_full(&root, &["pull", "--ff-only"])?;
                    return if has_upstream { run_full(&root, &["push"]) } else { run_full(&root, &["push", "-u", "origin", "HEAD"]) };
                }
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
                        "stash" if said(&out, "No local changes to save") => Some("No saved changes to stash".to_string()),
                        _ => None,
                    };
                    if let Some(m) = msg.or(done.map(String::from)) {
                        toast(&p.widget, &m);
                    }
                }
                Err(e) => toast(&p.widget, &e),
            }
            // These change files on disk: open editors reload them.
            if matches!(op.as_str(), "pull" | "sync" | "stash" | "restore")
                && let Some(cb) = &*p.callbacks.borrow() {
                    (cb.worktree)();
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
    fn finds_the_repositories_of_a_folder() {
        let dir = std::env::temp_dir().join(format!("fern-repos-{}", std::process::id()));
        for d in ["auth/.git", "group/billing/.git", "group/notes", "node_modules/x/.git", ".cache/y/.git", "plain"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        // A worktree's .git is a file.
        std::fs::create_dir_all(dir.join("wt")).unwrap();
        std::fs::write(dir.join("wt/.git"), "gitdir: elsewhere").unwrap();
        let found = repos_in(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(found, [dir.join("auth"), dir.join("group/billing"), dir.join("wt")]);
    }

    #[test]
    fn describes_changes() {
        let c = |path: &str, status| Change { path: path.into(), status };
        assert_eq!(describe(&[c("src/a.rs", 'M')]), "Update a.rs");
        assert_eq!(describe(&[c("a.rs", 'M'), c("b.rs", 'M'), c("c.rs", 'U')]), "Update a.rs and b.rs, add c.rs");
        assert_eq!(describe(&[c("a", 'D'), c("b", 'D'), c("c", 'D')]), "Delete 3 files");
    }

    #[test]
    fn web_links_for_common_remotes() {
        assert_eq!(
            web_link("git@github.com-personal:me/fern.git", "abc", "src/main.rs", (3, 3)).unwrap(),
            "https://github.com/me/fern/blob/abc/src/main.rs#L3"
        );
        assert_eq!(
            web_link("https://github.com/me/fern.git", "abc", "a.rs", (3, 9)).unwrap(),
            "https://github.com/me/fern/blob/abc/a.rs#L3-L9"
        );
        assert_eq!(
            web_link("ssh://git@gitlab.com:22/group/sub/proj.git", "abc", "a.rs", (1, 2)).unwrap(),
            "https://gitlab.com/group/sub/proj/-/blob/abc/a.rs#L1-2"
        );
        assert_eq!(
            web_link("https://user@bitbucket.org/team/repo", "abc", "a.rs", (5, 5)).unwrap(),
            "https://bitbucket.org/team/repo/src/abc/a.rs#lines-5"
        );
        assert_eq!(web_link("git@example.com:x/y.git", "abc", "a.rs", (1, 1)), None);
    }

    #[test]
    fn file_log_follows_renames() {
        let out = "\x1eaaa\x1fTuan\x1f2 days ago\x1f200\x1fRename it\n\nR096\told.rs\tnew.rs\n\x1ebbb\x1fTuan\x1f3 weeks ago\x1f100\x1fAdd it\n\nA\told.rs\n";
        let log = parse_file_log(out);
        assert_eq!(log.len(), 2);
        assert_eq!((log[0].status, log[0].old.as_str(), log[0].new.as_str()), ('R', "old.rs", "new.rs"));
        assert_eq!((log[1].hash.as_str(), log[1].status, log[1].old.as_str(), log[1].new.as_str()), ("bbb", 'A', "old.rs", "old.rs"));
        assert_eq!((log[1].subject.as_str(), log[1].time), ("Add it", 100));
    }

    #[test]
    fn blame_porcelain_and_times() {
        let sha = "a".repeat(40);
        let zero = "0".repeat(40);
        let out = format!(
            "{sha} 5 1 2\nauthor Tuan\nauthor-mail <t@x>\nauthor-time 1000\nsummary First\nfilename f\n\tline one\n{sha} 7 2\n\tline two\n{zero} 3 3 1\nauthor Not Committed Yet\nauthor-mail <not.committed.yet>\nauthor-time 2000\nsummary Version of f from -\n\tnew line\n"
        );
        let b = parse_blame(&out);
        assert_eq!(b.len(), 3);
        assert_eq!(b[0].author, "Tuan");
        assert_eq!(b[1].summary, "First");
        assert_eq!(b[0].mail, "t@x");
        assert!(b[2].uncommitted && !b[0].uncommitted);
        assert_eq!((b[0].hash.as_str(), b[0].path.as_str(), b[0].orig_line, b[1].orig_line), (sha.as_str(), "f", 4, 6));
        assert_eq!(relative_time(30), "now");
        assert_eq!(relative_time(3 * 86_400), "3 days ago");
        assert_eq!(relative_time(3600), "1 hour ago");
    }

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
