//! Hintergrundprozess: Tastatur-Hook, Ersetzen der Kürzel, Tray-Symbol.

use std::cell::RefCell;
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::time::SystemTime;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, TRUE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::SystemInformation::GetLocalTime;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::common::*;

const WM_TRAY: u32 = WM_APP + 1;
const WM_EXPAND: u32 = WM_APP + 2;
const ID_EDIT: usize = 1;
const ID_PAUSE: usize = 2;
const ID_QUIT: usize = 4;
const ID_AUTOSTART: usize = 5;
const RELOAD_TIMER: usize = 1;
const MAX_BUFFER: usize = 64;
/// Markierung der eigenen, per SendInput erzeugten Tastendrücke.
const OWN_INPUT_MARK: usize = 0x5445_5850; // "TEXP"

// ---------------------------------------------------------------- Konfiguration

struct Snippet {
    /// Kürzel in Kleinbuchstaben.
    abbr: Vec<char>,
    text: String,
}

#[derive(Default)]
struct Config {
    shift_enter: bool,
    snippets: Vec<Snippet>,
}

fn load_config(path: &PathBuf) -> Result<Config, String> {
    let file = read_config(path)?;
    let mut snippets: Vec<Snippet> = file
        .kuerzel
        .into_iter()
        .map(|e| Snippet { abbr: fold(e.kuerzel.trim()), text: e.text.replace("\r\n", "\n") })
        .filter(|s| !s.abbr.is_empty())
        .collect();
    // Längere Kürzel zuerst prüfen.
    snippets.sort_by(|a, b| b.abbr.len().cmp(&a.abbr.len()));
    Ok(Config { shift_enter: file.zeilenumbruch_mit_umschalt, snippets })
}

// ---------------------------------------------------------------- Zustand

struct State {
    cfg: Config,
    cfg_path: PathBuf,
    cfg_mtime: Option<SystemTime>,
    /// Zuletzt getippte Zeichen, in Kleinbuchstaben.
    buffer: Vec<char>,
    last_fg: HWND,
    fg_is_editor: bool,
    paused: bool,
    pending: Option<(usize, String)>,
    hwnd: HWND,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

static ICON: AtomicUsize = AtomicUsize::new(0);
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

/// Führt `f` mit dem Zustand aus; gibt None zurück, falls er gerade belegt ist.
fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    STATE.with(|s| s.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

/// Ist `hwnd` das Kürzel-Fenster dieser App?
fn is_editor_window(hwnd: HWND) -> bool {
    if hwnd.is_null() {
        return false;
    }
    let mut buf = [0u16; 128];
    let n = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    n > 0 && String::from_utf16_lossy(&buf[..n as usize]) == EDITOR_TITLE
}

fn key_down(vk: VIRTUAL_KEY) -> bool {
    (unsafe { GetAsyncKeyState(vk as i32) } as u16 & 0x8000) != 0
}

impl State {
    /// Verarbeitet einen Tastendruck. `true` = Taste verschlucken.
    fn on_key(&mut self, k: &KBDLLHOOKSTRUCT) -> bool {
        if self.paused {
            return false;
        }
        let fg = unsafe { GetForegroundWindow() };
        if fg != self.last_fg {
            self.buffer.clear();
            self.last_fg = fg;
            self.fg_is_editor = is_editor_window(fg);
        }
        // Im eigenen Kürzel-Fenster nie ersetzen.
        if self.fg_is_editor {
            return false;
        }

        let vk = k.vkCode as VIRTUAL_KEY;
        match vk {
            VK_SHIFT | VK_LSHIFT | VK_RSHIFT | VK_CONTROL | VK_LCONTROL | VK_RCONTROL | VK_MENU
            | VK_LMENU | VK_RMENU | VK_CAPITAL => return false,
            VK_BACK => {
                self.buffer.pop();
                return false;
            }
            _ => {}
        }

        let ctrl = key_down(VK_CONTROL);
        let alt = key_down(VK_MENU);
        // Strg oder Alt allein = Tastenkürzel; beide zusammen = AltGr (z. B. @, €).
        if key_down(VK_LWIN) || key_down(VK_RWIN) || ctrl != alt {
            self.buffer.clear();
            return false;
        }

        let mut ks = [0u8; 256];
        if key_down(VK_SHIFT) {
            ks[VK_SHIFT as usize] = 0x80;
        }
        if ctrl && alt {
            ks[VK_CONTROL as usize] = 0x80;
            ks[VK_LCONTROL as usize] = 0x80;
            ks[VK_MENU as usize] = 0x80;
            ks[VK_RMENU as usize] = 0x80;
        }
        if (unsafe { GetKeyState(VK_CAPITAL as i32) } & 1) != 0 {
            ks[VK_CAPITAL as usize] = 1;
        }

        let mut out = [0u16; 8];
        let n = unsafe {
            let layout = GetKeyboardLayout(GetWindowThreadProcessId(fg, null_mut()));
            // Flag 4: Tastaturzustand (z. B. Tottasten) nicht verändern.
            ToUnicodeEx(k.vkCode, k.scanCode, ks.as_ptr(), out.as_mut_ptr(), out.len() as i32, 4, layout)
        };
        if n < 0 {
            return false; // Tottaste (^, ´, `)
        }
        if n == 0 {
            self.buffer.clear(); // Pfeiltasten, Pos1, F-Tasten …
            return false;
        }
        for c in String::from_utf16_lossy(&out[..n as usize]).chars() {
            if c.is_control() {
                self.buffer.clear(); // Eingabe, Tab, Esc
            } else {
                self.buffer.extend(c.to_lowercase());
            }
        }
        if self.buffer.len() > MAX_BUFFER {
            let extra = self.buffer.len() - MAX_BUFFER;
            self.buffer.drain(..extra);
        }

        let hit = self.cfg.snippets.iter().find(|s| {
            let len = s.abbr.len();
            if len > self.buffer.len() {
                return false;
            }
            let start = self.buffer.len() - len;
            self.buffer[start..] == s.abbr[..]
                && (start == 0 || !self.buffer[start - 1].is_alphanumeric())
        });
        if let Some(s) = hit {
            // Letzter Buchstabe wird verschluckt, die übrigen per Rücktaste gelöscht.
            self.pending = Some((s.abbr.len() - 1, s.text.clone()));
            self.buffer.clear();
            unsafe { PostMessageW(self.hwnd, WM_EXPAND, 0, 0) };
            return true;
        }
        false
    }
}

// ---------------------------------------------------------------- Hooks

unsafe extern "system" fn keyboard_proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 && (wp as u32 == WM_KEYDOWN || wp as u32 == WM_SYSKEYDOWN) {
        let k = &*(lp as *const KBDLLHOOKSTRUCT);
        // Eigene Eingaben ignorieren (fremde, z. B. Bildschirmtastatur, werden verarbeitet).
        if k.dwExtraInfo != OWN_INPUT_MARK && with_state(|s| s.on_key(k)).unwrap_or(false) {
            return 1;
        }
    }
    CallNextHookEx(null_mut(), code, wp, lp)
}

unsafe extern "system" fn mouse_proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 && matches!(wp as u32, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN) {
        // Klick = Cursor kann woanders stehen.
        with_state(|s| s.buffer.clear());
    }
    CallNextHookEx(null_mut(), code, wp, lp)
}

// ---------------------------------------------------------------- Text senden

fn vk_input(vk: VIRTUAL_KEY, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: if up { KEYEVENTF_KEYUP } else { 0 },
                time: 0,
                dwExtraInfo: OWN_INPUT_MARK,
            },
        },
    }
}

fn unicode_input(unit: u16, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: 0,
                wScan: unit,
                dwFlags: KEYEVENTF_UNICODE | if up { KEYEVENTF_KEYUP } else { 0 },
                time: 0,
                dwExtraInfo: OWN_INPUT_MARK,
            },
        },
    }
}

fn tap(v: &mut Vec<INPUT>, vk: VIRTUAL_KEY) {
    v.push(vk_input(vk, false));
    v.push(vk_input(vk, true));
}

fn send_expansion(backspaces: usize, text: &str, shift_enter: bool) {
    // Alles nach {cursor} wird getippt und der Cursor danach entsprechend zurückgesetzt.
    let (text, lefts) = match text.split_once("{cursor}") {
        Some((before, after)) => {
            let after = after.replace("{cursor}", "");
            let n = after.chars().filter(|&c| c != '\r').count();
            (format!("{before}{after}"), n)
        }
        None => (text.to_string(), 0),
    };

    let mut v = Vec::new();
    for _ in 0..backspaces {
        tap(&mut v, VK_BACK);
    }
    for c in text.chars() {
        match c {
            '\r' => {}
            '\n' => {
                if shift_enter {
                    v.push(vk_input(VK_SHIFT, false));
                }
                tap(&mut v, VK_RETURN);
                if shift_enter {
                    v.push(vk_input(VK_SHIFT, true));
                }
            }
            '\t' => tap(&mut v, VK_TAB),
            _ => {
                let mut units = [0u16; 2];
                for u in c.encode_utf16(&mut units) {
                    v.push(unicode_input(*u, false));
                    v.push(unicode_input(*u, true));
                }
            }
        }
    }
    for _ in 0..lefts {
        tap(&mut v, VK_LEFT);
    }
    unsafe { SendInput(v.len() as u32, v.as_ptr(), size_of::<INPUT>() as i32) };
}

fn fill_placeholders(text: &str) -> String {
    let needs = |tok| text.contains(tok);
    if !needs("{datum}") && !needs("{zeit}") && !needs("{mm}") && !needs("{mmmm}")
        && !needs("{tt}") && !needs("{yyy}")
    {
        return text.to_string();
    }
    let t = unsafe {
        let mut t = zeroed();
        GetLocalTime(&mut t);
        t
    };
    const MONATE: [&str; 12] = [
        "Januar", "Februar", "März", "April", "Mai", "Juni",
        "Juli", "August", "September", "Oktober", "November", "Dezember",
    ];
    let monat_name = MONATE.get(t.wMonth.saturating_sub(1) as usize).copied().unwrap_or("");
    text.replace("{datum}", &format!("{:02}.{:02}.{}", t.wDay, t.wMonth, t.wYear))
        .replace("{zeit}", &format!("{:02}:{:02}", t.wHour, t.wMinute))
        .replace("{mm}", &format!("{:02}", t.wMonth))
        .replace("{mmmm}", monat_name)
        .replace("{tt}", &format!("{:02}", t.wDay))
        .replace("{yyy}", &format!("{}", t.wYear))
}

// ---------------------------------------------------------------- Aktionen

pub fn open_editor() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe).arg("--editor").spawn();
    }
}

fn reload_if_changed() {
    let Some((path, old)) = with_state(|s| (s.cfg_path.clone(), s.cfg_mtime)) else { return };
    let now = mtime(&path);
    if now == old {
        return;
    }
    with_state(|s| s.cfg_mtime = now);
    match load_config(&path) {
        Ok(cfg) => {
            with_state(|s| s.cfg = cfg);
        }
        Err(e) => message_box(&format!(
            "Die Kürzel-Datei enthält einen Fehler und wurde nicht übernommen:\n\n{e}"
        )),
    }
}

fn set_paused(hwnd: HWND, paused: bool) {
    with_state(|s| {
        s.paused = paused;
        s.buffer.clear();
    });
    unsafe { tray(hwnd, NIM_MODIFY, paused) };
}

// ---------------------------------------------------------------- Tray

unsafe fn make_icon() -> HICON {
    const S: i32 = 32;
    // RGBA → BGRA für die Windows-Bitmap.
    let px: Vec<u32> = icon_rgba(S as u32)
        .chunks(4)
        .map(|p| u32::from_le_bytes([p[2], p[1], p[0], p[3]]))
        .collect();
    let color = CreateBitmap(S, S, 1, 32, px.as_ptr() as *const c_void);
    let mask_bits = vec![0u8; (S * S / 8) as usize];
    let mask = CreateBitmap(S, S, 1, 1, mask_bits.as_ptr() as *const c_void);
    let info = ICONINFO { fIcon: TRUE, xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color };
    let icon = CreateIconIndirect(&info);
    DeleteObject(color);
    DeleteObject(mask);
    icon
}

unsafe fn tray(hwnd: HWND, action: u32, paused: bool) {
    let mut nid: NOTIFYICONDATAW = zeroed();
    nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = 1;
    nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    nid.uCallbackMessage = WM_TRAY;
    nid.hIcon = ICON.load(Ordering::Relaxed) as HICON;
    let tip = if paused { format!("{APP} (pausiert)") } else { APP.to_string() };
    for (dst, src) in nid.szTip.iter_mut().zip(tip.encode_utf16().take(127)) {
        *dst = src;
    }
    Shell_NotifyIconW(action, &nid);
}

unsafe fn show_menu(hwnd: HWND) {
    let paused = with_state(|s| s.paused).unwrap_or(false);
    let autostart = autostart_enabled();
    let menu = CreatePopupMenu();
    AppendMenuW(menu, MF_STRING, ID_EDIT, wide("Kürzel bearbeiten …").as_ptr());
    AppendMenuW(menu, MF_STRING | if paused { MF_CHECKED } else { MF_UNCHECKED }, ID_PAUSE, wide("Pausieren").as_ptr());
    AppendMenuW(menu, MF_STRING | if autostart { MF_CHECKED } else { MF_UNCHECKED }, ID_AUTOSTART, wide("Mit Windows starten").as_ptr());
    AppendMenuW(menu, MF_SEPARATOR, 0, null());
    AppendMenuW(menu, MF_STRING, ID_QUIT, wide("Beenden").as_ptr());
    SetMenuDefaultItem(menu, ID_EDIT as u32, 0);
    let mut pt = POINT { x: 0, y: 0 };
    GetCursorPos(&mut pt);
    SetForegroundWindow(hwnd);
    TrackPopupMenu(menu, TPM_RIGHTBUTTON, pt.x, pt.y, 0, hwnd, null());
    PostMessageW(hwnd, WM_NULL, 0, 0);
    DestroyMenu(menu);
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TRAY => {
            match lp as u32 {
                WM_RBUTTONUP | WM_CONTEXTMENU => show_menu(hwnd),
                WM_LBUTTONDBLCLK => open_editor(),
                _ => {}
            }
            0
        }
        WM_EXPAND => {
            let job = with_state(|s| s.pending.take().map(|(n, t)| (n, t, s.cfg.shift_enter))).flatten();
            if let Some((n, text, shift_enter)) = job {
                send_expansion(n, &fill_placeholders(&text), shift_enter);
            }
            0
        }
        WM_GET_PAUSED => with_state(|s| s.paused).unwrap_or(false) as LRESULT,
        WM_SET_PAUSED => {
            set_paused(hwnd, wp != 0);
            0
        }
        WM_COMMAND => {
            match wp & 0xFFFF {
                ID_EDIT => open_editor(),
                ID_PAUSE => {
                    let paused = with_state(|s| s.paused).unwrap_or(false);
                    set_paused(hwnd, !paused);
                }
                ID_AUTOSTART => set_autostart(!autostart_enabled()),
                ID_QUIT => {
                    DestroyWindow(hwnd);
                }
                _ => {}
            }
            0
        }
        WM_TIMER => {
            reload_if_changed();
            0
        }
        WM_DESTROY => {
            tray(hwnd, NIM_DELETE, false);
            PostQuitMessage(0);
            0
        }
        _ if msg != 0 && msg == TASKBAR_CREATED.load(Ordering::Relaxed) => {
            // Explorer wurde neu gestartet: Symbol wieder anlegen.
            tray(hwnd, NIM_ADD, with_state(|s| s.paused).unwrap_or(false));
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// Läuft bis „Beenden“.
pub fn run() {
    unsafe {
        let path = config_path();
        ensure_config(&path);
        let cfg = load_config(&path).unwrap_or_else(|e| {
            message_box(&format!("Die Kürzel-Datei enthält einen Fehler:\n\n{e}"));
            Config::default()
        });

        let hinst = GetModuleHandleW(null());
        let class = wide(TRAY_CLASS);
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: null_mut(),
            hCursor: null_mut(),
            hbrBackground: null_mut(),
            lpszMenuName: null(),
            lpszClassName: class.as_ptr(),
        };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            wide(APP).as_ptr(),
            0,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            hinst,
            null(),
        );

        STATE.with(|s| {
            *s.borrow_mut() = Some(State {
                cfg,
                cfg_mtime: mtime(&path),
                cfg_path: path,
                buffer: Vec::new(),
                last_fg: null_mut(),
                fg_is_editor: false,
                paused: false,
                pending: None,
                hwnd,
            })
        });

        ICON.store(make_icon() as usize, Ordering::Relaxed);
        TASKBAR_CREATED.store(RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()), Ordering::Relaxed);
        tray(hwnd, NIM_ADD, false);
        SetTimer(hwnd, RELOAD_TIMER, 500, None);

        let kb = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_proc), hinst, 0);
        let mouse = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), hinst, 0);

        let mut msg: MSG = zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        UnhookWindowsHookEx(kb);
        UnhookWindowsHookEx(mouse);
    }
}
