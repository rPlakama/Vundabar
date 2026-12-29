//! Unit tests for the Read Space DTOs.

use super::*;

#[test]
fn reader_kind_mapping() {
    assert_eq!(
        ReaderKind::for_format(ReadFormat::Cbz),
        ReaderKind::FixedPage
    );
    assert_eq!(
        ReaderKind::for_format(ReadFormat::Pdf),
        ReaderKind::FixedPage
    );
    assert_eq!(
        ReaderKind::for_format(ReadFormat::Epub),
        ReaderKind::Reflowable
    );
    assert_eq!(
        ReaderKind::for_format(ReadFormat::Ao3),
        ReaderKind::Reflowable
    );
    assert_eq!(ReadFormat::parse("cbz"), Some(ReadFormat::Cbz));
    assert_eq!(ReadFormat::parse("mobi"), Some(ReadFormat::Mobi));
}

#[test]
fn page_manifest_round_trips() {
    let manifest = PageManifestDto {
        work_id: 9,
        reader_kind: ReaderKind::FixedPage,
        format: ReadFormat::Cbz,
        page_count: 1,
        pages: vec![ReadPageEntry {
            index: 0,
            url: "/api/v1/read/works/9/pages/0".into(),
            width: Some(800),
            height: Some(1200),
        }],
        chapters: vec![],
    };
    let text = serde_json::to_string(&manifest);
    assert!(text.is_ok());
    if let Ok(text) = text {
        let back: Result<PageManifestDto, _> = serde_json::from_str(&text);
        assert_eq!(back.ok(), Some(manifest));
    }
}

#[test]
fn read_progress_update_sync_fields_default_and_round_trip() {
    let legacy: Result<ReadProgressUpdate, _> =
        serde_json::from_str(r#"{"chapter_idx":1,"pct":0.5}"#);
    assert_eq!(
        legacy.ok(),
        Some(ReadProgressUpdate {
            chapter_idx: Some(1),
            block_idx: None,
            char_offset: None,
            pct: Some(0.5),
            page_idx: None,
            client_updated_at: None,
            force_reset: None,
        })
    );

    let full = ReadProgressUpdate {
        chapter_idx: Some(3),
        block_idx: Some(4),
        char_offset: Some(12),
        pct: Some(0.75),
        page_idx: Some(9),
        client_updated_at: Some(1_700_000_000_000),
        force_reset: Some(true),
    };
    let text = serde_json::to_string(&full);
    assert!(text.is_ok());
    if let Ok(text) = text {
        let back: Result<ReadProgressUpdate, _> = serde_json::from_str(&text);
        assert_eq!(back.ok(), Some(full));
    }
}
