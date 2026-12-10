//! Touchpad scrolling follows one axis per gesture, as VS Code's
//! `editor.scrollPredominantAxis` does: two-finger scrolls always drift a
//! little sideways, which made narrow (split) editors jump left and right.

use gtk::glib;
use gtk::prelude::*;
use std::cell::Cell;
use std::rc::Rc;

/// How long after the last scroll movement the other axis stays held. The
/// main axis moving (momentum) keeps extending it.
const HOLD_US: i64 = 300_000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Axis {
    Vertical,
    Horizontal,
}

/// The axis a gesture follows, from its first movement. Ties go vertical.
pub fn predominant(dx: f64, dy: f64) -> Option<Axis> {
    match (dx.abs(), dy.abs()) {
        (x, y) if x == 0.0 && y == 0.0 => None,
        (x, y) if y >= x => Some(Axis::Vertical),
        _ => Some(Axis::Horizontal),
    }
}

#[derive(Default)]
struct Lock {
    axis: Cell<Option<Axis>>,
    /// The other axis's value when the gesture began.
    held: Cell<f64>,
    until: Cell<i64>,
}

impl Lock {
    fn active(&self) -> Option<Axis> {
        self.axis.get().filter(|_| glib::monotonic_time() < self.until.get())
    }
}

pub fn install(scrolled: &gtk::ScrolledWindow) {
    let lock = Rc::new(Lock::default());
    let (h, v) = (scrolled.hadjustment(), scrolled.vadjustment());

    let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES);
    scroll.set_propagation_phase(gtk::PropagationPhase::Capture);
    let l = lock.clone();
    scroll.connect_scroll_begin(move |_| l.axis.set(None));
    let l = lock.clone();
    let (hh, vv) = (h.clone(), v.clone());
    scroll.connect_scroll(move |c, dx, dy| {
        // Mouse wheels move one axis already.
        if c.unit() == gtk::gdk::ScrollUnit::Surface {
            if l.active().is_none()
                && let Some(axis) = predominant(dx, dy) {
                    l.axis.set(Some(axis));
                    l.held.set(if axis == Axis::Vertical { hh.value() } else { vv.value() });
                }
            l.until.set(glib::monotonic_time() + HOLD_US);
        }
        // Only watching: the scrolled window still does the scrolling.
        glib::Propagation::Proceed
    });
    scrolled.add_controller(scroll);

    for (adj, mine) in [(h, Axis::Horizontal), (v, Axis::Vertical)] {
        let l = lock.clone();
        adj.connect_value_changed(move |a| match l.active() {
            // The held axis: put it back.
            Some(axis) if axis != mine => {
                if a.value() != l.held.get() {
                    a.set_value(l.held.get());
                }
            }
            // The followed axis, still moving (momentum): keep holding.
            Some(_) => l.until.set(glib::monotonic_time() + HOLD_US),
            None => {}
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_larger_axis() {
        assert_eq!(predominant(0.4, -6.0), Some(Axis::Vertical));
        assert_eq!(predominant(5.0, 1.0), Some(Axis::Horizontal));
        assert_eq!(predominant(2.0, 2.0), Some(Axis::Vertical));
        assert_eq!(predominant(0.0, 0.0), None);
    }
}
