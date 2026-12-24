//! Episode-marker detection for filename stems: `SxxEyy` (incl. multi-episode
//! chains), `NxM`, `Episode`/`Ep`/`E` words and anime absolute numbering
//! (`Title - 05`, `Title - 05v2`). Pure byte scanning, no regex.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EpisodeMarker {
    pub start: usize,
    pub end: usize,
    /// `None` for absolute-numbering markers (`Title - 05`).
    pub season: Option<i32>,
    pub episode: i32,
    pub episode_end: Option<i32>,
}


#[must_use]
pub fn parse_episode_marker(stem: &str) -> Option<EpisodeMarker> {
    let lower = stem.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    find_season_episode(bytes)
        .or_else(|| find_nxm(bytes))
        .or_else(|| find_episode_word(bytes))
        .or_else(|| find_absolute_number(bytes))
}

fn boundary_before(bytes: &[u8], index: usize) -> bool {
    index == 0 || !bytes[index - 1].is_ascii_alphanumeric()
}

fn boundary_after(bytes: &[u8], index: usize) -> bool {
    index >= bytes.len() || !bytes[index].is_ascii_alphanumeric()
}

fn parse_digits(bytes: &[u8], start: usize, end: usize) -> Option<i32> {
    if start >= end {
        return None;
    }
    std::str::from_utf8(bytes.get(start..end)?)
        .ok()?
        .parse::<i32>()
        .ok()
}

fn find_season_episode(bytes: &[u8]) -> Option<EpisodeMarker> {
    let len = bytes.len();
    let mut i = 0;
    while i < len {
        if bytes[i] == b's'
            && boundary_before(bytes, i)
            && let Some(marker) = season_episode_at(bytes, i)
        {
            return Some(marker);
        }
        i += 1;
    }
    None
}

fn season_episode_at(bytes: &[u8], start: usize) -> Option<EpisodeMarker> {
    let len = bytes.len();
    let mut j = start + 1;
    let season_start = j;
    while j < len && bytes[j].is_ascii_digit() {
        j += 1;
    }
    if !(1..=2).contains(&(j - season_start)) {
        return None;
    }
    let mut k = j;
    if k < len && matches!(bytes[k], b' ' | b'.' | b'_' | b'-') {
        k += 1;
    }
    if k >= len || bytes[k] != b'e' {
        return None;
    }
    let mut m = k + 1;
    let ep_start = m;
    while m < len && bytes[m].is_ascii_digit() {
        m += 1;
    }
    if !(1..=3).contains(&(m - ep_start)) {
        return None;
    }
    let season = parse_digits(bytes, season_start, j)?;
    let episode = parse_digits(bytes, ep_start, m)?;

    // Consume chained episodes: E02, -E02, -02, .E02.
    let mut end = m;
    let mut last = episode;
    loop {
        let mut n = end;
        let mut sep = 0u8;
        if n < len && matches!(bytes[n], b'-' | b'.' | b'_' | b' ') {
            sep = bytes[n];
            n += 1;
        }
        if n < len && bytes[n] == b'e' {
            let mut p = n + 1;
            let s = p;
            while p < len && bytes[p].is_ascii_digit() {
                p += 1;
            }
            if (1..=3).contains(&(p - s))
                && let Some(value) = parse_digits(bytes, s, p)
            {
                last = value;
                end = p;
                continue;
            }
        } else if sep == b'-'
            && n < len
            && bytes[n].is_ascii_digit()
        {
            let mut p = n;
            let s = p;
            while p < len && bytes[p].is_ascii_digit() {
                p += 1;
            }
            if (1..=3).contains(&(p - s))
                && let Some(value) = parse_digits(bytes, s, p)
            {
                last = value;
                end = p;
                continue;
            }
        }
        break;
    }
    if !boundary_after(bytes, end) {
        return None;
    }
    Some(EpisodeMarker {
        start,
        end,
        season: Some(season),
        episode,
        episode_end: (last != episode).then_some(last),
    })
}

fn find_nxm(bytes: &[u8]) -> Option<EpisodeMarker> {
    let len = bytes.len();
    let mut i = 0;
    while i < len {
        if bytes[i].is_ascii_digit() && boundary_before(bytes, i) {
            let mut j = i;
            while j < len && bytes[j].is_ascii_digit() {
                j += 1;
            }
            let season_len = j - i;
            if (1..=2).contains(&season_len) && j < len && bytes[j] == b'x' {
                let mut k = j + 1;
                let ep_start = k;
                while k < len && bytes[k].is_ascii_digit() {
                    k += 1;
                }
                if (1..=3).contains(&(k - ep_start))
                    && boundary_after(bytes, k)
                    && let (Some(season), Some(episode)) = (
                        parse_digits(bytes, i, j),
                        parse_digits(bytes, ep_start, k),
                    )
                {
                    return Some(EpisodeMarker {
                        start: i,
                        end: k,
                        season: Some(season),
                        episode,
                        episode_end: None,
                    });
                }
            }
        }
        i += 1;
    }
    None
}

fn find_episode_word(bytes: &[u8]) -> Option<EpisodeMarker> {
    let len = bytes.len();
    let mut i = 0;
    while i < len {
        if boundary_before(bytes, i) {
            if bytes[i..].starts_with(b"episode") {
                let mut n = i + 7;
                while n < len && matches!(bytes[n], b' ' | b'.' | b'_' | b'-') {
                    n += 1;
                }
                let s = n;
                while n < len && bytes[n].is_ascii_digit() {
                    n += 1;
                }
                if (1..=3).contains(&(n - s))
                    && boundary_after(bytes, n)
                    && let Some(episode) = parse_digits(bytes, s, n)
                {
                    return Some(EpisodeMarker {
                        start: i,
                        end: n,
                        season: None,
                        episode,
                        episode_end: None,
                    });
                }
            }
            if bytes[i] == b'e' && i + 1 < len && bytes[i + 1] == b'p' {
                let mut n = i + 2;
                while n < len && matches!(bytes[n], b' ' | b'.' | b'_' | b'-') {
                    n += 1;
                }
                let s = n;
                while n < len && bytes[n].is_ascii_digit() {
                    n += 1;
                }
                if (1..=3).contains(&(n - s))
                    && boundary_after(bytes, n)
                    && let Some(episode) = parse_digits(bytes, s, n)
                {
                    return Some(EpisodeMarker {
                        start: i,
                        end: n,
                        season: None,
                        episode,
                        episode_end: None,
                    });
                }
            }
            if bytes[i] == b'e' {
                let mut n = i + 1;
                let s = n;
                while n < len && bytes[n].is_ascii_digit() {
                    n += 1;
                }
                if (1..=3).contains(&(n - s))
                    && boundary_after(bytes, n)
                    && let Some(episode) = parse_digits(bytes, s, n)
                {
                    return Some(EpisodeMarker {
                        start: i,
                        end: n,
                        season: None,
                        episode,
                        episode_end: None,
                    });
                }
            }
        }
        i += 1;
    }
    None
}

fn find_absolute_number(bytes: &[u8]) -> Option<EpisodeMarker> {
    let len = bytes.len();
    let mut i = 0;
    while i + 2 < len {
        if bytes[i] == b' ' && bytes[i + 1] == b'-' && bytes[i + 2] == b' ' {
            let mut n = i + 3;
            let s = n;
            while n < len && bytes[n].is_ascii_digit() {
                n += 1;
            }
            if (1..=3).contains(&(n - s)) {
                // Optional version suffix (`05v2`).
                let mut end = n;
                if end < len && bytes[end] == b'v' {
                    let mut p = end + 1;
                    let vs = p;
                    while p < len && bytes[p].is_ascii_digit() {
                        p += 1;
                    }
                    if (1..=2).contains(&(p - vs)) {
                        end = p;
                    }
                }
                if boundary_after(bytes, end)
                    && let Some(episode) = parse_digits(bytes, s, n)
                {
                    return Some(EpisodeMarker {
                        start: i,
                        end,
                        season: None,
                        episode,
                        episode_end: None,
                    });
                }
            }
        }
        i += 1;
    }
    None
}

