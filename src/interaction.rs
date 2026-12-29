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
//! use slint_snapshot::{SnapshotRuntime, interaction::Role, runtime::ClockMode};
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
//!             accessible-label: "Search";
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
//! assert!(runtime.find_by_label(window, "Search")?.has_focus());
//! assert_eq!(runtime.focused_element(window)?.unwrap().role(), Role::Groupbox);
//! runtime.type_text(window, "Firefox")?;
//! runtime.press_key(window, Key::Return)?;
//! assert_eq!(ui.get_query(), "Firefox");
//! let timeout = Duration::from_secs(1);
//! runtime.wait_until(timeout, || ui.get_submitted())?;
//! let after = runtime.render_until_stable(window, timeout)?;
//! runtime.inspect_layout(window)?.assert_no_unexpected_clipping();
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
//! Assign a non-`none` `accessible-role` (some controls already set a role).
//! A unique `accessible-id` is recommended for locale-independent lookups,
//! but not required for label, role or focus queries. Bind `accessible-enabled`
//! on custom controls.
//! Slint source names such as `search :=` are unrelated to accessibility IDs.
//!
//! Only tree inspection uses `slint::private_unstable_api`, isolated in the
//! compatibility module and tested with Slint 1.19.1. No testing backend or
//! `SLINT_EMIT_DEBUG_INFO` is needed. Slint can change these internals even
//! in a compatible release. Re-run `cargo test --tests` in this repository
//! when updating Slint.

mod compat;
mod keyboard;
mod layout;
mod pointer;

use std::fmt;
use std::rc::{Rc, Weak};

use slint::platform::{
    PlatformError, PointerEventButton, WindowAdapter, WindowEvent, update_timers_and_animations,
};
use slint::{LogicalPosition, Window};

use crate::runtime::HeadlessWindow;
use crate::{RenderedFrame, SnapshotRuntime};
use compat::Query;

pub use layout::LayoutReport;
/// Slint's public accessibility roles, such as [`Role::Button`] and [`Role::ListItem`].
pub use slint::language::AccessibleRole as Role;

/// The exact lookup criterion, also used to identify a failed action.
#[derive(Clone, Debug, PartialEq)]
pub enum Selector {
    /// An `accessible-id`.
    Id(String),
    /// An `accessible-label`.
    Label(String),
    /// An `accessible-role`.
    Role(Role),
}

impl fmt::Display for Selector {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Id(id) => write!(f, "id {id:?}"),
            Self::Label(label) => write!(f, "label {label:?}"),
            Self::Role(role) => write!(f, "role {role}"),
        }
    }
}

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

/// A weak handle with inspection data captured at lookup time.
///
/// Query again for updated inspection data. Input methods always check the live
/// item and use its current position. A label or role change does not redirect
/// the handle. Replacing the item or changing its ID invalidates it.
/// This handle does not keep a window alive.
#[derive(Clone)]
pub struct Element {
    window: Weak<HeadlessWindow>,
    item: compat::Match,
}

impl fmt::Debug for Element {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Element")
            .field("id", &self.id())
            .field("role", &self.role())
            .field("name", &self.accessible_name())
            .field("bounds", &self.bounds())
            .field("visible", &self.is_visible())
            .field("enabled", &self.is_enabled())
            .finish_non_exhaustive()
    }
}

impl Element {
    /// Returns `accessible-id`, or an empty string if no ID is assigned.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.item.id
    }

    /// Returns the Slint accessibility role.
    #[must_use]
    pub fn role(&self) -> Role {
        self.item.role
    }

    /// Returns the non-empty `accessible-label`, if provided by Slint.
    #[must_use]
    pub fn accessible_name(&self) -> Option<&str> {
        (!self.item.label.is_empty()).then_some(self.item.label.as_str())
    }

    /// Whether this is the closest accessible element to the keyboard focus.
    #[must_use]
    pub fn has_focus(&self) -> bool {
        self.item.focused
    }

    /// Whether `accessible-item-selected` is true. Defaults to false when absent.
    #[must_use]
    pub fn is_selected(&self) -> bool {
        self.item.selected
    }

    /// Whether `accessible-checked` is true. Defaults to false when absent.
    #[must_use]
    pub fn is_checked(&self) -> bool {
        self.item.checked
    }

    /// Returns the full layout rectangle at lookup time.
    #[must_use]
    pub fn bounds(&self) -> Bounds {
        self.item.bounds
    }

    /// Returns the center of the full rectangle, which can be outside a viewport.
    #[must_use]
    pub fn center(&self) -> LogicalPosition {
        self.bounds().center()
    }

    /// Whether any area survived ancestor and window clipping at lookup time.
    /// This does not test for occlusion by overlapping siblings.
    #[must_use]
    pub fn is_visible(&self) -> bool {
        self.visible_bounds().is_some()
    }

    /// Returns the area remaining after window and ancestor clipping.
    #[must_use]
    pub fn visible_bounds(&self) -> Option<Bounds> {
        self.item.visible
    }

    /// Whether the full non-empty rectangle survives all clipping.
    #[must_use]
    pub fn is_fully_visible(&self) -> bool {
        self.visible_bounds() == Some(self.bounds())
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
    /// No element matches the requested ID, label or role.
    Missing(Selector),
    /// Multiple elements match a single-element query.
    Ambiguous(Selector),
    /// The original item was removed, renamed or replaced, or its window was dropped.
    Stale(Selector),
    /// The element exists but cannot be targeted.
    NotInteractable {
        /// Best available identifier at lookup time: ID, then label, then role.
        element: Selector,
        /// Why the operation was refused.
        reason: NotInteractableReason,
    },
    /// The supplied window was not created by this runtime.
    UnknownWindow,
    /// A drag cannot span two windows.
    DifferentWindows,
    /// The drop target moved again during the final pointer movement.
    MovingTarget(Selector),
    /// A press or release conflicts with the pointer state in this window.
    PointerSequence {
        /// The button pressed in this window, if any.
        held: Option<PointerEventButton>,
        /// The button requested by the caller.
        requested: PointerEventButton,
    },
    /// Pointer coordinates and scroll deltas must be finite.
    InvalidCoordinates,
    /// A shortcut contains a duplicate modifier or a non-modifier in its modifier list.
    InvalidModifiers,
    /// Slint failed to dispatch an event.
    Dispatch(PlatformError),
    /// The window could not be rendered for an element snapshot.
    Render(crate::runtime::RuntimeError),
    /// The element's physical bounds do not describe a valid image region.
    Crop(crate::frame::InvalidRegion),
}

impl fmt::Display for InteractionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing(query) => write!(f, "no element matching {query}"),
            Self::Ambiguous(query) => write!(f, "multiple elements matching {query}"),
            Self::Stale(element) => write!(f, "stale element handle for {element}"),
            Self::NotInteractable { element, reason } => {
                write!(f, "element {element} is not interactable: {reason:?}")
            }
            Self::UnknownWindow => f.write_str("window does not belong to this runtime"),
            Self::DifferentWindows => {
                f.write_str("drag source and target belong to different windows")
            }
            Self::MovingTarget(target) => write!(f, "drop target {target} kept moving"),
            Self::PointerSequence { held, requested } => {
                write!(
                    f,
                    "invalid pointer sequence: requested {requested:?}, held {held:?}"
                )
            }
            Self::InvalidCoordinates => {
                f.write_str("pointer coordinates and deltas must be finite")
            }
            Self::InvalidModifiers => f.write_str("expected distinct keyboard modifiers"),
            Self::Dispatch(error) => write!(f, "Slint event dispatch failed: {error}"),
            Self::Render(error) => error.fmt(f),
            Self::Crop(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for InteractionError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            // Slint implements Error for PlatformError only with slint/std.
            #[cfg(feature = "system-fonts")]
            Self::Dispatch(error) => Some(error),
            Self::Render(error) => Some(error),
            Self::Crop(error) => Some(error),
            _ => None,
        }
    }
}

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
        self.find_one(window, Selector::Id(id.into()))
    }

    /// Finds one element by its exact non-empty `accessible-label`.
    ///
    /// # Errors
    ///
    /// Fails for a foreign window, missing label or ambiguous match.
    pub fn find_by_label(&self, window: &Window, label: &str) -> Result<Element, InteractionError> {
        self.find_one(window, Selector::Label(label.into()))
    }

    /// Finds the only accessible element of the specified role.
    ///
    /// # Errors
    ///
    /// Fails for a foreign window, missing role or ambiguous match.
    pub fn find_by_role(&self, window: &Window, role: Role) -> Result<Element, InteractionError> {
        self.find_one(window, Selector::Role(role))
    }

    /// Returns every instantiated element with this role, including clipped items.
    /// Each handle targets its own instance even without an accessible ID.
    ///
    /// # Errors
    ///
    /// Returns [`InteractionError::UnknownWindow`] for a foreign window.
    pub fn find_all_by_role(
        &self,
        window: &Window,
        role: Role,
    ) -> Result<Vec<Element>, InteractionError> {
        self.elements(window, Query::AllByRole(role))
    }

    /// Returns the focused accessible element or `None` if no such element has focus.
    ///
    /// # Errors
    ///
    /// Returns [`InteractionError::UnknownWindow`] for a foreign window.
    pub fn focused_element(&self, window: &Window) -> Result<Option<Element>, InteractionError> {
        Ok(self.elements(window, Query::Focused)?.pop())
    }

    fn elements(
        &self,
        window: &Window,
        query: Query<'_>,
    ) -> Result<Vec<Element>, InteractionError> {
        let adapter = self.prepare_input(window)?;
        Ok(compat::query(&adapter, query))
    }

    fn find_one(&self, window: &Window, selector: Selector) -> Result<Element, InteractionError> {
        let adapter = self.prepare_input(window)?;
        if matches!(&selector, Selector::Id(s) | Selector::Label(s) if s.is_empty()) {
            return Err(InteractionError::Missing(selector));
        }
        let mut items = compat::query(&adapter, Query::One(&selector));
        if items.len() > 1 {
            return Err(InteractionError::Ambiguous(selector));
        }
        items.pop().ok_or(InteractionError::Missing(selector))
    }

    fn target(
        &self,
        element: &Element,
    ) -> Result<(Rc<HeadlessWindow>, LogicalPosition), InteractionError> {
        let adapter = element.adapter()?;
        self.prepare_input(adapter.window())?;
        let current = element.refresh(adapter.window())?;
        if !current.enabled {
            return Err(element.blocked(NotInteractableReason::Disabled));
        }
        let visible = current
            .visible
            .ok_or_else(|| element.blocked(NotInteractableReason::Hidden))?;
        Ok((adapter, visible.center()))
    }

    /// Renders the visible portion of an element, including anything painted over it.
    /// The crop rounds outwards to physical pixels; disabled controls are supported.
    ///
    /// # Errors
    ///
    /// Fails if the handle is stale, the element is hidden, or
    /// rendering or cropping the window fails.
    pub fn render_element(&self, element: &Element) -> Result<RenderedFrame, InteractionError> {
        let adapter = element.adapter()?;
        let window = adapter.window();
        let frame = self.render(window).map_err(InteractionError::Render)?;
        let visible = element
            .refresh(window)?
            .visible
            .ok_or_else(|| element.blocked(NotInteractableReason::Hidden))?;
        frame
            .crop(visible.pixel_rect(window.scale_factor(), frame.dimensions()))
            .map_err(InteractionError::Crop)
    }
}

impl Element {
    fn description(&self) -> Selector {
        if !self.id().is_empty() {
            return Selector::Id(self.id().to_owned());
        }
        self.accessible_name().map_or_else(
            || Selector::Role(self.role()),
            |label| Selector::Label(label.to_owned()),
        )
    }

    fn blocked(&self, reason: NotInteractableReason) -> InteractionError {
        InteractionError::NotInteractable {
            element: self.description(),
            reason,
        }
    }

    fn adapter(&self) -> Result<Rc<HeadlessWindow>, InteractionError> {
        self.window
            .upgrade()
            .ok_or_else(|| InteractionError::Stale(self.description()))
    }

    fn refresh(&self, window: &Window) -> Result<compat::Target, InteractionError> {
        self.item
            .target(window)
            .ok_or_else(|| InteractionError::Stale(self.description()))
    }
}
