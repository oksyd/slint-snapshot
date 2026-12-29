//! End-to-end manual-clock waits on a single headless Slint platform.

use std::time::Duration;

use slint::{ComponentHandle, Timer, TimerMode};
use slint_snapshot::SnapshotRuntime;
use slint_snapshot::runtime::{ClockMode, RuntimeError};
use slint_snapshot::wait::WaitError;

mod fixture {
    slint::slint! {
        #[edition = "1.19"]
        export component Card inherits Window {
            in property <bool> ready;
            in property <bool> fade;
            background: root.ready ? #00ff00 : #ff0000;
            Rectangle {
                background: #0000ff;
                opacity: root.fade ? 1 : 0;
                animate opacity { delay: 80ms; duration: 80ms; }
            }
        }
    }
}

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn deterministic_waits() -> TestResult {
    let runtime = SnapshotRuntime::builder()
        .clock_mode(ClockMode::Manual)
        .build()?;
    let ui = fixture::Card::new().unwrap();
    runtime.set_size(ui.window(), (8, 8), 1.)?;
    conditions(&runtime, &ui)?;
    timer_scheduling(&runtime, &ui)?;
    frames(&runtime, &ui)?;
    drop(ui);
    let near_limit = Duration::from_nanos(u64::MAX - 1);
    runtime.advance_time(near_limit.checked_sub(runtime.elapsed()).unwrap())?;
    assert!(matches!(
        runtime.wait_until(Duration::from_nanos(2), || false),
        Err(WaitError::Runtime(RuntimeError::ClockOverflow { .. }))
    ));
    assert_eq!(runtime.elapsed(), near_limit);
    Ok(())
}

fn conditions(runtime: &SnapshotRuntime, ui: &fixture::Card) -> TestResult {
    runtime.wait_until(Duration::ZERO, || true)?;
    assert_eq!(runtime.elapsed(), Duration::ZERO);
    assert!(matches!(
        runtime.wait_until(Duration::MAX, || false),
        Err(WaitError::TimeoutTooLong { .. })
    ));
    let mut attempts = Vec::new();
    let timeout = Duration::from_micros(16_001);
    let result = runtime.wait_until(timeout, || {
        attempts.push(runtime.elapsed());
        false
    });
    assert!(matches!(
        result,
        Err(WaitError::Timeout {
            attempts: 3,
            last_frame: None,
            ..
        })
    ));
    assert_eq!(
        attempts,
        [Duration::ZERO, Duration::from_millis(16), timeout]
    );

    let delay = Duration::from_millis(37);
    let weak = ui.as_weak();
    Timer::single_shot(delay, move || weak.unwrap().set_ready(true));
    runtime.wait_until(delay, || ui.get_ready())?;
    assert_eq!(runtime.elapsed(), timeout + delay);
    Ok(())
}

fn timer_scheduling(runtime: &SnapshotRuntime, ui: &fixture::Card) -> TestResult {
    let start = runtime.elapsed();
    ui.set_ready(false);
    let weak = ui.as_weak();
    let delay = Duration::from_millis(5);
    Timer::single_shot(delay, move || {
        Timer::single_shot(delay, move || weak.unwrap().set_ready(true));
    });
    runtime.wait_until(delay * 2, || ui.get_ready())?;
    assert_eq!(runtime.elapsed(), start + delay * 2);

    for period in [Duration::ZERO, Duration::from_nanos(1)] {
        let timer = Timer::default();
        timer.start(TimerMode::Repeated, period, || {});
        let start = runtime.elapsed();
        let timeout = Duration::from_micros(2_001);
        assert!(matches!(
            runtime.wait_until(timeout, || false),
            Err(WaitError::Timeout { attempts: 4, .. })
        ));
        assert_eq!(runtime.elapsed(), start + timeout);
    }
    Ok(())
}

fn frames(runtime: &SnapshotRuntime, ui: &fixture::Card) -> TestResult {
    let window = ui.window();
    let start = runtime.elapsed();
    let error = runtime
        .render_until_stable(window, Duration::ZERO)
        .unwrap_err();
    let WaitError::Timeout {
        attempts: 1,
        last_frame: Some(frame),
        ..
    } = error
    else {
        panic!("expected a single sample on timeout")
    };
    assert_eq!(&frame.rgba8()[..4], &[0, 255, 0, 255]);
    assert_eq!(runtime.elapsed(), start);

    // A timer in a second window neither blocks nor accelerates stable samples.
    let other = fixture::Card::new().unwrap();
    let weak = other.as_weak();
    let timer = Timer::default();
    timer.start(TimerMode::Repeated, Duration::from_millis(1), move || {
        weak.unwrap().set_ready(true);
    });
    let weak = ui.as_weak();
    Timer::single_shot(Duration::from_millis(64), move || {
        weak.unwrap().set_ready(false);
    });
    let frame = runtime.render_until_stable(window, Duration::from_millis(96))?;
    assert_eq!(&frame.rgba8()[..4], &[0, 255, 0, 255]);
    assert!(other.get_ready());
    assert_eq!(runtime.elapsed(), start + Duration::from_millis(32));
    timer.stop();

    // If the test expects a delayed update, wait for it explicitly.
    runtime.wait_until(Duration::from_millis(32), || !ui.get_ready())?;
    let frame = runtime.render_until_stable(window, Duration::from_millis(96))?;
    assert_eq!(&frame.rgba8()[..4], &[255, 0, 0, 255]);
    assert_eq!(runtime.elapsed(), start + Duration::from_millis(96));

    // A timer at the deadline changes the final sample, not the prior one.
    let timeout = Duration::from_millis(17);
    let weak = ui.as_weak();
    Timer::single_shot(timeout, move || weak.unwrap().set_ready(true));
    let error = runtime.render_until_stable(window, timeout).unwrap_err();
    assert!(format!("{error:?}").contains("8x8"));
    let WaitError::Timeout {
        attempts: 3,
        last_frame: Some(frame),
        ..
    } = error
    else {
        panic!("expected the last frame at the deadline")
    };
    assert_eq!(&frame.rgba8()[..4], &[0, 255, 0, 255]);
    assert_eq!(
        runtime.elapsed(),
        start + Duration::from_millis(96) + timeout
    );

    ui.set_fade(true);
    let frame = runtime.render_until_stable(window, Duration::from_millis(300))?;
    assert_eq!(&frame.rgba8()[..4], &[0, 0, 255, 255]);

    let empty = fixture::Card::new().unwrap();
    assert!(matches!(
        runtime.render_until_stable(empty.window(), Duration::ZERO),
        Err(WaitError::Runtime(RuntimeError::EmptyPhysicalSize { .. }))
    ));
    Ok(())
}
