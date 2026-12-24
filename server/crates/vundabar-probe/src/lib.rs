//! `vundabar-probe`: deterministic container probing (ffprobe-backed) and
//! Films / Series / Anime path & filename parsing.
//!
//! The crate is **pure synchronous** (`std::process::Command` + `serde_json`)
//! so it never depends on Tokio and is trivial to test. Callers run
//! [`probe_path`] inside `spawn_blocking` / a bounded worker pool and never
//! write to, rename or delete the probed media file.
//!
//! * [`ffprobe`] runs `ffprobe -v error -print_format json -show_format
//!   -show_streams -show_chapters <path>` and maps the JSON into
//!   [`ProbeOutput`]: container/duration/size, video/audio/subtitle/
//!   attachment streams (codec, profile, level, dimensions, channels,
//!   bitrate, language/title tags, default/forced disposition, HDR format,
//!   attachment filename/mimetype), chapters and format title.
//! * [`naming`] is a deterministic, regex-free parser for film folders,
//!   series folders, `Season NN` directories, `SxxEyy` (incl. multi-episode
//!   `S01E01E02` / `S01E01-E02`), `NxM`, `Episode N`, anime absolute numbering
//!   (`Title - 05`) and release-tag cleanup (`1080p`, `REPACK`, `WEB-DL`,
//!   `x265`, `-GROUP`, `[Group]`).
//!
//! Reference clones (`Luthesca/`, `ivikwe/`, `Musika/`, `jellyfin/`) were not
//! consulted for implementation; the parser is original Vundabar code.

pub mod ffprobe;
pub mod naming;

pub use ffprobe::{
    ProbeChapter, ProbeError, ProbeOutput, ProbeStream, StreamKind, container_for_path, probe_json,
    probe_path,
};
pub use naming::{
    CleanText, EpisodeMarker, ParsedEntry, ParsedKind, clean_title_text, is_nfo_extension,
    is_subtitle_extension, is_video_extension, normalize_for_compare, parse_episode_marker,
    parse_season_dir, parse_watch_path, sort_title,
};
