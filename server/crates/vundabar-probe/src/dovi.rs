//! Pure-Rust parser for the 24-byte `DOVIDecoderConfigurationRecord`
//! (`dvcC` / `dvvC` boxes in MP4 and `BlockAdditionMapping` in MKV).
//!
//! Zero external dependencies and zero panics.

/// Decoded Dolby Vision configuration metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DoviInfo {
    pub profile: u8,
    pub level: u8,
    pub rpu_present: bool,
    pub el_present: bool,
    pub bl_present: bool,
    /// Base-layer signal compatibility ID:
    /// * `0` — none (e.g. Profile 5 IPT-PQ-C2)
    /// * `1` — HDR10 (e.g. Profile 8.1)
    /// * `4` — HLG (e.g. Profile 8.4)
    /// * `6` — Blu-ray HDR10 (e.g. Profile 7)
    pub bl_compat_id: u8,
}

impl DoviInfo {
    /// Canonical HDR kind string for this Dolby Vision configuration.
    #[must_use]
    pub fn hdr_kind(self) -> &'static str {
        dovi_hdr_kind(i32::from(self.profile), i32::from(self.bl_compat_id))
    }

    /// Base-layer fallback HDR format when a client cannot render Dolby Vision
    /// RPU dynamic metadata (`None` for Profile 5 which has no HDR10/HLG base).
    #[must_use]
    pub fn fallback_hdr_format(self) -> Option<&'static str> {
        dovi_fallback_hdr_format(i32::from(self.profile), i32::from(self.bl_compat_id))
    }
}

/// Map `(dv_profile, dv_bl_compat_id)` to the canonical HDR kind identifier.
#[must_use]
pub fn dovi_hdr_kind(profile: i32, bl_compat_id: i32) -> &'static str {
    match (profile, bl_compat_id) {
        (5, _) => "dv_p5",
        (7, _) => "dv_p7",
        (8, 1) => "dv_p8_1",
        (8, 4) => "dv_p8_4",
        (8, _) => "dv_p8",
        _ => "dolby_vision",
    }
}

/// Map `(dv_profile, dv_bl_compat_id)` to its compatible base-layer HDR format.
#[must_use]
pub fn dovi_fallback_hdr_format(profile: i32, bl_compat_id: i32) -> Option<&'static str> {
    match (profile, bl_compat_id) {
        (5, _) => None,
        (7, _) | (8, 1) => Some("hdr10"),
        (8, 4) => Some("hlg"),
        (_, 1 | 6) => Some("hdr10"),
        (_, 4) => Some("hlg"),
        _ => None,
    }
}

/// Parse a raw `DOVIDecoderConfigurationRecord` (at least 5 bytes).
#[must_use]
pub fn parse_dovi_config(bytes: &[u8]) -> Option<DoviInfo> {
    if bytes.len() < 5 {
        return None;
    }
    let profile = bytes[2] >> 1;
    let level = ((bytes[2] & 0x01) << 5) | (bytes[3] >> 3);
    let rpu_present = ((bytes[3] >> 2) & 0x01) != 0;
    let el_present = ((bytes[3] >> 1) & 0x01) != 0;
    let bl_present = (bytes[3] & 0x01) != 0;
    let bl_compat_id = bytes[4] >> 4;
    if profile == 0 {
        return None;
    }
    Some(DoviInfo {
        profile,
        level,
        rpu_present,
        el_present,
        bl_present,
        bl_compat_id,
    })
}

/// Scan an MKV `BlockAdditionMapping` (`0x41E4`) payload for a `dvcC`/`dvvC`
/// fourCC followed by a `DOVIDecoderConfigurationRecord`.
#[must_use]
pub fn find_dovi_in_mkv_mapping(payload: &[u8]) -> Option<DoviInfo> {
    for (idx, win) in payload.windows(4).enumerate() {
        if win == b"dvcC" || win == b"dvvC" {
            // In MKV BlockAdditionMapping, the fourCC is typically in
            // BlockAddIDType (0x41E7) and the 24-byte record follows in
            // BlockAddIDExtraData (0x41ED). Walk forward to locate the
            // 0x41ED element payload when present, or try directly after fourCC.
            let rest = &payload[idx + 4..];
            if let Some(record) = extract_mkv_extra_data(rest)
                && let Some(info) = parse_dovi_config(record)
            {
                return Some(info);
            }
            if let Some(info) = parse_dovi_config(rest) {
                return Some(info);
            }
        }
    }
    None
}

fn extract_mkv_extra_data(buf: &[u8]) -> Option<&[u8]> {
    for (idx, win) in buf.windows(2).enumerate() {
        if win == [0x41, 0xED] {
            let size_start = idx + 2;
            let first = *buf.get(size_start)?;
            // 1-byte EBML VINT size (0x80..=0xFE -> len 0..=126; DOVI record is 24 bytes).
            if (first & 0x80) != 0 {
                let len = usize::from(first & 0x7F);
                let data_start = size_start + 1;
                let data_end = data_start.checked_add(len)?;
                return buf.get(data_start..data_end);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_dovi_record(
        profile: u8,
        level: u8,
        rpu: bool,
        el: bool,
        bl: bool,
        compat: u8,
    ) -> [u8; 24] {
        let mut rec = [0u8; 24];
        rec[0] = 1;
        rec[1] = 0;
        rec[2] = (profile << 1) | ((level >> 5) & 1);
        rec[3] = ((level & 0x1F) << 3) | (u8::from(rpu) << 2) | (u8::from(el) << 1) | u8::from(bl);
        rec[4] = compat << 4;
        rec
    }

    #[test]
    fn parses_profiles_5_7_8_1_and_8_4() {
        let p5 = parse_dovi_config(&make_dovi_record(5, 6, true, false, true, 0));
        assert_eq!(
            p5,
            Some(DoviInfo {
                profile: 5,
                level: 6,
                rpu_present: true,
                el_present: false,
                bl_present: true,
                bl_compat_id: 0,
            })
        );
        assert_eq!(p5.map(DoviInfo::hdr_kind), Some("dv_p5"));
        assert_eq!(p5.and_then(DoviInfo::fallback_hdr_format), None);

        let p7 = parse_dovi_config(&make_dovi_record(7, 6, true, true, true, 6));
        assert_eq!(p7.map(DoviInfo::hdr_kind), Some("dv_p7"));
        assert_eq!(p7.and_then(DoviInfo::fallback_hdr_format), Some("hdr10"));

        let p81 = parse_dovi_config(&make_dovi_record(8, 6, true, false, true, 1));
        assert_eq!(p81.map(DoviInfo::hdr_kind), Some("dv_p8_1"));
        assert_eq!(p81.and_then(DoviInfo::fallback_hdr_format), Some("hdr10"));

        let p84 = parse_dovi_config(&make_dovi_record(8, 6, true, false, true, 4));
        assert_eq!(p84.map(DoviInfo::hdr_kind), Some("dv_p8_4"));
        assert_eq!(p84.and_then(DoviInfo::fallback_hdr_format), Some("hlg"));
    }

    #[test]
    fn extracts_dovi_from_mkv_block_addition_mapping() {
        let rec = make_dovi_record(8, 6, true, false, true, 1);
        let mut mapping = Vec::new();
        mapping.extend_from_slice(b"dvvC");
        mapping.extend_from_slice(&[0x41, 0xED, 0x80 | 24]);
        mapping.extend_from_slice(&rec);
        let parsed = find_dovi_in_mkv_mapping(&mapping);
        assert_eq!(parsed.map(|d| (d.profile, d.bl_compat_id)), Some((8, 1)));
    }
}
