use gtk::prelude::*;
use gtk::{Box, Label, Orientation};

use crate::browser::engine::{BrowserEngine, SandboxStatus};
use crate::ui::logo::build_mark;

fn sandbox_label(status: SandboxStatus) -> String {
    match status {
        SandboxStatus::Active => rust_i18n::t!("about.sandbox_on").to_string(),
        SandboxStatus::Disabled => rust_i18n::t!("about.sandbox_off").to_string(),
        SandboxStatus::NotApplicable => rust_i18n::t!("about.sandbox_unavailable").to_string(),
    }
}

fn sandbox_css_class(status: SandboxStatus) -> &'static str {
    match status {
        SandboxStatus::Disabled => "error",
        SandboxStatus::Active | SandboxStatus::NotApplicable => "dim-label",
    }
}

pub fn build_about() -> Box {
    let page = Box::new(Orientation::Vertical, 16);

    page.set_vexpand(true);
    page.set_hexpand(true);
    page.set_valign(gtk::Align::Center);
    page.set_halign(gtk::Align::Center);

    let mark = build_mark(72);

    mark.set_halign(gtk::Align::Center);

    let title = Label::new(Some("axysBrowser"));
    title.add_css_class("title-1");

    let version = Label::new(Some(&format!("axysBrowser {}", env!("CARGO_PKG_VERSION"))));
    version.add_css_class("dim-label");

    let description = Label::new(Some(&rust_i18n::t!("about.description")));

    description.set_wrap(true);
    description.set_max_width_chars(60);
    description.set_justify(gtk::Justification::Center);

    let author = Label::new(Some(&rust_i18n::t!("about.author")));

    author.add_css_class("title-3");

    let copyright = Label::new(Some(&rust_i18n::t!("about.copyright")));

    copyright.add_css_class("dim-label");

    let license = Label::new(Some("AXYS Attribution License 1.0"));

    license.add_css_class("dim-label");

    let sandbox_status = BrowserEngine::sandbox_status();

    let sandbox = Label::new(Some(&sandbox_label(sandbox_status)));

    sandbox.set_wrap(true);
    sandbox.set_max_width_chars(60);
    sandbox.set_justify(gtk::Justification::Center);
    sandbox.add_css_class(sandbox_css_class(sandbox_status));

    let notice = Label::new(Some(&rust_i18n::t!("about.notice")));

    notice.set_wrap(true);
    notice.set_max_width_chars(60);
    notice.set_justify(gtk::Justification::Center);
    notice.add_css_class("dim-label");

    page.append(&mark);

    page.append(&title);
    page.append(&version);
    page.append(&description);
    page.append(&author);
    page.append(&copyright);
    page.append(&license);
    page.append(&sandbox);
    page.append(&notice);

    page
}

#[cfg(test)]
mod tests {
    use crate::browser::engine::SandboxStatus;

    use super::{sandbox_css_class, sandbox_label};

    #[test]
    fn each_sandbox_status_has_its_own_label() {
        let active = sandbox_label(SandboxStatus::Active);
        let disabled = sandbox_label(SandboxStatus::Disabled);
        let unavailable = sandbox_label(SandboxStatus::NotApplicable);

        assert!(!active.is_empty());
        assert!(!disabled.is_empty());
        assert!(!unavailable.is_empty());
        assert_ne!(active, disabled);
        assert_ne!(active, unavailable);
        assert_ne!(disabled, unavailable);
    }

    #[test]
    fn only_a_disabled_sandbox_uses_the_error_style() {
        assert_eq!(sandbox_css_class(SandboxStatus::Active), "dim-label");
        assert_eq!(sandbox_css_class(SandboxStatus::Disabled), "error");
        assert_eq!(sandbox_css_class(SandboxStatus::NotApplicable), "dim-label");
    }
}
