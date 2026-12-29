//! Repeatable hot-path measurements. Run in isolation with
//! `cargo test --release --test performance -- --ignored --nocapture`.

use std::hint::black_box;
use std::time::{Duration, Instant};

use slint::ComponentHandle;
use slint_snapshot::SnapshotRuntime;
use slint_snapshot::comparison::{ComparisonPolicy, RgbaView, compare};
use slint_snapshot::runtime::ClockMode;

mod fixtures {
    slint::slint! {
        #[edition = "1.19"]
        export component Grid inherits Window {
            in property <int> cells;
            in property <bool> alternate;
            background: alternate ? #ffaa00 : #0055ff;
            out property <int> clicks;
            for i in root.cells: Rectangle {
                accessible-role: list-item;
                accessible-id: "cell-" + i;
                x: mod(i, 100) * 8px;
                y: 40px + floor(i / 100) * 8px;
                width: 8px; height: 8px;
                background: #888;
            }
            TouchArea {
                accessible-role: button;
                accessible-id: "action";
                x: 0; y: 0; width: 80px; height: 40px;
                clicked => { root.clicks += 1; }
            }
        }
    }
}

fn measure<T>(label: &str, mut run: impl FnMut() -> T) {
    black_box(run()); // Exclude first render and lazy component setup.
    let mut batch = |count| {
        let start = Instant::now();
        for _ in 0..count {
            black_box(run());
        }
        start.elapsed()
    };
    let mut count = 1;
    while batch(count) < Duration::from_millis(10) && count < 1 << 18 {
        count *= 2;
    }
    let mut samples = std::array::from_fn::<_, 9, _>(|_| batch(count) / count);
    samples.sort_unstable();
    println!("{label}: {:?}/op (median of 9 × {count})", samples[4]);
}

#[test]
#[ignore = "release-mode microbenchmarks"]
fn hot_paths() -> Result<(), Box<dyn std::error::Error>> {
    let runtime = SnapshotRuntime::builder()
        .clock_mode(ClockMode::Manual)
        .build()?;
    let ui = fixtures::Grid::new().unwrap();
    let window = ui.window();
    runtime.set_size(window, (800, 480), 1.)?;
    for cells in [0, 1000, 5000] {
        ui.set_cells(cells);
        let action = runtime.find_by_id(window, "action")?;
        let before = ui.get_clicks();
        println!("grid: {cells} cells");
        measure("click handle", || runtime.click(&action).unwrap());
        assert!(ui.get_clicks() > before);
        measure("find by id", || {
            runtime.find_by_id(window, "action").unwrap()
        });
        measure("inspect layout", || runtime.inspect_layout(window).unwrap());
        measure("render unchanged", || runtime.render(window).unwrap());
        let reference = runtime.render(window)?;
        measure("render + compare unchanged", || {
            let frame = runtime.render(window).unwrap();
            compare(
                (&reference).into(),
                (&frame).into(),
                ComparisonPolicy::Exact,
            )
        });
        measure("render changed", || {
            ui.set_alternate(!ui.get_alternate());
            let frame = runtime.render(window).unwrap();
            assert_eq!(frame.rgba8()[0], if ui.get_alternate() { 255 } else { 0 });
            frame
        });
    }
    let pixels = vec![128; 1920 * 1080 * 4];
    let mut other = pixels.clone();
    let expected = RgbaView::new(1920, 1080, &pixels)?;
    for case in ["equal", "one pixel", "all pixels"] {
        match case {
            "one pixel" => other[pixels.len() / 2] = 0,
            "all pixels" => other.fill(0),
            _ => {}
        }
        let actual = RgbaView::new(1920, 1080, &other)?;
        measure(&format!("1080p {case}"), || {
            compare(
                black_box(expected),
                black_box(actual),
                ComparisonPolicy::Exact,
            )
        });
    }
    Ok(())
}
