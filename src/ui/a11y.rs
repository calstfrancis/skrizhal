//! Small helpers for keyboard and screen-reader access, shared by every
//! window in the app.

use gtk4::prelude::*;

/// Gives a widget the name a screen reader announces. Icon-only buttons,
/// search fields and drop-downs have no visible text that says what they are
/// for, so without this they read as "button" or as their current value.
pub fn set_label(widget: &impl IsA<gtk4::Accessible>, label: &str) {
    widget.update_property(&[gtk4::accessible::Property::Label(label)]);
}

/// Sets the extra sentence a screen reader reads after a widget's name —
/// used for field warnings, which are otherwise only an icon with a tooltip
/// that a keyboard can't reach.
pub fn set_description(widget: &impl IsA<gtk4::Accessible>, description: &str) {
    if description.is_empty() {
        widget.reset_property(gtk4::AccessibleProperty::Description);
    } else {
        widget.update_property(&[gtk4::accessible::Property::Description(description)]);
    }
}

/// Marks a field as invalid (or valid again) for assistive technology, so an
/// error isn't carried by colour alone.
pub fn set_invalid(widget: &impl IsA<gtk4::Accessible>, invalid: bool) {
    if invalid {
        widget.update_state(&[gtk4::accessible::State::Invalid(
            gtk4::AccessibleInvalidState::True,
        )]);
    } else {
        widget.reset_state(gtk4::AccessibleState::Invalid);
    }
}

/// Lets Escape close a secondary window, as every GNOME dialog does.
/// `AdwWindow` doesn't do this on its own; `AdwPreferencesWindow` and
/// `AdwMessageDialog` already do.
pub fn close_on_escape(window: &impl IsA<gtk4::Window>) {
    let window = window.as_ref();
    let controller = gtk4::ShortcutController::new();
    // Weak, because the window owns the controller that owns this closure.
    let weak = window.downgrade();
    controller.add_shortcut(gtk4::Shortcut::new(
        gtk4::ShortcutTrigger::parse_string("Escape"),
        Some(gtk4::CallbackAction::new(move |_, _| {
            if let Some(window) = weak.upgrade() {
                window.close();
            }
            true
        })),
    ));
    window.add_controller(controller);
}
