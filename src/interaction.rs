//! Headless element queries and window input.
//!
//! [`SnapshotRuntime`] dispatches real Slint window events. The window performs
//! hit testing and routes keys to the focused item. Success means the events
//! were sent, not that a handler accepted them. Check the resulting component
//! state or render a frame to verify the effect.
//!
//! # Example
//!
//! This example uses a focus scope to accept text without needing any fonts.
//! Use a `TextInput` with embedded or system fonts for a real editor.
//!
//! ```
//! use std::time::Duration;
//! use slint::{ComponentHandle, platform::Key};
//! use slint_snapshot::{SnapshotRuntime, runtime::ClockMode};
//!
//! slint::slint! {
//!     #[edition = "1.19"]
//!     export component Search inherits Window {
//!         out property <string> query;
//!         out property <bool> submitted;
//!         background: submitted ? #00ff00 : #ffffff;
//!         FocusScope {
//!             accessible-role: groupbox;
//!             accessible-id: "search";
//!             focus-on-click: true;
//!             key-pressed(event) => {
//!                 if (event.text == Key.Return) { root.submitted = true; }
//!                 else { root.query += event.text; }
//!                 accept
//!             }
//!         }
//!     }
//! }
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let runtime = SnapshotRuntime::builder().clock_mode(ClockMode::Manual).build()?;
//! let ui = Search::new().expect("create search window");
//! let window = ui.window();
//! runtime.set_size(window, (320, 180), 1.5)?;
//! let before = runtime.render(window)?;
//! let search = runtime.find_by_id(window, "search")?;
//! assert!(search.is_visible() && search.is_enabled());
//! runtime.click(&search)?;
//! runtime.type_text(window, "Firefox")?;
//! runtime.press_key(window, Key::Return)?;
//! assert_eq!(ui.get_query(), "Firefox");
//! runtime.advance_time(Duration::from_millis(200))?;
//! let after = runtime.render(window)?;
//! assert_eq!(after.dimensions(), (480, 270));
//! assert_ne!(before.rgba8(), after.rgba8());
//! # Ok(())
//! # }
//! ```
//!
//! # Coordinates and timing
//!
//! Bounds, centers, pointer positions and scroll deltas use logical pixels.
//! The renderer applies the display scale. Targeted actions use the center of
//! the visible intersection with the window and ancestor clips. An overlapping
//! sibling or popup can still intercept the event.
//!
//! Operations pump timers and animations but never sleep or advance manual time.
//! Use [`SnapshotRuntime::advance_time`] between actions for time-dependent UI.
//!
//! # Slint compatibility
//!
//! Assign a unique `accessible-id` and a non-`none` `accessible-role` (some
//! controls already set a role). Bind `accessible-enabled` on custom controls.
//! Slint source names such as `search :=` are unrelated to accessibility IDs.
//!
//! Only tree inspection uses `slint::private_unstable_api`, isolated in the
//! compatibility module and tested with Slint 1.19.1. No testing backend or
//! `SLINT_EMIT_DEBUG_INFO` is needed. Slint can change these internals even
//! in a compatible release. Re-run `cargo test --test interaction` in this
//! repository when updating Slint.

mod compat;
mod keyboard;
mod pointer;

use std::fmt;
use std::rc::{Rc, Weak};

use slint::platform::{PlatformError, WindowAdapter, WindowEvent, update_timers_and_animations};
use slint::{LogicalPosition, Window};

use crate::SnapshotRuntime;
use crate::runtime::HeadlessWindow;

/// An element's full rectangle in window-relative logical pixels, before clipping.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    /// Left edge.
    pub x: f32,
    /// Top edge.
    pub y: f32,
    /// Width in logical pixels.
    pub width: f32,
    /// Height in logical pixels.
    pub height: f32,
}

/// A weak handle with inspection data captured by [`SnapshotRuntime::find_by_id`].
///
/// Query again for updated inspection data. Input methods always check the live
/// item and use its current position. This handle does not keep a window alive.
pub struct Element {
    id: String,
    window: Weak<HeadlessWindow>,
    item: compat::Match,
}

impl fmt::Debug for Element {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Element")
            .field("id", &self.id)
            .field("bounds", &self.bounds())
            .field("visible", &self.is_visible())
            .field("enabled", &self.is_enabled())
            .finish_non_exhaustive()
    }
}

impl Element {
    /// Returns the exact `accessible-id` used for lookup.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Returns the full layout rectangle at lookup time.
    #[must_use]
    pub fn bounds(&self) -> Bounds {
        self.item.bounds
    }

    /// Returns the center of the full rectangle, which can be outside a viewport.
    #[must_use]
    pub fn center(&self) -> LogicalPosition {
        let b = self.bounds();
        LogicalPosition::new(b.x + b.width / 2., b.y + b.height / 2.)
    }

    /// Whether any area survived ancestor and window clipping at lookup time.
    /// This does not test for occlusion by overlapping siblings.
    #[must_use]
    pub fn is_visible(&self) -> bool {
        self.item.hit.is_some()
    }

    /// Whether the element was enabled at lookup time. Custom controls should
    /// bind `accessible-enabled` to their enabled state.
    #[must_use]
    pub fn is_enabled(&self) -> bool {
        self.item.enabled
    }
}

/// Why an element cannot receive a targeted pointer action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotInteractableReason {
    /// No visible area remains inside the window and its clipping ancestors.
    Hidden,
    /// The element is disabled.
    Disabled,
}

/// Failures while locating an element or sending input.
#[derive(Debug)]
#[non_exhaustive]
pub enum InteractionError {
    /// No element has this non-empty accessible ID.
    Missing(String),
    /// Multiple elements share this accessible ID.
    Ambiguous(String),
    /// The original item was removed, renamed or replaced, or its window was dropped.
    Stale(String),
    /// The element exists but cannot be targeted.
    NotInteractable {
        /// Requested accessible ID.
        id: String,
        /// Why the operation was refused.
        reason: NotInteractableReason,
    },
    /// The supplied window was not created by this runtime.
    UnknownWindow,
    /// A drag cannot span two windows.
    DifferentWindows,
    /// Pointer coordinates and scroll deltas must be finite.
    InvalidCoordinates,
    /// A shortcut contains a duplicate modifier or a non-modifier in its modifier list.
    InvalidModifiers,
    /// Slint failed to dispatch an event.
    Dispatch(PlatformError),
}

impl fmt::Display for InteractionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing(id) => write!(f, "no element with accessible-id {id:?}"),
            Self::Ambiguous(id) => write!(f, "multiple elements with accessible-id {id:?}"),
            Self::Stale(id) => write!(f, "stale element handle for {id:?}"),
            Self::NotInteractable { id, reason } => {
                write!(f, "element {id:?} is not interactable: {reason:?}")
            }
            Self::UnknownWindow => f.write_str("window does not belong to this runtime"),
            Self::DifferentWindows => {
                f.write_str("drag source and target belong to different windows")
            }
            Self::InvalidCoordinates => {
                f.write_str("pointer coordinates and deltas must be finite")
            }
            Self::InvalidModifiers => f.write_str("expected distinct keyboard modifiers"),
            Self::Dispatch(error) => write!(f, "Slint event dispatch failed: {error}"),
        }
    }
}

impl std::error::Error for InteractionError {}

fn dispatch(window: &Window, event: WindowEvent) -> Result<(), InteractionError> {
    // Unhandled events still participate in normal Slint event propagation.
    window
        .dispatch_event_with_result(event)
        .map(|_| ())
        .map_err(InteractionError::Dispatch)
}

impl SnapshotRuntime {
    fn prepare_input(&self, window: &Window) -> Result<Rc<HeadlessWindow>, InteractionError> {
        let adapter = self
            .adapter(window)
            .map_err(|_| InteractionError::UnknownWindow)?;
        update_timers_and_animations();
        Ok(adapter)
    }

    /// Finds one element by its exact, case-sensitive `accessible-id`.
    ///
    /// Includes hidden and disabled items. Only instantiated items are searchable,
    /// so virtualized rows may need to be scrolled into view first.
    ///
    /// # Errors
    ///
    /// Returns [`InteractionError::UnknownWindow`] for a foreign window,
    /// [`InteractionError::Missing`] for an empty or unmatched ID, or
    /// [`InteractionError::Ambiguous`] if more than one item matches.
    pub fn find_by_id(&self, window: &Window, id: &str) -> Result<Element, InteractionError> {
        let adapter = self.prepare_input(window)?;
        if id.is_empty() {
            return Err(InteractionError::Missing(String::new()));
        }
        Ok(Element {
            id: id.into(),
            window: Rc::downgrade(&adapter),
            item: compat::lookup(window, id)?,
        })
    }

    fn target(
        &self,
        element: &Element,
    ) -> Result<(Rc<HeadlessWindow>, LogicalPosition), InteractionError> {
        let stale = || InteractionError::Stale(element.id.clone());
        let adapter = element.window.upgrade().ok_or_else(stale)?;
        self.prepare_input(adapter.window())?;
        let current = match compat::lookup(adapter.window(), element.id()) {
            Err(InteractionError::Missing(_)) => return Err(stale()),
            other => other?,
        };
        if !element.item.same_item(&current) {
            return Err(stale());
        }
        let blocked = |reason| InteractionError::NotInteractable {
            id: element.id.clone(),
            reason,
        };
        if !current.enabled {
            return Err(blocked(NotInteractableReason::Disabled));
        }
        let position = current
            .hit
            .ok_or_else(|| blocked(NotInteractableReason::Hidden))?;
        Ok((adapter, position))
    }
}
