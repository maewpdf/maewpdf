"""Draws art/locked.png and art/not-shown.png: the edition's hooded cat in front of a page.

Needs Pillow. Run from anywhere: python apps/pdfcraft-thumbs/art/make-art.py
"""
from pathlib import Path

from PIL import Image, ImageDraw, ImageFilter

HERE = Path(__file__).resolve().parent
CAT = HERE.parents[2] / "thai/brand/thai-edition-cat-original.png"
OUT, OVER = 2, 3  # pixels a unit in the file, and how much larger it is drawn first
S = OUT * OVER
INK, WHITE = (28, 28, 31, 255), (255, 255, 255, 255)


def box(x0, y0, x1, y1):
    return [round(v * S) for v in (x0, y0, x1, y1)]


def outlined(cat, height, border):
    """The cat with a white edge around it, like a sticker."""
    cat = cat.crop(cat.getbbox())
    cat = cat.resize((round(cat.width * height / cat.height), height), Image.LANCZOS)
    room = 2 * border
    out = Image.new("RGBA", (cat.width + 2 * room, cat.height + 2 * room))
    out.paste(cat, (room, room), cat)
    solid = out.getchannel("A").point(lambda v: 255 if v > 90 else 0)
    edge = solid.filter(ImageFilter.GaussianBlur(border * 0.75)).point(lambda v: max(0, min(255, (v - 12) * 9)))
    white = Image.new("RGBA", out.size, WHITE[:3] + (0,))
    white.putalpha(edge)
    white.alpha_composite(out)
    return white.crop(white.getbbox())


def page(canvas):
    d = ImageDraw.Draw(canvas)
    d.rounded_rectangle(box(92, 0, 306, 290), radius=6 * S, fill=(196, 197, 203, 255))
    d.rounded_rectangle(box(93, 1, 305, 289), radius=5 * S, fill=(240, 240, 242, 255))
    lines = Image.new("RGBA", canvas.size, (195, 196, 202, 0))
    d = ImageDraw.Draw(lines)
    for row, share in enumerate((46, 0, 92, 96, 88, 94, 0, 90, 97, 84, 93, 61)):
        if share:
            top = 27 + row * 19
            d.rounded_rectangle(box(115, top, 115 + 168 * share / 100, top + 9), radius=5 * S, fill=(195, 196, 202, 255))
    canvas.alpha_composite(lines.filter(ImageFilter.GaussianBlur(1.6 * S)))


def shackle(d, x, y, k, width, color):
    """An upside-down U: its middle line runs from (25, 60) up, around, and down to (75, 60)."""
    half = width / 2
    d.arc(box(x + (25 - half) * k, y + (13 - half) * k, x + (75 + half) * k, y + (63 + half) * k), 180, 360, fill=color, width=round(width * k * S))
    for leg in (25, 75):
        d.rectangle(box(x + (leg - half) * k, y + 37.8 * k, x + (leg + half) * k, y + 62 * k), fill=color)


def padlock(canvas, x, y, k):
    layer = Image.new("RGBA", canvas.size, WHITE[:3] + (0,))
    d = ImageDraw.Draw(layer)
    r = lambda x0, y0, x1, y1, rad, c: d.rounded_rectangle(box(x + x0 * k, y + y0 * k, x + x1 * k, y + y1 * k), radius=rad * k * S, fill=c)
    shackle(d, x, y, k, 27, WHITE)
    r(1.5, 46.5, 98.5, 123.5, 20, WHITE)
    shackle(d, x, y, k, 16, INK)
    shackle(d, x, y, k, 9, (201, 204, 211, 255))
    r(7, 52, 93, 118, 15, INK)
    r(11, 56, 89, 114, 11, (217, 127, 10, 255))
    r(11, 56, 89, 106, 11, (245, 158, 27, 255))
    d.rectangle(box(x + 11 * k, y + 88 * k, x + 89 * k, y + 98 * k), fill=(245, 158, 27, 255))
    d.rectangle(box(x + 11 * k, y + 98 * k, x + 89 * k, y + 107 * k), fill=(217, 127, 10, 255))
    for cx, cy, rx, ry in ((50, 90, 10, 8.5), (36.5, 80, 4.6, 4.6), (45.5, 74, 4.8, 4.8), (54.5, 74, 4.8, 4.8), (63.5, 80, 4.6, 4.6)):
        d.ellipse(box(x + (cx - rx) * k, y + (cy - ry) * k, x + (cx + rx) * k, y + (cy + ry) * k), fill=INK)
    canvas.alpha_composite(layer)


def draw(name, lock):
    canvas = Image.new("RGBA", (330 * S, 330 * S))
    page(canvas)
    cat = outlined(Image.open(CAT).convert("RGBA"), 244 * S, 3 * S)
    canvas.alpha_composite(cat, (36 * S, 328 * S - cat.height))
    if lock:
        padlock(canvas, 194, 201, 1.02)
    canvas = canvas.resize((330 * OUT, 330 * OUT), Image.LANCZOS)
    canvas.crop(canvas.getbbox()).save(HERE / name, optimize=True)


draw("locked.png", True)
draw("not-shown.png", False)
