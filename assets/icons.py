#!/usr/bin/env python3
"""Make icons.ttf, the few icons that isle draws, from a Phosphor font.

usage: icons.py Phosphor-Bold.ttf style.css icons.ttf

Both inputs come from src/bold of the npm package @phosphor-icons/web.
Needs fonttools. The order below is that of src/render/icons.rs.
"""

import re
import sys

from fontTools import subset
from fontTools.ttLib import TTFont

FIRST = 0x100000
NAMES = """
timer play pause skip-back skip-forward
bell bell-slash bell-ringing
speaker-x speaker-none speaker-low speaker-high speaker-hifi
microphone microphone-slash
battery-empty battery-low battery-medium battery-high battery-full plug
wifi-low wifi-medium wifi-high wifi-slash network globe
x
""".split()

source, css, target = sys.argv[1:]
rules = re.findall(r"\.ph-([a-z0-9-]+):before\s*\{\s*content:\s*\"\\([0-9a-f]+)\"", open(css).read())
codes = {name: int(code, 16) for name, code in rules}
font = TTFont(source)
old = font.getBestCmap()
glyphs = [old[codes[name]] for name in NAMES]

options = subset.Options(layout_features=[], name_IDs=[0], notdef_outline=True, hinting=False)
cutter = subset.Subsetter(options)
cutter.populate(glyphs=glyphs)
cutter.subset(font)

# The font says that every icon starts at the left edge of its square, whatever
# room there is, and its boxes agree. With that, they would not be centred.
for name in font.getGlyphOrder():
    shape = font["glyf"][name]
    if shape.numberOfContours:
        shape.recalcBounds(font["glyf"])
        font["hmtx"][name] = (font["hmtx"][name][0], shape.xMin)

# Other private use areas belong to Nerd Fonts, whose icons turn up in titles.
font["cmap"].tables = [t for t in font["cmap"].tables if t.format == 12][:1]
if not font["cmap"].tables:
    from fontTools.ttLib.tables._c_m_a_p import cmap_format_12

    table = cmap_format_12(12)
    table.platformID, table.platEncID, table.language = 3, 10, 0
    table.reserved, table.length, table.nGroups = 0, 0, 0
    font["cmap"].tables = [table]
font["cmap"].tables[0].cmap = {FIRST + at: glyph for at, glyph in enumerate(glyphs)}
for number, text in [(1, "isle icons"), (2, "Regular"), (4, "isle icons"), (6, "isle-icons")]:
    font["name"].setName(text, number, 3, 1, 0x409)
font["OS/2"].usWeightClass = 400
font.save(target)
print(len(glyphs), "icons, em", font["head"].unitsPerEm, "ascent", font["hhea"].ascent, font["hhea"].descent)
