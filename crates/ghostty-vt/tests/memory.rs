//! Alone in its file, so that nothing else in the process changes what it measures.
#![cfg(target_os = "macos")]

use ghostty_vt::{Size, Terminal};

unsafe extern "C" {
    fn proc_pid_rusage(pid: i32, flavor: i32, usage: *mut u64) -> i32;
}

/// The memory macOS charges this process with.
fn footprint() -> u64 {
    const RUSAGE_INFO_V0: i32 = 0;
    const PHYSICAL_FOOTPRINT: usize = 9;
    let mut usage = [0; 32];
    let pid = std::process::id() as i32;
    // SAFETY: flavor 0 fills 96 bytes, which is fewer than the buffer has.
    let result = unsafe { proc_pid_rusage(pid, RUSAGE_INFO_V0, usage.as_mut_ptr()) };
    assert_eq!(result, 0);
    usage[PHYSICAL_FOOTPRINT]
}

#[test]
fn unfinished_sequences_are_not_kept() {
    let size = Size {
        columns: 80,
        rows: 24,
        cell_width: 8,
        cell_height: 16,
    };
    let piece = vec![b'A'; 1 << 20];
    for start in [
        "\x1b_Gf=24,a=t;",
        "\x1b_25a1;r;",
        "\x1b_X",
        "\x1bPq",
        "\x1bP+q",
        "\x1b]2;",
    ] {
        let mut terminal = Terminal::new(size).unwrap();
        terminal.feed(start.as_bytes()).unwrap();
        let before = footprint();
        for _ in 0..60 {
            terminal.feed(&piece).unwrap();
        }
        let grown = footprint().saturating_sub(before);
        assert!(grown < 16 << 20, "{start:?} kept {grown} bytes");
    }
}
