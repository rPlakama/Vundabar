#!/usr/bin/env bash
# Vundabar Web Player rework — synthetic verification media generator.
#
# Run inside the pinned dev shell (ffmpeg, ffprobe, python3, fc-match):
#   nix develop .# -c bash scripts/verify-player-media.sh
#
# Output: ${VND_VERIFY_DIR:-/tmp/vnd-player-verify}/{library,assets,probe}
# (fresh on every run; override the base dir with VND_VERIFY_DIR).
# The library is a scanner-shaped Watch tree:
#   Films/Test Film (2020)/Test Film (2020).mp4          (Direct Play, 160 s)
#   Series/Test Show/Season 01/...S01E01.1080p.mkv       (HLS remux, embedded SRT + font attachment, external ASS)
#   Series/Test Show/Season 01/...S01E02.1080p.mkv       (HLS remux + PGS burn-in track, embedded SRT)
# All video is 640x360 @ 24 fps H.264 yuv420p, 1 s GOP; audio is AAC-LC 48 kHz stereo.
set -euo pipefail

SCRIPT_DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
BASE="${VND_VERIFY_DIR:-/tmp/vnd-player-verify}"
LIB="$BASE/library"
ASSETS="$BASE/assets"
TOOLS="$SCRIPT_DIR/lib"
PGS_DIR="$BASE/probe/pgs"
DUR=160
FPS=24

for tool in ffmpeg ffprobe python3 fc-match; do
  command -v "$tool" >/dev/null 2>&1 || { echo "gen-media: missing $tool (run inside nix develop .#)" >&2; exit 1; }
done

rm -rf "$LIB" "$PGS_DIR" "$ASSETS"
mkdir -p "$LIB/Films/Test Film (2020)" "$LIB/Series/Test Show/Season 01" "$ASSETS" "$PGS_DIR"

# Resolve a deterministic TTF to embed as an MKV font attachment. DejaVu Sans
# is present in the pinned dev shell; the ASS style references that family.
FONT="$(fc-match -f '%{file}' 'DejaVu Sans' 2>/dev/null | head -1 || true)"
[ -n "$FONT" ] && [ -f "$FONT" ] || FONT=/nix/store/71ypi9h92rrm0dnj3ag4vxpfmmrgxfaa-dejavu-fonts-2.37/share/fonts/truetype/DejaVuSans.ttf
[ -f "$FONT" ] || { echo "gen-media: DejaVuSans.ttf not found" >&2; exit 1; }
cp "$FONT" "$ASSETS/DejaVuSans.ttf"

# --- Static sidecar text assets ---------------------------------------------
cat > "$ASSETS/subs.srt" <<'EOF'
1
00:00:02,000 --> 00:00:05,000
Verification subtitle cue one.

2
00:00:10,000 --> 00:00:13,000
Verification subtitle cue two.

3
00:00:20,000 --> 00:00:23,000
Verification subtitle cue three.

4
00:00:40,000 --> 00:00:43,000
Verification subtitle cue four.

5
00:01:00,000 --> 00:01:03,000
Verification subtitle cue five.

6
00:01:30,000 --> 00:01:33,000
Verification subtitle cue six.

7
00:02:00,000 --> 00:02:03,000
Verification subtitle cue seven.

8
00:02:20,000 --> 00:02:23,000
Verification subtitle cue eight.

9
00:02:34,000 --> 00:02:37,000
Verification subtitle cue nine.
EOF

cat > "$ASSETS/Test.Show.S01E01.ja.ass" <<'EOF'
[Script Info]
Title: Vundabar Verification ASS
ScriptType: v4.00+
WrapStyle: 0
ScaledBorderAndShadow: yes
PlayResX: 640
PlayResY: 360
YCbCr Matrix: TV.601

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Dialogue,DejaVu Sans,22,&H00FFFFFF,&H000000FF,&H00000000,&H80000000,0,0,0,0,100,100,0,0,1,2,1,2,24,24,18,1
Style: TopTitle,DejaVu Sans,20,&H0000FFFF,&H000000FF,&H00000000,&H80000000,-1,0,0,0,100,100,0,0,1,2,1,8,24,24,12,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:02.00,0:00:06.00,TopTitle,Verifier,0,0,0,,{\an8\pos(320,28)\fad(120,120)}VUNDABAR ASS RENDER TEST
Dialogue: 0,0:00:02.00,0:00:06.00,Dialogue,Verifier,0,0,0,,{\an2\pos(320,334)\fad(120,120)}ASS cue one: styled typesetting\Nwith embedded DejaVu Sans font
Dialogue: 0,0:00:10.00,0:00:14.00,Dialogue,Verifier,0,0,0,,{\an2\pos(320,334)\fad(120,120)}ASS cue two: positioned bottom center
Dialogue: 0,0:00:20.00,0:00:24.00,Dialogue,Verifier,0,0,0,,{\an2\pos(320,334)\fad(120,120)}ASS cue three: twenty seconds in
Dialogue: 0,0:00:40.00,0:00:44.00,Dialogue,Verifier,0,0,0,,{\an2\pos(320,334)\fad(120,120)}ASS cue four: forty seconds in
Dialogue: 0,0:01:00.00,0:01:04.00,Dialogue,Verifier,0,0,0,,{\an2\pos(320,334)\fad(120,120)}ASS cue five: sixty seconds in
Dialogue: 0,0:01:30.00,0:01:34.00,Dialogue,Verifier,0,0,0,,{\an2\pos(320,334)\fad(120,120)}ASS cue six: ninety seconds in
Dialogue: 0,0:02:00.00,0:02:04.00,Dialogue,Verifier,0,0,0,,{\an2\pos(320,334)\fad(120,120)}ASS cue seven: two minutes in
Dialogue: 0,0:02:20.00,0:02:24.00,Dialogue,Verifier,0,0,0,,{\an2\pos(320,334)\fad(120,120)}ASS cue eight: two twenty in
Dialogue: 0,0:02:34.00,0:02:38.00,Dialogue,Verifier,0,0,0,,{\an2\pos(320,334)\fad(120,120)}ASS cue nine: near the tail
EOF

cat > "$ASSETS/Test Film (2020).nfo" <<'EOF'
<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<movie>
  <title>Test Film</title>
  <year>2020</year>
  <plot>Synthetic 160-second H.264/AAC MP4 used to verify Direct Play, pause/resume stability and seeking in the reworked Web player.</plot>
  <genre>Drama</genre>
  <studio>Verification Studio</studio>
  <tag>verification</tag>
</movie>
EOF

cat > "$ASSETS/tvshow.nfo" <<'EOF'
<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<tvshow>
  <title>Test Show</title>
  <year>2021</year>
  <plot>Synthetic 160-second MKV episodes used to verify full-timeline VOD HLS, subtitle switching (SRT/ASS/fonts) and PGS burn-in in the reworked Web player.</plot>
  <genre>Drama</genre>
  <studio>Verification Studio</studio>
  <tag>verification</tag>
</tvshow>
EOF

cat > "$ASSETS/Test.Show.S01E01.1080p.nfo" <<'EOF'
<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<episodedetails>
  <title>Embedded SRT and External ASS</title>
  <season>1</season>
  <episode>1</episode>
  <plot>MKV remux path: embedded SubRip track, external ASS sidecar with styling and an embedded DejaVu Sans font attachment.</plot>
</episodedetails>
EOF

cat > "$ASSETS/Test.Show.S01E02.1080p.nfo" <<'EOF'
<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<episodedetails>
  <title>PGS Burn-in</title>
  <season>1</season>
  <episode>2</episode>
  <plot>MKV remux/burn-in path: embedded SubRip track plus a synthetic HDMV PGS bitmap subtitle track requiring server-side overlay burn-in.</plot>
</episodedetails>
EOF

# --- Base 150 s H.264/AAC media ---------------------------------------------
# 1 s GOP (24 frames) with closed GOP so remux -ss lands on clean keyframes.
ffmpeg -hide_banner -loglevel error -y \
  -f lavfi -i "testsrc2=size=640x360:rate=${FPS}:duration=${DUR}" \
  -f lavfi -i "sine=frequency=440:sample_rate=48000:duration=${DUR}" \
  -filter_complex "[1:a]volume=0.25[a]" \
  -map 0:v -map "[a]" \
  -c:v libx264 -preset ultrafast -crf 27 -pix_fmt yuv420p \
  -g "${FPS}" -keyint_min "${FPS}" -sc_threshold 0 -x264-params "open_gop=0" \
  -c:a aac -b:a 128k -ar 48000 -ac 2 \
  -metadata title="Vundabar Verify Base" \
  "$ASSETS/base-${DUR}s.mkv"

# --- Film: MP4 Direct Play + external SRT sidecar ---------------------------
ffmpeg -hide_banner -loglevel error -y -i "$ASSETS/base-${DUR}s.mkv" \
  -map 0:v -map 0:a -c:v copy -c:a copy -movflags +faststart \
  -metadata title="Test Film" \
  "$LIB/Films/Test Film (2020)/Test Film (2020).mp4"
cp "$ASSETS/subs.srt" "$LIB/Films/Test Film (2020)/Test Film (2020).en.srt"
cp "$ASSETS/Test Film (2020).nfo" "$LIB/Films/Test Film (2020)/Test Film (2020).nfo"

# --- Synthetic HDMV PGS stream for E02 --------------------------------------
python3 "$TOOLS/make_pgs.py" --output "$PGS_DIR/e02.sup" \
  --width 640 --height 360 --object-width 400 --object-height 56 \
  --cues "2:5,10:13,20:23,40:43,60:63,80:83,100:103,120:123,140:143,154:157"

# --- E01: MKV video/audio copy + embedded SubRip + font attachment ----------
# The external ASS sidecar lives next to the MKV (scanner discovers it and the
# planner exposes raw ASS + the embedded font through PlaybackInfo.fonts).
ffmpeg -hide_banner -loglevel error -y \
  -i "$ASSETS/base-${DUR}s.mkv" \
  -i "$ASSETS/subs.srt" \
  -attach "$ASSETS/DejaVuSans.ttf" \
  -map 0:v -map 0:a -map 1:s \
  -c:v copy -c:a copy -c:s copy \
  -metadata:s:a:0 language=eng -metadata:s:a:0 title="English AAC" \
  -metadata:s:s:0 language=eng -metadata:s:s:0 title="English (embedded SRT)" \
  -disposition:s:0 0 \
  -metadata:s:t:0 mimetype=font/ttf -metadata:s:t:0 filename=DejaVuSans.ttf \
  -metadata title="Test Show S01E01" \
  "$LIB/Series/Test Show/Season 01/Test.Show.S01E01.1080p.mkv"
cp "$ASSETS/Test.Show.S01E01.ja.ass" "$LIB/Series/Test Show/Season 01/Test.Show.S01E01.ja.ass"
cp "$ASSETS/Test.Show.S01E01.1080p.nfo" "$LIB/Series/Test Show/Season 01/Test.Show.S01E01.1080p.nfo"

# --- E02: MKV video/audio copy + embedded SubRip + PGS image track ----------
# -copyts preserves the SUP/PGS and SRT packet PTS; without it FFmpeg shifts
# the first PGS display set (2 s) down to 0 and every cue would appear 2 s early.
ffmpeg -hide_banner -loglevel error -y -copyts \
  -i "$ASSETS/base-${DUR}s.mkv" \
  -i "$ASSETS/subs.srt" \
  -f sup -i "$PGS_DIR/e02.sup" \
  -map 0:v -map 0:a -map 1:s -map 2:s \
  -c:v copy -c:a copy -c:s copy \
  -metadata:s:a:0 language=eng -metadata:s:a:0 title="English AAC" \
  -metadata:s:s:0 language=eng -metadata:s:s:0 title="English (embedded SRT)" \
  -metadata:s:s:1 language=jpn -metadata:s:s:1 title="Japanese (PGS burn-in)" \
  -disposition:s:0 0 -disposition:s:1 0 \
  -metadata title="Test Show S01E02" \
  "$LIB/Series/Test Show/Season 01/Test.Show.S01E02.1080p.mkv"
cp "$ASSETS/Test.Show.S01E02.1080p.nfo" "$LIB/Series/Test Show/Season 01/Test.Show.S01E02.1080p.nfo"
cp "$ASSETS/tvshow.nfo" "$LIB/Series/Test Show/tvshow.nfo"

# --- Manifest with ffprobe summaries + sizes --------------------------------
python3 - "$LIB" "$ASSETS" <<'PY'
import json, os, subprocess, sys, hashlib

lib, assets = sys.argv[1], sys.argv[2]
roots = [lib, assets]

def probe(path):
    out = subprocess.run(
        ["ffprobe", "-v", "error", "-show_entries",
         "format=duration,size,format_name:stream=index,codec_type,codec_name,width,height,r_frame_rate,channels,sample_rate:stream_tags=language,title:stream_disposition=default,forced:stream_tags=filename,mimetype",
         "-of", "json", path], capture_output=True, text=True)
    try:
        return json.loads(out.stdout or "{}")
    except json.JSONDecodeError:
        return {"error": out.stderr.strip()}

entries = []
for root in roots:
    for dirpath, _dirs, files in os.walk(root):
        for name in sorted(files):
            path = os.path.join(dirpath, name)
            data = open(path, "rb").read()
            rel = os.path.relpath(path, os.path.dirname(lib))
            entry = {
                "path": rel,
                "absolute": path,
                "bytes": len(data),
                "sha256": hashlib.sha256(data).hexdigest(),
            }
            if name.endswith((".mkv", ".mp4", ".ass", ".sup", ".srt")):
                entry["probe"] = probe(path)
            entries.append(entry)
entries.sort(key=lambda e: e["path"])
manifest = {
    "generated_by": "scripts/verify-player-media.sh",
    "library": lib,
    "assets": assets,
    "planned_segment_seconds": 6,
    "expected_hls_segments_by_duration": {
        "film_mp4": 27,
        "e01_mkv": 27,
        "e02_mkv": 27,
    },
    "files": entries,
}
with open(os.path.join(assets, "media-manifest.json"), "w") as fh:
    json.dump(manifest, fh, indent=2)
for e in entries:
    print(f"{e['bytes']:>10}  {e['sha256'][:12]}  {e['path']}")
PY

echo "gen-media: done"
