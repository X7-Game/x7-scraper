// SPDX-License-Identifier: GPL-3.0-or-later
//! Keeps the computer from going to sleep by itself while a scrape runs: a
//! whole card takes hours, and nobody touches the mouse meanwhile. The
//! screen may still turn off. Where that can't be had, the scrape runs all
//! the same.

/// The computer stays awake until this is dropped.
pub struct Awake(#[allow(dead_code)] os::Hold);

impl Awake {
    pub fn new() -> Awake {
        Awake(os::hold())
    }
}

#[cfg(windows)]
mod os {
    use std::sync::mpsc::{channel, Sender};

    #[link(name = "kernel32")]
    extern "system" {
        fn SetThreadExecutionState(flags: u32) -> u32;
    }
    const ES_CONTINUOUS: u32 = 0x8000_0000;
    const ES_SYSTEM_REQUIRED: u32 = 1;

    pub type Hold = Sender<()>;

    /// The wish belongs to the thread that has it, and a scrape moves from
    /// one thread to the next: it gets one of its own, which waits for the
    /// other end of the channel to go.
    pub fn hold() -> Hold {
        let (end, ended) = channel::<()>();
        let _ = std::thread::Builder::new().name("awake".into()).spawn(move || {
            unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) };
            let _ = ended.recv();
            unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
        });
        end
    }
}

#[cfg(not(windows))]
mod os {
    use std::process::{ChildStdin, Command, Stdio};

    #[cfg(target_os = "macos")]
    const HOLD: &[&str] = &["caffeinate", "-i"];
    #[cfg(not(target_os = "macos"))]
    const HOLD: &[&str] =
        &["systemd-inhibit", "--what=idle:sleep", "--who=X7 Game Scraper", "--why=Scraping pictures for the SD card"];

    pub type Hold = Option<ChildStdin>;

    /// The system's own program for it holds the computer awake as long as
    /// the one it starts runs: `cat`, which ends when nobody has the other
    /// end of its input any more, also when the app crashes.
    pub fn hold() -> Hold {
        let mut child = Command::new(HOLD[0])
            .args(&HOLD[1..])
            .arg("cat")
            // (an AppImage's libraries are not for the system's programs)
            .env_remove("LD_LIBRARY_PATH")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let input = child.stdin.take();
        std::thread::spawn(move || child.wait());
        input
    }
}
