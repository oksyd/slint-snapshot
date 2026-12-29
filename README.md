# slint-snapshot

[![Crates.io](https://img.shields.io/crates/v/slint-snapshot.svg)](https://crates.io/crates/slint-snapshot)
[![Documentation](https://docs.rs/slint-snapshot/badge.svg)](https://docs.rs/slint-snapshot)
[![CI](https://github.com/oksyd/slint-snapshot/actions/workflows/ci.yml/badge.svg)](https://github.com/oksyd/slint-snapshot/actions/workflows/ci.yml)

Render Slint components to RGBA or PNG, simulate input, and run visual
regression tests without a desktop session.

## Quick start

In a Rust project that already uses Slint, run
`cargo add --dev slint-snapshot --features testing` and create `tests/preview.rs`:

```rust
use slint::ComponentHandle;
use slint_snapshot::SnapshotRuntime;
use slint_snapshot::testing::{SnapshotAssertion, SnapshotMode};

slint::slint! {
    #[edition = "1.19"]
    export component Preview inherits Window { background: #202538; }
}

#[test]
fn preview() -> Result<(), Box<dyn std::error::Error>> {
    let runtime = SnapshotRuntime::new()?;
    let ui = Preview::new().expect("create preview");
    runtime.set_size(ui.window(), (320, 180), 1.0)?;

    let frame = runtime.render(ui.window())?;
    SnapshotAssertion::try_new("preview", frame)?
        .mode(SnapshotMode::from_env()?.unwrap_or_default())
        .assert_match();
    Ok(())
}
```

```sh
SLINT_SNAPSHOT_MODE=create-missing cargo test --test preview
cargo test --test preview
```

Review and commit `tests/snapshots/preview.png`. By default, tests verify it
without overwriting it.

Rendering and interaction need no optional features. Reuse one runtime per
process on a single thread. For [fonts and resources](https://docs.rs/slint-snapshot/latest/slint_snapshot/#fonts-and-resources),
embed assets or enable `system-fonts` (requires Fontconfig development files on Linux).
