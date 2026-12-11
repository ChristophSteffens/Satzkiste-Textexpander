//! Fenster zum Bearbeiten der Kürzel (eigener Prozess, gestartet mit --editor).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use eframe::egui::{self, text::LayoutJob, Color32, FontId, RichText, TextFormat};
use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
use windows_sys::Win32::System::SystemInformation::GetLocalTime;
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, SetForegroundWindow, ShowWindow, SW_RESTORE};

use crate::common::*;

const SAVE_DELAY: Duration = Duration::from_millis(400);
const UNDO_TIME: Duration = Duration::from_secs(8);

pub fn run() {
    unsafe {
        // Handle bleibt bis Prozessende offen.
        CreateMutexW(std::ptr::null(), 0, wide("Local\\Textexpander-Editor").as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS {
            // Fenster ist schon offen: nach vorne holen.
            let h = FindWindowW(std::ptr::null(), wide(EDITOR_TITLE).as_ptr());
            if !h.is_null() {
                ShowWindow(h, SW_RESTORE);
                SetForegroundWindow(h);
            }
            return;
        }
    }

    let icon = egui::IconData { rgba: icon_rgba(64), width: 64, height: 64 };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(EDITOR_TITLE)
            .with_inner_size([860.0, 560.0])
            .with_min_inner_size([600.0, 380.0])
            .with_icon(Arc::new(icon)),
        ..Default::default()
    };
    if let Err(e) = eframe::run_native(EDITOR_TITLE, options, Box::new(|cc| Ok(Box::new(Editor::new(cc))))) {
        message_box(&format!("Das Fenster konnte nicht geöffnet werden:\n\n{e}"));
    }
}

/// Segoe UI als Hauptschrift, Segoe UI Symbol als Ersatz für Zeichen wie ⚠ und ✔.
fn load_windows_fonts(ctx: &egui::Context) {
    let fonts_dir = std::env::var_os("WINDIR")
        .map(|w| PathBuf::from(w).join("Fonts"))
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows\Fonts"));
    for (name, file, priority) in [
        ("Segoe UI", "segoeui.ttf", egui::FontPriority::Highest),
        ("Segoe UI Symbol", "seguisym.ttf", egui::FontPriority::Lowest),
    ] {
        if let Ok(bytes) = std::fs::read(fonts_dir.join(file)) {
            ctx.add_font(egui::FontInsert::new(
                name,
                egui::FontData::from_owned(bytes),
                vec![egui::InsertFontFamily { family: egui::FontFamily::Proportional, priority }],
            ));
        }
    }
}

struct Item {
    id: u64,
    kuerzel: String,
    text: String,
}

struct Editor {
    path: PathBuf,
    items: Vec<Item>,
    next_id: u64,
    selected: Option<u64>,
    search: String,
    shift_enter: bool,
    autostart: bool,
    paused: Option<bool>,
    last_poll: Instant,
    dirty_since: Option<Instant>,
    last_written: Option<SystemTime>,
    backup_checked: bool,
    undo: Option<(Item, usize, Instant)>,
    text_cursor: Option<usize>,
    focus_abbr: bool,
    error: Option<String>,
}

impl Editor {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        load_windows_fonts(&cc.egui_ctx);
        cc.egui_ctx.all_styles_mut(|style| {
            use egui::TextStyle::*;
            for (ts, size) in [(Body, 15.0), (Button, 15.0), (Small, 12.5), (Heading, 20.0), (Monospace, 14.0)] {
                if let Some(f) = style.text_styles.get_mut(&ts) {
                    f.size = size;
                }
            }
            style.spacing.item_spacing = egui::vec2(8.0, 8.0);
            style.spacing.button_padding = egui::vec2(10.0, 5.0);
        });

        let path = config_path();
        ensure_config(&path);
        let mut ed = Editor {
            path,
            items: Vec::new(),
            next_id: 1,
            selected: None,
            search: String::new(),
            shift_enter: true,
            autostart: autostart_enabled(),
            paused: tray_paused(),
            last_poll: Instant::now(),
            dirty_since: None,
            last_written: None,
            backup_checked: false,
            undo: None,
            text_cursor: None,
            focus_abbr: false,
            error: None,
        };
        ed.load();
        ed.selected = ed.sorted_ids().first().copied();
        ed
    }

    fn load(&mut self) {
        match read_config(&self.path) {
            Ok(cfg) => {
                let old_sel = self.selected_item().map(|i| i.kuerzel.clone());
                self.shift_enter = cfg.zeilenumbruch_mit_umschalt;
                self.items = cfg
                    .kuerzel
                    .into_iter()
                    .map(|e| {
                        self.next_id += 1;
                        Item { id: self.next_id, kuerzel: e.kuerzel, text: e.text.replace("\r\n", "\n") }
                    })
                    .collect();
                self.selected = old_sel.and_then(|k| self.items.iter().find(|i| i.kuerzel == k).map(|i| i.id));
                self.error = None;
            }
            Err(e) => self.error = Some(format!("Datei fehlerhaft: {e}")),
        }
        self.last_written = mtime(&self.path);
    }

    fn mark_dirty(&mut self) {
        self.dirty_since = Some(Instant::now());
    }

    fn save(&mut self) {
        self.dirty_since = None;
        self.backup_if_needed();
        let mut kuerzel: Vec<Entry> = self
            .items
            .iter()
            .filter(|i| !i.kuerzel.trim().is_empty() || !i.text.is_empty())
            .map(|i| Entry { kuerzel: i.kuerzel.trim().to_string(), text: i.text.clone() })
            .collect();
        kuerzel.sort_by_key(|e| fold(&e.kuerzel));
        let cfg = ConfigFile { zeilenumbruch_mit_umschalt: self.shift_enter, kuerzel };
        match write_config(&self.path, &cfg) {
            Ok(()) => {
                self.last_written = mtime(&self.path);
                self.error = None;
            }
            Err(e) => self.error = Some(format!("Speichern fehlgeschlagen: {e}")),
        }
    }

    /// Einmal pro Tag vor dem ersten Speichern eine Sicherungskopie anlegen.
    fn backup_if_needed(&mut self) {
        if self.backup_checked {
            return;
        }
        self.backup_checked = true;
        let t = unsafe {
            let mut t = std::mem::zeroed();
            GetLocalTime(&mut t);
            t
        };
        let since_midnight = Duration::from_secs(t.wHour as u64 * 3600 + t.wMinute as u64 * 60 + t.wSecond as u64);
        let midnight = SystemTime::now() - since_midnight;
        let bak = backup_path(&self.path);
        if mtime(&bak).is_none_or(|m| m < midnight) {
            let _ = std::fs::copy(&self.path, &bak);
        }
    }

    fn selected_item(&self) -> Option<&Item> {
        self.selected.and_then(|id| self.items.iter().find(|i| i.id == id))
    }

    fn sorted_ids(&self) -> Vec<u64> {
        let needle = self.search.to_lowercase();
        let mut v: Vec<&Item> = self
            .items
            .iter()
            .filter(|i| {
                needle.is_empty()
                    || i.kuerzel.to_lowercase().contains(&needle)
                    || i.text.to_lowercase().contains(&needle)
            })
            .collect();
        v.sort_by_key(|i| (i.kuerzel.trim().is_empty(), fold(i.kuerzel.trim())));
        v.into_iter().map(|i| i.id).collect()
    }

    /// Warnungen pro Eintrag (doppelt, nie ausgelöst, leer).
    fn warnings(&self) -> HashMap<u64, String> {
        let folded: Vec<(u64, Vec<char>, String)> =
            self.items.iter().map(|i| (i.id, fold(i.kuerzel.trim()), i.kuerzel.trim().to_string())).collect();
        let mut out = HashMap::new();
        for (id, f, _) in &folded {
            let msg = if f.is_empty() {
                Some("Kürzel ist leer – wird nicht ausgelöst.".to_string())
            } else if folded.iter().filter(|(_, g, _)| g == f).count() > 1 {
                Some("Dieses Kürzel ist mehrfach vergeben.".to_string())
            } else {
                folded
                    .iter()
                    .find(|(_, g, _)| !g.is_empty() && g.len() < f.len() && f.starts_with(g))
                    .map(|(_, _, name)| format!("Wird nie ausgelöst, weil „{name}“ schon vorher greift."))
            };
            if let Some(m) = msg {
                out.insert(*id, m);
            }
        }
        out
    }

    fn add_new(&mut self) {
        self.next_id += 1;
        self.items.push(Item { id: self.next_id, kuerzel: String::new(), text: String::new() });
        self.selected = Some(self.next_id);
        self.search.clear();
        self.focus_abbr = true;
        self.text_cursor = None;
    }

    fn delete_selected(&mut self) {
        let Some(id) = self.selected else { return };
        let Some(pos) = self.items.iter().position(|i| i.id == id) else { return };
        let ids = self.sorted_ids();
        let next = ids.iter().position(|&x| x == id).and_then(|p| ids.get(p + 1).or(p.checked_sub(1).and_then(|q| ids.get(q))));
        self.selected = next.copied();
        let item = self.items.remove(pos);
        self.undo = Some((item, pos, Instant::now()));
        self.save();
    }

    fn undo_delete(&mut self) {
        if let Some((item, pos, _)) = self.undo.take() {
            self.selected = Some(item.id);
            self.items.insert(pos.min(self.items.len()), item);
            self.save();
        }
    }

    // ------------------------------------------------------------ Oberfläche

    fn list_panel(&mut self, ui: &mut egui::Ui, warnings: &HashMap<u64, String>) {
        ui.add_space(6.0);
        ui.add(egui::TextEdit::singleline(&mut self.search).hint_text("Suchen …").desired_width(f32::INFINITY));
        if ui.add_sized([ui.available_width(), 30.0], egui::Button::new("+ Neues Kürzel")).clicked() {
            self.add_new();
        }
        ui.separator();

        let strong = ui.visuals().strong_text_color();
        let weak = ui.visuals().weak_text_color();
        let warn = ui.visuals().warn_fg_color;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for id in self.sorted_ids() {
                let Some(item) = self.items.iter().find(|i| i.id == id) else { continue };
                let mut job = LayoutJob::default();
                if warnings.contains_key(&id) {
                    job.append("⚠ ", 0.0, TextFormat { font_id: FontId::proportional(15.0), color: warn, ..Default::default() });
                }
                let title = if item.kuerzel.trim().is_empty() { "(ohne Kürzel)" } else { item.kuerzel.trim() };
                job.append(title, 0.0, TextFormat { font_id: FontId::proportional(15.0), color: strong, ..Default::default() });
                let first: String = item.text.lines().find(|l| !l.trim().is_empty()).unwrap_or("").chars().take(34).collect();
                job.append(&format!("\n{first}"), 0.0, TextFormat { font_id: FontId::proportional(12.5), color: weak, ..Default::default() });

                let selected = self.selected == Some(id);
                let resp = ui.add(
                    egui::Button::selectable(selected, job).min_size(egui::vec2(ui.available_width(), 0.0)),
                );
                if resp.clicked() && !selected {
                    self.selected = Some(id);
                    self.text_cursor = None;
                }
            }
            if self.items.is_empty() {
                ui.label(RichText::new("Noch keine Kürzel.").color(weak));
            }
        });
    }

    fn detail_panel(&mut self, ui: &mut egui::Ui, warnings: &HashMap<u64, String>) {
        let Some(id) = self.selected else {
            ui.centered_and_justified(|ui| {
                ui.label(RichText::new("Wähle links ein Kürzel aus oder lege ein neues an.").color(ui.visuals().weak_text_color()));
            });
            return;
        };
        let Some(idx) = self.items.iter().position(|i| i.id == id) else { return };
        let mut changed = false;
        let mut delete = false;

        ui.add_space(6.0);
        ui.label(RichText::new("Kürzel").strong());
        let resp = ui.add(
            egui::TextEdit::singleline(&mut self.items[idx].kuerzel)
                .hint_text("z. B. fgc")
                .desired_width(220.0)
                .font(FontId::proportional(17.0)),
        );
        if self.focus_abbr {
            resp.request_focus();
            self.focus_abbr = false;
        }
        changed |= resp.changed();
        if let Some(w) = warnings.get(&id) {
            ui.label(RichText::new(format!("⚠ {w}")).color(ui.visuals().warn_fg_color));
        }

        ui.add_space(8.0);
        let mut insert: Option<&str> = None;
        ui.horizontal(|ui| {
            ui.label(RichText::new("Text").strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("Cursor-Position").on_hover_text("{cursor} – hier steht der Cursor nach dem Einfügen").clicked() {
                    insert = Some("{cursor}");
                }
                if ui.small_button("Uhrzeit").on_hover_text("{zeit} – z. B. 14:35").clicked() {
                    insert = Some("{zeit}");
                }
                if ui.small_button("Datum").on_hover_text("{datum} – z. B. 28.11.2026").clicked() {
                    insert = Some("{datum}");
                }
                ui.label(RichText::new("Einfügen:").color(ui.visuals().weak_text_color()));
            });
        });
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("{yyy}").on_hover_text("{yyy} – Jahr, z. B. 2026").clicked() {
                    insert = Some("{yyy}");
                }
                if ui.small_button("{mmmm}").on_hover_text("{mmmm} – Monatsname, z. B. Dezember").clicked() {
                    insert = Some("{mmmm}");
                }
                if ui.small_button("{mm}").on_hover_text("{mm} – Monat zweistellig, z. B. 12").clicked() {
                    insert = Some("{mm}");
                }
                if ui.small_button("{tt}").on_hover_text("{tt} – Tag zweistellig, z. B. 04").clicked() {
                    insert = Some("{tt}");
                }
                ui.label(RichText::new("Datum-Teile:").color(ui.visuals().weak_text_color()));
            });
        });

        let text_id = egui::Id::unique(("textexpander-text", id));
        if let Some(ph) = insert {
            let text = &mut self.items[idx].text;
            let char_pos = self.text_cursor.unwrap_or(text.chars().count()).min(text.chars().count());
            let byte_pos = text.char_indices().nth(char_pos).map(|(b, _)| b).unwrap_or(text.len());
            text.insert_str(byte_pos, ph);
            let new_pos = char_pos + ph.chars().count();
            self.text_cursor = Some(new_pos);
            if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), text_id) {
                let c = egui::text::CCursor::new(new_pos);
                state.cursor.set_char_range(Some(egui::text::CCursorRange::one(c)));
                state.store(ui.ctx(), text_id);
            }
            ui.ctx().memory_mut(|m| m.request_focus(text_id));
            changed = true;
        }

        let bottom_space = 44.0;
        let height = (ui.available_height() - bottom_space).max(120.0);
        egui::ScrollArea::vertical().max_height(height).id_salt(("scroll", id)).show(ui, |ui| {
            let out = egui::TextEdit::multiline(&mut self.items[idx].text)
                .id(text_id)
                .desired_width(f32::INFINITY)
                .min_size(egui::vec2(0.0, height))
                .hint_text("Text, der statt des Kürzels eingefügt wird")
                .show(ui);
            if let Some(r) = out.cursor_range {
                self.text_cursor = Some(r.primary.index.into());
            }
            changed |= out.response.changed();
        });

        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let del = egui::Button::new(RichText::new("Löschen").color(ui.visuals().error_fg_color));
            if ui.add(del).clicked() {
                delete = true;
            }
        });

        if changed {
            self.mark_dirty();
        }
        if delete {
            self.delete_selected();
        }
    }

    fn bottom_bar(&mut self, ui: &mut egui::Ui) {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let mut paused = self.paused.unwrap_or(false);
            let resp = ui
                .add_enabled(self.paused.is_some(), egui::Checkbox::new(&mut paused, "Pausieren"))
                .on_disabled_hover_text("Der Textexpander läuft gerade nicht im Hintergrund.");
            if resp.changed() {
                set_tray_paused(paused);
                self.paused = tray_paused();
            }

            if ui.checkbox(&mut self.autostart, "Mit Windows starten").changed() {
                set_autostart(self.autostart);
                self.autostart = autostart_enabled();
            }

            if ui
                .checkbox(&mut self.shift_enter, "Zeilenumbruch mit Umschalt+Eingabe")
                .on_hover_text("Empfohlen: In Teams, WhatsApp & Co. würde die normale Eingabetaste die Nachricht abschicken.")
                .changed()
            {
                self.mark_dirty();
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if let Some(e) = &self.error {
                    ui.label(RichText::new(e).color(ui.visuals().error_fg_color));
                } else if self.dirty_since.is_some() {
                    ui.label(RichText::new("Speichert …").color(ui.visuals().weak_text_color()));
                } else {
                    ui.label(RichText::new("✔ Gespeichert").color(ui.visuals().weak_text_color()));
                }
            });
        });
        ui.add_space(2.0);
    }

    fn undo_bar(&mut self, ui: &mut egui::Ui) {
        let Some((item, _, _)) = &self.undo else { return };
        let name = if item.kuerzel.trim().is_empty() { "Eintrag".to_string() } else { format!("„{}“", item.kuerzel.trim()) };
        let mut do_undo = false;
        egui::Frame::new()
            .fill(if ui.visuals().dark_mode { Color32::from_gray(60) } else { Color32::from_gray(225) })
            .corner_radius(6.0)
            .inner_margin(egui::Margin::symmetric(10, 6))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(format!("{name} gelöscht"));
                    if ui.button("Rückgängig").clicked() {
                        do_undo = true;
                    }
                });
            });
        if do_undo {
            self.undo_delete();
        }
    }
}

impl eframe::App for Editor {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Pausenzustand des Hintergrundprozesses und externe Dateiänderungen beobachten.
        if self.last_poll.elapsed() > Duration::from_secs(1) {
            self.last_poll = Instant::now();
            self.paused = tray_paused();
            if self.dirty_since.is_none() && mtime(&self.path) != self.last_written {
                self.load();
            }
        }
        ctx.request_repaint_after(Duration::from_secs(1));

        if let Some(t) = self.dirty_since {
            if t.elapsed() >= SAVE_DELAY {
                self.save();
            } else {
                ctx.request_repaint_after(SAVE_DELAY);
            }
        }
        if self.undo.as_ref().is_some_and(|(_, _, t)| t.elapsed() > UNDO_TIME) {
            self.undo = None;
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let warnings = self.warnings();

        egui::Panel::bottom("einstellungen").show(ui, |ui| self.bottom_bar(ui));
        egui::Panel::left("liste")
            .resizable(true)
            .default_size(250.0)
            .size_range(200.0..=400.0)
            .show(ui, |ui| self.list_panel(ui, &warnings));
        egui::CentralPanel::default().show(ui, |ui| {
            self.detail_panel(ui, &warnings);
            if self.undo.is_some() {
                ui.scope_builder(
                    egui::UiBuilder::new().max_rect(egui::Rect::from_min_size(
                        ui.max_rect().right_bottom() - egui::vec2(300.0, 40.0),
                        egui::vec2(300.0, 40.0),
                    )),
                    |ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| self.undo_bar(ui));
                    },
                );
            }
        });
    }
}

impl Drop for Editor {
    fn drop(&mut self) {
        if self.dirty_since.is_some() {
            self.save();
        }
    }
}
