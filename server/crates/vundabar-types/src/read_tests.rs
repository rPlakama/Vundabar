//! Unit tests for the Read Space DTOs.

use super::*;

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
