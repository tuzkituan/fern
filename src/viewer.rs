//! A tab that shows a file instead of its text: images (SVG included) with
//! zoom, PDFs page by page (rendered by poppler's `pdftoppm`), video and
//! audio through GTK's GStreamer player, and CSV/TSV as a table.

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Image,
    Svg,
    Pdf,
    Media,
    Table,
}

impl Kind {
    /// Text files that open as a preview, with a button for their source.
    pub fn has_source(self) -> bool {
        matches!(self, Kind::Svg | Kind::Table)
    }
}

/// What kind of viewer a file opens in, by its extension; None for text.
pub fn kind(path: &Path) -> Option<Kind> {
    let ext = path.extension()?.to_str()?.to_lowercase();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" | "tif" | "tiff" | "avif" | "heic" | "tga" => Some(Kind::Image),
        "svg" => Some(Kind::Svg),
        "pdf" => Some(Kind::Pdf),
        "mp4" | "m4v" | "webm" | "mkv" | "mov" | "avi" | "ogv" | "mp3" | "wav" | "ogg" | "oga" | "flac" | "m4a" | "opus" | "aac" => Some(Kind::Media),
        "csv" | "tsv" => Some(Kind::Table),
        _ => None,
    }
}

const ZOOMS: [f64; 11] = [0.1, 0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0, 4.0, 8.0];
/// Width of a PDF page at 100%, in pixels, and how sharp pages are drawn.
const PDF_DPI: u32 = 144;

pub struct Viewer {
    pub root: gtk::Box,
    pub path: PathBuf,
    /// The picture of an image, or one per PDF page.
    pages: gtk::Box,
    pictures: RefCell<Vec<(gtk::Picture, i32, i32)>>,
    /// None fits the window.
    zoom: Cell<Option<f64>>,
    zoom_label: gtk::Label,
}

impl Viewer {
    /// `open_source` opens an SVG's or CSV's text in an editor.
    pub fn new(path: &Path, kind: Kind, open_source: impl Fn(PathBuf) + 'static) -> Rc<Viewer> {
        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        bar.add_css_class("fern-viewer-bar");
        let info = gtk::Label::builder().xalign(0.0).hexpand(true).ellipsize(gtk::pango::EllipsizeMode::Middle).build();
        info.add_css_class("dim-label");
        bar.append(&info);
        if kind.has_source() {
            let source = gtk::Button::builder().label("Open Source").tooltip_text("Edit the file as text").build();
            source.add_css_class("flat");
            let p = path.to_path_buf();
            source.connect_clicked(move |_| open_source(p.clone()));
            bar.append(&source);
        }
        let zoom_out = gtk::Button::builder().icon_name("zoom-out-symbolic").tooltip_text("Zoom Out").build();
        let zoom_label = gtk::Label::builder().label("Fit").width_chars(5).build();
        let zoom_in = gtk::Button::builder().icon_name("zoom-in-symbolic").tooltip_text("Zoom In").build();
        let fit = gtk::Button::builder().icon_name("zoom-fit-best-symbolic").tooltip_text("Fit to Window").build();
        let actual = gtk::Button::builder().icon_name("zoom-original-symbolic").tooltip_text("Actual Size").build();
        for b in [&zoom_out, &zoom_in, &fit, &actual] {
            b.add_css_class("flat");
        }
        // Zoom is for pictures and pages.
        if matches!(kind, Kind::Image | Kind::Svg | Kind::Pdf) {
            bar.append(&zoom_out);
            bar.append(&zoom_label);
            bar.append(&zoom_in);
            bar.append(&fit);
            bar.append(&actual);
        }

        let pages = gtk::Box::new(gtk::Orientation::Vertical, 12);
        pages.set_halign(gtk::Align::Center);
        pages.set_valign(gtk::Align::Center);
        pages.set_margin_top(16);
        pages.set_margin_bottom(16);
        pages.set_margin_start(16);
        pages.set_margin_end(16);
        let scroll = gtk::ScrolledWindow::builder().child(&pages).vexpand(true).hexpand(true).build();
        scroll.add_css_class("fern-viewer");

        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.append(&bar);
        root.append(&scroll);

        let v = Rc::new(Viewer {
            root,
            path: path.to_path_buf(),
            pages,
            pictures: RefCell::default(),
            zoom: Cell::new(None),
            zoom_label,
        });
        let size = std::fs::metadata(path).map(|m| glib::format_size(m.len()).to_string()).unwrap_or_default();
        match kind {
            Kind::Image | Kind::Svg => match gdk::Texture::from_file(&gio::File::for_path(path)) {
                Ok(t) => {
                    info.set_text(&format!("{} × {} · {size}", t.width(), t.height()));
                    v.add_page(&t);
                }
                Err(e) => v.show_error(&format!("Can't show this image: {}", e.message())),
            },
            Kind::Pdf => {
                info.set_text(&format!("PDF · {size} · rendering…"));
                v.load_pdf(info.clone());
            }
            Kind::Media => {
                info.set_text(&size);
                let video = gtk::Video::for_file(Some(&gio::File::for_path(path)));
                video.set_autoplay(false);
                video.set_size_request(640, 360);
                v.pages.set_valign(gtk::Align::Fill);
                v.pages.set_halign(gtk::Align::Fill);
                video.set_vexpand(true);
                v.pages.append(&video);
            }
            Kind::Table => match std::fs::read_to_string(path) {
                Ok(text) => {
                    let delim = if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("tsv")) { '\t' } else { ',' };
                    let rows = parse_delimited(&text, delim);
                    let shown = rows.len().min(TABLE_ROWS);
                    info.set_text(&if shown < rows.len() {
                        format!("{} rows (showing the first {shown}) · {size}", rows.len())
                    } else {
                        format!("{} rows · {size}", rows.len())
                    });
                    v.pages.set_valign(gtk::Align::Start);
                    v.pages.set_halign(gtk::Align::Start);
                    v.pages.append(&table(&rows[..shown]));
                }
                Err(e) => v.show_error(&format!("Can't read this file: {e}")),
            },
        }

        // Fit follows the window; a set zoom keeps the pages' size.
        let w = Rc::downgrade(&v);
        scroll.hadjustment().connect_page_size_notify(move |_| {
            if let Some(v) = w.upgrade()
                && v.zoom.get().is_none()
            {
                v.apply_zoom();
            }
        });
        let step = |v: &Viewer, dir: i32| {
            let cur = v.zoom.get().unwrap_or_else(|| v.fit_scale());
            let next = if dir > 0 { ZOOMS.iter().copied().find(|z| *z > cur + 1e-3) } else { ZOOMS.iter().rev().copied().find(|z| *z < cur - 1e-3) };
            if let Some(z) = next {
                v.zoom.set(Some(z));
                v.apply_zoom();
            }
        };
        for (b, action) in [(&zoom_in, 1), (&zoom_out, -1)] {
            let w = Rc::downgrade(&v);
            b.connect_clicked(move |_| {
                if let Some(v) = w.upgrade() {
                    step(&v, action);
                }
            });
        }
        let w = Rc::downgrade(&v);
        fit.connect_clicked(move |_| {
            if let Some(v) = w.upgrade() {
                v.zoom.set(None);
                v.apply_zoom();
            }
        });
        let w = Rc::downgrade(&v);
        actual.connect_clicked(move |_| {
            if let Some(v) = w.upgrade() {
                v.zoom.set(Some(1.0));
                v.apply_zoom();
            }
        });
        // Ctrl+scroll zooms, as in image viewers.
        let wheel = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        let w = Rc::downgrade(&v);
        wheel.connect_scroll(move |c, _, dy| {
            if !c.current_event_state().contains(gdk::ModifierType::CONTROL_MASK) {
                return glib::Propagation::Proceed;
            }
            if let Some(v) = w.upgrade() {
                step(&v, if dy < 0.0 { 1 } else { -1 });
            }
            glib::Propagation::Stop
        });
        scroll.add_controller(wheel);
        v.apply_zoom();
        v
    }

    fn add_page(&self, texture: &gdk::Texture) {
        let pic = gtk::Picture::for_paintable(texture);
        pic.set_can_shrink(true);
        pic.set_content_fit(gtk::ContentFit::Contain);
        pic.add_css_class("fern-viewer-page");
        self.pages.append(&pic);
        self.pictures.borrow_mut().push((pic, texture.width(), texture.height()));
        self.apply_zoom();
    }

    fn show_error(&self, text: &str) {
        let page = adw::StatusPage::builder().icon_name("image-missing-symbolic").title("Can't Preview").description(glib::markup_escape_text(text)).build();
        self.pages.append(&page);
    }

    /// The scale at which the widest page fits the tab, at most 100%.
    fn fit_scale(&self) -> f64 {
        let avail = (self.root.width() - 48).max(100) as f64;
        let widest = self.pictures.borrow().iter().map(|(_, w, _)| *w).max().unwrap_or(1).max(1) as f64;
        (avail / widest).min(1.0)
    }

    fn apply_zoom(&self) {
        let scale = self.zoom.get().unwrap_or_else(|| self.fit_scale());
        self.zoom_label.set_text(&match self.zoom.get() {
            None => "Fit".into(),
            Some(z) => format!("{:.0}%", z * 100.0),
        });
        for (pic, w, h) in self.pictures.borrow().iter() {
            pic.set_size_request((*w as f64 * scale) as i32, (*h as f64 * scale) as i32);
        }
    }

    /// Renders the pages to PNGs with pdftoppm off the main thread, then
    /// shows them in order.
    fn load_pdf(self: &Rc<Self>, info: gtk::Label) {
        let path = self.path.clone();
        let w = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let out = gio::spawn_blocking(move || render_pdf(&path)).await.unwrap_or_else(|_| Err("rendering crashed".into()));
            let Some(v) = w.upgrade() else { return };
            match out {
                Ok((files, dir)) => {
                    for f in &files {
                        if let Ok(t) = gdk::Texture::from_file(&gio::File::for_path(f)) {
                            v.add_page(&t);
                        }
                    }
                    let _ = std::fs::remove_dir_all(dir);
                    let size = info.text().split(" · ").nth(1).unwrap_or("").to_string();
                    info.set_text(&format!("PDF · {} page{} · {size}", files.len(), if files.len() == 1 { "" } else { "s" }));
                }
                Err(e) => {
                    info.set_text("PDF");
                    v.show_error(&e);
                }
            }
        });
    }
}

/// Most rows a table shows; a grid of labels gets slow past this.
const TABLE_ROWS: usize = 1000;

/// A grid of the rows, the first one as headers.
fn table(rows: &[Vec<String>]) -> gtk::Grid {
    let grid = gtk::Grid::builder().column_spacing(0).row_spacing(0).build();
    grid.add_css_class("fern-table");
    for (r, row) in rows.iter().enumerate() {
        for (c, cell) in row.iter().enumerate() {
            let l = gtk::Label::builder()
                .label(cell)
                .xalign(0.0)
                .max_width_chars(40)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .tooltip_text(cell)
                .selectable(true)
                .build();
            l.add_css_class(if r == 0 { "fern-table-head" } else { "fern-table-cell" });
            grid.attach(&l, c as i32, r as i32, 1, 1);
        }
    }
    grid
}

/// Splits CSV (or TSV) text into rows of cells: quoted cells may hold the
/// delimiter, newlines and doubled quotes.
pub fn parse_delimited(text: &str, delim: char) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cell.push('"');
                chars.next();
            }
            '"' if quoted => quoted = false,
            '"' if cell.is_empty() => quoted = true,
            c if c == delim && !quoted => row.push(std::mem::take(&mut cell)),
            '\r' if !quoted => {}
            '\n' if !quoted => {
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
            }
            c => cell.push(c),
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    rows
}

/// Runs pdftoppm into a fresh temp folder; returns the page images in order.
fn render_pdf(path: &Path) -> Result<(Vec<PathBuf>, PathBuf), String> {
    let dir = std::env::temp_dir().join(format!("fern-pdf-{}-{}", std::process::id(), glib::monotonic_time()));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let out = std::process::Command::new("pdftoppm")
        .args(["-png", "-r", &PDF_DPI.to_string(), "-l", "300"])
        .arg(path)
        .arg(dir.join("page"))
        .output()
        .map_err(|e| format!("pdftoppm is needed to show PDFs (install poppler): {e}"))?;
    if !out.status.success() {
        let _ = std::fs::remove_dir_all(&dir);
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir).map_err(|e| e.to_string())?.flatten().map(|e| e.path()).collect();
    // page-1.png … page-10.png: order by the number, not the text.
    files.sort_by_key(|p| p.file_stem().and_then(|s| s.to_str()).and_then(|s| s.rsplit('-').next()).and_then(|n| n.parse::<u32>().ok()).unwrap_or(0));
    Ok((files, dir))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_viewer_by_extension() {
        assert_eq!(kind(Path::new("a/logo.PNG")), Some(Kind::Image));
        assert_eq!(kind(Path::new("icon.svg")), Some(Kind::Svg));
        assert_eq!(kind(Path::new("doc.pdf")), Some(Kind::Pdf));
        assert_eq!(kind(Path::new("main.rs")), None);
        assert_eq!(kind(Path::new("Makefile")), None);
        assert_eq!(kind(Path::new("clip.mp4")), Some(Kind::Media));
        assert_eq!(kind(Path::new("data.csv")), Some(Kind::Table));
    }

    #[test]
    fn parses_quoted_csv() {
        let rows = parse_delimited("name,note\r\n\"Lee, A\",\"said \"\"hi\"\"\nthen left\"\nB,\n", ',');
        assert_eq!(rows, vec![
            vec!["name".to_string(), "note".to_string()],
            vec!["Lee, A".to_string(), "said \"hi\"\nthen left".to_string()],
            vec!["B".to_string(), String::new()],
        ]);
        assert_eq!(parse_delimited("a\tb", '\t'), vec![vec!["a".to_string(), "b".to_string()]]);
    }
}
