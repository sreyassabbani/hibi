"""Writes assets/fonts/HibiMarks.ttf, the task checkboxes the live preview draws as glyphs.

    nix shell --impure --expr 'with import <nixpkgs> {}; python3.withPackages (p: [p.fonttools])' \
      --command python3 tools/marks-font.py
"""

from pathlib import Path

from fontTools.fontBuilder import FontBuilder
from fontTools.pens.ttGlyphPen import TTGlyphPen

# 1000 units are one em. The box is centred on the middle of a capital letter.
LEFT, BOTTOM, SIZE, RADIUS, STROKE = 40, -110, 940, 230, 90
ADVANCE = 1200


def square(pen, x, y, size, radius, hole=False):
    """A rounded square, clockwise to fill and counterclockwise to cut."""
    a, b, c, d = x, y, x + size, y + size
    r = radius
    # Each corner as (start, control, end), going clockwise from the left edge.
    corners = [
        ((a, d - r), (a, d), (a + r, d)),
        ((c - r, d), (c, d), (c, d - r)),
        ((c, b + r), (c, b), (c - r, b)),
        ((a + r, b), (a, b), (a, b + r)),
    ]
    if hole:
        corners = [(end, control, start) for start, control, end in reversed(corners)]
    pen.moveTo(corners[0][0])
    for index, (start, control, end) in enumerate(corners):
        if index:
            pen.lineTo(start)
        pen.qCurveTo(control, end)
    pen.closePath()


def open_box():
    pen = TTGlyphPen(None)
    square(pen, LEFT, BOTTOM, SIZE, RADIUS)
    inner = SIZE - 2 * STROKE
    square(pen, LEFT + STROKE, BOTTOM + STROKE, inner, RADIUS - STROKE, hole=True)
    return pen.glyph()


def done_box():
    pen = TTGlyphPen(None)
    square(pen, LEFT, BOTTOM, SIZE, RADIUS)
    # The check, cut out of the fill: counterclockwise.
    check = [(215, 375), (170, 330), (400, 100), (850, 550), (760, 640), (400, 280)]
    pen.moveTo(check[0])
    for point in check[1:]:
        pen.lineTo(point)
    pen.closePath()
    return pen.glyph()


def empty():
    return TTGlyphPen(None).glyph()


glyphs = {".notdef": empty(), "open": open_box(), "done": done_box()}
font = FontBuilder(1000, isTTF=True)
font.setupGlyphOrder(list(glyphs))
font.setupCharacterMap({0xE000: "open", 0xE001: "done"})
font.setupGlyf(glyphs)
font.setupHorizontalMetrics({name: (ADVANCE, LEFT) for name in glyphs})
font.setupHorizontalHeader(ascent=900, descent=-200)
font.setupNameTable({"familyName": "Hibi Marks", "styleName": "Regular"})
font.setupOS2(sTypoAscender=900, sTypoDescender=-200, usWinAscent=900, usWinDescent=200)
font.setupPost()
font.font["head"].created = font.font["head"].modified = 0
font.font.recalcTimestamp = False
font.save(Path(__file__).parent.parent / "assets/fonts/HibiMarks.ttf")
