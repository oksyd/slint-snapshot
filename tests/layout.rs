//! Query real accessibility properties and measure clipped window content.

use slint::ComponentHandle;
use slint_snapshot::SnapshotRuntime;
use slint_snapshot::frame::PixelRect;
use slint_snapshot::interaction::{Bounds, Element, InteractionError, Role, Selector};

mod fixtures {
    slint::slint! {
        #[edition = "1.19"]
        export component Panel inherits Window {
            out property <int> clicked: -1;
            in property <bool> mounted: true;
            in property <bool> duplicate;
            in property <string> logo-id: "logo";
            Rectangle {
                x: 10px; y: 10px; width: 50px; height: 40px; clip: true;
                Rectangle {
                    x: 31px; y: 5px; width: 40px; height: 30px;
                    background: #ff0000;
                    accessible-role: checkbox;
                    accessible-label: "通知";
                    accessible-id: "alerts";
                    accessible-checked: true;
                    accessible-enabled: false;
                }
            }
            Rectangle {
                x: 55px; y: 15px; width: 10px; height: 5px;
                accessible-role: image;
                accessible-id: root.logo-id;
            }
            for i in 2: TouchArea {
                x: i * 40px; y: 60px; width: 40px; height: 30px;
                accessible-role: list-item;
                accessible-label: "row";
                accessible-item-selected: i == 1;
                clicked => { root.clicked = i; }
            }
            if mounted: TouchArea {
                x: 100px; width: 40px; height: 30px;
                accessible-role: button;
                accessible-label: "Settings";
                clicked => { root.clicked = 2; }
            }
            if duplicate: TouchArea {
                x: 150px; width: 40px; height: 30px;
                accessible-role: button;
                accessible-label: "Settings";
                clicked => { root.clicked = 3; }
            }
        }

        export component Typography inherits Window {
            Rectangle {
                accessible-role: button;
                accessible-id: "clipped-caption";
                clip: true;
                x: 0; y: 40px; width: 24px; height: 40px;
                Text {
                    accessible-role: none;
                    x: 0; y: 0; width: 200px; height: 40px; font-size: 16px;
                    text: "Speichern";
                }
            }
            Rectangle {
                accessible-role: button;
                accessible-id: "clipped-padding";
                clip: true;
                x: 0; y: 80px; width: 120px; height: 40px;
                Text {
                    accessible-role: none;
                    x: 0; y: 0; width: 200px; height: 40px; font-size: 16px;
                    text: "OK";
                }
            }
            Rectangle {
                accessible-role: button;
                accessible-id: "save";
                width: 80px; height: 30px;
                Text {
                    accessible-role: none;
                    width: 24px; height: 30px; font-size: 16px;
                    text: "Speichern";
                }
            }
            Text {
                accessible-id: "too-long";
                width: 24px; height: 30px; font-size: 16px;
                text: "Datenschutzeinstellungen";
            }
            Text {
                accessible-id: "abbreviated";
                width: 24px; height: 30px; font-size: 16px;
                text: "Datenschutzeinstellungen";
                overflow: elide;
            }
            Text {
                accessible-id: "fits";
                width: 200px; height: 30px; font-size: 16px;
                text: "OK";
            }
        }
    }
}

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn element_capture_preserves_the_original_error() {
    use slint_snapshot::frame::InvalidRegion;
    use slint_snapshot::runtime::RuntimeError;
    use std::error::Error;

    let render = InteractionError::Render(RuntimeError::UnknownWindow);
    assert!(render.source().unwrap().is::<RuntimeError>());
    let invalid = InvalidRegion {
        region: PixelRect::new(2, 3, 1, 1),
        frame_size: (2, 2),
    };
    let crop = InteractionError::Crop(invalid);
    assert_eq!(crop.source().unwrap().downcast_ref(), Some(&invalid));
}

#[test]
fn inspect_controls() -> TestResult {
    let runtime = SnapshotRuntime::new()?;
    assert!(matches!(
        runtime.wait_until(std::time::Duration::ZERO, || true),
        Err(slint_snapshot::wait::WaitError::Runtime(
            slint_snapshot::runtime::RuntimeError::ManualClockRequired
        ))
    ));
    let ui = fixtures::Panel::new().unwrap();
    runtime.set_size(ui.window(), (200, 120), 1.25)?;
    geometry(&runtime, ui.window())?;
    queries(&runtime, &ui)?;
    #[cfg(feature = "system-fonts")]
    typography(&runtime)?;
    Ok(())
}

fn geometry(runtime: &SnapshotRuntime, window: &slint::Window) -> TestResult {
    let checkbox = runtime.find_by_label(window, "通知")?;
    assert_eq!(checkbox.role(), Role::Checkbox);
    assert!(checkbox.is_checked());
    assert!(!checkbox.is_enabled());
    assert!(!checkbox.is_fully_visible());
    assert_eq!(
        checkbox.visible_bounds(),
        Some(Bounds {
            x: 41.,
            y: 15.,
            width: 19.,
            height: 30.
        })
    );
    let logo = runtime.find_by_role(window, Role::Image)?;
    assert!(logo.is_fully_visible());
    assert_eq!(
        checkbox.overlap(&logo),
        Some(Bounds {
            x: 55.,
            y: 15.,
            width: 5.,
            height: 5.
        })
    );
    let frame = runtime.render_element(&checkbox)?;
    assert_eq!(frame.dimensions(), (24, 39));
    assert!(frame.rgba8().as_chunks::<4>().0.contains(&[255, 0, 0, 255]));

    let report = runtime.inspect_layout(window)?;
    assert!(report.elements().iter().any(|item| item.id() == "alerts"));
    let region = PixelRect::new(52, 20, 1, 1);
    let candidates: Vec<_> = report.elements_in(region).map(Element::id).collect();
    assert_eq!(candidates, ["alerts"]);
    assert_eq!(report.elements_in(PixelRect::new(75, 40, 1, 1)).count(), 0);
    assert_eq!(report.clipped().len(), 1);
    assert_eq!(report.clipped().next().unwrap().id(), "alerts");
    report
        .allow_clipping("alerts")
        .assert_no_unexpected_clipping();
    Ok(())
}

fn queries(runtime: &SnapshotRuntime, ui: &fixtures::Panel) -> TestResult {
    let window = ui.window();
    assert!(matches!(
        runtime.find_by_label(window, "row"),
        Err(InteractionError::Ambiguous(Selector::Label(label))) if label == "row"
    ));
    assert!(matches!(
        runtime.find_by_role(window, Role::ListItem),
        Err(InteractionError::Ambiguous(Selector::Role(Role::ListItem)))
    ));
    assert!(matches!(
        runtime.find_by_label(window, ""),
        Err(InteractionError::Missing(Selector::Label(label))) if label.is_empty()
    ));
    assert!(
        runtime
            .find_all_by_role(window, Role::TextInput)?
            .is_empty()
    );
    let rows = runtime.find_all_by_role(window, Role::ListItem)?;
    assert_eq!(rows.len(), 2);
    assert!(rows[0].overlap(&rows[1]).is_none());
    let selected = rows.iter().find(|r| r.is_selected()).unwrap();
    runtime.click(selected)?;
    assert_eq!(ui.get_clicked(), 1);
    let settings = runtime.find_by_label(window, "Settings")?;
    assert_eq!(settings.id(), "");
    let by_role = runtime.find_by_role(window, Role::Button)?;
    ui.set_duplicate(true);
    assert!(matches!(
        runtime.find_by_label(window, "Settings"),
        Err(InteractionError::Ambiguous(Selector::Label(_)))
    ));
    runtime.click(&settings)?;
    assert_eq!(ui.get_clicked(), 2);
    runtime.click(&by_role)?;
    assert_eq!(ui.get_clicked(), 2);
    ui.set_mounted(false);
    assert!(matches!(
        runtime.click(&settings),
        Err(InteractionError::Stale(_))
    ));
    ui.set_mounted(true);
    assert!(matches!(
        runtime.render_element(&settings),
        Err(InteractionError::Stale(_))
    ));

    let logo = runtime.find_by_id(window, "logo")?;
    ui.set_logo_id("changed".into());
    assert!(matches!(
        runtime.render_element(&logo),
        Err(InteractionError::Stale(Selector::Id(id))) if id == "logo"
    ));
    Ok(())
}

#[cfg(feature = "system-fonts")]
fn typography(runtime: &SnapshotRuntime) -> TestResult {
    let text = fixtures::Typography::new().unwrap();
    runtime.set_size(text.window(), (240, 120), 1.5)?;
    let report = runtime.inspect_layout(text.window())?;
    let mut ids: Vec<_> = report.text_overflows().map(Element::id).collect();
    ids.sort_unstable();
    assert_eq!(ids, ["save", "too-long"]);
    assert_eq!(
        report.clipped().map(Element::id).collect::<Vec<_>>(),
        ["clipped-caption"]
    );
    let report = report.allow_clipping("clipped-caption");
    report.assert_no_unexpected_clipping();
    report
        .allow_text_overflow("too-long")
        .allow_text_overflow("save")
        .assert_no_text_overflow();
    Ok(())
}
