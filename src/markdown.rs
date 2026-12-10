//! Markdown preview (Ctrl+Shift+V, Ctrl+K V), drawn into a read-only text
//! view rather than a web view to stay light: headings, emphasis, code,
//! lists, quotes, tables, links and rules. It follows the source as you
//! type and as you scroll.

use crate::editor::Editor;
use adw::prelude::*;
use gtk::glib;
use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::time::Duration;

/// Styled text: runs of text with their tag names, plus link ranges (in
/// characters) and their targets.
#[derive(Default, Debug)]
pub struct Rendered {
    pub runs: Vec<(String, Vec<String>)>,
    pub links: Vec<(usize, usize, String)>,
}

impl Rendered {
    fn len(&self) -> usize {
        self.runs.iter().map(|(t, _)| t.chars().count()).sum()
    }

    fn push(&mut self, text: &str, tags: &[String]) {
        if !text.is_empty() {
            self.runs.push((text.to_string(), tags.to_vec()));
        }
    }

    fn ends_with_newlines(&self, n: usize) -> bool {
        let tail: String = self.runs.iter().rev().take(3).map(|(t, _)| t.as_str()).collect::<Vec<_>>().into_iter().rev().collect();
        tail.ends_with(&"\n".repeat(n)) || self.runs.is_empty()
    }
}

/// Parses Markdown into styled runs.
pub fn render(md: &str) -> Rendered {
    let mut out = Rendered::default();
    let mut tags: Vec<String> = Vec::new();
    // Ordered list counters (None for bullets), one per nesting level.
    let mut lists: Vec<Option<u64>> = Vec::new();
    let mut link_start: Vec<(usize, String)> = Vec::new();
    let mut table_cell = 0;
    let block_gap = |out: &mut Rendered| {
        if !out.ends_with_newlines(2) {
            let need = if out.ends_with_newlines(1) { "\n" } else { "\n\n" };
            out.push(need, &[]);
        }
    };
    let opts = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    for ev in Parser::new_ext(md, opts) {
        match ev {
            Event::Start(tag) => match tag {
                Tag::Paragraph | Tag::HtmlBlock => {
                    if lists.is_empty() {
                        block_gap(&mut out);
                    }
                }
                Tag::Heading { level, .. } => {
                    block_gap(&mut out);
                    let n = match level {
                        HeadingLevel::H1 => 1,
                        HeadingLevel::H2 => 2,
                        HeadingLevel::H3 => 3,
                        _ => 4,
                    };
                    tags.push(format!("h{n}"));
                }
                Tag::BlockQuote(_) => {
                    block_gap(&mut out);
                    tags.push("quote".into());
                }
                Tag::CodeBlock(_) => {
                    block_gap(&mut out);
                    tags.push("codeblock".into());
                }
                Tag::List(start) => {
                    if lists.is_empty() {
                        block_gap(&mut out);
                    }
                    lists.push(start);
                }
                Tag::Item => {
                    if !out.ends_with_newlines(1) {
                        out.push("\n", &[]);
                    }
                    let depth = lists.len().max(1);
                    let marker = match lists.last_mut() {
                        Some(Some(n)) => {
                            let m = format!("{n}. ");
                            *n += 1;
                            m
                        }
                        _ => "• ".to_string(),
                    };
                    let indent = format!("indent{}", depth.min(6));
                    out.push(&marker, &[indent.clone(), "bullet".into()]);
                    tags.push(indent);
                }
                Tag::Table(_) => {
                    block_gap(&mut out);
                    tags.push("table".into());
                }
                Tag::TableHead => tags.push("strong".into()),
                Tag::TableRow => table_cell = 0,
                Tag::TableCell => {
                    if table_cell > 0 {
                        out.push("  │  ", &["dim".into(), "table".into()]);
                    }
                    table_cell += 1;
                }
                Tag::Emphasis => tags.push("em".into()),
                Tag::Strong => tags.push("strong".into()),
                Tag::Strikethrough => tags.push("strike".into()),
                Tag::Link { dest_url, .. } => {
                    link_start.push((out.len(), dest_url.to_string()));
                    tags.push("link".into());
                }
                Tag::Image { .. } => {
                    out.push("🖼 ", &["dim".into()]);
                    tags.push("em".into());
                }
                _ => {}
            },
            Event::End(end) => match end {
                TagEnd::Heading(_) | TagEnd::BlockQuote(_) | TagEnd::CodeBlock | TagEnd::Emphasis | TagEnd::Strong
                | TagEnd::Strikethrough | TagEnd::Image | TagEnd::Table | TagEnd::TableHead => {
                    tags.pop();
                    if matches!(end, TagEnd::TableHead) {
                        out.push("\n", &[]);
                    }
                }
                TagEnd::Item => {
                    tags.pop();
                }
                TagEnd::List(_) => {
                    lists.pop();
                    if lists.is_empty() {
                        out.push("\n", &[]);
                    }
                }
                TagEnd::TableRow => out.push("\n", &[]),
                TagEnd::Link => {
                    tags.pop();
                    if let Some((start, url)) = link_start.pop() {
                        out.links.push((start, out.len(), url));
                    }
                }
                _ => {}
            },
            Event::Text(t) => {
                let t = if tags.iter().any(|t| t == "codeblock") { t.trim_end_matches('\n').to_string() + "\n" } else { t.to_string() };
                out.push(&t, &tags);
            }
            Event::Code(t) => {
                let mut tg = tags.clone();
                tg.push("code".into());
                out.push(&t, &tg);
            }
            Event::SoftBreak => out.push(" ", &tags),
            Event::HardBreak => out.push("\n", &tags),
            Event::Rule => {
                block_gap(&mut out);
                out.push(&"─".repeat(48), &["rule".into()]);
                out.push("\n", &[]);
            }
            Event::TaskListMarker(done) => out.push(if done { "☑ " } else { "☐ " }, &tags),
            // No HTML engine here: drop the markup, keep text, show images
            // by their alt text.
            Event::Html(h) | Event::InlineHtml(h) => {
                let shown = html_text(&h);
                if !shown.is_empty() {
                    let mut tg = tags.clone();
                    tg.push("dim".into());
                    out.push(&shown, &tg);
                }
            }
            _ => {}
        }
    }
    out
}

/// What an HTML snippet shows without a browser: its text, and "🖼 alt"
/// for images. Comments and markup are dropped.
fn html_text(h: &str) -> String {
    let mut out = String::new();
    let mut rest = h;
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        let tag_end = rest[i..].find('>').map_or(rest.len(), |j| i + j + 1);
        let tag = &rest[i..tag_end];
        if tag.starts_with("<img") {
            let alt = tag.split("alt=\"").nth(1).and_then(|a| a.split('"').next()).unwrap_or("image");
            out.push_str(&format!("🖼 {alt}"));
        }
        rest = &rest[tag_end..];
    }
    out.push_str(rest);
    let trimmed = out.trim();
    if trimmed.is_empty() { String::new() } else { trimmed.to_string() }
}

pub struct Preview {
    pub root: gtk::ScrolledWindow,
    pub source: Weak<Editor>,
    view: gtk::TextView,
    links: RefCell<Vec<(usize, usize, String)>>,
    timer: RefCell<Option<glib::SourceId>>,
}

fn make_tags(buf: &gtk::TextBuffer) {
    let t = buf.tag_table();
    let add = |tag: gtk::TextTag| {
        t.add(&tag);
    };
    for (n, scale) in [(1, 1.9), (2, 1.5), (3, 1.25), (4, 1.1)] {
        add(gtk::TextTag::builder()
            .name(format!("h{n}"))
            .scale(scale)
            .weight(700)
            .pixels_above_lines(if n == 1 { 14 } else { 10 })
            .pixels_below_lines(4)
            .build());
    }
    add(gtk::TextTag::builder().name("strong").weight(700).build());
    add(gtk::TextTag::builder().name("em").style(gtk::pango::Style::Italic).build());
    add(gtk::TextTag::builder().name("strike").strikethrough(true).build());
    add(gtk::TextTag::builder().name("code").family("monospace").background("rgba(127,127,127,0.18)").build());
    add(gtk::TextTag::builder()
        .name("codeblock")
        .family("monospace")
        .paragraph_background("rgba(127,127,127,0.12)")
        .left_margin(16)
        .right_margin(16)
        .build());
    add(gtk::TextTag::builder().name("quote").left_margin(24).style(gtk::pango::Style::Italic).foreground("rgba(127,127,127,1)").build());
    add(gtk::TextTag::builder().name("link").foreground("#3584e4").underline(gtk::pango::Underline::Single).build());
    add(gtk::TextTag::builder().name("dim").foreground("rgba(127,127,127,1)").build());
    add(gtk::TextTag::builder().name("rule").foreground("rgba(127,127,127,0.6)").build());
    add(gtk::TextTag::builder().name("bullet").weight(700).build());
    add(gtk::TextTag::builder().name("table").family("monospace").build());
    for d in 1..=6 {
        add(gtk::TextTag::builder().name(format!("indent{d}")).left_margin(8 + 20 * d).build());
    }
}

impl Preview {
    /// `open` opens a linked file in Fern (relative links).
    pub fn new(source: &Rc<Editor>, open: Rc<dyn Fn(PathBuf)>) -> Rc<Preview> {
        let view = gtk::TextView::builder()
            .editable(false)
            .cursor_visible(false)
            .wrap_mode(gtk::WrapMode::WordChar)
            .left_margin(28)
            .right_margin(28)
            .top_margin(16)
            .bottom_margin(64)
            .pixels_below_lines(2)
            .build();
        view.add_css_class("fern-markdown");
        make_tags(&view.buffer());
        let root = gtk::ScrolledWindow::builder().child(&view).hexpand(true).vexpand(true).build();
        let p = Rc::new(Preview {
            root,
            source: Rc::downgrade(source),
            view,
            links: RefCell::default(),
            timer: RefCell::default(),
        });
        p.refresh();

        // Re-render after typing pauses.
        let w = Rc::downgrade(&p);
        source.buffer.connect_changed(move |_| {
            let Some(p) = w.upgrade() else { return };
            if let Some(id) = p.timer.take() {
                id.remove();
            }
            let w = Rc::downgrade(&p);
            let id = glib::timeout_add_local_once(Duration::from_millis(300), move || {
                if let Some(p) = w.upgrade() {
                    p.timer.take();
                    p.refresh();
                }
            });
            p.timer.replace(Some(id));
        });

        // Follow the source's scroll position, proportionally.
        if let Some(src) = source.view.vadjustment() {
            let w = Rc::downgrade(&p);
            src.connect_value_changed(move |a| {
                let Some(p) = w.upgrade() else { return };
                let range = a.upper() - a.page_size();
                if range <= 0.0 {
                    return;
                }
                let dst = p.root.vadjustment();
                dst.set_value((a.value() / range) * (dst.upper() - dst.page_size()));
            });
        }

        // Links: web links in the browser, relative ones in Fern.
        let click = gtk::GestureClick::new();
        let w = Rc::downgrade(&p);
        click.connect_released(move |_, _, x, y| {
            let Some(p) = w.upgrade() else { return };
            let (bx, by) = p.view.window_to_buffer_coords(gtk::TextWindowType::Widget, x as i32, y as i32);
            let Some(it) = p.view.iter_at_location(bx, by) else { return };
            let off = it.offset() as usize;
            let url = p.links.borrow().iter().find(|(a, b, _)| (*a..*b).contains(&off)).map(|l| l.2.clone());
            let Some(url) = url else { return };
            if url.contains("://") || url.starts_with("mailto:") {
                gtk::UriLauncher::new(&url).launch(p.root.root().and_downcast_ref::<gtk::Window>(), gtk::gio::Cancellable::NONE, |_| {});
            } else if let Some(dir) = p.source.upgrade().and_then(|e| e.path.borrow().as_ref().and_then(|f| f.parent().map(PathBuf::from))) {
                let target = url.split('#').next().unwrap_or("");
                if !target.is_empty() {
                    open(dir.join(target));
                }
            }
        });
        p.view.add_controller(click);
        p
    }

    pub fn title(&self) -> String {
        self.source.upgrade().map(|e| format!("Preview {}", e.title())).unwrap_or_else(|| "Preview".into())
    }

    fn refresh(&self) {
        let Some(src) = self.source.upgrade() else { return };
        let (s, e) = src.buffer.bounds();
        let md = src.buffer.text(&s, &e, true).to_string();
        let r = render(&md);
        let adj = self.root.vadjustment();
        let keep = adj.value();
        let buf = self.view.buffer();
        buf.set_text("");
        let mut end = buf.end_iter();
        for (text, tags) in &r.runs {
            let names: Vec<&str> = tags.iter().map(String::as_str).collect();
            buf.insert_with_tags_by_name(&mut end, text, &names);
        }
        self.links.replace(r.links);
        // Keep the reading position across re-renders.
        glib::idle_add_local_once(move || adj.set_value(keep));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(r: &Rendered) -> String {
        r.runs.iter().map(|(t, _)| t.as_str()).collect()
    }

    fn tags_of<'a>(r: &'a Rendered, needle: &str) -> &'a [String] {
        &r.runs.iter().find(|(t, _)| t.contains(needle)).unwrap().1
    }

    #[test]
    fn renders_blocks_and_inline_styles() {
        let r = render("# Title\n\nSome **bold** and `code`.\n\n- one\n- two\n\n1. first\n2. second\n");
        let t = text(&r);
        assert!(t.starts_with("Title\n\nSome bold and code."), "{t:?}");
        assert!(t.contains("• one\n• two"), "{t:?}");
        assert!(t.contains("1. first\n2. second"), "{t:?}");
        assert_eq!(tags_of(&r, "Title"), ["h1"]);
        assert!(tags_of(&r, "bold").contains(&"strong".to_string()));
        assert!(tags_of(&r, "code").contains(&"code".to_string()));
    }

    #[test]
    fn html_shows_text_and_image_alt() {
        assert_eq!(html_text("<p align=\"center\">\n  <img src=\"a.png\" alt=\"NIDM: the list\">\n</p>"), "🖼 NIDM: the list");
        assert_eq!(html_text("<!-- note -->"), "");
        assert_eq!(html_text("<b>bold</b>"), "bold");
    }

    #[test]
    fn records_links() {
        let r = render("See [the docs](docs/README.md) now.");
        assert_eq!(r.links.len(), 1);
        let (a, b, url) = &r.links[0];
        let t: Vec<char> = text(&r).chars().collect();
        assert_eq!(t[*a..*b].iter().collect::<String>(), "the docs");
        assert_eq!(url, "docs/README.md");
    }
}
