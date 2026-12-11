pub mod client;
pub mod providers;

use client::{Client, Handlers};
use adw::prelude::*;
use gtk::glib;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};

#[derive(Clone, Debug)]
pub struct Diag {
    /// start line, start character, end line, end character
    pub range: [u32; 4],
    /// 1 error, 2 warning, 3 information, 4 hint
    pub severity: u8,
    pub message: String,
    pub utf8: bool,
    /// The diagnostic as the server sent it, for code action requests.
    pub raw: Value,
    /// The server that reported it ("task" for task output).
    pub server: String,
}

/// Maps a GtkSourceView language id to an LSP language id.
pub fn language_id(source_id: &str) -> &str {
    match source_id {
        "python3" => "python",
        "js" => "javascript",
        "typescript-jsx" => "typescriptreact",
        "jsx" => "javascriptreact",
        "chdr" => "c",
        "cpphdr" => "cpp",
        other => other,
    }
}

pub fn iter_to_pos(iter: &gtk::TextIter, utf8: bool) -> Value {
    let mut start = *iter;
    start.set_line_offset(0);
    let text = start.text(iter);
    let character = if utf8 { text.len() } else { text.encode_utf16().count() };
    json!({"line": iter.line(), "character": character})
}

pub fn pos_to_iter(buffer: &gtk::TextBuffer, line: u32, character: u32, utf8: bool) -> gtk::TextIter {
    let Some(mut iter) = buffer.iter_at_line(line as i32) else {
        return buffer.end_iter();
    };
    let mut n = 0;
    while n < character as usize && !iter.ends_line() {
        let c = iter.char();
        n += if utf8 { c.len_utf8() } else { c.len_utf16() };
        iter.forward_char();
    }
    iter
}

pub fn parse_range(v: &Value) -> [u32; 4] {
    let n = |v: &Value| v.as_u64().unwrap_or(0) as u32;
    [
        n(&v["start"]["line"]),
        n(&v["start"]["character"]),
        n(&v["end"]["line"]),
        n(&v["end"]["character"]),
    ]
}

pub fn uri_for(path: &Path) -> String {
    gtk::gio::File::for_path(path).uri().to_string()
}

pub fn path_for(uri: &str) -> Option<PathBuf> {
    gtk::gio::File::for_uri(uri).path()
}

type Key = (Vec<String>, PathBuf);

/// Owns the running language servers and the diagnostics they report.
pub struct Lsp {
    clients: RefCell<HashMap<Key, Option<Rc<Client>>>>,
    /// Every server's diagnostics for a file, merged.
    pub diagnostics: RefCell<BTreeMap<String, Vec<Diag>>>,
    by_server: RefCell<BTreeMap<(String, String), Vec<Diag>>>,
    /// (server, method, params) for notifications Fern handles elsewhere.
    pub on_notification: RefCell<Option<Box<dyn Fn(&str, &str, &Value)>>>,
    pub on_diagnostics: RefCell<Option<Box<dyn Fn(&str)>>>,
    pub on_status: RefCell<Option<Box<dyn Fn(String)>>>,
    pub on_apply_edit: RefCell<Option<Box<dyn Fn(&Value, bool) -> bool>>>,
    progress: RefCell<BTreeMap<String, String>>,
}

impl Lsp {
    pub fn new() -> Rc<Lsp> {
        Rc::new(Lsp {
            clients: RefCell::default(),
            diagnostics: RefCell::default(),
            by_server: RefCell::default(),
            on_notification: RefCell::default(),
            on_diagnostics: RefCell::default(),
            on_status: RefCell::default(),
            on_apply_edit: RefCell::default(),
            progress: RefCell::default(),
        })
    }

    /// Returns the client for this command and root, starting it on first use.
    pub fn client(self: &Rc<Self>, cmd: &[String], root: &Path, spec: &crate::extensions::ServerSpec) -> Option<Rc<Client>> {
        if cmd.is_empty() || (!Path::new(&cmd[0]).is_file() && glib::find_program_in_path(&cmd[0]).is_none()) {
            return None;
        }
        let key = (cmd.to_vec(), root.to_path_buf());
        if let Some(c) = self.clients.borrow().get(&key) {
            return c.clone();
        }
        let weak: Weak<Lsp> = Rc::downgrade(self);
        let weak2 = weak.clone();
        let weak3 = weak.clone();
        let weak4 = weak.clone();
        let handlers = Handlers {
            apply_edit: Box::new(move |edit, utf8| {
                let Some(lsp) = weak3.upgrade() else { return false };
                let cb = lsp.on_apply_edit.borrow();
                cb.as_ref().is_some_and(|f| f(edit, utf8))
            }),
            diagnostics: Box::new(move |server, uri, list, utf8| {
                if let Some(lsp) = weak.upgrade() {
                    lsp.set_diagnostics(server, uri, list, utf8);
                }
            }),
            notification: Box::new(move |server, method, params| {
                if let Some(lsp) = weak4.upgrade()
                    && let Some(cb) = &*lsp.on_notification.borrow() {
                        cb(server, method, params);
                    }
            }),
            status: Box::new(move |name, text| {
                if let Some(lsp) = weak2.upgrade() {
                    lsp.set_progress(name, text);
                }
            }),
        };
        let opts = client::Options {
            name: spec.name.clone(),
            initialization_options: crate::extensions::expand(&spec.initialization_options, root),
            settings: crate::extensions::expand(&spec.settings, root),
        };
        let client = Client::start(cmd, root, handlers, opts).ok();
        if let Some(c) = &client {
            self.set_progress(&c.name, Some("starting".into()));
        }
        self.clients.borrow_mut().insert(key, client.clone());
        client
    }

    fn set_progress(&self, name: &str, text: Option<String>) {
        {
            let mut p = self.progress.borrow_mut();
            match text {
                Some(t) => p.insert(name.to_string(), t),
                None => p.remove(name),
            };
        }
        let status = self
            .progress
            .borrow()
            .iter()
            .map(|(k, v)| if v.is_empty() { k.clone() } else { format!("{k}: {v}") })
            .collect::<Vec<_>>()
            .join("  ");
        if let Some(cb) = &*self.on_status.borrow() {
            cb(status);
        }
    }

    fn set_diagnostics(&self, server: &str, uri: &str, list: &Value, utf8: bool) {
        let diags: Vec<Diag> = list
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|d| Diag {
                        range: parse_range(&d["range"]),
                        severity: d["severity"].as_u64().unwrap_or(1) as u8,
                        message: d["message"].as_str().unwrap_or("").to_string(),
                        utf8,
                        raw: d.clone(),
                        server: server.to_string(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        {
            let key = (uri.to_string(), server.to_string());
            let mut by = self.by_server.borrow_mut();
            if diags.is_empty() {
                by.remove(&key);
            } else {
                by.insert(key, diags);
            }
            let merged: Vec<Diag> = by.iter().filter(|((u, _), _)| u == uri).flat_map(|(_, d)| d.iter().cloned()).collect();
            let mut map = self.diagnostics.borrow_mut();
            if merged.is_empty() {
                map.remove(uri);
            } else {
                map.insert(uri.to_string(), merged);
            }
        }
        if let Some(cb) = &*self.on_diagnostics.borrow() {
            cb(uri);
        }
    }

    pub fn shutdown(&self) {
        for c in self.clients.borrow().values().flatten() {
            c.shutdown();
        }
    }
}

/// What each line shows at its end, as Error Lens and Zed do: the most
/// severe problem starting there (first line of its message), with how many
/// more the line has.
pub fn inline_problems(diags: &[Diag]) -> Vec<(u32, u8, String)> {
    let mut by_line: BTreeMap<u32, Vec<&Diag>> = BTreeMap::new();
    for d in diags.iter().filter(|d| d.severity <= 3) {
        by_line.entry(d.range[0]).or_default().push(d);
    }
    by_line
        .into_iter()
        .map(|(line, mut ds)| {
            ds.sort_by_key(|d| d.severity);
            let first = ds[0].message.lines().next().unwrap_or("").trim();
            let text = match ds.len() {
                1 => first.to_string(),
                n => format!("{first} (+{})", n - 1),
            };
            (line, ds[0].severity, text)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn diag(line: u32, severity: u8, message: &str) -> Diag {
        Diag { range: [line, 0, line, 1], severity, message: message.into(), utf8: false, raw: Value::Null, server: String::new() }
    }

    #[test]
    fn one_problem_per_line_most_severe_first() {
        let d = [diag(3, 2, "unused"), diag(3, 1, "type error\nmore detail"), diag(7, 3, "info"), diag(9, 4, "hint")];
        assert_eq!(
            inline_problems(&d),
            vec![(3, 1, "type error (+1)".to_string()), (7, 3, "info".to_string())]
        );
    }
}
