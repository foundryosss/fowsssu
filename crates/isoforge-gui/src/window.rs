//! The main window: three steps (image, target, flash) and the write flow.
//!
//! All state lives in [`Inner`]. Widgets only ever change through the methods
//! here, so the window can't get into a state the flow doesn't expect.

use std::cell::RefCell;
use std::ops::Deref;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;

use adw::prelude::*;
use gtk::{gio, glib};
use isoforge_core::device::{self, Disk};
use isoforge_core::job::{self, Options, Plan};
use isoforge_core::source;
use isoforge_core::util::human_bytes;
use isoforge_core::{Error, Event, Phase};

use crate::dialogs;
use crate::runner::{self, Msg};
use crate::settings::Settings;
use crate::style::{self, APP_ID};

/// Windows to open at launch (handy for scripts and screenshots).
#[derive(Clone, Copy, PartialEq)]
pub enum OpenAtStart {
    Nothing,
    Preferences,
    Help,
}

#[derive(Default)]
pub struct State {
    pub image: Option<PathBuf>,
    pub drive: Option<Disk>,
    pub writing: bool,
    pub done: bool,
    pub error: Option<String>,
    pub stderr: String,
}

/// The widgets the flow updates.
pub struct Widgets {
    pub image_pick: gtk::Button,
    pub image_title: gtk::Label,
    pub image_sub: gtk::Label,
    pub image_remove: gtk::Button,
    pub drive_pick: gtk::Button,
    pub drive_title: gtk::Label,
    pub drive_sub: gtk::Label,
    pub drive_change: gtk::Button,
    pub flash: gtk::Button,
    pub progress: gtk::ProgressBar,
    pub status: gtk::Label,
    pub log: gtk::TextView,
}

pub struct Inner {
    pub win: adw::ApplicationWindow,
    pub toasts: adw::ToastOverlay,
    pub state: RefCell<State>,
    pub settings: RefCell<Settings>,
    pub w: Widgets,
}

/// Cheap to clone; every signal handler holds one.
#[derive(Clone)]
pub struct Ui(Rc<Inner>);

impl Deref for Ui {
    type Target = Inner;
    fn deref(&self) -> &Inner {
        &self.0
    }
}

/// Icon button with a tooltip, for the header bar.
fn header_button(icon: &str, tooltip: &str) -> gtk::Button {
    let b = gtk::Button::from_icon_name(icon);
    b.set_tooltip_text(Some(tooltip));
    b
}

struct Step {
    card: gtk::Box,
    icon_btn: gtk::Button,
    title: gtk::Label,
    sub: gtk::Label,
    action: gtk::Button,
}

fn dim(text: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .wrap(true)
        .max_width_chars(26)
        .justify(gtk::Justification::Center)
        .css_classes(vec!["dim-label".to_string()])
        .build()
}

fn step(icon: &str, action_label: &str) -> Step {
    let card = gtk::Box::new(gtk::Orientation::Vertical, 8);
    card.add_css_class("card");
    card.add_css_class("step-card");
    card.set_size_request(230, -1);
    card.set_valign(gtk::Align::Center);

    let img = gtk::Image::from_icon_name(icon);
    img.set_pixel_size(48);
    img.add_css_class("step-icon");
    let icon_btn = gtk::Button::builder().child(&img).build();
    icon_btn.add_css_class("flat");
    icon_btn.add_css_class("circular");
    icon_btn.set_halign(gtk::Align::Center);
    icon_btn.set_margin_bottom(6);

    let title = gtk::Label::builder()
        .xalign(0.5)
        .ellipsize(gtk::pango::EllipsizeMode::Middle)
        .max_width_chars(24)
        .css_classes(vec!["step-title".to_string()])
        .build();
    let sub = dim("");
    sub.set_ellipsize(gtk::pango::EllipsizeMode::End);
    let action = gtk::Button::with_label(action_label);
    action.add_css_class("flat");
    action.add_css_class("accent-link");
    action.set_halign(gtk::Align::Center);

    card.append(&icon_btn);
    card.append(&title);
    card.append(&sub);
    card.append(&action);
    Step {
        card,
        icon_btn,
        title,
        sub,
        action,
    }
}

fn connector() -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    b.add_css_class("connector");
    b.set_hexpand(true);
    b.set_valign(gtk::Align::Center);
    b.set_margin_start(12);
    b.set_margin_end(12);
    b
}

pub fn build(app: &adw::Application, initial: Option<PathBuf>, open: OpenAtStart) {
    let settings = Settings::load();
    style::install();
    style::apply_scheme(settings.dark_theme);
    gtk::Window::set_default_icon_name(APP_ID);

    let win = adw::ApplicationWindow::builder()
        .application(app)
        .title("IsoForge")
        .default_width(940)
        .default_height(620)
        .build();

    // Header
    let header = adw::HeaderBar::new();
    let brand = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    brand.append(&style::app_icon(20));
    let name = gtk::Label::new(Some("IsoForge"));
    name.add_css_class("heading");
    brand.append(&name);
    header.set_title_widget(Some(&brand));
    let prefs_btn = header_button("emblem-system-symbolic", "Preferences");
    let help_btn = header_button("help-about-symbolic", "Help and about");
    header.pack_end(&prefs_btn);
    header.pack_end(&help_btn);

    // Steps
    let image = step("list-add-symbolic", "Remove");
    image.title.set_text("No image selected");
    image.sub.set_text("Drop an ISO or IMG file here");
    image.action.set_visible(false);

    let target = step("drive-removable-media-symbolic", "Select");
    target.title.set_text("No target selected");
    target.sub.set_text("Choose a USB drive");

    let flash_card = gtk::Box::new(gtk::Orientation::Vertical, 8);
    flash_card.add_css_class("card");
    flash_card.add_css_class("step-card");
    flash_card.set_size_request(230, -1);
    flash_card.set_valign(gtk::Align::Center);
    let flash_icon = gtk::Image::from_icon_name("weather-storm-symbolic");
    flash_icon.set_pixel_size(48);
    flash_icon.add_css_class("step-icon");
    flash_icon.set_margin_bottom(6);
    let flash = gtk::Button::with_label("Flash!");
    flash.add_css_class("flash-btn");
    flash.set_sensitive(false);
    flash.set_halign(gtk::Align::Center);
    let progress = gtk::ProgressBar::new();
    progress.set_show_text(true);
    progress.set_margin_top(6);
    let status = dim("Select an image to get started.");
    flash_card.append(&flash_icon);
    flash_card.append(&flash);
    flash_card.append(&progress);
    flash_card.append(&status);

    let steps = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    steps.set_valign(gtk::Align::Center);
    steps.set_vexpand(true);
    steps.append(&image.card);
    steps.append(&connector());
    steps.append(&target.card);
    steps.append(&connector());
    steps.append(&flash_card);

    // Details: the full log of the last write.
    let log = gtk::TextView::builder()
        .editable(false)
        .cursor_visible(false)
        .monospace(true)
        .wrap_mode(gtk::WrapMode::WordChar)
        .top_margin(8)
        .bottom_margin(8)
        .left_margin(8)
        .right_margin(8)
        .build();
    let log_scroll = gtk::ScrolledWindow::builder()
        .child(&log)
        .min_content_height(140)
        .build();
    let log_row = gtk::ListBoxRow::new();
    log_row.set_child(Some(&log_scroll));
    log_row.set_activatable(false);
    let details = adw::ExpanderRow::builder()
        .title("Details")
        .subtitle("Full log of the last write")
        .build();
    details.add_row(&log_row);
    let details_group = adw::PreferencesGroup::new();
    details_group.add(&details);

    let page = gtk::Box::new(gtk::Orientation::Vertical, 24);
    page.set_margin_top(24);
    page.set_margin_bottom(24);
    page.set_margin_start(24);
    page.set_margin_end(24);
    page.append(&steps);
    page.append(&details_group);

    let clamp = adw::Clamp::builder().maximum_size(940).child(&page).build();
    let toasts = adw::ToastOverlay::new();
    toasts.set_child(Some(&clamp));

    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    view.set_content(Some(&toasts));
    win.set_content(Some(&view));

    let ui = Ui(Rc::new(Inner {
        win: win.clone(),
        toasts,
        state: RefCell::new(State::default()),
        settings: RefCell::new(settings),
        w: Widgets {
            image_pick: image.icon_btn.clone(),
            image_title: image.title.clone(),
            image_sub: image.sub.clone(),
            image_remove: image.action.clone(),
            drive_pick: target.icon_btn.clone(),
            drive_title: target.title.clone(),
            drive_sub: target.sub.clone(),
            drive_change: target.action.clone(),
            flash: flash.clone(),
            progress,
            status,
            log,
        },
    }));

    connect_signals(&ui, &image, &target, &flash, &prefs_btn, &help_btn);
    start_hot_plug_watch(&ui);

    if let Some(path) = initial {
        ui.set_image(path);
    }
    ui.refresh();
    win.present();

    match open {
        OpenAtStart::Preferences => dialogs::preferences(&ui),
        OpenAtStart::Help => dialogs::help(&ui),
        OpenAtStart::Nothing => {}
    }
}

fn connect_signals(
    ui: &Ui,
    image: &Step,
    target: &Step,
    flash: &gtk::Button,
    prefs_btn: &gtk::Button,
    help_btn: &gtk::Button,
) {
    {
        let ui = ui.clone();
        image.icon_btn.connect_clicked(move |_| ui.pick_image());
    }
    {
        let ui = ui.clone();
        image.action.connect_clicked(move |_| ui.clear_image());
    }
    for btn in [&target.icon_btn, &target.action] {
        let ui = ui.clone();
        btn.connect_clicked(move |_| dialogs::drive_chooser(&ui));
    }
    {
        let ui = ui.clone();
        flash.connect_clicked(move |_| ui.confirm_flash());
    }
    {
        let ui = ui.clone();
        prefs_btn.connect_clicked(move |_| dialogs::preferences(&ui));
    }
    {
        let ui = ui.clone();
        help_btn.connect_clicked(move |_| dialogs::help(&ui));
    }
    {
        // Drop an image file anywhere on the window.
        let target = ui.clone();
        let drop = gtk::DropTarget::new(gio::File::static_type(), gtk::gdk::DragAction::COPY);
        drop.connect_drop(move |_, value, _, _| {
            let path = value.get::<gio::File>().ok().and_then(|f| f.path());
            match path {
                Some(p) if !target.state.borrow().writing => {
                    target.set_image(p);
                    true
                }
                _ => false,
            }
        });
        ui.win.add_controller(drop);
    }
    {
        // Don't let the window close while the root writer is still running.
        let ui = ui.clone();
        ui.win.clone().connect_close_request(move |_| {
            if ui.state.borrow().writing {
                ui.toast("A write is in progress. Wait for it to finish before closing.");
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
    }
}

/// Re-read the selected drive every 2 s, so an unplugged drive is noticed.
fn start_hot_plug_watch(ui: &Ui) {
    let ui = ui.clone();
    glib::timeout_add_local(Duration::from_secs(2), move || {
        if !ui.state.borrow().writing {
            ui.sync_drive();
        }
        glib::ControlFlow::Continue
    });
}

/// Title and subtitle describing a drive, shared by the card and the chooser.
pub fn drive_summary(d: &Disk) -> (String, String) {
    let kind = if d.usb {
        "USB"
    } else if d.removable {
        "removable"
    } else {
        "internal"
    };
    let mut sub = format!(
        "{} · {} · {}",
        d.path.display(),
        human_bytes(d.size_bytes),
        kind
    );
    if let Some(reason) = d.protected_reasons.first() {
        sub = format!("Protected: {reason}");
    } else if d.read_only {
        sub.push_str(" · read-only");
    }
    (d.display_name(), sub)
}

impl Ui {
    pub fn toast(&self, text: &str) {
        self.toasts.add_toast(adw::Toast::new(text));
    }

    /// Show a status line under the Flash! button. `error` colours it red.
    fn set_status(&self, text: &str, error: bool) {
        self.w.status.set_text(text);
        if error {
            self.w.status.add_css_class("status-error");
        } else {
            self.w.status.remove_css_class("status-error");
        }
    }

    fn log(&self, text: &str) {
        let buf = self.w.log.buffer();
        let mut end = buf.end_iter();
        buf.insert(&mut end, &format!("{text}\n"));
        let mut end = buf.end_iter();
        self.w.log.scroll_to_iter(&mut end, 0.0, false, 0.0, 0.0);
    }

    pub fn set_image(&self, path: PathBuf) {
        let file = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        match source::inspect(&path) {
            Ok(info) => {
                self.w.image_title.set_text(&file);
                self.w.image_sub.set_text(&format!(
                    "{} · {}",
                    info.describe(),
                    human_bytes(info.file_size)
                ));
                self.w.image_remove.set_visible(true);
                self.state.borrow_mut().image = Some(path);
            }
            Err(e) => {
                self.w.image_title.set_text("Can't use this file");
                self.w.image_sub.set_text(&e.to_string());
                self.w.image_remove.set_visible(false);
                self.state.borrow_mut().image = None;
            }
        }
        self.refresh();
    }

    fn clear_image(&self) {
        if self.state.borrow().writing {
            return;
        }
        self.state.borrow_mut().image = None;
        self.w.image_title.set_text("No image selected");
        self.w.image_sub.set_text("Drop an ISO or IMG file here");
        self.w.image_remove.set_visible(false);
        self.refresh();
    }

    pub fn set_drive(&self, drive: Option<Disk>) {
        self.state.borrow_mut().drive = drive;
        self.refresh();
    }

    fn pick_image(&self) {
        if self.state.borrow().writing {
            return;
        }
        let images = gtk::FileFilter::new();
        images.set_name(Some("Disk images"));
        for suffix in ["iso", "img", "raw", "bin", "gz", "xz", "bz2", "zst"] {
            images.add_suffix(suffix);
            images.add_suffix(&suffix.to_uppercase());
        }
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&images);

        let dialog = gtk::FileDialog::builder()
            .title("Choose a disk image")
            .modal(true)
            .filters(&filters)
            .build();
        let ui = self.clone();
        dialog.open(
            Some(&self.win.clone()),
            None::<&gio::Cancellable>,
            move |res| {
                if let Some(path) = res.ok().and_then(|f| f.path()) {
                    ui.set_image(path);
                }
            },
        );
    }

    /// Re-read the selected drive. Clears the selection if it was unplugged.
    fn sync_drive(&self) {
        let Some(current) = self.state.borrow().drive.clone() else {
            return;
        };
        match device::find_disk(&current.name).ok().flatten() {
            Some(fresh) => {
                if format!("{fresh:?}") != format!("{current:?}") {
                    self.set_drive(Some(fresh));
                }
            }
            None => {
                self.set_status("The selected drive was unplugged.", true);
                self.set_drive(None);
            }
        }
    }

    /// Validate the current choice. Never changes the drive.
    fn plan(&self) -> Option<Result<Plan, String>> {
        let (image, drive) = {
            let s = self.state.borrow();
            (s.image.clone(), s.drive.clone())
        };
        let image = image?;
        let Some(drive) = drive else {
            return Some(Err("Choose a target drive.".into()));
        };
        let s = self.settings.borrow().clone();
        let options = Options {
            verify: s.verify,
            eject: s.eject,
            allow_internal: s.show_internal,
            allow_regular_file: false,
            expected_sha256: None,
        };
        let result = job::preflight(&image, &drive.path, options).and_then(|plan| {
            if s.require_checksum && plan.expected_sha256.is_none() {
                Err(Error::Refused(
                    "No checksum file was found next to this image. Add a .sha256 file, or turn \
off “Require a checksum” in Preferences."
                        .into(),
                ))
            } else {
                Ok(plan)
            }
        });
        Some(result.map_err(|e| e.to_string()))
    }

    /// Bring the cards, the status line and the Flash! button up to date.
    pub fn refresh(&self) {
        let drive = self.state.borrow().drive.clone();
        match &drive {
            Some(d) => {
                let (title, sub) = drive_summary(d);
                self.w.drive_title.set_text(&title);
                self.w.drive_sub.set_text(&sub);
                self.w.drive_change.set_label("Change");
            }
            None => {
                self.w.drive_title.set_text("No target selected");
                self.w.drive_sub.set_text("Choose a USB drive");
                self.w.drive_change.set_label("Select");
            }
        }
        if self.state.borrow().writing {
            return;
        }
        match self.plan() {
            None => {
                self.w.flash.set_sensitive(false);
                self.set_status("Select an image to get started.", false);
            }
            Some(Err(msg)) => {
                self.w.flash.set_sensitive(false);
                // Choosing a drive is the next step, not a failure.
                let waiting = self.state.borrow().drive.is_none();
                self.set_status(&msg, !waiting);
            }
            Some(Ok(plan)) => {
                let checksum = match (&plan.expected_sha256, &plan.checksum_source) {
                    (Some(_), Some(src)) => format!(
                        "Checksum found in {}. Checked before erasing.",
                        src.file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default()
                    ),
                    (Some(_), None) => "Checksum supplied. Checked before erasing.".into(),
                    _ => "No checksum file found, so the image can't be checked.".into(),
                };
                self.set_status(&format!("Ready to flash. {checksum}"), false);
                self.w.flash.set_sensitive(true);
            }
        }
    }

    /// Re-run preflight after a preference changed, and apply the theme.
    pub fn settings_changed(&self) {
        if let Err(e) = self.settings.borrow().save() {
            self.toast(&format!("Could not save settings: {e}"));
        }
        style::apply_scheme(self.settings.borrow().dark_theme);
        self.refresh();
    }

    fn confirm_flash(&self) {
        let Some(Ok(plan)) = self.plan() else {
            return;
        };
        let Some(disk) = plan.disk.clone() else {
            return;
        };
        let body = format!(
            "{} ({}) at {} will be erased.\n\nImage: {}\n\nAll existing data on the drive will be lost.",
            disk.display_name(),
            human_bytes(disk.size_bytes),
            disk.path.display(),
            plan.image.path.display()
        );
        let dialog = adw::AlertDialog::builder()
            .heading(format!("Erase {}?", disk.display_name()))
            .body(body)
            .build();
        dialog.add_response("cancel", "Cancel");
        dialog.add_response("flash", "Erase and flash");
        dialog.set_response_appearance("flash", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        let ui = self.clone();
        dialog.connect_response(None, move |_, response| {
            if response == "flash" {
                ui.start_flash();
            }
        });
        dialog.present(Some(&self.win));
    }

    fn start_flash(&self) {
        let Some(Ok(plan)) = self.plan() else {
            return;
        };
        let Some(disk) = plan.disk.clone() else {
            return;
        };

        let mut args = vec![
            "write".to_string(),
            plan.image.path.to_string_lossy().into_owned(),
            disk.path.to_string_lossy().into_owned(),
            "--yes".to_string(),
            "--json".to_string(),
        ];
        if !plan.options.verify {
            args.push("--no-verify".into());
        }
        if !plan.options.eject {
            args.push("--no-eject".into());
        }
        if plan.options.allow_internal && !disk.is_removable_or_usb() {
            args.push("--allow-internal".into());
        }

        {
            let mut s = self.state.borrow_mut();
            s.writing = true;
            s.done = false;
            s.error = None;
            s.stderr.clear();
        }
        self.w.flash.set_sensitive(false);
        self.w.flash.set_label("Flashing…");
        self.w.image_pick.set_sensitive(false);
        self.w.image_remove.set_sensitive(false);
        self.w.drive_pick.set_sensitive(false);
        self.w.drive_change.set_sensitive(false);
        self.w.progress.set_fraction(0.0);
        self.w.progress.set_text(Some("Starting…"));
        self.set_status("Waiting for authorization…", false);
        self.log(&format!("--- {} ---", disk.path.display()));

        match runner::spawn(&args) {
            Ok(rx) => self.pump(rx),
            Err(e) => self.fail(&format!("Could not start the writer: {e}")),
        }
    }

    /// Deliver helper messages to the UI until the helper exits.
    fn pump(&self, rx: Receiver<Msg>) {
        let ui = self.clone();
        glib::timeout_add_local(Duration::from_millis(40), move || loop {
            match rx.try_recv() {
                Ok(Msg::Event(e)) => ui.handle_event(e),
                Ok(Msg::Line(l)) => ui.log(&l),
                Ok(Msg::Stderr(s)) => ui.state.borrow_mut().stderr = s,
                Ok(Msg::Exit(code)) => {
                    ui.finish(code);
                    return glib::ControlFlow::Break;
                }
                Err(TryRecvError::Empty) => return glib::ControlFlow::Continue,
                Err(TryRecvError::Disconnected) => {
                    ui.finish(None);
                    return glib::ControlFlow::Break;
                }
            }
        });
    }

    fn handle_event(&self, e: Event) {
        match e {
            Event::Phase { phase } => {
                self.set_status(phase.label(), false);
                self.w.progress.set_text(Some(phase.label()));
                self.w.progress.set_fraction(0.0);
            }
            Event::Progress {
                phase,
                done,
                total,
                bytes_per_sec,
            } => {
                let rate = format!("{}/s", human_bytes(bytes_per_sec));
                if total > 0 {
                    let frac = (done as f64 / total as f64).clamp(0.0, 1.0);
                    self.w.progress.set_fraction(frac);
                    let eta = if bytes_per_sec > 0 && total > done {
                        let secs = (total - done) / bytes_per_sec;
                        format!(" · {}:{:02} left", secs / 60, secs % 60)
                    } else {
                        String::new()
                    };
                    self.w
                        .progress
                        .set_text(Some(&format!("{:.0}% · {rate}{eta}", frac * 100.0)));
                } else {
                    self.w.progress.pulse();
                    self.w
                        .progress
                        .set_text(Some(&format!("{} · {rate}", human_bytes(done))));
                }
                if phase == Phase::Writing {
                    self.set_status("Writing image…", false);
                }
            }
            Event::Log { message } => self.log(&message),
            Event::Done {
                bytes,
                sha256,
                verified,
                seconds,
            } => {
                self.state.borrow_mut().done = true;
                self.w.progress.set_fraction(1.0);
                self.w.progress.set_text(Some("Done"));
                let check = if verified {
                    "Verified by reading the drive back."
                } else {
                    "Verification skipped."
                };
                let text = format!(
                    "Wrote {} in {seconds:.0}s. {check} Safe to unplug.",
                    human_bytes(bytes)
                );
                self.set_status(&text, false);
                self.w.status.add_css_class("status-ok");
                self.toast("Flash complete. The drive is safe to unplug.");
                self.log(&format!("SHA-256 {sha256}"));
            }
            Event::Error { message } => {
                self.state.borrow_mut().error = Some(message.clone());
                self.log(&format!("Error: {message}"));
            }
        }
    }

    fn finish(&self, code: Option<i32>) {
        let (done, error, stderr) = {
            let s = self.state.borrow();
            (s.done, s.error.clone(), s.stderr.trim().to_string())
        };
        if done {
            self.reset();
        } else if let Some(msg) = error {
            self.fail(&msg);
        } else if code == Some(126) {
            // pkexec: the authorization prompt was dismissed.
            self.fail("Authorization was cancelled. Nothing was written.");
        } else if !stderr.is_empty() {
            self.fail(&stderr);
        } else {
            let code = code
                .map(|c| c.to_string())
                .unwrap_or_else(|| "unknown".into());
            self.fail(&format!(
                "The writer stopped unexpectedly (exit code {code}). Nothing more was written."
            ));
        }
    }

    fn fail(&self, msg: &str) {
        self.w.progress.set_text(Some("Failed"));
        self.set_status(&format!("Failed: {msg}"), true);
        self.log(&format!("Failed: {msg}"));
        self.toast("Flash failed. See the status line for details.");
        self.reset();
    }

    /// Return every control to its idle state.
    fn reset(&self) {
        self.state.borrow_mut().writing = false;
        self.w.flash.set_label("Flash!");
        self.w.image_pick.set_sensitive(true);
        self.w.image_remove.set_sensitive(true);
        self.w.drive_pick.set_sensitive(true);
        self.w.drive_change.set_sensitive(true);
        self.w.status.remove_css_class("status-ok");
        self.refresh();
        if self.state.borrow().done {
            // A finished write needs a fresh choice before another one starts.
            self.w.flash.set_sensitive(false);
        }
    }
}

/// Used by the drive chooser: the drives to offer, given the preferences.
pub fn offered_drives(show_internal: bool) -> isoforge_core::Result<Vec<Disk>> {
    Ok(device::list_disks()?
        .into_iter()
        .filter(|d| show_internal || d.is_removable_or_usb())
        .collect())
}
