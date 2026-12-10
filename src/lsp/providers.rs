//! GtkSourceView completion and hover providers backed by the editor's
//! language server.

use super::{iter_to_pos, parse_range, pos_to_iter};
use crate::editor::Editor;
use adw::prelude::*;
use gtk::{gio, glib, subclass::prelude::*};
use serde_json::{Value, json};
use sourceview5::subclass::prelude::*;
use std::cell::RefCell;
use std::future::Future;
use std::pin::Pin;
use std::rc::{Rc, Weak};

fn no_result() -> glib::Error {
    glib::Error::new(gio::IOErrorEnum::NotSupported, "nothing to show")
}

mod proposal_imp {
    use super::*;

    #[derive(Default)]
    pub struct Proposal {
        pub label: RefCell<String>,
        pub detail: RefCell<String>,
        pub insert: RefCell<String>,
        pub filter: RefCell<String>,
        pub kind: RefCell<u64>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Proposal {
        const NAME: &'static str = "FernProposal";
        type Type = super::Proposal;
        type Interfaces = (sourceview5::CompletionProposal,);
    }

    impl ObjectImpl for Proposal {}
    impl CompletionProposalImpl for Proposal {}
}

glib::wrapper! {
    pub struct Proposal(ObjectSubclass<proposal_imp::Proposal>)
        @implements sourceview5::CompletionProposal;
}

impl Proposal {
    fn from_item(item: &Value) -> Proposal {
        let p: Proposal = glib::Object::new();
        let imp = p.imp();
        let label = item["label"].as_str().unwrap_or("").trim().to_string();
        let insert = item["textEdit"]["newText"]
            .as_str()
            .or(item["insertText"].as_str())
            .unwrap_or(&label);
        let insert = if item["insertTextFormat"].as_u64() == Some(2) {
            strip_snippet(insert)
        } else {
            insert.to_string()
        };
        imp.filter
            .replace(item["filterText"].as_str().unwrap_or(&label).to_string());
        imp.detail
            .replace(item["detail"].as_str().unwrap_or("").lines().next().unwrap_or("").to_string());
        imp.kind.replace(item["kind"].as_u64().unwrap_or(0));
        imp.insert.replace(insert);
        imp.label.replace(label);
        p
    }
}

/// Turns `foo(${1:x}, $2)$0` into `foo(x, )`.
fn strip_snippet(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if let Some(n) = chars.next() {
                    out.push(n);
                }
            }
            '$' if chars.peek() == Some(&'{') => {
                chars.next();
                while chars.peek().is_some_and(|c| c.is_ascii_digit()) {
                    chars.next();
                }
                if chars.peek() == Some(&':') {
                    chars.next();
                }
                let mut depth = 1;
                for c in chars.by_ref() {
                    match c {
                        '{' => depth += 1,
                        '}' => {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        _ => {}
                    }
                    out.push(c);
                }
            }
            '$' if chars.peek().is_some_and(|c| c.is_ascii_digit()) => {
                while chars.peek().is_some_and(|c| c.is_ascii_digit()) {
                    chars.next();
                }
            }
            c => out.push(c),
        }
    }
    out
}

/// Case-insensitive subsequence match.
fn fuzzy(text: &str, word: &str) -> bool {
    let mut t = text.chars().flat_map(char::to_lowercase);
    word.chars()
        .flat_map(char::to_lowercase)
        .all(|w| t.any(|c| c == w))
}

fn kind_icon(kind: u64) -> &'static str {
    match kind {
        2..=4 => "lang-method-symbolic",
        5 | 10 => "lang-variable-symbolic",
        6 => "lang-variable-symbolic",
        7 | 22 => "lang-struct-symbolic",
        8 => "lang-typedef-symbolic",
        9 => "lang-namespace-symbolic",
        13 => "lang-enum-symbolic",
        14 => "lang-include-symbolic",
        20 => "lang-enum-value-symbolic",
        21 => "lang-constant-symbolic",
        _ => "lang-variable-symbolic",
    }
}

mod provider_imp {
    use super::*;

    #[derive(Default)]
    pub struct CompletionProvider {
        pub editor: RefCell<Weak<Editor>>,
        pub filter: RefCell<Option<(gtk::CustomFilter, Rc<RefCell<String>>)>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for CompletionProvider {
        const NAME: &'static str = "FernCompletionProvider";
        type Type = super::CompletionProvider;
        type Interfaces = (sourceview5::CompletionProvider,);
    }

    impl ObjectImpl for CompletionProvider {}

    impl CompletionProviderImpl for CompletionProvider {
        fn title(&self) -> Option<glib::GString> {
            Some("Language server".into())
        }

        fn priority(&self, _context: &sourceview5::CompletionContext) -> i32 {
            100
        }

        fn is_trigger(&self, _iter: &gtk::TextIter, c: char) -> bool {
            c == '.' || c == ':' || c == '>'
        }

        fn populate_future(
            &self,
            context: &sourceview5::CompletionContext,
        ) -> Pin<Box<dyn Future<Output = Result<gio::ListModel, glib::Error>>>> {
            let editor = self.editor.borrow().upgrade();
            let context = context.clone();
            let obj = self.obj().clone();
            Box::pin(async move {
                let editor = editor.ok_or_else(no_result)?;
                let (client, uri) = editor.lsp_link().ok_or_else(no_result)?;
                if !client.has_capability("completionProvider") {
                    return Err(no_result());
                }
                editor.flush_changes();
                let (_, end) = context.bounds().ok_or_else(no_result)?;
                let reply = client
                    .request(
                        "textDocument/completion",
                        json!({"textDocument": {"uri": uri}, "position": iter_to_pos(&end, client.utf8.get())}),
                    )
                    .await
                    .map_err(|_| no_result())?;
                let items = match &reply {
                    Value::Array(a) => a.clone(),
                    Value::Object(o) => o.get("items").and_then(Value::as_array).cloned().unwrap_or_default(),
                    _ => Vec::new(),
                };
                let mut items: Vec<&Value> = items.iter().collect();
                items.sort_by(|a, b| {
                    let key = |v: &Value| v["sortText"].as_str().or(v["label"].as_str()).unwrap_or("").to_string();
                    key(a).cmp(&key(b))
                });
                let store = gio::ListStore::new::<Proposal>();
                for item in items.iter().take(1000) {
                    store.append(&Proposal::from_item(item));
                }
                let word = Rc::new(RefCell::new(context.word().to_string()));
                let w = word.clone();
                let filter = gtk::CustomFilter::new(move |o| {
                    let p = o.downcast_ref::<Proposal>().unwrap();
                    fuzzy(&p.imp().filter.borrow(), &w.borrow())
                });
                let model = gtk::FilterListModel::new(Some(store), Some(filter.clone()));
                obj.imp().filter.replace(Some((filter, word)));
                Ok(model.upcast())
            })
        }

        fn refilter(&self, context: &sourceview5::CompletionContext, _model: &gio::ListModel) {
            if let Some((filter, word)) = &*self.filter.borrow() {
                *word.borrow_mut() = context.word().to_string();
                filter.changed(gtk::FilterChange::Different);
            }
        }

        fn display(
            &self,
            _context: &sourceview5::CompletionContext,
            proposal: &sourceview5::CompletionProposal,
            cell: &sourceview5::CompletionCell,
        ) {
            let Some(p) = proposal.downcast_ref::<Proposal>() else { return };
            let imp = p.imp();
            match cell.column() {
                sourceview5::CompletionColumn::TypedText => cell.set_text(Some(&imp.label.borrow())),
                sourceview5::CompletionColumn::After => cell.set_text(Some(&imp.detail.borrow())),
                sourceview5::CompletionColumn::Icon => cell.set_icon_name(kind_icon(*imp.kind.borrow())),
                _ => cell.set_text(None),
            }
        }

        fn activate(
            &self,
            context: &sourceview5::CompletionContext,
            proposal: &sourceview5::CompletionProposal,
        ) {
            let Some(p) = proposal.downcast_ref::<Proposal>() else { return };
            let Some(buffer) = context.buffer() else { return };
            let Some((mut start, mut end)) = context.bounds() else { return };
            buffer.begin_user_action();
            buffer.delete(&mut start, &mut end);
            buffer.insert(&mut start, &p.imp().insert.borrow());
            buffer.end_user_action();
        }
    }

    #[derive(Default)]
    pub struct HoverProvider {
        pub editor: RefCell<Weak<Editor>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for HoverProvider {
        const NAME: &'static str = "FernHoverProvider";
        type Type = super::HoverProvider;
        type Interfaces = (sourceview5::HoverProvider,);
    }

    impl ObjectImpl for HoverProvider {}

    impl HoverProviderImpl for HoverProvider {
        fn populate_future(
            &self,
            context: &sourceview5::HoverContext,
            display: &sourceview5::HoverDisplay,
        ) -> Pin<Box<dyn Future<Output = Result<(), glib::Error>> + 'static>> {
            let editor = self.editor.borrow().upgrade();
            let iter = context.iter();
            let display = display.clone();
            Box::pin(async move {
                let editor = editor.ok_or_else(no_result)?;
                let iter = iter.ok_or_else(no_result)?;
                let mut shown = false;
                for (severity, message) in editor.diagnostics_at(&iter) {
                    let label = hover_label(&message);
                    label.add_css_class(if severity == 1 { "error" } else { "warning" });
                    display.append(&label);
                    shown = true;
                }
                if let Some((client, uri)) = editor.lsp_link()
                    && client.has_capability("hoverProvider") {
                        editor.flush_changes();
                        let reply = client
                            .request(
                                "textDocument/hover",
                                json!({"textDocument": {"uri": uri}, "position": iter_to_pos(&iter, client.utf8.get())}),
                            )
                            .await;
                        if let Ok(v) = reply {
                            let text = hover_text(&v["contents"]);
                            if !text.trim().is_empty() {
                                display.append(&hover_label(text.trim()));
                                shown = true;
                            }
                        }
                    }
                if shown { Ok(()) } else { Err(no_result()) }
            })
        }
    }
}

glib::wrapper! {
    pub struct CompletionProvider(ObjectSubclass<provider_imp::CompletionProvider>)
        @implements sourceview5::CompletionProvider;
}

glib::wrapper! {
    pub struct HoverProvider(ObjectSubclass<provider_imp::HoverProvider>)
        @implements sourceview5::HoverProvider;
}

impl CompletionProvider {
    pub fn new(editor: &Rc<Editor>) -> Self {
        let p: Self = glib::Object::new();
        p.imp().editor.replace(Rc::downgrade(editor));
        p
    }
}

impl HoverProvider {
    pub fn new(editor: &Rc<Editor>) -> Self {
        let p: Self = glib::Object::new();
        p.imp().editor.replace(Rc::downgrade(editor));
        p
    }
}

fn hover_label(text: &str) -> gtk::Label {
    let label = gtk::Label::builder()
        .label(text)
        .wrap(true)
        .max_width_chars(80)
        .xalign(0.0)
        .selectable(true)
        .build();
    label.add_css_class("monospace");
    label
}

/// Flattens MarkedString / MarkupContent / arrays into plain text, dropping
/// Markdown code fences.
fn hover_text(v: &Value) -> String {
    let raw = match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().map(hover_text).collect::<Vec<_>>().join("\n\n"),
        Value::Object(o) => o.get("value").and_then(Value::as_str).unwrap_or("").to_string(),
        _ => String::new(),
    };
    raw.lines()
        .filter(|l| !l.trim_start().starts_with("```"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Parses a definition reply (Location, Location[] or LocationLink[]) into
/// the first target's uri and start position.
pub fn first_location(v: &Value) -> Option<(String, [u32; 4])> {
    let loc = match v {
        Value::Array(a) => a.first()?,
        Value::Object(_) => v,
        _ => return None,
    };
    let uri = loc["uri"].as_str().or(loc["targetUri"].as_str())?.to_string();
    let range = if loc.get("targetSelectionRange").is_some() {
        &loc["targetSelectionRange"]
    } else {
        &loc["range"]
    };
    Some((uri, parse_range(range)))
}

pub fn range_iters(buffer: &gtk::TextBuffer, r: [u32; 4], utf8: bool) -> (gtk::TextIter, gtk::TextIter) {
    (pos_to_iter(buffer, r[0], r[1], utf8), pos_to_iter(buffer, r[2], r[3], utf8))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snippets_are_stripped() {
        assert_eq!(strip_snippet("foo(${1:x}, $2)$0"), "foo(x, )");
        assert_eq!(strip_snippet("vec![$0]"), "vec![]");
        assert_eq!(strip_snippet("plain"), "plain");
    }

    #[test]
    fn fuzzy_matches_subsequence() {
        assert!(fuzzy("to_string", "tst"));
        assert!(fuzzy("HashMap", "hm"));
        assert!(!fuzzy("len", "x"));
    }
}
