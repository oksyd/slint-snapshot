use std::rc::Weak;

use slint::platform::{PointerEventButton, WindowAdapter, WindowEvent};
use slint::{LogicalPosition, Window};

use super::{Element, InteractionError, dispatch};
use crate::SnapshotRuntime;

fn down(window: &Window, position: LogicalPosition) -> Result<(), InteractionError> {
    dispatch(
        window,
        WindowEvent::PointerPressed {
            position,
            button: PointerEventButton::Left,
        },
    )
}

fn up(window: &Window, position: LogicalPosition) -> Result<(), InteractionError> {
    dispatch(
        window,
        WindowEvent::PointerReleased {
            position,
            button: PointerEventButton::Left,
        },
    )
}

impl SnapshotRuntime {
    /// Moves the pointer to a window-relative position in logical pixels.
    ///
    /// # Errors
    ///
    /// Fails for a foreign window, non-finite coordinates or a dispatch failure.
    pub fn move_pointer(
        &self,
        window: &Window,
        position: LogicalPosition,
    ) -> Result<(), InteractionError> {
        self.prepare_input(window)?;
        if !position.x.is_finite() || !position.y.is_finite() {
            return Err(InteractionError::InvalidCoordinates);
        }
        dispatch(window, WindowEvent::PointerMoved { position })
    }

    /// Moves the pointer to the center of the element's visible area.
    ///
    /// # Errors
    ///
    /// Fails if the target is stale, ambiguous or not interactable, or dispatch fails.
    pub fn hover(&self, element: &Element) -> Result<(), InteractionError> {
        let (adapter, position) = self.target(element)?;
        dispatch(adapter.window(), WindowEvent::PointerMoved { position })
    }

    /// Presses the left pointer button. Pair with [`Self::release`].
    ///
    /// # Errors
    ///
    /// Fails under the same conditions as [`Self::hover`].
    pub fn press(&self, element: &Element) -> Result<(), InteractionError> {
        let (adapter, position) = self.target(element)?;
        down(adapter.window(), position)
    }

    /// Releases the left pointer button over the element.
    ///
    /// # Errors
    ///
    /// Fails under the same conditions as [`Self::hover`].
    pub fn release(&self, element: &Element) -> Result<(), InteractionError> {
        let (adapter, position) = self.target(element)?;
        up(adapter.window(), position)
    }

    /// Moves, presses and releases at the element's visible center.
    ///
    /// # Errors
    ///
    /// Fails under the same conditions as [`Self::hover`].
    pub fn click(&self, element: &Element) -> Result<(), InteractionError> {
        self.hover(element)?;
        // Hover can change the UI. Revalidate before pressing, then always
        // release at the press position even if the press removed the item.
        let (adapter, position) = self.target(element)?;
        down(adapter.window(), position)?;
        up(adapter.window(), position)
    }

    /// Sends two consecutive [clicks](Self::click). Slint tracks click counts
    /// using the runtime clock. This does not advance the manual clock.
    ///
    /// # Errors
    ///
    /// Propagates failure of either click, including removal by the first click.
    pub fn double_click(&self, element: &Element) -> Result<(), InteractionError> {
        self.click(element)?;
        self.click(element)
    }

    /// Drags with the left button from one element to another in the same window.
    /// Slint handles the drag threshold and drop acceptance.
    ///
    /// # Errors
    ///
    /// Fails for different windows, invalid targets or a dispatch failure.
    pub fn drag_and_drop(&self, from: &Element, to: &Element) -> Result<(), InteractionError> {
        if !Weak::ptr_eq(&from.window, &to.window) {
            return Err(InteractionError::DifferentWindows);
        }
        let (adapter, start) = self.target(from)?;
        let (_, end) = self.target(to)?;
        let window = adapter.window();
        down(window, start)?;
        // An ungrabbed DragArea needs motion inside the source to start the
        // drag. Begin in small steps, then accelerate for distant targets.
        let dx = end.x - start.x;
        let dy = end.y - start.y;
        let distance = dx.abs().max(dy.abs());
        let moved = std::iter::successors(Some(1.0_f32), |step| Some(step * 1.25))
            .take_while(|&step| step < distance)
            .map(|step| {
                LogicalPosition::new(
                    start.x + dx * (step / distance),
                    start.y + dy * (step / distance),
                )
            })
            .chain([end])
            .try_for_each(|position| dispatch(window, WindowEvent::PointerMoved { position }));
        moved.and(up(window, end))
    }

    /// Sends a wheel event over the element. Both deltas are in logical pixels,
    /// with positive values moving content right and down.
    ///
    /// # Errors
    ///
    /// Fails for non-finite deltas or under the same conditions as [`Self::hover`].
    pub fn scroll(
        &self,
        element: &Element,
        delta_x: f32,
        delta_y: f32,
    ) -> Result<(), InteractionError> {
        if !delta_x.is_finite() || !delta_y.is_finite() {
            return Err(InteractionError::InvalidCoordinates);
        }
        let (adapter, position) = self.target(element)?;
        dispatch(
            adapter.window(),
            WindowEvent::PointerScrolled {
                position,
                delta_x,
                delta_y,
            },
        )
    }
}
