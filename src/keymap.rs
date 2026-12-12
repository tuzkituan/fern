//! VS Code's default Linux keybindings, including `Ctrl+K` chords.
//!
//! Keys are matched on the unshifted key of the physical keycode, so
//! `Ctrl+Shift+`` works even though Shift turns ` into ~.

use adw::prelude::*;
use gtk::{gdk, glib};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum When {
    /// Everywhere, including the terminal.
    Global,
    /// Everywhere except a focused terminal, which keeps its own keys.
    NotTerminal,
    /// Only while the text editor has focus.
    Editor,
}

pub struct Binding {
    pub keys: &'static str,
    pub action: &'static str,
    pub when: When,
}

const fn b(keys: &'static str, action: &'static str, when: When) -> Binding {
    Binding { keys, action, when }
}

use When::*;

pub const BINDINGS: &[Binding] = &[
    // Workbench (also reaches past the terminal, as in VS Code)
    b("ctrl+shift+p", "command-palette", Global),
    b("f1", "command-palette", Global),
    b("ctrl+p", "quick-open", Global),
    b("ctrl+`", "toggle-terminal", Global),
    b("ctrl+shift+`", "new-terminal", Global),
    b("ctrl+shift+5", "split-terminal", Global),
    b("f5", "debug-continue", NotTerminal),
    b("f6", "debug-pause", NotTerminal),
    b("f9", "toggle-breakpoint", NotTerminal),
    b("f10", "debug-step-over", NotTerminal),
    b("f11", "debug-step-into", NotTerminal),
    b("shift+f11", "debug-step-out", NotTerminal),
    b("ctrl+shift+d", "show-debug", Global),
    b("ctrl+f5", "run-app", NotTerminal),
    b("shift+f5", "stop-app", NotTerminal),
    b("ctrl+shift+f5", "run-restart", NotTerminal),
    b("ctrl+shift+x", "show-extensions", Global),
    b("ctrl+shift+b", "run-build-task", Global),
    b("ctrl+b", "toggle-sidebar", Global),
    b("ctrl+j", "toggle-panel", Global),
    b("ctrl+shift+e", "show-explorer", Global),
    b("ctrl+shift+f", "show-search", Global),
    b("ctrl+shift+h", "replace-in-files", Global),
    b("ctrl+shift+g", "show-scm", Global),
    b("shift+alt+,", "git-line-changes-previous", Editor),
    b("ctrl+shift+m", "show-problems", Global),
    b("ctrl+=", "zoom-in", Global),
    b("ctrl+shift+=", "zoom-in", Global),
    b("ctrl+-", "zoom-out", Global),
    b("ctrl+0", "zoom-reset", Global),
    // Files and editors
    b("ctrl+n", "new-file", NotTerminal),
    b("ctrl+o", "open-file", NotTerminal),
    b("ctrl+k ctrl+o", "open-folder", NotTerminal),
    b("ctrl+r", "open-recent", NotTerminal),
    b("ctrl+s", "save", NotTerminal),
    b("ctrl+shift+s", "save-as", NotTerminal),
    b("ctrl+k s", "save-all", NotTerminal),
    b("ctrl+k p", "copy-file-path", NotTerminal),
    b("ctrl+k ctrl+shift+c", "copy-relative-file-path", NotTerminal),
    b("ctrl+w", "close-tab", NotTerminal),
    b("ctrl+f4", "close-tab", NotTerminal),
    b("ctrl+k w", "close-all", NotTerminal),
    b("ctrl+shift+t", "reopen-closed", NotTerminal),
    b("ctrl+tab", "next-tab", NotTerminal),
    b("ctrl+shift+tab", "prev-tab", NotTerminal),
    b("ctrl+pagedown", "next-tab", NotTerminal),
    b("ctrl+pageup", "prev-tab", NotTerminal),
    b("alt+1", "tab-1", NotTerminal),
    b("alt+2", "tab-2", NotTerminal),
    b("alt+3", "tab-3", NotTerminal),
    b("alt+4", "tab-4", NotTerminal),
    b("alt+5", "tab-5", NotTerminal),
    b("alt+6", "tab-6", NotTerminal),
    b("alt+7", "tab-7", NotTerminal),
    b("alt+8", "tab-8", NotTerminal),
    b("alt+9", "tab-9", NotTerminal),
    b("ctrl+,", "settings", NotTerminal),
    b("ctrl+\\", "split-editor", NotTerminal),
    b("ctrl+shift+v", "markdown-preview", NotTerminal),
    b("ctrl+k v", "markdown-preview-side", NotTerminal),
    b("ctrl+k z", "zen-mode", NotTerminal),
    b("ctrl+1", "focus-group-1", NotTerminal),
    b("ctrl+2", "focus-group-2", NotTerminal),
    b("ctrl+3", "focus-group-3", NotTerminal),
    b("ctrl+alt+right", "move-editor-right", NotTerminal),
    b("ctrl+alt+left", "move-editor-left", NotTerminal),
    b("ctrl+k ctrl+s", "shortcuts", NotTerminal),
    b("ctrl+k ctrl+t", "color-theme", NotTerminal),
    // Navigation
    b("ctrl+g", "goto-line", NotTerminal),
    b("ctrl+shift+o", "goto-symbol", NotTerminal),
    b("f12", "goto-definition", NotTerminal),
    b("ctrl+alt+-", "nav-back", NotTerminal),
    b("ctrl+shift+-", "nav-forward", NotTerminal),
    b("alt+left", "nav-back", NotTerminal),
    b("alt+right", "nav-forward", NotTerminal),
    b("alt+f12", "peek-definition", Editor),
    b("ctrl+shift+f10", "peek-definition", Editor),
    b("shift+f12", "find-references", Editor),
    b("shift+alt+f12", "find-references", Editor),
    b("shift+alt+h", "call-hierarchy", Editor),
    b("ctrl+t", "workspace-symbols", NotTerminal),
    b("ctrl+.", "quick-fix", Editor),
    b("ctrl+shift+space", "signature-help", Editor),
    b("f8", "next-problem", NotTerminal),
    b("alt+f3", "next-change", Editor),
    b("shift+alt+f3", "prev-change", Editor),
    b("shift+f8", "prev-problem", NotTerminal),
    // Find
    b("ctrl+f", "find", NotTerminal),
    b("ctrl+h", "replace", NotTerminal),
    b("f3", "find-next", NotTerminal),
    b("shift+f3", "find-prev", NotTerminal),
    // Editing (editor focus only)
    b("ctrl+/", "toggle-comment", Editor),
    b("ctrl+k ctrl+c", "add-comment", Editor),
    b("ctrl+k ctrl+u", "remove-comment", Editor),
    b("ctrl+shift+k", "delete-line", Editor),
    b("ctrl+enter", "insert-line-below", Editor),
    b("ctrl+shift+enter", "insert-line-above", Editor),
    b("shift+alt+right", "expand-selection", Editor),
    b("shift+alt+left", "shrink-selection", Editor),
    b("alt+up", "move-line-up", Editor),
    b("alt+down", "move-line-down", Editor),
    b("ctrl+shift+alt+up", "copy-line-up", Editor),
    b("ctrl+shift+alt+down", "copy-line-down", Editor),
    // Multiple cursors
    b("shift+alt+up", "add-cursor-above", Editor),
    b("shift+alt+down", "add-cursor-below", Editor),
    b("ctrl+shift+up", "add-cursor-above", Editor),
    b("ctrl+shift+down", "add-cursor-below", Editor),
    b("ctrl+shift+l", "select-all-matches", Editor),
    b("ctrl+f2", "select-all-matches", Editor),
    b("ctrl+u", "cursor-undo", Editor),
    b("shift+alt+i", "cursors-line-ends", Editor),
    b("ctrl+v", "paste", Editor),
    // Folding
    b("ctrl+shift+[", "fold", Editor),
    b("ctrl+shift+]", "unfold", Editor),
    b("ctrl+k ctrl+0", "fold-all", Editor),
    b("ctrl+k ctrl+j", "unfold-all", Editor),
    b("ctrl+k ctrl+[", "fold-recursive", Editor),
    b("ctrl+k ctrl+]", "unfold-recursive", Editor),
    b("ctrl+l", "select-line", Editor),
    b("ctrl+d", "select-next-match", Editor),
    b("ctrl+]", "indent", Editor),
    b("ctrl+[", "outdent", Editor),
    b("ctrl+shift+\\", "jump-to-bracket", Editor),
    b("ctrl+x", "cut-line", Editor),
    b("ctrl+c", "copy-line", Editor),
    b("ctrl+y", "redo", Editor),
    b("ctrl+space", "complete", Editor),
    b("ctrl+k ctrl+x", "trim-whitespace", Editor),
    b("shift+alt+f", "format", Editor),
    b("f2", "rename", Editor),
    b("alt+z", "toggle-wrap", NotTerminal),
];

#[derive(Clone, PartialEq, Debug)]
struct Stroke {
    key: gdk::Key,
    mods: gdk::ModifierType,
}

const MODS: gdk::ModifierType = gdk::ModifierType::CONTROL_MASK
    .union(gdk::ModifierType::SHIFT_MASK)
    .union(gdk::ModifierType::ALT_MASK)
    .union(gdk::ModifierType::SUPER_MASK);

fn key_name(part: &str) -> &str {
    match part {
        "`" => "grave",
        "=" => "equal",
        "-" => "minus",
        "/" => "slash",
        "\\" => "backslash",
        "," => "comma",
        "." => "period",
        "[" => "bracketleft",
        "]" => "bracketright",
        "enter" => "Return",
        "up" => "Up",
        "down" => "Down",
        "left" => "Left",
        "right" => "Right",
        "tab" => "Tab",
        "space" => "space",
        "pageup" => "Page_Up",
        "pagedown" => "Page_Down",
        f if f.starts_with('f') && f.len() > 1 && f[1..].chars().all(|c| c.is_ascii_digit()) => {
            // gdk names function keys F1..F12.
            match f {
                "f1" => "F1", "f2" => "F2", "f3" => "F3", "f4" => "F4", "f5" => "F5", "f6" => "F6",
                "f7" => "F7", "f8" => "F8", "f9" => "F9", "f10" => "F10", "f11" => "F11", _ => "F12",
            }
        }
        other => other,
    }
}

fn parse_stroke(s: &str) -> Stroke {
    let mut mods = gdk::ModifierType::empty();
    let mut key = gdk::Key::VoidSymbol;
    for part in s.split('+').filter(|p| !p.is_empty()) {
        match part {
            "ctrl" => mods |= gdk::ModifierType::CONTROL_MASK,
            "shift" => mods |= gdk::ModifierType::SHIFT_MASK,
            "alt" => mods |= gdk::ModifierType::ALT_MASK,
            "super" | "meta" => mods |= gdk::ModifierType::SUPER_MASK,
            k => key = gdk::Key::from_name(key_name(k)).unwrap_or(gdk::Key::VoidSymbol).to_lower(),
        }
    }
    Stroke { key, mods }
}

fn parse(keys: &str) -> Vec<Stroke> {
    keys.split(' ').map(parse_stroke).collect()
}

/// "ctrl+k ctrl+o" -> "Ctrl+K Ctrl+O", the way VS Code writes it.
pub fn label(keys: &str) -> String {
    keys.split(' ')
        .map(|stroke| {
            stroke
                .split('+')
                .filter(|p| !p.is_empty())
                .map(|p| match p {
                    "ctrl" => "Ctrl".to_string(),
                    "shift" => "Shift".to_string(),
                    "alt" => "Alt".to_string(),
                    "enter" => "Enter".to_string(),
                    "up" => "↑".to_string(),
                    "down" => "↓".to_string(),
                    "tab" => "Tab".to_string(),
                    "space" => "Space".to_string(),
                    "pageup" => "PageUp".to_string(),
                    "pagedown" => "PageDown".to_string(),
                    k => k.to_uppercase(),
                })
                .collect::<Vec<_>>()
                .join("+")
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A binding in effect: a default, or the user's from keybindings.toml.
#[derive(Clone, Debug)]
pub struct Active {
    pub keys: String,
    pub action: String,
    pub when: When,
}

thread_local! {
    static ACTIVE: RefCell<Vec<(Vec<Stroke>, Active)>> = RefCell::new(compute(&user_map()));
    /// While the Keyboard Shortcuts view records keys, they run nothing.
    static RECORDING: Cell<bool> = const { Cell::new(false) };
}

/// The user's keybindings: action = keys, where "" removes the default.
pub fn user_path() -> PathBuf {
    glib::user_config_dir().join("fern").join("keybindings.toml")
}

fn user_map() -> BTreeMap<String, String> {
    std::fs::read_to_string(user_path()).ok().and_then(|t| toml::from_str(&t).ok()).unwrap_or_default()
}

/// The defaults, with each action the user rebound taking only the user's keys.
fn compute(user: &BTreeMap<String, String>) -> Vec<(Vec<Stroke>, Active)> {
    let mut out: Vec<Active> = BINDINGS
        .iter()
        .filter(|b| !user.contains_key(b.action))
        .map(|b| Active { keys: b.keys.into(), action: b.action.into(), when: b.when })
        .collect();
    for (action, keys) in user {
        let keys = keys.trim().to_lowercase();
        if keys.is_empty() {
            continue;
        }
        let when = BINDINGS.iter().find(|b| b.action == action).map_or(NotTerminal, |b| b.when);
        out.push(Active { keys, action: action.clone(), when });
    }
    out.into_iter().map(|a| (parse(&a.keys), a)).collect()
}

pub fn bindings() -> Vec<Active> {
    ACTIVE.with(|a| a.borrow().iter().map(|(_, b)| b.clone()).collect())
}

/// Whether the user changed `action`'s keys (or removed them).
pub fn is_user(action: &str) -> bool {
    user_map().contains_key(action)
}

/// Binds `action` to `keys` ("" for none), or back to its default with None.
pub fn set_user(action: &str, keys: Option<&str>) -> std::io::Result<()> {
    let mut map = user_map();
    match keys {
        Some(k) => map.insert(action.to_string(), k.to_string()),
        None => map.remove(action),
    };
    let body = toml::to_string(&map).map_err(std::io::Error::other)?;
    let path = user_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&path, format!("# Fern keybindings: action = \"keys\". An empty string removes the default.\n{body}"))?;
    ACTIVE.with(|a| a.replace(compute(&map)));
    Ok(())
}

pub fn set_recording(on: bool) {
    RECORDING.with(|r| r.set(on));
}

/// The first binding of an action, for menus and the palette.
pub fn keys_for(action: &str) -> Option<String> {
    ACTIVE.with(|a| a.borrow().iter().find(|(_, b)| b.action == action).map(|(_, b)| b.keys.clone()))
}

/// A key press as binding text, like "ctrl+shift+k"; None for a lone modifier.
pub fn stroke_keys(c: &gtk::EventControllerKey, keyval: gdk::Key, keycode: u32, state: gdk::ModifierType) -> Option<String> {
    (!is_modifier(keyval)).then(|| stroke_text(base_key(c, keyval, keycode), state & MODS))
}

fn stroke_text(key: gdk::Key, mods: gdk::ModifierType) -> String {
    let mut parts: Vec<String> = Vec::new();
    for (m, name) in [
        (gdk::ModifierType::CONTROL_MASK, "ctrl"),
        (gdk::ModifierType::SHIFT_MASK, "shift"),
        (gdk::ModifierType::ALT_MASK, "alt"),
        (gdk::ModifierType::SUPER_MASK, "super"),
    ] {
        if mods.contains(m) {
            parts.push(name.into());
        }
    }
    let name = key.name().map(|n| n.to_string()).unwrap_or_default();
    // The reverse of key_name.
    let word = match name.as_str() {
        "grave" => "`",
        "equal" => "=",
        "minus" => "-",
        "slash" => "/",
        "backslash" => "\\",
        "comma" => ",",
        "period" => ".",
        "bracketleft" => "[",
        "bracketright" => "]",
        "Return" => "enter",
        "Page_Up" => "pageup",
        "Page_Down" => "pagedown",
        n => n,
    };
    parts.push(word.to_lowercase());
    parts.join("+")
}

pub struct Keymap {
    pending: RefCell<Option<Stroke>>,
    pending_label: RefCell<String>,
}

pub struct Context {
    pub in_terminal: bool,
    pub in_editor: bool,
}

impl Keymap {
    /// Installs the capture-phase handler. `context` reports where focus is,
    /// `run` performs an action and returns false if it did not apply (then
    /// the key goes on to the focused widget), and `status` shows chord hints.
    pub fn install(
        window: &adw::ApplicationWindow,
        context: impl Fn() -> Context + 'static,
        run: impl Fn(&str) -> bool + 'static,
        status: impl Fn(Option<String>) + 'static,
    ) {
        let keymap = Rc::new(Keymap { pending: RefCell::default(), pending_label: RefCell::default() });
        let controller = gtk::EventControllerKey::new();
        controller.set_propagation_phase(gtk::PropagationPhase::Capture);
        controller.connect_key_pressed(move |c, keyval, keycode, state| {
            if is_modifier(keyval) || RECORDING.with(Cell::get) {
                return glib::Propagation::Proceed;
            }
            let stroke = Stroke { key: base_key(c, keyval, keycode), mods: state & MODS };

            let ctx = context();
            let allowed = |w: When| match w {
                When::Global => true,
                When::NotTerminal => !ctx.in_terminal,
                When::Editor => ctx.in_editor,
            };

            // Actions are cloned out first: running one may rebind keys.
            if let Some(first) = keymap.pending.take() {
                status(None);
                let hit = ACTIVE.with(|a| {
                    a.borrow()
                        .iter()
                        .find(|(s, b)| s.len() == 2 && s[0] == first && s[1] == stroke && allowed(b.when))
                        .map(|(_, b)| b.action.clone())
                });
                match hit {
                    Some(action) => {
                        run(&action);
                    }
                    None => {
                        let first = keymap.pending_label.borrow().clone();
                        status(Some(format!("The key combination ({first}, {}) is not a command.", stroke_label(&stroke))));
                    }
                }
                return glib::Propagation::Stop;
            }

            let starts_chord = ACTIVE.with(|a| a.borrow().iter().any(|(s, b)| s.len() == 2 && s[0] == stroke && allowed(b.when)));
            if starts_chord {
                let l = stroke_label(&stroke);
                status(Some(format!("({l}) was pressed. Waiting for second key of chord…")));
                keymap.pending_label.replace(l);
                keymap.pending.replace(Some(stroke));
                return glib::Propagation::Stop;
            }
            let actions: Vec<String> = ACTIVE.with(|a| {
                a.borrow().iter().filter(|(s, b)| s.len() == 1 && s[0] == stroke && allowed(b.when)).map(|(_, b)| b.action.clone()).collect()
            });
            for action in actions {
                if run(&action) {
                    return glib::Propagation::Stop;
                }
            }
            glib::Propagation::Proceed
        });
        window.add_controller(controller);
    }
}

fn is_modifier(k: gdk::Key) -> bool {
    matches!(
        k,
        gdk::Key::Control_L
            | gdk::Key::Control_R
            | gdk::Key::Shift_L
            | gdk::Key::Shift_R
            | gdk::Key::Alt_L
            | gdk::Key::Alt_R
            | gdk::Key::Super_L
            | gdk::Key::Super_R
            | gdk::Key::Meta_L
            | gdk::Key::Meta_R
            | gdk::Key::ISO_Level3_Shift
    )
}

/// The key as printed without Shift, from the physical keycode.
fn base_key(c: &gtk::EventControllerKey, keyval: gdk::Key, keycode: u32) -> gdk::Key {
    let group = c.group();
    let base = c
        .widget()
        .and_then(|w| w.display().map_keycode(keycode))
        .and_then(|keys| keys.into_iter().find(|(k, _)| k.group() == group as i32 && k.level() == 0).map(|(_, v)| v));
    match base {
        // Keypad and function keys map to themselves; letters get lowercased.
        Some(k) if k != gdk::Key::VoidSymbol => unshift(k).to_lower(),
        // No keymap (e.g. some backends): undo Shift on a US layout.
        _ => unshift(keyval).to_lower(),
    }
}

fn unshift(k: gdk::Key) -> gdk::Key {
    use gdk::Key as K;
    match k {
        K::asciitilde => K::grave,
        K::exclam => K::_1,
        K::at => K::_2,
        K::numbersign => K::_3,
        K::dollar => K::_4,
        K::percent => K::_5,
        K::asciicircum => K::_6,
        K::ampersand => K::_7,
        K::asterisk => K::_8,
        K::parenleft => K::_9,
        K::parenright => K::_0,
        K::underscore => K::minus,
        K::plus => K::equal,
        K::braceleft => K::bracketleft,
        K::braceright => K::bracketright,
        K::bar => K::backslash,
        K::colon => K::semicolon,
        K::quotedbl => K::apostrophe,
        K::less => K::comma,
        K::greater => K::period,
        K::question => K::slash,
        K::ISO_Left_Tab => K::Tab,
        other => other,
    }
}

fn stroke_label(s: &Stroke) -> String {
    let mut parts = Vec::new();
    if s.mods.contains(gdk::ModifierType::CONTROL_MASK) {
        parts.push("Ctrl".to_string());
    }
    if s.mods.contains(gdk::ModifierType::SHIFT_MASK) {
        parts.push("Shift".to_string());
    }
    if s.mods.contains(gdk::ModifierType::ALT_MASK) {
        parts.push("Alt".to_string());
    }
    let name = s.key.name().map(|n| n.to_string()).unwrap_or_default();
    parts.push(if name.len() == 1 { name.to_uppercase() } else { name });
    parts.join("+")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recorded_keys_parse_back() {
        let ctrl_shift = gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK;
        for (key, mods) in [(gdk::Key::k, ctrl_shift), (gdk::Key::grave, gdk::ModifierType::CONTROL_MASK), (gdk::Key::F5, gdk::ModifierType::empty())] {
            let text = stroke_text(key, mods);
            assert_eq!(parse_stroke(&text), Stroke { key, mods }, "{text}");
        }
        assert_eq!(stroke_text(gdk::Key::bracketleft, gdk::ModifierType::CONTROL_MASK), "ctrl+[");
    }

    #[test]
    fn user_keys_replace_the_default() {
        let user = BTreeMap::from([("quick-open".to_string(), "ctrl+e".to_string()), ("toggle-wrap".to_string(), String::new())]);
        let active = compute(&user);
        let keys = |action: &str| active.iter().filter(|(_, b)| b.action == action).map(|(_, b)| b.keys.clone()).collect::<Vec<_>>();
        assert_eq!(keys("quick-open"), ["ctrl+e"]);
        assert!(keys("toggle-wrap").is_empty());
        assert_eq!(keys("command-palette"), ["ctrl+shift+p", "f1"]);
    }

    #[test]
    fn labels_read_like_vscode() {
        assert_eq!(label("ctrl+k ctrl+o"), "Ctrl+K Ctrl+O");
        assert_eq!(label("ctrl+shift+p"), "Ctrl+Shift+P");
        assert_eq!(label("ctrl+-"), "Ctrl+-");
        assert_eq!(label("shift+alt+up"), "Shift+Alt+↑");
    }

    #[test]
    fn every_binding_parses() {
        for b in BINDINGS {
            for s in parse(b.keys) {
                assert_ne!(s.key, gdk::Key::VoidSymbol, "{}", b.keys);
            }
        }
    }

    #[test]
    fn no_duplicate_strokes_in_same_context() {
        let mut seen = std::collections::HashSet::new();
        for b in BINDINGS {
            assert!(seen.insert((b.keys, format!("{:?}", b.when))), "duplicate {}", b.keys);
        }
    }
}
