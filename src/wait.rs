//! Deterministic waits for a [manual clock](ClockMode::Manual).
//!
//! ```
//! use std::time::Duration;
//! use slint_snapshot::{SnapshotRuntime, runtime::ClockMode};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let runtime = SnapshotRuntime::builder().clock_mode(ClockMode::Manual).build()?;
//! let deadline = Duration::from_millis(50);
//! runtime.wait_until(deadline, || runtime.elapsed() >= deadline)?;
//! assert_eq!(runtime.elapsed(), deadline);
//! # Ok(())
//! # }
//! ```

use std::fmt;
use std::time::Duration;

use slint::platform::{duration_until_next_timer_update, update_timers_and_animations};

use crate::runtime::{ClockMode, RuntimeError, checked_clock_add};
use crate::{RenderedFrame, SnapshotRuntime};

/// Maximum simulated time per wait, bounding work even for a permanently false condition.
pub const MAX_WAIT_TIMEOUT: Duration = Duration::from_secs(60);
const FRAME_INTERVAL: Duration = Duration::from_millis(16);
const MIN_TIMER_STEP: Duration = Duration::from_millis(1);
const STABLE_SAMPLES: u32 = 3;

/// A deterministic wait could not run or did not complete by its deadline.
#[non_exhaustive]
pub enum WaitError {
    /// The clock was not manual, its deadline overflowed, or rendering failed.
    Runtime(RuntimeError),
    /// The requested timeout exceeds [`MAX_WAIT_TIMEOUT`].
    TimeoutTooLong {
        /// Rejected virtual duration.
        timeout: Duration,
    },
    /// The final check at the deadline did not succeed.
    Timeout {
        /// Requested duration on the manual clock.
        timeout: Duration,
        /// Number of samples, including the initial one.
        attempts: u32,
        /// Final image for a stability wait, or `None` for a condition wait.
        last_frame: Option<RenderedFrame>,
    },
}

impl fmt::Display for WaitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Runtime(error) => error.fmt(f),
            Self::TimeoutTooLong { timeout } => {
                write!(f, "wait timeout {timeout:?} exceeds {MAX_WAIT_TIMEOUT:?}")
            }
            Self::Timeout {
                timeout,
                attempts,
                last_frame,
            } => {
                write!(f, "timed out after {timeout:?} ({attempts} samples): ")?;
                if let Some(frame) = last_frame {
                    write!(
                        f,
                        "{}x{} frame did not stabilize",
                        frame.width(),
                        frame.height()
                    )
                } else {
                    f.write_str("condition was still false")
                }
            }
        }
    }
}

// A failed test returning Result prints Debug. Do not dump the whole pixel buffer.
impl fmt::Debug for WaitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl std::error::Error for WaitError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Runtime(error) => Some(error),
            _ => None,
        }
    }
}

impl From<RuntimeError> for WaitError {
    fn from(error: RuntimeError) -> Self {
        Self::Runtime(error)
    }
}

struct Wait<'a> {
    runtime: &'a SnapshotRuntime,
    timeout: Duration,
    deadline: Duration,
    attempts: u32,
}

impl<'a> Wait<'a> {
    fn new(runtime: &'a SnapshotRuntime, timeout: Duration) -> Result<Self, WaitError> {
        if runtime.clock_mode() != ClockMode::Manual {
            return Err(RuntimeError::ManualClockRequired.into());
        }
        if timeout > MAX_WAIT_TIMEOUT {
            return Err(WaitError::TimeoutTooLong { timeout });
        }
        let deadline = checked_clock_add(runtime.elapsed(), timeout)?;
        Ok(Self {
            runtime,
            timeout,
            deadline,
            attempts: 1,
        })
    }

    fn advance(
        &mut self,
        interval: Duration,
        last_frame: Option<&RenderedFrame>,
    ) -> Result<(), WaitError> {
        let step = self
            .deadline
            .saturating_sub(self.runtime.elapsed())
            .min(interval);
        if step.is_zero() {
            return Err(WaitError::Timeout {
                timeout: self.timeout,
                attempts: self.attempts,
                last_frame: last_frame.cloned(),
            });
        }
        self.runtime.advance_time(step)?;
        self.attempts += 1;
        Ok(())
    }
}

impl SnapshotRuntime {
    /// Pumps timers and animations, then checks `condition` immediately and at
    /// intervals of at most 16 ms, waking earlier for pending Slint timers.
    /// Timer wakeups closer than 1 ms are coalesced to bound work even for a
    /// zero-period timer. The last step always stops at the precise deadline.
    /// A zero timeout checks once. The condition should not advance the clock.
    ///
    /// # Errors
    ///
    /// Returns [`WaitError::Timeout`] if the condition stays false, or an error
    /// for a real-time clock, timeout over [`MAX_WAIT_TIMEOUT`], or clock overflow.
    pub fn wait_until(
        &self,
        timeout: Duration,
        mut condition: impl FnMut() -> bool,
    ) -> Result<(), WaitError> {
        let mut wait = Wait::new(self, timeout)?;
        loop {
            update_timers_and_animations();
            if condition() {
                return Ok(());
            }
            // Chained timers schedule relative to the time their callbacks run.
            let step = duration_until_next_timer_update()
                .unwrap_or(FRAME_INTERVAL)
                .clamp(MIN_TIMER_STEP, FRAME_INTERVAL);
            wait.advance(step, None)?;
        }
    }

    /// Renders immediately, every 16 ms and at the exact deadline. Stability
    /// requires three consecutive samples with identical dimensions and RGBA
    /// bytes and no active window animations.
    ///
    /// Scheduled timers do not prevent stability. If an update is expected
    /// later, wait for its effect with [`Self::wait_until`] before sampling.
    ///
    /// # Errors
    ///
    /// [`WaitError::Timeout`] retains the last frame, even for a zero timeout.
    /// Also propagates rendering failures and the clock and timeout validation
    /// errors of [`Self::wait_until`].
    pub fn render_until_stable(
        &self,
        window: &slint::Window,
        timeout: Duration,
    ) -> Result<RenderedFrame, WaitError> {
        let mut wait = Wait::new(self, timeout)?;
        let mut previous: Option<RenderedFrame> = None;
        let mut consecutive = 0;
        loop {
            let (frame, animating) = self.render_sample(window)?;
            consecutive = if animating {
                0
            } else if previous.as_ref().is_some_and(|last| {
                last.dimensions() == frame.dimensions()
                    && (std::ptr::eq(last.rgba8(), frame.rgba8()) || last.rgba8() == frame.rgba8())
            }) {
                consecutive + 1
            } else {
                1
            };
            if consecutive == STABLE_SAMPLES {
                return Ok(frame);
            }
            wait.advance(FRAME_INTERVAL, Some(&frame))?;
            previous = (!animating).then_some(frame);
        }
    }
}
