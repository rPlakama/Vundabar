#!/usr/bin/env python3
"""Generate a synthetic HDMV PGS (.sup) stream with visible bitmap cues.

The verification library needs a real image-subtitle track so the server's
`requires_burn_in` path is exercised end-to-end (planner -> FFmpeg overlay ->
fMP4 segments) rather than mocked. FFmpeg has no PGS encoder, so this writes
the small subset of PGS display sets that FFmpeg's `sup` demuxer and `pgssub`
decoder consume:

  per cue start: PCS(epoch start, 1 object) + WDS + PDS + ODS + END
  per cue end:   PCS(epoch start, 0 objects) + END   (clears the display)

All segments are 13-byte-header `PG` packets (PTS/DTS 90 kHz, big-endian).
Object bitmaps use PGS RLE as decoded by libavcodec/pgssubdec.c:
  - 0x00 <flags> [len-lo] [color?]: run; run=0 -> newline
  - any other byte: single pixel of that palette index

Usage: make_pgs.py --output out.sup --width 640 --height 360 \
                   --cues 2:5,10:13,20:23 [--layout VIDEO_WxH]
The object is placed near the bottom of the video frame.
"""
from __future__ import annotations

import argparse
import struct

PCS = 0x16
WDS = 0x17
PDS = 0x14
ODS = 0x15
END = 0x80
FPS_23976 = 0x10
PTS_HZ = 90_000

# BT.601-limited YCrCb values at T=alpha. Index 0 is the transparent backdrop.
PALETTE = [
    (16, 128, 128, 0),      # 0 transparent
    (235, 128, 128, 255),   # 1 white text bars
    (81, 240, 90, 255),     # 2 red box
    (220, 115, 35, 255),    # 3 yellow accent
    (16, 128, 128, 255),    # 4 black outline
]


def packet(seg_type: int, payload: bytes, pts_ticks: int) -> bytes:
    return b"PG" + struct.pack(">IIBH", pts_ticks, 0, seg_type, len(payload)) + payload


def encode_rle(bitmap: list[int], width: int, height: int) -> bytes:
    """Encode a palette-index bitmap using PGS run-length coding."""
    assert len(bitmap) == width * height
    out = bytearray()
    for y in range(height):
        row = bitmap[y * width:(y + 1) * width]
        x = 0
        while x < width:
            color = row[x]
            run = 1
            while x + run < width and row[x + run] == color and run < 16383:
                run += 1
            if color == 0:
                # Zero-color runs are emitted with the high-bit flag cleared so
                # the decoder treats the trailing byte as absent (color 0).
                high = (run >> 8) & 0x3F
                out += bytes((0x00, 0x40 | high, run & 0xFF))
            elif run == 1:
                out.append(color)
            else:
                high = (run >> 8) & 0x3F
                out += bytes((0x00, 0xC0 | high, run & 0xFF, color))
            x += run
        out += b"\x00\x00"  # end of line
    return bytes(out)


def build_bitmap(w: int, h: int, cue_index: int) -> list[int]:
    """Draw a bordered subtitle box with two text lines made of pixel bars."""
    px = [0] * (w * h)
    # Border (index 3) + red box fill (index 2) with a black 1px outline.
    for y in range(h):
        for x in range(w):
            edge = x < 3 or x >= w - 3 or y < 3 or y >= h - 3
            if edge:
                px[y * w + x] = 4 if (x < 1 or x >= w - 1 or y < 1 or y >= h - 1) else 3
            else:
                px[y * w + x] = 2
    # Two lines of "text": deterministic bars of white pixels. Vary lengths by
    # cue index so different cues produce visibly different overlays.
    tall = max(4, h // 5)
    line_specs = [
        (max(6, h // 5), tall, [48, 14, 34, 14, 60, 14, 28, 14, 40]),
        (max(6, h // 5) + tall + max(6, h // 6), tall, [30, 14, 52, 14, 22, 14, 44, 14, 26, 14, 18]),
    ]
    for line_no, (top, tall, widths) in enumerate(line_specs):
        x = 22
        for word_no, word_w in enumerate(widths):
            if x + word_w > w - 22:
                break
            if (word_no + cue_index + line_no) % 2 == 0:
                for yy in range(top, top + tall):
                    for xx in range(x, x + word_w):
                        px[yy * w + xx] = 1
            x += word_w + 10
    return px


def pcs_payload(video_w: int, video_h: int, comp_number: int, objects: list[tuple[int, int, int, int]]) -> bytes:
    """objects: list of (object_id, window_id, x, y)."""
    body = bytearray()
    body += struct.pack(">HHBHB", video_w, video_h, FPS_23976, comp_number, 0x80)  # epoch start
    body += bytes((0x00, 0x00))  # palette_update_flag=0, palette_id=0
    body.append(len(objects))
    for object_id, window_id, x, y in objects:
        body += struct.pack(">HBBHH", object_id, window_id, 0x00, x, y)
    return bytes(body)


def wds_payload(x: int, y: int, w: int, h: int) -> bytes:
    return struct.pack(">BHHHHH", 1, 0, x, y, w, h)


def pds_payload() -> bytes:
    body = bytearray((0, 0))  # palette_id=0, version=0
    for entry_id, (c_y, cr, cb, alpha) in enumerate(PALETTE):
        body += bytes((entry_id, c_y, cr, cb, alpha))
    return bytes(body)


def ods_payload(object_id: int, width: int, height: int, rle: bytes) -> bytes:
    data = struct.pack(">HH", width, height) + rle
    return struct.pack(">HBB", object_id, 0, 0xC0) + len(data).to_bytes(3, "big") + data


def build_sup(video_w: int, video_h: int, cues: list[tuple[float, float]], obj_w: int, obj_h: int) -> bytes:
    margin_x = max(0, (video_w - obj_w) // 2)
    margin_y = max(0, video_h - obj_h - 18)
    chunks: list[bytes] = []
    comp_number = 0
    for cue_index, (start_s, end_s) in enumerate(cues):
        if end_s <= start_s:
            continue
        start_pts = int(round(start_s * PTS_HZ))
        end_pts = int(round(end_s * PTS_HZ))
        bitmap = build_bitmap(obj_w, obj_h, cue_index)
        rle = encode_rle(bitmap, obj_w, obj_h)

        display_set = b"".join(
            [
                packet(PCS, pcs_payload(video_w, video_h, comp_number, [(0, 0, margin_x, margin_y)]), start_pts),
                packet(WDS, wds_payload(0, 0, video_w, video_h), start_pts),
                packet(PDS, pds_payload(), start_pts),
                packet(ODS, ods_payload(0, obj_w, obj_h, rle), start_pts),
                packet(END, b"", start_pts),
            ]
        )
        comp_number = (comp_number + 1) & 0xFFFF
        clear_set = b"".join(
            [
                packet(PCS, pcs_payload(video_w, video_h, comp_number, []), end_pts),
                packet(END, b"", end_pts),
            ]
        )
        comp_number = (comp_number + 1) & 0xFFFF
        chunks.extend((display_set, clear_set))
    return b"".join(chunks)


def parse_cues(raw: str) -> list[tuple[float, float]]:
    cues: list[tuple[float, float]] = []
    for part in raw.split(","):
        part = part.strip()
        if not part:
            continue
        start, end = part.split(":", 1)
        cues.append((float(start), float(end)))
    return cues


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--output", required=True)
    ap.add_argument("--width", type=int, default=640, help="video width")
    ap.add_argument("--height", type=int, default=360, help="video height")
    ap.add_argument("--cues", default="2:5,10:13,20:23,40:43,60:63,80:83,100:103,120:123,140:143")
    ap.add_argument("--object-width", type=int, default=400)
    ap.add_argument("--object-height", type=int, default=56)
    args = ap.parse_args()
    cues = parse_cues(args.cues)
    if not cues:
        ap.error("at least one --cues entry is required")
    data = build_sup(args.width, args.height, cues, args.object_width, args.object_height)
    with open(args.output, "wb") as handle:
        handle.write(data)
    print(f"wrote {args.output}: {len(data)} bytes, {len(cues)} cues, video {args.width}x{args.height}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
