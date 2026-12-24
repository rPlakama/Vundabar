#!/usr/bin/env python3
"""Generate Vundabar's committed, deterministic test fixtures.

Writes (or, with --check, rebuilds in a temp dir and byte-compares against):

  tests/fixtures/watch-library/   Films + Series tree read by the Watch scanner/probe
  tests/fixtures/read-library/    manga CBZ pages + novels (EPUB/FB2/HTML/TXT/DOCX/RTF/PDF)
  tests/fixtures/security/        malicious-svg.epub XSS regression fixture

Everything is deterministic: fixed ZIP timestamps, fixed PNG pixel patterns,
single-threaded x264 with `-fflags +bitexact`, fixed ffmpeg encoder settings, and
one hand-built 1004-byte TTF text fixture. Only the Python standard library plus
ffmpeg/ffprobe (and, for the optional PDF render check, mutool) are used.

Run inside the Nix dev shell so ffmpeg/ffprobe/mutool are on PATH:

    nix develop -c python3 scripts/make-fixtures.py
    bash scripts/make-fixtures.sh            # same, auto-enters the dev shell
    bash scripts/make-fixtures.sh --check    # verify committed fixtures are byte-identical

Do not hand-edit the generated files; run the generator instead.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import zipfile
import zlib
from pathlib import Path
from xml.etree import ElementTree as ET

ROOT = Path(__file__).resolve().parents[1]
FIXTURES = ROOT / "tests" / "fixtures"
GENERATED_DIRS = ("watch-library", "read-library", "security")
ZIP_DATE = (2024, 1, 1, 0, 0, 0)
JPEG_QUALITY = 4
MAX_TOTAL_BYTES = 2 * 1024 * 1024  # keep tests/fixtures well under 2 MiB

# Namespaces used by verification.
XHTML = "{http://www.w3.org/1999/xhtml}"
OPF = "{http://www.idpf.org/2007/opf}"
DC = "{http://purl.org/dc/elements/1.1/}"
SVG = "{http://www.w3.org/2000/svg}"
CONTAINER = "{urn:oasis:names:tc:opendocument:xmlns:container}"
FB2 = "{http://www.gribuser.ru/xml/fictionbook/2.0}"
WORD = "{http://schemas.openxmlformats.org/wordprocessingml/2006/main}"
EPUB_MIMETYPE = b"application/epub+zip"

_FFMPEG = "ffmpeg"
_FFPROBE = "ffprobe"
_MUTOOL: str | None = None


class FixtureError(RuntimeError):
    """A fixture could not be generated or failed verification."""


# ---------------------------------------------------------------------------
# Tooling / filesystem helpers
# ---------------------------------------------------------------------------


def _find_tool(name: str, env_var: str, *, required: bool) -> str | None:
    candidate = os.environ.get(env_var, name)
    path = shutil.which(candidate)
    if path is None and required:
        raise FixtureError(
            f"required tool {name!r} was not found on PATH. Run inside the pinned Nix dev shell: "
            "`nix develop -c python3 scripts/make-fixtures.py` or `bash scripts/make-fixtures.sh` "
            f"(or point {env_var} at a binary)."
        )
    return path


def _resolve_tools() -> None:
    global _FFMPEG, _FFPROBE, _MUTOOL
    _FFMPEG = _find_tool("ffmpeg", "FFMPEG", required=True) or "ffmpeg"
    _FFPROBE = _find_tool("ffprobe", "FFPROBE", required=True) or "ffprobe"
    _MUTOOL = _find_tool("mutool", "MUTOOL", required=False)


def _run(cmd: list[str]) -> str:
    proc = subprocess.run(cmd, capture_output=True, text=True)
    if proc.returncode != 0:
        raise FixtureError(
            f"command failed with exit code {proc.returncode}: {' '.join(cmd)}\n{proc.stderr.strip()}"
        )
    return proc.stdout


def _ffmpeg(args: list[str]) -> None:
    _run([_FFMPEG, "-nostdin", "-hide_banner", "-loglevel", "error", "-y", *args])


def _probe(path: Path) -> dict:
    out = _run(
        [
            _FFPROBE,
            "-v",
            "error",
            "-print_format",
            "json",
            "-show_format",
            "-show_streams",
            "-show_chapters",
            str(path),
        ]
    )
    return json.loads(out)


def _write(path: Path, data: bytes) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data)


def _write_text(path: Path, text: str) -> None:
    _write(path, text.encode("utf-8"))


def _check(condition: bool, message: str) -> None:
    if not condition:
        raise FixtureError(f"verification failed: {message}")


def _fmt_size(size: int) -> str:
    return f"{size / 1024:.1f} KiB" if size >= 1024 else f"{size} B"


def _clean_generated(target: Path) -> None:
    """Remove only the generated trees; README.md and other hand-written files survive."""
    for rel_dir in GENERATED_DIRS:
        path = target / rel_dir
        if path.exists():
            shutil.rmtree(path)


# ---------------------------------------------------------------------------
# Images: pure-Python RGB canvas -> PNG (stdlib) or JPEG (ffmpeg)
# ---------------------------------------------------------------------------


def _lerp(a: tuple[int, int, int], b: tuple[int, int, int], t: float) -> tuple[int, int, int]:
    return (
        round(a[0] + (b[0] - a[0]) * t),
        round(a[1] + (b[1] - a[1]) * t),
        round(a[2] + (b[2] - a[2]) * t),
    )


class Canvas:
    """Tiny RGB raster canvas; shapes are integer-only so output is deterministic."""

    def __init__(self, width: int, height: int, color: tuple[int, int, int] = (0, 0, 0)):
        self.width = width
        self.height = height
        self.buf = bytearray(bytes(color) * (width * height))

    def _put(self, x: int, y: int, rgb: tuple[int, int, int]) -> None:
        if 0 <= x < self.width and 0 <= y < self.height:
            offset = (y * self.width + x) * 3
            self.buf[offset : offset + 3] = bytes(rgb)

    def vgradient(self, top: tuple[int, int, int], bottom: tuple[int, int, int]) -> None:
        stride = self.width * 3
        for y in range(self.height):
            t = y / (self.height - 1)
            self.buf[y * stride : (y + 1) * stride] = bytes(_lerp(top, bottom, t)) * self.width

    def hgradient(self, left: tuple[int, int, int], right: tuple[int, int, int]) -> None:
        row = bytearray()
        for x in range(self.width):
            row += bytes(_lerp(left, right, x / (self.width - 1)))
        for y in range(self.height):
            self.buf[y * self.width * 3 : (y + 1) * self.width * 3] = row

    def rect(self, x: int, y: int, width: int, height: int, rgb: tuple[int, int, int]) -> None:
        for yy in range(max(0, y), min(self.height, y + height)):
            for xx in range(max(0, x), min(self.width, x + width)):
                self._put(xx, yy, rgb)

    def circle(self, cx: int, cy: int, radius: int, rgb: tuple[int, int, int]) -> None:
        radius_sq = radius * radius
        for yy in range(max(0, cy - radius), min(self.height, cy + radius + 1)):
            dy = yy - cy
            for xx in range(max(0, cx - radius), min(self.width, cx + radius + 1)):
                dx = xx - cx
                if dx * dx + dy * dy <= radius_sq:
                    self._put(xx, yy, rgb)


def _png_bytes(canvas: Canvas) -> bytes:
    """Encode an RGB canvas as an 8-bit PNG (filter 0 scanlines, zlib level 9)."""
    stride = canvas.width * 3
    raw = bytearray()
    for y in range(canvas.height):
        raw.append(0)
        raw += canvas.buf[y * stride : (y + 1) * stride]

    def chunk(tag: bytes, data: bytes) -> bytes:
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)

    header = struct.pack(">IIBBBBB", canvas.width, canvas.height, 8, 2, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(bytes(raw), 9)) + chunk(b"IEND", b"")


def _jpeg_bytes(canvas: Canvas, work: Path, stem: str) -> bytes:
    """Convert a canvas to baseline JPEG through ffmpeg (deterministic with bitexact)."""
    work.mkdir(parents=True, exist_ok=True)
    source = work / f"{stem}.png"
    target = work / f"{stem}.jpg"
    source.write_bytes(_png_bytes(canvas))
    _ffmpeg(
        [
            "-i",
            str(source),
            "-frames:v",
            "1",
            "-q:v",
            str(JPEG_QUALITY),
            "-pix_fmt",
            "yuvj420p",
            "-fflags",
            "+bitexact",
            "-flags:v",
            "+bitexact",
            str(target),
        ]
    )
    return target.read_bytes()


# Artwork recipes: non-trivial teal/orange/violet gradients with a few flat shapes,
# text-free so the only "content" is colour (useful for HCT palette extraction).
def _film_poster() -> Canvas:
    canvas = Canvas(320, 480)
    canvas.vgradient((15, 118, 110), (249, 115, 22))
    canvas.circle(232, 132, 58, (254, 243, 199))
    canvas.rect(0, 412, 320, 68, (15, 23, 42))
    canvas.rect(32, 436, 150, 10, (254, 243, 199))
    canvas.rect(32, 456, 96, 8, (249, 115, 22))
    return canvas


def _film_backdrop() -> Canvas:
    canvas = Canvas(640, 360)
    canvas.hgradient((11, 59, 92), (249, 115, 22))
    canvas.circle(500, 120, 72, (254, 243, 199))
    canvas.rect(0, 304, 640, 56, (15, 23, 42))
    canvas.rect(48, 320, 160, 10, (254, 243, 199))
    return canvas


def _show_poster() -> Canvas:
    canvas = Canvas(320, 480)
    canvas.vgradient((49, 46, 129), (219, 39, 119))
    canvas.circle(96, 132, 54, (224, 231, 255))
    canvas.rect(0, 412, 320, 68, (15, 23, 42))
    canvas.rect(32, 436, 170, 10, (224, 231, 255))
    canvas.rect(32, 456, 110, 8, (236, 72, 153))
    return canvas


def _show_backdrop() -> Canvas:
    canvas = Canvas(640, 360)
    canvas.hgradient((15, 23, 42), (245, 158, 11))
    canvas.circle(170, 112, 66, (254, 243, 199))
    canvas.rect(0, 304, 640, 56, (15, 23, 42))
    canvas.rect(470, 236, 120, 60, (15, 118, 110))
    return canvas


def _manga_cover() -> Canvas:
    canvas = Canvas(400, 600)
    canvas.vgradient((131, 24, 67), (245, 158, 11))
    canvas.circle(200, 250, 120, (253, 242, 248))
    canvas.rect(0, 510, 400, 90, (41, 37, 36))
    canvas.rect(56, 540, 190, 12, (253, 242, 248))
    canvas.rect(56, 566, 120, 8, (245, 158, 11))
    return canvas


def _novel_cover() -> Canvas:
    canvas = Canvas(400, 600)
    canvas.vgradient((20, 83, 45), (250, 204, 21))
    canvas.circle(292, 150, 64, (240, 253, 244))
    canvas.rect(0, 510, 400, 90, (5, 46, 22))
    canvas.rect(56, 540, 210, 12, (240, 253, 244))
    canvas.rect(56, 566, 130, 8, (250, 204, 21))
    return canvas


# Manga pages: solid background + flat shapes (text-free, distinct per page).
_MANGA_PALETTES = (
    ((15, 118, 110), (249, 115, 22), (254, 243, 199), (15, 23, 42)),  # teal / orange / cream / ink
    ((194, 65, 12), (13, 148, 136), (255, 247, 237), (28, 25, 23)),  # burnt orange / teal / white / ink
    ((76, 29, 149), (245, 158, 11), (237, 233, 254), (30, 27, 75)),  # violet / amber / lavender / indigo
    ((30, 58, 138), (236, 72, 153), (224, 242, 254), (15, 23, 42)),  # blue / pink / sky / ink
    ((20, 83, 45), (250, 204, 21), (240, 253, 244), (5, 46, 22)),  # forest / yellow / mint / dark green
    ((131, 24, 67), (245, 158, 11), (253, 242, 248), (41, 37, 36)),  # magenta / amber / pink-white / ink
)


def _manga_page(variant: int) -> Canvas:
    background, accent, light, ink = _MANGA_PALETTES[variant % len(_MANGA_PALETTES)]
    canvas = Canvas(400, 600, background)
    shape = variant % 3
    if shape == 0:
        canvas.circle(200, 250, 110, accent)
        canvas.rect(40, 500, 320, 60, ink)
        canvas.circle(72, 88, 28, light)
    elif shape == 1:
        canvas.rect(60, 140, 280, 300, accent)
        canvas.circle(200, 300, 72, ink)
        canvas.rect(40, 60, 200, 26, light)
    else:
        canvas.rect(60, 120, 60, 360, accent)
        canvas.rect(170, 180, 60, 300, ink)
        canvas.rect(280, 140, 60, 340, light)
        canvas.rect(0, 520, 400, 80, ink)
    return canvas


def _manga_pages(work: Path, stem: str, variant_base: int) -> list[tuple[str, bytes]]:
    pages: list[tuple[str, bytes]] = []
    for index, name in enumerate(("001.png", "002.jpg", "003.png")):
        canvas = _manga_page(variant_base + index)
        data = _png_bytes(canvas) if name.endswith(".png") else _jpeg_bytes(canvas, work, f"{stem}-{index}")
        pages.append((name, data))
    return pages


def build_manga(target: Path, work: Path) -> None:
    work.mkdir(parents=True, exist_ok=True)
    root = target / "read-library" / "manga"
    series = root / "Test Manga"
    chapters = [
        ("Vol. 1 Ch. 1.cbz", 0, "vol1-ch1"),
        ("Vol. 1 Ch. 2.cbz", 3, "vol1-ch2"),
        ("Vol. 2 Ch. 10.5.cbz", 1, "vol2-ch10-5"),
    ]
    for filename, variant_base, stem in chapters:
        _write_zip(series / filename, _manga_pages(work, stem, variant_base))
    _write(series / "cover.jpg", _jpeg_bytes(_manga_cover(), work, "manga-cover"))
    _write_zip(root / "Solo Comic.cbz", _manga_pages(work, "solo-comic", 4))


# ---------------------------------------------------------------------------
# Minimal deterministic TrueType font for the MKV font attachment
# ---------------------------------------------------------------------------


def _ttf_checksum(data: bytes) -> int:
    padded = data + b"\x00" * ((4 - len(data) % 4) % 4)
    total = 0
    for offset in range(0, len(padded), 4):
        total = (total + struct.unpack(">I", padded[offset : offset + 4])[0]) & 0xFFFFFFFF
    return total


def _ttf_glyph(contours: list[list[tuple[int, int]]]) -> bytes:
    """Encode a simple glyph (all points on-curve, 16-bit coordinate deltas)."""
    if not contours:
        return struct.pack(">hhhhh", 0, 0, 0, 0, 0)
    points = [point for contour in contours for point in contour]
    xs = [x for x, _ in points]
    ys = [y for _, y in points]
    out = bytearray(struct.pack(">hhhhh", len(contours), min(xs), min(ys), max(xs), max(ys)))
    ends: list[int] = []
    count = 0
    for contour in contours:
        count += len(contour)
        ends.append(count - 1)
    out += struct.pack(">%dH" % len(ends), *ends)
    out += struct.pack(">H", 0)  # instructionLength
    out += bytes([0x01] * len(points))  # ON_CURVE_POINT, 16-bit deltas
    for axis in (0, 1):
        previous = 0
        for point in points:
            out += struct.pack(">h", point[axis] - previous)
            previous = point[axis]
    return bytes(out)


def _build_fixture_ttf() -> bytes:
    """Build a tiny valid TrueType font (1004 bytes) for the MKV attachment.

    Three glyphs: .notdef (filled box), space, and 'A' (filled triangle). It is
    a real SFNT accepted by FreeType/fontconfig and Chromium's OTS sanitizer
    (see tests/fixtures/README.md). It is intentionally not a text typeface:
    fixture subtitle cues avoid capital 'A' so fallback rendering stays clean.
    """
    units_per_em = 1000
    glyphs = [
        [[(100, 0), (100, 700), (600, 700), (600, 0)]],  # .notdef
        [],  # space
        [[(100, 0), (300, 700), (500, 0)]],  # 'A'
    ]
    glyph_data = []
    for glyph in glyphs:
        raw = _ttf_glyph(glyph)
        glyph_data.append(raw + b"\x00" * ((4 - len(raw) % 4) % 4))
    glyf = b"".join(glyph_data)
    loca_offsets = [0]
    for blob in glyph_data:
        loca_offsets.append(loca_offsets[-1] + len(blob))
    loca = struct.pack(">%dI" % len(loca_offsets), *loca_offsets)

    hmtx = b"".join(struct.pack(">Hh", advance, lsb) for advance, lsb in ((1000, 100), (500, 0), (1000, 100)))

    # cmap format 4: U+0020 -> gid 1, U+0041 -> gid 2, 0xFFFF terminator.
    segments = ((0x20, 0x20, (1 - 0x20) & 0xFFFF), (0x41, 0x41, (2 - 0x41) & 0xFFFF), (0xFFFF, 0xFFFF, 1))
    seg_count = len(segments)
    cmap_body = (
        struct.pack(">%dH" % seg_count, *(end for _, end, _ in segments))
        + struct.pack(">H", 0)
        + struct.pack(">%dH" % seg_count, *(start for start, _, _ in segments))
        + struct.pack(">%dH" % seg_count, *(delta for _, _, delta in segments))
        + struct.pack(">%dH" % seg_count, *([0] * seg_count))
    )
    subtable = struct.pack(">HHHHHHH", 4, 14 + len(cmap_body), 0, seg_count * 2, 4, 1, 2) + cmap_body
    cmap = struct.pack(">HHHHI", 0, 1, 3, 1, 12) + subtable

    names = {
        0: "Fixture font for Vundabar tests. Public domain.",
        1: "Vundabar Fixture Sans",
        2: "Regular",
        3: "Vundabar Fixture Sans Regular",
        4: "Vundabar Fixture Sans",
        5: "Version 1.000",
        6: "VundabarFixtureSans-Regular",
    }
    records = bytearray()
    strings = bytearray()
    for name_id in sorted(names):
        raw = names[name_id].encode("utf-16-be")
        records += struct.pack(">HHHHHH", 3, 1, 0x0409, name_id, len(raw), len(strings))
        strings += raw
    name = struct.pack(">HHH", 0, len(names), 6 + 12 * len(names)) + bytes(records) + bytes(strings)

    os2 = struct.pack(
        ">HhHHHhhhhhhhhhhh",
        4, 1000, 400, 5, 0,
        650, 600, 0, 75, 650, 600, 0, 350, 50, 250, 0,
    )
    os2 += bytes(10)  # panose
    os2 += struct.pack(">IIII", 0x00000001, 0, 0, 0)  # Basic Latin
    os2 += b"VNDB"
    os2 += struct.pack(">HHHhhhHH", 0x0040, 0x20, 0x41, 800, -200, 0, 800, 200)
    os2 += struct.pack(">II", 0x00000001, 0)
    os2 += struct.pack(">hhHHH", 500, 700, 0, 0x20, 0)
    assert len(os2) == 96

    head = struct.pack(
        ">IIIIHHQQhhhhHHhhh",
        0x00010000, 0x00010000, 0, 0x5F0F3CF5, 0x000B, units_per_em,
        0, 0, 0, 0, 600, 700, 0, 8, 2, 1, 0,
    )
    assert len(head) == 54

    hhea = struct.pack(
        ">IhhhHhhhhhhhhhhhH",
        0x00010000, 800, -200, 0, 1000, 0, 400, 600, 1, 0, 0, 0, 0, 0, 0, 0, 3,
    )
    assert len(hhea) == 36

    maxp = struct.pack(
        ">IHHHHHHHHHHHHHH",
        0x00010000, len(glyphs), 4, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0,
    )
    assert len(maxp) == 32

    post = struct.pack(">IIhhIIIII", 0x00030000, 0, -100, 50, 0, 0, 0, 0, 0)
    assert len(post) == 32

    tables = {
        b"OS/2": os2,
        b"cmap": cmap,
        b"glyf": glyf,
        b"head": head,
        b"hhea": hhea,
        b"hmtx": hmtx,
        b"loca": loca,
        b"maxp": maxp,
        b"name": name,
        b"post": post,
    }
    tags = sorted(tables)
    entry_selector = len(tags).bit_length() - 1
    search_range = (1 << entry_selector) * 16
    range_shift = len(tags) * 16 - search_range
    offset = 12 + 16 * len(tags)
    directory = b""
    blobs: list[bytes] = []
    head_offset = 0
    for tag in tags:
        data = tables[tag]
        if tag == b"head":
            head_offset = offset
        directory += struct.pack(">4sIII", tag, _ttf_checksum(data), offset, len(data))
        padded = data + b"\x00" * ((4 - len(data) % 4) % 4)
        blobs.append(padded)
        offset += len(padded)
    sfnt = struct.pack(">IHHHH", 0x00010000, len(tags), search_range, entry_selector, range_shift) + directory + b"".join(blobs)
    adjustment = (0xB1B0AFBA - _ttf_checksum(sfnt)) & 0xFFFFFFFF
    out = bytearray(sfnt)
    struct.pack_into(">I", out, head_offset + 8, adjustment)
    return bytes(out)


# ---------------------------------------------------------------------------
# ZIP helper (fixed timestamps + permissions so archives are byte-reproducible)
# ---------------------------------------------------------------------------


def _write_zip(path: Path, entries: list[tuple[str, bytes]], *, stored_first: str | None = None) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(path, "w") as archive:
        for name, data in entries:
            info = zipfile.ZipInfo(name, date_time=ZIP_DATE)
            info.create_system = 3  # Unix
            info.external_attr = (0o100644 & 0xFFFF) << 16
            info.compress_type = zipfile.ZIP_STORED if name == stored_first else zipfile.ZIP_DEFLATED
            archive.writestr(info, data, compresslevel=9)


# ---------------------------------------------------------------------------
# Watch library
# ---------------------------------------------------------------------------

# 1.5 s, 320x180, 24 fps test pattern; the same source for every video keeps
# playback visually distinct per fixture only by its title/audio tone.
_TESTSRC = "testsrc2=size=320x180:rate=24:duration=1.5"
_VIDEO_ARGS = [
    "-c:v", "libx264", "-preset", "veryfast", "-crf", "30", "-profile:v", "main",
    "-pix_fmt", "yuv420p", "-g", "24", "-threads", "1",
]
_AUDIO_ARGS = ["-c:a", "aac", "-b:a", "64k", "-ac", "2", "-ar", "48000"]
_BITEXACT = ["-fflags", "+bitexact", "-flags:v", "+bitexact", "-flags:a", "+bitexact"]


def _sine(frequency: int) -> str:
    return f"sine=frequency={frequency}:sample_rate=48000:duration=1.5"


_FILM_NFO = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<movie>
  <title>Test Film</title>
  <year>2020</year>
  <plot>A tiny deterministic film used to exercise Vundabar's Watch pipeline: scanning, probing, NFO parsing, artwork and playback.</plot>
  <genre>Drama</genre>
  <genre>Sci-Fi</genre>
  <studio>Fixture Studio</studio>
  <tag>fixture</tag>
  <tag>sci-fi</tag>
  <actor>
    <name>Ada Actor</name>
    <role>Lead</role>
  </actor>
  <director>Dana Director</director>
  <rating>7.5</rating>
</movie>
"""

_TVSHOW_NFO = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<tvshow>
  <title>Test Show</title>
  <year>2021</year>
  <plot>A tiny deterministic series used to exercise Vundabar's Watch pipeline: seasons, episodes, multi-stream MKV probing, chapters, attachments and subtitles.</plot>
  <genre>Drama</genre>
  <studio>Fixture Studio</studio>
  <tag>fixture</tag>
</tvshow>
"""

# Cues avoid capital 'A' so a player that applies the tiny attached font still
# falls back to system glyphs for every letter in the cue text.
_FILM_SRT = """1
00:00:00,000 --> 00:00:00,700
Welcome to the fixture film.

2
00:00:00,800 --> 00:00:01,400
Enjoy the deterministic frames.
"""

_E01_EN_SRT = """1
00:00:00,000 --> 00:00:00,700
External subtitle cue one.

2
00:00:00,800 --> 00:00:01,400
External subtitle cue two.
"""

_EMBEDDED_SRT = """1
00:00:00,000 --> 00:00:00,700
Embedded subtitle cue one.

2
00:00:00,800 --> 00:00:01,400
Embedded subtitle cue two.
"""

_E01_CHAPTERS = """;FFMETADATA1

[CHAPTER]
TIMEBASE=1/1000
START=0
END=750
title=Opening

[CHAPTER]
TIMEBASE=1/1000
START=750
END=1500
title=Closing
"""


def _encode_mp4(path: Path, title: str, frequency: int) -> None:
    """Film / S02E01: H.264 Main + AAC stereo, faststart (moov before mdat)."""
    path.parent.mkdir(parents=True, exist_ok=True)
    _ffmpeg(
        [
            "-f", "lavfi", "-i", _TESTSRC,
            "-f", "lavfi", "-i", _sine(frequency),
            "-map", "0:v:0", "-map", "1:a:0",
            *_VIDEO_ARGS, *_AUDIO_ARGS,
            "-metadata", f"title={title}",
            "-metadata:s:a:0", "language=eng",
            "-metadata:s:a:0", "title=English",
            "-disposition:a:0", "default",
            "-movflags", "+faststart",
            *_BITEXACT,
            "-shortest", str(path),
        ]
    )


def _encode_mkv_simple(path: Path, title: str, frequency: int) -> None:
    """E02: H.264 Main + one AAC stereo track; no subtitles, chapters or attachments."""
    path.parent.mkdir(parents=True, exist_ok=True)
    _ffmpeg(
        [
            "-f", "lavfi", "-i", _TESTSRC,
            "-f", "lavfi", "-i", _sine(frequency),
            "-map", "0:v:0", "-map", "1:a:0",
            *_VIDEO_ARGS, *_AUDIO_ARGS,
            "-metadata", f"title={title}",
            "-metadata:s:a:0", "language=eng",
            "-metadata:s:a:0", "title=English",
            "-disposition:a:0", "default",
            *_BITEXACT,
            str(path),
        ]
    )


def _encode_mkv_e01(path: Path, work: Path, font: bytes) -> None:
    """E01: two AAC audio tracks (eng default + jpn), embedded subrip (eng), 2 chapters, TTF attachment."""
    path.parent.mkdir(parents=True, exist_ok=True)
    work.mkdir(parents=True, exist_ok=True)
    embedded_srt = work / "embedded-e01.srt"
    chapters = work / "e01-chapters.ffmeta"
    font_path = work / "Font.ttf"
    embedded_srt.write_text(_EMBEDDED_SRT, encoding="utf-8")
    chapters.write_text(_E01_CHAPTERS, encoding="utf-8")
    font_path.write_bytes(font)
    _ffmpeg(
        [
            "-f", "lavfi", "-i", _TESTSRC,
            "-f", "lavfi", "-i", _sine(440),
            "-f", "lavfi", "-i", _sine(660),
            "-i", str(embedded_srt),
            "-i", str(chapters),
            "-map", "0:v:0", "-map", "1:a:0", "-map", "2:a:0", "-map", "3:0",
            "-map_chapters", "4",
            *_VIDEO_ARGS, *_AUDIO_ARGS,
            "-c:s", "srt",
            "-metadata", "title=Test Show S01E01",
            "-metadata:s:a:0", "language=eng", "-metadata:s:a:0", "title=English",
            "-metadata:s:a:1", "language=jpn", "-metadata:s:a:1", "title=Japanese",
            "-metadata:s:s:0", "language=eng", "-metadata:s:s:0", "title=English",
            "-disposition:a:0", "default", "-disposition:a:1", "0", "-disposition:s:0", "0",
            "-attach", str(font_path),
            "-metadata:s:t", "mimetype=font/ttf",
            "-metadata:s:t", "filename=Font.ttf",
            *_BITEXACT,
            str(path),
        ]
    )


def build_watch(target: Path, work: Path) -> None:
    work.mkdir(parents=True, exist_ok=True)
    root = target / "watch-library"
    film = root / "Films" / "Test Film (2020)"
    _encode_mp4(film / "Test Film (2020).mp4", "Test Film", 440)
    _write_text(film / "Test Film (2020).nfo", _FILM_NFO)
    _write(film / "poster.jpg", _jpeg_bytes(_film_poster(), work, "film-poster"))
    _write(film / "backdrop.jpg", _jpeg_bytes(_film_backdrop(), work, "film-backdrop"))
    _write_text(film / "Test Film (2020).srt", _FILM_SRT)

    show = root / "Series" / "Test Show"
    _write_text(show / "tvshow.nfo", _TVSHOW_NFO)
    _write(show / "poster.jpg", _jpeg_bytes(_show_poster(), work, "show-poster"))
    _write(show / "backdrop.jpg", _jpeg_bytes(_show_backdrop(), work, "show-backdrop"))
    season1 = show / "Season 01"
    _encode_mkv_e01(season1 / "Test.Show.S01E01.1080p.mkv", work, _build_fixture_ttf())
    _write_text(season1 / "Test.Show.S01E01.en.srt", _E01_EN_SRT)
    _encode_mkv_simple(season1 / "Test.Show.S01E02.1080p.mkv", "Test Show S01E02", 520)
    _encode_mp4(show / "Season 02" / "Test.Show.S02E01.1080p.mp4", "Test Show S02E01", 440)


# ---------------------------------------------------------------------------
# Novels library: shared XML/EPUB scaffolding + hand-written formats
# ---------------------------------------------------------------------------

_CONTAINER_XML = """<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>
"""

_BOOK_CSS = """/* Fixture stylesheet: no @import, no external fonts, no url() fetches. */
body {
  margin: 0 auto;
  max-width: 36em;
  padding: 1.5em 1.25em;
  font-family: Georgia, "Times New Roman", serif;
  line-height: 1.6;
}
h1 {
  font-size: 1.5em;
  line-height: 1.25;
  margin: 0 0 1em;
}
p {
  margin: 0 0 1em;
}
img {
  display: block;
  max-width: 100%;
  height: auto;
  margin: 1.5em auto;
}
figure {
  margin: 1.5em 0;
}
figcaption {
  font-size: 0.875em;
  text-align: center;
}
"""

_SCENE_SVG = """<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 120 80" width="120" height="80" role="img" aria-labelledby="scene-title">
  <title id="scene-title">A pale sun above dark hills</title>
  <rect x="0" y="0" width="120" height="80" fill="#0f766e"/>
  <circle cx="86" cy="24" r="12" fill="#fef3c7"/>
  <path d="M0 64 L28 42 L52 60 L78 38 L120 66 L120 80 L0 80 Z" fill="#0f172a"/>
</svg>
"""

_CH1_BLOCKS = [
    "<h1>Chapter 1: The Beginning</h1>",
    "<p>The town of Marrow Bay woke slowly, as if the tide itself had to coax it into the day. Gulls circled the clock tower while the baker propped open her shutters and the first ferry groaned away from the pier.</p>",
    "<p>Mira had inherited the old lighthouse from a grandmother she barely remembered. The solicitor called it a gift; the neighbors called it a liability. Either way, it was hers now, keys and all.</p>",
    "<p>She climbed the ninety-two steps that first morning with a lantern in one hand and a letter in the other. The letter was addressed to no one and signed only with the initials R. W.</p>",
    "<p>At the top, where the great lens should have been, she found a small brass compass and a note that read: Begin where the light used to be.</p>",
]

_CH2_BLOCKS = [
    "<h1>Chapter 2: The Middle</h1>",
    "<p>The compass did not point north. It pointed toward the café on the corner—where the harbor fog never quite lifted—and so Mira followed it, one careful step at a time.</p>",
    """<figure>
    <img src="../images/scene.svg" alt="A pale sun above dark hills"/>
    <figcaption>A pale sun above dark hills.</figcaption>
  </figure>""",
    "<p>By noon she had met the regulars: a retired ferry captain, a girl who repaired sails, and a man who insisted he was only passing through. Each of them knew a different piece of the story.</p>",
    "<p>When the fog finally thinned, the compass needle swung toward the hills and settled on a narrow path behind the café. Mira wrote the directions on the back of the letter and went home to sleep.</p>",
]

_CH3_BLOCKS = [
    "<h1>Chapter 3: The End</h1>",
    "<p>The path ended at a stone hut with a tin roof and a single window glowing amber against the dusk. Inside, an old woman was pouring tea for two, as though she had been expecting company for years.</p>",
    "<p>They talked until the stars came out. The woman explained the compass, the letter, and the lighthouse that had once guided every boat safely home. Mira listened, and the town below began to make sense.</p>",
    "<p>When she returned to the tower the next morning, the lens was already polished and the lamp was lit. Marrow Bay had its light back, and Mira had a place to begin again.</p>",
]

_NOVEL_OPF = """<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="book-id" xml:lang="en">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="book-id">urn:uuid:7b1e4c2a-3d5f-4a6b-8c7d-9e0f1a2b3c4d</dc:identifier>
    <dc:title>Test Novel</dc:title>
    <dc:creator id="creator">Riley Writer</dc:creator>
    <dc:language>en</dc:language>
    <dc:publisher>Fixture Press</dc:publisher>
    <dc:date>2024-01-01</dc:date>
    <dc:description>A short deterministic novel fixture for Vundabar's reflowable reader tests.</dc:description>
    <meta property="dcterms:modified">2024-01-01T00:00:00Z</meta>
    <meta name="cover" content="cover-image"/>
  </metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="cover-image" href="images/cover.jpg" media-type="image/jpeg" properties="cover-image"/>
    <item id="scene-image" href="images/scene.svg" media-type="image/svg+xml"/>
    <item id="style" href="styles/book.css" media-type="text/css"/>
    <item id="chapter1" href="text/chapter1.xhtml" media-type="application/xhtml+xml"/>
    <item id="chapter2" href="text/chapter2.xhtml" media-type="application/xhtml+xml"/>
    <item id="chapter3" href="text/chapter3.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine>
    <itemref idref="chapter1"/>
    <itemref idref="chapter2"/>
    <itemref idref="chapter3"/>
  </spine>
</package>
"""

_STANDALONE_STORY = """The Standalone Story

The lighthouse keeper had been gone for three winters, and still the lamp burned every evening at dusk. No one admitted to lighting it, and no one admitted to minding.

On the coldest night of the year, a traveler knocked at the keeper's door and found it unlocked. Inside, a kettle hummed on the stove and a single chair waited by the window—as if someone had stepped out only a moment before.

The traveler stayed until morning. When the sun rose over the harbor, the lamp went dark for the first time in three years, and the town below woke to the smell of coffee and the sound of a door closing softly.
"""

_FB2_TALE = """<?xml version="1.0" encoding="utf-8"?>
<FictionBook xmlns="http://www.gribuser.ru/xml/fictionbook/2.0">
  <description>
    <title-info>
      <genre>prose_classic</genre>
      <author>
        <first-name>Nora</first-name>
        <last-name>Novelist</last-name>
      </author>
      <book-title>Annotated Tale</book-title>
      <annotation>
        <p>A short annotated tale used to exercise Vundabar's FictionBook adapter.</p>
      </annotation>
      <date value="2022-05-01">2022</date>
      <lang>en</lang>
    </title-info>
    <document-info>
      <author>
        <nickname>vundabar-fixtures</nickname>
      </author>
      <program-used>scripts/make-fixtures.py</program-used>
      <date value="2024-01-01">2024</date>
      <id>vundabar-fixture-annotated-tale</id>
      <version>1.0</version>
    </document-info>
  </description>
  <body>
    <title>
      <p>Annotated Tale</p>
    </title>
    <section>
      <title>
        <p>Chapter 1</p>
      </title>
      <p>The archivist found the notebook behind a loose brick in the cellar, its cover soft with damp and its pages crowded with a tidy, slanting hand.</p>
      <p>Every entry began with the same phrase: 'The tide remembers what the town forgets.' She copied the line into her own ledger and underlined it twice.</p>
      <p>By evening she had mapped three decades of small mysteries, each one annotated in the margins with a question mark and a date.</p>
    </section>
    <section>
      <title>
        <p>Chapter 2</p>
      </title>
      <p>The notebook's final pages described a café near the harbor where the regulars traded stories for coffee and never wrote anything down.</p>
      <p>When the archivist pushed open the door, the room fell quiet in a way that felt less like suspicion than recognition.</p>
      <p>She ordered a cup, opened the notebook to the last page, and read the final line aloud. Somewhere in the back, a chair scraped against the floor.</p>
    </section>
  </body>
</FictionBook>
"""

_HTML_TALE = """<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>Brief HTML Tale</title>
</head>
<body>
<h1>Brief HTML Tale</h1>
<p>The morning fog lifted slowly from the harbor, revealing a row of bright sails and a sky the color of wet slate.</p>
<p onclick="alert('inline handler')">This paragraph deliberately carries an inline event handler that the sanitizer must strip.</p>
<p>The link below points at a javascript: URL; the sanitizer must neutralize it. <a href="javascript:alert('link')">Unsafe link</a>.</p>
<script>alert(1)</script>
</body>
</html>
"""

_RTF_NOTE = """{\\rtf1\\ansi\\ansicpg1252\\deff0{\\fonttbl{\\f0\\fswiss\\fcharset0 Helvetica;}}
\\pard\\sa160\\fs32\\b Legacy Note\\b0\\par
\\pard\\sa120\\fs22 This note was written for a reader that only understands RTF. It has one heading and three short paragraphs.\\par
\\pard\\sa120\\fs22 The second paragraph tests that control words do not leak into the sanitized output.\\par
\\pard\\sa120\\fs22 The third paragraph ends the note. A closing brace finishes the document.\\par
}
"""

_DOCX_CONTENT_TYPES = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
  <Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>
  <Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/>
</Types>
"""

_DOCX_ROOT_RELS = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/>
</Relationships>
"""

_DOCX_CORE = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:dcterms="http://purl.org/dc/terms/" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
  <dc:title>Sample Document</dc:title>
  <dc:creator>Riley Writer</dc:creator>
  <cp:lastModifiedBy>Fixture Generator</cp:lastModifiedBy>
  <dcterms:created xsi:type="dcterms:W3CDTF">2024-01-01T00:00:00Z</dcterms:created>
  <dcterms:modified xsi:type="dcterms:W3CDTF">2024-01-01T00:00:00Z</dcterms:modified>
</cp:coreProperties>
"""

_DOCX_DOCUMENT_RELS = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
</Relationships>
"""

_DOCX_STYLES = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:style w:type="paragraph" w:default="1" w:styleId="Normal">
    <w:name w:val="Normal"/>
  </w:style>
  <w:style w:type="paragraph" w:styleId="Heading1">
    <w:name w:val="heading 1"/>
    <w:basedOn w:val="Normal"/>
    <w:next w:val="Normal"/>
    <w:qFormat/>
    <w:pPr>
      <w:keepNext/>
      <w:spacing w:before="240" w:after="120"/>
      <w:outlineLvl w:val="0"/>
    </w:pPr>
    <w:rPr>
      <w:b/>
      <w:sz w:val="32"/>
      <w:szCs w:val="32"/>
    </w:rPr>
  </w:style>
</w:styles>
"""

_DOCX_PARAGRAPHS = [
    ("Heading1", "Sample Document"),
    (None, "This is the first paragraph of a small sample document. It exists so the DOCX adapter has real WordprocessingML to read."),
    (None, "The second paragraph checks that heading and body styles can be told apart without relying on file names."),
    (None, "The third paragraph closes the document, and the final section properties give the page a sensible size."),
]


def _docx_document_xml() -> str:
    paragraphs = []
    for style, text in _DOCX_PARAGRAPHS:
        props = f'<w:pPr><w:pStyle w:val="{style}"/></w:pPr>' if style else ""
        paragraphs.append(f"    <w:p>{props}<w:r><w:t>{text}</w:t></w:r></w:p>")
    body = "\n".join(paragraphs)
    return f"""<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
{body}
    <w:sectPr>
      <w:pgSz w:w="11906" w:h="16838"/>
      <w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/>
    </w:sectPr>
  </w:body>
</w:document>
"""


def _xhtml(title: str, blocks: list[str], *, stylesheet: str | None = None) -> str:
    link = f'\n  <link rel="stylesheet" type="text/css" href="{stylesheet}"/>' if stylesheet else ""
    body = "\n".join("  " + block.replace("\n", "\n  ") for block in blocks)
    return (
        '<?xml version="1.0" encoding="UTF-8"?>\n'
        "<!DOCTYPE html>\n"
        '<html xmlns="http://www.w3.org/1999/xhtml" xml:lang="en" lang="en">\n'
        "<head>\n"
        '  <meta charset="utf-8"/>\n'
        f"  <title>{title}</title>{link}\n"
        "</head>\n"
        "<body>\n"
        f"{body}\n"
        "</body>\n"
        "</html>\n"
    )


def _nav_xhtml(title: str, links: list[tuple[str, str]], *, stylesheet: str | None = None) -> str:
    link = f'\n  <link rel="stylesheet" type="text/css" href="{stylesheet}"/>' if stylesheet else ""
    items = "\n".join(f'        <li><a href="{href}">{label}</a></li>' for href, label in links)
    return (
        '<?xml version="1.0" encoding="UTF-8"?>\n'
        "<!DOCTYPE html>\n"
        '<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops" xml:lang="en" lang="en">\n'
        "<head>\n"
        '  <meta charset="utf-8"/>\n'
        f"  <title>{title}</title>{link}\n"
        "</head>\n"
        "<body>\n"
        '  <nav epub:type="toc" id="toc">\n'
        f"    <h1>{title}</h1>\n"
        "    <ol>\n"
        f"{items}\n"
        "    </ol>\n"
        "  </nav>\n"
        "</body>\n"
        "</html>\n"
    )


def _pdf_content(lines: list[tuple[int, int, int, str]]) -> bytes:
    operators = []
    for size, x, y, text in lines:
        escaped = text.replace("\\", "\\\\").replace("(", "\\(").replace(")", "\\)")
        operators.append(f"BT /F1 {size} Tf 1 0 0 1 {x} {y} Tm ({escaped}) Tj ET")
    return ("\n".join(operators) + "\n").encode("ascii")


def _mini_book_pdf() -> bytes:
    """Hand-written 2-page PDF (Helvetica text, 320x480 media box, exact xref)."""
    page1 = _pdf_content(
        [
            (22, 32, 430, "Mini Book"),
            (11, 32, 394, "A tiny hand-written PDF fixture."),
            (11, 32, 376, "It has two pages of simple text."),
            (11, 32, 358, "Page one introduces the story."),
        ]
    )
    page2 = _pdf_content(
        [
            (18, 32, 430, "Chapter Two"),
            (11, 32, 394, "The second page closes the book."),
            (11, 32, 376, "Every byte is generated by script."),
        ]
    )
    objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 320 480] /Resources << /Font << /F1 5 0 R >> >> /Contents 6 0 R >>",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 320 480] /Resources << /Font << /F1 5 0 R >> >> /Contents 7 0 R >>",
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>",
        b"<< /Length " + str(len(page1)).encode("ascii") + b" >>\nstream\n" + page1 + b"endstream",
        b"<< /Length " + str(len(page2)).encode("ascii") + b" >>\nstream\n" + page2 + b"endstream",
    ]
    buffer = bytearray(b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n")
    offsets = []
    for number, body in enumerate(objects, start=1):
        offsets.append(len(buffer))
        buffer += f"{number} 0 obj\n".encode("ascii") + body + b"\nendobj\n"
    xref_offset = len(buffer)
    buffer += f"xref\n0 {len(objects) + 1}\n".encode("ascii")
    buffer += b"0000000000 65535 f \n"
    for offset in offsets:
        buffer += f"{offset:010d} 00000 n \n".encode("ascii")
    buffer += f"trailer\n<< /Size {len(objects) + 1} /Root 1 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n".encode("ascii")
    return bytes(buffer)


def build_novels(target: Path, work: Path) -> None:
    work.mkdir(parents=True, exist_ok=True)
    root = target / "read-library" / "novels"
    novel_dir = root / "Test Novel"
    cover = _jpeg_bytes(_novel_cover(), work, "novel-cover")
    _write(novel_dir / "cover.jpg", cover)

    nav = _nav_xhtml(
        "Contents",
        [
            ("text/chapter1.xhtml", "Chapter 1: The Beginning"),
            ("text/chapter2.xhtml", "Chapter 2: The Middle"),
            ("text/chapter3.xhtml", "Chapter 3: The End"),
        ],
        stylesheet="styles/book.css",
    )
    entries = [
        ("META-INF/container.xml", _CONTAINER_XML.encode("utf-8")),
        ("OEBPS/content.opf", _NOVEL_OPF.encode("utf-8")),
        ("OEBPS/nav.xhtml", nav.encode("utf-8")),
        ("OEBPS/styles/book.css", _BOOK_CSS.encode("utf-8")),
        ("OEBPS/images/cover.jpg", cover),
        ("OEBPS/images/scene.svg", _SCENE_SVG.encode("utf-8")),
        ("OEBPS/text/chapter1.xhtml", _xhtml("Chapter 1: The Beginning", _CH1_BLOCKS, stylesheet="../styles/book.css").encode("utf-8")),
        ("OEBPS/text/chapter2.xhtml", _xhtml("Chapter 2: The Middle", _CH2_BLOCKS, stylesheet="../styles/book.css").encode("utf-8")),
        ("OEBPS/text/chapter3.xhtml", _xhtml("Chapter 3: The End", _CH3_BLOCKS, stylesheet="../styles/book.css").encode("utf-8")),
    ]
    _write_zip(novel_dir / "Test Novel.epub", [("mimetype", EPUB_MIMETYPE), *entries], stored_first="mimetype")

    _write_text(root / "Standalone Story.txt", _STANDALONE_STORY)
    _write_text(root / "Annotated Tale.fb2", _FB2_TALE)
    _write_text(root / "Brief HTML Tale.html", _HTML_TALE)
    docx_entries = [
        ("[Content_Types].xml", _DOCX_CONTENT_TYPES.encode("utf-8")),
        ("_rels/.rels", _DOCX_ROOT_RELS.encode("utf-8")),
        ("docProps/core.xml", _DOCX_CORE.encode("utf-8")),
        ("word/document.xml", _docx_document_xml().encode("utf-8")),
        ("word/styles.xml", _DOCX_STYLES.encode("utf-8")),
        ("word/_rels/document.xml.rels", _DOCX_DOCUMENT_RELS.encode("utf-8")),
    ]
    _write_zip(root / "Sample Document.docx", docx_entries)
    _write_text(root / "Legacy Note.rtf", _RTF_NOTE)
    _write(root / "Mini Book.pdf", _mini_book_pdf())


# ---------------------------------------------------------------------------
# Security fixture: malicious-svg.epub
# ---------------------------------------------------------------------------

_MALICIOUS_OPF = """<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="book-id" xml:lang="en">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="book-id">urn:uuid:2c9d8e7f-6a5b-4c3d-9e2f-1a0b9c8d7e6f</dc:identifier>
    <dc:title>Malicious SVG Fixture</dc:title>
    <dc:creator id="creator">Fixture Security</dc:creator>
    <dc:language>en</dc:language>
    <dc:description>Regression fixture: an EPUB chapter embedding an SVG whose manifest media type carries a charset parameter.</dc:description>
    <meta property="dcterms:modified">2024-01-01T00:00:00Z</meta>
  </metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="chapter1" href="text/chapter1.xhtml" media-type="application/xhtml+xml"/>
    <item id="evil-svg" href="images/evil.svg" media-type="image/svg+xml; charset=utf-8"/>
  </manifest>
  <spine>
    <itemref idref="chapter1"/>
  </spine>
</package>
"""

_EVIL_SVG = """<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 120 80" preserveAspectRatio="xMidYMid meet" width="120" height="80" onload="alert('svg onload')">
  <script type="text/javascript">alert(1)</script>
  <rect x="4" y="4" width="112" height="72" rx="8" fill="#0f766e"/>
  <circle cx="60" cy="38" r="16" fill="#f97316"/>
  <a xlink:href="https://evil.example/landing" href="https://evil.example/landing">
    <text x="12" y="70" font-size="9" fill="#fef3c7">external link</text>
  </a>
  <image x="0" y="0" width="1" height="1" href="https://evil.example/pixel.png"/>
  <use href="https://evil.example/sprite.svg#icon" x="0" y="0"/>
</svg>
"""

_MALICIOUS_CH1_BLOCKS = [
    "<h1>Malicious SVG Fixture</h1>",
    "<p>This chapter embeds an SVG resource whose EPUB manifest media type carries a charset parameter: <code>image/svg+xml; charset=utf-8</code>.</p>",
    '<p><img src="../images/evil.svg" alt="Embedded SVG diagram"/></p>',
    "<p>The sanitizer must strip scripts, event handlers and external references while preserving canonical camelCase SVG attributes such as viewBox and preserveAspectRatio.</p>",
]


def build_security(target: Path, work: Path) -> None:
    work.mkdir(parents=True, exist_ok=True)
    root = target / "security"
    nav = _nav_xhtml("Contents", [("text/chapter1.xhtml", "Malicious SVG Fixture")])
    entries = [
        ("META-INF/container.xml", _CONTAINER_XML.encode("utf-8")),
        ("OEBPS/content.opf", _MALICIOUS_OPF.encode("utf-8")),
        ("OEBPS/nav.xhtml", nav.encode("utf-8")),
        ("OEBPS/images/evil.svg", _EVIL_SVG.encode("utf-8")),
        ("OEBPS/text/chapter1.xhtml", _xhtml("Malicious SVG Fixture", _MALICIOUS_CH1_BLOCKS).encode("utf-8")),
    ]
    _write_zip(root / "malicious-svg.epub", [("mimetype", EPUB_MIMETYPE), *entries], stored_first="mimetype")


# ---------------------------------------------------------------------------
# Verification (independent structural checks on generated files)
# ---------------------------------------------------------------------------


def _texts(parent: ET.Element, tag: str) -> list[str]:
    return [(element.text or "") for element in parent.findall(tag)]


def _mp4_atoms(path: Path) -> list[str]:
    data = path.read_bytes()
    atoms: list[str] = []
    offset = 0
    while offset + 8 <= len(data):
        size, kind = struct.unpack(">I4s", data[offset : offset + 8])
        if size < 8:
            break
        atoms.append(kind.decode("latin-1"))
        offset += size
    return atoms


def _check_faststart(path: Path, label: str) -> None:
    atoms = _mp4_atoms(path)
    _check(atoms[:1] == ["ftyp"], f"{label}: MP4 should start with an ftyp atom, got {atoms}")
    _check("moov" in atoms and "mdat" in atoms, f"{label}: MP4 is missing moov/mdat atoms ({atoms})")
    _check(atoms.index("moov") < atoms.index("mdat"), f"{label}: moov must precede mdat for faststart ({atoms})")


def _png_size(data: bytes) -> tuple[int, int]:
    _check(data.startswith(b"\x89PNG\r\n\x1a\n"), "not a PNG")
    return struct.unpack(">II", data[16:24])


def _jpeg_size(data: bytes) -> tuple[int, int]:
    _check(data.startswith(b"\xff\xd8"), "not a JPEG")
    index = 2
    while index + 3 < len(data):
        if data[index] != 0xFF:
            index += 1
            continue
        while index < len(data) and data[index] == 0xFF:
            index += 1
        if index >= len(data):
            break
        marker = data[index]
        index += 1
        if marker in (0xD8, 0xD9, 0x01) or 0xD0 <= marker <= 0xD7:
            continue
        if index + 2 > len(data):
            break
        length = struct.unpack(">H", data[index : index + 2])[0]
        if marker in (0xC0, 0xC1, 0xC2, 0xC3, 0xC5, 0xC6, 0xC7, 0xC9, 0xCA, 0xCB, 0xCD, 0xCE, 0xCF):
            height, width = struct.unpack(">HH", data[index + 3 : index + 7])
            return width, height
        if marker == 0xDA:
            break
        index += length
    raise FixtureError("verification failed: could not read JPEG dimensions")


def _check_jpeg(path: Path, expected: tuple[int, int]) -> int:
    probe = _probe(path)
    streams = probe["streams"]
    _check(len(streams) == 1 and streams[0]["codec_name"] == "mjpeg", f"{path.name}: expected a single JPEG stream")
    _check((streams[0]["width"], streams[0]["height"]) == expected, f"{path.name}: expected {expected}, got {streams[0]['width']}x{streams[0]['height']}")
    return path.stat().st_size


def _check_zip_mimetype(path: Path, label: str) -> None:
    with zipfile.ZipFile(path) as archive:
        infos = archive.infolist()
        _check(bool(infos), f"{label}: archive is empty")
        first = infos[0]
        _check(first.filename == "mimetype", f"{label}: first archive entry must be mimetype, got {first.filename!r}")
        _check(first.compress_type == zipfile.ZIP_STORED, f"{label}: mimetype must be stored uncompressed")
        _check(first.extra == b"", f"{label}: mimetype must not carry a ZIP extra field")
        _check(archive.read("mimetype") == EPUB_MIMETYPE, f"{label}: mimetype content is wrong")
        _check(archive.testzip() is None, f"{label}: corrupt ZIP entry")


def _check_srt(path: Path) -> None:
    text = path.read_text(encoding="utf-8")
    blocks = [block for block in text.strip().split("\n\n") if block.strip()]
    _check(len(blocks) == 2, f"{path.name}: expected 2 subtitle blocks, got {len(blocks)}")
    timing = re.compile(r"\d{2}:\d{2}:\d{2},\d{3} --> \d{2}:\d{2}:\d{2},\d{3}")
    for index, block in enumerate(blocks, start=1):
        lines = block.splitlines()
        _check(len(lines) == 3 and lines[0] == str(index), f"{path.name}: cue {index} must be '<index>/<timing>/<text>'")
        _check(timing.fullmatch(lines[1]) is not None, f"{path.name}: cue {index} has an invalid timing line: {lines[1]!r}")
        _check(bool(lines[2].strip()), f"{path.name}: cue {index} text is empty")
    _check(blocks[0].splitlines()[1].startswith("00:00:00,000 -->"), f"{path.name}: first cue timing is unexpected")


def _verify_watch(root: Path, tmp: Path, lines: list[str]) -> None:
    watch = root / "watch-library"
    film_dir = watch / "Films" / "Test Film (2020)"
    film = film_dir / "Test Film (2020).mp4"

    probe = _probe(film)
    streams = probe["streams"]
    _check(len(streams) == 2, f"{film.name}: expected 2 streams, got {len(streams)}")
    video, audio = streams
    _check(video["codec_type"] == "video" and video["codec_name"] == "h264", f"{film.name}: video must be H.264")
    _check(video.get("profile") == "Main", f"{film.name}: video should be H.264 Main, got {video.get('profile')}")
    _check((video["width"], video["height"], video["pix_fmt"]) == (320, 180, "yuv420p"), f"{film.name}: video should be 320x180 yuv420p")
    _check(audio["codec_type"] == "audio" and audio["codec_name"] == "aac" and audio["channels"] == 2, f"{film.name}: audio should be AAC stereo")
    duration = float(probe["format"]["duration"])
    _check(1.0 <= duration <= 2.0, f"{film.name}: duration {duration:.2f}s outside the 1-2s window")
    _check(not probe.get("chapters"), f"{film.name}: film should not carry chapters")
    _check_faststart(film, film.name)
    film_size = film.stat().st_size
    _check(film_size <= 80 * 1024, f"{film.name}: {film_size} B exceeds the 80 KiB cap")
    lines.append(f"Test Film (2020).mp4: h264 Main 320x180 yuv420p + aac stereo, {duration:.2f}s, {_fmt_size(film_size)}, faststart OK")

    movie = ET.fromstring((film_dir / "Test Film (2020).nfo").read_bytes())
    _check(_texts(movie, "title") == ["Test Film"], "film NFO title")
    _check(_texts(movie, "year") == ["2020"], "film NFO year")
    _check(bool(_texts(movie, "plot")), "film NFO plot")
    _check(_texts(movie, "genre") == ["Drama", "Sci-Fi"], "film NFO genres")
    _check(_texts(movie, "studio") == ["Fixture Studio"], "film NFO studio")
    _check(_texts(movie, "tag") == ["fixture", "sci-fi"], "film NFO tags")
    actor = movie.find("actor")
    _check(actor is not None and _texts(actor, "name") == ["Ada Actor"] and _texts(actor, "role") == ["Lead"], "film NFO actor")
    _check(_texts(movie, "director") == ["Dana Director"], "film NFO director")
    _check(_texts(movie, "rating") == ["7.5"], "film NFO rating")
    _check_srt(film_dir / "Test Film (2020).srt")
    _check_jpeg(film_dir / "poster.jpg", (320, 480))
    _check_jpeg(film_dir / "backdrop.jpg", (640, 360))
    lines.append("film NFO: title=Test Film year=2020 2 genres 2 tags actor/director/rating OK; poster 320x480 + backdrop 640x360 JPEG")

    show = watch / "Series" / "Test Show"
    tvshow = ET.fromstring((show / "tvshow.nfo").read_bytes())
    _check(_texts(tvshow, "title") == ["Test Show"], "tvshow NFO title")
    _check(_texts(tvshow, "year") == ["2021"], "tvshow NFO year")
    _check(bool(_texts(tvshow, "plot")), "tvshow NFO plot")
    _check(_texts(tvshow, "genre") == ["Drama"], "tvshow NFO genre")
    _check(_texts(tvshow, "studio") == ["Fixture Studio"], "tvshow NFO studio")
    _check(_texts(tvshow, "tag") == ["fixture"], "tvshow NFO tag")
    _check_jpeg(show / "poster.jpg", (320, 480))
    _check_jpeg(show / "backdrop.jpg", (640, 360))

    season1 = show / "Season 01"
    e01 = season1 / "Test.Show.S01E01.1080p.mkv"
    probe = _probe(e01)
    streams = probe["streams"]
    videos = [stream for stream in streams if stream["codec_type"] == "video"]
    audios = [stream for stream in streams if stream["codec_type"] == "audio"]
    subtitles = [stream for stream in streams if stream["codec_type"] == "subtitle"]
    attachments = [stream for stream in streams if stream["codec_type"] == "attachment"]
    _check(len(videos) == 1 and videos[0]["codec_name"] == "h264" and videos[0].get("profile") == "Main", "E01: expected one H.264 Main video stream")
    _check((videos[0]["width"], videos[0]["height"], videos[0]["pix_fmt"]) == (320, 180, "yuv420p"), "E01: video should be 320x180 yuv420p")
    _check(len(audios) == 2, f"E01: expected 2 audio streams, got {len(audios)}")
    _check(all(audio["codec_name"] == "aac" and audio["channels"] == 2 for audio in audios), "E01: audio streams must be AAC stereo")
    _check(audios[0]["tags"].get("language") == "eng" and audios[0]["tags"].get("title") == "English", "E01: audio 0 should be eng/English")
    _check(audios[1]["tags"].get("language") == "jpn" and audios[1]["tags"].get("title") == "Japanese", "E01: audio 1 should be jpn/Japanese")
    _check(audios[0].get("disposition", {}).get("default") == 1 and audios[1].get("disposition", {}).get("default") == 0, "E01: audio default flags")
    _check(len(subtitles) == 1 and subtitles[0]["codec_name"] == "subrip", "E01: expected one subrip subtitle stream")
    _check(subtitles[0]["tags"].get("language") == "eng" and subtitles[0]["tags"].get("title") == "English", "E01: subtitle should be eng/English")
    _check(len(attachments) == 1, f"E01: expected 1 attachment, got {len(attachments)}")
    _check(attachments[0]["tags"].get("filename") == "Font.ttf", "E01: attachment filename should be Font.ttf")
    _check(attachments[0]["tags"].get("mimetype") == "font/ttf", "E01: attachment mimetype should be font/ttf")
    chapters = probe.get("chapters") or []
    _check(len(chapters) == 2, f"E01: expected 2 chapters, got {len(chapters)}")
    _check([chapter.get("tags", {}).get("title") for chapter in chapters] == ["Opening", "Closing"], "E01: chapter titles should be Opening/Closing")
    _check(abs(float(chapters[0]["start_time"])) < 1e-6 and abs(float(chapters[0]["end_time"]) - 0.75) < 1e-3, "E01: chapter 1 should span 0.00-0.75s")
    _check(abs(float(chapters[1]["start_time"]) - 0.75) < 1e-3 and abs(float(chapters[1]["end_time"]) - 1.5) < 1e-3, "E01: chapter 2 should span 0.75-1.50s")
    e01_duration = float(probe["format"]["duration"])
    _check(1.0 <= e01_duration <= 2.0, f"E01: duration {e01_duration:.2f}s outside the 1-2s window")
    e01_size = e01.stat().st_size
    _check(e01_size <= 150 * 1024, f"E01: {e01_size} B exceeds the 150 KiB cap")
    extracted_font = tmp / "E01-Font.ttf"
    extracted_font.parent.mkdir(parents=True, exist_ok=True)
    _ffmpeg(["-dump_attachment:t", str(extracted_font), "-i", str(e01), "-f", "null", "-"])
    _check(extracted_font.read_bytes() == _build_fixture_ttf(), "E01: extracted Font.ttf does not match the generated fixture font")
    _check_srt(season1 / "Test.Show.S01E01.en.srt")
    lines.append(
        f"E01 mkv: h264 Main 320x180 + 2 audio (eng English, jpn Japanese) + subrip (eng) + Font.ttf attachment; "
        f"chapters Opening/Closing; {e01_duration:.2f}s, {_fmt_size(e01_size)}"
    )

    e02 = season1 / "Test.Show.S01E02.1080p.mkv"
    probe = _probe(e02)
    streams = probe["streams"]
    _check(len(streams) == 2, f"E02: expected 2 streams, got {len(streams)}")
    e02_videos = [stream for stream in streams if stream["codec_type"] == "video"]
    e02_audios = [stream for stream in streams if stream["codec_type"] == "audio"]
    _check(len(e02_videos) == 1 and e02_videos[0]["codec_name"] == "h264" and e02_videos[0]["pix_fmt"] == "yuv420p", "E02: expected one H.264 yuv420p video stream")
    _check(len(e02_audios) == 1 and e02_audios[0]["codec_name"] == "aac" and e02_audios[0]["channels"] == 2, "E02: expected one AAC stereo audio stream")
    _check(e02_audios[0]["tags"].get("language") == "eng", "E02: audio should be tagged eng")
    _check(not probe.get("chapters"), "E02: should not carry chapters")
    _check(not any(stream["codec_type"] in ("subtitle", "attachment") for stream in streams), "E02: should not carry subtitles or attachments")
    e02_size = e02.stat().st_size
    _check(e02_size <= 150 * 1024, f"E02: {e02_size} B exceeds the 150 KiB cap")
    lines.append(f"E02 mkv: h264 Main 320x180 + aac stereo (eng); no subtitles/chapters/attachments; {_fmt_size(e02_size)}")

    s02e01 = show / "Season 02" / "Test.Show.S02E01.1080p.mp4"
    probe = _probe(s02e01)
    streams = probe["streams"]
    _check(len(streams) == 2, f"S02E01: expected 2 streams, got {len(streams)}")
    s2_videos = [stream for stream in streams if stream["codec_type"] == "video"]
    s2_audios = [stream for stream in streams if stream["codec_type"] == "audio"]
    _check(len(s2_videos) == 1 and s2_videos[0]["codec_name"] == "h264" and s2_videos[0]["pix_fmt"] == "yuv420p", "S02E01: expected one H.264 yuv420p video stream")
    _check(len(s2_audios) == 1 and s2_audios[0]["codec_name"] == "aac" and s2_audios[0]["channels"] == 2, "S02E01: expected one AAC stereo audio stream")
    _check_faststart(s02e01, s02e01.name)
    s2_size = s02e01.stat().st_size
    _check(s2_size <= 80 * 1024, f"S02E01: {s2_size} B exceeds the 80 KiB cap")
    lines.append(f"S02E01 mp4: h264 Main 320x180 + aac stereo, {_fmt_size(s2_size)}, faststart OK")


def _verify_manga(root: Path, lines: list[str]) -> None:
    manga = root / "read-library" / "manga"
    chapters = ["Test Manga/Vol. 1 Ch. 1.cbz", "Test Manga/Vol. 1 Ch. 2.cbz", "Test Manga/Vol. 2 Ch. 10.5.cbz", "Solo Comic.cbz"]
    for rel in chapters:
        path = manga / rel
        with zipfile.ZipFile(path) as archive:
            _check(archive.testzip() is None, f"{rel}: corrupt ZIP entry")
            names = archive.namelist()
            _check(names == ["001.png", "002.jpg", "003.png"], f"{rel}: expected pages 001.png, 002.jpg, 003.png; got {names}")
            digests = set()
            for name in names:
                data = archive.read(name)
                size = _png_size(data) if name.endswith(".png") else _jpeg_size(data)
                _check(size == (400, 600), f"{rel}:{name}: expected 400x600, got {size}")
                digests.add(hashlib.sha256(data).hexdigest())
            _check(len(digests) == 3, f"{rel}: the three pages must be visually distinct")
    _check_jpeg(manga / "Test Manga" / "cover.jpg", (400, 600))
    lines.append("manga: 4 CBZ archives (3 pages each: 001.png/002.jpg/003.png, 400x600, distinct) + Test Manga/cover.jpg 400x600")


def _verify_novels(root: Path, tmp: Path, lines: list[str]) -> None:
    novels = root / "read-library" / "novels"
    novel_dir = novels / "Test Novel"
    epub = novel_dir / "Test Novel.epub"
    _check_zip_mimetype(epub, "Test Novel.epub")
    with zipfile.ZipFile(epub) as archive:
        names = archive.namelist()
        for required in (
            "META-INF/container.xml",
            "OEBPS/content.opf",
            "OEBPS/nav.xhtml",
            "OEBPS/styles/book.css",
            "OEBPS/images/cover.jpg",
            "OEBPS/images/scene.svg",
            "OEBPS/text/chapter1.xhtml",
            "OEBPS/text/chapter2.xhtml",
            "OEBPS/text/chapter3.xhtml",
        ):
            _check(required in names, f"Test Novel.epub: missing {required}")
        container = ET.fromstring(archive.read("META-INF/container.xml"))
        rootfile = container.find(f".//{CONTAINER}rootfile")
        _check(rootfile is not None and rootfile.get("full-path") == "OEBPS/content.opf", "Test Novel.epub: container rootfile")
        opf = ET.fromstring(archive.read("OEBPS/content.opf"))
        _check(opf.get("version") == "3.0", "Test Novel.epub: package version should be 3.0")
        _check(opf.findtext(f"{OPF}metadata/{DC}title") == "Test Novel", "Test Novel.epub: dc:title")
        _check(opf.findtext(f"{OPF}metadata/{DC}creator") == "Riley Writer", "Test Novel.epub: dc:creator")
        _check(opf.findtext(f"{OPF}metadata/{DC}language") == "en", "Test Novel.epub: dc:language")
        _check(opf.findtext(f"{OPF}metadata/{OPF}meta[@property='dcterms:modified']") == "2024-01-01T00:00:00Z", "Test Novel.epub: dcterms:modified")
        manifest = {
            item.get("id"): (item.get("href"), item.get("media-type"), item.get("properties") or "")
            for item in opf.findall(f"{OPF}manifest/{OPF}item")
        }
        _check(manifest.get("nav", ("", "", ""))[0] == "nav.xhtml" and "nav" in manifest["nav"][2], "Test Novel.epub: nav manifest item")
        _check(manifest.get("cover-image", ("", "", ""))[0] == "images/cover.jpg" and "cover-image" in manifest["cover-image"][2], "Test Novel.epub: cover-image manifest item")
        _check(manifest.get("scene-image", ("", "", ""))[0] == "images/scene.svg" and manifest["scene-image"][1] == "image/svg+xml", "Test Novel.epub: scene SVG manifest item")
        _check("style" in manifest and manifest["style"][1] == "text/css", "Test Novel.epub: CSS manifest item")
        spine = [item.get("idref") for item in opf.findall(f"{OPF}spine/{OPF}itemref")]
        _check(spine == ["chapter1", "chapter2", "chapter3"], f"Test Novel.epub: spine should list 3 chapters, got {spine}")
        _check(archive.read("OEBPS/images/cover.jpg") == (novel_dir / "cover.jpg").read_bytes(), "Test Novel.epub: embedded cover differs from sibling cover.jpg")

        nav = ET.fromstring(archive.read("OEBPS/nav.xhtml"))
        nav_element = nav.find(f".//{XHTML}nav")
        _check(nav_element is not None and nav_element.get("{http://www.idpf.org/2007/ops}type") == "toc", "Test Novel.epub: nav toc element")
        nav_links = [link.get("href") for link in nav.findall(f".//{XHTML}a")]
        _check(nav_links == ["text/chapter1.xhtml", "text/chapter2.xhtml", "text/chapter3.xhtml"], f"Test Novel.epub: toc links {nav_links}")

        expected_chapters = [
            ("OEBPS/text/chapter1.xhtml", "Chapter 1: The Beginning", 4, 0),
            ("OEBPS/text/chapter2.xhtml", "Chapter 2: The Middle", 3, 1),
            ("OEBPS/text/chapter3.xhtml", "Chapter 3: The End", 3, 0),
        ]
        for name, heading, paragraph_count, image_count in expected_chapters:
            chapter = ET.fromstring(archive.read(name))
            headings = [element.text for element in chapter.findall(f".//{XHTML}h1")]
            _check(headings == [heading], f"Test Novel.epub:{name}: expected h1 {heading!r}, got {headings}")
            paragraphs = chapter.findall(f".//{XHTML}p")
            _check(len(paragraphs) == paragraph_count, f"Test Novel.epub:{name}: expected {paragraph_count} paragraphs, got {len(paragraphs)}")
            images = chapter.findall(f".//{XHTML}img")
            _check(len(images) == image_count, f"Test Novel.epub:{name}: expected {image_count} images, got {len(images)}")
            if image_count:
                _check(images[0].get("src") == "../images/scene.svg", "Test Novel.epub: chapter 2 img should reference ../images/scene.svg")
            links = chapter.findall(f".//{XHTML}link")
            _check(any(link.get("href") == "../styles/book.css" for link in links), f"Test Novel.epub:{name}: CSS link missing")
            if name.endswith("chapter2.xhtml"):
                _check("café" in "".join(chapter.itertext()), "Test Novel.epub: chapter 2 should carry UTF-8 text")

        scene_raw = archive.read("OEBPS/images/scene.svg")
        scene = ET.fromstring(scene_raw)
        _check(scene.tag == f"{SVG}svg", "scene.svg: root should be svg")
        _check(scene.get("viewBox") == "0 0 120 80", "scene.svg: viewBox must be 0 0 120 80")
        _check(b'viewBox="0 0 120 80"' in scene_raw, "scene.svg: camelCase viewBox must be preserved verbatim")
        _check(scene.find(f"{SVG}rect") is not None and scene.find(f"{SVG}circle") is not None, "scene.svg: expected rect + circle")
        _check(scene.find(f".//{SVG}script") is None and b"<script" not in scene_raw and b"onload" not in scene_raw, "scene.svg: must not contain scripts or handlers")
    lines.append("Test Novel.epub: EPUB3, mimetype stored first, 3 chapters + nav + CSS + cover, chapter 2 scene.svg (viewBox preserved, no script)")

    story = (novels / "Standalone Story.txt").read_text(encoding="utf-8")
    paragraphs = [block for block in story.strip().split("\n\n") if block.strip()]
    _check(paragraphs[0] == "The Standalone Story", "Standalone Story.txt: first line should be the title")
    _check(len(paragraphs) == 4, f"Standalone Story.txt: expected title + 3 paragraphs, got {len(paragraphs)} blocks")
    _check("—" in story, "Standalone Story.txt: should include UTF-8 em dash text")
    lines.append("Standalone Story.txt: UTF-8, title line + 3 paragraphs")

    fb2 = ET.fromstring((novels / "Annotated Tale.fb2").read_bytes())
    _check(fb2.tag == f"{FB2}FictionBook", "Annotated Tale.fb2: root should be FictionBook")
    title_info = fb2.find(f"{FB2}description/{FB2}title-info")
    _check(title_info is not None, "Annotated Tale.fb2: title-info missing")
    assert title_info is not None
    _check(title_info.findtext(f"{FB2}book-title") == "Annotated Tale", "Annotated Tale.fb2: book-title")
    _check(title_info.findtext(f"{FB2}author/{FB2}first-name") == "Nora" and title_info.findtext(f"{FB2}author/{FB2}last-name") == "Novelist", "Annotated Tale.fb2: author")
    _check(title_info.findtext(f"{FB2}lang") == "en", "Annotated Tale.fb2: lang")
    sections = fb2.findall(f"{FB2}body/{FB2}section")
    _check(len(sections) == 2, f"Annotated Tale.fb2: expected 2 sections, got {len(sections)}")
    _check([section.findtext(f"{FB2}title/{FB2}p") for section in sections] == ["Chapter 1", "Chapter 2"], "Annotated Tale.fb2: section titles")
    _check(len(fb2.findall(f".//{FB2}p")) >= 8, "Annotated Tale.fb2: expected title/annotation/section paragraphs")
    lines.append("Annotated Tale.fb2: FictionBook 2 XML, title/author/lang, 2 sections with Chapter 1/Chapter 2")

    html = (novels / "Brief HTML Tale.html").read_text(encoding="utf-8")
    _check("<h1>Brief HTML Tale</h1>" in html and html.count("<p") >= 3, "Brief HTML Tale.html: heading + paragraphs")
    _check("<script>alert(1)</script>" in html and "onclick=" in html and "javascript:alert('link')" in html, "Brief HTML Tale.html: expected script/onclick/javascript URL regression payloads")
    lines.append("Brief HTML Tale.html: h1 + 3 paragraphs + <script>alert(1)</script>/onclick/javascript: payloads for sanitizer tests")

    with zipfile.ZipFile(novels / "Sample Document.docx") as archive:
        _check(archive.testzip() is None, "Sample Document.docx: corrupt ZIP entry")
        names = archive.namelist()
        for required in ("[Content_Types].xml", "_rels/.rels", "docProps/core.xml", "word/document.xml", "word/styles.xml", "word/_rels/document.xml.rels"):
            _check(required in names, f"Sample Document.docx: missing {required}")
        document = ET.fromstring(archive.read("word/document.xml"))
        paragraphs_elements = document.findall(f".//{WORD}p")
        _check(len(paragraphs_elements) == 4, f"Sample Document.docx: expected 4 paragraphs (1 heading + 3 body), got {len(paragraphs_elements)}")
        texts = ["".join(element.text or "" for element in paragraph.iter(f"{WORD}t")) for paragraph in paragraphs_elements]
        _check(texts[0] == "Sample Document", f"Sample Document.docx: first paragraph should be the heading, got {texts[0]!r}")
        _check([paragraph.find(f"{WORD}pPr/{WORD}pStyle") is not None for paragraph in paragraphs_elements] == [True, False, False, False], "Sample Document.docx: only the first paragraph should be Heading1")
        _check(all(texts[1:]) and "first paragraph" in texts[1], "Sample Document.docx: body paragraphs")
        core = ET.fromstring(archive.read("docProps/core.xml"))
        _check(core.findtext(f"{DC}title") == "Sample Document", "Sample Document.docx: core.xml title")
    lines.append("Sample Document.docx: valid OOXML zip, Heading1 + 3 paragraphs, core.xml + styles")

    rtf = (novels / "Legacy Note.rtf").read_text(encoding="utf-8")
    _check(rtf.startswith("{\\rtf1"), "Legacy Note.rtf: must start with {\\rtf1")
    _check(rtf.count("{") == rtf.count("}"), "Legacy Note.rtf: unbalanced braces")
    _check("\\b Legacy Note\\b0\\par" in rtf, "Legacy Note.rtf: heading run missing")
    paragraph_marks = re.findall(r"\\par(?![A-Za-z])", rtf)  # \par but not \pard
    _check(len(paragraph_marks) == 4, f"Legacy Note.rtf: expected 4 paragraphs (heading + 3), got {len(paragraph_marks)}")
    lines.append("Legacy Note.rtf: heading + 3 paragraphs, balanced RTF groups")

    pdf = novels / "Mini Book.pdf"
    data = pdf.read_bytes()
    _check(data.startswith(b"%PDF-1.4\n"), "Mini Book.pdf: PDF header")
    _check(data.rstrip().endswith(b"%%EOF"), "Mini Book.pdf: missing %%EOF")
    _check(len(data) <= 10 * 1024, f"Mini Book.pdf: {len(data)} B exceeds the 10 KiB cap")
    xref_offset = int(data.rsplit(b"startxref\n", 1)[1].split()[0])
    _check(data[xref_offset : xref_offset + 4] == b"xref", "Mini Book.pdf: startxref does not point at the xref table")
    offsets = [int(match) for match in re.findall(rb"(\d{10}) 00000 n", data[xref_offset:])]
    _check(len(offsets) == 7, f"Mini Book.pdf: expected 7 xref entries, got {len(offsets)}")
    for offset in offsets:
        _check(re.match(rb"\d+ 0 obj", data[offset : offset + 16]) is not None, f"Mini Book.pdf: xref offset {offset} does not point at an object")
    page_count = len(re.findall(rb"/Type\s*/Page\b", data))
    _check(page_count == 2, f"Mini Book.pdf: expected 2 page objects, got {page_count}")
    if _MUTOOL:
        info = _run([_MUTOOL, "info", str(pdf)])
        _check("Pages: 2" in info, f"Mini Book.pdf: mutool info did not report 2 pages:\n{info}")
        render_dir = tmp / "pdf-render"
        render_dir.mkdir(parents=True, exist_ok=True)
        _run([_MUTOOL, "draw", "-o", str(render_dir / "page-%d.png"), str(pdf)])
        rendered = sorted(render_dir.glob("page-*.png"))
        _check(len(rendered) == 2 and all(page.stat().st_size > 100 for page in rendered), "Mini Book.pdf: mutool draw should render 2 pages")
        lines.append(f"Mini Book.pdf: 2 pages, {_fmt_size(len(data))}; xref/objects OK; mutool info + draw OK (2 pages rendered)")
    else:
        lines.append(f"Mini Book.pdf: 2 pages, {_fmt_size(len(data))}; xref/objects OK (mutool missing: render check skipped)")


def _verify_security(root: Path, lines: list[str]) -> None:
    epub = root / "security" / "malicious-svg.epub"
    _check_zip_mimetype(epub, "malicious-svg.epub")
    with zipfile.ZipFile(epub) as archive:
        names = archive.namelist()
        for required in (
            "META-INF/container.xml",
            "OEBPS/content.opf",
            "OEBPS/nav.xhtml",
            "OEBPS/images/evil.svg",
            "OEBPS/text/chapter1.xhtml",
        ):
            _check(required in names, f"malicious-svg.epub: missing {required}")
        opf = ET.fromstring(archive.read("OEBPS/content.opf"))
        items = {item.get("href"): item for item in opf.findall(f"{OPF}manifest/{OPF}item")}
        _check(items.get("images/evil.svg") is not None, "malicious-svg.epub: images/evil.svg missing from manifest")
        assert items.get("images/evil.svg") is not None
        _check(items["images/evil.svg"].get("media-type") == "image/svg+xml; charset=utf-8", "malicious-svg.epub: SVG manifest media-type must carry the charset parameter")
        _check(opf.findtext(f"{OPF}metadata/{DC}title") == "Malicious SVG Fixture", "malicious-svg.epub: dc:title")
        chapter = archive.read("OEBPS/text/chapter1.xhtml").decode("utf-8")
        _check('<img src="../images/evil.svg"' in chapter, "malicious-svg.epub: chapter must embed ../images/evil.svg")
        raw_svg = archive.read("OEBPS/images/evil.svg")
        svg = ET.fromstring(raw_svg)
        _check(svg.tag == f"{SVG}svg", "evil.svg: root should be svg")
        _check(svg.get("viewBox") == "0 0 120 80" and svg.get("preserveAspectRatio") == "xMidYMid meet", "evil.svg: camelCase viewBox/preserveAspectRatio missing")
        _check(b'viewBox="0 0 120 80"' in raw_svg and b'preserveAspectRatio="xMidYMid meet"' in raw_svg, "evil.svg: camelCase attributes must be present verbatim")
        _check(b"<script" in raw_svg and b"alert(1)" in raw_svg, "evil.svg: script payload missing")
        _check(b"onload=" in raw_svg, "evil.svg: onload handler missing")
        _check(b"https://evil.example" in raw_svg and b"xlink:href=" in raw_svg, "evil.svg: external href payload missing")
        _check(svg.find(f"{SVG}rect") is not None and svg.find(f"{SVG}circle") is not None, "evil.svg: valid rect/circle content should be present")
    lines.append("malicious-svg.epub: SVG media-type 'image/svg+xml; charset=utf-8', <script>/onload/external hrefs + valid viewBox/preserveAspectRatio")


def verify(root: Path, tmp: Path) -> list[str]:
    """Validate the generated trees independently of how they were produced."""
    lines: list[str] = []
    _verify_watch(root, tmp, lines)
    _verify_manga(root, lines)
    _verify_novels(root, tmp, lines)
    _verify_security(root, lines)

    files = [path for rel_dir in GENERATED_DIRS for path in sorted((root / rel_dir).rglob("*")) if path.is_file()]
    total = sum(path.stat().st_size for path in files)
    _check(total < MAX_TOTAL_BYTES, f"fixtures total {total} B exceeds the {MAX_TOTAL_BYTES} B (2 MiB) budget")
    lines.append(f"total: {len(files)} generated files, {_fmt_size(total)} across {', '.join(GENERATED_DIRS)} (budget 2 MiB)")
    return lines


# ---------------------------------------------------------------------------
# Generation / --check
# ---------------------------------------------------------------------------


def generate(target: Path, work: Path) -> None:
    _clean_generated(target)
    work.mkdir(parents=True, exist_ok=True)
    build_watch(target, work / "watch")
    build_manga(target, work / "manga")
    build_novels(target, work / "novels")
    build_security(target, work / "security")


def _install_generated(build_root: Path, target: Path) -> None:
    """Swap the freshly built, verified trees into place; README.md is untouched."""
    for rel_dir in GENERATED_DIRS:
        source = build_root / rel_dir
        destination = target / rel_dir
        if destination.exists():
            shutil.rmtree(destination)
        destination.parent.mkdir(parents=True, exist_ok=True)
        shutil.move(str(source), str(destination))


def _generated_tree(root: Path) -> dict[str, bytes]:
    tree: dict[str, bytes] = {}
    for rel_dir in GENERATED_DIRS:
        base = root / rel_dir
        if not base.exists():
            continue
        for path in sorted(base.rglob("*")):
            if path.is_file():
                tree[path.relative_to(root).as_posix()] = path.read_bytes()
    return tree


def _diff_trees(expected: dict[str, bytes], actual: dict[str, bytes]) -> list[str]:
    problems: list[str] = []
    for name in sorted(set(expected) | set(actual)):
        if name not in actual:
            problems.append(f"missing: {name} ({len(expected[name])} B expected)")
        elif name not in expected:
            problems.append(f"unexpected: {name} ({len(actual[name])} B)")
        elif expected[name] != actual[name]:
            problems.append(f"differs: {name} (committed {len(actual[name])} B, regenerated {len(expected[name])} B)")
    return problems


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Generate Vundabar's deterministic committed fixtures under tests/fixtures/.",
        epilog="Use --check to rebuild in a temp directory and byte-compare with the committed fixtures.",
    )
    parser.add_argument("--check", action="store_true", help="rebuild in a temp dir and compare with the committed fixtures; never writes to the repo")
    args = parser.parse_args(argv)

    try:
        _resolve_tools()
        if args.check:
            with tempfile.TemporaryDirectory(prefix="vundabar-fixtures-check-") as tmp_raw:
                tmp = Path(tmp_raw)
                build_root = tmp / "build"
                generate(build_root, tmp / "work")
                lines = verify(build_root, tmp / "verify")
                fresh = _generated_tree(build_root)
                committed = _generated_tree(FIXTURES)
            for line in lines:
                print(f"  ok  {line}")
            print(f"verified {len(lines)} fixture checks against a fresh build in a temp directory.")
            problems = _diff_trees(fresh, committed)
            if problems:
                print(f"fixtures are not up to date with the generator ({len(problems)} difference(s)):", file=sys.stderr)
                for problem in problems:
                    print(f"  {problem}", file=sys.stderr)
                print(
                    "Regenerate with `bash scripts/make-fixtures.sh` or `nix develop -c python3 scripts/make-fixtures.py`.",
                    file=sys.stderr,
                )
                return 1
            print(f"fixtures match the generator: {len(fresh)} files are byte-identical (README.md is hand-written and not compared).")
            return 0

        with tempfile.TemporaryDirectory(prefix="vundabar-fixtures-build-") as tmp_raw:
            tmp = Path(tmp_raw)
            build_root = tmp / "build"
            print(f"generating {FIXTURES.relative_to(ROOT)}/{{watch-library,read-library,security}} in a temp dir ...")
            generate(build_root, tmp / "work")
            lines = verify(build_root, tmp / "verify")
            # Only install into tests/fixtures after the fresh build has passed
            # every check, so a failed run never leaves a half-written fixture set.
            _install_generated(build_root, FIXTURES)
        for line in lines:
            print(f"  ok  {line}")
        print(f"generated, verified {len(lines)} fixture checks and installed into tests/fixtures/.")
        return 0
    except FixtureError as exc:
        print(f"make-fixtures: {exc}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
