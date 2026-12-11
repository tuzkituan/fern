//! Go Back / Go Forward (Ctrl+Alt+- / Ctrl+Shift+-): the places jumps left,
//! as VS Code keeps them.

use std::path::PathBuf;

/// A file, line and column.
pub type Loc = (PathBuf, i32, i32);

/// The most places kept each way.
const MAX: usize = 50;

#[derive(Default)]
pub struct History {
    back: Vec<Loc>,
    forward: Vec<Loc>,
}

impl History {
    /// A jump is leaving `from`: it becomes the place Back returns to, and
    /// the forward places are dropped. A second jump from the same line
    /// keeps one entry.
    pub fn record(&mut self, from: Loc) {
        if self.back.last().is_some_and(|l| l.0 == from.0 && l.1 == from.1) {
            return;
        }
        self.back.push(from);
        if self.back.len() > MAX {
            self.back.remove(0);
        }
        self.forward.clear();
    }

    /// Where Back goes; `current` (if any) becomes the place Forward returns to.
    pub fn back(&mut self, current: Option<Loc>) -> Option<Loc> {
        let to = self.back.pop()?;
        self.forward.extend(current);
        Some(to)
    }

    /// Where Forward goes; `current` (if any) goes back on the Back list.
    pub fn forward(&mut self, current: Option<Loc>) -> Option<Loc> {
        let to = self.forward.pop()?;
        self.back.extend(current);
        Some(to)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loc(f: &str, line: i32) -> Loc {
        (PathBuf::from(f), line, 0)
    }

    #[test]
    fn back_and_forward_retrace_jumps() {
        let mut h = History::default();
        h.record(loc("a", 1));
        h.record(loc("b", 5));
        assert_eq!(h.back(Some(loc("c", 9))), Some(loc("b", 5)));
        assert_eq!(h.back(Some(loc("b", 5))), Some(loc("a", 1)));
        assert_eq!(h.back(Some(loc("a", 1))), None);
        assert_eq!(h.forward(Some(loc("a", 1))), Some(loc("b", 5)));
        assert_eq!(h.forward(Some(loc("b", 5))), Some(loc("c", 9)));
        assert_eq!(h.forward(Some(loc("c", 9))), None);
    }

    #[test]
    fn a_new_jump_drops_forward_places() {
        let mut h = History::default();
        h.record(loc("a", 1));
        h.back(Some(loc("b", 2)));
        h.record(loc("a", 1));
        assert_eq!(h.forward(None), None);
    }

    #[test]
    fn repeated_jumps_from_one_line_keep_one_entry() {
        let mut h = History::default();
        h.record(loc("a", 1));
        h.record((PathBuf::from("a"), 1, 7));
        assert_eq!(h.back(None), Some(loc("a", 1)));
        assert_eq!(h.back(None), None);
    }

    #[test]
    fn keeps_at_most_max_places() {
        let mut h = History::default();
        for i in 0..(MAX as i32 + 10) {
            h.record(loc("a", i));
        }
        let mut n = 0;
        while h.back(None).is_some() {
            n += 1;
        }
        assert_eq!(n, MAX);
    }
}
