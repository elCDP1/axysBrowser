//! Right-button drag mouse gestures (Vivaldi-style), shared by both GTK4
//! interfaces.
//!
//! Default mappings: drag left = Back, right = Forward, down = Close tab,
//! up = Reload. The drag is observed in the capture phase on the window root,
//! so the page or the engine's context menu cannot swallow it first. A drag
//! that never reaches [`GESTURE_THRESHOLD`] is ignored.
//!
//! Both platforms use GTK4's input stack: WebKitGTK on Linux and the Servo
//! backend's `GtkPicture` on Windows are ordinary GTK widgets, so no native
//! Win32 message hook is needed; the controller attaches to the same container
//! on both.

use std::rc::Rc;

use gtk::prelude::*;

/// Minimum drag distance, in pixels, before a gesture fires.
pub const GESTURE_THRESHOLD: f64 = 60.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GestureAction {
    Back,
    Forward,
    CloseTab,
    Reload,
}

/// Maps a drag offset to the gesture it represents, or `None` when the drag
/// is too short or ambiguous. GTK reports positive `dy` downward.
pub fn gesture_action(dx: f64, dy: f64) -> Option<GestureAction> {
    if dx.abs() < GESTURE_THRESHOLD && dy.abs() < GESTURE_THRESHOLD {
        return None;
    }

    if dx.abs() >= dy.abs() {
        Some(if dx < 0.0 {
            GestureAction::Back
        } else {
            GestureAction::Forward
        })
    } else {
        Some(if dy < 0.0 {
            GestureAction::Reload
        } else {
            GestureAction::CloseTab
        })
    }
}

/// The drag detector, attached to `widget` (the window root).
pub fn install(
    widget: &impl IsA<gtk::Widget>,
    enabled: Rc<dyn Fn() -> bool>,
    on_action: Rc<dyn Fn(GestureAction)>,
) {
    let drag = gtk::GestureDrag::new();

    // Secondary (right) button only.
    drag.set_button(3);
    drag.set_propagation_phase(gtk::PropagationPhase::Capture);

    let update = drag.clone();

    drag.connect_drag_update(move |_, offset_x, offset_y| {
        // Leave short right-clicks alone so context menus keep working; once
        // the drag is a real gesture, claim it so no context menu opens on
        // release.
        if gesture_action(offset_x, offset_y).is_some() {
            update.set_state(gtk::EventSequenceState::Claimed);
        }
    });

    drag.connect_drag_end(move |_, offset_x, offset_y| {
        if !enabled() {
            return;
        }

        if let Some(action) = gesture_action(offset_x, offset_y) {
            on_action(action);
        }
    });

    attach(widget, drag);
}

// Linux: the root container and the WebKit view are GTK widgets.
#[cfg(target_os = "linux")]
fn attach(widget: &impl IsA<gtk::Widget>, drag: gtk::GestureDrag) {
    widget.add_controller(drag);
}

// Windows: Servo's page is a `GtkPicture` and receives input through GTK
// controllers too, so the same GTK gesture is the Servo equivalent; there is
// no native message loop to hook.
#[cfg(target_os = "windows")]
fn attach(widget: &impl IsA<gtk::Widget>, drag: gtk::GestureDrag) {
    widget.add_controller(drag);
}

#[cfg(test)]
mod tests {
    use super::{GESTURE_THRESHOLD, GestureAction, gesture_action};

    #[test]
    fn short_drags_do_not_trigger() {
        assert_eq!(gesture_action(0.0, 0.0), None);
        assert_eq!(gesture_action(GESTURE_THRESHOLD - 1.0, 0.0), None);
        assert_eq!(gesture_action(0.0, -GESTURE_THRESHOLD + 1.0), None);
    }

    #[test]
    fn each_direction_maps_to_its_default_action() {
        assert_eq!(
            gesture_action(-GESTURE_THRESHOLD, 0.0),
            Some(GestureAction::Back)
        );
        assert_eq!(
            gesture_action(GESTURE_THRESHOLD, 0.0),
            Some(GestureAction::Forward)
        );
        assert_eq!(
            gesture_action(0.0, GESTURE_THRESHOLD),
            Some(GestureAction::CloseTab)
        );
        assert_eq!(
            gesture_action(0.0, -GESTURE_THRESHOLD),
            Some(GestureAction::Reload)
        );
    }

    #[test]
    fn the_longer_axis_wins() {
        assert_eq!(gesture_action(-90.0, 30.0), Some(GestureAction::Back));
        assert_eq!(gesture_action(20.0, 80.0), Some(GestureAction::CloseTab));
        assert_eq!(gesture_action(10.0, -70.0), Some(GestureAction::Reload));
        assert_eq!(gesture_action(70.0, -10.0), Some(GestureAction::Forward));
    }
}
