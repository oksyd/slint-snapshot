//! Consecutive renders at the same clock tick must reflect live window state.

use slint::{Color, ComponentHandle};
use slint_snapshot::SnapshotRuntime;
use slint_snapshot::runtime::ClockMode;

mod fixture {
    slint::slint! {
        #[edition = "1.19"]
        export component Strip inherits Window {
            in property <color> fill: #ff0000;
            in property <bool> show-marker;
            in property <int> count;
            background: #000000;
            public function brighten() { root.background = #ffffff; }

            Rectangle { x: 0px; width: 1px; background: root.fill; }
            if root.show-marker: Rectangle { x: 1px; width: 1px; background: #0000ff; }
            for i in root.count: Rectangle {
                x: (2 + i) * 1px; width: 1px; background: #00ff00;
            }
        }
    }
}

#[test]
fn redraws_without_advancing_time_or_changing_physical_size() {
    const BLACK: [u8; 4] = [0, 0, 0, 255];
    const WHITE: [u8; 4] = [255; 4];
    const RED: [u8; 4] = [255, 0, 0, 255];
    const GREEN: [u8; 4] = [0, 255, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 255, 255];
    let runtime = SnapshotRuntime::builder()
        .clock_mode(ClockMode::Manual)
        .build()
        .unwrap();
    let first = fixture::Strip::new().unwrap();
    let second = fixture::Strip::new().unwrap();
    for ui in [&first, &second] {
        runtime.set_size(ui.window(), (6, 2), 1.).unwrap();
    }
    let check = |ui: &fixture::Strip, row: [[u8; 4]; 6]| {
        let frame = runtime.render(ui.window()).unwrap();
        assert_eq!(frame.dimensions(), (6, 2));
        assert_eq!(frame.rgba8().as_chunks::<4>().0, row.repeat(2));
    };
    let initial = [RED, BLACK, BLACK, BLACK, BLACK, BLACK];
    let original = runtime.render(first.window()).unwrap();
    let idle = runtime.render(first.window()).unwrap();
    assert!(std::ptr::eq(original.rgba8(), idle.rgba8()));
    first.window().request_redraw();
    let forced = runtime.render(first.window()).unwrap();
    assert!(!std::ptr::eq(original.rgba8(), forced.rgba8()));
    assert_eq!(original.rgba8(), forced.rgba8());
    first.invoke_brighten();
    check(&first, [RED, WHITE, WHITE, WHITE, WHITE, WHITE]);
    first.set_fill(Color::from_rgb_u8(0, 255, 0));
    check(&first, [GREEN, WHITE, WHITE, WHITE, WHITE, WHITE]);
    first.set_show_marker(true);
    check(&first, [GREEN, BLUE, WHITE, WHITE, WHITE, WHITE]);
    first.set_count(3);
    check(&first, [GREEN, BLUE, GREEN, GREEN, GREEN, WHITE]);
    first.set_count(1);
    check(&first, [GREEN, BLUE, GREEN, WHITE, WHITE, WHITE]);
    first.set_show_marker(false);
    check(&first, [GREEN, WHITE, GREEN, WHITE, WHITE, WHITE]);

    runtime.set_size(first.window(), (3, 1), 2.).unwrap();
    check(&first, [GREEN, GREEN, WHITE, WHITE, GREEN, GREEN]);
    check(&second, initial);
    first.set_count(0);
    check(&second, initial);
    check(&first, [GREEN, GREEN, WHITE, WHITE, WHITE, WHITE]);
    assert_eq!(original.rgba8().as_chunks::<4>().0, initial.repeat(2));
}
