#!/usr/bin/env python3
"""Make clock.ttf, the digits of the `clean` clock, from a font of Inter.

usage: clock.py InterDisplay-SemiBold.ttf clock.ttf

The input comes from extras/ttf of a release at https://github.com/rsms/inter.
Needs fonttools.
"""

import sys

from fontTools import subset
from fontTools.ttLib import TTFont

source, target = sys.argv[1:]
font = TTFont(source)
old = font.getBestCmap()
# The colon for capitals is as high as the middle of the digits.
wanted = {ord(c): old[ord(c)] for c in "0123456789"} | {ord(":"): "colon.case"}

options = subset.Options(layout_features=[], name_IDs=[0], notdef_outline=True, hinting=False)
options.drop_tables += ["GSUB", "GPOS", "GDEF", "STAT"]
cutter = subset.Subsetter(options)
cutter.populate(glyphs=wanted.values())
cutter.subset(font)
for table in font["cmap"].tables:
    table.cmap = dict(wanted)
for number, text in [(1, "isle clock"), (2, "Regular"), (4, "isle clock"), (6, "isle-clock")]:
    font["name"].setName(text, number, 3, 1, 0x409)
font["OS/2"].usWeightClass = 400
font.save(target)
