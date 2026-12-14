//! IsoForge desktop app.
//!
//! Usage: `isoforge-gui [IMAGE] [--preferences | --help]`
//! IMAGE is preselected; the flags open a window at launch.

mod dialogs;
mod runner;
mod settings;
mod style;
mod window;

use std::path::PathBuf;

use gtk::glib;
use gtk::prelude::*;
use window::OpenAtStart;

fn main() -> glib::ExitCode {
    let mut initial_image = None;
    let mut open = OpenAtStart::Nothing;
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--preferences" | "--settings" => open = OpenAtStart::Preferences,
            "--help" | "--about" => open = OpenAtStart::Help,
            path => initial_image = Some(PathBuf::from(path)),
        }
    }

    let app = adw::Application::builder()
        .application_id(style::APP_ID)
        .build();
    app.connect_activate(move |app| window::build(app, initial_image.clone(), open));
    // Only the program name goes to GTK, so our own flags are not parsed twice.
    let argv0 = vec![std::env::args()
        .next()
        .unwrap_or_else(|| "isoforge-gui".into())];
    app.run_with_args(&argv0)
}
