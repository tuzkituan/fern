//! Search and replace in files: the sidebar panel behind Ctrl+Shift+F/H.

use adw::prelude::*;
use gtk::{gio, glib};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

const MAX_RESULTS: usize = 5000;
const MAX_FILE_SIZE: u64 = 2 * 1024 * 1024;

pub struct Match {
    pub path: PathBuf,
    pub line: usize,
    pub col: usize,
    pub text: String,
    pub start: usize,
    pub end: usize,
}

fn walker(root: &Path, exclude: &[String]) -> ignore::Walk {
    let exclude = exclude.to_vec();
    ignore::WalkBuilder::new(root)
        .hidden(false)
        .filter_entry(move |e| !exclude.iter().any(|x| e.file_name() == x.as_str()))
        .build()
}

fn read_text(path: &Path) -> Option<String> {
    if std::fs::metadata(path).map_or(true, |m| m.len() > MAX_FILE_SIZE) {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    if bytes.iter().take(8192).any(|&b| b == 0) {
        return None;
    }
    String::from_utf8(bytes).ok()
}

/// Walks the folder (honouring .gitignore) and returns matching lines.
pub fn search(root: &Path, re: &regex::Regex, exclude: &[String]) -> (Vec<Match>, bool) {
    let mut out = Vec::new();
    for entry in walker(root, exclude).flatten() {
        if !entry.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        let Some(text) = read_text(entry.path()) else { continue };
        for (n, line) in text.lines().enumerate() {
            if let Some(m) = re.find(line) {
                out.push(Match {
                    path: entry.path().to_path_buf(),
                    line: n,
                    col: line[..m.start()].chars().count(),
                    text: line.to_string(),
                    start: m.start(),
                    end: m.end(),
                });
                if out.len() >= MAX_RESULTS {
                    return (out, true);
                }
            }
        }
    }
    (out, false)
}

/// Replaces every match in the given files on disk. Returns (files, replacements).
pub fn replace_in_files(files: &[PathBuf], re: &regex::Regex, with: &str, literal: bool) -> Result<(usize, usize), String> {
    let (mut nf, mut nr) = (0, 0);
    for path in files {
        let Some(text) = read_text(path) else { continue };
        let count = re.find_iter(&text).count();
        if count == 0 {
            continue;
        }
        let new = if literal { re.replace_all(&text, regex::NoExpand(with)) } else { re.replace_all(&text, with) };
        std::fs::write(path, new.as_bytes()).map_err(|e| format!("{}: {e}", path.display()))?;
        nf += 1;
        nr += count;
    }
    Ok((nf, nr))
}

/// Line text with the match in bold, trimmed so long lines stay readable.
fn markup(m: &Match) -> String {
    let lead = m.text.len() - m.text.trim_start().len();
    let mut from = lead.min(m.start);
    if m.start - from > 40 {
        from = m.text.floor_char_boundary(m.start - 40);
    }
    let to = m.text.ceil_char_boundary((m.end + 120).min(m.text.len()));
    format!(
        "{}<b>{}</b>{}",
        glib::markup_escape_text(&m.text[from..m.start]),
        glib::markup_escape_text(&m.text[m.start..m.end]),
        glib::markup_escape_text(&m.text[m.end..to]),
    )
}

/// A result row: file header (line -1) or a match.
type Row = Option<(PathBuf, i32, i32)>;

pub struct SearchPanel {
    pub widget: gtk::Box,
    pub entry: gtk::SearchEntry,
    replace_entry: gtk::Entry,
    replace_row: gtk::Box,
    replace_toggle: gtk::ToggleButton,
    case: gtk::ToggleButton,
    word: gtk::ToggleButton,
    regex: gtk::ToggleButton,
    results: gtk::ListBox,
    status: gtk::Label,
    root: RefCell<Option<PathBuf>>,
    exclude: RefCell<Vec<String>>,
    rows: Rc<RefCell<Vec<Row>>>,
    files: Rc<RefCell<Vec<PathBuf>>>,
    collapsed: Rc<RefCell<std::collections::HashSet<PathBuf>>>,
    generation: Rc<Cell<u32>>,
    timer: RefCell<Option<glib::SourceId>>,
    pub on_open: RefCell<Option<Box<dyn Fn(PathBuf, i32, i32)>>>,
    /// Called after Replace All changed files on disk.
    pub on_replaced: RefCell<Option<Box<dyn Fn(&[PathBuf])>>>,
    me: RefCell<std::rc::Weak<SearchPanel>>,
}

impl SearchPanel {
    pub fn new() -> Rc<SearchPanel> {
        let title = gtk::Label::builder().label("Search").xalign(0.0).hexpand(true).ellipsize(gtk::pango::EllipsizeMode::End).build();
        title.add_css_class("heading");
        let header = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        header.add_css_class("fern-sidebar-header");
        header.append(&title);

        let toggle = |label: &str, tip: &str| {
            let b = gtk::ToggleButton::builder().label(label).tooltip_text(tip).build();
            b.add_css_class("flat");
            b.add_css_class("monospace");
            b.add_css_class("fern-row-button");
            b
        };
        let replace_toggle = gtk::ToggleButton::builder().icon_name("pan-end-symbolic").tooltip_text("Toggle Replace (Ctrl+Shift+H)").build();
        replace_toggle.add_css_class("flat");
        replace_toggle.add_css_class("fern-row-button");
        replace_toggle.set_valign(gtk::Align::Start);
        replace_toggle.set_margin_top(4);
        let entry = gtk::SearchEntry::builder().placeholder_text("Search").hexpand(true).build();
        let case = toggle("Aa", "Match Case");
        let word = toggle("W", "Match Whole Word");
        let regex = toggle(".*", "Use Regular Expression");
        let find_row = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        find_row.append(&entry);
        find_row.append(&case);
        find_row.append(&word);
        find_row.append(&regex);

        let replace_entry = gtk::Entry::builder().placeholder_text("Replace").hexpand(true).build();
        let replace_all = gtk::Button::builder().icon_name("edit-find-replace-symbolic").tooltip_text("Replace All").build();
        replace_all.add_css_class("flat");
        replace_all.add_css_class("fern-row-button");
        let replace_row = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        replace_row.append(&replace_entry);
        replace_row.append(&replace_all);
        replace_row.set_visible(false);

        let fields = gtk::Box::new(gtk::Orientation::Vertical, 4);
        fields.set_hexpand(true);
        fields.append(&find_row);
        fields.append(&replace_row);
        let form = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        form.set_margin_start(10);
        form.set_margin_end(8);
        form.append(&replace_toggle);
        form.append(&fields);

        let status = gtk::Label::builder().xalign(0.0).margin_start(14).margin_top(6).margin_bottom(2).build();
        status.add_css_class("dim-label");
        status.add_css_class("caption");

        let results = gtk::ListBox::new();
        results.add_css_class("navigation-sidebar");
        let scrolled = gtk::ScrolledWindow::builder()
            .child(&results)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .build();

        let widget = gtk::Box::new(gtk::Orientation::Vertical, 4);
        widget.append(&header);
        widget.append(&form);
        widget.append(&status);
        widget.append(&scrolled);

        let panel = Rc::new(SearchPanel {
            widget,
            entry,
            replace_entry,
            replace_row,
            replace_toggle,
            case,
            word,
            regex,
            results,
            status,
            root: RefCell::default(),
            exclude: RefCell::new(vec![".git".into()]),
            rows: Rc::default(),
            files: Rc::default(),
            collapsed: Rc::default(),
            generation: Rc::default(),
            timer: RefCell::default(),
            on_open: RefCell::default(),
            on_replaced: RefCell::default(),
            me: RefCell::default(),
        });
        panel.me.replace(Rc::downgrade(&panel));

        let w = Rc::downgrade(&panel);
        panel.entry.connect_search_changed(move |_| {
            if let Some(p) = w.upgrade() {
                p.schedule();
            }
        });
        for b in [&panel.case, &panel.word, &panel.regex] {
            let w = Rc::downgrade(&panel);
            b.connect_toggled(move |_| {
                if let Some(p) = w.upgrade() {
                    p.run();
                }
            });
        }
        let w = Rc::downgrade(&panel);
        panel.replace_toggle.connect_toggled(move |b| {
            if let Some(p) = w.upgrade() {
                p.replace_row.set_visible(b.is_active());
                b.set_icon_name(if b.is_active() { "pan-down-symbolic" } else { "pan-end-symbolic" });
            }
        });
        let w = Rc::downgrade(&panel);
        panel.entry.connect_activate(move |_| {
            if let Some(p) = w.upgrade() {
                p.run();
            }
        });
        let w = Rc::downgrade(&panel);
        replace_all.connect_clicked(move |_| {
            if let Some(p) = w.upgrade() {
                p.replace_all();
            }
        });
        let w = Rc::downgrade(&panel);
        panel.results.connect_row_activated(move |_, row| {
            let Some(p) = w.upgrade() else { return };
            let target = p.rows.borrow().get(row.index() as usize).cloned().flatten();
            match target {
                Some((path, line, col)) if line >= 0 => {
                    if let Some(cb) = &*p.on_open.borrow() {
                        cb(path, line, col);
                    }
                }
                // A file header: fold or unfold its matches.
                Some((path, _, _)) => {
                    {
                        let mut c = p.collapsed.borrow_mut();
                        if !c.remove(&path) {
                            c.insert(path);
                        }
                    }
                    p.apply_collapse();
                }
                None => {}
            }
        });
        panel
    }

    pub fn set_root(&self, root: &Path) {
        self.root.replace(Some(root.to_path_buf()));
        self.run();
    }

    pub fn set_exclude(&self, exclude: Vec<String>) {
        self.exclude.replace(exclude);
    }

    pub fn show_replace(&self, on: bool) {
        self.replace_toggle.set_active(on);
    }

    fn schedule(&self) {
        if let Some(id) = self.timer.take() {
            id.remove();
        }
        let w = self.me.borrow().clone();
        let id = glib::timeout_add_local_once(std::time::Duration::from_millis(300), move || {
            if let Some(p) = w.upgrade() {
                p.timer.take();
                p.run();
            }
        });
        self.timer.replace(Some(id));
    }

    fn pattern(&self) -> Result<regex::Regex, String> {
        let query = self.entry.text().to_string();
        let mut pattern = if self.regex.is_active() { query } else { regex::escape(&query) };
        if self.word.is_active() {
            pattern = format!(r"\b(?:{pattern})\b");
        }
        regex::RegexBuilder::new(&pattern)
            .case_insensitive(!self.case.is_active())
            .build()
            .map_err(|_| "Invalid regular expression".to_string())
    }

    fn apply_collapse(&self) {
        let rows = self.rows.borrow();
        let collapsed = self.collapsed.borrow();
        let mut i = 0;
        while let Some(row) = self.results.row_at_index(i) {
            if let Some(Some((path, line, _))) = rows.get(i as usize) {
                if *line >= 0 {
                    row.set_visible(!collapsed.contains(path));
                } else if let Some(arrow) = row.child().and_downcast::<gtk::Box>().and_then(|b| b.first_child()).and_downcast::<gtk::Image>() {
                    arrow.set_icon_name(Some(if collapsed.contains(path) { "pan-end-symbolic" } else { "pan-down-symbolic" }));
                }
            }
            i += 1;
        }
    }

    pub fn run(&self) {
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        self.results.remove_all();
        self.rows.borrow_mut().clear();
        self.files.borrow_mut().clear();
        let Some(root) = self.root.borrow().clone() else {
            self.status.set_text("Open a folder to search in it");
            return;
        };
        if self.entry.text().is_empty() {
            self.status.set_text("");
            return;
        }
        let re = match self.pattern() {
            Ok(re) => re,
            Err(e) => {
                self.status.set_text(&e);
                return;
            }
        };
        self.status.set_text("Searching…");
        let results = self.results.clone();
        let status = self.status.clone();
        let rows = self.rows.clone();
        let files_out = self.files.clone();
        let gen_cell = self.generation.clone();
        let exclude = self.exclude.borrow().clone();
        let me = self.me.borrow().clone();
        glib::spawn_future_local(async move {
            let r = root.clone();
            let Ok((matches, capped)) = gio::spawn_blocking(move || search(&r, &re, &exclude)).await else { return };
            if gen_cell.get() != generation {
                return;
            }
            let mut files: Vec<PathBuf> = Vec::new();
            for m in &matches {
                if files.last() != Some(&m.path) {
                    files.push(m.path.clone());
                }
            }
            let plural = |n: usize| if n == 1 { "" } else { "s" };
            status.set_text(&match (matches.len(), capped) {
                (0, _) => "No results".to_string(),
                (n, false) => format!("{n} result{} in {} file{}", plural(n), files.len(), plural(files.len())),
                (n, true) => format!("First {n} results in {} files", files.len()),
            });
            let mut data = Vec::new();
            let mut i = 0;
            while i < matches.len() {
                let path = &matches[i].path;
                let count = matches[i..].iter().take_while(|m| &m.path == path).count();
                let rel = path.strip_prefix(&root).unwrap_or(path);
                let header = gtk::Box::new(gtk::Orientation::Horizontal, 6);
                header.append(&gtk::Image::from_icon_name("pan-down-symbolic"));
                header.append(&gtk::Image::from_gicon(&crate::explorer::icon_for(path)));
                let name = gtk::Label::new(rel.file_name().and_then(|n| n.to_str()));
                name.add_css_class("heading");
                header.append(&name);
                let dir = gtk::Label::builder()
                    .label(rel.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default())
                    .xalign(0.0)
                    .hexpand(true)
                    .ellipsize(gtk::pango::EllipsizeMode::Start)
                    .build();
                dir.add_css_class("dim-label");
                dir.add_css_class("caption");
                header.append(&dir);
                let badge = gtk::Label::builder().label(count.to_string()).valign(gtk::Align::Center).build();
                badge.add_css_class("fern-count");
                header.append(&badge);
                results.append(&gtk::ListBoxRow::builder().child(&header).tooltip_text(rel.to_string_lossy()).build());
                data.push(Some((path.clone(), -1, 0)));
                for m in &matches[i..i + count] {
                    let line = gtk::Label::builder()
                        .use_markup(true)
                        .label(format!("<span alpha=\"60%\">{}</span>  {}", m.line + 1, markup(m)))
                        .xalign(0.0)
                        .ellipsize(gtk::pango::EllipsizeMode::End)
                        .margin_start(28)
                        .build();
                    results.append(&line);
                    data.push(Some((m.path.clone(), m.line as i32, m.col as i32)));
                }
                i += count;
            }
            rows.replace(data);
            files_out.replace(files);
            if let Some(p) = me.upgrade() {
                p.apply_collapse();
            }
        });
    }

    fn replace_all(&self) {
        let files = self.files.borrow().clone();
        if files.is_empty() {
            return;
        }
        let Ok(re) = self.pattern() else { return };
        let with = self.replace_entry.text().to_string();
        let literal = !self.regex.is_active();
        let n = self.rows.borrow().iter().flatten().filter(|(_, l, _)| *l >= 0).count();
        let plural = |n: usize| if n == 1 { "" } else { "s" };
        let dialog = adw::AlertDialog::new(
            Some(&format!("Replace {n} occurrence{} across {} file{}?", plural(n), files.len(), plural(files.len()))),
            Some(&format!("With “{with}”. Files are changed on disk.")),
        );
        dialog.add_responses(&[("cancel", "Cancel"), ("replace", "Replace")]);
        dialog.set_response_appearance("replace", adw::ResponseAppearance::Destructive);
        dialog.set_close_response("cancel");
        let w = self.me.borrow().clone();
        dialog.connect_response(None, move |_, resp| {
            if resp != "replace" {
                return;
            }
            let Some(p) = w.upgrade() else { return };
            match replace_in_files(&files, &re, &with, literal) {
                Ok((nf, nr)) => crate::explorer::toast(&p.widget, &format!("Replaced {nr} occurrences in {nf} files")),
                Err(e) => crate::explorer::toast(&p.widget, &e),
            }
            if let Some(cb) = &*p.on_replaced.borrow() {
                cb(&files);
            }
            p.run();
        });
        dialog.present(Some(&self.widget));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replace_literal_and_regex() {
        let dir = std::env::temp_dir().join(format!("fern-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("a.txt");
        std::fs::write(&f, "foo bar foo\n").unwrap();
        let re = regex::Regex::new("foo").unwrap();
        assert_eq!(replace_in_files(&[f.clone()], &re, "$x", true).unwrap(), (1, 2));
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "$x bar $x\n");
        let re = regex::Regex::new(r"(\w+) bar").unwrap();
        replace_in_files(&[f.clone()], &re, "${1}!", false).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "$x! $x\n");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
