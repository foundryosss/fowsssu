//! Dialogs: preferences, the drive chooser, help and about.

use std::rc::Rc;

use adw::prelude::*;
use isoforge_core::device::Disk;

use crate::settings::{self, Settings};
use crate::style::APP_ID;
use crate::window::{self, drive_summary, Ui};

const PROJECT_URL: &str = "https://github.com/foundryosss/fosswin";

fn icon_button(icon: &str, tooltip: &str) -> gtk::Button {
    let b = gtk::Button::from_icon_name(icon);
    b.set_tooltip_text(Some(tooltip));
    b
}

/// A preferences row bound to one boolean. Changes are saved at once.
fn switch_row(
    ui: &Ui,
    title: &str,
    subtitle: &str,
    active: bool,
    set: fn(&mut Settings, bool),
) -> adw::SwitchRow {
    let row = adw::SwitchRow::builder()
        .title(title)
        .subtitle(subtitle)
        .active(active)
        .build();
    let ui = ui.clone();
    row.connect_active_notify(move |r| {
        set(&mut ui.settings.borrow_mut(), r.is_active());
        ui.settings_changed();
    });
    row
}

pub fn preferences(ui: &Ui) {
    let s = ui.settings.borrow().clone();
    let dialog = adw::PreferencesDialog::new();
    let page = adw::PreferencesPage::new();

    let writing = adw::PreferencesGroup::builder().title("Writing").build();
    writing.add(&switch_row(
        ui,
        "Verify after writing",
        "Read the drive back and compare hashes. Recommended.",
        s.verify,
        |st, v| st.verify = v,
    ));
    writing.add(&switch_row(
        ui,
        "Eject when finished",
        "Power the drive down so it can be unplugged safely.",
        s.eject,
        |st, v| st.eject = v,
    ));
    page.add(&writing);

    let safety = adw::PreferencesGroup::builder()
        .title("Safety")
        .description("Protected drives, such as the one holding your system, are never offered.")
        .build();
    safety.add(&switch_row(
        ui,
        "Require a checksum",
        "Refuse images with no published SHA-256 file to check against.",
        s.require_checksum,
        |st, v| st.require_checksum = v,
    ));
    safety.add(&switch_row(
        ui,
        "Show internal drives",
        "Offer non-USB drives too. Only turn this on if you know what you're doing.",
        s.show_internal,
        |st, v| st.show_internal = v,
    ));
    page.add(&safety);

    let appearance = adw::PreferencesGroup::builder().title("Appearance").build();
    appearance.add(&switch_row(
        ui,
        "Dark theme",
        "Use the dark appearance.",
        s.dark_theme,
        |st, v| st.dark_theme = v,
    ));
    page.add(&appearance);

    let file = adw::PreferencesGroup::new();
    let location = adw::ActionRow::builder()
        .title("Settings file")
        .subtitle(settings::path().display().to_string())
        .subtitle_selectable(true)
        .build();
    file.add(&location);
    page.add(&file);

    dialog.add(&page);
    dialog.present(Some(&ui.win));
}

/// Pick a drive from a list. Protected drives are shown but cannot be picked.
pub fn drive_chooser(ui: &Ui) {
    if ui.state.borrow().writing {
        return;
    }
    let dialog = adw::Dialog::builder()
        .title("Select target")
        .content_width(540)
        .content_height(460)
        .build();

    let header = adw::HeaderBar::new();
    let rescan = icon_button("view-refresh-symbolic", "Rescan");
    header.pack_end(&rescan);

    let holder = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let scroll = gtk::ScrolledWindow::builder()
        .child(&holder)
        .vexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .build();
    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    view.set_content(Some(&scroll));
    dialog.set_child(Some(&view));

    fill_drives(&holder, ui, &dialog);
    {
        let holder = holder.clone();
        let ui = ui.clone();
        let dialog = dialog.clone();
        rescan.connect_clicked(move |_| fill_drives(&holder, &ui, &dialog));
    }

    dialog.present(Some(&ui.win));
}

/// Rebuild the list of offered drives inside `holder`.
fn fill_drives(holder: &gtk::Box, ui: &Ui, dialog: &adw::Dialog) {
    while let Some(child) = holder.first_child() {
        holder.remove(&child);
    }

    let show_internal = ui.settings.borrow().show_internal;
    let drives = match window::offered_drives(show_internal) {
        Ok(d) => d,
        Err(e) => {
            holder.append(
                &adw::StatusPage::builder()
                    .icon_name("dialog-error-symbolic")
                    .title("Could not list drives")
                    .description(e.to_string())
                    .vexpand(true)
                    .build(),
            );
            return;
        }
    };

    if drives.is_empty() {
        holder.append(
            &adw::StatusPage::builder()
                .icon_name("drive-removable-media-symbolic")
                .title("No drives found")
                .description("Plug in a USB drive. It will appear here automatically.")
                .vexpand(true)
                .build(),
        );
        return;
    }

    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    list.set_margin_top(18);
    list.set_margin_bottom(18);
    list.set_margin_start(18);
    list.set_margin_end(18);
    list.set_valign(gtk::Align::Start);

    for d in &drives {
        let pickable = is_pickable(d);
        let (title, sub) = drive_summary(d);
        let row = adw::ActionRow::builder()
            .title(&title)
            .subtitle(&sub)
            .activatable(pickable)
            .build();
        row.add_prefix(&gtk::Image::from_icon_name(
            "drive-removable-media-symbolic",
        ));
        if pickable {
            row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        } else {
            let tag = gtk::Label::new(Some("Unavailable"));
            tag.add_css_class("dim-label");
            row.add_suffix(&tag);
        }
        list.append(&row);
    }

    let drives = Rc::new(drives);
    {
        let ui = ui.clone();
        let dialog = dialog.clone();
        list.connect_row_activated(move |_, row| {
            let Ok(idx) = usize::try_from(row.index()) else {
                return;
            };
            if let Some(drive) = drives.get(idx).cloned() {
                dialog.close();
                ui.set_drive(Some(drive));
            }
        });
    }
    holder.append(&list);
}

fn is_pickable(d: &Disk) -> bool {
    d.protected_reasons.is_empty() && !d.read_only && d.size_bytes > 0
}

pub fn help(ui: &Ui) {
    let dialog = adw::Dialog::builder()
        .title("Help")
        .content_width(560)
        .content_height(600)
        .build();

    let header = adw::HeaderBar::new();
    let about = icon_button("help-about-symbolic", "About IsoForge");
    about.set_label("About");
    header.pack_end(&about);
    {
        let ui = ui.clone();
        about.connect_clicked(move |_| show_about(&ui));
    }

    let page = adw::PreferencesPage::new();

    let steps = adw::PreferencesGroup::builder()
        .title("Making a bootable drive")
        .build();
    for (n, title, sub) in [
        (
            "1",
            "Choose an image",
            "An ISO, IMG or RAW file, optionally compressed (.gz, .xz, .bz2, .zst). Drop it on the window too.",
        ),
        (
            "2",
            "Choose the target drive",
            "Only removable USB drives are offered. Protected drives never are.",
        ),
        (
            "3",
            "Click Flash! and confirm",
            "The drive is erased and the image is written, then read back to check it.",
        ),
    ] {
        let row = adw::ActionRow::builder()
            .title(title)
            .subtitle(sub)
            .subtitle_lines(0)
            .build();
        let num = gtk::Label::new(Some(n));
        num.add_css_class("title-2");
        num.set_width_chars(2);
        row.add_prefix(&num);
        steps.add(&row);
    }
    page.add(&steps);

    let safety = adw::PreferencesGroup::builder().title("Safety").build();
    for (icon, title, sub) in [
        (
            "emblem-ok-symbolic",
            "Checked before erasing",
            "When a .sha256 or SHA256SUMS file is present, the image is verified first.",
        ),
        (
            "view-refresh-symbolic",
            "Read back after writing",
            "The drive's contents are compared with what was written.",
        ),
        (
            "security-high-symbolic",
            "Protected drives",
            "Drives holding the running system, swap, or LVM, RAID or LUKS members are refused.",
        ),
    ] {
        let row = adw::ActionRow::builder()
            .title(title)
            .subtitle(sub)
            .subtitle_lines(0)
            .build();
        row.add_prefix(&gtk::Image::from_icon_name(icon));
        safety.add(&row);
    }
    page.add(&safety);

    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    view.set_content(Some(&page));
    dialog.set_child(Some(&view));
    dialog.present(Some(&ui.win));
}

fn show_about(ui: &Ui) {
    let about = adw::AboutDialog::builder()
        .application_name("IsoForge")
        .application_icon(APP_ID)
        .version(env!("CARGO_PKG_VERSION"))
        .developer_name("IsoForge contributors")
        .comments("Write disk images to USB drives: verified, safe and fast.")
        .website(PROJECT_URL)
        .issue_url(format!("{PROJECT_URL}/issues"))
        .license_type(gtk::License::MitX11)
        .copyright("© IsoForge contributors")
        .build();
    about.present(Some(&ui.win));
}
