//! End-to-end tests against compiled components, without a desktop backend.

use std::time::Duration;

use slint::platform::Key;
use slint::{ComponentHandle, LogicalPosition};
use slint_snapshot::SnapshotRuntime;
use slint_snapshot::interaction::{Bounds, InteractionError, NotInteractableReason};
use slint_snapshot::runtime::ClockMode;

mod fixtures {
    slint::slint! {
        #[edition = "1.19"]
        export component Controls inherits Window {
            in property <bool> active: true;
            in property <bool> shown: true;
            in property <bool> mounted: true;
            in property <length> offset: 0px;
            out property <int> clicks;
            out property <int> doubles;
            out property <bool> pressed: area.pressed;
            out property <bool> hovered: area.has-hover;
            background: clicks > 0 ? #00ff00 : #ff0000;

            Rectangle {
                x: 10px; y: 20px; width: 120px; height: 70px;
                area := TouchArea {
                    accessible-role: button;
                    accessible-id: "settings";
                    enabled: root.active;
                    visible: root.shown;
                    x: 8px + root.offset; y: 4px; width: 40px; height: 20px;
                    clicked => { root.clicks += 1; }
                    double-clicked => { root.doubles += 1; }
                }
            }
            if mounted: TouchArea {
                accessible-role: button;
                accessible-id: "dynamic";
                x: 0px; y: 0px; width: 10px; height: 10px;
            }
            for i in 2: Rectangle {
                accessible-role: button;
                accessible-id: "duplicate";
                width: 1px; height: 1px;
            }
            HorizontalLayout {
                x: 100px; y: 100px; width: 100px; height: 40px;
                padding: 4px;
                Rectangle {
                    accessible-role: button;
                    accessible-id: "custom";
                    accessible-enabled: root.active;
                }
            }
        }

        export component Scrolling inherits Window {
            out property <int> clicks;
            Rectangle {
                x: 10px; y: 20px; width: 150px; height: 120px;
                Flickable {
                    accessible-role: list;
                    accessible-id: "list";
                    x: 5px; y: 8px; width: 100px; height: 80px;
                    content-width: 300px; content-height: 240px;
                    TouchArea {
                        accessible-role: button;
                        accessible-id: "row";
                        x: 110px; y: 100px; width: 40px; height: 20px;
                        clicked => { root.clicks += 1; }
                    }
                }
            }
        }

        export component Editor inherits Window {
            out property <string> query: input.text;
            out property <bool> submitted;
            input := TextInput {
                accessible-id: "search";
                x: 0px; y: 0px; width: 160px; height: 30px;
                single-line: true;
                accepted => { root.submitted = true; }
            }
        }

        export component Keyboard inherits Window {
            out property <bool> shortcut;
            out property <bool> released;
            out property <bool> plain;
            out property <string> typed;
            out property <bool> submitted;
            shortcuts := FocusScope {
                accessible-id: "shortcuts";
                accessible-role: groupbox;
                focus-on-click: true;
                key-pressed(e) => {
                    if (e.text == Key.Return) { root.submitted = true; }
                    else { root.typed += e.text; }
                    if (e.text == "s" && e.modifiers.control && e.modifiers.shift) {
                        root.shortcut = true;
                    }
                    if (e.text == "q" && !e.modifiers.control && !e.modifiers.shift) {
                        root.plain = true;
                    }
                    accept
                }
                key-released(e) => {
                    if (e.text == "q") { root.released = true; }
                    accept
                }
            }
        }

        export component Transfers inherits Window {
            in property <data-transfer> payload;
            in property <bool> replace;
            in property <bool> evade;
            property <bool> shifted;
            out property <bool> dragging: source.dragging;
            out property <bool> misdelivered;
            out property <bool> received;
            source := DragArea {
                accessible-role: button; accessible-id: "source";
                x: 0px; y: 0px; width: 40px; height: 40px;
                data: root.payload;
                allow-copy: true;
            }
            if source.dragging: DropArea {
                accessible-role: button;
                accessible-id: root.replace ? "target" : "decoy";
                x: 120px; y: 40px; width: 40px; height: 40px;
                can-drop(e) => { DragAction.copy }
                dropped(e) => {
                    root.misdelivered = true;
                    DragAction.copy
                }
            }
            if !root.replace || !source.dragging: DropArea {
                accessible-role: button; accessible-id: "target";
                x: !source.dragging ? 120px : root.shifted ? 60px : 180px;
                y: 40px; width: 40px; height: 40px;
                can-drop(e) => {
                    if root.evade { root.shifted = !root.shifted; }
                    DragAction.copy
                }
                dropped(e) => {
                    root.received = true;
                    DragAction.copy
                }
            }
        }
    }
}

use fixtures::{Controls, Keyboard, Scrolling, Transfers};

type TestResult = Result<(), Box<dyn std::error::Error>>;

// Slint installs one platform per process. All scenarios share the same thread.
#[test]
fn headless_interaction() -> TestResult {
    let runtime = SnapshotRuntime::builder()
        .clock_mode(ClockMode::Manual)
        .build()?;
    pointer(&runtime)?;
    query_errors(&runtime)?;
    scrolling(&runtime)?;
    keyboard(&runtime)?;
    drag_and_drop(&runtime)?;
    Ok(())
}

fn pointer(runtime: &SnapshotRuntime) -> TestResult {
    let ui = Controls::new().unwrap();
    let window = ui.window();
    for scale in [1.0, 1.25, 2.0] {
        runtime.set_size(window, (240, 160), scale)?;
        let button = runtime.find_by_id(window, "settings")?;
        assert_eq!(
            button.bounds(),
            Bounds {
                x: 18.,
                y: 24.,
                width: 40.,
                height: 20.
            }
        );
        assert_eq!(button.center(), LogicalPosition::new(38., 34.));
        assert!(button.is_visible() && button.is_enabled());
        runtime.hover(&button)?;
        assert!(ui.get_hovered());
        runtime.move_pointer(window, LogicalPosition::new(150., 80.))?;
        assert!(!ui.get_hovered());
    }
    let button = runtime.find_by_id(window, "settings")?;
    assert_eq!(&runtime.render(window)?.rgba8()[..4], &[255, 0, 0, 255]);
    runtime.double_click(&button)?;
    assert_eq!(ui.get_clicks(), 2);
    assert_eq!(ui.get_doubles(), 1);
    let frame = runtime.render(window)?;
    assert_eq!(frame.dimensions(), (480, 320));
    assert_eq!(&frame.rgba8()[..4], &[0, 255, 0, 255]);
    assert_eq!(runtime.elapsed(), Duration::ZERO);

    let weak = ui.as_weak();
    slint::Timer::single_shot(Duration::from_millis(200), move || {
        weak.unwrap().set_offset(60.);
    });
    runtime.advance_time(Duration::from_millis(200))?;
    runtime.press(&button)?;
    assert!(ui.get_pressed());
    assert_eq!(
        runtime.find_by_id(window, "settings")?.center(),
        LogicalPosition::new(98., 34.)
    );
    runtime.release(&button)?;
    assert!(!ui.get_pressed());
    assert_eq!(ui.get_clicks(), 3);
    Ok(())
}

fn query_errors(runtime: &SnapshotRuntime) -> TestResult {
    let ui = Controls::new().unwrap();
    let window = ui.window();
    runtime.set_size(window, (240, 160), 1.25)?;
    let button = runtime.find_by_id(window, "settings")?;
    let custom = runtime.find_by_id(window, "custom")?;
    assert_eq!(custom.center(), LogicalPosition::new(150., 120.));
    assert!(custom.is_enabled());
    ui.set_active(false);
    assert!(!runtime.find_by_id(window, "custom")?.is_enabled());
    assert!(!runtime.find_by_id(window, "settings")?.is_enabled());
    assert!(matches!(
        runtime.click(&button),
        Err(InteractionError::NotInteractable {
            reason: NotInteractableReason::Disabled,
            ..
        })
    ));
    ui.set_active(true);
    ui.set_shown(false);
    assert!(!runtime.find_by_id(window, "settings")?.is_visible());
    assert!(matches!(
        runtime.click(&button),
        Err(InteractionError::NotInteractable {
            reason: NotInteractableReason::Hidden,
            ..
        })
    ));
    assert_eq!(ui.get_clicks(), 0);

    assert!(matches!(
        runtime.move_pointer(window, LogicalPosition::new(f32::NAN, 0.)),
        Err(InteractionError::InvalidCoordinates)
    ));
    assert!(matches!(
        runtime.scroll(&custom, 0., f32::INFINITY),
        Err(InteractionError::InvalidCoordinates)
    ));
    assert!(matches!(
        runtime.find_by_id(window, "absent"),
        Err(InteractionError::Missing(_))
    ));
    assert!(matches!(
        runtime.find_by_id(window, "duplicate"),
        Err(InteractionError::Ambiguous(_))
    ));
    let old = runtime.find_by_id(window, "dynamic")?;
    runtime.press(&old)?;
    ui.set_mounted(false);
    assert!(matches!(
        runtime.release(&old),
        Err(InteractionError::Stale(_))
    ));
    assert!(matches!(
        runtime.click(&old),
        Err(InteractionError::Stale(_))
    ));
    ui.set_mounted(true);
    let fresh = runtime.find_by_id(window, "dynamic")?;
    assert!(fresh.is_visible());
    runtime.click(&fresh)?;
    assert!(matches!(
        runtime.click(&old),
        Err(InteractionError::Stale(_))
    ));
    drop(ui);
    assert!(matches!(
        runtime.click(&button),
        Err(InteractionError::Stale(_))
    ));
    Ok(())
}

fn scrolling(runtime: &SnapshotRuntime) -> TestResult {
    let ui = Scrolling::new().unwrap();
    let window = ui.window();
    runtime.set_size(window, (240, 160), 1.5)?;
    let list = runtime.find_by_id(window, "list")?;
    let row = runtime.find_by_id(window, "row")?;
    assert!(!row.is_visible());
    assert_eq!(row.center(), LogicalPosition::new(145., 138.));
    runtime.scroll(&list, -20., -25.)?;
    let moved = runtime.find_by_id(window, "row")?;
    assert_eq!(moved.center(), LogicalPosition::new(125., 113.));
    assert!(moved.is_visible());
    // The full center is beyond the viewport. Only a 10x5 corner is visible.
    runtime.click(&row)?;
    assert_eq!(ui.get_clicks(), 1);
    Ok(())
}

fn keyboard(runtime: &SnapshotRuntime) -> TestResult {
    let ui = Keyboard::new().unwrap();
    let window = ui.window();
    runtime.set_size(window, (240, 160), 1.0)?;
    runtime.click(&runtime.find_by_id(window, "shortcuts")?)?;
    runtime.type_text(window, "Firefox界")?;
    assert_eq!(ui.get_typed(), "Firefox界");
    runtime.press_key(window, Key::Return)?;
    assert!(ui.get_submitted());
    assert!(matches!(
        runtime.shortcut(window, &[Key::Shift, Key::Tab], 's'),
        Err(InteractionError::InvalidModifiers)
    ));
    runtime.shortcut(window, &[Key::Control, Key::Shift], 's')?;
    assert!(ui.get_shortcut());
    runtime.key_down(window, 'q')?;
    assert!(ui.get_plain());
    assert!(!ui.get_released());
    runtime.key_up(window, 'q')?;
    assert!(ui.get_released());
    // TextInput measures glyphs on click. Inline components have no embedded font.
    #[cfg(feature = "system-fonts")]
    {
        let editor = fixtures::Editor::new().unwrap();
        let window = editor.window();
        runtime.set_size(window, (240, 160), 1.0)?;
        runtime.click(&runtime.find_by_id(window, "search")?)?;
        runtime.type_text(window, "Firefox")?;
        assert_eq!(editor.get_query(), "Firefox");
        runtime.press_key(window, Key::Return)?;
        assert!(editor.get_submitted());
    }
    Ok(())
}

fn drag_and_drop(runtime: &SnapshotRuntime) -> TestResult {
    let ui = Transfers::new().unwrap();
    let other = Transfers::new().unwrap();
    ui.set_payload(slint::SharedString::from("payload").into());
    runtime.set_size(ui.window(), (240, 160), 1.5)?;
    runtime.set_size(other.window(), (240, 160), 1.0)?;
    let source = runtime.find_by_id(ui.window(), "source")?;
    let foreign = runtime.find_by_id(other.window(), "target")?;
    assert!(matches!(
        runtime.drag_and_drop(&source, &foreign),
        Err(InteractionError::DifferentWindows)
    ));
    let target = runtime.find_by_id(ui.window(), "target")?;
    // As dragging begins, a replacement reuses both the ID and the old position.
    ui.set_replace(true);
    assert!(matches!(
        runtime.drag_and_drop(&source, &target),
        Err(InteractionError::Stale(_))
    ));
    assert!(!ui.get_dragging());
    assert!(!ui.get_received() && !ui.get_misdelivered());

    // A moving target that repeatedly changes position on entry must cancel.
    ui.set_replace(false);
    let target = runtime.find_by_id(ui.window(), "target")?;
    ui.set_evade(true);
    assert!(matches!(
        runtime.drag_and_drop(&source, &target),
        Err(InteractionError::MovingTarget(_))
    ));
    assert!(!ui.get_dragging());
    assert!(!ui.get_received() && !ui.get_misdelivered());

    // With the original item still present, follow it to its new position.
    ui.set_evade(false);
    runtime.drag_and_drop(&source, &target)?;
    assert!(ui.get_received());
    assert!(!ui.get_dragging() && !ui.get_misdelivered());
    assert!(!other.get_received());
    Ok(())
}
