use gtk::prelude::*;
use gtk::{Box, Label, Orientation, ScrolledWindow, Switch};
use std::rc::Rc;

use crate::app_state::AppState;
use crate::ui::menu::{ShowPicker, build_picker};

const AUTO_UNLOAD_CHOICES: [Option<u64>; 5] = [None, Some(5), Some(15), Some(30), Some(60)];
const MEMORY_LIMIT_CHOICES: [Option<usize>; 5] =
    [None, Some(512), Some(1024), Some(2048), Some(4096)];

fn row(title: &str, description: &str) -> Box {
    row_with_description(title, description).0
}

/// Like [`row`], but also returns the description label so callers can
/// refresh its text in place (e.g. the remembered-permission count).
fn row_with_description(title: &str, description: &str) -> (Box, Label) {
    let row = Box::new(Orientation::Horizontal, 12);

    let labels = Box::new(Orientation::Vertical, 2);

    labels.set_hexpand(true);

    let title_label = Label::new(Some(title));

    title_label.set_halign(gtk::Align::Start);

    let description_label = Label::new(Some(description));

    description_label.add_css_class("dim-label");

    description_label.set_halign(gtk::Align::Start);

    description_label.set_wrap(true);

    labels.append(&title_label);

    labels.append(&description_label);

    row.append(&labels);

    (row, description_label)
}

/// The "remembered site permissions" row: the count and a button that forgets
/// them all.
///
/// Only the backend that can ask a page for a decision has one. Servo 0.7
/// cannot, so the Windows build has no store to show and gets no row that would
/// report a count of zero forever.
#[cfg(target_os = "linux")]
fn remembered_permissions_row(permissions: crate::browser::permissions::PermissionManager) -> Box {
    let description = format!(
        "{} ({})",
        rust_i18n::t!("settings.permissions_description"),
        permissions.decision_count()
    );

    let (row, description_label) =
        row_with_description(&rust_i18n::t!("settings.permissions"), &description);

    let reset = gtk::Button::with_label(&rust_i18n::t!("settings.permissions_reset"));

    reset.set_valign(gtk::Align::Center);

    let status = Label::new(None);

    status.add_css_class("dim-label");

    {
        let permissions = permissions.clone();
        let status = status.clone();
        let description_label = description_label.clone();

        reset.connect_clicked(move |_| match permissions.clear_all() {
            Ok(()) => {
                // Refresh the count in place: the description is built once.
                description_label.set_text(&format!(
                    "{} ({})",
                    rust_i18n::t!("settings.permissions_description"),
                    permissions.decision_count()
                ));

                status.set_text(&rust_i18n::t!("settings.permissions_cleared"));
            }
            Err(error) => {
                eprintln!("Failed to forget permissions: {error}");
                status.set_text(&rust_i18n::t!("settings.permissions_clear_failed"));
            }
        });
    }

    row.append(&status);
    row.append(&reset);

    row
}

pub fn build_settings(
    state: Rc<AppState>,
    on_clear_browsing_data: crate::app_state::ClearBrowsingData,
    show_picker: ShowPicker,
    #[cfg(target_os = "linux")] permissions: crate::browser::permissions::PermissionManager,
) -> ScrolledWindow {
    let page = Box::new(Orientation::Vertical, 18);

    page.set_margin_top(28);
    page.set_margin_bottom(28);
    page.set_margin_start(28);
    page.set_margin_end(28);

    page.set_vexpand(true);

    page.set_hexpand(true);

    let title = Label::new(Some(&rust_i18n::t!("settings.title")));

    title.add_css_class("title-1");

    title.set_halign(gtk::Align::Start);

    let appearance_title = Label::new(Some(&rust_i18n::t!("settings.appearance")));

    appearance_title.add_css_class("title-3");

    appearance_title.set_halign(gtk::Align::Start);

    let dark = state.settings.borrow().dark_mode;

    let appearance = build_picker(
        vec![
            rust_i18n::t!("settings.dark").to_string(),
            rust_i18n::t!("settings.light").to_string(),
        ],
        if dark { 0 } else { 1 },
        {
            let state = state.clone();

            Rc::new(move |selected| state.set_dark_mode(selected == 0))
        },
        show_picker.clone(),
    );

    appearance.set_halign(gtk::Align::Start);

    let search_title = Label::new(Some(&rust_i18n::t!("settings.search")));

    search_title.add_css_class("title-3");

    search_title.set_halign(gtk::Align::Start);

    let engine_names: Vec<String> = crate::browser::address::KNOWN_ENGINES
        .iter()
        .map(|(_, name)| name.to_string())
        .collect();

    let selected = crate::browser::address::KNOWN_ENGINES
        .iter()
        .position(|(id, _)| *id == state.settings.borrow().search_engine)
        .unwrap_or(0);

    let search = build_picker(
        engine_names,
        selected,
        {
            let state = state.clone();

            Rc::new(move |picked| {
                crate::browser::address::KNOWN_ENGINES
                    .get(picked)
                    .is_some_and(|(id, _)| state.set_search_engine(id))
            })
        },
        show_picker.clone(),
    );

    search.set_halign(gtk::Align::Start);

    let search_note = Label::new(Some(&rust_i18n::t!("settings.search_note")));

    search_note.add_css_class("dim-label");

    search_note.set_halign(gtk::Align::Start);

    let zoom_row = row(
        &rust_i18n::t!("settings.default_zoom"),
        &rust_i18n::t!("settings.default_zoom_description"),
    );

    let zoom_choice_labels: Vec<String> = crate::app_state::ZOOM_LEVELS
        .iter()
        .map(|level| format!("{}%", (*level * 100.0).round() as i64))
        .collect();

    let selected_zoom = crate::app_state::ZOOM_LEVELS
        .iter()
        .position(|level| (*level - state.settings.borrow().default_zoom).abs() < 0.001)
        .unwrap_or(2);

    let zoom_picker = build_picker(
        zoom_choice_labels,
        selected_zoom,
        {
            let state = state.clone();

            Rc::new(move |picked| {
                let Some(level) = crate::app_state::ZOOM_LEVELS.get(picked).copied() else {
                    return false;
                };

                state.set_default_zoom(level)
            })
        },
        show_picker.clone(),
    );

    zoom_picker.set_valign(gtk::Align::Center);
    zoom_row.append(&zoom_picker);

    let privacy_title = Label::new(Some(&rust_i18n::t!("settings.privacy_security")));

    privacy_title.add_css_class("title-3");

    privacy_title.set_halign(gtk::Align::Start);

    let tracking_row = row(
        &rust_i18n::t!("settings.tracking_prevention"),
        &rust_i18n::t!("settings.tracking_description"),
    );

    let tracking_switch = Switch::new();

    tracking_switch.set_active(state.settings.borrow().tracking_prevention);

    // Fixed height: in tall rows the switch would otherwise stretch.
    tracking_switch.set_valign(gtk::Align::Center);

    tracking_row.append(&tracking_switch);

    {
        let state = state.clone();
        let tracking_switch_weak = tracking_switch.downgrade();

        tracking_switch.connect_active_notify(move |switch| {
            if !state.set_tracking_prevention(switch.is_active())
                && let Some(switch) = tracking_switch_weak.upgrade()
            {
                switch.set_tooltip_text(Some(&rust_i18n::t!("settings.save_failed")));
                switch.set_active(!switch.is_active());
            }
        });
    }

    let cookies_row = row(
        &rust_i18n::t!("settings.cookies"),
        &rust_i18n::t!("settings.cookies_description"),
    );

    let selected_cookie = match state.settings.borrow().cookie_policy.as_str() {
        "always" => 1,
        "never" => 2,
        _ => 0,
    };

    let cookies = build_picker(
        vec![
            rust_i18n::t!("settings.cookies_no_third_party").to_string(),
            rust_i18n::t!("settings.cookies_always").to_string(),
            rust_i18n::t!("settings.cookies_never").to_string(),
        ],
        selected_cookie,
        {
            let state = state.clone();

            Rc::new(move |picked| {
                let policy = match picked {
                    1 => "always",
                    2 => "never",
                    _ => "no-third-party",
                };

                state.set_cookie_policy(policy)
            })
        },
        show_picker.clone(),
    );

    // A picker is a control, not a full-width row: right-align it at its
    // natural width so "Block third-party" cannot claim half the page.
    cookies.set_halign(gtk::Align::End);
    cookies.set_valign(gtk::Align::Center);

    cookies_row.append(&cookies);

    let clear_row = row(
        &rust_i18n::t!("settings.clear_data"),
        &rust_i18n::t!("settings.clear_data_description"),
    );

    let clear_box = Box::new(Orientation::Vertical, 4);

    clear_box.set_halign(gtk::Align::End);

    let clear_button = gtk::Button::with_label(&rust_i18n::t!("settings.clear_data"));

    clear_button.add_css_class("destructive-action");

    let clear_status = Label::new(None);

    clear_status.add_css_class("dim-label");

    clear_status.set_halign(gtk::Align::End);

    {
        let on_clear_browsing_data = on_clear_browsing_data.clone();
        let clear_status = clear_status.clone();

        clear_button.connect_clicked(move |_| {
            clear_status.set_text(&rust_i18n::t!("settings.clearing"));

            let clear_status = clear_status.clone();

            on_clear_browsing_data(Rc::new(move |ok| {
                clear_status.set_text(&rust_i18n::t!(if ok {
                    "settings.clear_data_done"
                } else {
                    "settings.clear_data_failed"
                }));
            }));
        });
    }

    clear_box.append(&clear_button);
    clear_box.append(&clear_status);
    clear_row.append(&clear_box);

    let developer_row = row(
        &rust_i18n::t!("settings.developer_tools"),
        &rust_i18n::t!("settings.developer_description"),
    );

    let developer_switch = Switch::new();

    developer_switch.set_active(state.settings.borrow().developer_tools);

    developer_switch.set_valign(gtk::Align::Center);

    developer_row.append(&developer_switch);

    {
        let state = state.clone();
        let developer_switch_weak = developer_switch.downgrade();

        developer_switch.connect_active_notify(move |switch| {
            if !state.set_developer_tools(switch.is_active())
                && let Some(switch) = developer_switch_weak.upgrade()
            {
                switch.set_tooltip_text(Some(&rust_i18n::t!("settings.save_failed")));
                switch.set_active(!switch.is_active());
            }
        });
    }

    let hw_row = row(
        &rust_i18n::t!("settings.hw_accel"),
        &rust_i18n::t!("settings.hw_accel_description"),
    );

    let hw_switch = Switch::new();

    hw_switch.set_active(state.settings.borrow().hardware_acceleration);

    hw_switch.set_valign(gtk::Align::Center);

    hw_row.append(&hw_switch);

    {
        let state = state.clone();
        let hw_switch_weak = hw_switch.downgrade();

        hw_switch.connect_active_notify(move |switch| {
            if !state.set_hardware_acceleration(switch.is_active())
                && let Some(switch) = hw_switch_weak.upgrade()
            {
                switch.set_tooltip_text(Some(&rust_i18n::t!("settings.save_failed")));
                switch.set_active(!switch.is_active());
            }
        });
    }

    let clipboard_row = row(
        &rust_i18n::t!("settings.clipboard_reads"),
        &rust_i18n::t!("settings.clipboard_reads_description"),
    );

    let clipboard_switch = Switch::new();

    clipboard_switch.set_active(state.settings.borrow().allow_clipboard_reads);

    clipboard_switch.set_valign(gtk::Align::Center);

    clipboard_row.append(&clipboard_switch);

    {
        let state = state.clone();
        let clipboard_switch_weak = clipboard_switch.downgrade();

        clipboard_switch.connect_active_notify(move |switch| {
            if !state.set_allow_clipboard_reads(switch.is_active())
                && let Some(switch) = clipboard_switch_weak.upgrade()
            {
                switch.set_tooltip_text(Some(&rust_i18n::t!("settings.save_failed")));
                switch.set_active(!switch.is_active());
            }
        });
    }

    let gestures_row = row(
        &rust_i18n::t!("settings.mouse_gestures"),
        &rust_i18n::t!("settings.mouse_gestures_description"),
    );

    let gestures_switch = Switch::new();

    gestures_switch.set_active(state.settings.borrow().enable_mouse_gestures);

    gestures_switch.set_valign(gtk::Align::Center);

    gestures_row.append(&gestures_switch);

    {
        let state = state.clone();
        let gestures_switch_weak = gestures_switch.downgrade();

        gestures_switch.connect_active_notify(move |switch| {
            if !state.set_mouse_gestures(switch.is_active())
                && let Some(switch) = gestures_switch_weak.upgrade()
            {
                switch.set_tooltip_text(Some(&rust_i18n::t!("settings.save_failed")));
                switch.set_active(!switch.is_active());
            }
        });
    }

    let auto_unload_row = row(
        &rust_i18n::t!("settings.auto_unload"),
        &rust_i18n::t!("settings.auto_unload_description"),
    );

    let selected_auto_unload = AUTO_UNLOAD_CHOICES
        .iter()
        .position(|choice| *choice == state.settings.borrow().auto_unload_tabs_minutes)
        .unwrap_or(2);

    let auto_unload_labels: Vec<String> = AUTO_UNLOAD_CHOICES
        .iter()
        .map(|choice| match choice {
            None => rust_i18n::t!("settings.off").to_string(),
            Some(minutes) => rust_i18n::t!("settings.minutes", minutes = *minutes).to_string(),
        })
        .collect();

    let auto_unload = build_picker(
        auto_unload_labels,
        selected_auto_unload,
        {
            let state = state.clone();

            Rc::new(move |picked| {
                let minutes = AUTO_UNLOAD_CHOICES.get(picked).copied().flatten();

                state.set_auto_unload_tabs_minutes(minutes)
            })
        },
        show_picker.clone(),
    );

    auto_unload.set_valign(gtk::Align::Center);
    auto_unload_row.append(&auto_unload);

    let memory_limit_row = row(
        &rust_i18n::t!("settings.memory_limit"),
        &rust_i18n::t!("settings.memory_limit_description"),
    );

    let selected_memory_limit = MEMORY_LIMIT_CHOICES
        .iter()
        .position(|choice| *choice == state.settings.borrow().global_memory_limit_mb)
        .unwrap_or(0);

    let memory_limit_labels: Vec<String> = MEMORY_LIMIT_CHOICES
        .iter()
        .map(|choice| match choice {
            None => rust_i18n::t!("settings.off").to_string(),
            Some(mb) => rust_i18n::t!("settings.memory_limit_mb", mb = *mb).to_string(),
        })
        .collect();

    let memory_limit = build_picker(
        memory_limit_labels,
        selected_memory_limit,
        {
            let state = state.clone();

            Rc::new(move |picked| {
                let limit = MEMORY_LIMIT_CHOICES.get(picked).copied().flatten();

                state.set_global_memory_limit_mb(limit)
            })
        },
        show_picker.clone(),
    );

    memory_limit.set_valign(gtk::Align::Center);
    memory_limit_row.append(&memory_limit);

    #[cfg(target_os = "linux")]
    let permissions_row = remembered_permissions_row(permissions);

    let language_title = Label::new(Some(&rust_i18n::t!("settings.language")));

    language_title.add_css_class("title-3");

    language_title.set_halign(gtk::Align::Start);

    let selected_language = match state.settings.borrow().language.as_str() {
        "es" => 1,
        _ => 0,
    };

    let language = build_picker(
        vec![
            rust_i18n::t!("settings.english").to_string(),
            rust_i18n::t!("settings.spanish").to_string(),
        ],
        selected_language,
        {
            let state = state.clone();

            Rc::new(move |picked| state.set_language(if picked == 1 { "es" } else { "en" }))
        },
        show_picker,
    );

    language.set_halign(gtk::Align::Start);

    page.append(&title);

    page.append(&appearance_title);

    page.append(&appearance);

    page.append(&search_title);

    page.append(&search);

    page.append(&search_note);

    page.append(&zoom_row);

    page.append(&privacy_title);

    // These controls change WebKit behaviour (ITP, cookie policy, developer
    // extras, GPU policy, clipboard permission). Servo 0.7 exposes no entry
    // point for any of them, so the Windows build does not show a switch that
    // would only pretend to work (see README "Platform differences").
    #[cfg(target_os = "linux")]
    page.append(&tracking_row);

    #[cfg(target_os = "linux")]
    page.append(&cookies_row);

    page.append(&clear_row);

    #[cfg(target_os = "linux")]
    page.append(&developer_row);

    #[cfg(target_os = "linux")]
    page.append(&hw_row);

    #[cfg(target_os = "linux")]
    page.append(&clipboard_row);

    page.append(&gestures_row);

    page.append(&auto_unload_row);

    page.append(&memory_limit_row);

    #[cfg(target_os = "linux")]
    page.append(&permissions_row);

    page.append(&language_title);

    page.append(&language);
    let scroller = ScrolledWindow::new();

    scroller.set_hexpand(true);
    scroller.set_vexpand(true);
    scroller.set_child(Some(&page));

    scroller
}
