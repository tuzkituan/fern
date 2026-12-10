//! Tasks: build, test and run commands found in the workspace (Cargo,
//! package.json, pubspec.yaml, Makefile, .vscode/tasks.json), and problem
//! matchers that turn their output into entries in Problems.

use crate::lsp::Diag;
use regex::Regex;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Group {
    Build,
    Test,
    Other,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Task {
    pub label: String,
    /// A shell command line, run with `sh -c` in the workspace.
    pub command: String,
    pub group: Group,
    /// The task Ctrl+Shift+B runs.
    pub default: bool,
}

fn task(label: &str, command: &str, group: Group, default: bool) -> Task {
    Task { label: label.into(), command: command.into(), group, default }
}

/// Every task the workspace offers, tasks.json first.
pub fn detect(root: &Path) -> Vec<Task> {
    let read = |name: &str| std::fs::read_to_string(root.join(name)).ok();
    let mut out = Vec::new();
    if let Some(json) = read(".vscode/tasks.json") {
        out.extend(from_tasks_json(&json));
    }
    if root.join("Cargo.toml").exists() {
        out.extend([
            task("cargo build", "cargo build", Group::Build, true),
            task("cargo check", "cargo check", Group::Build, false),
            task("cargo clippy", "cargo clippy", Group::Build, false),
            task("cargo test", "cargo test", Group::Test, false),
            task("cargo run", "cargo run", Group::Other, false),
        ]);
    }
    if let Some(json) = read("package.json") {
        out.extend(from_package_json(&json));
    }
    if root.join("pubspec.yaml").exists() {
        out.extend([
            task("flutter build apk", "flutter build apk", Group::Build, true),
            task("flutter analyze", "flutter analyze", Group::Build, false),
            task("flutter test", "flutter test", Group::Test, false),
            task("flutter run", "flutter run", Group::Other, false),
        ]);
    }
    if let Some(make) = read("Makefile").or_else(|| read("makefile")) {
        out.extend(from_makefile(&make));
    }
    // One default build task: the first one marked so.
    let mut seen = false;
    for t in &mut out {
        if t.default {
            t.default = !seen;
            seen = true;
        }
    }
    out
}

fn from_package_json(json: &str) -> Vec<Task> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else { return Vec::new() };
    let Some(scripts) = v.get("scripts").and_then(|s| s.as_object()) else { return Vec::new() };
    scripts
        .keys()
        .map(|name| {
            let group = match name.as_str() {
                "build" => Group::Build,
                "test" => Group::Test,
                _ => Group::Other,
            };
            task(&format!("bun run {name}"), &format!("bun run {name}"), group, name == "build")
        })
        .collect()
}

fn from_makefile(make: &str) -> Vec<Task> {
    static TARGET: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([A-Za-z0-9][A-Za-z0-9_.-]*)\s*:([^=]|$)").unwrap());
    let mut out: Vec<Task> = Vec::new();
    for line in make.lines() {
        if let Some(c) = TARGET.captures(line) {
            let name = &c[1];
            if !out.iter().any(|t| t.label == format!("make {name}")) {
                let group = if name == "test" || name == "check" { Group::Test } else { Group::Build };
                out.push(task(&format!("make {name}"), &format!("make {name}"), group, out.is_empty()));
            }
        }
    }
    out
}

/// `.vscode/tasks.json` (JSON with comments): its shell and process tasks.
fn from_tasks_json(text: &str) -> Vec<Task> {
    let json: String = text
        .lines()
        .map(|l| match l.trim_start().starts_with("//") {
            true => "",
            false => l,
        })
        .collect::<Vec<_>>()
        .join("\n");
    // Trailing commas are common in these files.
    static TRAILING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r",(\s*[\]}])").unwrap());
    let json = TRAILING.replace_all(&json, "$1");
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&json) else { return Vec::new() };
    let Some(tasks) = v.get("tasks").and_then(|t| t.as_array()) else { return Vec::new() };
    tasks
        .iter()
        .filter_map(|t| {
            let kind = t.get("type").and_then(|k| k.as_str()).unwrap_or("shell");
            if kind != "shell" && kind != "process" {
                return None;
            }
            let mut command = t.get("command")?.as_str()?.to_string();
            for a in t.get("args").and_then(|a| a.as_array()).into_iter().flatten() {
                if let Some(a) = a.as_str() {
                    command.push(' ');
                    command.push_str(&shell_quote(a));
                }
            }
            let label = t.get("label").and_then(|l| l.as_str()).unwrap_or(&command).to_string();
            let (group, default) = match t.get("group") {
                Some(serde_json::Value::String(g)) => (g.as_str(), false),
                Some(g) => (
                    g.get("kind").and_then(|k| k.as_str()).unwrap_or(""),
                    g.get("isDefault").and_then(|d| d.as_bool()).unwrap_or(false),
                ),
                None => ("", false),
            };
            let group = match group {
                "build" => Group::Build,
                "test" => Group::Test,
                _ => Group::Other,
            };
            Some(Task { label, command, group, default: default && group == Group::Build })
        })
        .collect()
}

fn shell_quote(s: &str) -> String {
    if s.chars().all(|c| c.is_ascii_alphanumeric() || "-_./=:@%+,".contains(c)) {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

/// Removes ANSI escape sequences (colors, cursor moves).
pub fn strip_ansi(s: &str) -> String {
    static ANSI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\x1b(\[[0-9;?]*[ -/]*[@-~]|\][^\x07\x1b]*(\x07|\x1b\\)|[@-Z\\-_])").unwrap());
    ANSI.replace_all(s, "").into_owned()
}

fn diag(line: u32, col: u32, severity: &str, message: &str) -> Diag {
    let severity = match severity.to_ascii_lowercase().as_str() {
        "error" | "fatal error" => 1,
        "warning" => 2,
        _ => 3,
    };
    let (l, c) = (line.saturating_sub(1), col.saturating_sub(1));
    Diag { range: [l, c, l, c], severity, message: message.trim().to_string(), utf8: true, raw: serde_json::Value::Null, server: "task".into() }
}

/// Problems in a task's output: rustc/cargo, gcc/clang, tsc, eslint
/// (compact), dart and flutter. Relative paths are taken from `cwd`.
pub fn problems(output: &str, cwd: &Path) -> Vec<(PathBuf, Diag)> {
    static RUST_HEAD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(error|warning)(\[\w+\])?: (.*)$").unwrap());
    static RUST_AT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*--> (.+?):(\d+):(\d+)\s*$").unwrap());
    static GCC: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^(.+?):(\d+):(\d+):\s*(fatal error|error|warning|note|info)\s*:?\s*(.*)$").unwrap());
    static TSC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(.+?)\((\d+),(\d+)\): (error|warning) (.*)$").unwrap());
    static ESLINT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(.+?): line (\d+), col (\d+), (Error|Warning) - (.*)$").unwrap());
    static DART: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(error|warning|info) • (.+?) • (.+?):(\d+):(\d+)").unwrap());

    let path = |p: &str| {
        let p = Path::new(p.trim());
        if p.is_absolute() { p.to_path_buf() } else { cwd.join(p) }
    };
    let num = |s: &str| s.parse::<u32>().unwrap_or(1);
    let mut out = Vec::new();
    let mut pending: Option<(String, String)> = None;
    for line in strip_ansi(output).lines() {
        if let Some(c) = RUST_HEAD.captures(line) {
            pending = Some((c[1].to_string(), c[3].to_string()));
            continue;
        }
        if let Some(c) = RUST_AT.captures(line) {
            if let Some((sev, msg)) = pending.take() {
                out.push((path(&c[1]), diag(num(&c[2]), num(&c[3]), &sev, &msg)));
            }
            continue;
        }
        let found = if let Some(c) = GCC.captures(line) {
            Some((c[1].to_string(), num(&c[2]), num(&c[3]), c[4].to_string(), c[5].to_string()))
        } else if let Some(c) = TSC.captures(line) {
            Some((c[1].to_string(), num(&c[2]), num(&c[3]), c[4].to_string(), c[5].to_string()))
        } else if let Some(c) = ESLINT.captures(line) {
            Some((c[1].to_string(), num(&c[2]), num(&c[3]), c[4].to_string(), c[5].to_string()))
        } else {
            DART.captures(line).map(|c| (c[3].to_string(), num(&c[4]), num(&c[5]), c[1].to_string(), c[2].to_string()))
        };
        if let Some((file, l, col, sev, msg)) = found {
            // Skip "note:" lines and URLs that look like file:line:col.
            if !sev.eq_ignore_ascii_case("note") && !file.contains("://") {
                out.push((path(&file), diag(l, col, &sev, &msg)));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_compiler_output() {
        let out = "\x1b[1m\x1b[31merror[E0308]\x1b[0m: mismatched types\n  --> src/lib.rs:3:5\n   |\nwarning: unused variable: `x`\n --> src/main.rs:10:9\nwarning: `demo` (lib) generated 1 warning\nmain.c:4:2: error: expected ';'\nsrc/a.ts(7,3): error TS2322: Type 'string' is not assignable\n  error • Undefined name 'foo' • lib/main.dart:12:5 • undefined_identifier\n";
        let p = problems(out, Path::new("/w"));
        let got: Vec<(String, u32, u8, &str)> =
            p.iter().map(|(f, d)| (f.to_string_lossy().into_owned(), d.range[0], d.severity, d.message.as_str())).collect();
        assert_eq!(
            got,
            [
                ("/w/src/lib.rs".into(), 2, 1, "mismatched types"),
                ("/w/src/main.rs".into(), 9, 2, "unused variable: `x`"),
                ("/w/main.c".into(), 3, 1, "expected ';'"),
                ("/w/src/a.ts".into(), 6, 1, "TS2322: Type 'string' is not assignable"),
                ("/w/lib/main.dart".into(), 11, 1, "Undefined name 'foo'"),
            ]
        );
    }

    #[test]
    fn reads_task_sources() {
        let tj = "{\n // comment\n \"version\": \"2.0.0\",\n \"tasks\": [\n  {\"label\": \"lint\", \"type\": \"shell\", \"command\": \"eslint\", \"args\": [\"src\", \"a b\"], \"group\": {\"kind\": \"build\", \"isDefault\": true}},\n ]\n}";
        assert_eq!(from_tasks_json(tj), [task("lint", "eslint src 'a b'", Group::Build, true)]);
        let pj = r#"{"scripts": {"build": "vite build", "dev": "vite"}}"#;
        assert_eq!(from_package_json(pj)[0], task("bun run build", "bun run build", Group::Build, true));
        let mk = "CC := gcc\n.PHONY: all\nall: main\n\nmain: main.o\n\t$(CC) -o main main.o\ntest:\n";
        let labels: Vec<String> = from_makefile(mk).into_iter().map(|t| t.label).collect();
        assert_eq!(labels, ["make all", "make main", "make test"]);
    }
}
