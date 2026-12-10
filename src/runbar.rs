//! Run controls in the title bar: the device, Run and Debug, and while
//! something runs, its reload, restart, stop and stepping buttons.

use gtk::prelude::*;

pub struct RunBar {
    pub widget: gtk::Box,
    device: gtk::Button,
    device_label: gtk::Label,
    run: gtk::Button,
    debug: gtk::Button,
    cont: gtk::Button,
    pause: gtk::Button,
    steps: gtk::Box,
    reload: gtk::Button,
    restart: gtk::Button,
    stop: gtk::Button,
}

/// What can run, and what is running.
#[derive(Default)]
pub struct State {
    pub can_run: bool,
    pub can_debug: bool,
    /// The picked device's name, when the project has devices.
    pub device: Option<String>,
    pub running: bool,
    pub debugging: bool,
    pub paused: bool,
    pub can_reload: bool,
}

fn button(icon: &str, tip: &str, action: &str) -> gtk::Button {
    let b = gtk::Button::builder().icon_name(icon).tooltip_text(tip).action_name(action).build();
    b.add_css_class("flat");
    b
}

impl RunBar {
    pub fn new() -> RunBar {
        let device_label = gtk::Label::builder().ellipsize(gtk::pango::EllipsizeMode::End).max_width_chars(18).build();
        let inner = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        inner.append(&gtk::Image::from_icon_name("phone-symbolic"));
        inner.append(&device_label);
        let device = gtk::Button::builder().child(&inner).tooltip_text("Select Device").action_name("win.run-select-device").build();
        device.add_css_class("flat");
        let run = button("media-playback-start-symbolic", "Run Without Debugging (Ctrl+F5)", "win.run-app");
        let debug = button("fern-debug-symbolic", "Start Debugging (F5)", "win.debug-continue");
        let cont = button("media-playback-start-symbolic", "Continue (F5)", "win.debug-continue");
        let pause = button("media-playback-pause-symbolic", "Pause (F6)", "win.debug-pause");
        let steps = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        for (icon, tip, action) in [
            ("go-next-symbolic", "Step Over (F10)", "win.debug-step-over"),
            ("go-down-symbolic", "Step Into (F11)", "win.debug-step-into"),
            ("go-up-symbolic", "Step Out (Shift+F11)", "win.debug-step-out"),
        ] {
            steps.append(&button(icon, tip, action));
        }
        let reload = button("view-refresh-symbolic", "Reload (save to reload too)", "win.run-reload");
        let restart = button("system-reboot-symbolic", "Restart (Ctrl+Shift+F5)", "win.run-restart");
        let stop = button("media-playback-stop-symbolic", "Stop (Shift+F5)", "win.stop-app");
        stop.add_css_class("fern-run-stop");
        let widget = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        widget.add_css_class("fern-runbar");
        for w in [device.upcast_ref::<gtk::Widget>(), run.upcast_ref(), debug.upcast_ref(), cont.upcast_ref(), pause.upcast_ref(), steps.upcast_ref(), reload.upcast_ref(), restart.upcast_ref(), stop.upcast_ref()] {
            widget.append(w);
        }
        let bar = RunBar { widget, device, device_label, run, debug, cont, pause, steps, reload, restart, stop };
        bar.set(&State::default());
        bar
    }

    pub fn set(&self, s: &State) {
        let busy = s.running || s.debugging;
        self.widget.set_visible(s.can_run || s.can_debug || busy);
        self.device.set_visible(s.device.is_some());
        self.device_label.set_text(s.device.as_deref().unwrap_or(""));
        self.run.set_visible(s.can_run && !busy);
        self.debug.set_visible(s.can_debug && !busy);
        self.cont.set_visible(s.debugging && s.paused);
        self.pause.set_visible(s.debugging && !s.paused);
        self.steps.set_visible(s.debugging && s.paused);
        self.reload.set_visible(busy && s.can_reload);
        self.restart.set_visible(busy && s.can_reload);
        self.stop.set_visible(busy);
    }
}
