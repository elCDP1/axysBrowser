use gtk::prelude::*;
use gtk::{Box, Button, Label, Orientation, ScrolledWindow, Separator};
use std::rc::Rc;

use crate::browser::history::HistoryManager;

/// Page-scoped / system actions the Tools page can trigger. Each one maps
/// to a `win.*` action owned by the window, so the same code runs whether
/// it is invoked from here or from the hamburger menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolAction {
    Bookmarks,
    Resources,
    DownloadsFolder,
}

pub struct ToolsDeps {
    pub on_downloads: Rc<dyn Fn()>,
    pub on_history: Rc<dyn Fn()>,
    pub on_clear_browsing_data: crate::app_state::ClearBrowsingData,
    pub history: HistoryManager,
    /// Runs a page/system action (maps to a `win.*` action).
    pub on_tool: Rc<dyn Fn(ToolAction)>,
}

fn section_title(key: &str) -> Label {
    let label = Label::new(Some(&rust_i18n::t!(key)));

    label.add_css_class("title-3");

    label.set_halign(gtk::Align::Start);

    label
}

/// A flat button that runs a [`ToolAction`] when clicked.
fn tool_button(label_key: &str, action: ToolAction, on_tool: &Rc<dyn Fn(ToolAction)>) -> Button {
    let button = Button::with_label(&rust_i18n::t!(label_key));

    button.set_halign(gtk::Align::Start);

    let on_tool = on_tool.clone();

    button.connect_clicked(move |_| {
        on_tool(action);
    });

    button
}

/// Escapes raw page source so it can be dropped into a `<pre>` without the
/// markup (or any `<script>` inside it) being interpreted.
pub fn escape_html(source: &str) -> String {
    let mut escaped = String::with_capacity(source.len());

    for ch in source.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            _ => escaped.push(ch),
        }
    }

    escaped
}

/// Full HTML document shown by "View page source".
pub fn source_document(source: &str) -> String {
    format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\">\
         <meta name=\"color-scheme\" content=\"light dark\">\
         <title>{}</title></head>\
         <body style=\"margin:0;background:Canvas;color:CanvasText\">\
         <pre style=\"white-space:pre-wrap;word-wrap:break-word;\
         font-family:monospace;font-size:13px;padding:12px;\">{}</pre></body></html>",
        escape_html(&rust_i18n::t!("tools.source_title")),
        escape_html(source)
    )
}

pub fn build_tools(deps: ToolsDeps) -> ScrolledWindow {
    let ToolsDeps {
        on_downloads,
        on_history,
        on_clear_browsing_data,
        history,
        on_tool,
    } = deps;

    let page = Box::new(Orientation::Vertical, 14);

    page.set_margin_top(28);
    page.set_margin_bottom(28);
    page.set_margin_start(28);
    page.set_margin_end(28);

    page.set_vexpand(true);
    page.set_hexpand(true);

    let title = Label::new(Some(&rust_i18n::t!("tools.title")));

    title.add_css_class("title-1");

    title.set_halign(gtk::Align::Start);

    page.append(&title);

    let status = Label::new(None);

    status.add_css_class("dim-label");

    status.set_halign(gtk::Align::Start);

    /*
     * Browser pages (Chromium's "More tools" grouping).
     */
    page.append(&section_title("tools.browser"));

    let browser_row = Box::new(Orientation::Horizontal, 8);

    let downloads = Button::with_label(&rust_i18n::t!("tools.open_downloads"));

    downloads.set_halign(gtk::Align::Start);

    {
        let callback = on_downloads.clone();

        downloads.connect_clicked(move |_| {
            callback();
        });
    }

    let history_button = Button::with_label(&rust_i18n::t!("history.title"));

    history_button.set_halign(gtk::Align::Start);

    {
        let callback = on_history.clone();

        history_button.connect_clicked(move |_| {
            callback();
        });
    }

    browser_row.append(&downloads);
    browser_row.append(&history_button);
    browser_row.append(&tool_button(
        "tools.bookmarks",
        ToolAction::Bookmarks,
        &on_tool,
    ));
    browser_row.append(&tool_button(
        "tools.resources",
        ToolAction::Resources,
        &on_tool,
    ));

    page.append(&browser_row);

    /*
     * Keyboard shortcuts reference. Static, real browser behaviour: every
     * row below is wired in ui::shortcuts.
     */
    page.append(&section_title("tools.shortcuts"));

    let shortcuts = [
        ("Ctrl+T", "tools.shortcut_new_tab"),
        ("Ctrl+W", "tools.shortcut_close_tab"),
        ("Ctrl+Shift+T", "tools.shortcut_reopen_tab"),
        ("Ctrl+Tab", "tools.shortcut_next_tab"),
        ("Ctrl+L", "tools.shortcut_address"),
        ("Ctrl+R", "tools.shortcut_reload"),
        ("Ctrl+F", "tools.shortcut_find"),
        ("Ctrl+P", "tools.shortcut_print"),
        ("Ctrl+S", "tools.shortcut_save_page"),
        ("Ctrl+U", "tools.shortcut_view_source"),
        ("Ctrl+D", "tools.shortcut_bookmark_page"),
        ("Ctrl+H", "tools.shortcut_history"),
        ("Ctrl+J", "tools.shortcut_downloads"),
        ("Ctrl+Shift+O", "tools.shortcut_bookmarks"),
        ("Ctrl+Shift+Del", "tools.shortcut_clear_data"),
        ("Ctrl+Shift+N", "tools.shortcut_private"),
    ];

    let shortcuts_grid = gtk::Grid::new();

    shortcuts_grid.set_row_spacing(6);
    shortcuts_grid.set_column_spacing(18);

    for (row_index, (keys, key)) in shortcuts.into_iter().enumerate() {
        let keys_label = Label::new(Some(keys));

        keys_label.add_css_class("title-3");
        keys_label.set_halign(gtk::Align::Start);

        let description = Label::new(Some(&rust_i18n::t!(key)));

        description.add_css_class("dim-label");
        description.set_halign(gtk::Align::Start);

        shortcuts_grid.attach(&keys_label, 0, row_index as i32, 1, 1);
        shortcuts_grid.attach(&description, 1, row_index as i32, 1, 1);
    }

    page.append(&shortcuts_grid);

    page.append(&Separator::new(Orientation::Horizontal));

    /*
     * System.
     */
    page.append(&section_title("tools.system"));

    page.append(&tool_button(
        "tools.open_downloads_folder",
        ToolAction::DownloadsFolder,
        &on_tool,
    ));

    page.append(&Separator::new(Orientation::Horizontal));

    /*
     * Browsing data.
     */
    page.append(&section_title("tools.browsing_data"));

    let browsing_data = Button::with_label(&rust_i18n::t!("tools.clear_browsing_data"));

    browsing_data.set_halign(gtk::Align::Start);

    browsing_data.add_css_class("destructive-action");

    {
        let callback = on_clear_browsing_data.clone();
        let status = status.clone();

        browsing_data.connect_clicked(move |_| {
            status.set_text(&rust_i18n::t!("tools.clearing"));

            let status = status.clone();

            callback(Rc::new(move |ok| {
                status.set_text(&rust_i18n::t!(if ok {
                    "tools.cleared"
                } else {
                    "tools.clear_failed"
                }));
            }));
        });
    }

    page.append(&browsing_data);

    // Manual age-based history cleanup (the manager also caps the total at
    // MAX_HISTORY_ENTRIES, oldest first).
    let purge_row = Box::new(Orientation::Horizontal, 8);

    for (label_key, max_age_secs) in [
        ("history.older_day", 86_400u64),
        ("history.older_week", 604_800u64),
        ("history.older_month", 2_592_000u64),
    ] {
        let purge = Button::with_label(&rust_i18n::t!(label_key));

        purge.set_halign(gtk::Align::Start);

        {
            let history = history.clone();
            let status = status.clone();

            purge.connect_clicked(move |_| match history.remove_older_than(max_age_secs) {
                Ok(removed) => {
                    status.set_text(&rust_i18n::t!("tools.purged", count = removed));
                }
                Err(error) => {
                    eprintln!("Failed to purge browsing history: {error}");
                    status.set_text(&rust_i18n::t!("tools.purge_failed"));
                }
            });
        }

        purge_row.append(&purge);
    }

    let note = Label::new(Some(&rust_i18n::t!("tools.note")));

    note.add_css_class("dim-label");

    note.set_halign(gtk::Align::Start);

    note.set_wrap(true);

    page.append(&purge_row);
    page.append(&status);
    page.append(&note);

    // The page has several sections, so it must scroll on small windows.
    let scroller = ScrolledWindow::new();

    scroller.set_child(Some(&page));
    scroller.set_hexpand(true);
    scroller.set_vexpand(true);

    scroller
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_html_neutralizes_markup() {
        assert_eq!(
            escape_html("<script>alert(1)</script> & <b>"),
            "&lt;script&gt;alert(1)&lt;/script&gt; &amp; &lt;b&gt;"
        );
    }

    #[test]
    fn source_document_wraps_escaped_source() {
        let document = source_document("<p>hi</p>");

        assert!(document.contains("&lt;p&gt;hi&lt;/p&gt;"));
        assert!(!document.contains("<p>hi</p>"));
    }
}
