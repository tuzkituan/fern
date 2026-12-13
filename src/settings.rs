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
    /// Interface font; empty follows the system.
    pub app_font: String,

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
    /// Reference counts above functions and types.
    pub code_lens: bool,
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

    /// Labels language servers put at line ends (Dart's "// Padding").
    #[serde(alias = "closing_labels")]
    pub line_labels: bool,
    /// Saving a file reloads the running program, when its runner can
    /// (Flutter hot reload).
    pub reload_on_save: bool,
    /// Color swatches in the gutter (VS Code's color decorators).
    pub color_swatches: bool,
    /// Extensions switched off in the Extensions view.
    pub disabled_extensions: Vec<String>,

    /// Your own language server command per LSP language id; it replaces
    /// the extension's primary server for that language.
    pub lsp: BTreeMap<String, Vec<String>>,
}

/// What `lsp` held by default before extensions: such entries are dropped
/// on load, so the extensions' servers (and their options) apply.
const OLD_LSP_DEFAULTS: [(&str, &[&str]); 7] = [
    ("rust", &["rust-analyzer"]),
    ("python", &["pyright-langserver", "--stdio"]),
    ("javascript", &["typescript-language-server", "--stdio"]),
    ("typescript", &["typescript-language-server", "--stdio"]),
    ("c", &["clangd"]),
    ("cpp", &["clangd"]),
    ("go", &["gopls"]),
];

impl Default for Settings {
    fn default() -> Self {
        Settings {
            theme: "system".into(),
            editor_scheme_light: "Adwaita".into(),
            editor_scheme_dark: "fern-dark".into(),
            app_font: "Noto Sans 10".into(),
            font: CODE_FONT.into(),
            tab_width: 4,
            insert_spaces: true,
            word_wrap: false,
            minimap: false,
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
            code_lens: true,
            inline_blame: true,
            preview_tabs: true,
            auto_save: "off".into(),
            auto_save_delay_ms: 1000,
            format_on_save: true,
            trim_trailing_whitespace: false,
            insert_final_newline: false,
            exclude: vec![".git".into(), ".svn".into(), ".hg".into(), ".DS_Store".into()],
            restore_session: true,
            terminal_font: CODE_FONT.into(),
            terminal_shell: String::new(),
            terminal_scrollback: 10_000,
            line_labels: true,
            reload_on_save: true,
            disabled_extensions: Vec::new(),
            color_swatches: true,
            lsp: BTreeMap::new(),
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
                for (lang, cmd) in OLD_LSP_DEFAULTS {
                    if s.lsp.get(lang).is_some_and(|c| c == cmd) {
                        s.lsp.remove(lang);
                    }
                }
                // The old default dark scheme follows the new one.
                if s.editor_scheme_dark == "Adwaita-dark" {
                    s.editor_scheme_dark = "fern-dark".into();
                }
                // The old default font follows the new one.
                for f in [&mut s.font, &mut s.terminal_font] {
                    if f == "Monospace 11" {
                        *f = CODE_FONT.into();
                    }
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
        assert!(!s.minimap);
    }
}

/// Default font for code and the terminal.
const CODE_FONT: &str = "DejaVu Sans Mono 11";

thread_local! {
    static SYSTEM_FONT: String = gtk::Settings::default()
        .and_then(|s| s.gtk_font_name())
        .map(|f| f.to_string())
        .unwrap_or_else(|| "Sans 11".into());
}

/// The interface font the desktop set, read before Fern changes it.
pub fn system_font() -> String {
    SYSTEM_FONT.with(|f| f.clone())
}

/// Sets the interface font; empty goes back to the system's.
pub fn apply_app_font(font: &str) {
    let system = system_font();
    if let Some(gs) = gtk::Settings::default() {
        let want = if font.is_empty() { system } else { font.to_string() };
        if gs.gtk_font_name().as_deref() != Some(want.as_str()) {
            gs.set_gtk_font_name(Some(&want));
        }
    }
}
