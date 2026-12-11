//! Gemeinsame Teile von Tray-Prozess und Editor-Fenster.

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use windows_sys::Win32::Foundation::{ERROR_SUCCESS, HWND};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ,
};
use windows_sys::Win32::UI::Shell::{FOLDERID_Documents, SHGetKnownFolderPath};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowW, MessageBoxW, SendMessageW, MB_ICONINFORMATION, MB_OK, WM_APP,
};

pub const APP: &str = "Textexpander";
/// Fensterklasse des unsichtbaren Tray-Fensters (für Nachrichten vom Editor).
pub const TRAY_CLASS: &str = "TextexpanderTrayFenster";
pub const EDITOR_TITLE: &str = "Textexpander – Kürzel";
/// Editor → Tray: Pausenzustand abfragen (Antwort 0/1).
pub const WM_GET_PAUSED: u32 = WM_APP + 10;
/// Editor → Tray: Pausenzustand setzen (wParam 0/1).
pub const WM_SET_PAUSED: u32 = WM_APP + 11;

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

pub const DEFAULT_CONFIG: &str = r##"# Textexpander – Kürzel
# Am bequemsten über das Fenster bearbeiten (Doppelklick auf das Tray-Symbol).
# Wer die Datei von Hand ändert: Speichern genügt, Änderungen werden sofort übernommen.
# Hinweis: Speichert das Fenster, gehen Kommentare in dieser Datei verloren.
#
# Platzhalter im Text:  {datum}  {zeit}  {cursor}  {tt}  {mm}  {mmmm}  {yyy}

zeilenumbruch_mit_umschalt = true

[[kuerzel]]
kuerzel = "fgc"
text = """
Mit freundlichen Grüßen
Christoph Steffens"""
"##;

// ---------------------------------------------------------------- Datei

#[derive(Serialize, Deserialize, Clone)]
pub struct ConfigFile {
    #[serde(default = "default_true")]
    pub zeilenumbruch_mit_umschalt: bool,
    #[serde(default)]
    pub kuerzel: Vec<Entry>,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Entry {
    pub kuerzel: String,
    pub text: String,
}

fn default_true() -> bool {
    true
}

pub fn documents_dir() -> PathBuf {
    unsafe {
        let mut p = null_mut();
        if SHGetKnownFolderPath(&FOLDERID_Documents, 0, null_mut(), &mut p) == 0 && !p.is_null() {
            let len = (0..).take_while(|&i| *p.add(i) != 0).count();
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, len));
            CoTaskMemFree(p as *const c_void);
            return PathBuf::from(s);
        }
        if !p.is_null() {
            CoTaskMemFree(p as *const c_void);
        }
    }
    std::env::var_os("USERPROFILE").map(|h| PathBuf::from(h).join("Documents")).unwrap_or_else(|| ".".into())
}

pub fn config_path() -> PathBuf {
    documents_dir().join(APP).join("kuerzel.toml")
}

pub fn backup_path(cfg: &Path) -> PathBuf {
    cfg.with_file_name("kuerzel.bak.toml")
}

/// Legt die Datei an, falls sie fehlt – übernimmt dabei eine alte Datei aus %APPDATA%.
pub fn ensure_config(path: &Path) {
    if path.exists() {
        return;
    }
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let old = std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join(APP).join("kuerzel.toml"));
    if let Some(old) = old.filter(|o| o.exists()) {
        if std::fs::copy(&old, path).is_ok() {
            let _ = std::fs::remove_file(&old);
            if let Some(dir) = old.parent() {
                let _ = std::fs::remove_dir(dir); // nur wenn leer
            }
            return;
        }
    }
    let _ = std::fs::write(path, DEFAULT_CONFIG);
}

pub fn read_config(path: &Path) -> Result<ConfigFile, String> {
    let raw = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    toml::from_str(&raw).map_err(|e| e.to_string())
}

/// Schreibt atomar (temporäre Datei + Umbenennen), damit der Tray nie halbe Dateien liest.
pub fn write_config(path: &Path, cfg: &ConfigFile) -> Result<(), String> {
    let text = toml::to_string_pretty(cfg).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

pub fn mtime(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// Kürzel werden ohne Rücksicht auf Groß-/Kleinschreibung verglichen.
pub fn fold(s: &str) -> Vec<char> {
    s.chars().flat_map(char::to_lowercase).collect()
}

// ---------------------------------------------------------------- Windows-Helfer

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

pub fn message_box(text: &str) {
    unsafe { MessageBoxW(null_mut(), wide(text).as_ptr(), wide(APP).as_ptr(), MB_OK | MB_ICONINFORMATION) };
}

pub fn autostart_enabled() -> bool {
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(RUN_KEY).as_ptr(),
            wide(APP).as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            null_mut(),
            null_mut(),
        ) == ERROR_SUCCESS
    }
}

pub fn set_autostart(on: bool) {
    unsafe {
        if on {
            let exe = std::env::current_exe().unwrap_or_default();
            let value = wide(&format!("\"{}\" --autostart", exe.display()));
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                wide(RUN_KEY).as_ptr(),
                wide(APP).as_ptr(),
                REG_SZ,
                value.as_ptr() as *const c_void,
                (value.len() * 2) as u32,
            );
        } else {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, wide(RUN_KEY).as_ptr(), wide(APP).as_ptr());
        }
    }
}

fn tray_window() -> Option<HWND> {
    let h = unsafe { FindWindowW(wide(TRAY_CLASS).as_ptr(), std::ptr::null()) };
    (!h.is_null()).then_some(h)
}

/// `None` = Tray-Prozess läuft nicht.
pub fn tray_paused() -> Option<bool> {
    tray_window().map(|h| unsafe { SendMessageW(h, WM_GET_PAUSED, 0, 0) } != 0)
}

pub fn set_tray_paused(paused: bool) {
    if let Some(h) = tray_window() {
        unsafe { SendMessageW(h, WM_SET_PAUSED, paused as usize, 0) };
    }
}

/// Symbol: oranges abgerundetes Quadrat (Satzkiste Tools), als RGBA-Pixel.
/// Piktogramm: kurze Zeile (Kürzel) + drei volle Textzeilen (expandierter Text).
pub fn icon_rgba(size: u32) -> Vec<u8> {
    let s = size as i32;
    let unit = s as f32 / 32.0;
    let r = (7.0 * unit) as i32;
    let mut px = vec![0u8; (s * s * 4) as usize];
    for y in 0..s {
        for x in 0..s {
            let dx = if x < r { r - x } else if x >= s - r { x - (s - r - 1) } else { 0 };
            let dy = if y < r { r - y } else if y >= s - r { y - (s - r - 1) } else { 0 };
            if dx * dx + dy * dy > r * r {
                continue;
            }
            let (fx, fy) = (x as f32 / unit, y as f32 / unit);
            // SVG y=72/112/148/184 → 32-unit y=9/14/18.5/23; x=56..96/200 → 7..12/25
            let kuerzel = (8.0..10.0).contains(&fy)   && (7.0..12.0).contains(&fx);
            let exp1    = (13.0..15.0).contains(&fy)  && (7.0..25.0).contains(&fx);
            let exp2    = (17.5..19.5).contains(&fy)  && (7.0..25.0).contains(&fx);
            let exp3    = (22.0..24.0).contains(&fy)  && (7.0..25.0).contains(&fx);
            let is_icon = kuerzel || exp1 || exp2 || exp3;
            let rgba: [u8; 4] = if is_icon { [0, 0, 0, 255] } else { [0xFF, 0x8B, 0x00, 255] };
            let i = ((y * s + x) * 4) as usize;
            px[i..i + 4].copy_from_slice(&rgba);
        }
    }
    px
}
