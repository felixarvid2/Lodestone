#!/usr/bin/env python3
"""Writes CbdtTest.ttf and SbixTest.ttf next to this script (standard library only).

Both have 1000 units per em and the same glyphs; see README.md."""

import pathlib
import struct
import zlib

BLUE, RED, GREEN = (0, 0, 255), (255, 0, 0), (0, 160, 0)

# glyph id -> code point (None: reached through a ligature only, or .notdef)
CHARS = [None, 0x1F389, 0x26A1, 0xA9, 0x31, 0x20, 0x1F44D, 0x1F3FD, None, 0x200D,
         0x1F468, 0x1F469, None, 0x1F1F8, 0x1F1EA, None, 0x260E, 0x1F4A3, 0x1F41B]
NO_BITMAP = {0, 5, 9}
HUGE, BROKEN = 17, 18
LIGATURES = {6: [([7], 8)], 10: [([9, 11], 12)], 13: [([14], 15)]}
STRIKES = [8, 32]


def png(side, rgb):
    def chunk(tag, data):
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data))

    rows = (b"\0" + bytes(rgb + (255,)) * side) * side
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", side, side, 8, 6, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(rows, 9)) + chunk(b"IEND", b""))


def image(glyph, ppem):
    """The PNG of a glyph in a strike: blue at 8 ppem, red (green for ligatures) at 32."""
    if glyph == BROKEN:
        return b"not a png"
    if glyph == HUGE:
        return png(600, RED)
    color = BLUE if ppem == 8 else GREEN if glyph in (8, 12, 15) else RED
    return png(ppem, color)


def cbdt_tables():
    data = struct.pack(">HH", 3, 0)
    sizes, indexes = [], []
    glyphs = [g for g in range(len(CHARS)) if g not in NO_BITMAP]
    for ppem in STRIKES:
        subtables = []
        for g in glyphs:
            body = image(g, ppem)
            record = struct.pack(">BBbbBI", ppem, ppem, 0, ppem * 7 // 8, ppem, len(body)) + body
            # One index subtable (format 1, image format 17) per glyph.
            subtables.append((g, struct.pack(">HHI", 1, 17, len(data)) + struct.pack(">II", 0, len(record))))
            data += record
        array, tail = b"", b""
        for g, sub in subtables:
            array += struct.pack(">HHI", g, g, 8 * len(subtables) + len(tail))
            tail += sub
        indexes.append((array + tail, len(subtables)))
    header = struct.pack(">HHI", 3, 0, len(STRIKES))
    offset = len(header) + 48 * len(STRIKES)
    for ppem, (block, count) in zip(STRIKES, indexes):
        line = struct.pack(">bbBbbbbbbbbb", ppem * 7 // 8, -(ppem // 8), ppem, 1, 0, 0, 0, 0, 0, 0, 0, 0)
        sizes.append(struct.pack(">IIII", offset, len(block), count, 0) + line * 2
                     + struct.pack(">HHBBBb", glyphs[0], glyphs[-1], ppem, ppem, 32, 1))
        offset += len(block)
    cblc = header + b"".join(sizes) + b"".join(b for b, _ in indexes)
    return {b"CBDT": data, b"CBLC": cblc}


def sbix_tables():
    strikes = []
    for ppem in STRIKES:
        records = []
        for g in range(len(CHARS)):
            if g in NO_BITMAP:
                records.append(b"")
            else:
                records.append(struct.pack(">hh4s", 0, -(ppem // 8), b"png ") + image(g, ppem))
        offset = 4 + 4 * (len(CHARS) + 1)
        offsets = [offset]
        for r in records:
            offset += len(r)
            offsets.append(offset)
        strikes.append(struct.pack(">HH", ppem, 72) + struct.pack(">%dI" % len(offsets), *offsets)
                       + b"".join(records))
    offset = 8 + 4 * len(strikes)
    head = struct.pack(">HHI", 1, 1, len(strikes))
    for s in strikes:
        head += struct.pack(">I", offset)
        offset += len(s)
    return {b"sbix": head + b"".join(strikes)}


def cmap():
    pairs = sorted((c, g) for g, c in enumerate(CHARS) if c is not None)
    groups = b"".join(struct.pack(">III", c, c, g) for c, g in pairs)
    sub = struct.pack(">HHIII", 12, 0, 16 + len(groups), 0, len(pairs)) + groups
    return struct.pack(">HHHHI", 0, 1, 3, 10, 12) + sub


def gsub():
    """One `ccmp` ligature lookup."""
    firsts = sorted(LIGATURES)
    sets = []
    for first in firsts:
        ligs = [struct.pack(">HH", out, len(rest) + 1) + struct.pack(">%dH" % len(rest), *rest)
                for rest, out in LIGATURES[first]]
        at = 2 + 2 * len(ligs)
        head = struct.pack(">H", len(ligs))
        for lig in ligs:
            head += struct.pack(">H", at)
            at += len(lig)
        sets.append(head + b"".join(ligs))
    at = 6 + 2 * len(sets)
    offsets = b""
    for s in sets:
        offsets += struct.pack(">H", at)
        at += len(s)
    coverage = struct.pack(">HH", 1, len(firsts)) + struct.pack(">%dH" % len(firsts), *firsts)
    subtable = struct.pack(">HHH", 1, at, len(sets)) + offsets + b"".join(sets) + coverage
    lookup = struct.pack(">HHHH", 4, 0, 1, 8) + subtable
    lookups = struct.pack(">HH", 1, 4) + lookup
    features = struct.pack(">H4sH", 1, b"ccmp", 8) + struct.pack(">HHH", 0, 1, 0)
    langsys = struct.pack(">HHHH", 0, 0xFFFF, 1, 0)
    scripts = struct.pack(">H4sH", 1, b"DFLT", 8) + struct.pack(">HH", 4, 0) + langsys
    header = struct.pack(">HHHHH", 1, 0, 10, 10 + len(scripts), 10 + len(scripts) + len(features))
    return header + scripts + features + lookups


def name(family):
    records, strings = b"", b""
    for name_id, text in [(1, family), (2, "Regular"), (4, family), (6, family.replace(" ", ""))]:
        raw = text.encode("utf-16-be")
        records += struct.pack(">HHHHHH", 3, 1, 0x409, name_id, len(raw), len(strings))
        strings += raw
    return struct.pack(">HHH", 0, 4, 6 + len(records)) + records + strings


def font(family, bitmaps):
    n = len(CHARS)
    tables = {
        b"head": struct.pack(">IIIIHHqqhhhhHHhhh", 0x10000, 0x10000, 0, 0x5F0F3CF5, 3, 1000, 0, 0,
                             0, -200, 1000, 800, 0, 8, 2, 0, 0),
        b"hhea": struct.pack(">IhhhHhhhhhhhhhhhH", 0x10000, 800, -200, 0, 2000, 0, 0, 1000, 1, 0, 0,
                             0, 0, 0, 0, 0, n),
        b"maxp": struct.pack(">IH", 0x5000, n),
        # The space is twice as wide, so that a test sees which face shaped it.
        b"hmtx": b"".join(struct.pack(">Hh", 2000 if g == 5 else 1000, 0) for g in range(n)),
        b"cmap": cmap(),
        b"name": name(family),
        b"post": struct.pack(">IIhhIIIII", 0x30000, 0, 0, 0, 0, 0, 0, 0, 0),
        b"GSUB": gsub(),
        **bitmaps,
    }
    head = struct.pack(">IHHHH", 0x10000, len(tables), 0, 0, 0)
    offset = len(head) + 16 * len(tables)
    directory, body = b"", b""
    for tag in sorted(tables):
        data = tables[tag]
        padded = data + b"\0" * (-len(data) % 4)
        directory += struct.pack(">4sIII", tag, 0, offset + len(body), len(data))
        body += padded
    return head + directory + body


here = pathlib.Path(__file__).resolve().parent
(here / "CbdtTest.ttf").write_bytes(font("Cbdt Test", cbdt_tables()))
(here / "SbixTest.ttf").write_bytes(font("Sbix Test", sbix_tables()))
