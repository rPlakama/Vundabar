//! Pure-Rust SRT, WebVTT, and ASS/SSA subtitle parser & time-indexed cue engine.

use crate::player::ActiveSubtitleCue;

/// Parsed, sorted subtitle timeline ready for O(log N) playback cue lookups.
#[derive(Debug, Clone, Default)]
pub struct SubtitleTrackCues {
    cues: Vec<ActiveSubtitleCue>,
}

impl SubtitleTrackCues {
    /// Auto-detect and parse SRT, WebVTT, or ASS/SSA subtitle text.
    #[must_use]
    pub fn parse(raw: &str) -> Self {
        let clean = raw
            .strip_prefix('\u{feff}')
            .unwrap_or(raw)
            .replace("\r\n", "\n")
            .replace('\r', "\n");
        let mut cues = if clean.contains("[Events]") && clean.contains("Dialogue:") {
            parse_ass(&clean)
        } else {
            parse_srt_or_vtt(&clean)
        };
        cues.sort_by_key(|c| (c.start_ms, c.end_ms));
        Self { cues }
    }

    /// Return all cues active at `position_ms`.
    #[must_use]
    pub fn active_at(&self, position_ms: i64) -> Vec<ActiveSubtitleCue> {
        self.cues
            .iter()
            .filter(|c| position_ms >= c.start_ms && position_ms < c.end_ms)
            .cloned()
            .collect()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.cues.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.cues.is_empty()
    }
}

fn parse_timestamp_ms(raw: &str) -> Option<i64> {
    let token = raw.split_whitespace().next()?;
    let norm = token.replace(',', ".");
    let parts: Vec<&str> = norm.split(':').collect();
    let (hours, mins, secs_f) = match parts.as_slice() {
        [h, m, s] => (
            h.parse::<i64>().ok()?,
            m.parse::<i64>().ok()?,
            s.parse::<f64>().ok()?,
        ),
        [m, s] => (0i64, m.parse::<i64>().ok()?, s.parse::<f64>().ok()?),
        _ => return None,
    };
    if !secs_f.is_finite() || secs_f < 0.0 || hours < 0 || mins < 0 {
        return None;
    }
    Some(hours * 3_600_000 + mins * 60_000 + (secs_f * 1000.0).round() as i64)
}

fn parse_srt_or_vtt(text: &str) -> Vec<ActiveSubtitleCue> {
    let mut cues = Vec::new();
    for block in text.split("\n\n") {
        let lines: Vec<&str> = block
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        let Some(arrow_idx) = lines.iter().position(|l| l.contains("-->")) else {
            continue;
        };
        let Some((left, right)) = lines[arrow_idx].split_once("-->") else {
            continue;
        };
        let (Some(start_ms), Some(end_ms)) = (parse_timestamp_ms(left), parse_timestamp_ms(right))
        else {
            continue;
        };
        if end_ms <= start_ms {
            continue;
        }
        let body = strip_html_tags(&lines[arrow_idx + 1..].join("\n"));
        if !body.is_empty() {
            cues.push(ActiveSubtitleCue {
                start_ms,
                end_ms,
                text: body,
            });
        }
    }
    cues
}

fn parse_ass(text: &str) -> Vec<ActiveSubtitleCue> {
    let mut cues = Vec::new();
    for line in text.lines() {
        let Some(rest) = line.strip_prefix("Dialogue:") else {
            continue;
        };
        let fields: Vec<&str> = rest.splitn(10, ',').collect();
        if fields.len() < 10 {
            continue;
        }
        let (Some(start_ms), Some(end_ms)) =
            (parse_timestamp_ms(fields[1]), parse_timestamp_ms(fields[2]))
        else {
            continue;
        };
        if end_ms <= start_ms {
            continue;
        }
        let body = strip_ass_tags(fields[9]);
        if !body.is_empty() {
            cues.push(ActiveSubtitleCue {
                start_ms,
                end_ms,
                text: body,
            });
        }
    }
    cues
}

fn strip_ass_tags(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut depth = 0u32;
    for ch in raw.chars() {
        match ch {
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            _ if depth == 0 => out.push(ch),
            _ => {}
        }
    }
    out.replace("\\N", "\n")
        .replace("\\n", "\n")
        .replace("\\h", " ")
        .trim()
        .to_owned()
}

fn strip_html_tags(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_tag = false;
    for ch in raw.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_vtt_and_ass_cues_with_tag_stripping() {
        let vtt = "WEBVTT\n\n00:00:01.000 --> 00:00:03.500\n<i>Hello</i> world\n";
        let parsed = SubtitleTrackCues::parse(vtt);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed.active_at(2_000)[0].text, "Hello world");
        assert!(parsed.active_at(4_000).is_empty());

        let ass = "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:02.00,0:00:05.50,Default,,0,0,0,,{\\an8\\i1}Line 1\\NLine 2\n";
        let parsed_ass = SubtitleTrackCues::parse(ass);
        assert_eq!(parsed_ass.len(), 1);
        assert_eq!(parsed_ass.active_at(3_000)[0].text, "Line 1\nLine 2");
    }
}
