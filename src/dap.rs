//! A Debug Adapter Protocol client: the adapter runs as a child process
//! speaking DAP over stdio, framed like LSP.

use gtk::glib;
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io::{BufReader, Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::mpsc;

type Reply = Result<Value, String>;

pub struct Adapter {
    writer: mpsc::Sender<Vec<u8>>,
    seq: Cell<i64>,
    pending: RefCell<HashMap<i64, async_channel::Sender<Reply>>>,
    /// The adapter process, when this connection started it.
    child: RefCell<Option<Child>>,
    pub capabilities: RefCell<Value>,
}

/// A DAP message as bytes on the wire.
pub fn frame(msg: &Value) -> Vec<u8> {
    let body = msg.to_string();
    format!("Content-Length: {}\r\n\r\n{}", body.len(), body).into_bytes()
}

/// A free local port for an adapter that serves DAP over TCP.
pub fn free_port() -> Option<u16> {
    std::net::TcpListener::bind("127.0.0.1:0").ok()?.local_addr().ok().map(|a| a.port())
}

/// Connects to a TCP adapter, retrying while it starts.
fn connect(port: u16) -> Option<TcpStream> {
    for _ in 0..50 {
        if let Ok(s) = TcpStream::connect(("127.0.0.1", port)) {
            return Some(s);
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    None
}

impl Adapter {
    /// Starts the adapter speaking DAP on stdio; see `with_io` for events.
    pub fn start(cmd: &[String], cwd: &Path, on_event: impl Fn(&str, &Value) + 'static) -> std::io::Result<Rc<Adapter>> {
        let mut child = Command::new(&cmd[0])
            .args(&cmd[1..])
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        Ok(Adapter::with_io(Some(child), move || Some((Box::new(stdout) as Box<dyn Read + Send>, Box::new(stdin) as Box<dyn Write + Send>)), on_event))
    }

    /// Starts an adapter that serves DAP on `port` (`cmd` already names
    /// it), then connects.
    pub fn start_tcp(cmd: &[String], cwd: &Path, port: u16, on_event: impl Fn(&str, &Value) + 'static) -> std::io::Result<Rc<Adapter>> {
        let child = Command::new(&cmd[0]).args(&cmd[1..]).current_dir(cwd).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
        Ok(Adapter::connect_to(Some(child), port, on_event))
    }

    /// Another connection to a TCP adapter (a child session).
    pub fn connect_to(child: Option<Child>, port: u16, on_event: impl Fn(&str, &Value) + 'static) -> Rc<Adapter> {
        Adapter::with_io(
            child,
            move || {
                let s = connect(port)?;
                let w = s.try_clone().ok()?;
                Some((Box::new(s) as Box<dyn Read + Send>, Box::new(w) as Box<dyn Write + Send>))
            },
            on_event,
        )
    }

    /// `open` makes the streams (on a thread: connecting may wait).
    /// `on_event(event, body)` gets events, `("fern.startDebugging", args)`
    /// for a child session the adapter asks for, `("fern.runInTerminal",
    /// args)` for a program to run in a terminal (js-debug's node-terminal),
    /// and `("fern.exit", null)` when the connection ends.
    fn with_io(
        child: Option<Child>,
        open: impl FnOnce() -> Option<(Box<dyn Read + Send>, Box<dyn Write + Send>)> + Send + 'static,
        on_event: impl Fn(&str, &Value) + 'static,
    ) -> Rc<Adapter> {
        let (wtx, wrx) = mpsc::channel::<Vec<u8>>();
        let (rtx, rrx) = async_channel::unbounded::<Value>();
        std::thread::spawn(move || {
            let Some((read, mut write)) = open() else { return };
            std::thread::spawn(move || {
                let mut reader = BufReader::new(read);
                while let Some(msg) = crate::lsp::client::read_message(&mut reader) {
                    if rtx.send_blocking(msg).is_err() {
                        break;
                    }
                }
            });
            for msg in wrx {
                if write.write_all(&msg).and_then(|_| write.flush()).is_err() {
                    break;
                }
            }
        });
        let adapter = Rc::new(Adapter {
            writer: wtx,
            seq: Cell::new(1),
            pending: RefCell::default(),
            child: RefCell::new(child),
            capabilities: RefCell::new(Value::Null),
        });
        let weak = Rc::downgrade(&adapter);
        glib::spawn_future_local(async move {
            while let Ok(msg) = rrx.recv().await {
                let Some(a) = weak.upgrade() else { return };
                match msg["type"].as_str() {
                    Some("response") => {
                        let id = msg["request_seq"].as_i64().unwrap_or(-1);
                        if let Some(tx) = a.pending.borrow_mut().remove(&id) {
                            let reply = if msg["success"].as_bool() == Some(true) { Ok(msg["body"].clone()) } else { Err(error_text(&msg)) };
                            let _ = tx.try_send(reply);
                        }
                    }
                    Some("event") => on_event(msg["event"].as_str().unwrap_or(""), &msg["body"]),
                    Some("request") => {
                        let ok = matches!(msg["command"].as_str(), Some("startDebugging" | "runInTerminal"));
                        let seq = a.next_seq();
                        let mut reply = json!({"seq": seq, "type": "response", "request_seq": msg["seq"], "command": msg["command"], "success": ok});
                        if !ok {
                            reply["message"] = json!("not supported by Fern");
                        }
                        let _ = a.writer.send(frame(&reply));
                        if ok {
                            on_event(&format!("fern.{}", msg["command"].as_str().unwrap_or("")), &msg["arguments"]);
                        }
                    }
                    _ => {}
                }
            }
            on_event("fern.exit", &Value::Null);
        });
        adapter
    }

    fn next_seq(&self) -> i64 {
        let s = self.seq.get();
        self.seq.set(s + 1);
        s
    }

    pub async fn request(&self, command: &str, arguments: Value) -> Reply {
        let seq = self.next_seq();
        let (tx, rx) = async_channel::bounded(1);
        self.pending.borrow_mut().insert(seq, tx);
        if self.writer.send(frame(&json!({"seq": seq, "type": "request", "command": command, "arguments": arguments}))).is_err() {
            return Err("the debugger is not running".into());
        }
        rx.recv().await.unwrap_or_else(|_| Err("no reply".into()))
    }

    /// Sends a request whose reply is not needed.
    pub fn send(self: &Rc<Self>, command: &str, arguments: Value) {
        let a = self.clone();
        let command = command.to_string();
        glib::spawn_future_local(async move {
            let _ = a.request(&command, arguments).await;
        });
    }
}

/// A failed response's message: its error format with the variables
/// filled in, else its short message.
fn error_text(msg: &Value) -> String {
    let err = &msg["body"]["error"];
    match err["format"].as_str() {
        Some(f) => err["variables"]
            .as_object()
            .into_iter()
            .flatten()
            .fold(f.to_string(), |t, (k, v)| t.replace(&format!("{{{k}}}"), v.as_str().unwrap_or(""))),
        None => msg["message"].as_str().unwrap_or("failed").to_string(),
    }
}

impl Drop for Adapter {
    fn drop(&mut self) {
        if let Some(c) = self.child.borrow_mut().as_mut() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

/// `.vscode/launch.json` is JSON with comments and trailing commas.
pub fn parse_jsonc(text: &str) -> Option<Value> {
    // Visits `text` outside strings: `f(chars, i)` returns how many chars
    // to drop at `i` (0 keeps the char).
    fn outside_strings(text: &str, f: impl Fn(&[char], usize) -> usize) -> String {
        let chars: Vec<char> = text.chars().collect();
        let mut out = String::with_capacity(text.len());
        let (mut i, mut in_str) = (0, false);
        while i < chars.len() {
            let c = chars[i];
            if in_str {
                out.push(c);
                if c == '\\' && i + 1 < chars.len() {
                    out.push(chars[i + 1]);
                    i += 1;
                } else if c == '"' {
                    in_str = false;
                }
            } else {
                let skip = f(&chars, i);
                if skip > 0 {
                    i += skip;
                    continue;
                }
                in_str = c == '"';
                out.push(c);
            }
            i += 1;
        }
        out
    }
    let no_comments = outside_strings(text, |c, i| match (c[i], c.get(i + 1)) {
        ('/', Some('/')) => c[i..].iter().position(|&x| x == '\n').unwrap_or(c.len() - i),
        ('/', Some('*')) => c[i + 2..].windows(2).position(|w| w == ['*', '/']).map_or(c.len() - i, |p| p + 4),
        _ => 0,
    });
    let clean = outside_strings(&no_comments, |c, i| {
        let trailing = c[i] == ',' && matches!(c[i + 1..].iter().find(|x| !x.is_whitespace()), Some('}') | Some(']'));
        usize::from(trailing)
    });
    serde_json::from_str(&clean).ok()
}

/// Replaces `${workspaceFolder}`, `${file}` and `${device}` in strings.
pub fn substitute(v: &Value, vars: &[(&str, &str)]) -> Value {
    match v {
        Value::String(s) => Value::String(vars.iter().fold(s.clone(), |s, (k, val)| s.replace(&format!("${{{k}}}"), val))),
        Value::Array(a) => Value::Array(a.iter().map(|x| substitute(x, vars)).collect()),
        Value::Object(o) => Value::Object(o.iter().map(|(k, x)| (k.clone(), substitute(x, vars))).collect()),
        other => other.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_json_and_variables() {
        let text = r#"{
            // comment
            "configurations": [
                { "name": "app", "type": "dart", "program": "lib/main.dart", "url": "http://x/*not*/", }, /* block */
            ],
        }"#;
        let v = parse_jsonc(text).unwrap();
        assert_eq!(v["configurations"][0]["program"], "lib/main.dart");
        assert_eq!(v["configurations"][0]["url"], "http://x/*not*/");
        let s = substitute(&json!({"cwd": "${workspaceFolder}", "args": ["${file}"]}), &[("workspaceFolder", "/w"), ("file", "/w/a.dart")]);
        assert_eq!(s, json!({"cwd": "/w", "args": ["/w/a.dart"]}));
        assert!(frame(&json!({"a": 1})).starts_with(b"Content-Length: 7\r\n\r\n"));
        let failed = json!({"message": "evaluate", "body": {"error": {"format": "Bad: {message}", "variables": {"message": "no x"}}}});
        assert_eq!(error_text(&failed), "Bad: no x");
    }
}
