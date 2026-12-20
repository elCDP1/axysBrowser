//! Right-button drag mouse gestures (Vivaldi-style), shared by both GTK4
//! interfaces.
//!
//! Default mappings: drag left = Back, right = Forward, down = Close tab,
//! up = Reload. The drag is observed in the capture phase on the window root,
//! before the page sees the motion. A short right-click (no drag past
//! [`GESTURE_THRESHOLD`]) still opens the engine's context menu.
//!
//! Both platforms use GTK4's input stack: WebKitGTK on Linux and the Servo
//! backend's `GtkPicture` on Windows are ordinary GTK widgets, so no native
//! Win32 message hook is needed; the controller attaches to the same container
//! on both.
//!
//! A raw `GtkEventControllerLegacy` is used instead of `GtkGestureDrag` because
//! WebKitGTK opens its context menu on right-button press, and the menu popup
//! grabs pointer motion away from the window root. On Linux the adapter also
//! attaches the same tracker to that temporary popup
//! ([`GestureHandle::attach_closing_on_drag`]) so a real drag closes the menu
//! and runs the gesture, while an ordinary right-click leaves the native menu
//! untouched. On Windows the adapter withholds right-button presses over the
//! page until release ([`install`]'s `intercept_press`) and turns a short click
//! into the engine context click.

use std::cell::RefCell;
use std::rc::Rc;

use gtk::gdk;
use gtk::glib::Propagation;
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

/// Whether a right-button drag should claim the event sequence. Short
/// right-clicks and sub-threshold motion must leave it unclaimed so the page
/// or engine still receives them and opens its context menu.
pub fn should_claim(offset_x: f64, offset_y: f64, enabled: bool) -> bool {
    enabled && gesture_action(offset_x, offset_y).is_some()
}

/// The action to run when a right-button drag ends, or `None` when gestures
/// are disabled or the drag stayed below the threshold.
pub fn release_action(offset_x: f64, offset_y: f64, enabled: bool) -> Option<GestureAction> {
    if !enabled {
        return None;
    }

    gesture_action(offset_x, offset_y)
}

#[derive(Clone, Copy, Debug)]
struct ActiveDrag {
    start_x: f64,
    start_y: f64,
    claimed: bool,
    press_intercepted: bool,
}

impl ActiveDrag {
    fn new(x: f64, y: f64, press_intercepted: bool) -> Self {
        Self {
            start_x: x,
            start_y: y,
            claimed: false,
            press_intercepted,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum ReleaseDecision {
    Click { stop: bool },
    Fire { action: Option<GestureAction> },
}

fn motion_should_stop(drag: &mut ActiveDrag, x: f64, y: f64, enabled: bool) -> bool {
    let dx = x - drag.start_x;
    let dy = y - drag.start_y;

    if !drag.claimed && should_claim(dx, dy, enabled) {
        drag.claimed = true;
    }

    drag.claimed
}

fn release_decision(drag: ActiveDrag, x: f64, y: f64, enabled: bool) -> ReleaseDecision {
    let dx = x - drag.start_x;
    let dy = y - drag.start_y;
    let action = release_action(dx, dy, enabled);

    if drag.claimed || action.is_some() {
        ReleaseDecision::Fire { action }
    } else {
        ReleaseDecision::Click {
            stop: drag.press_intercepted,
        }
    }
}

/// Shared state and callbacks for one window's right-button gesture tracker.
///
/// Clones refer to the same in-flight drag, so the Linux adapter can attach a
/// second controller to the engine's context-menu popup without resetting the
/// press origin.
#[derive(Clone)]
pub struct GestureHandle {
    active: Rc<RefCell<Option<ActiveDrag>>>,
    enabled: Rc<dyn Fn() -> bool>,
    intercept_press: Rc<dyn Fn(f64, f64) -> bool>,
    on_right_click: Rc<dyn Fn(f64, f64)>,
    on_action: Rc<dyn Fn(GestureAction)>,
}

impl GestureHandle {
    /// Attaches the tracker to another widget without callbacks for closing a
    /// popup. Used for the window root during [`install`].
    pub fn attach(&self, widget: &impl IsA<gtk::Widget>) {
        let controller = gtk::EventControllerLegacy::new();

        controller.set_propagation_phase(gtk::PropagationPhase::Capture);

        let handle = self.clone();

        controller.connect_event(move |_, event| handle.handle_event(event));
        widget.add_controller(controller);
    }

    /// Attaches a tracker to a temporary surface such as the engine's
    /// context-menu popup. As soon as motion crosses the threshold, `on_drag`
    /// closes that surface so the rest of the drag reaches the window root.
    pub fn attach_closing_on_drag(&self, widget: &impl IsA<gtk::Widget>, on_drag: Rc<dyn Fn()>) {
        let controller = gtk::EventControllerLegacy::new();

        controller.set_propagation_phase(gtk::PropagationPhase::Capture);

        let handle = self.clone();

        controller.connect_event(move |_, event| {
            let propagation = handle.handle_event(event);

            if handle.is_dragging() {
                on_drag();
            }

            propagation
        });
        widget.add_controller(controller);
    }

    fn is_dragging(&self) -> bool {
        self.active
            .borrow()
            .as_ref()
            .is_some_and(|drag| drag.claimed)
    }

    fn handle_event(&self, event: &gdk::Event) -> Propagation {
        match event.event_type() {
            gdk::EventType::ButtonPress => {
                let Some(button) = event.downcast_ref::<gdk::ButtonEvent>() else {
                    return Propagation::Proceed;
                };

                if button.button() != gdk::BUTTON_SECONDARY {
                    return Propagation::Proceed;
                }

                let Some((x, y)) = event.position() else {
                    return Propagation::Proceed;
                };

                if !(self.enabled)() {
                    *self.active.borrow_mut() = None;

                    return Propagation::Proceed;
                }

                let press_intercepted = (self.intercept_press)(x, y);

                *self.active.borrow_mut() = Some(ActiveDrag::new(x, y, press_intercepted));

                if press_intercepted {
                    Propagation::Stop
                } else {
                    Propagation::Proceed
                }
            }
            gdk::EventType::MotionNotify => {
                let Some((x, y)) = event.position() else {
                    return Propagation::Proceed;
                };

                let stop = {
                    let mut slot = self.active.borrow_mut();

                    match slot.as_mut() {
                        Some(drag) => motion_should_stop(drag, x, y, (self.enabled)()),
                        None => return Propagation::Proceed,
                    }
                };

                if stop {
                    Propagation::Stop
                } else {
                    Propagation::Proceed
                }
            }
            gdk::EventType::ButtonRelease => {
                let Some(button) = event.downcast_ref::<gdk::ButtonEvent>() else {
                    return Propagation::Proceed;
                };

                if button.button() != gdk::BUTTON_SECONDARY {
                    return Propagation::Proceed;
                }

                let Some((x, y)) = event.position() else {
                    *self.active.borrow_mut() = None;

                    return Propagation::Proceed;
                };

                let Some(drag) = self.active.borrow_mut().take() else {
                    return Propagation::Proceed;
                };

                match release_decision(drag, x, y, (self.enabled)()) {
                    ReleaseDecision::Click { stop } => {
                        (self.on_right_click)(x, y);

                        if stop {
                            Propagation::Stop
                        } else {
                            Propagation::Proceed
                        }
                    }
                    ReleaseDecision::Fire { action } => {
                        if let Some(action) = action {
                            (self.on_action)(action);
                        }

                        Propagation::Stop
                    }
                }
            }
            _ => Propagation::Proceed,
        }
    }
}

/// Installs the right-button gesture tracker on `widget` (the window root).
///
/// * `intercept_press(x, y)` returns true when the engine menu needs the press
///   withheld until release (Servo opens its menu on press). Linux WebKitGTK
///   returns false because its native menu opens on press and is dismissed by
///   the popup tracker instead.
/// * `on_right_click(x, y)` runs on a short right-click that was not a drag.
/// * `on_action(action)` runs once when a drag past the threshold is released.
pub fn install(
    widget: &impl IsA<gtk::Widget>,
    enabled: Rc<dyn Fn() -> bool>,
    intercept_press: Rc<dyn Fn(f64, f64) -> bool>,
    on_right_click: Rc<dyn Fn(f64, f64)>,
    on_action: Rc<dyn Fn(GestureAction)>,
) -> GestureHandle {
    let handle = GestureHandle {
        active: Rc::new(RefCell::new(None)),
        enabled,
        intercept_press,
        on_right_click,
        on_action,
    };

    handle.attach(widget);

    handle
}

#[cfg(test)]
mod tests {
    use super::{
        ActiveDrag, GESTURE_THRESHOLD, GestureAction, ReleaseDecision, gesture_action,
        motion_should_stop, release_action, release_decision, should_claim,
    };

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

    #[test]
    fn a_right_click_leaves_the_context_menu_sequence_unclaimed() {
        // No motion, or a little hand jitter below the threshold: the gesture
        // must neither claim the sequence nor fire an action, so the page or
        // engine still receives the click and opens its context menu.
        for (dx, dy) in [(0.0, 0.0), (4.0, 3.0), (-20.0, 0.0), (0.0, 25.0)] {
            assert!(!should_claim(dx, dy, true), "({dx}, {dy}) was claimed");
            assert_eq!(release_action(dx, dy, true), None);
        }
    }

    #[test]
    fn a_real_drag_claims_the_sequence_and_fires_once() {
        assert!(should_claim(-GESTURE_THRESHOLD, 0.0, true));
        assert_eq!(
            release_action(-GESTURE_THRESHOLD, 0.0, true),
            Some(GestureAction::Back)
        );
    }

    #[test]
    fn disabled_gestures_never_claim_or_fire() {
        assert!(!should_claim(-GESTURE_THRESHOLD, 0.0, false));
        assert_eq!(release_action(-GESTURE_THRESHOLD, 0.0, false), None);
    }

    #[test]
    fn a_short_click_requests_the_context_menu_instead_of_a_gesture() {
        let drag = ActiveDrag::new(100.0, 100.0, false);
        assert!(!motion_should_stop(
            &mut ActiveDrag::new(100.0, 100.0, false),
            104.0,
            103.0,
            true
        ));

        assert_eq!(
            release_decision(drag, 104.0, 103.0, true),
            ReleaseDecision::Click { stop: false }
        );

        // Servo's press was withheld; its release must also stay withheld so
        // the synthetic context click is the only right-button action.
        assert_eq!(
            release_decision(ActiveDrag::new(100.0, 100.0, true), 104.0, 103.0, true),
            ReleaseDecision::Click { stop: true }
        );
    }

    #[test]
    fn a_claimed_drag_swallows_the_release_and_fires_its_action() {
        let mut drag = ActiveDrag::new(100.0, 100.0, false);

        assert!(!motion_should_stop(&mut drag, 120.0, 100.0, true));
        assert!(motion_should_stop(&mut drag, 30.0, 100.0, true));

        assert_eq!(
            release_decision(drag, 30.0, 100.0, true),
            ReleaseDecision::Fire {
                action: Some(GestureAction::Back)
            }
        );
    }

    #[test]
    fn returning_below_the_threshold_still_does_not_open_a_menu() {
        let mut drag = ActiveDrag::new(100.0, 100.0, false);

        assert!(motion_should_stop(&mut drag, 20.0, 100.0, true));

        assert_eq!(
            release_decision(drag, 90.0, 100.0, true),
            ReleaseDecision::Fire { action: None }
        );
    }
}
