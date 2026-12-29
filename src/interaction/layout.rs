use std::rc::Weak;

use slint::{LogicalPosition, Window};

use super::{Bounds, Element, InteractionError, Query};
use crate::{SnapshotRuntime, frame::PixelRect};

impl Bounds {
    /// Returns the center in window-relative logical pixels.
    #[must_use]
    pub fn center(self) -> LogicalPosition {
        LogicalPosition::new(self.x + self.width / 2., self.y + self.height / 2.)
    }

    // The visible bounds are already clipped to the window. Saturate at the
    // last physical pixel to account for fractional display scales.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    pub(super) fn pixel_rect(self, scale: f32, (width, height): (u32, u32)) -> PixelRect {
        let x = (self.x * scale).floor() as u32;
        let y = (self.y * scale).floor() as u32;
        let right = ((self.x + self.width) * scale).ceil() as u32;
        let bottom = ((self.y + self.height) * scale).ceil() as u32;
        PixelRect::new(
            x,
            y,
            right.min(width).saturating_sub(x),
            bottom.min(height).saturating_sub(y),
        )
    }
}

impl Element {
    /// Returns the overlapping visible rectangle, if any, in the same window.
    /// Compare only pairs that should be disjoint: parent/child and intentional
    /// overlay intersections are normal in a Slint layout.
    #[must_use]
    pub fn overlap(&self, other: &Self) -> Option<Bounds> {
        if !Weak::ptr_eq(&self.window, &other.window) {
            return None;
        }
        let a = self.visible_bounds()?;
        let b = other.visible_bounds()?;
        let x = a.x.max(b.x);
        let y = a.y.max(b.y);
        let width = (a.x + a.width).min(b.x + b.width) - x;
        let height = (a.y + a.height).min(b.y + b.height) - y;
        (width > 0. && height > 0.).then_some(Bounds {
            x,
            y,
            width,
            height,
        })
    }
}

/// Layout diagnostics for accessible items in one window at one clock tick.
///
/// Use [`Self::allow_clipping`] for intentionally scrolling content and
/// [`Self::allow_text_overflow`] for deliberately truncated text. Overlap is
/// opt-in via [`Element::overlap`]. No pixel colors or blank areas are assumed
/// to indicate layout errors.
#[derive(Debug)]
pub struct LayoutReport {
    elements: Vec<Element>,
    scale: f32,
    size: (u32, u32),
    clipped: Vec<usize>,
    overflowing: Vec<usize>,
}

impl LayoutReport {
    /// All instantiated accessible elements at inspection time.
    #[must_use]
    pub fn elements(&self) -> &[Element] {
        &self.elements
    }

    /// Returns visible elements intersecting a physical region of the full frame.
    ///
    /// Pass [`crate::comparison::DiffStats::difference_bounds`] from a comparison
    /// of this window at the same size and scale. These are candidates, not
    /// proof of which element painted a changed pixel.
    pub fn elements_in(&self, region: PixelRect) -> impl Iterator<Item = &Element> {
        self.elements.iter().filter(move |item| {
            item.visible_bounds()
                .is_some_and(|bounds| bounds.pixel_rect(self.scale, self.size).intersects(region))
        })
    }

    /// Partially clipped elements, including owners of internal text whose
    /// visible area is too small. Fully hidden or off-screen items are excluded.
    pub fn clipped(&self) -> impl ExactSizeIterator<Item = &Element> {
        self.clipped.iter().map(|&index| &self.elements[index])
    }

    /// Accessible owners of visible text whose minimum layout size exceeds its
    /// allocated bounds. Includes internal text such as button captions.
    /// Explicit `overflow: elide` is ignored.
    pub fn text_overflows(&self) -> impl ExactSizeIterator<Item = &Element> {
        self.overflowing.iter().map(|&index| &self.elements[index])
    }

    /// Excludes partially clipped elements with this non-empty accessible ID.
    #[must_use]
    pub fn allow_clipping(mut self, id: &str) -> Self {
        self.clipped
            .retain(|&index| id.is_empty() || self.elements[index].id() != id);
        self
    }

    /// Excludes overflowing text with this non-empty accessible ID.
    #[must_use]
    pub fn allow_text_overflow(mut self, id: &str) -> Self {
        self.overflowing
            .retain(|&index| id.is_empty() || self.elements[index].id() != id);
        self
    }

    /// Asserts that no unexpected clipping remains.
    ///
    /// # Panics
    ///
    /// Panics with the clipped items if [`Self::clipped`] is non-empty.
    #[track_caller]
    pub fn assert_no_unexpected_clipping(&self) {
        assert!(
            self.clipped.is_empty(),
            "unexpected clipping: {:?}",
            self.clipped().collect::<Vec<_>>()
        );
    }

    /// Asserts that text fits its allocated space.
    ///
    /// # Panics
    ///
    /// Panics with the overflowing items if [`Self::text_overflows`] is non-empty.
    #[track_caller]
    pub fn assert_no_text_overflow(&self) {
        assert!(
            self.overflowing.is_empty(),
            "text overflow: {:?}",
            self.text_overflows().collect::<Vec<_>>()
        );
    }
}

impl SnapshotRuntime {
    /// Checks clipping and measures visible text under accessible elements.
    /// Configure fonts as for [`Self::render`]. Text measurements compare layout
    /// minima, not individual glyph pixels. For a required on-screen control,
    /// check [`Element::is_fully_visible`] separately.
    ///
    /// # Errors
    ///
    /// Returns [`InteractionError::UnknownWindow`] for a foreign window.
    pub fn inspect_layout(&self, window: &Window) -> Result<LayoutReport, InteractionError> {
        let mut report = LayoutReport {
            elements: self.elements(window, Query::Layout)?,
            scale: window.scale_factor(),
            size: (window.size().width, window.size().height),
            clipped: Vec::new(),
            overflowing: Vec::new(),
        };
        for (index, element) in report.elements.iter().enumerate() {
            if element.item.text_overflow {
                report.overflowing.push(index);
            }
            if element.is_visible() && (!element.is_fully_visible() || element.item.clipped_text) {
                report.clipped.push(index);
            }
        }
        Ok(report)
    }
}
