//! One editor tab: a source view with minimap, find/replace bar, file state
//! and its link to a language server.

use crate::document::Document;
use crate::editing::AutoClose;
use crate::folding::Folding;
use crate::lsp::providers;
use crate::multicursor;
use crate::settings::Settings;
use crate::view::FernView;
use adw::prelude::*;
use gtk::glib;
use serde_json::json;
use sourceview5::prelude::*;
use std::cell::{Cell, RefCell};

use std::rc::Rc;

pub struct FindBar {
    pub revealer: gtk::Revealer,
    pub entry: gtk::SearchEntry,
    replace_row: gtk::Box,
    replace_entry: gtk::Entry,
    count: gtk::Label,
    pub settings: sourceview5::SearchSettings,
    pub context: sourceview5::SearchContext,
}

/// One view of a document: what an editor tab shows. Several views can
/// share a document (split editors); `Deref` reaches the document's state.
pub struct Editor {
    pub doc: Rc<Document>,
    pub root: gtk::Box,
    pub view: FernView,
    map: sourceview5::Map,
    change_gutter: crate::diff::ChangeGutter,
    pub find: FindBar,
    pub folding: Rc<Folding>,
    auto_close: AutoClose,
    auto_close_on: Cell<bool>,
    fold_timer: RefCell<Option<glib::SourceId>>,
    pub intel: crate::intel::State,
    pub git: crate::editor_git::State,
    colors: crate::colors::ColorGutter,
    colors_on: Cell<bool>,
    pub breakpoints: crate::debug::BreakpointGutter,
    /// The Ctrl+hover link on show, as char offsets.
    link: Cell<Option<(i32, i32)>>,
    /// Runs before `goto` moves the caret, for Go Back.
    pub on_jump: RefCell<Option<Rc<dyn Fn()>>>,
    pub smart: crate::smart_select::State,
    pub conflicts: crate::conflicts::State,
    pub runnables: crate::runnables::State,
}

impl std::ops::Deref for Editor {
    type Target = Document;
    fn deref(&self) -> &Document {
        &self.doc
    }
}

impl Editor {
    pub fn new(settings: &Settings, untitled: u32) -> Rc<Editor> {
        Editor::with_doc(settings, Document::new(untitled))
    }

    /// Another view of this editor's document, for a split.
    pub fn split(&self, settings: &Settings) -> Rc<Editor> {
        Editor::with_doc(settings, self.doc.clone())
    }

    pub fn with_doc(settings: &Settings, doc: Rc<Document>) -> Rc<Editor> {
        let buffer = doc.buffer.clone();
        let view = FernView::with_buffer(&buffer);
        view.set_show_line_numbers(true);
        view.set_auto_indent(true);
        view.set_indent_on_tab(true);
        view.set_smart_backspace(true);
        // Tab and Shift+Tab move between a snippet's tab stops.
        view.set_enable_snippets(true);
        view.set_smart_home_end(sourceview5::SmartHomeEndType::Before);
        view.set_monospace(true);
        view.set_hexpand(true);
        view.set_vexpand(true);
        view.set_left_margin(6);
        view.set_bottom_margin(200);
        view.add_css_class("fern-editor");

        let scrolled = gtk::ScrolledWindow::builder().child(&view).hexpand(true).build();
        crate::scroll_lock::install(&scrolled);
        let map = sourceview5::Map::new();
        map.set_view(&view);
        map.add_css_class("fern-minimap");

        let intel = crate::intel::State::new();
        let git = crate::editor_git::State::new();
        // Sticky scroll and the lightbulb float over the text, not the minimap.
        let text_overlay = gtk::Overlay::builder().child(&scrolled).hexpand(true).build();
        text_overlay.add_overlay(&intel.sticky);
        text_overlay.add_overlay(&intel.bulb);
        intel.text_overlay.replace(Some(text_overlay.clone()));
        let hbox = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        hbox.append(&text_overlay);
        hbox.append(&map);

        let find = FindBar::new(&buffer);
        // The find widget floats over the top-right of the text, as in VS Code.
        let overlay = gtk::Overlay::builder().child(&hbox).vexpand(true).build();
        overlay.add_overlay(&find.revealer);
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.append(&intel.crumbs);
        root.append(&overlay);


        let folding = Folding::new(&buffer, &view);
        let vadj = scrolled.vadjustment();
        let editor = Rc::new(Editor {
            doc,
            root,
            view,
            map,
            change_gutter: crate::diff::ChangeGutter::new(),
            find,
            folding,
            auto_close: AutoClose::default(),
            auto_close_on: Cell::new(true),
            fold_timer: RefCell::default(),
            intel,
            git,
            colors: crate::colors::ColorGutter::default(),
            colors_on: Cell::new(true),
            breakpoints: crate::debug::BreakpointGutter::default(),
            link: Cell::new(None),
            on_jump: RefCell::default(),
            smart: Default::default(),
            conflicts: Default::default(),
            runnables: Default::default(),
        });
        editor.find.connect(&editor);

        let completion = sourceview5::prelude::ViewExt::completion(&editor.view);
        completion.add_provider(&providers::CompletionProvider::new(&editor));
        completion.add_provider(&providers::SnippetProvider::new(&editor));
        let words = sourceview5::CompletionWords::new(Some("Words"));
        words.register(&editor.buffer);
        completion.add_provider(&words);
        completion.set_show_icons(true);
        // The first suggestion is selected, so Enter takes it (VS Code).
        completion.set_select_on_show(true);
        editor.view.hover().add_provider(&providers::HoverProvider::new(&editor));

        sourceview5::prelude::ViewExt::gutter(&editor.view, gtk::TextWindowType::Left)
            .insert(&editor.change_gutter, 100);
        sourceview5::prelude::ViewExt::gutter(&editor.view, gtk::TextWindowType::Left).insert(&editor.colors, 50);
        sourceview5::prelude::ViewExt::gutter(&editor.view, gtk::TextWindowType::Left).insert(&editor.breakpoints, -50);
        // Line numbers sit beside the code, below any lens over the line.
        let mut child = sourceview5::prelude::ViewExt::gutter(&editor.view, gtk::TextWindowType::Left).first_child();
        while let Some(w) = child {
            if let Some(t) = w.downcast_ref::<sourceview5::GutterRendererText>() {
                t.set_alignment_mode(sourceview5::GutterRendererAlignmentMode::First);
                t.set_yalign(1.0);
            }
            child = w.next_sibling();
        }
        let weak = Rc::downgrade(&editor);
        editor.colors.connect_pick(move |line| {
            if let Some(e) = weak.upgrade() {
                e.pick_color(line);
            }
        });
        editor.doc.add_gutter(&editor.change_gutter);

        // Typing in this view (not another view of the same file) may ask
        // for signature help.
        let weak = Rc::downgrade(&editor);
        editor.buffer.connect_insert_text(move |_, _, text| {
            if let Some(e) = weak.upgrade()
                && e.view.has_focus() {
                    crate::intel::typed(&e, text);
                }
        });
        let weak = Rc::downgrade(&editor);
        editor.buffer.connect_changed(move |_| {
            if let Some(e) = weak.upgrade() {
                e.schedule_structure();
            }
        });

        editor.setup_ctrl_links();

        // Multi-cursor typing and auto-closing see keys before the text view.
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&editor);
        keys.connect_key_pressed(move |_, key, _, state| {
            let Some(e) = weak.upgrade() else { return glib::Propagation::Proceed };
            if key == gtk::gdk::Key::Escape && crate::intel::close_popups(&e) {
                return glib::Propagation::Stop;
            }
            if multicursor::active(&e.view) {
                let unit = if e.view.is_insert_spaces_instead_of_tabs() {
                    " ".repeat(e.view.tab_width() as usize)
                } else {
                    "\t".to_string()
                };
                if multicursor::handle_key(&e.view, key, state, &unit, e.auto_close_on.get()) {
                    return glib::Propagation::Stop;
                }
                return glib::Propagation::Proceed;
            }
            if e.auto_close_on.get() && e.auto_close.key(&e.buffer, key, state, &e.source_language_id().unwrap_or_default()) {
                e.view.scroll_mark_onscreen(&e.buffer.get_insert());
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        editor.view.add_controller(keys);

        // Alt+click adds a cursor; a plain click goes back to one.
        let click = gtk::GestureClick::new();
        click.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&editor);
        click.connect_pressed(move |g, _, x, y| {
            let Some(e) = weak.upgrade() else { return };
            let state = g.current_event_state();
            let alt = state.contains(gtk::gdk::ModifierType::ALT_MASK);
            if alt && state.contains(gtk::gdk::ModifierType::SHIFT_MASK) {
                // Shift+Alt+drag: column selection, below.
            } else if alt {
                let (bx, by) = e.view.window_to_buffer_coords(gtk::TextWindowType::Widget, x as i32, y as i32);
                if let Some(it) = e.view.iter_at_location(bx, by) {
                    multicursor::toggle_at(&e.view, &it);
                    g.set_state(gtk::EventSequenceState::Claimed);
                }
            } else if multicursor::active(&e.view) {
                multicursor::clear(&e.view);
            }
        });
        editor.view.add_controller(click);

        // Shift+Alt+drag selects a column: a cursor on each line.
        let drag = gtk::GestureDrag::new();
        drag.set_propagation_phase(gtk::PropagationPhase::Capture);
        let from: Rc<Cell<Option<(i32, i32)>>> = Rc::default();
        let (weak, f) = (Rc::downgrade(&editor), from.clone());
        drag.connect_drag_begin(move |g, x, y| {
            let Some(e) = weak.upgrade() else { return };
            let box_mods = gtk::gdk::ModifierType::SHIFT_MASK | gtk::gdk::ModifierType::ALT_MASK;
            if !g.current_event_state().contains(box_mods) {
                f.set(None);
                g.set_state(gtk::EventSequenceState::Denied);
                return;
            }
            g.set_state(gtk::EventSequenceState::Claimed);
            let start = e.view.window_to_buffer_coords(gtk::TextWindowType::Widget, x as i32, y as i32);
            f.set(Some(start));
            multicursor::box_select(&e.view, start, start);
            e.view.grab_focus();
        });
        let (weak, f) = (Rc::downgrade(&editor), from);
        drag.connect_drag_update(move |g, dx, dy| {
            let (Some(e), Some(start)) = (weak.upgrade(), f.get()) else { return };
            let Some((x, y)) = g.start_point() else { return };
            let to = e.view.window_to_buffer_coords(gtk::TextWindowType::Widget, (x + dx) as i32, (y + dy) as i32);
            multicursor::box_select(&e.view, start, to);
        });
        editor.view.add_controller(drag);

        crate::intel::install(&editor, &vadj);
        crate::linked::install(&editor);
        crate::editor_git::install(&editor);
        crate::conflicts::install(&editor);
        crate::runnables::install(&editor);
        let weak = Rc::downgrade(&editor);
        vadj.connect_value_changed(move |_| {
            if let Some(e) = weak.upgrade()
                && e.brackets_on.get() {
                    e.brackets.scrolled(e.view.upcast_ref());
                }
        });

        // Strings and comments are known once highlighted, which happens
        // in the background: rescan then, so their brackets stay plain.
        let weak = Rc::downgrade(&editor);
        editor.buffer.connect_highlight_updated(move |_, _, _| {
            if let Some(e) = weak.upgrade()
                && e.brackets_on.get() {
                    e.brackets.schedule(&e.view);
                }
        });

        editor.apply_settings(settings);
        editor
    }

    pub fn apply_settings(&self, s: &Settings) {
        if self.colors_on.replace(s.color_swatches) != s.color_swatches {
            self.update_colors();
        }
        self.view.set_show_line_numbers(s.line_numbers);
        self.buffer.set_highlight_matching_brackets(s.bracket_matching);
        self.view.set_show_right_margin(s.ruler > 0);
        if s.ruler > 0 {
            self.view.set_right_margin_position(s.ruler);
        }
        let drawer = self.view.space_drawer();
        let types = sourceview5::SpaceTypeFlags::SPACE | sourceview5::SpaceTypeFlags::TAB;
        drawer.set_types_for_locations(sourceview5::SpaceLocationFlags::ALL, sourceview5::SpaceTypeFlags::NONE);
        match s.render_whitespace.as_str() {
            "all" => drawer.set_types_for_locations(sourceview5::SpaceLocationFlags::ALL, types),
            "trailing" => drawer.set_types_for_locations(sourceview5::SpaceLocationFlags::TRAILING, types),
            _ => {}
        }
        drawer.set_enable_matrix(s.render_whitespace != "none");
        self.view.set_tab_width(s.tab_width);
        self.view.set_indent_width(-1);
        self.view.set_insert_spaces_instead_of_tabs(s.insert_spaces);
        self.view.set_highlight_current_line(s.highlight_current_line);
        self.view.set_wrap_mode(if s.word_wrap { gtk::WrapMode::WordChar } else { gtk::WrapMode::None });
        self.map.set_visible(s.minimap);
        self.view.set_guides(s.indent_guides);
        self.auto_close_on.set(s.auto_close_brackets);
        self.intel.sticky_on.set(s.sticky_scroll);
        self.git.on.set(s.inline_blame);
        self.intel.inlays_on.set(s.inlay_hints);
        // Turned on, they come with the next symbols refresh.
        self.intel.lenses_on.set(s.code_lens);
        if !s.code_lens {
            self.view.set_lenses(Vec::new());
        }
        if !s.inlay_hints {
            crate::intel::clear_inlays(self);
        }
        if self.brackets_on.replace(s.bracket_pair_colors) && !s.bracket_pair_colors {
            self.brackets.clear(&self.buffer);
        } else if s.bracket_pair_colors {
            self.brackets.schedule(&self.view);
        }
    }

    /// Folding ranges and bracket colors, recomputed after edits settle.
    fn schedule_structure(self: &Rc<Self>) {
        if self.brackets_on.get() {
            self.brackets.schedule(&self.view);
        }
        if let Some(id) = self.fold_timer.take() {
            id.remove();
        }
        let weak = Rc::downgrade(self);
        let id = glib::timeout_add_local_once(std::time::Duration::from_millis(400), move || {
            let Some(e) = weak.upgrade() else { return };
            e.fold_timer.take();
            e.update_fold_ranges();
            crate::intel::update_symbols(&e);
            crate::intel::schedule_inlays(&e);
            e.update_colors();
        });
        self.fold_timer.replace(Some(id));
    }

    fn color_rules(&self) -> Vec<Rc<crate::colors::Rule>> {
        let lang = self.source_language_id().map(|l| crate::lsp::language_id(&l).to_string()).unwrap_or_default();
        crate::extensions::color_rules(&lang)
    }

    /// Swatches for the first color on each line.
    pub fn update_colors(&self) {
        let rules = if self.colors_on.get() { self.color_rules() } else { Vec::new() };
        let mut colors = std::collections::HashMap::new();
        if !rules.is_empty() && self.buffer.line_count() < 20_000 {
            let r: Vec<&crate::colors::Rule> = rules.iter().map(|r| &**r).collect();
            let (s, e) = self.buffer.bounds();
            let text = self.buffer.text(&s, &e, true);
            for (i, line) in text.lines().enumerate() {
                if let Some(f) = crate::colors::find(&r, line) {
                    let [red, g, b, a] = f.rgba;
                    colors.insert(i as u32, gtk::gdk::RGBA::new(red as f32, g as f32, b as f32, a as f32));
                }
            }
        }
        self.colors.set_colors(colors);
    }

    /// Opens a color picker for the color on `line` and writes the choice
    /// back in the same format.
    fn pick_color(self: &Rc<Self>, line: u32) {
        let rules = self.color_rules();
        let r: Vec<&crate::colors::Rule> = rules.iter().map(|r| &**r).collect();
        let Some(start) = self.buffer.iter_at_line(line as i32) else { return };
        let mut end = start;
        if !end.ends_line() {
            end.forward_to_line_end();
        }
        let text = self.buffer.text(&start, &end, true).to_string();
        let Some(found) = crate::colors::find(&r, &text) else { return };
        let [red, g, b, a] = found.rgba;
        let dialog = gtk::ColorDialog::builder().title("Pick a Color").with_alpha(true).build();
        let window = self.view.root().and_downcast::<gtk::Window>();
        let weak = Rc::downgrade(self);
        let initial = gtk::gdk::RGBA::new(red as f32, g as f32, b as f32, a as f32);
        dialog.choose_rgba(window.as_ref(), Some(&initial), None::<&gtk::gio::Cancellable>, move |res| {
            let (Some(e), Ok(c)) = (weak.upgrade(), res) else { return };
            let rules = e.color_rules();
            let r: Vec<&crate::colors::Rule> = rules.iter().map(|r| &**r).collect();
            let rgba = [c.red() as f64, c.green() as f64, c.blue() as f64, c.alpha() as f64];
            let Some(new) = crate::colors::rewrite(&r, &found, rgba) else { return };
            // Only if the line still has that color where it was.
            let Some(mut s) = e.buffer.iter_at_line_offset(line as i32, found.start as i32) else { return };
            let Some(mut t) = e.buffer.iter_at_line_offset(line as i32, found.end as i32) else { return };
            if crate::colors::find(&r, &e.buffer.text(&s, &t, true)).is_none_or(|f| f.rgba != found.rgba) {
                return;
            }
            e.buffer.begin_user_action();
            e.buffer.delete(&mut s, &mut t);
            e.buffer.insert(&mut s, &new);
            e.buffer.end_user_action();
        });
    }

    /// From the language server when it offers folding ranges, else indentation.
    pub fn update_fold_ranges(self: &Rc<Self>) {
        let Some((client, uri)) = self.lsp_link().filter(|(c, _)| c.has_capability("foldingRangeProvider")) else {
            self.folding.compute_indent_ranges();
            crate::intel::update_sticky(self);
            return;
        };
        self.flush_changes();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let reply = client.request("textDocument/foldingRange", json!({"textDocument": {"uri": uri}})).await;
            let Some(e) = weak.upgrade() else { return };
            match reply {
                Ok(serde_json::Value::Array(list)) => {
                    let ranges = list
                        .iter()
                        .filter_map(|r| Some((r["startLine"].as_i64()? as i32, r["endLine"].as_i64()? as i32)))
                        .collect();
                    e.folding.set_ranges(ranges);
                }
                _ => e.folding.compute_indent_ranges(),
            }
            crate::intel::update_sticky(&e);
        });
    }

    /// Holding Ctrl over a symbol underlines it and shows a hand, as in
    /// VS Code: Ctrl+click goes to its definition (handled by the window).
    fn setup_ctrl_links(self: &Rc<Self>) {
        let pointer: Rc<Cell<Option<(f64, f64)>>> = Rc::default();
        // Ctrl as its own key presses say: motion events GTK makes after a
        // redraw do not always carry the modifiers.
        let ctrl_down: Rc<Cell<bool>> = Rc::default();
        let motion = gtk::EventControllerMotion::new();
        let (weak, p, c) = (Rc::downgrade(self), pointer.clone(), ctrl_down.clone());
        motion.connect_motion(move |m, x, y| {
            p.set(Some((x, y)));
            if let Some(e) = weak.upgrade() {
                let ctrl = c.get() || m.current_event_state().contains(gtk::gdk::ModifierType::CONTROL_MASK);
                e.show_link(if ctrl { Some((x, y)) } else { None });
            }
        });
        // Leaving for the hover popup keeps the link while Ctrl is held.
        let (weak, p, c) = (Rc::downgrade(self), pointer.clone(), ctrl_down.clone());
        motion.connect_leave(move |_| {
            p.set(None);
            if !c.get()
                && let Some(e) = weak.upgrade()
            {
                e.show_link(None);
            }
        });
        self.view.add_controller(motion);
        // Capture: the text view consumes plain modifier presses.
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let is_ctrl = |k: gtk::gdk::Key| matches!(k, gtk::gdk::Key::Control_L | gtk::gdk::Key::Control_R);
        let (weak, p, c) = (Rc::downgrade(self), pointer.clone(), ctrl_down.clone());
        keys.connect_key_pressed(move |_, key, _, _| {
            if is_ctrl(key) {
                c.set(true);
                if let Some(e) = weak.upgrade() {
                    e.show_link(p.get());
                }
            }
            glib::Propagation::Proceed
        });
        let (weak, c) = (Rc::downgrade(self), ctrl_down.clone());
        keys.connect_key_released(move |_, key, _, _| {
            if is_ctrl(key) {
                c.set(false);
                if let Some(e) = weak.upgrade() {
                    e.show_link(None);
                }
            }
        });
        // Ctrl let go elsewhere (after Ctrl+Tab, say) must not leave it on.
        let (weak, c) = (Rc::downgrade(self), ctrl_down);
        let focus = gtk::EventControllerFocus::new();
        focus.connect_leave(move |_| {
            c.set(false);
            if let Some(e) = weak.upgrade() {
                e.show_link(None);
            }
        });
        self.view.add_controller(keys);
        self.view.add_controller(focus);
    }

    /// The web link `it` is on, if any: its bounds and the URL.
    pub fn url_at(&self, it: &gtk::TextIter) -> Option<(gtk::TextIter, gtk::TextIter, String)> {
        static URL: std::sync::LazyLock<regex::Regex> =
            std::sync::LazyLock::new(|| regex::Regex::new(r#"https?://[^\s'"<>()\[\]{}`]+"#).unwrap());
        let line_start = self.buffer.iter_at_line(it.line())?;
        let mut line_end = line_start;
        if !line_end.ends_line() {
            line_end.forward_to_line_end();
        }
        let text = line_start.text(&line_end).to_string();
        let col = it.line_offset() as usize;
        URL.find_iter(&text).find_map(|m| {
            // A sentence's full stop or comma is not part of the link.
            let url = m.as_str().trim_end_matches(['.', ',', ';', ':', '!', '?']);
            let start = text[..m.start()].chars().count();
            let end = start + url.chars().count();
            (start..end).contains(&col).then(|| {
                let line = it.line();
                let a = self.buffer.iter_at_line_offset(line, start as i32)?;
                let b = self.buffer.iter_at_line_offset(line, end as i32)?;
                Some((a, b, url.to_string()))
            })?
        })
    }

    /// Underlines the symbol at widget point `at` (None clears it).
    fn show_link(&self, at: Option<(f64, f64)>) {
        if at.is_none() && self.link.get().is_none() {
            return;
        }
        let Some(tag) = self.buffer.tag_table().lookup("fern-link") else { return };
        let word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
        let range = at.and_then(|(x, y)| {
            let (bx, by) = self.view.window_to_buffer_coords(gtk::TextWindowType::Widget, x as i32, y as i32);
            let it = self.view.iter_at_location(bx, by)?;
            if let Some((a, b, _)) = self.url_at(&it) {
                return Some((a, b));
            }
            if self.lsp_link().is_none() || !word(it.char()) {
                return None;
            }
            let (mut start, mut end) = (it, it);
            while start.backward_char() {
                if !word(start.char()) {
                    start.forward_char();
                    break;
                }
            }
            while word(end.char()) && end.forward_char() {}
            Some((start, end))
        });
        // Only a change touches the buffer: each one redraws the view.
        let offsets = range.map(|(a, b)| (a.offset(), b.offset()));
        if offsets == self.link.get() {
            return;
        }
        if let Some((a, b)) = self.link.replace(offsets) {
            self.buffer.remove_tag(&tag, &self.buffer.iter_at_offset(a), &self.buffer.iter_at_offset(b));
        }
        match range {
            Some((start, end)) => {
                self.buffer.apply_tag(&tag, &start, &end);
                self.view.set_cursor_from_name(Some("pointer"));
            }
            None => self.view.set_cursor_from_name(Some("text")),
        }
    }

    /// Marks the line the debugger stopped at (None clears it).
    pub fn set_debug_line(&self, line: Option<u32>) {
        let table = self.buffer.tag_table();
        let tag = table.lookup("fern-debug-line").unwrap_or_else(|| {
            let t = gtk::TextTag::builder().name("fern-debug-line").paragraph_background_rgba(&gtk::gdk::RGBA::new(0.96, 0.76, 0.07, 0.22)).build();
            table.add(&t);
            t
        });
        let (s, e) = self.buffer.bounds();
        self.buffer.remove_tag(&tag, &s, &e);
        self.breakpoints.set_current(line);
        if let Some(l) = line
            && let Some(start) = self.buffer.iter_at_line(l as i32)
        {
            let mut end = start;
            end.forward_line();
            self.buffer.apply_tag(&tag, &start, &end);
        }
    }

    /// The document's diagnostics, and each problem line's message at its end.
    pub fn show_diagnostics(&self, diags: Vec<crate::lsp::Diag>) {
        use crate::view::{EndSource, EndTone};
        let ends = crate::lsp::inline_problems(&diags)
            .into_iter()
            .map(|(line, severity, text)| {
                let tone = match severity {
                    1 => EndTone::Error,
                    2 => EndTone::Warning,
                    _ => EndTone::Info,
                };
                (line as i32, text, tone)
            })
            .collect();
        self.view.set_line_ends(EndSource::Problem, ends);
        self.set_diagnostics(diags);
    }

    pub fn set_closing_labels(&self, labels: &[(i32, String)]) {
        let ends = labels.iter().map(|(line, text)| (*line, text.clone(), crate::view::EndTone::Dim)).collect();
        self.view.set_line_ends(crate::view::EndSource::Closing, ends);
    }

    /// A click on a change bar.
    pub fn change_gutter_activate(&self, cb: Box<dyn Fn(u32)>) {
        self.change_gutter.set_on_activate(cb);
    }

    pub fn set_scheme(&self, id: &str) {
        let mgr = sourceview5::StyleSchemeManager::default();
        let scheme = mgr.scheme(id).or_else(|| mgr.scheme("Adwaita"));
        self.buffer.set_style_scheme(scheme.as_ref());
        let dark = id.to_lowercase().contains("dark") || adw::StyleManager::default().is_dark();
        self.brackets.set_dark(dark);
    }









    pub fn cursor(&self) -> (i32, i32) {
        let iter = self.buffer.iter_at_mark(&self.buffer.get_insert());
        (iter.line(), iter.line_offset())
    }

    pub fn goto(&self, line: i32, col: i32) {
        let jump = self.on_jump.borrow().clone();
        if let Some(f) = jump {
            f();
        }
        let iter = self
            .buffer
            .iter_at_line_offset(line.max(0), col.max(0))
            .or_else(|| self.buffer.iter_at_line(line.max(0)))
            .unwrap_or_else(|| self.buffer.end_iter());
        self.buffer.place_cursor(&iter);
        let view = self.view.clone();
        let mark = self.buffer.get_insert();
        // A newly opened view has no size yet; scroll once it is laid out.
        glib::idle_add_local_once(move || {
            view.scroll_to_mark(&mark, 0.0, true, 0.0, 0.3);
            keep_left(&view);
        });
        self.view.grab_focus();
    }

    /// `mode`: None toggles, Some(true) comments, Some(false) uncomments.
    pub fn comment_lines(&self, mode: Option<bool>) {
        let Some(prefix) = self.buffer.language().and_then(|l| l.metadata("line-comment-start")) else {
            return;
        };
        let prefix = prefix.to_string();
        let (s, e) = self.buffer.selection_bounds().unwrap_or_else(|| {
            let i = self.buffer.iter_at_mark(&self.buffer.get_insert());
            (i, i)
        });
        let first = s.line();
        let mut last = e.line();
        if e.line_offset() == 0 && last > first {
            last -= 1;
        }
        let line_text = |n: i32| {
            let start = self.buffer.iter_at_line(n).unwrap();
            let mut end = start;
            if !end.ends_line() {
                end.forward_to_line_end();
            }
            self.buffer.text(&start, &end, false).to_string()
        };
        let lines: Vec<String> = (first..=last).map(line_text).collect();
        let non_blank: Vec<&String> = lines.iter().filter(|l| !l.trim().is_empty()).collect();
        if non_blank.is_empty() {
            return;
        }
        let all_commented = non_blank.iter().all(|l| l.trim_start().starts_with(&prefix));
        let uncomment = match mode {
            Some(add) => !add,
            None => all_commented,
        };

        let indent = non_blank
            .iter()
            .map(|l| l.chars().take_while(|c| c.is_whitespace()).count())
            .min()
            .unwrap_or(0) as i32;
        self.buffer.begin_user_action();
        for (n, text) in (first..=last).zip(&lines) {
            if text.trim().is_empty() {
                continue;
            }
            let mut it = self.buffer.iter_at_line(n).unwrap();
            if uncomment {
                if !text.trim_start().starts_with(&prefix) {
                    continue;
                }
                let lead = text.chars().take_while(|c| c.is_whitespace()).count() as i32;
                it.forward_chars(lead);
                let mut end = it;
                end.forward_chars(prefix.chars().count() as i32);
                if end.char() == ' ' {
                    end.forward_char();
                }
                self.buffer.delete(&mut it, &mut end);
            } else {
                it.forward_chars(indent);
                self.buffer.insert(&mut it, &format!("{prefix} "));
            }
        }
        self.buffer.end_user_action();
    }


    // ---- VS Code line commands ----

    fn insert_iter(&self) -> gtk::TextIter {
        self.buffer.iter_at_mark(&self.buffer.get_insert())
    }

    /// First and last line touched by the selection (or the caret line).
    fn line_span(&self) -> (i32, i32) {
        let (s, e) = self.selection();
        let mut last = e.line();
        if e.line_offset() == 0 && last > s.line() {
            last -= 1;
        }
        (s.line(), last)
    }

    /// Start of `first` to the start of the line after `last` (or buffer end).
    fn lines_range(&self, first: i32, last: i32) -> (gtk::TextIter, gtk::TextIter) {
        let start = self.buffer.iter_at_line(first).unwrap_or_else(|| self.buffer.end_iter());
        let end = self.buffer.iter_at_line(last + 1).unwrap_or_else(|| self.buffer.end_iter());
        (start, end)
    }

    fn place(&self, line: i32, col: i32) {
        let iter = self
            .buffer
            .iter_at_line_offset(line, col)
            .or_else(|| {
                self.buffer.iter_at_line(line).map(|mut i| {
                    if !i.ends_line() {
                        i.forward_to_line_end();
                    }
                    i
                })
            })
            .unwrap_or_else(|| self.buffer.end_iter());
        self.buffer.place_cursor(&iter);
        self.view.scroll_mark_onscreen(&self.buffer.get_insert());
    }

    pub fn delete_line(&self) {
        let (first, last) = self.line_span();
        let col = self.insert_iter().line_offset();
        let (mut s, mut e) = self.lines_range(first, last);
        // Deleting the final line: take the newline before it instead.
        if e.is_end() && first > 0 && e.line() == last {
            s.backward_char();
        }
        self.buffer.begin_user_action();
        self.buffer.delete(&mut s, &mut e);
        self.buffer.end_user_action();
        let line = first.min(self.buffer.line_count() - 1);
        self.place(line, col);
    }

    pub fn insert_line(&self, below: bool) {
        let line = self.insert_iter().line();
        let indent = {
            let s = self.buffer.iter_at_line(line).unwrap();
            let mut e = s;
            while !e.ends_line() && e.char().is_whitespace() {
                e.forward_char();
            }
            self.buffer.text(&s, &e, false).to_string()
        };
        self.buffer.begin_user_action();
        if below {
            let mut it = self.buffer.iter_at_line(line).unwrap();
            if !it.ends_line() {
                it.forward_to_line_end();
            }
            self.buffer.insert(&mut it, &format!("\n{indent}"));
            self.buffer.place_cursor(&it);
        } else {
            let mut it = self.buffer.iter_at_line(line).unwrap();
            self.buffer.insert(&mut it, &format!("{indent}\n"));
            let target = self.buffer.iter_at_line_offset(line, indent.chars().count() as i32).unwrap();
            self.buffer.place_cursor(&target);
        }
        self.buffer.end_user_action();
        self.view.scroll_mark_onscreen(&self.buffer.get_insert());
    }

    /// Text of lines `a..=b` without the final line's newline, and its range.
    fn line_block(&self, a: i32, b: i32) -> (gtk::TextIter, gtk::TextIter, String) {
        let s = self.buffer.iter_at_line(a).unwrap_or_else(|| self.buffer.end_iter());
        let mut e = self.buffer.iter_at_line(b).unwrap_or_else(|| self.buffer.end_iter());
        if !e.ends_line() {
            e.forward_to_line_end();
        }
        let text = self.buffer.text(&s, &e, true).to_string();
        (s, e, text)
    }

    /// Moves (or with `copy`, duplicates) the selected lines one line up or down.
    pub fn shift_lines(&self, down: bool, copy: bool) {
        let (first, last) = self.line_span();
        if !copy && ((down && last + 1 >= self.buffer.line_count()) || (!down && first == 0)) {
            return;
        }
        let (sel_s, sel_e) = self.selection();
        let (s_line, s_col, e_line, e_col) = (sel_s.line(), sel_s.line_offset(), sel_e.line(), sel_e.line_offset());
        let count = last - first + 1;
        let (a, b) = match (copy, down) {
            (true, _) => (first, last),
            (false, true) => (first, last + 1),
            (false, false) => (first - 1, last),
        };
        let (mut s, mut e, text) = self.line_block(a, b);
        let mut lines: Vec<&str> = text.split('\n').collect();
        let replaced = if copy {
            format!("{text}\n{text}")
        } else {
            if down {
                lines.rotate_right(1);
            } else {
                lines.rotate_left(1);
            }
            lines.join("\n")
        };
        self.buffer.begin_user_action();
        self.buffer.delete(&mut s, &mut e);
        self.buffer.insert(&mut s, &replaced);
        self.buffer.end_user_action();
        let shift = match (copy, down) {
            (true, true) => count,
            (true, false) => 0,
            (false, true) => 1,
            (false, false) => -1,
        };
        let s = self.buffer.iter_at_line_offset(s_line + shift, s_col);
        let e = self.buffer.iter_at_line_offset(e_line + shift, e_col);
        if let (Some(s), Some(e)) = (s, e) {
            self.buffer.select_range(&e, &s);
        }
        self.view.scroll_mark_onscreen(&self.buffer.get_insert());
    }

    pub fn select_line(&self) {
        let (first, last) = self.line_span();
        let (s, e) = self.lines_range(first, last);
        // Repeated Ctrl+L extends the selection by one line, as in VS Code.
        let already = self.buffer.selection_bounds().is_some_and(|(a, b)| a == s && b == e);
        let (s, e) = if already { self.lines_range(first, last + 1) } else { (s, e) };
        self.buffer.select_range(&e, &s);
        self.view.scroll_mark_onscreen(&self.buffer.get_insert());
    }

    /// Ctrl+D: select the word under the caret, then the next occurrence.
    pub fn select_next_match(&self) {
        if let Some((s, e)) = self.buffer.selection_bounds() {
            let needle = self.buffer.text(&s, &e, false).to_string();
            let found = e
                .forward_search(&needle, gtk::TextSearchFlags::TEXT_ONLY, None)
                .or_else(|| self.buffer.start_iter().forward_search(&needle, gtk::TextSearchFlags::TEXT_ONLY, None));
            if let Some((ms, me)) = found {
                self.buffer.select_range(&me, &ms);
                self.view.scroll_to_iter(&mut ms.clone(), 0.1, false, 0.0, 0.0);
            }
            return;
        }
        let mut s = self.insert_iter();
        if s.inside_word() || s.ends_word() {
            if !s.starts_word() {
                s.backward_word_start();
            }
        } else {
            // Caret on whitespace or punctuation: take the next word.
            if !s.forward_word_end() {
                return;
            }
            s.backward_word_start();
        }
        let mut e = s;
        e.forward_word_end();
        if s < e {
            self.buffer.select_range(&e, &s);
        }
    }

    pub fn indent(&self, more: bool) {
        let (mut s, mut e) = self.selection();
        if more {
            self.view.indent_lines(&mut s, &mut e);
        } else {
            self.view.unindent_lines(&mut s, &mut e);
        }
    }

    pub fn jump_to_bracket(&self) {
        let it = self.insert_iter();
        let pairs = [('(', ')'), ('[', ']'), ('{', '}')];
        let mut probe = it;
        // Use the bracket at or just before the caret.
        let mut c = probe.char();
        if !pairs.iter().any(|(a, b)| *a == c || *b == c) {
            probe.backward_char();
            c = probe.char();
        }
        let Some(&(open, close)) = pairs.iter().find(|(a, b)| *a == c || *b == c) else { return };
        let forward = c == open;
        let mut depth = 0;
        let mut cur = probe;
        loop {
            let ch = cur.char();
            if ch == open {
                depth += if forward { 1 } else { -1 };
            } else if ch == close {
                depth += if forward { -1 } else { 1 };
            }
            if depth == 0 {
                if forward {
                    cur.forward_char();
                }
                self.buffer.place_cursor(&cur);
                self.view.scroll_mark_onscreen(&self.buffer.get_insert());
                return;
            }
            let moved = if forward { cur.forward_char() } else { cur.backward_char() };
            if !moved {
                return;
            }
        }
    }

    /// Ctrl+X / Ctrl+C with no selection act on the whole line. Returns false
    /// when there is a selection, so the normal clipboard handling runs.
    pub fn cut_or_copy_line(&self, cut: bool) -> bool {
        if self.buffer.has_selection() {
            return false;
        }
        let line = self.insert_iter().line();
        let (mut s, mut e) = self.lines_range(line, line);
        let mut text = self.buffer.text(&s, &e, true).to_string();
        if !text.ends_with('\n') {
            text.push('\n');
        }
        self.view.clipboard().set_text(&text);
        if cut {
            let col = self.insert_iter().line_offset();
            self.buffer.begin_user_action();
            self.buffer.delete(&mut s, &mut e);
            self.buffer.end_user_action();
            self.place(line.min(self.buffer.line_count() - 1), col);
        }
        true
    }

    pub fn redo(&self) {
        if self.buffer.can_redo() {
            self.buffer.redo();
        }
    }

    pub fn trim_trailing_whitespace(&self) {
        self.buffer.begin_user_action();
        for line in 0..self.buffer.line_count() {
            let Some(mut end) = self.buffer.iter_at_line(line) else { continue };
            if !end.ends_line() {
                end.forward_to_line_end();
            }
            let mut start = end;
            while start.line_offset() > 0 {
                let mut prev = start;
                prev.backward_char();
                if prev.char() == ' ' || prev.char() == '\t' {
                    start = prev;
                } else {
                    break;
                }
            }
            if start != end {
                self.buffer.delete(&mut start, &mut end);
            }
        }
        self.buffer.end_user_action();
    }

    pub fn ensure_final_newline(&self) {
        let end = self.buffer.end_iter();
        if self.buffer.char_count() > 0 && end.line_offset() != 0 {
            let mut end = end;
            self.buffer.insert(&mut end, "\n");
        }
    }

    pub fn find_step(&self, forward: bool) {
        let (s, e) = self.selection();
        if self.find.settings.search_text().is_none() {
            self.show_find(false);
            return;
        }
        self.find_from(if forward { &e } else { &s }, forward);
    }














}

impl FindBar {
    fn new(buffer: &sourceview5::Buffer) -> FindBar {
        let settings = sourceview5::SearchSettings::new();
        settings.set_wrap_around(true);
        let context = sourceview5::SearchContext::new(buffer, Some(&settings));
        context.set_highlight(false);

        let entry = gtk::SearchEntry::builder().placeholder_text("Find").width_chars(22).build();
        let count = gtk::Label::new(None);
        count.add_css_class("dim-label");
        count.add_css_class("caption");
        count.set_width_chars(10);

        let replace_entry = gtk::Entry::builder().placeholder_text("Replace").width_chars(22).build();
        let replace_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        replace_row.append(&replace_entry);
        replace_row.set_visible(false);

        let rows = gtk::Box::new(gtk::Orientation::Vertical, 4);
        rows.add_css_class("fern-find");
        let top = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        top.append(&entry);
        top.append(&count);
        rows.append(&top);
        rows.append(&replace_row);

        let revealer = gtk::Revealer::builder()
            .child(&rows)
            .transition_type(gtk::RevealerTransitionType::SlideDown)
            .halign(gtk::Align::End)
            .valign(gtk::Align::Start)
            .margin_end(110)
            .build();

        let bar = FindBar { revealer, entry, replace_row, replace_entry, count, settings, context };
        // Buttons are wired in `connect`, which needs the editor.
        bar.top_box().append(&bar.toggle("Aa", "Match case", "case-sensitive"));
        bar.top_box().append(&bar.toggle("W", "Whole word", "at-word-boundaries"));
        bar.top_box().append(&bar.toggle(".*", "Regular expression", "regex-enabled"));
        bar
    }

    fn top_box(&self) -> gtk::Box {
        let rows = self.revealer.child().unwrap().downcast::<gtk::Box>().unwrap();
        rows.first_child().unwrap().downcast::<gtk::Box>().unwrap()
    }

    fn toggle(&self, label: &str, tip: &str, prop: &str) -> gtk::ToggleButton {
        let b = gtk::ToggleButton::builder().label(label).tooltip_text(tip).build();
        b.add_css_class("flat");
        b.add_css_class("monospace");
        b.bind_property("active", &self.settings, prop).sync_create().build();
        b
    }

    fn connect(&self, editor: &Rc<Editor>) {
        let button = |icon: &str, tip: &str| {
            let b = gtk::Button::builder().icon_name(icon).tooltip_text(tip).build();
            b.add_css_class("flat");
            b
        };
        let prev = button("go-up-symbolic", "Previous match (Shift+Enter)");
        let next = button("go-down-symbolic", "Next match (Enter)");
        let close = button("window-close-symbolic", "Close (Escape)");
        let top = self.top_box();
        top.append(&prev);
        top.append(&next);
        top.append(&close);

        let replace = gtk::Button::with_label("Replace");
        let replace_all = gtk::Button::with_label("Replace All");
        self.replace_row.append(&replace);
        self.replace_row.append(&replace_all);

        let w = Rc::downgrade(editor);
        self.entry.connect_search_changed(move |entry| {
            let Some(e) = w.upgrade() else { return };
            let text = entry.text();
            e.find.settings.set_search_text((!text.is_empty()).then_some(text.as_str()));
            let (start, _) = e.buffer.selection_bounds().unwrap_or_else(|| {
                let i = e.buffer.iter_at_mark(&e.buffer.get_insert());
                (i, i)
            });
            e.find_from(&start, true);
        });
        let w = Rc::downgrade(editor);
        let next_match = move || {
            if let Some(e) = w.upgrade() {
                let (_, end) = e.selection();
                e.find_from(&end, true);
            }
        };
        let w = Rc::downgrade(editor);
        let prev_match = move || {
            if let Some(e) = w.upgrade() {
                let (start, _) = e.selection();
                e.find_from(&start, false);
            }
        };
        let n = next_match.clone();
        self.entry.connect_activate(move |_| n());
        let n = next_match.clone();
        next.connect_clicked(move |_| n());
        let p = prev_match.clone();
        prev.connect_clicked(move |_| p());
        let keys = gtk::EventControllerKey::new();
        keys.connect_key_pressed(move |_, key, _, state| {
            if key == gtk::gdk::Key::Return && state.contains(gtk::gdk::ModifierType::SHIFT_MASK) {
                prev_match();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        self.entry.add_controller(keys);

        let w = Rc::downgrade(editor);
        let hide = move || {
            if let Some(e) = w.upgrade() {
                e.hide_find();
            }
        };
        let h = hide.clone();
        self.entry.connect_stop_search(move |_| h());
        close.connect_clicked(move |_| hide());

        let w = Rc::downgrade(editor);
        self.replace_entry.connect_activate(move |_| {
            if let Some(e) = w.upgrade() {
                e.replace_one();
            }
        });
        let w = Rc::downgrade(editor);
        replace.connect_clicked(move |_| {
            if let Some(e) = w.upgrade() {
                e.replace_one();
            }
        });
        let w = Rc::downgrade(editor);
        replace_all.connect_clicked(move |_| {
            if let Some(e) = w.upgrade() {
                let text = e.find.replace_entry.text();
                let _ = e.find.context.replace_all(&text);
            }
        });

        let w = Rc::downgrade(editor);
        self.context.connect_occurrences_count_notify(move |_| {
            if let Some(e) = w.upgrade() {
                e.update_count();
            }
        });
    }
}

impl Editor {
    fn selection(&self) -> (gtk::TextIter, gtk::TextIter) {
        self.buffer.selection_bounds().unwrap_or_else(|| {
            let i = self.buffer.iter_at_mark(&self.buffer.get_insert());
            (i, i)
        })
    }

    fn find_from(&self, iter: &gtk::TextIter, forward: bool) {
        let found = if forward { self.find.context.forward(iter) } else { self.find.context.backward(iter) };
        if let Some((s, e, _)) = found {
            self.buffer.select_range(&s, &e);
            self.view.scroll_to_iter(&mut s.clone(), 0.0, true, 0.0, 0.3);
            keep_left(&self.view);
        }
        self.update_count();
    }

    fn update_count(&self) {
        let total = self.find.context.occurrences_count();
        let (s, e) = self.selection();
        let text = match total {
            -1 => String::new(),
            0 if !self.find.entry.text().is_empty() => "No results".into(),
            0 => String::new(),
            n => match self.find.context.occurrence_position(&s, &e) {
                p if p > 0 => format!("{p} of {n}"),
                _ => format!("{n} found"),
            },
        };
        self.find.count.set_text(&text);
    }

    fn replace_one(&self) {
        let (mut s, mut e) = self.selection();
        let text = self.find.replace_entry.text();
        if self.find.context.occurrence_position(&s, &e) > 0 {
            let _ = self.find.context.replace(&mut s, &mut e, &text);
        }
        let (_, end) = self.selection();
        self.find_from(&end, true);
    }

    pub fn show_find(&self, replace: bool) {
        if let Some((s, e)) = self.buffer.selection_bounds()
            && s.line() == e.line() {
                self.find.entry.set_text(&self.buffer.text(&s, &e, false));
            }
        self.find.replace_row.set_visible(replace);
        self.find.revealer.set_reveal_child(true);
        self.find.context.set_highlight(true);
        self.find.entry.grab_focus();
        self.find.entry.select_region(0, -1);
    }

    pub fn hide_find(&self) {
        self.find.revealer.set_reveal_child(false);
        self.find.context.set_highlight(false);
        self.view.grab_focus();
    }
}

/// Aligned scrolling also scrolls sideways to put the caret at the left edge;
/// undo that when the caret fits in the first screen width.
fn keep_left(view: &FernView) {
    let view = view.clone();
    glib::idle_add_local_once(move || {
        let buffer = view.buffer();
        let rect = view.iter_location(&buffer.iter_at_mark(&buffer.get_insert()));
        if let Some(h) = view.hadjustment()
            && (rect.x() as f64) < h.page_size() - 40.0 {
                h.set_value(0.0);
            }
    });
}
