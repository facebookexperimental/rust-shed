#!/usr/bin/env python3
# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is dual-licensed under either the MIT license found in the
# LICENSE-MIT file in the root directory of this source tree or the Apache
# License, Version 2.0 found in the LICENSE-APACHE file in the root directory
# of this source tree. You may select, at your option, one of the
# above-listed licenses.

"""Generates src/text/font_metrics.rs from TrueType fonts.

Usage:
    generate_font_metrics.py OUTPUT.rs FONT.ttf [FONT.ttf ...]

Each font becomes one face in the generated table. Only horizontal advances,
cap height, and descender are extracted; kerning is ignored.
"""

from __future__ import annotations

import struct
import sys
from pathlib import Path

EXTRA_CHARACTERS: tuple[int, ...] = (
    0x2013,
    0x2014,
    0x2018,
    0x2019,
    0x201C,
    0x201D,
    0x2022,
    0x2026,
    0x2190,
    0x2192,
    0x2194,
    0x2212,
)


def characters() -> list[int]:
    return [*range(0x20, 0x7F), *range(0xA0, 0x100), *EXTRA_CHARACTERS]


class Font:
    def __init__(self, path: Path) -> None:
        self.path = path
        self.data: bytes = path.read_bytes()
        (table_count,) = struct.unpack_from(">H", self.data, 4)
        self.tables: dict[str, int] = {}
        for index in range(table_count):
            tag, _checksum, offset, _length = struct.unpack_from(
                ">4sIII", self.data, 12 + index * 16
            )
            self.tables[tag.decode("latin-1")] = offset

    def table(self, tag: str) -> int:
        if tag not in self.tables:
            raise ValueError(f"{self.path} has no {tag} table")
        return self.tables[tag]

    def units_per_em(self) -> int:
        return struct.unpack_from(">H", self.data, self.table("head") + 18)[0]

    def descender(self) -> int:
        return struct.unpack_from(">h", self.data, self.table("hhea") + 6)[0]

    def weight(self) -> int:
        return struct.unpack_from(">H", self.data, self.table("OS/2") + 4)[0]

    def average_advance(self) -> int:
        return struct.unpack_from(">h", self.data, self.table("OS/2") + 2)[0]

    def cap_height(self) -> int:
        os2 = self.table("OS/2")
        (version,) = struct.unpack_from(">H", self.data, os2)
        if version >= 2:
            return struct.unpack_from(">h", self.data, os2 + 88)[0]
        return round(self.units_per_em() * 0.7)

    def advances(self) -> list[int]:
        (metric_count,) = struct.unpack_from(">H", self.data, self.table("hhea") + 34)
        (glyph_count,) = struct.unpack_from(">H", self.data, self.table("maxp") + 4)
        hmtx = self.table("hmtx")
        advances = [
            struct.unpack_from(">H", self.data, hmtx + index * 4)[0]
            for index in range(metric_count)
        ]
        return advances + [advances[-1]] * (glyph_count - metric_count)

    def glyph_ids(self) -> dict[int, int]:
        cmap = self.table("cmap")
        (_version, subtable_count) = struct.unpack_from(">HH", self.data, cmap)
        subtables: dict[tuple[int, int], int] = {}
        for index in range(subtable_count):
            platform, encoding, offset = struct.unpack_from(
                ">HHI", self.data, cmap + 4 + index * 8
            )
            subtables[(platform, encoding)] = cmap + offset
        for key in [(3, 10), (0, 4), (3, 1), (0, 3)]:
            if key in subtables:
                return self._read_cmap(subtables[key])
        raise ValueError(f"{self.path} has no Unicode cmap")

    def _read_cmap(self, offset: int) -> dict[int, int]:
        (format_,) = struct.unpack_from(">H", self.data, offset)
        if format_ == 4:
            return self._read_format_4(offset)
        if format_ == 12:
            return self._read_format_12(offset)
        raise ValueError(f"unsupported cmap format {format_} in {self.path}")

    def _read_format_4(self, offset: int) -> dict[int, int]:
        (segment_count_x2,) = struct.unpack_from(">H", self.data, offset + 6)
        segment_count = segment_count_x2 // 2
        ends = offset + 14
        starts = ends + segment_count_x2 + 2
        deltas = starts + segment_count_x2
        range_offsets = deltas + segment_count_x2
        mapping: dict[int, int] = {}
        for segment in range(segment_count):
            (end,) = struct.unpack_from(">H", self.data, ends + segment * 2)
            (start,) = struct.unpack_from(">H", self.data, starts + segment * 2)
            (delta,) = struct.unpack_from(">h", self.data, deltas + segment * 2)
            range_offset_position = range_offsets + segment * 2
            (range_offset,) = struct.unpack_from(">H", self.data, range_offset_position)
            for code in range(start, end + 1):
                if code == 0xFFFF:
                    continue
                if range_offset == 0:
                    glyph = (code + delta) & 0xFFFF
                else:
                    position = range_offset_position + range_offset + (code - start) * 2
                    (glyph,) = struct.unpack_from(">H", self.data, position)
                    if glyph != 0:
                        glyph = (glyph + delta) & 0xFFFF
                if glyph != 0:
                    mapping[code] = glyph
        return mapping

    def _read_format_12(self, offset: int) -> dict[int, int]:
        (group_count,) = struct.unpack_from(">I", self.data, offset + 12)
        mapping: dict[int, int] = {}
        for group in range(group_count):
            start, end, first_glyph = struct.unpack_from(
                ">III", self.data, offset + 16 + group * 12
            )
            for code in range(start, end + 1):
                mapping[code] = first_glyph + code - start
        return mapping


RUST_LICENSE_HEADER = """/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is dual-licensed under either the MIT license found in the
 * LICENSE-MIT file in the root directory of this source tree or the Apache
 * License, Version 2.0 found in the LICENSE-APACHE file in the root directory
 * of this source tree. You may select, at your option, one of the
 * above-listed licenses.
 */"""


def rust_char(code: int) -> str:
    if code == ord("'"):
        return "'\\''"
    if code == ord("\\"):
        return "'\\\\'"
    if 0x20 <= code < 0x7F:
        return f"'{chr(code)}'"
    return f"'\\u{{{code:04x}}}'"


def render_face(font: Font) -> str:
    glyph_ids = font.glyph_ids()
    advances = font.advances()
    entries = [
        f"            ({rust_char(code)}, {advances[glyph_ids[code]]}),"
        for code in characters()
        if code in glyph_ids
    ]
    return "\n".join(
        [
            f"    // {font.path.stem}",
            "    FontFace {",
            f"        weight: {font.weight()},",
            f"        units_per_em: {font.units_per_em()},",
            f"        cap_height: {font.cap_height()},",
            f"        descender: {font.descender()},",
            f"        default_advance: {font.average_advance()},",
            "        advances: &[",
            *entries,
            "        ],",
            "    },",
        ]
    )


def main() -> None:
    if len(sys.argv) < 3:
        sys.exit(__doc__)
    output = Path(sys.argv[1])
    fonts = [Font(Path(path)) for path in sys.argv[2:]]
    sources = ", ".join(font.path.name for font in fonts)
    marker = "@" + "generated"
    lines = [
        RUST_LICENSE_HEADER,
        "",
        f"// {marker} by scripts/generate_font_metrics.py from {sources}.",
        "",
        "use super::FontFace;",
        "",
        "/// Faces available to the renderer, ordered by weight.",
        "pub(super) const FACES: &[FontFace] = &[",
        *[render_face(font) for font in sorted(fonts, key=Font.weight)],
        "];",
        "",
    ]
    output.write_text("\n".join(lines))


if __name__ == "__main__":
    main()
