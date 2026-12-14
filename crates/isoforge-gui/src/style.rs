//! Theme, stylesheet and the application icon.

use std::path::PathBuf;

use gtk::gdk;

pub const APP_ID: &str = "io.github.foundryosss.IsoForge";
/// Brand colour, taken from the app icon.
const ACCENT: &str = "#F97316";

const CSS: &str = "
.step-card {
    padding: 22px 18px;
    border-radius: 18px;
}
.step-icon {
    color: ACCENT;
}
.step-title {
    font-weight: 700;
    font-size: 1.05em;
}
.connector {
    min-height: 2px;
    background-color: alpha(@window_fg_color, 0.18);
    border-radius: 2px;
}
.accent-link {
    color: ACCENT;
    font-weight: 600;
}
.flash-btn {
    background: ACCENT;
    color: #1c1917;
    font-weight: 700;
    font-size: 1.1em;
    padding: 10px 36px;
    border-radius: 999px;
}
.flash-btn:hover {
    background: alpha(ACCENT, 0.85);
}
.flash-btn:disabled {
    background: alpha(ACCENT, 0.25);
    color: alpha(@window_fg_color, 0.5);
}
.status-error {
    color: @error_color;
}
.status-ok {
    color: @success_color;
}
";

pub fn install() {
    let css = CSS.replace("ACCENT", ACCENT);
    let provider = gtk::CssProvider::new();
    #[allow(deprecated)]
    provider.load_from_data(&css);
    if let Some(display) = gdk::Display::default() {
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
}

pub fn apply_scheme(dark: bool) {
    let scheme = if dark {
        adw::ColorScheme::ForceDark
    } else {
        adw::ColorScheme::Default
    };
    adw::StyleManager::default().set_color_scheme(scheme);
}

/// The app icon: from the icon theme once installed, otherwise straight from
/// the source tree so a development run still shows it.
pub fn app_icon(pixels: i32) -> gtk::Image {
    let installed = gdk::Display::default()
        .map(|d| gtk::IconTheme::for_display(&d).has_icon(APP_ID))
        .unwrap_or(false);
    let img = match dev_icon_path().filter(|_| !installed) {
        Some(path) => gtk::Image::from_file(path),
        None => gtk::Image::from_icon_name(APP_ID),
    };
    img.set_pixel_size(pixels);
    img
}

fn dev_icon_path() -> Option<PathBuf> {
    // target/{debug,release}/isoforge-gui  ->  linux/
    let root = std::env::current_exe()
        .ok()?
        .parent()?
        .parent()?
        .parent()?
        .to_path_buf();
    let p = root.join("data/icons/io.github.foundryosss.IsoForge.svg");
    p.exists().then_some(p)
}
