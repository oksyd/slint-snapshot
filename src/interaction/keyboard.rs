use slint::Window;
use slint::platform::{Key, WindowEvent};

use super::{InteractionError, dispatch};
use crate::SnapshotRuntime;

fn down(window: &Window, key: char) -> Result<(), InteractionError> {
    dispatch(window, WindowEvent::KeyPressed { text: key.into() })
}

fn up(window: &Window, key: char) -> Result<(), InteractionError> {
    dispatch(window, WindowEvent::KeyReleased { text: key.into() })
}

fn press(window: &Window, key: char) -> Result<(), InteractionError> {
    down(window, key)?;
    up(window, key)
}

impl SnapshotRuntime {
    /// Sends a window activation or deactivation event to Slint.
    ///
    /// Deactivation notifies the focused item and clears held modifiers.
    /// This does not activate another window or interact with the desktop.
    ///
    /// # Errors
    ///
    /// Fails for a foreign window or a dispatch failure.
    pub fn set_window_active(&self, window: &Window, active: bool) -> Result<(), InteractionError> {
        self.prepare_input(window)?;
        dispatch(window, WindowEvent::WindowActiveChanged(active))
    }

    /// Presses a character or [`Key`] without releasing it.
    ///
    /// # Errors
    ///
    /// Fails for a foreign window or a dispatch failure.
    pub fn key_down(&self, window: &Window, key: impl Into<char>) -> Result<(), InteractionError> {
        self.prepare_input(window)?;
        down(window, key.into())
    }

    /// Sends one auto-repeat event between [`Self::key_down`] and [`Self::key_up`].
    ///
    /// Slint receives a key press with `repeat` set to true. The caller controls
    /// the number of repeats and any manual clock advances between them.
    ///
    /// # Errors
    ///
    /// Fails for a foreign window or a dispatch failure.
    pub fn key_repeat(
        &self,
        window: &Window,
        key: impl Into<char>,
    ) -> Result<(), InteractionError> {
        self.prepare_input(window)?;
        let key = key.into();
        dispatch(window, WindowEvent::KeyPressRepeated { text: key.into() })
    }

    /// Releases a character or [`Key`] previously sent with [`Self::key_down`].
    ///
    /// # Errors
    ///
    /// Fails for a foreign window or a dispatch failure.
    pub fn key_up(&self, window: &Window, key: impl Into<char>) -> Result<(), InteractionError> {
        self.prepare_input(window)?;
        up(window, key.into())
    }

    /// Presses and releases a character or a special key such as [`Key::Return`].
    ///
    /// Use `press_key(window, Key::Tab)` to move focus forward and
    /// [`shortcut(window, &[Key::Shift], Key::Tab)`](Self::shortcut) to move
    /// backward, unless the focused control consumes the event.
    ///
    /// # Errors
    ///
    /// Fails for a foreign window or a dispatch failure.
    pub fn press_key(&self, window: &Window, key: impl Into<char>) -> Result<(), InteractionError> {
        self.prepare_input(window)?;
        press(window, key.into())
    }

    /// Sends a press and release for each Unicode scalar to the current focus.
    /// This does not simulate an OS input method or change focus.
    ///
    /// # Errors
    ///
    /// Fails for a foreign window or a dispatch failure.
    pub fn type_text(&self, window: &Window, text: &str) -> Result<(), InteractionError> {
        self.prepare_input(window)?;
        text.chars().try_for_each(|ch| press(window, ch))
    }

    /// Holds the supplied modifiers around one key press, then releases them
    /// in reverse order. Use [`Key::Control`], [`Key::Alt`], [`Key::Shift`] or
    /// [`Key::Meta`]. Supply the intended character including its case.
    ///
    /// # Errors
    ///
    /// Fails for duplicate or invalid modifiers, a foreign window or a dispatch failure.
    pub fn shortcut(
        &self,
        window: &Window,
        modifiers: &[Key],
        key: impl Into<char>,
    ) -> Result<(), InteractionError> {
        if modifiers.iter().enumerate().any(|(index, modifier)| {
            !matches!(modifier, Key::Control | Key::Alt | Key::Shift | Key::Meta)
                || modifiers[..index].contains(modifier)
        }) {
            return Err(InteractionError::InvalidModifiers);
        }
        self.prepare_input(window)?;
        let mut held = 0;
        let mut result = modifiers
            .iter()
            .try_for_each(|&modifier| {
                down(window, modifier.into())?;
                held += 1;
                Ok(())
            })
            .and_then(|()| press(window, key.into()));
        // Even if a dispatch failed, attempt to release all held modifiers.
        for &modifier in modifiers[..held].iter().rev() {
            result = result.and(up(window, modifier.into()));
        }
        result
    }
}
