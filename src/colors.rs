//! Color swatches: the first color literal on each line, found by the
//! regexes extensions declare, drawn in the gutter; clicking one opens a
//! color picker and writes the new color back in the literal's format.

use crate::extensions::ColorSpec;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib};
use sourceview5::subclass::prelude::*;
use std::cell::RefCell;
use std::collections::HashMap;

/// A compiled `[[color]]` rule.
pub struct Rule {
    pub spec: ColorSpec,
    pub re: regex::Regex,
}

pub fn compile(spec: &ColorSpec) -> Option<Rule> {
    Some(Rule { re: regex::Regex::new(&spec.pattern).ok()?, spec: spec.clone() })
}

/// A color on a line: its char range, its value (0..1 RGBA) and the rule
/// that found it.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub start: usize,
    pub end: usize,
    pub rgba: [f64; 4],
    pub rule: usize,
}

fn hex(s: &str) -> Option<[f64; 4]> {
    let d: Vec<u32> = s.chars().map(|c| c.to_digit(16)).collect::<Option<_>>()?;
    let pair = |i: usize| (d[i] * 16 + d[i + 1]) as f64 / 255.0;
    let one = |i: usize| (d[i] * 17) as f64 / 255.0;
    Some(match d.len() {
        3 => [one(0), one(1), one(2), 1.0],
        4 => [one(0), one(1), one(2), one(3)],
        6 => [pair(0), pair(2), pair(4), 1.0],
        8 => [pair(0), pair(2), pair(4), pair(6)],
        _ => return None,
    })
}

fn hsl(h: f64, s: f64, l: f64) -> [f64; 3] {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let h = (h.rem_euclid(360.0)) / 60.0;
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    [r + m, g + m, b + m]
}

fn number(s: &str) -> Option<f64> {
    match s.strip_suffix('%') {
        Some(p) => p.trim().parse::<f64>().ok().map(|v| v / 100.0),
        None => s.trim().parse().ok(),
    }
}

/// The color a match stands for, from its named groups: `hex`, `argb`,
/// `r`/`g`/`b` (0-255), `h`/`s`/`l`, `a` (0-1 or %), `a255`, `name`
/// (looked up in the rule's names). A matched `skip` group means none.
fn parse(rule: &Rule, c: &regex::Captures) -> Option<[f64; 4]> {
    let g = |n: &str| c.name(n).map(|m| m.as_str());
    if g("skip").is_some() {
        return None;
    }
    let mut rgba = if let Some(name) = g("name") {
        hex(rule.spec.names.get(name)?.trim_start_matches('#'))?
    } else if let Some(h) = g("hex") {
        hex(h)?
    } else if let Some(v) = g("argb") {
        let [a, r, gr, b] = hex(v).filter(|_| v.len() == 8)?;
        [r, gr, b, a]
    } else if let (Some(r), Some(gr), Some(b)) = (g("r"), g("g"), g("b")) {
        [number(r)? / 255.0, number(gr)? / 255.0, number(b)? / 255.0, 1.0]
    } else if let (Some(h), Some(s), Some(l)) = (g("h"), g("s"), g("l")) {
        let s = number(s)?;
        let l = number(l)?;
        let [r, gr, b] = hsl(number(h)?, if s > 1.0 { s / 100.0 } else { s }, if l > 1.0 { l / 100.0 } else { l });
        [r, gr, b, 1.0]
    } else {
        return None;
    };
    if let Some(a) = g("a") {
        rgba[3] = number(a)?;
    } else if let Some(a) = g("a255") {
        rgba[3] = number(a)? / 255.0;
    }
    rgba.iter().all(|v| (0.0..=1.0).contains(v)).then_some(rgba)
}

/// The first color on `line`.
pub fn find(rules: &[&Rule], line: &str) -> Option<Found> {
    let mut best: Option<(usize, usize, [f64; 4], usize)> = None;
    for (i, rule) in rules.iter().enumerate() {
        for c in rule.re.captures_iter(line) {
            let m = c.get(0).unwrap();
            if best.as_ref().is_some_and(|b| b.0 <= m.start()) {
                break;
            }
            if let Some(rgba) = parse(rule, &c) {
                best = Some((m.start(), m.end(), rgba, i));
                break;
            }
        }
    }
    best.map(|(s, e, rgba, rule)| Found { start: line[..s].chars().count(), end: line[..e].chars().count(), rgba, rule })
}

/// `rgba` written with a rule's `write` (or `write_alpha` when it is not
/// opaque): {RR} {GG} {BB} {AA} and lower-case {rr}… are hex, {r} {g} {b}
/// and {A} are 0-255, {a} is 0-1.
pub fn format(template: &str, rgba: [f64; 4]) -> String {
    let b = |v: f64| (v * 255.0).round() as u8;
    let [r, g, bl, a] = rgba;
    let alpha = format!("{:.2}", a).trim_end_matches('0').trim_end_matches('.').to_string();
    let alpha = if alpha.is_empty() { "0".to_string() } else { alpha };
    [
        ("{RR}", format!("{:02X}", b(r))),
        ("{GG}", format!("{:02X}", b(g))),
        ("{BB}", format!("{:02X}", b(bl))),
        ("{AA}", format!("{:02X}", b(a))),
        ("{rr}", format!("{:02x}", b(r))),
        ("{gg}", format!("{:02x}", b(g))),
        ("{bb}", format!("{:02x}", b(bl))),
        ("{aa}", format!("{:02x}", b(a))),
        ("{r}", b(r).to_string()),
        ("{g}", b(g).to_string()),
        ("{b}", b(bl).to_string()),
        ("{A}", b(a).to_string()),
        ("{a}", alpha),
    ]
    .iter()
    .fold(template.to_string(), |t, (k, v)| t.replace(k, v))
}

/// How to write a new color in place of what `found` matched: its own
/// rule's format, else the first rule that has one (named colors).
pub fn rewrite(rules: &[&Rule], found: &Found, rgba: [f64; 4]) -> Option<String> {
    let own = rules.get(found.rule)?;
    let rule = if own.spec.write.is_empty() { rules.iter().find(|r| !r.spec.write.is_empty())? } else { own };
    let template = if rgba[3] < 0.999 && !rule.spec.write_alpha.is_empty() { &rule.spec.write_alpha } else { &rule.spec.write };
    Some(format(template, rgba))
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct ColorGutter {
        pub colors: RefCell<HashMap<u32, gdk::RGBA>>,
        pub on_pick: RefCell<Option<Box<dyn Fn(u32)>>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ColorGutter {
        const NAME: &'static str = "FernColorGutter";
        type Type = super::ColorGutter;
        type ParentType = sourceview5::GutterRenderer;
    }

    impl ObjectImpl for ColorGutter {
        fn constructed(&self) {
            self.parent_constructed();
            self.obj().set_size_request(16, -1);
        }
    }

    impl WidgetImpl for ColorGutter {}

    impl GutterRendererImpl for ColorGutter {
        fn query_activatable(&self, iter: &gtk::TextIter, _area: &gdk::Rectangle) -> bool {
            self.colors.borrow().contains_key(&(iter.line() as u32))
        }

        fn activate(&self, iter: &gtk::TextIter, _area: &gdk::Rectangle, _button: u32, _state: gdk::ModifierType, _n: i32) {
            if let Some(cb) = &*self.on_pick.borrow() {
                cb(iter.line() as u32);
            }
        }

        fn snapshot_line(&self, snapshot: &gtk::Snapshot, lines: &sourceview5::GutterLines, line: u32) {
            let Some(color) = self.colors.borrow().get(&line).copied() else { return };
            let (y, h) = lines.line_yrange(line, sourceview5::GutterRendererAlignmentMode::Cell);
            let size = 10.0f32.min(h as f32 - 2.0);
            let rect = gtk::graphene::Rect::new(3.0, y as f32 + (h as f32 - size) / 2.0, size, size);
            let rounded = gtk::gsk::RoundedRect::from_rect(rect, 2.0);
            snapshot.push_rounded_clip(&rounded);
            snapshot.append_color(&color, &rect);
            snapshot.pop();
            let fg = self.obj().color();
            let border = gdk::RGBA::new(fg.red(), fg.green(), fg.blue(), 0.35);
            snapshot.append_border(&rounded, &[1.0; 4], &[border; 4]);
        }
    }
}

glib::wrapper! {
    pub struct ColorGutter(ObjectSubclass<imp::ColorGutter>)
        @extends sourceview5::GutterRenderer, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for ColorGutter {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl ColorGutter {
    pub fn set_colors(&self, colors: HashMap<u32, gdk::RGBA>) {
        if *self.imp().colors.borrow() != colors {
            self.imp().colors.replace(colors);
            self.queue_draw();
        }
    }

    pub fn connect_pick(&self, f: impl Fn(u32) + 'static) {
        self.imp().on_pick.replace(Some(Box::new(f)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(ext: &str, lang: &str) -> Vec<Rule> {
        let (exts, _) = crate::extensions::load_builtins_for_tests();
        exts.iter()
            .filter(|e| e.name == ext)
            .flat_map(|e| e.color.iter())
            .filter(|c| c.languages.iter().any(|l| l == lang))
            .filter_map(compile)
            .collect()
    }

    #[test]
    fn dart_colors() {
        let owned = rules("dart", "dart");
        let r: Vec<&Rule> = owned.iter().collect();
        let f = find(&r, "  color: Color(0xFF2196F3),").unwrap();
        assert_eq!((f.start, f.end), (9, 26));
        assert_eq!(rewrite(&r, &f, [1.0, 0.0, 0.0, 0.5]).unwrap(), "Color(0x80FF0000)");
        let f = find(&r, "Color.fromARGB(255, 0, 128, 255)").unwrap();
        assert!((f.rgba[1] - 128.0 / 255.0).abs() < 1e-9);
        let f = find(&r, "Color.fromRGBO(255, 0, 0, 0.5)").unwrap();
        assert_eq!(f.rgba, [1.0, 0.0, 0.0, 0.5]);
        let f = find(&r, "backgroundColor: Colors.blue,").unwrap();
        assert_eq!(format("#{rr}{gg}{bb}", f.rgba), "#2196f3");
        assert_eq!(rewrite(&r, &f, [0.0, 0.0, 0.0, 1.0]).unwrap(), "Color(0xFF000000)");
        assert_eq!(find(&r, "Colors.blue.shade100"), None);
        assert_eq!(find(&r, "Colors.notAColor"), None);
    }

    #[test]
    fn css_colors() {
        let owned = rules("web", "css");
        let r: Vec<&Rule> = owned.iter().collect();
        let f = find(&r, "  color: #f00; border: 1px solid #00ff0080;").unwrap();
        assert_eq!((f.start, f.end, f.rgba), (9, 13, [1.0, 0.0, 0.0, 1.0]));
        assert_eq!(rewrite(&r, &f, [0.0, 0.0, 1.0, 1.0]).unwrap(), "#0000ff");
        assert_eq!(rewrite(&r, &f, [0.0, 0.0, 1.0, 0.5]).unwrap(), "#0000ff80");
        let f = find(&r, "background: rgba(255, 0, 0, 0.25);").unwrap();
        assert_eq!(f.rgba, [1.0, 0.0, 0.0, 0.25]);
        assert_eq!(rewrite(&r, &f, [0.0, 1.0, 0.0, 1.0]).unwrap(), "rgb(0, 255, 0)");
        let f = find(&r, "color: hsl(120, 100%, 50%);").unwrap();
        assert_eq!(f.rgba, [0.0, 1.0, 0.0, 1.0]);
        assert_eq!(find(&r, "#include <x>; id: #abcde"), None);
    }
}
