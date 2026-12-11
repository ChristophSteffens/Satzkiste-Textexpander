//! Textexpander: ersetzt getippte Kürzel systemweit durch längere Texte.
//!
//! Aufrufe:
//!   textexpander.exe              Startet den Hintergrundprozess (falls nötig) und öffnet das Fenster
//!   textexpander.exe --autostart  Nur Hintergrundprozess, ohne Fenster (für „Mit Windows starten“)
//!   textexpander.exe --editor     Nur das Fenster zum Bearbeiten der Kürzel

#![windows_subsystem = "windows"]

mod common;
mod editor;
mod tray;

use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
use windows_sys::Win32::System::Threading::CreateMutexW;

use common::wide;

fn main() {
    let arg = std::env::args().nth(1).unwrap_or_default();
    if arg == "--editor" {
        editor::run();
        return;
    }

    // Nur ein Hintergrundprozess gleichzeitig.
    let _mutex = unsafe { CreateMutexW(std::ptr::null(), 0, wide("Local\\Textexpander-Tray").as_ptr()) };
    let already_running = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;

    match (already_running, arg == "--autostart") {
        (true, true) => {}
        (true, false) => editor::run(),
        (false, autostart) => {
            if autostart {
                // Explorer braucht beim Boot ~3 s bis die Taskleiste NIM_ADD akzeptiert.
                std::thread::sleep(std::time::Duration::from_secs(5));
            } else {
                tray::open_editor();
            }
            tray::run();
        }
    }
}
