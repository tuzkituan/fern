//! A project's `.vscode/settings.json`, the settings a team keeps in its
//! repository: the ones Fern has, laid over the user's for that project's
//! files. Nothing is written back to the user's settings.

use crate::settings::Settings;
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;

/// The editor settings one scope (the whole project, or one language) sets.
#[derive(Clone, Debug, Default, PartialEq)]
struct Scope {
    tab_size: Option<u32>,
    insert_spaces: Option<bool>,
    format_on_save: Option<bool>,
    code_actions_on_save: Option<Vec<String>>,
    trim_trailing_whitespace: Option<bool>,
    insert_final_newline: Option<bool>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProjectSettings {
    all: Scope,
    /// `"[typescript]": {...}` blocks, by language id.
    languages: HashMap<String, Scope>,
}

/// `editor.codeActionsOnSave`: an object of kind to "explicit", "always" or
/// true (on) and "never" or false (off), or a list of kinds.
fn action_kinds(v: &Value) -> Option<Vec<String>> {
    match v {
        Value::Array(a) => Some(a.iter().filter_map(|k| k.as_str().map(String::from)).collect()),
        Value::Object(o) => Some(
            o.iter()
                .filter(|(_, on)| matches!(on, Value::Bool(true)) || matches!(on.as_str(), Some("explicit" | "always")))
                .map(|(k, _)| k.clone())
                .collect(),
        ),
        _ => None,
    }
}

fn scope(o: &serde_json::Map<String, Value>) -> Scope {
    Scope {
        tab_size: o.get("editor.tabSize").and_then(Value::as_u64).map(|n| n as u32),
        insert_spaces: o.get("editor.insertSpaces").and_then(Value::as_bool),
        format_on_save: o.get("editor.formatOnSave").and_then(Value::as_bool),
        code_actions_on_save: o.get("editor.codeActionsOnSave").and_then(action_kinds),
        trim_trailing_whitespace: o.get("files.trimTrailingWhitespace").and_then(Value::as_bool),
        insert_final_newline: o.get("files.insertFinalNewline").and_then(Value::as_bool),
    }
}

pub fn parse(text: &str) -> ProjectSettings {
    let Some(Value::Object(o)) = crate::dap::parse_jsonc(text) else { return ProjectSettings::default() };
    let mut languages = HashMap::new();
    for (key, v) in &o {
        // "[typescript]" or "[typescript][javascript]".
        if key.starts_with('[')
            && let Value::Object(inner) = v
        {
            for lang in key.trim_matches(|c| c == '[' || c == ']').split("][") {
                languages.insert(lang.to_string(), scope(inner));
            }
        }
    }
    ProjectSettings { all: scope(&o), languages }
}

pub fn load(root: &Path) -> ProjectSettings {
    std::fs::read_to_string(root.join(".vscode/settings.json")).map(|t| parse(&t)).unwrap_or_default()
}

impl ProjectSettings {
    /// The user's settings with this project's laid over them, for a file in
    /// `lang` (an LSP language id).
    pub fn apply(&self, user: &Settings, lang: &str) -> Settings {
        let mut s = user.clone();
        for sc in [Some(&self.all), self.languages.get(lang)].into_iter().flatten() {
            if let Some(v) = sc.tab_size {
                s.tab_width = v;
            }
            if let Some(v) = sc.insert_spaces {
                s.insert_spaces = v;
            }
            if let Some(v) = sc.format_on_save {
                s.format_on_save = v;
            }
            if let Some(v) = &sc.code_actions_on_save {
                s.code_actions_on_save = v.clone();
            }
            if let Some(v) = sc.trim_trailing_whitespace {
                s.trim_trailing_whitespace = v;
            }
            if let Some(v) = sc.insert_final_newline {
                s.insert_final_newline = v;
            }
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lays_project_settings_over_the_users() {
        let p = parse(
            r#"{
                // comments and trailing commas, as VS Code allows
                "editor.codeActionsOnSave": {
                    "source.addMissingImports": "explicit",
                    "source.fixAll.eslint": true,
                    "source.organizeImports": "never",
                },
                "editor.formatOnSave": true,
                "editor.tabSize": 2,
                "[yaml][markdown]": { "editor.tabSize": 4, "editor.insertSpaces": false },
            }"#,
        );
        let user = Settings { tab_width: 8, format_on_save: false, ..Settings::default() };
        let ts = p.apply(&user, "typescript");
        assert_eq!((ts.tab_width, ts.format_on_save), (2, true));
        let mut kinds = ts.code_actions_on_save.clone();
        kinds.sort();
        assert_eq!(kinds, ["source.addMissingImports", "source.fixAll.eslint"]);
        let yaml = p.apply(&user, "yaml");
        assert_eq!((yaml.tab_width, yaml.insert_spaces), (4, false));
        assert_eq!(p.apply(&user, "markdown").tab_width, 4);
        // Unset keys keep the user's value.
        assert_eq!(ts.insert_spaces, user.insert_spaces);
        assert_eq!(action_kinds(&serde_json::json!(["source.fixAll"])), Some(vec!["source.fixAll".to_string()]));
        assert_eq!(parse("not json"), ProjectSettings::default());
    }
}
