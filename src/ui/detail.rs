use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use sourceview5::prelude::*;

use skrizhal_core::{slugify, unique_key, validate_entries, CvEntry, DateMode, Warning};

type ExtraRow = (gtk4::ListBoxRow, gtk4::Entry, gtk4::Entry);
/// One description bullet: its list row and the entry holding its text.
pub type DescriptionRow = (gtk4::ListBoxRow, gtk4::Entry);
/// Slot for the "a field changed" callback `app_window` installs to drive
/// autosave. Optional because the form is built before that wiring exists.
type DirtyHook = Rc<RefCell<Option<Rc<dyn Fn()>>>>;

#[derive(Clone)]
pub struct DetailWidgets {
    pub raw_toggle: gtk4::ToggleButton,
    pub warnings_label: gtk4::Label,
    pub key_row: adw::EntryRow,
    pub category_row: adw::EntryRow,
    pub category_warning: gtk4::Image,
    pub title_row: adw::EntryRow,
    pub org_row: adw::EntryRow,
    pub org_warning: gtk4::Image,
    pub location_row: adw::EntryRow,
    pub location_warning: gtk4::Image,
    pub date_mode_dropdown: adw::ComboRow,
    pub start_date_row: adw::EntryRow,
    pub date_warning: gtk4::Image,
    pub end_date_row: adw::EntryRow,
    pub tags_row: adw::EntryRow,
    pub tags_warning: gtk4::Image,
    pub tags_suggest_popover: gtk4::Popover,
    pub tags_suggest_box: gtk4::Box,
    pub description_list: gtk4::ListBox,
    pub description_rows: Rc<RefCell<Vec<DescriptionRow>>>,
    pub extra_list: gtk4::ListBox,
    pub extra_rows: Rc<RefCell<Vec<ExtraRow>>>,
    pub raw_view: sourceview5::View,
    pub save_button: gtk4::Button,
    /// Spells out what's wrong with the Key, so the error isn't only red.
    pub key_error_label: gtk4::Label,
    pub outer_stack: gtk4::Stack,
    pub empty_add_button: gtk4::Button,
    /// True while a brand-new (never-saved) entry's Key should keep following
    /// Title/Organization edits. Cleared the moment the user edits Key
    /// directly, or once the entry has gone through a normal (re)load.
    pub key_autogen_active: Rc<Cell<bool>>,
    /// Guards `key_row`'s own `changed` handler against the programmatic
    /// `set_text` calls `regenerate_key_if_autogen` makes, so auto-updates
    /// don't look like a manual edit and turn themselves off.
    pub suppress_key_change: Rc<Cell<bool>>,
    /// Fired whenever any field changes, so `app_window` can schedule an
    /// autosave. Held in a cell because Additional Fields rows are created
    /// dynamically — long after `build()` — and each needs to hook into the
    /// same callback the fixed rows use.
    pub on_dirty: DirtyHook,
}

impl DetailWidgets {
    fn notify_dirty(on_dirty: &DirtyHook) {
        let cb = on_dirty.borrow().clone();
        if let Some(cb) = cb {
            cb();
        }
    }
}

const FORM_HINT: &str = "Changes are saved as you type.";
const RAW_HINT: &str = "YAML changes apply when you press Apply or leave this view.";

fn entry_row(title: &str) -> adw::EntryRow {
    adw::EntryRow::builder().title(title).build()
}

/// A hidden-by-default warning suffix icon for an `AdwEntryRow`, shown with
/// a tooltip when `update_warnings` finds an issue for that specific field.
fn field_warning_icon() -> gtk4::Image {
    gtk4::Image::builder()
        .icon_name("dialog-warning-symbolic")
        .css_classes(["warning"])
        .valign(gtk4::Align::Center)
        .visible(false)
        .build()
}

/// Best-effort placeholder text for an `AdwEntryRow` — the widget has no
/// `placeholder-text` property of its own, but (like plain `GtkEntry`) it
/// delegates `GtkEditable` to an internal `GtkText`, which does.
fn set_placeholder(row: &adw::EntryRow, text: &str) {
    if let Some(text_widget) = row.delegate().and_then(|d| d.downcast::<gtk4::Text>().ok()) {
        text_widget.set_placeholder_text(Some(text));
    }
}

/// Selects the field's full contents on focus (e.g. via Tab), so typing
/// immediately replaces the value instead of requiring a manual select-all.
fn select_all_on_focus(row: &adw::EntryRow) {
    if let Some(text_widget) = row.delegate().and_then(|d| d.downcast::<gtk4::Text>().ok()) {
        let focus_controller = gtk4::EventControllerFocus::new();
        let text_widget = text_widget.clone();
        focus_controller.connect_enter(move |_| {
            text_widget.select_region(0, -1);
        });
        row.add_controller(focus_controller);
    }
}

/// GtkSourceView ships "Adwaita"/"Adwaita-dark" schemes specifically so
/// embedders can follow the system color scheme without hand-picking colors.
fn apply_source_style_scheme(buffer: &sourceview5::Buffer) {
    let scheme_id = if adw::StyleManager::default().is_dark() {
        "Adwaita-dark"
    } else {
        "Adwaita"
    };
    let manager = sourceview5::StyleSchemeManager::default();
    if let Some(scheme) = manager.scheme(scheme_id) {
        buffer.set_style_scheme(Some(&scheme));
    }
}

fn date_mode_index(mode: DateMode) -> u32 {
    match mode {
        DateMode::Single => 0,
        DateMode::Range => 1,
        DateMode::Ongoing => 2,
    }
}

fn date_mode_from_index(idx: u32) -> DateMode {
    match idx {
        1 => DateMode::Range,
        2 => DateMode::Ongoing,
        _ => DateMode::Single,
    }
}

fn add_extra_row(
    extra_list: &gtk4::ListBox,
    rows: &Rc<RefCell<Vec<ExtraRow>>>,
    on_dirty: &DirtyHook,
    key: &str,
    value: &str,
) {
    let hbox = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    hbox.set_margin_top(4);
    hbox.set_margin_bottom(4);
    hbox.set_margin_start(6);
    hbox.set_margin_end(6);
    let key_entry = gtk4::Entry::builder()
        .placeholder_text("field")
        .text(key)
        .hexpand(false)
        .width_chars(14)
        .build();
    let value_entry = gtk4::Entry::builder()
        .placeholder_text("value")
        .text(value)
        .hexpand(true)
        .build();
    let remove_btn = gtk4::Button::from_icon_name("list-remove-symbolic");
    remove_btn.add_css_class("flat");
    remove_btn.set_tooltip_text(Some("Remove Field"));
    super::a11y::set_label(&key_entry, "Field name");
    super::a11y::set_label(
        &value_entry,
        &if key.is_empty() {
            "Field value".to_string()
        } else {
            format!("{key} value")
        },
    );
    hbox.append(&key_entry);
    hbox.append(&value_entry);
    hbox.append(&remove_btn);

    extra_list.append(&hbox);
    let row = extra_list
        .last_child()
        .and_downcast::<gtk4::ListBoxRow>()
        .expect("ListBox wraps appended child in a ListBoxRow");
    rows.borrow_mut()
        .push((row.clone(), key_entry.clone(), value_entry.clone()));

    for entry in [&key_entry, &value_entry] {
        let on_dirty = on_dirty.clone();
        entry.connect_changed(move |_| DetailWidgets::notify_dirty(&on_dirty));
    }

    let rows_for_remove = rows.clone();
    let extra_list_for_remove = extra_list.clone();
    let on_dirty_for_remove = on_dirty.clone();
    remove_btn.connect_clicked(move |_| {
        let row_to_remove = {
            let rows = rows_for_remove.borrow();
            rows.iter()
                .find(|(r, k, _)| k == &key_entry && r.parent().is_some())
                .map(|(r, _, _)| r.clone())
        };
        if let Some(row) = row_to_remove {
            // Focus would otherwise fall back to the top of the window.
            let neighbour = row
                .next_sibling()
                .or_else(|| row.prev_sibling())
                .and_then(|w| w.downcast::<gtk4::ListBoxRow>().ok());
            extra_list_for_remove.remove(&row);
            rows_for_remove.borrow_mut().retain(|(r, _, _)| r != &row);
            if let Some(n) = neighbour {
                n.child_focus(gtk4::DirectionType::TabForward);
            }
            DetailWidgets::notify_dirty(&on_dirty_for_remove);
        }
    });
}

/// Adds an empty Additional Fields row for each field the category registry
/// recommends but the entry doesn't have yet — so choosing "Education"
/// immediately offers a `degree` row instead of leaving the user to know
/// that's the expected field name.
///
/// The registry has driven validation warnings since it was written; this
/// just puts the same knowledge in front of the user *before* they get
/// warned about it. Rows stay empty until filled and are dropped on save.
pub fn suggest_category_fields(widgets: &DetailWidgets, category: &str) {
    let existing: Vec<String> = widgets
        .extra_rows
        .borrow()
        .iter()
        .map(|(_, k, _)| k.text().to_string().trim().to_string())
        .collect();
    for field in skrizhal_core::category_specific_fields(category) {
        if skrizhal_core::COMMON_FIELDS.contains(field) || existing.iter().any(|e| e == field) {
            continue;
        }
        add_extra_row(
            &widgets.extra_list,
            &widgets.extra_rows,
            &widgets.on_dirty,
            field,
            "",
        );
    }
}

/// Where a bullet at `index` lands when moved by `delta`, or `None` if that
/// would run off either end of a list of `len` bullets.
pub fn move_target(index: usize, delta: i32, len: usize) -> Option<usize> {
    let target = index as i64 + delta as i64;
    (0..len as i64).contains(&target).then_some(target as usize)
}

/// Appends one bullet row. Bullets are the highest-churn, highest-value
/// content on a CV, so each gets its own row with reorder and remove
/// controls plus a live character count — a single wrapped text blob made
/// all three of those impossible.
pub fn add_description_row(
    list: &gtk4::ListBox,
    rows: &Rc<RefCell<Vec<DescriptionRow>>>,
    on_dirty: &DirtyHook,
    text: &str,
) -> gtk4::Entry {
    insert_description_row(list, rows, on_dirty, text, None)
}

/// Inserts one bullet row at `position` (or at the end). Enter in a bullet
/// starts the next one right below it, and Alt+Up/Down moves it, so a list of
/// bullets can be written and ordered without reaching for the mouse.
fn insert_description_row(
    list: &gtk4::ListBox,
    rows: &Rc<RefCell<Vec<DescriptionRow>>>,
    on_dirty: &DirtyHook,
    text: &str,
    position: Option<usize>,
) -> gtk4::Entry {
    let hbox = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    hbox.set_margin_top(4);
    hbox.set_margin_bottom(4);
    hbox.set_margin_start(6);
    hbox.set_margin_end(6);

    let entry = gtk4::Entry::builder()
        .placeholder_text("Accomplishment or responsibility")
        .text(text)
        .hexpand(true)
        .build();
    super::a11y::set_label(&entry, "Description bullet");
    let count_label = gtk4::Label::builder()
        .css_classes(["dim-label", "caption", "numeric"])
        .width_chars(4)
        .xalign(1.0)
        .tooltip_text("Characters")
        .build();
    let up_btn = gtk4::Button::from_icon_name("go-up-symbolic");
    let down_btn = gtk4::Button::from_icon_name("go-down-symbolic");
    let remove_btn = gtk4::Button::from_icon_name("list-remove-symbolic");
    for (btn, tip) in [
        (&up_btn, "Move Up (Alt+Up)"),
        (&down_btn, "Move Down (Alt+Down)"),
        (&remove_btn, "Remove Bullet"),
    ] {
        btn.add_css_class("flat");
        btn.set_tooltip_text(Some(tip));
        btn.set_valign(gtk4::Align::Center);
    }

    hbox.append(&entry);
    hbox.append(&count_label);
    hbox.append(&up_btn);
    hbox.append(&down_btn);
    hbox.append(&remove_btn);

    let len = rows.borrow().len();
    let position = position.unwrap_or(len).min(len);
    list.insert(&hbox, position as i32);
    let row = hbox
        .parent()
        .and_downcast::<gtk4::ListBoxRow>()
        .expect("ListBox wraps inserted child in a ListBoxRow");
    // Rows only hold fields; focus belongs on the field, not the row.
    row.set_activatable(false);
    row.set_focusable(false);
    super::a11y::set_label(&row, "Bullet");
    rows.borrow_mut()
        .insert(position, (row.clone(), entry.clone()));

    let update_count = {
        let count_label = count_label.clone();
        move |e: &gtk4::Entry| {
            let n = e.text().chars().count();
            count_label.set_label(&if n == 0 { String::new() } else { n.to_string() });
        }
    };
    update_count(&entry);
    {
        let on_dirty = on_dirty.clone();
        entry.connect_changed(move |e| {
            update_count(e);
            DetailWidgets::notify_dirty(&on_dirty);
        });
    }

    // Reordering swaps the text rather than the widgets: the rows are already
    // in the list in order, and moving GTK children around mid-signal is a
    // reliable way to invalidate the very iteration that triggered it.
    let move_by: Rc<dyn Fn(i32)> = {
        let rows = rows.clone();
        let entry = entry.downgrade();
        let on_dirty = on_dirty.clone();
        Rc::new(move |delta: i32| {
            let Some(entry) = entry.upgrade() else {
                return;
            };
            let rows_ref = rows.borrow();
            let Some(index) = rows_ref.iter().position(|(_, e)| e == &entry) else {
                return;
            };
            let Some(target) = move_target(index, delta, rows_ref.len()) else {
                return;
            };
            let other = rows_ref[target].1.clone();
            let this_text = entry.text().to_string();
            let other_text = other.text().to_string();
            drop(rows_ref);
            entry.set_text(&other_text);
            other.set_text(&this_text);
            other.grab_focus();
            DetailWidgets::notify_dirty(&on_dirty);
        })
    };
    for (btn, delta) in [(&up_btn, -1i32), (&down_btn, 1i32)] {
        let move_by = move_by.clone();
        btn.connect_clicked(move |_| move_by(delta));
    }
    {
        let move_by = move_by.clone();
        let keys = gtk4::EventControllerKey::new();
        keys.connect_key_pressed(move |_, key, _, mods| {
            if !mods.contains(gtk4::gdk::ModifierType::ALT_MASK) {
                return glib::Propagation::Proceed;
            }
            match key {
                gtk4::gdk::Key::Up => move_by(-1),
                gtk4::gdk::Key::Down => move_by(1),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        entry.add_controller(keys);
    }
    {
        let rows = rows.clone();
        let list = list.clone();
        let on_dirty = on_dirty.clone();
        entry.connect_activate(move |e| {
            let index = rows.borrow().iter().position(|(_, x)| x == e);
            let Some(index) = index else {
                return;
            };
            let next = insert_description_row(&list, &rows, &on_dirty, "", Some(index + 1));
            next.grab_focus();
        });
    }
    {
        let rows = rows.clone();
        let list = list.clone();
        let entry = entry.clone();
        let on_dirty = on_dirty.clone();
        remove_btn.connect_clicked(move |_| {
            let (target, neighbour) = {
                let rows = rows.borrow();
                let Some(index) = rows.iter().position(|(_, e)| e == &entry) else {
                    return;
                };
                let neighbour = rows
                    .get(index + 1)
                    .or_else(|| index.checked_sub(1).and_then(|i| rows.get(i)))
                    .map(|(_, e)| e.clone());
                (rows[index].0.clone(), neighbour)
            };
            list.remove(&target);
            rows.borrow_mut().retain(|(r, _)| r != &target);
            // Focus would otherwise fall back to the top of the window.
            if let Some(n) = neighbour {
                n.grab_focus();
            }
            DetailWidgets::notify_dirty(&on_dirty);
        });
    }
    entry
}

pub fn clear_description_rows(widgets: &DetailWidgets) {
    while let Some(child) = widgets.description_list.first_child() {
        widgets.description_list.remove(&child);
    }
    widgets.description_rows.borrow_mut().clear();
}

pub fn clear_extra_rows(widgets: &DetailWidgets) {
    while let Some(child) = widgets.extra_list.first_child() {
        widgets.extra_list.remove(&child);
    }
    widgets.extra_rows.borrow_mut().clear();
}

pub fn build() -> DetailWidgets {
    let outer_stack = gtk4::Stack::new();

    let empty_placeholder = adw::StatusPage::builder()
        .icon_name("document-edit-symbolic")
        .title("No Entry Selected")
        .description("Select an entry from the list, or add a new one.")
        .build();
    let empty_add_button = gtk4::Button::builder()
        .label("Add Entry")
        .halign(gtk4::Align::Center)
        .css_classes(["suggested-action", "pill"])
        .build();
    empty_placeholder.set_child(Some(&empty_add_button));
    outer_stack.add_named(&empty_placeholder, Some("empty"));

    let root = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    root.set_margin_top(12);
    root.set_margin_bottom(12);
    root.set_margin_start(12);
    root.set_margin_end(12);

    let top_bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let messages = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
    messages.set_hexpand(true);
    messages.set_valign(gtk4::Align::Center);
    let key_error_label = gtk4::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .css_classes(["error"])
        .visible(false)
        .build();
    let warnings_label = gtk4::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .css_classes(["dim-label"])
        .build();
    messages.append(&key_error_label);
    messages.append(&warnings_label);
    let raw_toggle = gtk4::ToggleButton::builder()
        .label("Raw YAML")
        .tooltip_text("Edit this entry as YAML text")
        .valign(gtk4::Align::Center)
        .build();
    top_bar.append(&messages);
    top_bar.append(&raw_toggle);
    root.append(&top_bar);

    let stack = gtk4::Stack::new();

    // ── Structured form ──────────────────────────────────────────────
    let form_scroll = gtk4::ScrolledWindow::builder()
        .vexpand(true)
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .build();
    form_scroll.add_css_class("fond-ground");
    let form_box = gtk4::Box::new(gtk4::Orientation::Vertical, 12);

    let common_group = adw::PreferencesGroup::builder().title("Entry").build();
    let key_row = entry_row("Key");
    let category_row = entry_row("Category");
    set_placeholder(&category_row, "Education, Employment, Award…");

    let category_suggest = gtk4::MenuButton::builder()
        .icon_name("pan-down-symbolic")
        .valign(gtk4::Align::Center)
        .css_classes(["flat"])
        .tooltip_text("Choose a Category")
        .build();
    super::a11y::set_label(&category_suggest, "Choose a category");
    let category_popover = gtk4::Popover::new();
    let category_popover_box = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    for spec in skrizhal_core::CATEGORY_REGISTRY {
        let btn = gtk4::Button::builder()
            .label(spec.name)
            .css_classes(["flat"])
            .build();
        let category_row_clone = category_row.clone();
        let popover_clone = category_popover.clone();
        btn.connect_clicked(move |_| {
            category_row_clone.set_text(spec.name);
            popover_clone.popdown();
        });
        category_popover_box.append(&btn);
    }
    category_popover.set_child(Some(&category_popover_box));
    category_suggest.set_popover(Some(&category_popover));
    category_row.add_suffix(&category_suggest);
    let category_warning = field_warning_icon();
    category_row.add_suffix(&category_warning);

    let title_row = entry_row("Title");
    let org_row = entry_row("Organization");
    let org_warning = field_warning_icon();
    org_row.add_suffix(&org_warning);
    let location_row = entry_row("Location");
    let location_warning = field_warning_icon();
    location_row.add_suffix(&location_warning);
    let tags_row = entry_row("Tags (comma-separated)");
    let tags_suggest = gtk4::MenuButton::builder()
        .icon_name("pan-down-symbolic")
        .valign(gtk4::Align::Center)
        .css_classes(["flat"])
        .tooltip_text("Recently used tags")
        .build();
    let tags_suggest_popover = gtk4::Popover::new();
    let tags_suggest_box = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    tags_suggest_popover.set_child(Some(&tags_suggest_box));
    tags_suggest.set_popover(Some(&tags_suggest_popover));
    tags_row.add_suffix(&tags_suggest);
    let tags_warning = field_warning_icon();
    tags_row.add_suffix(&tags_warning);

    for row in [
        &key_row,
        &category_row,
        &title_row,
        &org_row,
        &location_row,
        &tags_row,
    ] {
        select_all_on_focus(row);
    }

    // Category leads: it's the first decision about a new entry, and it
    // decides which extra fields get offered. The Key is a machine
    // identifier that fills itself in, so it lives in its own group below.
    common_group.add(&category_row);
    common_group.add(&title_row);
    common_group.add(&org_row);
    common_group.add(&location_row);

    // ── Date: mode combo row + start/end rows, folded into the same group ──
    // A combo row rather than a drop-down tucked into an action row: the
    // whole row is the target, and it announces itself as "Date Type".
    let date_mode_dropdown = adw::ComboRow::builder()
        .title("Date Type")
        .model(&gtk4::StringList::new(&[
            "Single Date",
            "Date Range",
            "Ongoing",
        ]))
        .build();
    let start_date_row = entry_row("Date");
    set_placeholder(&start_date_row, "2024 or 2024-09");
    let date_warning = field_warning_icon();
    start_date_row.add_suffix(&date_warning);
    let end_date_row = entry_row("End Date");
    set_placeholder(&end_date_row, "2025 or 2025-06");
    end_date_row.set_visible(false);
    select_all_on_focus(&start_date_row);
    select_all_on_focus(&end_date_row);
    common_group.add(&date_mode_dropdown);
    common_group.add(&start_date_row);
    common_group.add(&end_date_row);

    {
        let start_date_row = start_date_row.clone();
        let end_date_row = end_date_row.clone();
        date_mode_dropdown.connect_selected_notify(move |dd| {
            let mode = date_mode_from_index(dd.selected());
            end_date_row.set_visible(mode == DateMode::Range);
            start_date_row.set_title(if mode == DateMode::Single {
                "Date"
            } else {
                "Start Date"
            });
        });
    }

    common_group.add(&tags_row);
    form_box.append(&common_group);
    set_placeholder(&tags_row, "ministry, academic, current");

    let desc_label_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let desc_label = gtk4::Label::builder()
        .label("Description")
        .xalign(0.0)
        .hexpand(true)
        .css_classes(["heading"])
        .build();
    let add_bullet_button = gtk4::Button::from_icon_name("list-add-symbolic");
    add_bullet_button.set_tooltip_text(Some("Add Bullet"));
    add_bullet_button.add_css_class("flat");
    desc_label_row.append(&desc_label);
    desc_label_row.append(&add_bullet_button);
    form_box.append(&desc_label_row);
    let description_list = gtk4::ListBox::new();
    description_list.set_selection_mode(gtk4::SelectionMode::None);
    description_list.add_css_class("boxed-list");
    super::a11y::set_label(&description_list, "Description bullets");
    form_box.append(&description_list);
    let description_rows: Rc<RefCell<Vec<DescriptionRow>>> = Rc::new(RefCell::new(Vec::new()));

    let extra_label_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let extra_label = gtk4::Label::builder()
        .label("Additional Fields")
        .xalign(0.0)
        .hexpand(true)
        .css_classes(["heading"])
        .build();
    let add_field_button = gtk4::Button::from_icon_name("list-add-symbolic");
    add_field_button.set_tooltip_text(Some("Add Field"));
    add_field_button.add_css_class("flat");
    extra_label_row.append(&extra_label);
    extra_label_row.append(&add_field_button);
    form_box.append(&extra_label_row);

    let extra_list = gtk4::ListBox::new();
    extra_list.set_selection_mode(gtk4::SelectionMode::None);
    extra_list.add_css_class("boxed-list");
    super::a11y::set_label(&extra_list, "Additional fields");
    form_box.append(&extra_list);

    let key_group = adw::PreferencesGroup::builder()
        .title("Citation Key")
        .description(
            "Zerkalo finds this entry by its key. A new entry's key fills itself in \
             from Organization and Title until you type your own.",
        )
        .build();
    key_group.add(&key_row);
    form_box.append(&key_group);

    // Keeps lines to a readable length on a wide window instead of
    // stretching every field across the whole screen.
    let clamp = adw::Clamp::builder()
        .maximum_size(760)
        .tightening_threshold(560)
        .child(&form_box)
        .build();
    form_scroll.set_child(Some(&clamp));
    stack.add_named(&form_scroll, Some("form"));

    // ── Raw YAML view, syntax-highlighted via GtkSourceView ────────────
    let raw_buffer = sourceview5::Buffer::new(None);
    if let Some(lang) = sourceview5::LanguageManager::default().language("yaml") {
        raw_buffer.set_language(Some(&lang));
    }
    apply_source_style_scheme(&raw_buffer);
    {
        let raw_buffer = raw_buffer.clone();
        adw::StyleManager::default().connect_dark_notify(move |_| {
            apply_source_style_scheme(&raw_buffer);
        });
    }
    let raw_view = sourceview5::View::builder()
        .buffer(&raw_buffer)
        .monospace(true)
        .wrap_mode(gtk4::WrapMode::WordChar)
        .show_line_numbers(true)
        .top_margin(6)
        .bottom_margin(6)
        .left_margin(6)
        .right_margin(6)
        .build();
    super::a11y::set_label(&raw_view, "Raw YAML for this entry");
    let raw_scroll = gtk4::ScrolledWindow::builder()
        .vexpand(true)
        .child(&raw_view)
        .build();
    raw_scroll.add_css_class("fond-view");
    stack.add_named(&raw_scroll, Some("raw"));

    stack.set_visible_child_name("form");
    root.append(&stack);

    // The form saves itself as you type, so a Save button there only raised
    // the question of whether it had. The button now appears only where it
    // does something: applying the raw YAML.
    let bottom_bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 12);
    let save_hint = gtk4::Label::builder()
        .label(FORM_HINT)
        .xalign(0.0)
        .hexpand(true)
        .wrap(true)
        .css_classes(["dim-label", "caption"])
        .build();
    let save_button = gtk4::Button::builder()
        .label("Apply")
        .tooltip_text("Apply the YAML (Ctrl+S)")
        .css_classes(["suggested-action"])
        .halign(gtk4::Align::End)
        .visible(false)
        .build();
    bottom_bar.append(&save_hint);
    bottom_bar.append(&save_button);
    root.append(&bottom_bar);

    outer_stack.add_named(&root, Some("entry"));
    outer_stack.set_visible_child_name("empty");

    {
        let stack = stack.clone();
        let save_button = save_button.clone();
        let save_hint = save_hint.clone();
        raw_toggle.connect_toggled(move |btn| {
            let raw = btn.is_active();
            stack.set_visible_child_name(if raw { "raw" } else { "form" });
            save_button.set_visible(raw);
            save_hint.set_label(if raw { RAW_HINT } else { FORM_HINT });
        });
    }

    let extra_rows: Rc<RefCell<Vec<ExtraRow>>> = Rc::new(RefCell::new(Vec::new()));
    let on_dirty: DirtyHook = Rc::new(RefCell::new(None));
    {
        let extra_list_clone = extra_list.clone();
        let rows_clone = extra_rows.clone();
        let on_dirty = on_dirty.clone();
        add_field_button.connect_clicked(move |_| {
            add_extra_row(&extra_list_clone, &rows_clone, &on_dirty, "", "");
        });
    }

    // Every field that contributes to `read_form` reports edits, so autosave
    // sees them. The raw-YAML view is deliberately excluded — it only ever
    // commits via an explicit Save.
    for row in [
        &key_row,
        &category_row,
        &title_row,
        &org_row,
        &location_row,
        &start_date_row,
        &end_date_row,
        &tags_row,
    ] {
        let on_dirty = on_dirty.clone();
        row.connect_changed(move |_| DetailWidgets::notify_dirty(&on_dirty));
    }
    {
        let on_dirty = on_dirty.clone();
        date_mode_dropdown.connect_selected_notify(move |_| DetailWidgets::notify_dirty(&on_dirty));
    }
    {
        let description_list = description_list.clone();
        let description_rows = description_rows.clone();
        let on_dirty = on_dirty.clone();
        add_bullet_button.connect_clicked(move |_| {
            let entry = add_description_row(&description_list, &description_rows, &on_dirty, "");
            entry.grab_focus();
        });
    }

    DetailWidgets {
        raw_toggle,
        warnings_label,
        key_row,
        category_row,
        category_warning,
        title_row,
        org_row,
        org_warning,
        location_row,
        location_warning,
        date_mode_dropdown,
        start_date_row,
        date_warning,
        end_date_row,
        tags_row,
        tags_warning,
        tags_suggest_popover,
        tags_suggest_box,
        description_list,
        description_rows,
        extra_list,
        extra_rows,
        raw_view,
        save_button,
        key_error_label,
        outer_stack,
        empty_add_button,
        key_autogen_active: Rc::new(Cell::new(false)),
        suppress_key_change: Rc::new(Cell::new(false)),
        on_dirty,
    }
}

pub fn show_empty(widgets: &DetailWidgets) {
    widgets.outer_stack.set_visible_child_name("empty");
}

fn text_of(view: &impl IsA<gtk4::TextView>) -> String {
    let buf = view.as_ref().buffer();
    buf.text(&buf.start_iter(), &buf.end_iter(), false)
        .to_string()
}

fn set_text_of(view: &impl IsA<gtk4::TextView>, text: &str) {
    view.as_ref().buffer().set_text(text);
}

/// Loads `entry` into the form. `is_new` marks a just-created, never-saved
/// entry — only then does the Key field start auto-following Title/Organization
/// edits (see `regenerate_key_if_autogen`); loading any existing entry always
/// leaves its key alone.
pub fn load_entry(widgets: &DetailWidgets, entry: &CvEntry, is_new: bool) {
    widgets.outer_stack.set_visible_child_name("entry");
    widgets.suppress_key_change.set(true);
    widgets.key_row.set_text(&entry.key);
    widgets.suppress_key_change.set(false);
    widgets.key_row.remove_css_class("error");
    widgets.key_autogen_active.set(is_new);

    widgets.category_row.set_text(&entry.category);
    widgets.title_row.set_text(&entry.title);
    widgets
        .org_row
        .set_text(entry.organization.as_deref().unwrap_or(""));
    widgets
        .location_row
        .set_text(entry.location.as_deref().unwrap_or(""));

    let (mode, start, end) = skrizhal_core::split_date_string(entry.date.as_deref().unwrap_or(""));
    widgets
        .date_mode_dropdown
        .set_selected(date_mode_index(mode));
    widgets
        .start_date_row
        .set_title(if mode == DateMode::Single {
            "Date"
        } else {
            "Start Date"
        });
    widgets.start_date_row.set_text(&start);
    widgets.end_date_row.set_text(&end);
    widgets.end_date_row.set_visible(mode == DateMode::Range);

    widgets.tags_row.set_text(&entry.tags.join(", "));
    clear_description_rows(widgets);
    for bullet in &entry.description {
        add_description_row(
            &widgets.description_list,
            &widgets.description_rows,
            &widgets.on_dirty,
            bullet,
        );
    }

    clear_extra_rows(widgets);
    for (k, v) in &entry.extra {
        let value_str = match v {
            serde_yaml_ng::Value::String(s) => s.clone(),
            other => serde_yaml_ng::to_string(other)
                .unwrap_or_default()
                .trim()
                .to_string(),
        };
        add_extra_row(
            &widgets.extra_list,
            &widgets.extra_rows,
            &widgets.on_dirty,
            k,
            &value_str,
        );
    }

    suggest_category_fields(widgets, &entry.category);

    set_raw_from_entry(widgets, entry);

    update_warnings(widgets, entry);
}

/// Shows (or, with an empty message, hides) one field's warning: the icon
/// with its tooltip for the eye, and the same sentence as the row's
/// description, since a keyboard can't reach an icon's tooltip.
fn set_field_warning(row: &adw::EntryRow, icon: &gtk4::Image, message: &str) {
    icon.set_tooltip_text((!message.is_empty()).then_some(message));
    icon.set_visible(!message.is_empty());
    super::a11y::set_description(row, message);
}

pub fn update_warnings(widgets: &DetailWidgets, entry: &CvEntry) {
    let fields = [
        (&widgets.category_row, &widgets.category_warning),
        (&widgets.org_row, &widgets.org_warning),
        (&widgets.location_row, &widgets.location_warning),
        (&widgets.start_date_row, &widgets.date_warning),
        (&widgets.tags_row, &widgets.tags_warning),
    ];
    for (row, icon) in fields {
        set_field_warning(row, icon, "");
    }

    let warnings = validate_entries(std::slice::from_ref(entry));
    if warnings.is_empty() {
        widgets.warnings_label.set_label("");
        widgets.warnings_label.set_visible(false);
        return;
    }
    let text: Vec<String> = warnings
        .iter()
        .map(|w| match w {
            Warning::UnknownCategory { category, .. } => {
                let msg = format!("Unrecognized category \"{category}\"");
                set_field_warning(&widgets.category_row, &widgets.category_warning, &msg);
                msg
            }
            Warning::MissingRecommendedField { field, .. } => {
                let msg = format!("Missing recommended field \"{field}\"");
                let target = match *field {
                    "organization" => Some((&widgets.org_row, &widgets.org_warning)),
                    "location" => Some((&widgets.location_row, &widgets.location_warning)),
                    "date" => Some((&widgets.start_date_row, &widgets.date_warning)),
                    "tags" => Some((&widgets.tags_row, &widgets.tags_warning)),
                    _ => None,
                };
                if let Some((row, icon)) = target {
                    set_field_warning(row, icon, &msg);
                }
                msg
            }
            Warning::DuplicateKey { key } => format!("Duplicate key \"{key}\""),
        })
        .collect();
    widgets.warnings_label.set_label(&text.join("  ·  "));
    widgets.warnings_label.set_visible(true);
}

/// The raw YAML buffer, if the raw view is showing and has keyboard focus.
pub fn focused_raw_buffer(widgets: &DetailWidgets) -> Option<gtk4::TextBuffer> {
    if !is_raw_active(widgets) || !widgets.raw_view.has_focus() {
        return None;
    }
    Some(widgets.raw_view.buffer())
}

/// Puts `entry`'s YAML in the raw pane — used when switching to it, so the
/// text shown is what's stored, edits made in the form included.
pub fn set_raw_from_entry(widgets: &DetailWidgets, entry: &CvEntry) {
    let raw = skrizhal_core::to_yaml_string(std::slice::from_ref(entry), &Default::default(), &[])
        .unwrap_or_default();
    set_text_of(&widgets.raw_view, &raw);
}

/// Reads the structured form into a `CvEntry`. Never fails — blank fields
/// just become empty/`None`.
pub fn read_form(widgets: &DetailWidgets) -> CvEntry {
    let tags: Vec<String> = widgets
        .tags_row
        .text()
        .split(',')
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .collect();
    let description: Vec<String> = widgets
        .description_rows
        .borrow()
        .iter()
        .map(|(_, e)| e.text().trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();

    let mut extra = std::collections::BTreeMap::new();
    for (_, key_entry, value_entry) in widgets.extra_rows.borrow().iter() {
        let key = key_entry.text().to_string();
        let value = value_entry.text().to_string();
        // An empty value means the row is an unfilled prompt — either one the
        // user added and hasn't typed into, or one `suggest_category_fields`
        // conjured from the category registry. Writing those out would put an
        // empty `degree:` on every Education entry.
        if key.trim().is_empty() || value.trim().is_empty() {
            continue;
        }
        extra.insert(key.trim().to_string(), serde_yaml_ng::Value::String(value));
    }

    let opt = |s: String| if s.trim().is_empty() { None } else { Some(s) };

    let mode = date_mode_from_index(widgets.date_mode_dropdown.selected());
    let date = opt(skrizhal_core::join_date_string(
        mode,
        &widgets.start_date_row.text(),
        &widgets.end_date_row.text(),
    ));

    CvEntry {
        key: widgets.key_row.text().trim().to_string(),
        category: widgets.category_row.text().trim().to_string(),
        title: widgets.title_row.text().trim().to_string(),
        organization: opt(widgets.org_row.text().to_string()),
        location: opt(widgets.location_row.text().to_string()),
        date,
        // Not exposed in the form yet — preserved from the loaded entry by
        // the caller rather than being silently dropped on every save.
        order: None,
        tags,
        description,
        extra,
    }
}

/// Parses the raw-YAML pane's text, expecting exactly one entry.
pub fn read_raw(widgets: &DetailWidgets) -> Result<CvEntry, String> {
    let text = text_of(&widgets.raw_view);
    let outcome = skrizhal_core::parse_str(&text).map_err(|e| e.to_string())?;
    if let Some((key, err)) = outcome.failed.first() {
        return Err(format!("{key}: {err}"));
    }
    let mut entries = outcome.entries;
    match entries.len() {
        1 => Ok(entries.remove(0)),
        0 => Err("No entry found — expected one top-level key.".to_string()),
        n => Err(format!("Expected exactly one entry, found {n}.")),
    }
}

pub fn is_raw_active(widgets: &DetailWidgets) -> bool {
    widgets.raw_toggle.is_active()
}

/// If Key is still in auto-follow mode, regenerates it from Organization +
/// Title (`slugify("{org} {title}")`), keeping it unique against every other
/// entry (excluding whichever entry is currently loaded, so re-deriving the
/// same key as it already has doesn't look like a collision).
pub fn regenerate_key_if_autogen(
    widgets: &DetailWidgets,
    existing: &[CvEntry],
    original_key: Option<&str>,
) {
    if !widgets.key_autogen_active.get() {
        return;
    }
    let org = widgets.org_row.text();
    let title = widgets.title_row.text();
    let base = if org.trim().is_empty() {
        slugify(&title)
    } else {
        slugify(&format!("{org} {title}"))
    };
    let base = if base.is_empty() {
        "entry".to_string()
    } else {
        base
    };
    let others: Vec<CvEntry> = existing
        .iter()
        .filter(|e| Some(e.key.as_str()) != original_key)
        .cloned()
        .collect();
    let candidate = unique_key(&base, &others);

    widgets.suppress_key_change.set(true);
    widgets.key_row.set_text(&candidate);
    widgets.suppress_key_change.set(false);
    update_key_error_state(widgets, existing, original_key);
}

/// Called on every `key_row` text change. A real (non-programmatic) edit
/// means the user has taken manual control — auto-generation stops.
pub fn mark_key_dirty_if_user_edit(widgets: &DetailWidgets) {
    if widgets.suppress_key_change.get() {
        return;
    }
    widgets.key_autogen_active.set(false);
}

/// What's wrong with `key`, if anything, in words.
pub fn key_problem(
    key: &str,
    existing: &[CvEntry],
    original_key: Option<&str>,
) -> Option<&'static str> {
    let key = key.trim();
    if key.is_empty() {
        return Some("The key can't be empty.");
    }
    existing
        .iter()
        .any(|e| e.key == key && Some(e.key.as_str()) != original_key)
        .then_some("Another entry already uses this key.")
}

/// Live feedback for an empty/duplicate key — doesn't block typing, but makes
/// it obvious before Save (which hard-rejects it) ever runs. Said in words at
/// the top of the pane and marked invalid for screen readers, not only red.
pub fn update_key_error_state(
    widgets: &DetailWidgets,
    existing: &[CvEntry],
    original_key: Option<&str>,
) {
    let problem = key_problem(&widgets.key_row.text(), existing, original_key);
    match problem {
        None => widgets.key_row.remove_css_class("error"),
        Some(_) => widgets.key_row.add_css_class("error"),
    }
    widgets.key_error_label.set_label(problem.unwrap_or(""));
    widgets.key_error_label.set_visible(problem.is_some());
    super::a11y::set_invalid(&widgets.key_row, problem.is_some());
    super::a11y::set_description(&widgets.key_row, problem.unwrap_or(""));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(key: &str) -> CvEntry {
        CvEntry {
            key: key.to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn move_target_stays_inside_the_list() {
        assert_eq!(move_target(0, -1, 3), None);
        assert_eq!(move_target(2, 1, 3), None);
        assert_eq!(move_target(1, -1, 3), Some(0));
        assert_eq!(move_target(1, 1, 3), Some(2));
        assert_eq!(move_target(0, 1, 0), None);
    }

    #[test]
    fn blank_key_is_a_problem() {
        assert_eq!(
            key_problem("  ", &[], None),
            Some("The key can't be empty.")
        );
    }

    #[test]
    fn key_taken_by_another_entry_is_a_problem() {
        let existing = [entry("a"), entry("b")];
        assert!(key_problem("b", &existing, Some("a")).is_some());
    }

    #[test]
    fn an_entry_keeping_its_own_key_is_fine() {
        let existing = [entry("a"), entry("b")];
        assert_eq!(key_problem("a", &existing, Some("a")), None);
        assert_eq!(key_problem("c", &existing, Some("a")), None);
    }
}
