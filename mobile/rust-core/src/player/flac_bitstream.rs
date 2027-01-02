//! FLAC frame bitstream walker: CRC-8/CRC-16, frame header parsing (sync,
//! block/sample rate codes, UTF-8 frame/sample number, CRC-8 validation) and
//! full subframe/residual walking to compute exact frame boundaries and verify
//! the trailing CRC-16. Pure functions over a byte slice so the streaming
//! demuxer can retry with a larger buffer whenever the walker needs more bytes.

#[derive(Debug, Clone, Copy)]
pub(crate) struct FlacStreamInfo {
    pub(crate) min_blocksize: u16,
    pub(crate) max_blocksize: u16,
    pub(crate) sample_rate: u32,
    pub(crate) channels: u8,
    pub(crate) bits_per_sample: u8,
    pub(crate) total_samples: u64,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct FlacFrameHeader {
    pub(crate) blocking_variable: bool,
    pub(crate) blocksize: u32,
    pub(crate) sample_rate: u32,
    pub(crate) channels: u8,
    pub(crate) bits_per_sample: u8,
    pub(crate) number: u64,
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum HeaderStep {
    Ok { header: FlacFrameHeader, header_len: usize },
    NeedMore,
    Invalid,
}

#[derive(Debug)]
pub(crate) enum FrameParse {
    Ok { header: FlacFrameHeader, len: usize },
    NeedMore,
    Invalid,
}

/// CRC-8 used by FLAC frame headers (poly `0x07`, init 0, MSB-first).
pub(crate) fn flac_crc8(data: &[u8]) -> u8 {
    let mut crc = 0u8;
    for &byte in data {
        crc ^= byte;
        for _ in 0..8 {
            if crc & 0x80 != 0 {
                crc = (crc << 1) ^ 0x07;
            } else {
                crc <<= 1;
            }
        }
    }
    crc
}

/// CRC-16 used at the end of every FLAC frame (poly `0x8005`, init 0).
pub(crate) fn flac_crc16(data: &[u8]) -> u16 {
    let mut crc = 0u16;
    for &byte in data {
        crc ^= u16::from(byte) << 8;
        for _ in 0..8 {
            if crc & 0x8000 != 0 {
                crc = (crc << 1) ^ 0x8005;
            } else {
                crc <<= 1;
            }
        }
    }
    crc
}

struct BitReader<'a> {
    data: &'a [u8],
    bit_pos: usize,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8], bit_pos: usize) -> Self {
        Self { data, bit_pos }
    }

    fn read_bits(&mut self, n: u32) -> Option<u64> {
        if n == 0 {
            return Some(0);
        }
        if n > 56 {
            return None;
        }
        let end = self.bit_pos.checked_add(n as usize)?;
        if end > self.data.len().checked_mul(8)? {
            return None;
        }
        let mut value = 0u64;
        for _ in 0..n {
            let byte = self.data[self.bit_pos >> 3];
            let bit = (byte >> (7 - (self.bit_pos & 7))) & 0x01;
            value = (value << 1) | u64::from(bit);
            self.bit_pos += 1;
        }
        Some(value)
    }

    fn skip_bits(&mut self, n: u64) -> bool {
        let Ok(n) = usize::try_from(n) else {
            return false;
        };
        let Some(end) = self.bit_pos.checked_add(n) else {
            return false;
        };
        let Some(total) = self.data.len().checked_mul(8) else {
            return false;
        };
        if end > total {
            return false;
        }
        self.bit_pos = end;
        true
    }

    fn read_unary(&mut self) -> Option<u32> {
        let mut count = 0u32;
        loop {
            let byte_idx = self.bit_pos >> 3;
            if byte_idx >= self.data.len() {
                return None;
            }
            let bit_off = self.bit_pos & 7;
            let shifted = self.data[byte_idx] << bit_off;
            if shifted == 0 {
                count = count.checked_add(8 - bit_off as u32)?;
                self.bit_pos += 8 - bit_off;
                if count > (1 << 26) {
                    return None;
                }
                continue;
            }
            let zeros = shifted.leading_zeros() as usize;
            count = count.checked_add(zeros as u32)?;
            self.bit_pos += zeros + 1;
            return Some(count);
        }
    }
}

fn read_u8_at(data: &[u8], pos: &mut usize) -> Option<u8> {
    let byte = *data.get(*pos)?;
    *pos += 1;
    Some(byte)
}

fn read_u16_be_at(data: &[u8], pos: &mut usize) -> Option<u16> {
    let hi = *data.get(*pos)?;
    let lo = *data.get(*pos + 1)?;
    *pos += 2;
    Some(u16::from_be_bytes([hi, lo]))
}

fn decode_utf8_number(data: &[u8], pos: &mut usize) -> Option<u64> {
    let first = *data.get(*pos)?;
    *pos += 1;
    if first & 0x80 == 0 {
        return Some(u64::from(first));
    }
    let leading = first.leading_ones() as usize;
    if !(2..=7).contains(&leading) {
        return None;
    }
    let extra = leading - 1;
    let mask = match leading {
        2 => 0x1F,
        3 => 0x0F,
        4 => 0x07,
        5 => 0x03,
        6 => 0x01,
        _ => 0x00,
    };
    let mut value = u64::from(first & mask);
    for _ in 0..extra {
        let byte = *data.get(*pos)?;
        *pos += 1;
        if byte & 0xC0 != 0x80 {
            return None;
        }
        value = (value << 6) | u64::from(byte & 0x3F);
    }
    Some(value)
}

fn resolve_sample_rate_code(code: u8) -> Option<u32> {
    Some(match code {
        0 => 0,
        1 => 88_200,
        2 => 176_400,
        3 => 192_000,
        4 => 8_000,
        5 => 16_000,
        6 => 22_050,
        7 => 24_000,
        8 => 32_000,
        9 => 44_100,
        10 => 48_000,
        11 => 96_000,
        12..=14 => 0xFFFF_FFFE,
        _ => return None,
    })
}

pub(crate) fn parse_frame_header(data: &[u8], defaults: &FlacStreamInfo) -> HeaderStep {
    if data.len() < 7 {
        return HeaderStep::NeedMore;
    }
    let first = u16::from_be_bytes([data[0], data[1]]);
    if first & 0xFFFE != 0xFFF8 {
        return HeaderStep::Invalid;
    }
    let blocking_variable = (first & 0x0001) != 0;
    let block_code = (data[2] >> 4) & 0x0F;
    let rate_code = data[2] & 0x0F;
    let channel_assign = (data[3] >> 4) & 0x0F;
    let size_code = (data[3] >> 1) & 0x07;
    if data[3] & 0x01 != 0 {
        return HeaderStep::Invalid;
    }
    let channels = match channel_assign {
        0..=7 => channel_assign + 1,
        8..=10 => 2,
        _ => return HeaderStep::Invalid,
    };
    let bits_per_sample = match size_code {
        0 => defaults.bits_per_sample,
        1 => 8,
        2 => 12,
        3 => return HeaderStep::Invalid,
        4 => 16,
        5 => 20,
        6 => 24,
        7 => 32,
        _ => return HeaderStep::Invalid,
    };
    let mut sample_rate = match resolve_sample_rate_code(rate_code) {
        Some(0) => defaults.sample_rate,
        Some(rate) if rate != 0xFFFF_FFFE => rate,
        Some(_) => 0,
        None => return HeaderStep::Invalid,
    };
    if !(4..=32).contains(&bits_per_sample) {
        return HeaderStep::Invalid;
    }
    let mut pos = 4usize;
    let Some(number) = decode_utf8_number(data, &mut pos) else {
        return if data.len() <= pos {
            HeaderStep::NeedMore
        } else {
            HeaderStep::Invalid
        };
    };
    let mut blocksize = match block_code {
        0 => return HeaderStep::Invalid,
        1 => 192,
        2..=5 => 576u32 << (block_code - 2),
        6 | 7 => 0,
        8..=15 => 256u32 << (block_code - 8),
        _ => return HeaderStep::Invalid,
    };
    if block_code == 6 || block_code == 7 {
        if block_code == 6 {
            let Some(raw) = read_u8_at(data, &mut pos) else {
                return HeaderStep::NeedMore;
            };
            blocksize = u32::from(raw) + 1;
        } else {
            let Some(raw) = read_u16_be_at(data, &mut pos) else {
                return HeaderStep::NeedMore;
            };
            blocksize = u32::from(raw) + 1;
        }
    }
    match rate_code {
        12 => {
            let Some(raw) = read_u8_at(data, &mut pos) else {
                return HeaderStep::NeedMore;
            };
            sample_rate = u32::from(raw) * 1_000;
        }
        13 => {
            let Some(raw) = read_u16_be_at(data, &mut pos) else {
                return HeaderStep::NeedMore;
            };
            sample_rate = u32::from(raw);
        }
        14 => {
            let Some(raw) = read_u16_be_at(data, &mut pos) else {
                return HeaderStep::NeedMore;
            };
            sample_rate = u32::from(raw) * 10;
        }
        _ => {}
    }
    if blocksize == 0 || blocksize > 65_535 || sample_rate < 1_000 || sample_rate > 655_350 {
        return HeaderStep::Invalid;
    }
    // AOSP rejects mid-stream parameter changes; use the same rule to reject
    // false sync candidates during resync.
    if sample_rate != defaults.sample_rate
        || channels != defaults.channels
        || bits_per_sample != defaults.bits_per_sample
    {
        return HeaderStep::Invalid;
    }
    let Some(stored_crc) = data.get(pos) else {
        return HeaderStep::NeedMore;
    };
    if flac_crc8(&data[..pos]) != *stored_crc {
        return HeaderStep::Invalid;
    }
    HeaderStep::Ok {
        header: FlacFrameHeader {
            blocking_variable,
            blocksize,
            sample_rate,
            channels,
            bits_per_sample,
            number,
        },
        header_len: pos + 1,
    }
}

enum Step {
    Ok,
    NeedMore,
    Invalid,
}

fn skip_residual(reader: &mut BitReader<'_>, order: u64, blocksize: u32) -> Step {
    let Some(method) = reader.read_bits(2) else {
        return Step::NeedMore;
    };
    if method > 1 {
        return Step::Invalid;
    }
    let rice_bits = if method == 0 { 4 } else { 5 };
    let Some(partition_order) = reader.read_bits(4) else {
        return Step::NeedMore;
    };
    let partitions = 1u64 << partition_order;
    if u64::from(blocksize) % partitions != 0 {
        return Step::Invalid;
    }
    let partition_samples = u64::from(blocksize) / partitions;
    if partition_samples < order {
        return Step::Invalid;
    }
    let max_param = (1u64 << rice_bits) - 1;
    for partition in 0..partitions {
        let count = if partition == 0 {
            partition_samples - order
        } else {
            partition_samples
        };
        let Some(param) = reader.read_bits(rice_bits) else {
            return Step::NeedMore;
        };
        if param == max_param {
            let Some(raw_bits) = reader.read_bits(5) else {
                return Step::NeedMore;
            };
            let Some(total_bits) = count.checked_mul(raw_bits) else {
                return Step::Invalid;
            };
            if total_bits > 1 << 32 {
                return Step::Invalid;
            }
            if !reader.skip_bits(total_bits) {
                return Step::NeedMore;
            }
        } else {
            for _ in 0..count {
                let Some(quotient) = reader.read_unary() else {
                    return Step::NeedMore;
                };
                if quotient > (1 << 26) {
                    return Step::Invalid;
                }
                if !reader.skip_bits(param) {
                    return Step::NeedMore;
                }
            }
        }
    }
    Step::Ok
}

pub(crate) fn parse_flac_frame(data: &[u8], defaults: &FlacStreamInfo) -> FrameParse {
    let (header, header_len) = match parse_frame_header(data, defaults) {
        HeaderStep::Ok { header, header_len } => (header, header_len),
        HeaderStep::NeedMore => return FrameParse::NeedMore,
        HeaderStep::Invalid => return FrameParse::Invalid,
    };
    // Recompute channel assignments for side-channel bit widths: parse the
    // assignment nibble again from the (already validated) header bytes.
    let channel_assign = (data[3] >> 4) & 0x0F;
    let base_bps = u32::from(header.bits_per_sample);
    let widths: Vec<u32> = match channel_assign {
        8..=10 => vec![base_bps, base_bps + 1],
        _ => vec![base_bps; usize::from(header.channels)],
    };
    let mut reader = BitReader::new(data, header_len * 8);
    // Drive subframes with explicit per-channel widths.
    for &bps in &widths {
        let Some(zero) = reader.read_bits(1) else {
            return FrameParse::NeedMore;
        };
        if zero != 0 {
            return FrameParse::Invalid;
        }
        let Some(subtype) = reader.read_bits(6) else {
            return FrameParse::NeedMore;
        };
        let Some(wasted_flag) = reader.read_bits(1) else {
            return FrameParse::NeedMore;
        };
        let mut effective_bps = i64::from(bps);
        if wasted_flag == 1 {
            let Some(raw_wasted) = reader.read_unary() else {
                return FrameParse::NeedMore;
            };
            let wasted = raw_wasted.saturating_add(1);
            if wasted > 32 || wasted as i64 >= effective_bps {
                return FrameParse::Invalid;
            }
            effective_bps -= i64::from(wasted);
        }
        let blocksize = u64::from(header.blocksize);
        let ch_bps = effective_bps as u64;
        match subtype {
            0 => {
                if !reader.skip_bits(ch_bps) {
                    return FrameParse::NeedMore;
                }
            }
            1 => {
                let Some(total) = blocksize.checked_mul(ch_bps) else {
                    return FrameParse::Invalid;
                };
                if !reader.skip_bits(total) {
                    return FrameParse::NeedMore;
                }
            }
            8..=12 => {
                let order = subtype - 8;
                let Some(warmup) = order.checked_mul(ch_bps) else {
                    return FrameParse::Invalid;
                };
                if !reader.skip_bits(warmup) {
                    return FrameParse::NeedMore;
                }
                if order > blocksize {
                    return FrameParse::Invalid;
                }
                match skip_residual(&mut reader, order, header.blocksize) {
                    Step::Ok => {}
                    Step::NeedMore => return FrameParse::NeedMore,
                    Step::Invalid => return FrameParse::Invalid,
                }
            }
            32..=63 => {
                let order = (subtype & 31) + 1;
                if order > blocksize {
                    return FrameParse::Invalid;
                }
                let Some(warmup) = order.checked_mul(ch_bps) else {
                    return FrameParse::Invalid;
                };
                if !reader.skip_bits(warmup) {
                    return FrameParse::NeedMore;
                }
                let Some(precision_minus1) = reader.read_bits(4) else {
                    return FrameParse::NeedMore;
                };
                if precision_minus1 == 15 {
                    return FrameParse::Invalid;
                }
                let precision = precision_minus1 + 1;
                if !reader.skip_bits(5) {
                    return FrameParse::NeedMore;
                }
                let Some(coeff_bits) = order.checked_mul(precision) else {
                    return FrameParse::Invalid;
                };
                if !reader.skip_bits(coeff_bits) {
                    return FrameParse::NeedMore;
                }
                if order == blocksize {
                    continue;
                }
                match skip_residual(&mut reader, order, header.blocksize) {
                    Step::Ok => {}
                    Step::NeedMore => return FrameParse::NeedMore,
                    Step::Invalid => return FrameParse::Invalid,
                }
            }
            _ => return FrameParse::Invalid,
        }
    }
    // Zero padding to the next byte boundary, then CRC-16 over the frame.
    let padding = (8 - (reader.bit_pos & 7)) & 7;
    if padding > 0 {
        match reader.read_bits(padding as u32) {
            Some(0) => {}
            Some(_) => return FrameParse::Invalid,
            None => return FrameParse::NeedMore,
        }
    }
    let body_len = reader.bit_pos / 8;
    if data.len() < body_len + 2 {
        return FrameParse::NeedMore;
    }
    let computed = flac_crc16(&data[..body_len]);
    let stored = u16::from_be_bytes([data[body_len], data[body_len + 1]]);
    if computed != stored {
        return FrameParse::Invalid;
    }
    FrameParse::Ok {
        header,
        len: body_len + 2,
    }
}
