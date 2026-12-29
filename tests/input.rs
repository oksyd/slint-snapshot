//! Verify Slint receives pointer buttons, repeated keys and focus changes.

use std::time::Duration;

use slint::ComponentHandle;
use slint::platform::{Key, PointerEventButton};
use slint_snapshot::SnapshotRuntime;
use slint_snapshot::interaction::InteractionError;
use slint_snapshot::runtime::ClockMode;

mod fixture {
    slint::slint! {
        #[edition = "1.19"]
        export component Input inherits Window {
            out property <string> buttons;
            out property <string> keys;
            out property <bool> first-focused: first.has-focus;
            out property <bool> second-focused: second.has-focus;
            in-out property <bool> shown: true;
            in property <bool> hide-on-press;
            out property <bool> held: area.pressed;

            area := TouchArea {
                accessible-role: button;
                accessible-id: "target";
                accessible-label: self.pressed ? "Holding" : "Press";
                visible: root.shown;
                y: 0px; height: 40px;
                pointer-event(e) => {
                    if root.hide-on-press && e.kind == PointerEventKind.down {
                        root.shown = false;
                    }
                    if (e.kind == PointerEventKind.down || e.kind == PointerEventKind.up) {
                        if (e.button == PointerEventButton.right) { root.buttons += "R"; }
                        if (e.button == PointerEventButton.middle) { root.buttons += "M"; }
                        root.buttons += e.kind == PointerEventKind.down ? "+" : "-";
                    }
                }
            }

            first := FocusScope {
                accessible-role: groupbox;
                accessible-id: "first";
                y: 40px; height: 40px;
                key-pressed(e) => {
                    if (e.text == "a") {
                        if (e.modifiers.shift) { root.keys += "shift"; }
                        root.keys += e.repeat ? "repeat" : "down";
                    }
                    reject
                }
                key-released(e) => {
                    if (e.text == "a") { root.keys += "up"; }
                    reject
                }
            }
            Rectangle {
                y: 80px; height: 40px;
                accessible-role: button;
                accessible-label: "Settings";
                second := FocusScope {}
            }
        }
    }
}

#[test]
fn pointer_buttons_and_keyboard_focus() -> Result<(), Box<dyn std::error::Error>> {
    let runtime = SnapshotRuntime::builder()
        .clock_mode(ClockMode::Manual)
        .build()?;
    let ui = fixture::Input::new().unwrap();
    let window = ui.window();
    runtime.set_size(window, (200, 120), 1.5)?;
    let target = runtime.find_by_id(window, "target")?;
    runtime.click_with_button(&target, PointerEventButton::Right)?;
    assert_eq!(ui.get_buttons(), "R+R-");
    runtime.press_with_button(&target, PointerEventButton::Middle)?;
    assert_eq!(ui.get_buttons(), "R+R-M+");
    runtime.release_with_button(&target, PointerEventButton::Middle)?;
    assert_eq!(ui.get_buttons(), "R+R-M+M-");
    pointer_lifecycle(&runtime, &ui)?;

    runtime.set_window_active(window, true)?;
    runtime.click(&runtime.find_by_id(window, "first")?)?;
    assert!(ui.get_first_focused());
    assert!(runtime.find_by_id(window, "first")?.has_focus());
    assert_eq!(runtime.focused_element(window)?.unwrap().id(), "first");
    runtime.press_key(window, Key::Tab)?;
    assert!(ui.get_second_focused());
    assert_eq!(
        runtime.focused_element(window)?.unwrap().accessible_name(),
        Some("Settings")
    );
    runtime.shortcut(window, &[Key::Shift], Key::Tab)?;
    assert!(ui.get_first_focused());

    runtime.key_down(window, Key::Shift)?;
    runtime.set_window_active(window, false)?;
    assert!(!ui.get_first_focused());
    assert!(runtime.focused_element(window)?.is_none());
    runtime.set_window_active(window, true)?;
    assert!(ui.get_first_focused());
    assert!(runtime.focused_element(window)?.is_some());
    runtime.key_down(window, 'a')?;
    runtime.key_repeat(window, 'a')?;
    runtime.key_repeat(window, 'a')?;
    runtime.key_up(window, 'a')?;
    assert_eq!(ui.get_keys(), "downrepeatrepeatup");
    assert_eq!(runtime.elapsed(), Duration::ZERO);
    Ok(())
}

fn pointer_lifecycle(
    runtime: &SnapshotRuntime,
    ui: &fixture::Input,
) -> Result<(), Box<dyn std::error::Error>> {
    let window = ui.window();
    let target = runtime.find_by_id(window, "target")?;
    let other = fixture::Input::new().unwrap();
    runtime.set_size(other.window(), (200, 120), 1.)?;
    let foreign = runtime.find_by_id(other.window(), "target")?;
    runtime.press(&target)?;
    assert!(matches!(
        runtime.release(&foreign),
        Err(InteractionError::PointerSequence { .. })
    ));
    assert_eq!(other.get_buttons(), "");
    assert!(matches!(
        runtime.press(&target),
        Err(InteractionError::PointerSequence { .. })
    ));
    assert!(matches!(
        runtime.release_with_button(&target, PointerEventButton::Right),
        Err(InteractionError::PointerSequence { .. })
    ));
    assert!(ui.get_held());
    ui.set_shown(false);
    assert!(matches!(
        runtime.release(&target),
        Err(InteractionError::NotInteractable { .. })
    ));
    assert!(!ui.get_held());
    ui.set_shown(true);
    ui.set_hide_on_press(true);
    assert!(matches!(
        runtime.click(&target),
        Err(InteractionError::NotInteractable { .. })
    ));
    assert!(!ui.get_held());
    ui.set_hide_on_press(false);
    ui.set_shown(true);
    runtime.press(&target)?;
    runtime.release(&runtime.find_by_id(window, "first")?)?;
    assert!(!ui.get_held());

    let labeled = runtime.find_by_label(window, "Press")?;
    runtime.press(&labeled)?;
    assert_eq!(runtime.find_by_label(window, "Holding")?.id(), "target");
    runtime.release(&labeled)?;
    assert!(!ui.get_held());
    Ok(())
}
