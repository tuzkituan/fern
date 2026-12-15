//! Run indicators, as Zed shows them (VS Code's Run | Debug lenses): a play
//! mark in the gutter beside `main()` and each test, which runs it.

use crate::editor::Editor;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib};
use regex::Regex;
use sourceview5::subclass::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::LazyLock;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Main,
    /// A test, or a group of them, by name.
    Test(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Runnable {
    pub line: u32,
    pub kind: Kind,
}

static DART_MAIN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:Future<void>\s+|void\s+)?main\s*\(").unwrap());
static DART_TEST: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"^\s*(?:test|testWidgets|group)\s*\(\s*(?:'((?:[^'\\]|\\.)*)'|"((?:[^"\\]|\\.)*)")"#).unwrap());
static RUST_MAIN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:pub\s+)?(?:async\s+)?fn\s+main\s*\(").unwrap());
static RUST_TEST_ATTR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*#\[(?:[\w:]+::)?test\]").unwrap());
static RUST_FN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+(\w+)").unwrap());

/// What can run in a file of language `lang` (a GtkSourceView id).
pub fn find(lang: &str, text: &str) -> Vec<Runnable> {
    let mut out = Vec::new();
    match lang {
        "dart" => {
            for (i, l) in text.lines().enumerate() {
                if DART_MAIN.is_match(l) {
                    out.push(Runnable { line: i as u32, kind: Kind::Main });
                } else if let Some(c) = DART_TEST.captures(l) {
                    let name = c.get(1).or_else(|| c.get(2)).map_or("", |m| m.as_str());
                    let name = name.replace("\\'", "'").replace("\\\"", "\"").replace("\\$", "$");
                    out.push(Runnable { line: i as u32, kind: Kind::Test(name) });
                }
            }
        }
        "rust" => {
            let mut test_attr = false;
            for (i, l) in text.lines().enumerate() {
                if RUST_TEST_ATTR.is_match(l) {
                    test_attr = true;
                } else if let Some(c) = RUST_FN.captures(l) {
                    if test_attr {
                        out.push(Runnable { line: i as u32, kind: Kind::Test(c[1].to_string()) });
                    } else if RUST_MAIN.is_match(l) {
                        out.push(Runnable { line: i as u32, kind: Kind::Main });
                    }
                    test_attr = false;
                } else if !l.trim_start().starts_with("#[") && !l.trim().is_empty() {
                    test_attr = false;
                }
            }
        }
        _ => {}
    }
    out
}

/// The nearest folder above `file` holding `marker` (pubspec.yaml,
/// Cargo.toml): where its tests run.
pub fn package_dir(file: &std::path::Path, marker: &str) -> Option<std::path::PathBuf> {
    file.ancestors().skip(1).find(|d| d.join(marker).is_file()).map(|d| d.to_path_buf())
}

/// `s` quoted for `sh -c`.
pub fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct RunGutter {
        pub lines: RefCell<Vec<u32>>,
        pub on_activate: RefCell<Option<Box<dyn Fn(u32)>>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RunGutter {
        const NAME: &'static str = "FernRunGutter";
        type Type = super::RunGutter;
        type ParentType = sourceview5::GutterRenderer;
    }

    impl ObjectImpl for RunGutter {
        fn constructed(&self) {
            self.parent_constructed();
            self.obj().set_size_request(14, -1);
        }
    }

    impl WidgetImpl for RunGutter {}

    impl GutterRendererImpl for RunGutter {
        fn query_activatable(&self, iter: &gtk::TextIter, _area: &gdk::Rectangle) -> bool {
            self.lines.borrow().contains(&(iter.line() as u32))
        }

        fn activate(&self, iter: &gtk::TextIter, _area: &gdk::Rectangle, _button: u32, _state: gdk::ModifierType, _n: i32) {
            if let Some(cb) = &*self.on_activate.borrow() {
                cb(iter.line() as u32);
            }
        }

        fn snapshot_line(&self, snapshot: &gtk::Snapshot, lines: &sourceview5::GutterLines, line: u32) {
            if !self.lines.borrow().contains(&line) {
                return;
            }
            let (y, h) = crate::view::code_yrange(&*self.obj(), lines, line);
            let cy = y as f32 + h as f32 / 2.0;
            let path = gtk::gsk::PathBuilder::new();
            path.move_to(3.0, cy - 5.0);
            path.line_to(11.0, cy);
            path.line_to(3.0, cy + 5.0);
            path.close();
            snapshot.append_fill(&path.to_path(), gtk::gsk::FillRule::Winding, &gdk::RGBA::new(0.18, 0.76, 0.49, 1.0));
        }
    }
}

glib::wrapper! {
    pub struct RunGutter(ObjectSubclass<imp::RunGutter>)
        @extends sourceview5::GutterRenderer, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for RunGutter {
    fn default() -> Self {
        glib::Object::new()
    }
}

#[derive(Default)]
pub struct State {
    pub gutter: RunGutter,
    pub list: RefCell<Vec<Runnable>>,
    timer: RefCell<Option<glib::SourceId>>,
    /// Runs one (set by the window): the editor, the runnable.
    pub on_run: RefCell<Option<Rc<dyn Fn(&Rc<Editor>, &Runnable)>>>,
    /// An extension's tests for this file (Jest in a spec file), set by
    /// the window; they take the place of the built-in ones.
    pub tests: RefCell<Option<crate::extensions::TestSpec>>,
}

pub fn install(e: &Rc<Editor>) {
    sourceview5::prelude::ViewExt::gutter(&e.view, gtk::TextWindowType::Left).insert(&e.runnables.gutter, -60);
    let w = Rc::downgrade(e);
    e.runnables.gutter.imp().on_activate.replace(Some(Box::new(move |line| {
        let Some(e) = w.upgrade() else { return };
        let r = e.runnables.list.borrow().iter().find(|r| r.line == line).cloned();
        let cb = e.runnables.on_run.borrow().clone();
        if let (Some(r), Some(cb)) = (r, cb) {
            cb(&e, &r);
        }
    })));
    let w = Rc::downgrade(e);
    e.buffer.connect_changed(move |_| {
        if let Some(e) = w.upgrade() {
            schedule(&e);
        }
    });
    let w = Rc::downgrade(e);
    e.buffer.connect_notify_local(Some("language"), move |_, _| {
        if let Some(e) = w.upgrade() {
            schedule(&e);
        }
    });
}

pub fn schedule(e: &Rc<Editor>) {
    if let Some(id) = e.runnables.timer.take() {
        id.remove();
    }
    let w = Rc::downgrade(e);
    let id = glib::timeout_add_local_once(Duration::from_millis(300), move || {
        if let Some(e) = w.upgrade() {
            e.runnables.timer.take();
            refresh(&e);
        }
    });
    e.runnables.timer.replace(Some(id));
}

fn refresh(e: &Editor) {
    let (s, end) = e.buffer.bounds();
    let list = match (e.runnables.tests.borrow().as_ref(), e.source_language_id()) {
        (Some(spec), _) => crate::extensions::find_tests(spec, &e.buffer.text(&s, &end, true))
            .into_iter()
            .map(|(line, name)| Runnable { line: line as u32, kind: Kind::Test(name) })
            .collect(),
        (None, Some(lang)) => find(&lang, &e.buffer.text(&s, &end, true)),
        (None, None) => Vec::new(),
    };
    e.runnables.gutter.imp().lines.replace(list.iter().map(|r| r.line).collect());
    e.runnables.gutter.queue_draw();
    e.runnables.list.replace(list);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_dart_main_and_tests() {
        let src = "void main() {\n  group('math', () {\n    test(\"adds\", () {});\n    testWidgets('it\\'s', (t) async {});\n  });\n}\nvoid helper() {}\n";
        assert_eq!(
            find("dart", src),
            vec![
                Runnable { line: 0, kind: Kind::Main },
                Runnable { line: 1, kind: Kind::Test("math".into()) },
                Runnable { line: 2, kind: Kind::Test("adds".into()) },
                Runnable { line: 3, kind: Kind::Test("it's".into()) },
            ]
        );
    }

    #[test]
    fn finds_rust_main_and_tests() {
        let src = "fn main() {}\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn adds() {}\n    #[tokio::test]\n    #[ignore]\n    async fn waits() {}\n    fn helper() {}\n}\n";
        assert_eq!(
            find("rust", src),
            vec![
                Runnable { line: 0, kind: Kind::Main },
                Runnable { line: 4, kind: Kind::Test("adds".into()) },
                Runnable { line: 7, kind: Kind::Test("waits".into()) },
            ]
        );
    }

    #[test]
    fn quotes_for_the_shell() {
        assert_eq!(shell_quote("it's"), r"'it'\''s'");
    }
}
