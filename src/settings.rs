use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Deserialize, Serialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Settings {
    // Appearance
    /// "system", "light" or "dark".
    pub theme: String,
    pub editor_scheme_light: String,
    pub editor_scheme_dark: String,

    // Editor
    pub font: String,
    pub tab_width: u32,
    pub insert_spaces: bool,
    pub word_wrap: bool,
    pub minimap: bool,
    pub line_numbers: bool,
    pub highlight_current_line: bool,
    pub bracket_matching: bool,
    /// "none", "trailing" or "all".
    pub render_whitespace: String,
    /// Column of the vertical ruler; 0 hides it.
    pub ruler: u32,
    pub auto_close_brackets: bool,
    pub bracket_pair_colors: bool,
    pub indent_guides: bool,
    pub sticky_scroll: bool,
    pub inlay_hints: bool,
    pub inline_blame: bool,
    /// Single-click opens a tab that the next single-click replaces.
    pub preview_tabs: bool,

    // Files
    /// "off", "after_delay" or "focus_change".
    pub auto_save: String,
    pub auto_save_delay_ms: u32,
    pub format_on_save: bool,
    pub trim_trailing_whitespace: bool,
    pub insert_final_newline: bool,
    /// File and folder names hidden from the explorer, quick open and search.
    pub exclude: Vec<String>,
    pub restore_session: bool,

    // Terminal
    pub terminal_font: String,
    /// Empty means $SHELL.
    pub terminal_shell: String,
    pub terminal_scrollback: u32,

    /// Language servers, keyed by LSP language id.
    pub lsp: BTreeMap<String, Vec<String>>,
}

impl Default for Settings {
    fn default() -> Self {
        let lsp = [
            ("rust", &["rust-analyzer"][..]),
            ("python", &["pyright-langserver", "--stdio"]),
            ("javascript", &["typescript-language-server", "--stdio"]),
            ("typescript", &["typescript-language-server", "--stdio"]),
            ("c", &["clangd"]),
            ("cpp", &["clangd"]),
            ("go", &["gopls"]),
        ];
        Settings {
            theme: "system".into(),
            editor_scheme_light: "Adwaita".into(),
            editor_scheme_dark: "Adwaita-dark".into(),
            font: "Monospace 11".into(),
            tab_width: 4,
            insert_spaces: true,
            word_wrap: false,
            minimap: true,
            line_numbers: true,
            highlight_current_line: true,
            bracket_matching: true,
            render_whitespace: "none".into(),
            ruler: 0,
            auto_close_brackets: true,
            bracket_pair_colors: true,
            indent_guides: true,
            sticky_scroll: true,
            inlay_hints: true,
            inline_blame: true,
            preview_tabs: true,
            auto_save: "off".into(),
            auto_save_delay_ms: 1000,
            format_on_save: false,
            trim_trailing_whitespace: false,
            insert_final_newline: false,
            exclude: vec![".git".into(), ".svn".into(), ".hg".into(), ".DS_Store".into()],
            restore_session: true,
            terminal_font: "Monospace 11".into(),
            terminal_shell: String::new(),
            terminal_scrollback: 10_000,
            lsp: lsp
                .iter()
                .map(|(k, v)| (k.to_string(), v.iter().map(|s| s.to_string()).collect()))
                .collect(),
        }
    }
}

const HEADER: &str = "# Fern settings. Edit here or in the Settings tab (Ctrl+,); saved changes apply right away.\n\n";

impl Settings {
    pub fn path() -> PathBuf {
        gtk::glib::user_config_dir().join("fern").join("settings.toml")
    }

    /// Loads the settings file, writing the defaults first if it is missing.
    /// Returns the settings and a parse error, if any.
    pub fn load() -> (Settings, Option<String>) {
        let path = Self::path();
        if !path.exists() {
            Settings::default().save();
        }
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        match toml::from_str::<Settings>(&text) {
            Ok(mut s) => {
                // Keep default servers for languages the file does not mention.
                for (k, v) in Settings::default().lsp {
                    s.lsp.entry(k).or_insert(v);
                }
                (s, None)
            }
            Err(e) => (Settings::default(), Some(e.message().to_string())),
        }
    }

    pub fn save(&self) {
        let path = Self::path();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(body) = toml::to_string_pretty(self) {
            let _ = std::fs::write(&path, format!("{HEADER}{body}"));
        }
    }

    pub fn is_excluded(&self, name: &str) -> bool {
        self.exclude.iter().any(|e| e == name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_through_toml() {
        let s = Settings::default();
        let text = toml::to_string_pretty(&s).unwrap();
        assert_eq!(toml::from_str::<Settings>(&text).unwrap(), s);
    }

    #[test]
    fn missing_keys_use_defaults() {
        let s: Settings = toml::from_str("tab_width = 2").unwrap();
        assert_eq!(s.tab_width, 2);
        assert!(s.minimap);
    }
}
