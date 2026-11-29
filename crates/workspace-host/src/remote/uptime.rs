//! The clock deadlines are on: it counts time asleep, and setting the wall clock does not move it.
use std::{sync::Arc, time::Duration};

/// How long the machine has been up, as the system or a test says.
pub type Uptime = Arc<dyn Fn() -> Duration + Send + Sync>;

#[cfg(target_os = "macos")]
const CLOCK: libc::clockid_t = libc::CLOCK_MONOTONIC_RAW;
#[cfg(not(target_os = "macos"))]
const CLOCK: libc::clockid_t = libc::CLOCK_BOOTTIME;

/// The system's own. Rust's `Instant` would not do: on macOS it stops while asleep.
pub fn uptime() -> Duration {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: it fills one timespec.
    let read = unsafe { libc::clock_gettime(CLOCK, &raw mut time) };
    assert_eq!(read, 0, "the system has no such clock");
    Duration::new(time.tv_sec as u64, time.tv_nsec as u32)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_uptime_moves_on() {
        let before = super::uptime();
        std::thread::sleep(std::time::Duration::from_millis(5));
        assert!(super::uptime() > before);
    }
}
