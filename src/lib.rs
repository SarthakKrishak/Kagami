//! Kagami: use an Android phone from a phone-shaped window.

pub mod adb;
pub mod app;
pub mod audio;
pub mod clipboard;
pub mod config;
pub mod control;
pub mod decoder;
pub mod files;
pub mod gfx;
pub mod keymap;
pub mod layout;
pub mod link;
pub mod menu;
pub mod mic;
pub mod notify;
pub mod session;
pub mod sps;
pub mod ui;
pub mod update;

use std::io::Write;
use std::sync::{Mutex, OnceLock};

/// Bytes after which log.txt stops growing.
const LOG_LIMIT: usize = 2 << 20;

/// Appends one line to log.txt in the settings folder, for troubleshooting.
pub fn log_line(text: std::fmt::Arguments) {
    static FILE: OnceLock<Option<Mutex<(std::fs::File, usize)>>> = OnceLock::new();
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    let at = START.get_or_init(std::time::Instant::now).elapsed().as_secs_f64();
    let file = FILE.get_or_init(|| {
        let _ = std::fs::create_dir_all(config::dir());
        std::fs::File::create(config::dir().join("log.txt")).ok().map(|f| Mutex::new((f, 0)))
    });
    if let Some(f) = file {
        let (f, size) = &mut *f.lock().unwrap();
        if *size < LOG_LIMIT {
            let line = format!("{at:9.3} {text}\n");
            *size += line.len();
            let _ = f.write_all(line.as_bytes());
        }
    }
}

#[macro_export]
macro_rules! log {
    ($($t:tt)*) => { $crate::log_line(format_args!($($t)*)) };
}
