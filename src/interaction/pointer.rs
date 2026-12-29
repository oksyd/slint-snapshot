use std::rc::Weak;

use slint::platform::{PointerEventButton, WindowAdapter, WindowEvent};
use slint::{LogicalPosition, Window};

use super::{Element, InteractionError, dispatch};
use crate::SnapshotRuntime;
use crate::runtime::HeadlessWindow;

fn ensure_idle(
    adapter: &HeadlessWindow,
    button: PointerEventButton,
) -> Result<(), InteractionError> {
    let held = adapter.pressed_button.get();
    if held.is_some() {
        return Err(InteractionError::PointerSequence {
            held,
            requested: button,
        });
    }
    Ok(())
}

fn down(
    adapter: &HeadlessWindow,
    position: LogicalPosition,
    button: PointerEventButton,
) -> Result<(), InteractionError> {
    ensure_idle(adapter, button)?;
    adapter.pressed_button.set(Some(button));
    dispatch(
        adapter.window(),
        WindowEvent::PointerPressed { position, button },
    )
    .inspect_err(|_| adapter.pressed_button.set(None))
}

fn finish(
    adapter: &HeadlessWindow,
    button: PointerEventButton,
    position: Result<LogicalPosition, InteractionError>,
) -> Result<(), InteractionError> {
    let held = adapter.pressed_button.get();
    if held != Some(button) {
        return Err(InteractionError::PointerSequence {
            held,
            requested: button,
        });
    }
    adapter.pressed_button.set(None);
    let window = adapter.window();
    position
        .and_then(|position| dispatch(window, WindowEvent::PointerReleased { position, button }))
        .inspect_err(|_| {
            // Cancel the grab instead of releasing onto a replacement control.
            let _ = dispatch(window, WindowEvent::PointerExited);
        })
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
    /// Fails if the target is stale or not interactable, or dispatch fails.
    pub fn hover(&self, element: &Element) -> Result<(), InteractionError> {
        let (adapter, position) = self.target(element)?;
        dispatch(adapter.window(), WindowEvent::PointerMoved { position })
    }

    /// Presses the left pointer button. Pair with [`Self::release`].
    ///
    /// # Errors
    ///
    /// Fails under the same conditions as [`Self::press_with_button`].
    pub fn press(&self, element: &Element) -> Result<(), InteractionError> {
        self.press_with_button(element, PointerEventButton::Left)
    }

    /// Presses the specified button. Pair with [`Self::release_with_button`].
    /// Slint supports one active pointer grab per window.
    ///
    /// # Errors
    ///
    /// Fails if the window already has a press or [`Self::hover`] would fail.
    pub fn press_with_button(
        &self,
        element: &Element,
        button: PointerEventButton,
    ) -> Result<(), InteractionError> {
        let (adapter, position) = self.target(element)?;
        down(&adapter, position, button)
    }

    /// Releases the left pointer button over the element.
    ///
    /// # Errors
    ///
    /// Fails under the same conditions as [`Self::release_with_button`].
    pub fn release(&self, element: &Element) -> Result<(), InteractionError> {
        self.release_with_button(element, PointerEventButton::Left)
    }

    /// Releases the specified button over an element in the pressed window.
    /// If the target disappeared or is no longer interactable, cancels the grab.
    ///
    /// # Errors
    ///
    /// Fails without a matching press or if [`Self::hover`] would fail.
    pub fn release_with_button(
        &self,
        element: &Element,
        button: PointerEventButton,
    ) -> Result<(), InteractionError> {
        let adapter = element.adapter()?;
        let position = self.target(element).map(|(_, position)| position);
        finish(&adapter, button, position)
    }

    /// Clicks the left button at the element's visible center.
    ///
    /// # Errors
    ///
    /// Fails under the same conditions as [`Self::click_with_button`].
    pub fn click(&self, element: &Element) -> Result<(), InteractionError> {
        self.click_with_button(element, PointerEventButton::Left)
    }

    /// Moves to the element and clicks the specified button, such as
    /// [`PointerEventButton::Right`] or [`PointerEventButton::Middle`].
    ///
    /// # Errors
    ///
    /// Fails under the same conditions as [`Self::press_with_button`].
    pub fn click_with_button(
        &self,
        element: &Element,
        button: PointerEventButton,
    ) -> Result<(), InteractionError> {
        // A move with a button down could start a different drag.
        ensure_idle(element.adapter()?.as_ref(), button)?;
        self.hover(element)?;
        // Hover and press can both change the UI. Keep the press coordinates
        // for release, but cancel if the original item went away.
        let (adapter, position) = self.target(element)?;
        down(&adapter, position, button)?;
        finish(&adapter, button, self.target(element).map(|_| position))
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
    /// Slint handles the drag threshold and drop acceptance. The end position is
    /// refreshed after motion and the drag is cancelled if no stable target remains.
    ///
    /// # Errors
    ///
    /// Fails for different windows, invalid or persistently moving targets,
    /// an existing press, or a dispatch failure.
    pub fn drag_and_drop(&self, from: &Element, to: &Element) -> Result<(), InteractionError> {
        if !Weak::ptr_eq(&from.window, &to.window) {
            return Err(InteractionError::DifferentWindows);
        }
        let (_, end) = self.target(to)?;
        let (adapter, start) = self.target(from)?;
        down(&adapter, start, PointerEventButton::Left)?;
        let position = self.drag_to(adapter.window(), start, end, to);
        finish(&adapter, PointerEventButton::Left, position)
    }

    fn drag_to(
        &self,
        window: &Window,
        start: LogicalPosition,
        end: LogicalPosition,
        to: &Element,
    ) -> Result<LogicalPosition, InteractionError> {
        // An ungrabbed DragArea needs motion inside the source to start the
        // drag. Begin in small steps, then accelerate for distant targets.
        let dx = end.x - start.x;
        let dy = end.y - start.y;
        let distance = dx.abs().max(dy.abs());
        std::iter::successors(Some(1.0_f32), |step| Some(step * 1.25))
            .take_while(|&step| step < distance)
            .map(|step| {
                LogicalPosition::new(
                    start.x + dx * (step / distance),
                    start.y + dy * (step / distance),
                )
            })
            .try_for_each(|position| dispatch(window, WindowEvent::PointerMoved { position }))?;

        // Starting the drag or entering the DropArea can both change its layout.
        let (_, mut position) = self.target(to)?;
        for _ in 0..3 {
            dispatch(window, WindowEvent::PointerMoved { position })?;
            let (_, current) = self.target(to)?;
            if position == current {
                return Ok(position);
            }
            position = current;
        }
        Err(InteractionError::MovingTarget(to.description()))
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
