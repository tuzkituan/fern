//! Declarative extensions: a folder with an `extension.toml` and snippet
//! files, no code. They say which language servers serve which languages,
//! where to find them (project-local first), how to install them, and
//! which snippets a language has. Fern ships its own in `extensions/`;
//! folders in `~/.config/fern/extensions/` add more, or replace a built-in
//! one with the same name.

use serde::Deserialize;
use gtk::gio::prelude::FileExt;
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Deserialize, Default, Clone, Debug)]
#[serde(default)]
pub struct Extension {
    pub name: String,
    pub description: String,
    pub language_server: Vec<ServerSpec>,
    pub formatter: Vec<FormatterSpec>,
    pub runner: Vec<RunnerSpec>,
    /// Devices for projects whose runner has none (native Android).
    pub devices: Option<DeviceList>,
    pub command: Vec<CommandSpec>,
    pub log: Vec<LogSpec>,
    pub color: Vec<ColorSpec>,
    pub debugger: Vec<DebuggerSpec>,
    pub snippets: Vec<SnippetFile>,
    pub file_type: Vec<FileTypeSpec>,
    pub test: Vec<TestSpec>,
    /// Where it was loaded from (None for a built-in).
    #[serde(skip)]
    pub dir: Option<PathBuf>,
    #[serde(skip)]
    pub loaded_snippets: Vec<Snippet>,
}

/// Files that take a language their names do not tell (`.env` as shell).
#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct FileTypeSpec {
    /// A GtkSourceView language id.
    pub language: String,
    /// File names, with one `*` allowed: `.env.*`, `Dockerfile.*`.
    pub patterns: Vec<String>,
}

/// Tests in a file, each with a play mark that runs or debugs it.
#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct TestSpec {
    pub name: String,
    pub languages: Vec<String>,
    /// File names, with one `*` allowed: `*.spec.ts`.
    pub files: Vec<String>,
    pub activation: Vec<String>,
    /// A regex run on each line; its `name` group is the test's title
    /// (or the first of `name2`, `name3`... that matched, for alternatives).
    pub pattern: String,
    /// Runs one test: `{file}` is the path, `{name}` the title as a regex.
    pub command: Vec<String>,
    /// Debugs a test as a launch configuration of this type whose `command`
    /// is `command` as a shell line (node-terminal for js-debug).
    pub debug_type: String,
}

#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct ServerSpec {
    pub name: String,
    /// LSP language ids it serves.
    pub languages: Vec<String>,
    pub command: Vec<String>,
    /// Project-relative programs tried before `command[0]` on PATH, e.g.
    /// `node_modules/.bin/typescript-language-server`.
    pub local: Vec<String>,
    /// Files that mark a project root for this server.
    pub root_markers: Vec<String>,
    /// Shell command that installs the server, offered when it is missing.
    pub install: String,
    /// The server only starts in projects that have one of these: a file
    /// name (with `*` allowed) or `package.json#<dependency>`.
    pub activation: Vec<String>,
    /// Primary servers answer hover, definition, rename and formatting; the
    /// others add problems, completions and fixes beside them.
    pub primary: bool,
    pub initialization_options: Value,
    /// Answers to `workspace/configuration`, by section.
    pub settings: Value,
    /// Labels a server sends for line ends (Dart's closing labels).
    pub line_labels: Option<LineLabels>,
    /// Starts when a folder with one of its root markers opens, not only
    /// with a file, so Problems lists the whole project (Dart).
    pub with_folder: bool,
}

/// Where in a server notification the line labels are, as JSON paths.
#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct LineLabels {
    pub notification: String,
    /// The list of labels in the params, e.g. "labels".
    pub list: String,
    /// In each label: its 0-based line ("range.end.line") and text.
    pub line: String,
    pub text: String,
    pub prefix: String,
}

/// How to run a project (F5): a command in a terminal, the keys it takes,
/// and where its device list comes from.
#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct RunnerSpec {
    pub name: String,
    pub activation: Vec<String>,
    /// `{device}` stands for the chosen device's id.
    pub command: Vec<String>,
    /// Text typed into the running program for these.
    pub reload: String,
    pub restart: String,
    pub stop: String,
    /// Saving a file of these languages reloads.
    pub reload_on_save: Vec<String>,
    pub devices: Option<DeviceList>,
}

/// A debug adapter (DAP) and how to launch a program with it (F5).
#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct DebuggerSpec {
    pub name: String,
    /// The `type` of matching `.vscode/launch.json` configurations.
    #[serde(rename = "type")]
    pub kind: String,
    /// Other launch.json types the adapter runs (js-debug: "node-terminal").
    pub types: Vec<String>,
    /// For a launch.json type the adapter cannot take as it is, the
    /// arguments to send instead; `${config:key}` is the configuration's
    /// value (js-debug runs node-terminal's `command` as a pwa-node launch).
    pub adapt: std::collections::BTreeMap<String, Value>,
    pub activation: Vec<String>,
    pub command: Vec<String>,
    /// Asks for a device first; `${device}` in the arguments is its id.
    pub device: bool,
    /// Launch arguments; `${workspaceFolder}`, `${file}` and `${device}`
    /// are filled in. A launch.json configuration of this type wins.
    pub arguments: Value,
    /// Custom requests for reload and restart (Flutter's hotReload).
    pub reload_request: String,
    pub restart_request: String,
    pub reload_on_save: Vec<String>,
    /// "tcp": the adapter serves DAP on `${port}` (js-debug); else stdio.
    pub connect: String,
    /// A file the adapter needs; when missing, `install` is offered.
    /// `${home}` works here and in `command`.
    pub requires: String,
    pub install: String,
}

/// A color literal format, for swatches: a regex with named groups (see
/// colors.rs) and how to write a color back.
#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct ColorSpec {
    pub languages: Vec<String>,
    pub pattern: String,
    pub write: String,
    /// Used instead of `write` for colors that are not opaque.
    pub write_alpha: String,
    /// For a `name` group: name to `#rrggbb`.
    pub names: std::collections::HashMap<String, String>,
}

/// A palette command: a shell script run in a task terminal, with
/// `{device}` and `{root}` filled in.
#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct CommandSpec {
    pub title: String,
    pub activation: Vec<String>,
    /// Asks for a device first when none is picked.
    pub device: bool,
    pub run: String,
}

/// A stream of log lines for the Logs panel (logcat).
#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct LogSpec {
    pub name: String,
    pub activation: Vec<String>,
    pub device: bool,
    pub command: Vec<String>,
    /// A regex whose first group is a line's level, one of `levels`
    /// (lowest first), for the level filter and colors.
    pub level_pattern: String,
    pub levels: Vec<String>,
}

/// A command listing devices, and how to read its output: JSON fields, or
/// a regex with `id`, `name` and `detail` groups over each line.
#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct DeviceList {
    pub activation: Vec<String>,
    pub pattern: String,
    pub command: Vec<String>,
    pub id: String,
    pub name: String,
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub detail: String,
}

/// A JSON value by dotted path ("range.end.line").
pub fn json_path<'a>(v: &'a Value, path: &str) -> &'a Value {
    path.split('.').filter(|p| !p.is_empty()).fold(v, |v, p| &v[p])
}

fn json_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// Devices from a device command's output (text before the JSON is skipped).
pub fn parse_devices(output: &str, spec: &DeviceList) -> Vec<Device> {
    if !spec.pattern.is_empty() {
        let Ok(re) = regex::Regex::new(&spec.pattern) else { return Vec::new() };
        let group = |c: &regex::Captures, n: &str| c.name(n).map_or(String::new(), |m| m.as_str().replace('_', " "));
        return output
            .lines()
            .filter_map(|l| re.captures(l))
            .map(|c| {
                let id = group(&c, "id");
                let name = group(&c, "name");
                Device { name: if name.is_empty() { id.clone() } else { name }, id, detail: group(&c, "detail") }
            })
            .filter(|d| !d.id.is_empty())
            .collect();
    }
    let start = output.find('[').unwrap_or(0);
    let Ok(Value::Array(list)) = serde_json::from_str::<Value>(&output[start..]) else { return Vec::new() };
    list.iter()
        .filter(|d| d["isSupported"].as_bool() != Some(false))
        .filter_map(|d| {
            let id = json_text(json_path(d, &spec.id));
            (!id.is_empty()).then(|| Device { id, name: json_text(json_path(d, &spec.name)), detail: json_text(json_path(d, &spec.detail)) })
        })
        .collect()
}

/// The labels in a notification, as (line, text).
pub fn line_labels(spec: &LineLabels, params: &Value) -> Vec<(i32, String)> {
    json_path(params, &spec.list)
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|l| {
                    let line = json_path(l, &spec.line).as_u64()? as i32;
                    Some((line, format!("{}{}", spec.prefix, json_text(json_path(l, &spec.text)))))
                })
                .collect()
        })
        .unwrap_or_default()
}

impl Default for ServerSpec {
    fn default() -> Self {
        ServerSpec {
            name: String::new(),
            languages: Vec::new(),
            command: Vec::new(),
            local: Vec::new(),
            root_markers: Vec::new(),
            install: String::new(),
            activation: Vec::new(),
            primary: true,
            initialization_options: Value::Null,
            settings: Value::Null,
            line_labels: None,
            with_folder: false,
        }
    }
}

/// A program that formats a file: the text on stdin, formatted on stdout.
#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct FormatterSpec {
    pub name: String,
    pub languages: Vec<String>,
    /// `{file}` stands for the file's path (for the formatter's config).
    pub command: Vec<String>,
    pub local: Vec<String>,
    pub activation: Vec<String>,
}

#[derive(Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct SnippetFile {
    pub languages: Vec<String>,
    pub path: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Snippet {
    pub languages: Vec<String>,
    pub prefix: String,
    pub name: String,
    pub description: String,
    /// GtkSourceView / VS Code snippet syntax ($1, ${1:name}, $0).
    pub body: String,
}

/// Built-in extensions: (manifest, snippet files by path).
const BUILTIN: &[(&str, &[(&str, &str)])] = &[
    (include_str!("../extensions/core/extension.toml"), &[]),
    (
        include_str!("../extensions/dart/extension.toml"),
        &[("snippets/flutter.json", include_str!("../extensions/dart/snippets/flutter.json"))],
    ),
    (
        include_str!("../extensions/typescript/extension.toml"),
        &[("snippets/react.json", include_str!("../extensions/typescript/snippets/react.json"))],
    ),
    (include_str!("../extensions/web/extension.toml"), &[]),
    (include_str!("../extensions/tailwind/extension.toml"), &[]),
    (include_str!("../extensions/eslint/extension.toml"), &[]),
    (include_str!("../extensions/prettier/extension.toml"), &[]),
    (include_str!("../extensions/biome/extension.toml"), &[]),
    (include_str!("../extensions/android/extension.toml"), &[]),
];

/// Parses VS Code snippet JSON: `{ name: { prefix, body, description } }`,
/// where prefix and body may be strings or lists of strings.
pub fn parse_snippets(json: &str, languages: &[String]) -> Vec<Snippet> {
    let Ok(Value::Object(map)) = serde_json::from_str::<Value>(json) else { return Vec::new() };
    let lines = |v: &Value| match v {
        Value::Array(a) => a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n"),
        Value::String(s) => s.clone(),
        _ => String::new(),
    };
    let mut out = Vec::new();
    for (name, s) in map {
        let body = lines(&s["body"]);
        let prefixes: Vec<String> = match &s["prefix"] {
            Value::Array(a) => a.iter().filter_map(Value::as_str).map(String::from).collect(),
            Value::String(p) => vec![p.clone()],
            _ => Vec::new(),
        };
        for prefix in prefixes {
            out.push(Snippet {
                languages: languages.to_vec(),
                prefix,
                name: name.clone(),
                description: s["description"].as_str().unwrap_or(&name).to_string(),
                body: body.clone(),
            });
        }
    }
    out
}

fn parse(manifest: &str, read: impl Fn(&str) -> Option<String>) -> Result<Extension, String> {
    let mut ext: Extension = toml::from_str(manifest).map_err(|e| e.message().to_string())?;
    for f in &ext.snippets {
        if let Some(json) = read(&f.path) {
            ext.loaded_snippets.extend(parse_snippets(&json, &f.languages));
        }
    }
    Ok(ext)
}

pub fn user_dir() -> PathBuf {
    gtk::glib::user_config_dir().join("fern").join("extensions")
}

/// All extensions: the built-in ones, then the user's (which replace a
/// built-in of the same name). Errors name the folder that failed.
fn builtins() -> Vec<Extension> {
    BUILTIN.iter().filter_map(|(m, files)| parse(m, |p| files.iter().find(|(name, _)| *name == p).map(|(_, s)| s.to_string())).ok()).collect()
}

#[cfg(test)]
pub fn load_builtins_for_tests() -> (Vec<Extension>, Vec<String>) {
    (builtins(), Vec::new())
}

pub fn load() -> (Vec<Extension>, Vec<String>) {
    let mut list = builtins();
    let mut errors = Vec::new();
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(user_dir())
        .map(|r| r.flatten().map(|e| e.path()).filter(|p| p.join("extension.toml").is_file()).collect())
        .unwrap_or_default();
    dirs.sort();
    for dir in dirs {
        let Ok(manifest) = std::fs::read_to_string(dir.join("extension.toml")) else { continue };
        match parse(&manifest, |p| std::fs::read_to_string(dir.join(p)).ok()) {
            Ok(mut ext) => {
                if ext.name.is_empty() {
                    ext.name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                }
                ext.dir = Some(dir);
                list.retain(|e| e.name != ext.name);
                list.push(ext);
            }
            Err(e) => errors.push(format!("{}: {e}", dir.display())),
        }
    }
    (list, errors)
}

/// A server ready to start for one file.
#[derive(Clone, Debug, PartialEq)]
pub struct Resolved {
    pub spec: ServerSpec,
    /// The command with its program resolved, or None when it is missing.
    pub argv: Option<Vec<String>>,
}

/// The folders from the file's up to the project root (inclusive): where
/// project-local tools and activation files may live in a monorepo.
fn search_dirs(file: &Path, root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for d in file.parent().unwrap_or(root).ancestors() {
        if !d.starts_with(root) {
            break;
        }
        out.push(d.to_path_buf());
    }
    if out.is_empty() {
        out.push(root.to_path_buf());
    }
    out
}

/// `tailwind.config.*` style matching on one name.
fn glob_match(pattern: &str, name: &str) -> bool {
    match pattern.split_once('*') {
        Some((pre, post)) => name.len() >= pre.len() + post.len() && name.starts_with(pre) && name.ends_with(post),
        None => pattern == name,
    }
}

/// `package.json#dep`: a dependency; `other.file#text`: the file has text.
fn has_dependency(file: &Path, what: &str) -> bool {
    let Ok(text) = std::fs::read_to_string(file) else { return false };
    if file.file_name().is_some_and(|n| n == "package.json") {
        let Ok(v) = serde_json::from_str::<Value>(&text) else { return false };
        ["dependencies", "devDependencies", "peerDependencies"].iter().any(|k| v[k].get(what).is_some())
    } else {
        text.contains(what)
    }
}

/// True when the project has one of `activation`'s markers (or it is empty).
pub fn activated(spec: &ServerSpec, file: &Path, root: &Path) -> bool {
    if spec.activation.is_empty() {
        return true;
    }
    let dirs = search_dirs(file, root);
    spec.activation.iter().any(|a| {
        dirs.iter().any(|d| match a.split_once('#') {
            Some((f, dep)) => has_dependency(&d.join(f), dep),
            None if a.contains('*') => {
                let (dir, name) = a.rsplit_once('/').map_or((d.clone(), a.as_str()), |(dir, n)| (d.join(dir), n));
                std::fs::read_dir(dir).map(|r| r.flatten().any(|e| glob_match(name, &e.file_name().to_string_lossy()))).unwrap_or(false)
            }
            None => d.join(a).exists(),
        })
    })
}

/// The program for `spec`: project-local first, then `find` (a PATH lookup).
pub fn resolve_argv(spec: &ServerSpec, file: &Path, root: &Path, find: impl Fn(&str) -> bool) -> Option<Vec<String>> {
    let first = spec.command.first()?;
    for d in search_dirs(file, root) {
        for l in &spec.local {
            let p = d.join(l);
            if p.is_file() {
                let mut argv = vec![p.to_string_lossy().into_owned()];
                argv.extend(spec.command[1..].iter().cloned());
                return Some(argv);
            }
        }
    }
    find(first).then(|| spec.command.clone())
}

/// The servers for a language in a project, primary first. `custom` is the
/// user's own command for the language (Settings), which replaces the
/// primary server's.
pub fn servers_for(
    exts: &[Extension],
    lang: &str,
    file: &Path,
    root: &Path,
    custom: Option<&Vec<String>>,
    find: impl Fn(&str) -> bool,
) -> Vec<Resolved> {
    let mut out: Vec<Resolved> = Vec::new();
    for ext in exts {
        for spec in &ext.language_server {
            if !spec.languages.iter().any(|l| l == lang) || !activated(spec, file, root) {
                continue;
            }
            // One primary per language: the first one wins.
            if spec.primary && out.iter().any(|r| r.spec.primary) {
                continue;
            }
            let mut spec = spec.clone();
            if spec.primary
                && let Some(cmd) = custom.filter(|c| !c.is_empty()) {
                    spec.command = cmd.clone();
                    spec.local.clear();
                }
            let argv = resolve_argv(&spec, file, root, &find);
            out.push(Resolved { spec, argv });
        }
    }
    if !out.iter().any(|r| r.spec.primary)
        && let Some(cmd) = custom.filter(|c| !c.is_empty()) {
            let spec = ServerSpec { name: cmd[0].clone(), languages: vec![lang.into()], command: cmd.clone(), ..Default::default() };
            let argv = find(&cmd[0]).then(|| cmd.clone());
            out.push(Resolved { spec, argv });
        }
    out.sort_by_key(|r| !r.spec.primary);
    out
}

/// The project's own formatter for a file (Prettier, Biome), with `{file}`
/// filled in, if the project uses one and it can be found.
pub fn formatter_for(exts: &[Extension], lang: &str, file: &Path, root: &Path, find: impl Fn(&str) -> bool) -> Option<(String, Vec<String>)> {
    for f in exts.iter().flat_map(|e| e.formatter.iter()) {
        if !f.languages.iter().any(|l| l == lang) {
            continue;
        }
        let as_server = ServerSpec { command: f.command.clone(), local: f.local.clone(), activation: f.activation.clone(), ..Default::default() };
        if !activated(&as_server, file, root) {
            continue;
        }
        if let Some(argv) = resolve_argv(&as_server, file, root, &find) {
            let path = file.to_string_lossy();
            return Some((f.name.clone(), argv.iter().map(|a| a.replace("{file}", &path)).collect()));
        }
    }
    None
}

/// The runner for a project (F5), if an extension has one for it.
pub fn runner_for(exts: &[Extension], root: &Path) -> Option<RunnerSpec> {
    exts.iter().flat_map(|e| e.runner.iter()).find(|r| {
        let as_server = ServerSpec { activation: r.activation.clone(), ..Default::default() };
        activated(&as_server, &root.join("_"), root)
    }).cloned()
}

fn active_in(activation: &[String], root: &Path) -> bool {
    let spec = ServerSpec { activation: activation.to_vec(), ..Default::default() };
    activated(&spec, &root.join("_"), root)
}

/// Where devices come from: the runner's list, else an extension's own.
pub fn device_list_for(exts: &[Extension], root: &Path) -> Option<DeviceList> {
    runner_for(exts, root)
        .and_then(|r| r.devices)
        .or_else(|| exts.iter().filter_map(|e| e.devices.clone()).find(|d| active_in(&d.activation, root)))
}

/// The debugger for a project (F5), if an extension has one for it.
impl DebuggerSpec {
    /// Whether it runs launch.json configurations of type `t`.
    pub fn runs(&self, t: &str) -> bool {
        self.kind == t || self.types.iter().any(|x| x == t)
    }
}

pub fn debugger_for(exts: &[Extension], root: &Path) -> Option<DebuggerSpec> {
    exts.iter().flat_map(|e| e.debugger.iter()).find(|d| active_in(&d.activation, root)).cloned()
}

/// The palette commands extensions add for this project.
pub fn commands_for(exts: &[Extension], root: &Path) -> Vec<CommandSpec> {
    exts.iter().flat_map(|e| e.command.iter()).filter(|c| active_in(&c.activation, root)).cloned().collect()
}

pub fn logs_for(exts: &[Extension], root: &Path) -> Vec<LogSpec> {
    exts.iter().flat_map(|e| e.log.iter()).filter(|l| active_in(&l.activation, root)).cloned().collect()
}

/// Every root marker the extensions know, for finding a project's folder.
pub fn root_markers(exts: &[Extension]) -> Vec<String> {
    let mut m: Vec<String> = exts.iter().flat_map(|e| e.language_server.iter().flat_map(|s| s.root_markers.clone())).collect();
    m.sort();
    m.dedup();
    m
}

/// The language a file's name asks for, if an extension maps it.
pub fn language_for_name(types: &[FileTypeSpec], name: &str) -> Option<String> {
    types.iter().find(|f| f.patterns.iter().any(|p| glob_match(p, name))).map(|f| f.language.clone())
}

/// The test kind for a file in a project, if any.
pub fn test_for(exts: &[Extension], file: &Path, lang: &str, root: &Path) -> Option<TestSpec> {
    let name = file.file_name()?.to_string_lossy();
    exts.iter()
        .flat_map(|e| e.test.iter())
        .find(|t| t.languages.iter().any(|l| l == lang) && t.files.iter().any(|p| glob_match(p, &name)) && active_in(&t.activation, root))
        .cloned()
}

/// The tests of a text: (line, title) for each line the pattern matches.
pub fn find_tests(spec: &TestSpec, text: &str) -> Vec<(i32, String)> {
    let Ok(re) = regex::Regex::new(&spec.pattern) else { return Vec::new() };
    let names: Vec<&str> = re.capture_names().flatten().filter(|n| n.starts_with("name")).collect();
    text.lines()
        .enumerate()
        .filter_map(|(i, l)| {
            let c = re.captures(l)?;
            Some((i as i32, names.iter().find_map(|n| c.name(n))?.as_str().to_string()))
        })
        .collect()
}

/// A test's command: `{file}` and `{name}` (the title as a regex) filled in.
pub fn test_command(argv: &[String], file: &Path, name: &str) -> Vec<String> {
    let file = file.to_string_lossy();
    let name = regex::escape(name);
    argv.iter().map(|a| a.replace("{file}", &file).replace("{name}", &name)).collect()
}

/// The project folder a file belongs to. A workspace that is a project
/// (it has a marker) is one root for everything in it; a folder of projects
/// gives each file the nearest folder inside it with a marker.
pub fn project_root(file: &Path, workspace: Option<&Path>, markers: &[String]) -> PathBuf {
    let has = |d: &Path| markers.iter().any(|m| d.join(m).exists());
    let parent = file.parent().unwrap_or(Path::new("/"));
    if let Some(ws) = workspace.filter(|ws| file.starts_with(ws)) {
        if has(ws) {
            return ws.to_path_buf();
        }
        return parent.ancestors().take_while(|d| d.starts_with(ws)).find(|d| has(d)).unwrap_or(ws).to_path_buf();
    }
    parent.ancestors().find(|d| has(d)).unwrap_or(parent).to_path_buf()
}

/// Snippets for a language.
#[cfg(test)]
pub fn snippets_for<'a>(exts: &'a [Extension], lang: &str) -> Vec<&'a Snippet> {
    exts.iter().flat_map(|e| e.loaded_snippets.iter()).filter(|s| s.languages.iter().any(|l| l == lang)).collect()
}

thread_local! {
    /// The loaded extensions' snippets, for the completion provider.
    static SNIPPETS: std::cell::RefCell<Vec<Snippet>> = const { std::cell::RefCell::new(Vec::new()) };
    /// Their color formats, compiled, for swatches.
    static COLORS: std::cell::RefCell<Vec<std::rc::Rc<crate::colors::Rule>>> = const { std::cell::RefCell::new(Vec::new()) };
    /// Their file-name to language mappings.
    static FILE_TYPES: std::cell::RefCell<Vec<FileTypeSpec>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Makes these extensions' snippets and color formats the ones in use.
pub fn use_snippets(exts: &[Extension]) {
    let all = exts.iter().flat_map(|e| e.loaded_snippets.iter().cloned()).collect();
    SNIPPETS.with(|s| *s.borrow_mut() = all);
    let colors = exts.iter().flat_map(|e| e.color.iter()).filter_map(crate::colors::compile).map(std::rc::Rc::new).collect();
    COLORS.with(|c| *c.borrow_mut() = colors);
    FILE_TYPES.with(|f| *f.borrow_mut() = exts.iter().flat_map(|e| e.file_type.iter().cloned()).collect());
}

/// The language the loaded extensions give a file name, if any.
pub fn current_language_for_name(name: &str) -> Option<String> {
    FILE_TYPES.with(|f| language_for_name(&f.borrow(), name))
}

/// The color formats for a language.
pub fn color_rules(lang: &str) -> Vec<std::rc::Rc<crate::colors::Rule>> {
    COLORS.with(|c| c.borrow().iter().filter(|r| r.spec.languages.iter().any(|l| l == lang)).cloned().collect())
}

/// Snippets offered for a language.
pub fn current_snippets(lang: &str) -> Vec<Snippet> {
    SNIPPETS.with(|s| s.borrow().iter().filter(|x| x.languages.iter().any(|l| l == lang)).cloned().collect())
}

/// Replaces `${rootUri}`, `${rootPath}` and `${rootName}` in strings.
pub fn expand(v: &Value, root: &Path) -> Value {
    match v {
        Value::String(s) => Value::String(
            s.replace("${rootUri}", &gtk::gio::File::for_path(root).uri())
                .replace("${rootPath}", &root.to_string_lossy())
                .replace("${rootName}", &root.file_name().map(|n| n.to_string_lossy()).unwrap_or_default()),
        ),
        Value::Array(a) => Value::Array(a.iter().map(|x| expand(x, root)).collect()),
        Value::Object(o) => Value::Object(o.iter().map(|(k, x)| (k.clone(), expand(x, root))).collect()),
        other => other.clone(),
    }
}

/// The settings answer for one `workspace/configuration` section
/// ("css" or "tailwindCSS.lint"); no section means all of them.
pub fn settings_section(settings: &Value, section: Option<&str>) -> Value {
    let Some(section) = section.filter(|s| !s.is_empty()) else { return settings.clone() };
    let mut v = settings;
    for part in section.split('.') {
        match v.get(part) {
            Some(x) => v = x,
            None => return Value::Null,
        }
    }
    v.clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exts() -> Vec<Extension> {
        builtins()
    }

    #[test]
    fn builtins_parse_with_snippets() {
        let e = exts();
        assert_eq!(e.len(), BUILTIN.len(), "a built-in manifest failed to parse");
        let dart = e.iter().find(|x| x.name == "dart").unwrap();
        assert_eq!(dart.language_server[0].command, ["dart", "language-server", "--protocol=lsp"]);
        assert_eq!(dart.language_server[0].initialization_options["closingLabels"], true);
        assert_eq!(dart.language_server[0].settings["dart"]["completeFunctionCalls"], true);
        let stful = snippets_for(&e, "dart").into_iter().find(|s| s.prefix == "stful").unwrap();
        assert!(stful.body.contains("createState()"));
        assert!(snippets_for(&e, "typescriptreact").iter().any(|s| s.prefix == "rfc"));
        let nest = e.iter().flat_map(|x| x.debugger.iter()).find(|d| d.name == "NestJS").unwrap();
        assert!(nest.runs("node-terminal") && nest.runs("node") && !nest.runs("dart"));
        assert_eq!(nest.adapt["node-terminal"]["runtimeArgs"][1], "${config:command}");
    }

    #[test]
    fn picks_local_then_path_and_activation() {
        let dir = std::env::temp_dir().join(format!("fern-ext-{}", std::process::id()));
        let app = dir.join("apps/web");
        std::fs::create_dir_all(app.join("src")).unwrap();
        std::fs::create_dir_all(dir.join("node_modules/.bin")).unwrap();
        std::fs::write(dir.join("node_modules/.bin/typescript-language-server"), "").unwrap();
        std::fs::write(app.join("package.json"), r#"{"devDependencies": {"tailwindcss": "4"}}"#).unwrap();
        let file = app.join("src/App.tsx");
        let e = exts();
        let got = servers_for(&e, "typescriptreact", &file, &dir, None, |_| false);
        let names: Vec<&str> = got.iter().map(|r| r.spec.name.as_str()).collect();
        // ESLint is not activated (no config); Tailwind is (dependency).
        assert_eq!(names, ["typescript", "tailwind"]);
        assert_eq!(got[0].spec.command[0], "typescript-language-server");
        // A TypeScript 7 project gets its built-in server instead.
        std::fs::create_dir_all(dir.join("node_modules/typescript/lib")).unwrap();
        std::fs::write(dir.join("node_modules/typescript/lib/getExePath.js"), "").unwrap();
        std::fs::write(dir.join("node_modules/.bin/tsc"), "").unwrap();
        let ts7 = servers_for(&e, "typescriptreact", &file, &dir, None, |_| false);
        assert!(ts7[0].argv.as_ref().unwrap()[0].ends_with("node_modules/.bin/tsc"));
        assert_eq!(ts7[0].argv.as_ref().unwrap()[1], "--lsp");
        assert!(got[0].argv.as_ref().unwrap()[0].ends_with("node_modules/.bin/typescript-language-server"));
        assert_eq!(got[1].argv, None);
        // A custom command replaces the primary server.
        let custom = vec!["my-ts".to_string()];
        let got = servers_for(&e, "typescriptreact", &file, &dir, Some(&custom), |p| p == "my-ts");
        assert_eq!(got[0].argv, Some(custom));
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(glob_match("tailwind.config.*", "tailwind.config.ts"));
        assert!(!glob_match("tailwind.config.*", "tailwind.css"));
    }

    #[test]
    fn formatter_only_in_projects_that_use_it() {
        let dir = std::env::temp_dir().join(format!("fern-fmt-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        let file = dir.join("src/a.ts");
        let e = exts();
        assert_eq!(formatter_for(&e, "typescript", &file, &dir, |_| true), None);
        std::fs::write(dir.join(".prettierrc"), "{}").unwrap();
        let (name, argv) = formatter_for(&e, "typescript", &file, &dir, |p| p == "prettier").unwrap();
        assert_eq!(name, "prettier");
        assert_eq!(argv, ["prettier", "--stdin-filepath", &*file.to_string_lossy()]);
        assert_eq!(formatter_for(&e, "rust", &file, &dir, |_| true), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn dart_runner_devices_and_labels() {
        let e = exts();
        let dir = std::env::temp_dir().join(format!("fern-run-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(runner_for(&e, &dir), None);
        std::fs::write(dir.join("pubspec.yaml"), "dependencies:\n  flutter:\n    sdk: flutter\n").unwrap();
        let r = runner_for(&e, &dir).unwrap();
        assert_eq!(r.command, ["flutter", "run", "-d", "{device}"]);
        assert_eq!((r.reload.as_str(), r.restart.as_str()), ("r", "R"));
        let d = parse_devices(r#"banner [{"name":"Linux","id":"linux","targetPlatform":"linux-x64"},{"name":"Old","id":"x","isSupported":false}]"#, r.devices.as_ref().unwrap());
        assert_eq!(d, [Device { id: "linux".into(), name: "Linux".into(), detail: "linux-x64".into() }]);
        std::fs::remove_dir_all(&dir).unwrap();
        let spec = e.iter().find(|x| x.name == "dart").unwrap().language_server[0].line_labels.clone().unwrap();
        let params = serde_json::json!({"labels": [{"range": {"end": {"line": 13}}, "label": "MaterialApp"}]});
        assert_eq!(line_labels(&spec, &params), [(13, "// MaterialApp".to_string())]);
    }

    #[test]
    fn android_devices_commands_and_logs() {
        let e = exts();
        let dir = std::env::temp_dir().join(format!("fern-android-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("android/app")).unwrap();
        assert!(commands_for(&e, &dir).is_empty());
        std::fs::write(dir.join("android/app/build.gradle.kts"), "").unwrap();
        assert_eq!(commands_for(&e, &dir)[0].title, "Android: Install and Launch APK");
        assert_eq!(logs_for(&e, &dir)[0].name, "Logcat");
        let list = device_list_for(&e, &dir).unwrap();
        let out = "List of devices attached\nemulator-5554          device product:sdk model:sdk_gphone16k_x86_64 device:emu64xa transport_id:1\nR5CT unauthorized usb:1-1 transport_id:2\n";
        assert_eq!(parse_devices(out, &list), [Device { id: "emulator-5554".into(), name: "sdk gphone16k x86 64".into(), detail: "emulator-5554".into() }]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn dart_debuggers() {
        let e = exts();
        let dir = std::env::temp_dir().join(format!("fern-dbg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("pubspec.yaml"), "name: x\n").unwrap();
        let d = debugger_for(&e, &dir).unwrap();
        assert_eq!((d.name.as_str(), d.command[1].as_str(), d.device), ("Dart", "debug_adapter", false));
        std::fs::write(dir.join("pubspec.yaml"), "dependencies:\n  flutter:\n    sdk: flutter\n").unwrap();
        let f = debugger_for(&e, &dir).unwrap();
        assert_eq!((f.name.as_str(), f.device, f.reload_request.as_str()), ("Flutter", true, "hotReload"));
        assert_eq!(f.arguments["deviceId"], "${device}");
        std::fs::write(dir.join("pubspec.yaml"), "").unwrap();
        std::fs::remove_file(dir.join("pubspec.yaml")).unwrap();
        std::fs::write(dir.join("package.json"), "{}").unwrap();
        let n = debugger_for(&e, &dir).unwrap();
        assert_eq!((n.name.as_str(), n.kind.as_str(), n.connect.as_str()), ("Node", "node", "tcp"));
        assert_eq!(n.arguments["type"], "pwa-node");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn new_extension_template_loads() {
        let manifest = include_str!("../data/extension-template.toml").replace("{name}", "mine").replace("{lang}", "kotlin");
        let snippet = r#"{"Example": {"prefix": "mine", "body": ["${1:hello} from mine$0"]}}"#.to_string();
        let e = parse(&manifest, |p| (p == "snippets/mine.json").then(|| snippet.clone())).unwrap();
        assert_eq!(e.name, "mine");
        assert_eq!(e.loaded_snippets.len(), 1);
        assert_eq!(e.loaded_snippets[0].languages, ["kotlin"]);
        assert!(e.language_server.is_empty());
    }

    #[test]
    fn settings_sections_and_expansion() {
        let s = serde_json::json!({"css": {"validate": true}, "workspaceFolder": {"uri": "${rootUri}"}});
        assert_eq!(settings_section(&s, Some("css.validate")), true);
        assert_eq!(settings_section(&s, Some("nope")), Value::Null);
        assert_eq!(settings_section(&s, None), s);
        let x = expand(&s, Path::new("/tmp/proj"));
        assert_eq!(x["workspaceFolder"]["uri"], "file:///tmp/proj");
    }

    #[test]
    fn tests_and_file_types_from_the_builtins() {
        let e = exts();
        let types: Vec<FileTypeSpec> = e.iter().flat_map(|x| x.file_type.iter().cloned()).collect();
        assert_eq!(language_for_name(&types, ".env.staging").as_deref(), Some("sh"));
        assert_eq!(language_for_name(&types, ".env").as_deref(), Some("sh"));
        assert_eq!(language_for_name(&types, "prod.env").as_deref(), Some("sh"));
        assert_eq!(language_for_name(&types, "Dockerfile.dev").as_deref(), Some("docker"));
        assert_eq!(language_for_name(&types, "main.ts"), None);
        let jest = e.iter().flat_map(|x| x.test.iter()).find(|t| t.name == "Jest").unwrap().clone();
        let src = "describe('UsersService', () => {\n  it(\"finds a user (by id)\", async () => {\n  test.only(`works`, () => {});\n  const it2 = 1;\n";
        assert_eq!(
            find_tests(&jest, src),
            [(0, "UsersService".to_string()), (1, "finds a user (by id)".to_string()), (2, "works".to_string())]
        );
        let argv = test_command(&jest.command, Path::new("/p/a.spec.ts"), "finds a user (by id)");
        assert_eq!(argv, ["npx", "jest", "/p/a.spec.ts", "-t", "finds a user \\(by id\\)"]);
    }

    #[test]
    fn project_root_in_a_project_or_a_folder_of_projects() {
        let ws = std::env::temp_dir().join(format!("fern-roots-{}", std::process::id()));
        let svc = ws.join("svc-a");
        std::fs::create_dir_all(svc.join("src/users")).unwrap();
        std::fs::write(svc.join("package.json"), "{}").unwrap();
        let file = svc.join("src/users/users.service.ts");
        let markers = vec!["package.json".to_string(), ".git".to_string()];
        // A folder of projects: the service's own folder.
        assert_eq!(project_root(&file, Some(&ws), &markers), svc);
        // A project: the workspace, even for a nested package.
        std::fs::write(ws.join("package.json"), "{}").unwrap();
        assert_eq!(project_root(&file, Some(&ws), &markers), ws);
        // Outside the workspace: the nearest marker.
        assert_eq!(project_root(&file, Some(Path::new("/nonexistent")), &markers), ws.join("svc-a"));
        let _ = std::fs::remove_dir_all(&ws);
    }
}
