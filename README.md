# Satzkiste Textexpander

Systemweiter Text-Expander für Windows. Tippt man ein Kürzel und drückt Leer- oder Eingabetaste, ersetzt die App es durch den hinterlegten Text – in jedem Programm.

## Funktionen

- Kürzel werden systemweit in allen Anwendungen erkannt
- Platzhalter im Ersatztext: `{datum}`, `{zeit}`, `{cursor}`, `{tt}`, `{mm}`, `{mmmm}`, `{jjjj}`
- Läuft als Tray-Icon im Infobereich der Taskleiste
- Kann pausiert und wieder aktiviert werden
- Autostart mit Windows (Haken im Tray-Menü)
- Konfiguration als einfache TOML-Datei

## Installation

Voraussetzung: [Rust](https://rustup.rs/) installiert.

```powershell
.\install.ps1
```

Das Skript baut die App, kopiert sie nach `%LOCALAPPDATA%\Programs\Textexpander\` und startet sie.

## Kürzel konfigurieren

Die Konfigurationsdatei liegt unter:

```
Dokumente\Textexpander\kuerzel.toml
```

Doppelklick auf das Tray-Icon öffnet die Datei im eingebauten Editor. Änderungen werden sofort übernommen, ohne Neustart.

**Beispiel:**

```toml
[[kuerzel]]
kuerzel = "mfg"
text = """
Mit freundlichen Grüßen
Max Mustermann"""

[[kuerzel]]
kuerzel = "hd"
text = "Heidelberg, {datum}"
```

## Platzhalter

| Platzhalter | Ergebnis               |
|-------------|------------------------|
| `{datum}`   | 11.12.2026             |
| `{zeit}`    | 14:30                  |
| `{tt}`      | 11                     |
| `{mm}`      | 12                     |
| `{mmmm}`    | Dezember               |
| `{jjjj}`    | 2026                   |
| `{cursor}`  | Cursor an diese Stelle |

## Tray-Menü

| Eintrag                | Funktion                              |
|------------------------|---------------------------------------|
| Kürzel bearbeiten      | Editor öffnen                         |
| Pausieren / Fortsetzen | Erkennung vorübergehend deaktivieren  |
| Mit Windows starten    | Autostart aktivieren/deaktivieren     |
| Beenden                | App schließen                         |

## Icon-Quellen

Die SVG-Vorlagen liegen in `icon-src/`, das Generierungsskript in `export_icons.py` (`pip install pillow`). Das Icon folgt der [Satzkiste App-Icon-Spezifikation](https://github.com/ChristophSteffens/Satzkiste-App-Icons).
