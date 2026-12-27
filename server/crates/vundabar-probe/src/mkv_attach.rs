//! Streaming Matroska `Attachments` (`0x1941A469`) metadata reader.
//!
//! Anime MKVs frequently embed 3–20+ MiB of TTF/OTF subtitle fonts inside
//! `Attachments`. Reading the entire element into memory trips `MAX_SEEK_READ`
//! and wastes RAM on font payloads we only need at playback time. This module
//! steps through EBML element headers via `pread`, reading only `FileName`
//! (`0x466E`) and `FileMimeType` (`0x4660`) and skipping `FileData` (`0x465C`)
//! completely in O(1) memory.

use std::fs::File;
use std::os::unix::fs::FileExt;

use crate::ffprobe::ProbeStream;
use crate::mkv::{ID_ATTACHMENTS, build_attachment_stream, read_element_header, read_utf8};

const ID_ATTACHED_FILE: u32 = 0x61A7;
const ID_FILE_NAME: u32 = 0x466E;
const ID_FILE_MIME_TYPE: u32 = 0x4660;
const MAX_ATTACHMENTS: usize = 512;
const MAX_ATTACH_FIELDS: usize = 64;
const MAX_META_STRING_BYTES: usize = 4096;

/// Stream `Attachments` metadata from `file` starting at `offset`, skipping
/// `FileData` payloads so multi-megabyte font blocks parse with O(1) memory.
pub(crate) fn parse_attachments_from_file(
    file: &File,
    offset: u64,
    out: &mut Vec<ProbeStream>,
) -> bool {
    let Some((id, size, hdr_len)) = read_header_at(file, offset) else {
        return false;
    };
    if id != ID_ATTACHMENTS || size == 0 || size == u64::MAX {
        return false;
    }
    let Some(mut pos) = offset.checked_add(hdr_len as u64) else {
        return false;
    };
    let Some(end) = pos.checked_add(size) else {
        return false;
    };

    let mut added = 0usize;
    while pos < end && added < MAX_ATTACHMENTS {
        let Some((cid, csize, chdr_len)) = read_header_at(file, pos) else {
            break;
        };
        if csize == u64::MAX {
            break;
        }
        let Some(cstart) = pos.checked_add(chdr_len as u64) else {
            break;
        };
        let Some(cend) = cstart.checked_add(csize) else {
            break;
        };
        if cend > end || cend <= pos {
            break;
        }
        if cid == ID_ATTACHED_FILE
            && let Some(stream) = parse_attached_file_from_file(file, cstart, cend)
        {
            out.push(stream);
            added += 1;
        }
        pos = cend;
    }
    added > 0
}

fn parse_attached_file_from_file(file: &File, start: u64, end: u64) -> Option<ProbeStream> {
    let mut file_name: Option<String> = None;
    let mut mime_type: Option<String> = None;
    let mut pos = start;
    let mut steps = 0usize;
    let mut tmp = [0u8; MAX_META_STRING_BYTES];

    while pos < end && steps < MAX_ATTACH_FIELDS {
        steps += 1;
        let Some((fid, fsize, fhdr_len)) = read_header_at(file, pos) else {
            break;
        };
        if fsize == u64::MAX {
            break;
        }
        let Some(fstart) = pos.checked_add(fhdr_len as u64) else {
            break;
        };
        let Some(fend) = fstart.checked_add(fsize) else {
            break;
        };
        if fend > end || fend <= pos {
            break;
        }
        if matches!(fid, ID_FILE_NAME | ID_FILE_MIME_TYPE)
            && let Ok(len) = usize::try_from(fsize)
            && len > 0
            && len <= MAX_META_STRING_BYTES
            && read_exact_at(file, &mut tmp[..len], fstart)
        {
            let value = read_utf8(&tmp[..len]);
            if fid == ID_FILE_NAME {
                file_name = value;
            } else {
                mime_type = value;
            }
        }
        pos = fend;
    }

    build_attachment_stream(file_name, mime_type)
}

fn read_header_at(file: &File, offset: u64) -> Option<(u32, u64, usize)> {
    let mut hdr = [0u8; 16];
    let n = file.read_at(&mut hdr, offset).ok()?;
    if n == 0 {
        return None;
    }
    read_element_header(&hdr[..n], 0)
}

fn read_exact_at(file: &File, mut buf: &mut [u8], mut offset: u64) -> bool {
    while !buf.is_empty() {
        match file.read_at(buf, offset) {
            Ok(0) | Err(_) => return false,
            Ok(n) => {
                buf = &mut buf[n..];
                let Some(next) = offset.checked_add(n as u64) else {
                    return false;
                };
                offset = next;
            }
        }
    }
    true
}

#[allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]
#[cfg(test)]
mod tests {
    use std::io::Write;

    use crate::ffprobe::StreamKind;
    use crate::mkv::probe_mkv_from_head;

    fn elem(id: &[u8], body: &[u8]) -> Vec<u8> {
        let mut out = Vec::from(id);
        let len = body.len() as u64;
        if len < 0x7F {
            out.push((len as u8) | 0x80);
        } else if len < 0x3FFF {
            let v = (len as u16) | 0x4000;
            out.extend_from_slice(&v.to_be_bytes());
        } else {
            let v = (len as u32) | 0x1000_0000;
            out.extend_from_slice(&v.to_be_bytes());
        }
        out.extend_from_slice(body);
        out
    }

    fn attached_font(name: &str, mime: &str, blob_len: usize) -> Vec<u8> {
        let mut body = Vec::new();
        body.extend(elem(&[0x46, 0x6E], name.as_bytes()));
        body.extend(elem(&[0x46, 0x60], mime.as_bytes()));
        body.extend(elem(&[0x46, 0x5C], &vec![0x55u8; blob_len]));
        elem(&[0x61, 0xA7], &body)
    }

    fn build_large_attachments_mkv(include_seek_head: bool) -> Vec<u8> {
        let ebml = elem(&[0x1A, 0x45, 0xDF, 0xA3], &elem(&[0x42, 0x82], b"matroska"));

        let mut info_body = Vec::new();
        info_body.extend(elem(&[0x2A, 0xD7, 0xB1], &1_000_000u32.to_be_bytes()));
        info_body.extend(elem(&[0x44, 0x89], &1_440_100.0f64.to_be_bytes()));
        let info = elem(&[0x15, 0x49, 0xA9, 0x66], &info_body);

        let mut track_v = Vec::new();
        track_v.extend(elem(&[0x83], &[1]));
        track_v.extend(elem(&[0x86], b"V_MPEG4/ISO/AVC"));
        let mut track_s = Vec::new();
        track_s.extend(elem(&[0x83], &[17]));
        track_s.extend(elem(&[0x86], b"S_TEXT/ASS"));
        track_s.extend(elem(&[0x22, 0xB5, 0x9C], b"eng"));
        let mut tracks_body = Vec::new();
        tracks_body.extend(elem(&[0xAE], &track_v));
        tracks_body.extend(elem(&[0xAE], &track_s));
        let tracks = elem(&[0x16, 0x54, 0xAE, 0x6B], &tracks_body);

        // > 2.5 MiB Attachments element (exceeds MAX_SEEK_READ = 2 MiB and 256 KiB head).
        let mut att_body = Vec::new();
        att_body.extend(attached_font(
            "TrebuchetMS.ttf",
            "application/x-truetype-font",
            1_400_000,
        ));
        att_body.extend(attached_font("TimesNewRoman.ttf", "font/ttf", 1_300_000));
        let attachments = elem(&[0x19, 0x41, 0xA4, 0x69], &att_body);

        let mut seg_body = Vec::new();
        if include_seek_head {
            let mut seek_body = Vec::new();
            seek_body.extend(elem(&[0x53, 0xAB], &0x1941_A469u32.to_be_bytes()));
            // Placeholder to compute exact SeekHead size before writing real offset.
            let dummy = elem(
                &[0x4D, 0xBB],
                &[seek_body.clone(), elem(&[0x53, 0xAC], &0u32.to_be_bytes())].concat(),
            );
            let seek_head_len = elem(&[0x11, 0x4D, 0x9B, 0x74], &dummy).len();
            let att_rel_offset = (seek_head_len + info.len() + tracks.len()) as u32;
            seek_body.extend(elem(&[0x53, 0xAC], &att_rel_offset.to_be_bytes()));
            let seek_head = elem(&[0x11, 0x4D, 0x9B, 0x74], &elem(&[0x4D, 0xBB], &seek_body));
            seg_body.extend(seek_head);
        }
        seg_body.extend(info);
        seg_body.extend(tracks);
        seg_body.extend(attachments);

        let mut bytes = Vec::new();
        bytes.extend(ebml);
        bytes.extend(elem(&[0x18, 0x53, 0x80, 0x67], &seg_body));
        bytes
    }

    #[test]
    fn streams_multi_megabyte_mkv_attachments_with_and_without_seek_head() {
        for include_seek_head in [true, false] {
            let bytes = build_large_attachments_mkv(include_seek_head);
            assert!(bytes.len() > 2 * 1024 * 1024);
            let tmp = std::env::temp_dir().join(format!(
                "vundabar_probe_large_att_{}_{}.mkv",
                std::process::id(),
                include_seek_head
            ));
            let mut f = std::fs::File::create(&tmp).unwrap();
            f.write_all(&bytes).unwrap();
            drop(f);

            let head = &bytes[..256 * 1024];
            let probed = probe_mkv_from_head(&tmp, head, bytes.len() as i64)
                .expect("should probe mkv with >2MiB attachments");
            let _ = std::fs::remove_file(&tmp);

            let attachments: Vec<_> = probed
                .streams
                .iter()
                .filter(|s| s.kind == StreamKind::Attachment)
                .collect();
            assert_eq!(
                attachments.len(),
                2,
                "include_seek_head={include_seek_head}"
            );
            assert_eq!(attachments[0].file_name.as_deref(), Some("TrebuchetMS.ttf"));
            assert_eq!(
                attachments[0].mime_type.as_deref(),
                Some("application/x-truetype-font")
            );
            assert_eq!(
                attachments[1].file_name.as_deref(),
                Some("TimesNewRoman.ttf")
            );
            assert_eq!(attachments[1].mime_type.as_deref(), Some("font/ttf"));
        }
    }
}
