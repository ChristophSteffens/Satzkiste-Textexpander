# export_icons.py: erzeugt PNGs und Windows-ICO aus den Satzkiste-Formen.
# Kein Cairo nötig – PIL zeichnet die Formen direkt (entspricht src/common.rs icon_rgba).
# Voraussetzung: pip install pillow
from pathlib import Path
from PIL import Image, ImageDraw

OUT = Path("icon-build")
OUT.mkdir(exist_ok=True)

ORANGE = (0xFF, 0x8B, 0x00, 0xFF)
BLACK  = (0x00, 0x00, 0x00, 0xFF)
TRANS  = (0x00, 0x00, 0x00, 0x00)

# Cursor-Polygon in normalisierten SVG-Koordinaten (viewBox 0..1 × 0..1 im Cursor-Raum).
# Quelle: d="M12.521 43.542 l.015-16.822 ... z" nach translate(-12.52 -26.3)
# → Spitze bei (0,0), Polygon-Punkte approximiert:
CURSOR_POLY = [
    (0.00,  0.00),   # Spitze
    (13.40, 12.40),  # rechts oben (Pfeil-Rand)
    (5.98,  12.08),  # Kerbe
    (0.00,  17.24),  # links unten
]
# Bounding box des Original-Cursors im Cursor-Raum: ~13.4 × 17.24
CURSOR_W, CURSOR_H = 13.4, 17.24


def _cursor_poly_scaled(cx: float, cy: float, scale: float):
    """Cursor-Polygon in Bild-Koordinaten; (cx,cy) = Position der Spitze."""
    return [(cx + p[0] * scale, cy + p[1] * scale) for p in CURSOR_POLY]


def render_icon(px: int, with_cursor: bool, cursor_scale_factor: float = 1.0) -> Image.Image:
    """Zeichnet das Satzkiste-Icon als RGBA-Bild."""
    S = px
    u = S / 256.0           # Einheit relativ zur SVG-viewBox 256×256

    img = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)

    # 1 Kachel: oranges abgerundetes Rechteck
    rx = int(56 * u)
    d.rounded_rectangle([int(8*u), int(8*u), int(248*u), int(248*u)],
                        radius=rx, fill=ORANGE)

    # 2 Piktogramm: Linien
    # Dicke: original stroke-width=10 (Standard) bzw. 16 (Klein)
    sw = max(1, int((16 if px <= 24 else 10) * u))
    cap = "round"

    def line(x1, y1, x2, y2):
        d.line([(x1*u, y1*u), (x2*u, y2*u)], fill=BLACK, width=sw)

    line(56, 72, 96, 72)    # kurze Zeile (Kürzel)
    line(56, 112, 200, 112)
    line(56, 148, 200, 148)
    line(56, 184, 200, 184)

    # 3 Satzkiste-Cursor (falls gewünscht)
    if with_cursor:
        # Spitze des Cursors liegt bei SVG-Koordinate (166, 158)
        cx, cy = 166 * u, 158 * u
        # Basis-Scale aus SVG: 3.2 für Standard, 4.5 für Klein
        base_scale = 4.5 if px < 33 else 3.2
        cscale = base_scale * u * cursor_scale_factor
        poly = _cursor_poly_scaled(cx, cy, cscale)
        # Schritt 1: orangefarbener Hintergrund (leicht breiter, wirkt wie ein Stroke)
        stroke_offset = max(1, int(1.5 * u * base_scale))
        bg = [(x - stroke_offset, y - stroke_offset) for x, y in poly]
        d.polygon(bg + poly[::-1], fill=ORANGE)  # einfache Annäherung: normales Polygon
        d.polygon(poly, fill=ORANGE)
        # Schritt 2: schwarzes Polygon
        d.polygon(poly, fill=BLACK)

    return img


def save_ico(frames: dict, path: Path):
    order = sorted(frames, reverse=True)
    frames[order[0]].save(
        path, format="ICO",
        sizes=[(p, p) for p in order],
        append_images=[frames[p] for p in order[1:]],
    )


# App-Icon
app_frames = {}
for px in [256, 64, 48, 40, 32]:
    app_frames[px] = render_icon(px, with_cursor=True)
for px in [24, 20, 16]:
    app_frames[px] = render_icon(px, with_cursor=True)

for px, im in app_frames.items():
    im.save(OUT / f"icon-{px}.png")

save_ico(app_frames, OUT / "app.ico")

# Tray-Icons (nur Linien, kein Hintergrund)
for color, name in [(BLACK, "tray-light"), ((0xFF,0xFF,0xFF,0xFF), "tray-dark")]:
    tray_frames = {}
    for px in [32, 24, 20, 16]:
        S = px
        u = S / 256.0
        img = Image.new("RGBA", (S, S), TRANS)
        td = ImageDraw.Draw(img)
        sw = max(1, int(16 * u))
        def tline(x1, y1, x2, y2):
            td.line([(x1*u, y1*u), (x2*u, y2*u)], fill=color, width=sw)
        tline(56, 72, 96, 72)
        tline(56, 112, 200, 112)
        tline(56, 148, 200, 148)
        tline(56, 184, 200, 184)
        tray_frames[px] = img
    save_ico(tray_frames, OUT / f"{name}.ico")

print("fertig:", sorted(p.name for p in OUT.iterdir()))
