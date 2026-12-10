//! A minimal JSON-RPC client for one language server process over stdio.
//! Reading and writing run on worker threads; everything else is on the GTK
//! main thread.

use gtk::{gio::prelude::*, glib};
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::mpsc;

pub type Reply = Result<Value, String>;

pub struct Handlers {
    pub diagnostics: Box<dyn Fn(&str, &Value, bool)>,
    /// `workspace/applyEdit` from the server; returns whether it applied.
    pub apply_edit: Box<dyn Fn(&Value, bool) -> bool>,
    pub status: Box<dyn Fn(&str, Option<String>)>,
}

pub struct Client {
    pub name: String,
    writer: mpsc::Sender<Vec<u8>>,
    next_id: Cell<i64>,
    pending: RefCell<HashMap<i64, async_channel::Sender<Reply>>>,
    ready: Cell<bool>,
    queued: RefCell<Vec<Vec<u8>>>,
    /// True when the server agreed to UTF-8 positions; otherwise UTF-16.
    pub utf8: Cell<bool>,
    pub capabilities: RefCell<Value>,
    child: RefCell<Child>,
}

impl Client {
    pub fn start(cmd: &[String], root: &Path, handlers: Handlers) -> std::io::Result<Rc<Client>> {
        let mut child = Command::new(&cmd[0])
            .args(&cmd[1..])
            .current_dir(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();

        let (wtx, wrx) = mpsc::channel::<Vec<u8>>();
        std::thread::spawn(move || {
            for msg in wrx {
                if stdin.write_all(&msg).and_then(|_| stdin.flush()).is_err() {
                    break;
                }
            }
        });

        let (rtx, rrx) = async_channel::unbounded::<Value>();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            while let Some(msg) = read_message(&mut reader) {
                if rtx.send_blocking(msg).is_err() {
                    break;
                }
            }
        });

        let name = Path::new(&cmd[0])
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let client = Rc::new(Client {
            name,
            writer: wtx,
            next_id: Cell::new(1),
            pending: RefCell::default(),
            ready: Cell::new(false),
            queued: RefCell::default(),
            utf8: Cell::new(false),
            capabilities: RefCell::new(Value::Null),
            child: RefCell::new(child),
        });

        let handlers = Rc::new(handlers);
        let h = handlers.clone();
        let weak = Rc::downgrade(&client);
        glib::spawn_future_local(async move {
            let handlers = h;
            while let Ok(msg) = rrx.recv().await {
                let Some(client) = weak.upgrade() else { break };
                client.dispatch(msg, &handlers);
            }
            if let Some(client) = weak.upgrade() {
                (handlers.status)(&client.name, Some("not running".into()));
            }
        });

        let root_uri = gtk::gio::File::for_path(root).uri().to_string();
        let init = client.raw_request(
            "initialize",
            json!({
                "processId": std::process::id(),
                "rootUri": root_uri,
                "workspaceFolders": [{"uri": root_uri, "name": root.file_name().map(|n| n.to_string_lossy()).unwrap_or_default()}],
                "capabilities": {
                    "general": {"positionEncodings": ["utf-8", "utf-16"]},
                    "window": {"workDoneProgress": true},
                    "workspace": {"applyEdit": true, "workspaceEdit": {"documentChanges": true}, "symbol": {}},
                    "textDocument": {
                        "synchronization": {"didSave": true},
                        "completion": {"completionItem": {"snippetSupport": false}},
                        "hover": {"contentFormat": ["plaintext", "markdown"]},
                        "definition": {"linkSupport": true},
                        "references": {},
                        "documentSymbol": {"hierarchicalDocumentSymbolSupport": true},
                        "foldingRange": {"lineFoldingOnly": true},
                        "signatureHelp": {"signatureInformation": {"parameterInformation": {"labelOffsetSupport": true}, "activeParameterSupport": true}},
                        "inlayHint": {},
                        "codeAction": {"codeActionLiteralSupport": {"codeActionKind": {"valueSet": ["", "quickfix", "refactor", "refactor.extract", "refactor.inline", "refactor.rewrite", "source", "source.organizeImports"]}}, "isPreferredSupport": true},
                        "publishDiagnostics": {"relatedInformation": false}
                    }
                }
            }),
        );
        let weak = Rc::downgrade(&client);
        glib::spawn_future_local(async move {
            let Ok(Ok(result)) = init.recv().await else { return };
            let Some(client) = weak.upgrade() else { return };
            let caps = result.get("capabilities").cloned().unwrap_or(Value::Null);
            client.utf8.set(caps.get("positionEncoding").and_then(Value::as_str) == Some("utf-8"));
            *client.capabilities.borrow_mut() = caps;
            client.write(&json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}));
            client.ready.set(true);
            for msg in client.queued.take() {
                let _ = client.writer.send(msg);
            }
            (handlers.status)(&client.name, None);
        });
        Ok(client)
    }

    fn write(&self, msg: &Value) {
        let body = msg.to_string();
        let frame = format!("Content-Length: {}\r\n\r\n{}", body.len(), body).into_bytes();
        let _ = self.writer.send(frame);
    }

    fn send(&self, msg: Value) {
        if self.ready.get() {
            self.write(&msg);
        } else {
            let body = msg.to_string();
            self.queued
                .borrow_mut()
                .push(format!("Content-Length: {}\r\n\r\n{}", body.len(), body).into_bytes());
        }
    }

    fn raw_request(&self, method: &str, params: Value) -> async_channel::Receiver<Reply> {
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        let (tx, rx) = async_channel::bounded(1);
        self.pending.borrow_mut().insert(id, tx);
        self.write(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        rx
    }

    pub async fn request(&self, method: &str, params: Value) -> Reply {
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        let (tx, rx) = async_channel::bounded(1);
        self.pending.borrow_mut().insert(id, tx);
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        rx.recv().await.unwrap_or_else(|_| Err("server stopped".into()))
    }

    pub fn notify(&self, method: &str, params: Value) {
        self.send(json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    fn dispatch(&self, msg: Value, handlers: &Handlers) {
        let method = msg.get("method").and_then(Value::as_str);
        let id = msg.get("id").cloned();
        match (method, id) {
            // Response to one of our requests.
            (None, Some(id)) => {
                let Some(id) = id.as_i64() else { return };
                if let Some(tx) = self.pending.borrow_mut().remove(&id) {
                    let reply = match msg.get("error") {
                        Some(e) => Err(e.get("message").and_then(Value::as_str).unwrap_or("error").to_string()),
                        None => Ok(msg.get("result").cloned().unwrap_or(Value::Null)),
                    };
                    let _ = tx.try_send(reply);
                }
            }
            // Request from the server: answer what we can with an empty result.
            (Some(method), Some(id)) => {
                let result = if method == "workspace/configuration" {
                    let n = msg["params"]["items"].as_array().map_or(0, Vec::len);
                    Value::Array(vec![Value::Null; n])
                } else if method == "workspace/applyEdit" {
                    json!({"applied": (handlers.apply_edit)(&msg["params"]["edit"], self.utf8.get())})
                } else {
                    Value::Null
                };
                self.write(&json!({"jsonrpc": "2.0", "id": id, "result": result}));
            }
            (Some("textDocument/publishDiagnostics"), None) => {
                let params = &msg["params"];
                if let Some(uri) = params["uri"].as_str() {
                    (handlers.diagnostics)(uri, &params["diagnostics"], self.utf8.get());
                }
            }
            (Some("$/progress"), None) => {
                let v = &msg["params"]["value"];
                let text = match v["kind"].as_str() {
                    Some("end") => None,
                    _ => {
                        let title = v["title"].as_str().or(v["message"].as_str()).unwrap_or("");
                        Some(title.to_string())
                    }
                };
                (handlers.status)(&self.name, text);
            }
            _ => {}
        }
    }

    /// True when the server takes ranged edits instead of the whole text.
    pub fn incremental(&self) -> bool {
        let caps = self.capabilities.borrow();
        let sync = &caps["textDocumentSync"];
        sync.as_u64().or_else(|| sync["change"].as_u64()) == Some(2)
    }

    pub fn has_capability(&self, name: &str) -> bool {
        let caps = self.capabilities.borrow();
        !matches!(caps.get(name), None | Some(Value::Null) | Some(Value::Bool(false)))
    }

    pub fn shutdown(&self) {
        if self.ready.get() {
            let id = self.next_id.get();
            self.write(&json!({"jsonrpc": "2.0", "id": id, "method": "shutdown"}));
            self.write(&json!({"jsonrpc": "2.0", "method": "exit"}));
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.borrow_mut().kill();
        let _ = self.child.borrow_mut().wait();
    }
}

fn read_message(reader: &mut impl BufRead) -> Option<Value> {
    loop {
        let mut len = None;
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).ok()? == 0 {
                return None;
            }
            let line = line.trim_end();
            if line.is_empty() {
                break;
            }
            if let Some(v) = line.strip_prefix("Content-Length:") {
                len = v.trim().parse::<usize>().ok();
            }
        }
        let Some(len) = len else { continue };
        let mut buf = vec![0; len];
        reader.read_exact(&mut buf).ok()?;
        if let Ok(v) = serde_json::from_slice(&buf) {
            return Some(v);
        }
    }
}
