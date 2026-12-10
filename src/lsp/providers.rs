//! GtkSourceView completion and hover providers backed by the editor's
//! language server.

use super::client::Client;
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
        /// The item as the server sent it (for resolve and its edits).
        pub item: RefCell<Value>,
        pub client: RefCell<Option<Rc<Client>>>,
        pub snippet: std::cell::Cell<bool>,
        /// Character column where the server's range starts (-1: none):
        /// what is typed from there is what this item is matched against.
        pub start_col: std::cell::Cell<i32>,
        pub index: std::cell::Cell<u32>,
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
    fn from_item(item: &Value, client: &Rc<Client>) -> Proposal {
        let p: Proposal = glib::Object::new();
        let imp = p.imp();
        imp.start_col.set(item_start_col(item));
        let label = item["label"].as_str().unwrap_or("").trim().to_string();
        let insert = item["textEdit"]["newText"]
            .as_str()
            .or(item["insertText"].as_str())
            .unwrap_or(&label);
        let insert = insert.to_string();
        imp.snippet.set(item["insertTextFormat"].as_u64() == Some(2));
        imp.item.replace(item.clone());
        imp.client.replace(Some(client.clone()));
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

/// Applies LSP text edits, last first so earlier positions stay valid.
pub fn apply_text_edits(buffer: &gtk::TextBuffer, edits: &[Value], utf8: bool) {
    let mut list: Vec<([u32; 4], String)> =
        edits.iter().map(|e| (parse_range(&e["range"]), e["newText"].as_str().unwrap_or("").to_string())).collect();
    list.sort_by(|a, b| (b.0[0], b.0[1]).cmp(&(a.0[0], a.0[1])));
    for (r, text) in list {
        let (mut s, mut e) = range_iters(buffer, r, utf8);
        buffer.delete(&mut s, &mut e);
        buffer.insert(&mut s, &text);
    }
}

/// Adapts VS Code snippet text to GtkSourceView's: a tab stop repeated
/// with its default (`${1:Name}` twice) becomes `$1` after the first, which
/// GtkSourceView mirrors, and `${0:text}` (a final stop with text, which it
/// would drop) becomes the last numbered stop.
pub fn gtk_snippet(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let max = {
        let mut m = 0;
        let mut i = 0;
        while i < chars.len() {
            if chars[i] == '$' {
                let mut j = i + 1;
                if chars.get(j) == Some(&'{') {
                    j += 1;
                }
                let n: String = chars[j..].iter().take_while(|c| c.is_ascii_digit()).collect();
                m = m.max(n.parse::<u32>().unwrap_or(0));
            }
            i += 1;
        }
        m
    };
    let mut out = String::new();
    let mut seen = std::collections::HashSet::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' {
            out.push(c);
            if let Some(n) = chars.get(i + 1) {
                out.push(*n);
            }
            i += 2;
            continue;
        }
        if c == '$' && chars.get(i + 1) == Some(&'{') {
            let digits: String = chars[i + 2..].iter().take_while(|c| c.is_ascii_digit()).collect();
            let after = i + 2 + digits.len();
            if !digits.is_empty() && chars.get(after) == Some(&':') {
                // Find the matching brace.
                let mut depth = 1;
                let mut j = after + 1;
                while j < chars.len() && depth > 0 {
                    match chars[j] {
                        '\\' => j += 1,
                        '{' => depth += 1,
                        '}' => depth -= 1,
                        _ => {}
                    }
                    j += 1;
                }
                let inner: String = chars[after + 1..j.saturating_sub(1)].iter().collect();
                let n: u32 = digits.parse().unwrap_or(0);
                let n = if n == 0 { max + 1 } else { n };
                if seen.insert(n) {
                    out.push_str(&format!("${{{n}:{}}}", gtk_snippet(&inner)));
                } else {
                    out.push_str(&format!("${n}"));
                }
                i = j;
                continue;
            }
        }
        out.push(c);
        i += 1;
    }
    out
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
        15 => "insert-text-symbolic",
        20 => "lang-enum-value-symbolic",
        21 => "lang-constant-symbolic",
        _ => "lang-variable-symbolic",
    }
}

/// Asks every server of the file for completions at the caret and builds
/// the filtered list: the primary server's items first.
async fn query(
    editor: Option<Rc<Editor>>,
    context: sourceview5::CompletionContext,
    obj: CompletionProvider,
) -> Result<gio::ListModel, glib::Error> {
    let editor = editor.ok_or_else(no_result)?;
    let clients: Vec<_> = editor.lsp_clients().into_iter().filter(|(c, _)| c.has_capability("completionProvider")).collect();
    if clients.is_empty() {
        return Err(no_result());
    }
    editor.flush_changes();
    let (_, end) = context.bounds().ok_or_else(no_result)?;
    let store = gio::ListStore::new::<Proposal>();
    let mut incomplete = false;
    let typed = Typed::of(&context);
    for (client, uri) in clients {
        let Ok(reply) = client
            .request("textDocument/completion", json!({"textDocument": {"uri": uri}, "position": iter_to_pos(&end, client.utf8.get())}))
            .await
        else {
            continue;
        };
        incomplete |= reply["isIncomplete"].as_bool() == Some(true);
        let items = match &reply {
            Value::Array(a) => a.clone(),
            Value::Object(o) => o.get("items").and_then(Value::as_array).cloned().unwrap_or_default(),
            _ => Vec::new(),
        };
        // Keep what matches the typed text before capping: Tailwind sends
        // its whole class list. Anything cut means asking again later.
        let mut items: Vec<&Value> = items
            .iter()
            .filter(|v| {
                let text = v["filterText"].as_str().or(v["label"].as_str()).unwrap_or("");
                fuzzy(text, &typed.word_at(item_start_col(v)))
            })
            .collect();
        items.sort_by(|a, b| {
            let key = |v: &Value| v["sortText"].as_str().or(v["label"].as_str()).unwrap_or("").to_string();
            key(a).cmp(&key(b))
        });
        const CAP: usize = 1000;
        incomplete |= items.len() > CAP;
        for item in items.iter().take(CAP) {
            store.append(&Proposal::from_item(item, &client));
        }
    }
    obj.imp().incomplete.set(incomplete);
    if store.n_items() == 0 {
        return Err(no_result());
    }
    for (i, o) in store.iter::<Proposal>().flatten().enumerate() {
        o.imp().index.set(i as u32);
    }
    let typed = Rc::new(RefCell::new(Typed::of(&context)));
    let t = typed.clone();
    let filter = gtk::CustomFilter::new(move |o| {
        let p = o.downcast_ref::<Proposal>().unwrap();
        fuzzy(&p.imp().filter.borrow(), &t.borrow().word_for(p))
    });
    // Items starting with what was typed first, then the servers' order.
    let t = typed.clone();
    let sorter = gtk::CustomSorter::new(move |a, b| {
        let key = |o: &glib::Object| {
            let p = o.downcast_ref::<Proposal>().unwrap();
            let word = t.borrow().word_for(p).to_lowercase();
            let prefix = p.imp().filter.borrow().to_lowercase().starts_with(&word);
            (!prefix, p.imp().index.get())
        };
        key(a).cmp(&key(b)).into()
    });
    let filtered = gtk::FilterListModel::new(Some(store), Some(filter.clone()));
    let model = gtk::SortListModel::new(Some(filtered), Some(sorter.clone()));
    obj.imp().filter.replace(Some((filter, sorter, typed)));
    Ok(model.upcast())
}

/// Character column where an item's replace range starts, or -1.
fn item_start_col(item: &Value) -> i32 {
    let edit = &item["textEdit"];
    let range = if edit["range"].is_object() { &edit["range"] } else { &edit["insert"] };
    // Close enough for UTF-16 servers on ASCII lines.
    range["start"]["character"].as_u64().map_or(-1, |c| c as i32)
}

/// What has been typed at the caret: the word, and the line before the
/// caret (for items whose server range starts before the word, like
/// Tailwind's `bg-re` where `-` breaks words).
#[derive(Default)]
pub struct Typed {
    word: String,
    before: Vec<char>,
}

impl Typed {
    fn of(context: &sourceview5::CompletionContext) -> Typed {
        let word = context.word().to_string();
        let before = context
            .bounds()
            .map(|(_, end)| {
                let mut s = end;
                s.set_line_offset(0);
                s.text(&end).chars().collect()
            })
            .unwrap_or_default();
        Typed { word, before }
    }

    fn word_for(&self, p: &Proposal) -> String {
        self.word_at(p.imp().start_col.get())
    }

    fn word_at(&self, col: i32) -> String {
        if col >= 0 && (col as usize) <= self.before.len() {
            self.before[col as usize..].iter().collect()
        } else {
            self.word.clone()
        }
    }
}

mod provider_imp {
    use super::*;

    #[derive(Default)]
    pub struct CompletionProvider {
        pub editor: RefCell<Weak<Editor>>,
        pub filter: RefCell<Option<(gtk::CustomFilter, gtk::CustomSorter, Rc<RefCell<Typed>>)>>,
        /// A server said its list was incomplete: ask again as the word grows.
        pub incomplete: std::cell::Cell<bool>,
        pub generation: std::cell::Cell<u32>,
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
            // The servers' own trigger characters ("." for most, quotes and
            // spaces for Tailwind classes).
            let Some(editor) = self.editor.borrow().upgrade() else { return false };
            let clients = editor.lsp_clients();
            if clients.is_empty() {
                return false;
            }
            clients.iter().any(|(client, _)| {
                let caps = client.capabilities.borrow();
                match caps["completionProvider"]["triggerCharacters"].as_array() {
                    Some(chars) => chars.iter().any(|t| t.as_str().is_some_and(|t| t.starts_with(c))),
                    None => c == '.',
                }
            })
        }

        fn populate_future(
            &self,
            context: &sourceview5::CompletionContext,
        ) -> Pin<Box<dyn Future<Output = Result<gio::ListModel, glib::Error>>>> {
            let editor = self.editor.borrow().upgrade();
            let context = context.clone();
            let obj = self.obj().clone();
            Box::pin(async move { query(editor, context, obj).await })
        }

        fn refilter(&self, context: &sourceview5::CompletionContext, _model: &gio::ListModel) {
            if let Some((filter, sorter, typed)) = &*self.filter.borrow() {
                *typed.borrow_mut() = Typed::of(context);
                filter.changed(gtk::FilterChange::Different);
                sorter.changed(gtk::SorterChange::Different);
            }
            // An incomplete list (Dart, TypeScript) is asked for again with
            // the longer word; that is how unimported names show up.
            if self.incomplete.get() {
                let g = self.generation.get() + 1;
                self.generation.set(g);
                let editor = self.editor.borrow().upgrade();
                let context = context.clone();
                let obj = self.obj().clone();
                glib::spawn_future_local(async move {
                    let result = query(editor, context.clone(), obj.clone()).await;
                    if obj.imp().generation.get() == g
                        && let Ok(model) = result {
                            context.set_proposals_for_provider(&obj, Some(&model));
                        }
                });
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
            let (Some(buffer), Some(view)) = (context.buffer(), context.view()) else { return };
            let Some((start, end)) = context.bounds() else { return };
            let imp = p.imp();
            let Some(client) = imp.client.borrow().clone() else { return };
            let item = imp.item.borrow().clone();
            let utf8 = client.utf8.get();
            // The server's range when it gave one (it may cover more than
            // the word, like a "." it replaces), up to the caret.
            let edit = &item["textEdit"];
            let range = if edit["range"].is_object() { &edit["range"] } else { &edit["insert"] };
            let start = if range.is_object() {
                pos_to_iter(buffer.upcast_ref(), range["start"]["line"].as_u64().unwrap_or(0) as u32, range["start"]["character"].as_u64().unwrap_or(0) as u32, utf8)
            } else {
                start
            };
            let a = buffer.create_mark(None, &start, true);
            let b = buffer.create_mark(None, &end, false);
            let text = imp.insert.borrow().clone();
            let snippet = imp.snippet.get();
            let insert = move |item: Value| {
                buffer.begin_user_action();
                // Auto-imports and the like, usually above the caret.
                if let Some(edits) = item["additionalTextEdits"].as_array() {
                    apply_text_edits(buffer.upcast_ref(), edits, utf8);
                }
                let mut s = buffer.iter_at_mark(&a);
                let mut e = buffer.iter_at_mark(&b);
                buffer.delete(&mut s, &mut e);
                match snippet.then(|| sourceview5::Snippet::new_parsed(&gtk_snippet(&text)).ok()).flatten() {
                    Some(sn) => sourceview5::prelude::ViewManualExt::push_snippet(&view, &sn, Some(&mut s)),
                    None => buffer.insert(&mut s, &if snippet { strip_snippet(&text) } else { text.clone() }),
                }
                buffer.end_user_action();
                buffer.delete_mark(&a);
                buffer.delete_mark(&b);
            };
            // Dart and TypeScript send the import edits only on resolve.
            let resolvable = client.capabilities.borrow()["completionProvider"]["resolveProvider"].as_bool() == Some(true);
            if resolvable && item.get("additionalTextEdits").is_none() {
                glib::spawn_future_local(async move {
                    let resolved = client.request("completionItem/resolve", item.clone()).await.unwrap_or(item);
                    insert(resolved);
                });
            } else {
                insert(item);
            }
        }
    }

    /// The extensions' snippets (stless, rfc…) for the file's language.
    #[derive(Default)]
    pub struct SnippetProvider {
        pub editor: RefCell<Weak<Editor>>,
        pub filter: RefCell<Option<(gtk::CustomFilter, Rc<RefCell<String>>)>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SnippetProvider {
        const NAME: &'static str = "FernSnippetProvider";
        type Type = super::SnippetProvider;
        type Interfaces = (sourceview5::CompletionProvider,);
    }

    impl ObjectImpl for SnippetProvider {}

    impl CompletionProviderImpl for SnippetProvider {
        fn title(&self) -> Option<glib::GString> {
            Some("Snippets".into())
        }

        // Above the language server: only snippets whose prefix matches show.
        fn priority(&self, _context: &sourceview5::CompletionContext) -> i32 {
            200
        }

        fn populate_future(
            &self,
            context: &sourceview5::CompletionContext,
        ) -> Pin<Box<dyn Future<Output = Result<gio::ListModel, glib::Error>>>> {
            let editor = self.editor.borrow().upgrade();
            let word = context.word().to_string();
            let obj = self.obj().clone();
            Box::pin(async move {
                let editor = editor.ok_or_else(no_result)?;
                let lang = editor.source_language_id().ok_or_else(no_result)?;
                let snippets = crate::extensions::current_snippets(super::super::language_id(&lang));
                if word.is_empty() || snippets.is_empty() {
                    return Err(no_result());
                }
                let store = gio::ListStore::new::<Proposal>();
                for sn in snippets {
                    let p: Proposal = glib::Object::new();
                    let imp = p.imp();
                    imp.label.replace(sn.prefix.clone());
                    imp.filter.replace(sn.prefix);
                    imp.detail.replace(sn.description);
                    imp.insert.replace(sn.body);
                    imp.kind.replace(15);
                    imp.snippet.set(true);
                    store.append(&p);
                }
                let word = Rc::new(RefCell::new(word));
                let w = word.clone();
                let filter = gtk::CustomFilter::new(move |o| {
                    let p = o.downcast_ref::<Proposal>().unwrap();
                    p.imp().filter.borrow().to_lowercase().starts_with(&w.borrow().to_lowercase())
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
                sourceview5::CompletionColumn::Icon => cell.set_icon_name(kind_icon(15)),
                _ => cell.set_text(None),
            }
        }

        fn activate(
            &self,
            context: &sourceview5::CompletionContext,
            proposal: &sourceview5::CompletionProposal,
        ) {
            let Some(p) = proposal.downcast_ref::<Proposal>() else { return };
            let (Some(buffer), Some(view)) = (context.buffer(), context.view()) else { return };
            let Some((mut start, mut end)) = context.bounds() else { return };
            let body = p.imp().insert.borrow().clone();
            buffer.begin_user_action();
            buffer.delete(&mut start, &mut end);
            match sourceview5::Snippet::new_parsed(&gtk_snippet(&body)) {
                Ok(sn) => sourceview5::prelude::ViewManualExt::push_snippet(&view, &sn, Some(&mut start)),
                Err(_) => buffer.insert(&mut start, &strip_snippet(&body)),
            }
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

glib::wrapper! {
    pub struct SnippetProvider(ObjectSubclass<provider_imp::SnippetProvider>)
        @implements sourceview5::CompletionProvider;
}

impl SnippetProvider {
    pub fn new(editor: &Rc<Editor>) -> Self {
        let p: Self = glib::Object::new();
        p.imp().editor.replace(Rc::downgrade(editor));
        p
    }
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
    fn vscode_snippets_become_gtk_ones() {
        assert_eq!(gtk_snippet("class ${1:A} { ${1:A}(); }"), "class ${1:A} { $1(); }");
        assert_eq!(gtk_snippet("return ${0:x};"), "return ${1:x};");
        assert_eq!(gtk_snippet("f(${1:a}, ${2:b})$0"), "f(${1:a}, ${2:b})$0");
        assert_eq!(gtk_snippet("${1:outer ${2:in}}"), "${1:outer ${2:in}}");
    }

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
