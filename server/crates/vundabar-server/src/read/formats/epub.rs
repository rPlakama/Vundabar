//! EPUB (2 and 3) reflowable extraction: OCF ZIP → `META-INF/container.xml`
//! → OPF metadata/manifest/spine → nav/NCX chapter titles → sanitized chapter
//! HTML with resource URLs rewritten to
//! `/api/v1/read/works/{work_id}/resources/{href}` → extracted resources and
//! embedded cover image.
//!
//! Chapters are sanitized with `ammonia` through
//! [`super::sanitize::sanitize_html_fragment`]; relative `<img src>` values are
//! only rewritten when they resolve to a resource declared in the OPF manifest
//! (everything else — external URLs, `data:`, unknown files — is stripped).
//! All resources (images, CSS, fonts, ...) are collected verbatim for the
//! resource route, which normalizes MIME and sanitizes SVG on serve.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::Path;

use quick_xml::Reader;
use quick_xml::events::Event;
use vundabar_metadata::{base_mime, is_raster_image_mime, sniff_image_mime};

use super::reflowable::{
    ExtractError, ExtractedBook, ExtractedChapter, ExtractedCover, ExtractedResource,
    clean_overview, element_text_by_tag, parse_year, sanitize_chapter,
};
use super::sanitize::{ResourceRewrite, extract_html_body, html_to_text};
use super::urlpath::{basename, normalize_path, parent_dir, percent_decode};
use super::xml::{attr_ci, attrs_map, local_name, push_plain_event};

const XHTML_MEDIA_TYPES: &[&str] = &["application/xhtml+xml", "text/html"];

// ---------------------------------------------------------------------------
// ZIP access with normalized entry lookup
// ---------------------------------------------------------------------------

struct EpubZip {
    archive: zip::ZipArchive<File>,
    lookup: HashMap<String, String>,
}

fn normalize_zip_name(name: &str) -> String {
    let replaced = name.replace('\\', "/");
    normalize_path("", &replaced)
}

impl EpubZip {
    fn open(path: &Path) -> Result<Self, ExtractError> {
        let file = File::open(path).map_err(|err| ExtractError(format!("open EPUB: {err}")))?;
        let archive = zip::ZipArchive::new(file)
            .map_err(|err| ExtractError(format!("invalid EPUB archive: {err}")))?;
        let names: Vec<String> = archive
            .file_names()
            .filter_map(|name| name.ok().map(std::borrow::Cow::into_owned))
            .collect();
        let mut lookup = HashMap::new();
        for name in names {
            lookup.entry(normalize_zip_name(&name)).or_insert(name);
        }
        Ok(Self { archive, lookup })
    }

    fn read(&mut self, normalized_path: &str) -> Option<Vec<u8>> {
        const MAX_EPUB_ENTRY_BYTES: u64 = 32 * 1024 * 1024;
        let actual = self.lookup.get(normalized_path)?;
        let entry = self.archive.by_name(actual).ok()?;
        let mut bytes = Vec::new();
        entry
            .take(MAX_EPUB_ENTRY_BYTES.saturating_add(1))
            .read_to_end(&mut bytes)
            .ok()?;
        (u64::try_from(bytes.len()).unwrap_or(u64::MAX) <= MAX_EPUB_ENTRY_BYTES).then_some(bytes)
    }

    fn read_text(&mut self, normalized_path: &str) -> Option<String> {
        let bytes = self.read(normalized_path)?;
        Some(super::xml::decode_markup(&bytes))
    }

    fn find_by_suffix(&self, suffix: &str) -> Option<String> {
        let lower_suffix = suffix.to_ascii_lowercase();
        let mut candidates: Vec<&String> = self
            .lookup
            .keys()
            .filter(|key| key.to_ascii_lowercase().ends_with(&lower_suffix))
            .collect();
        candidates.sort();
        candidates.first().map(|key| (*key).clone())
    }
}

// ---------------------------------------------------------------------------
// OPF model + parser
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
struct ManifestItem {
    id: String,
    href: String,
    media_type: String,
    properties: String,
}

impl ManifestItem {
    fn is_document(&self) -> bool {
        let base = base_mime(&self.media_type);
        if XHTML_MEDIA_TYPES.contains(&base.as_str()) {
            return true;
        }
        let lower = self.href.to_ascii_lowercase();
        lower.ends_with(".xhtml") || lower.ends_with(".html") || lower.ends_with(".htm")
    }

    fn is_nav(&self) -> bool {
        self.properties
            .split_whitespace()
            .any(|prop| prop.eq_ignore_ascii_case("nav"))
    }

    fn is_cover_image(&self) -> bool {
        self.properties
            .split_whitespace()
            .any(|prop| prop.eq_ignore_ascii_case("cover-image"))
    }
}

#[derive(Debug, Clone, Default)]
struct Opf {
    title: Option<String>,
    authors: Vec<String>,
    publisher: Option<String>,
    language: Option<String>,
    date: Option<String>,
    description: Option<String>,
    subjects: Vec<String>,
    cover_meta: Option<String>,
    /// `<meta>` entries: Calibre series + EPUB3 collection metadata.
    metas: Vec<MetaEntry>,
    items: Vec<ManifestItem>,
    spine: Vec<String>,
}

/// One `<meta>` element in the OPF metadata block.
#[derive(Debug, Clone, Default)]
struct MetaEntry {
    id: Option<String>,
    name: Option<String>,
    property: Option<String>,
    refines: Option<String>,
    content: Option<String>,
    text: String,
}

impl MetaEntry {
    fn property_is(&self, expected: &str) -> bool {
        self.property
            .as_deref()
            .is_some_and(|value| value.trim().eq_ignore_ascii_case(expected))
    }

    fn name_is(&self, expected: &str) -> bool {
        self.name
            .as_deref()
            .is_some_and(|value| value.trim().eq_ignore_ascii_case(expected))
    }
}

fn push_unique(list: &mut Vec<String>, value: String) {
    let trimmed = value.trim();
    if !trimmed.is_empty() && !list.iter().any(|existing| existing == trimmed) {
        list.push(trimmed.to_owned());
    }
}

fn parse_opf(xml: &str) -> Result<Opf, ExtractError> {
    let mut opf = Opf::default();
    let mut reader = Reader::from_str(xml);
    let mut section = String::new();
    let mut current: Option<String> = None;
    let mut current_meta: Option<MetaEntry> = None;
    let mut text = String::new();

    loop {
        let event = reader
            .read_event()
            .map_err(|err| ExtractError(format!("invalid EPUB OPF: {err}")))?;
        match &event {
            Event::Start(element) | Event::Empty(element) => {
                let is_empty = matches!(event, Event::Empty(_));
                let name = local_name(element.name().as_ref()).to_ascii_lowercase();
                let attrs = attrs_map(element);
                match name.as_str() {
                    "metadata" | "manifest" | "spine" | "guide" => {
                        if !is_empty {
                            section = name;
                        }
                    }
                    "meta" => {
                        let content = attr_ci(&attrs, "content");
                        let is_cover = attr_ci(&attrs, "name")
                            .is_some_and(|value| value.eq_ignore_ascii_case("cover"));
                        if is_cover && let Some(content) = content.clone() {
                            opf.cover_meta = Some(content);
                        }
                        let entry = MetaEntry {
                            id: attr_ci(&attrs, "id"),
                            name: attr_ci(&attrs, "name"),
                            property: attr_ci(&attrs, "property"),
                            refines: attr_ci(&attrs, "refines"),
                            content,
                            text: String::new(),
                        };
                        if is_empty {
                            opf.metas.push(entry);
                        } else {
                            current_meta = Some(entry);
                            current = Some("meta".to_owned());
                            text.clear();
                        }
                    }
                    "item" if section == "manifest" => {
                        let id = attr_ci(&attrs, "id").unwrap_or_default();
                        let href = attr_ci(&attrs, "href").unwrap_or_default();
                        if !id.is_empty() && !href.is_empty() {
                            opf.items.push(ManifestItem {
                                id,
                                href,
                                media_type: attr_ci(&attrs, "media-type").unwrap_or_default(),
                                properties: attr_ci(&attrs, "properties").unwrap_or_default(),
                            });
                        }
                    }
                    "itemref" if section == "spine" => {
                        if let Some(idref) = attr_ci(&attrs, "idref") {
                            opf.spine.push(idref);
                        }
                    }
                    "title" | "creator" | "language" | "date" | "description" | "subject"
                    | "publisher"
                        if section == "metadata" && !is_empty =>
                    {
                        current = Some(name);
                        text.clear();
                    }
                    _ => {}
                }
            }
            Event::End(end) => {
                let name = local_name(end.name().as_ref()).to_ascii_lowercase();
                if name == "meta"
                    && let Some(mut entry) = current_meta.take()
                    && current.as_deref() == Some("meta")
                {
                    entry.text = text.trim().to_owned();
                    opf.metas.push(entry);
                    current = None;
                    text.clear();
                } else if current.as_deref() == Some(name.as_str()) {
                    let value = text.trim().to_owned();
                    match name.as_str() {
                        "title" => {
                            if opf.title.as_deref().is_none_or(str::is_empty) {
                                opf.title = Some(value);
                            }
                        }
                        "creator" => push_unique(&mut opf.authors, value),
                        "publisher" => {
                            if opf.publisher.is_none() {
                                opf.publisher = Some(value);
                            }
                        }
                        "language" => {
                            if opf.language.is_none() {
                                opf.language = Some(value);
                            }
                        }
                        "date" => {
                            if opf.date.is_none() {
                                opf.date = Some(value);
                            }
                        }
                        "description" => {
                            if opf.description.is_none() {
                                opf.description = Some(value);
                            }
                        }
                        "subject" => push_unique(&mut opf.subjects, value),
                        _ => {}
                    }
                    current = None;
                    text.clear();
                }
                if matches!(name.as_str(), "metadata" | "manifest" | "spine" | "guide") {
                    section.clear();
                }
            }
            Event::Eof => break,
            _ => {
                if current.is_some() {
                    push_plain_event(&event, &mut text);
                }
            }
        }
    }
    Ok(opf)
}

fn find_opf_path(zip: &mut EpubZip) -> Option<String> {
    if let Some(container) = zip.read_text("META-INF/container.xml") {
        let mut reader = Reader::from_str(&container);
        loop {
            match reader.read_event() {
                Ok(Event::Start(element)) | Ok(Event::Empty(element)) => {
                    if local_name(element.name().as_ref()).eq_ignore_ascii_case("rootfile") {
                        let attrs = attrs_map(&element);
                        if let Some(path) = attr_ci(&attrs, "full-path") {
                            let normalized = normalize_zip_name(&path);
                            if !normalized.is_empty() {
                                return Some(normalized);
                            }
                        }
                    }
                }
                Ok(Event::Eof) | Err(_) => break,
                _ => {}
            }
        }
    }
    zip.find_by_suffix(".opf")
}

// ---------------------------------------------------------------------------
// Navigation (nav.xhtml + NCX fallback)
// ---------------------------------------------------------------------------

fn collapse_ws(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn parse_nav_titles(xml: &str, nav_dir: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let mut reader = Reader::from_str(xml);
    let mut in_anchor = false;
    let mut href = String::new();
    let mut text = String::new();
    while let Ok(event) = reader.read_event() {
        match &event {
            Event::Start(element) => {
                let name = local_name(element.name().as_ref()).to_owned();
                if name.eq_ignore_ascii_case("a") {
                    let attrs = attrs_map(element);
                    if let Some(target) = attr_ci(&attrs, "href") {
                        let trimmed = target.trim();
                        if !trimmed.is_empty() && !trimmed.starts_with('#') {
                            in_anchor = true;
                            href = trimmed.to_owned();
                            text.clear();
                        }
                    }
                } else if in_anchor {
                    push_plain_event(&event, &mut text);
                }
            }
            Event::End(end) => {
                if local_name(end.name().as_ref()).eq_ignore_ascii_case("a") && in_anchor {
                    let title = collapse_ws(&text);
                    let target = normalize_path(nav_dir, &href);
                    if !target.is_empty() && !title.is_empty() {
                        map.entry(target).or_insert(title);
                    }
                    in_anchor = false;
                }
            }
            Event::Eof => break,
            _ => {
                if in_anchor {
                    push_plain_event(&event, &mut text);
                }
            }
        }
    }
    map
}

fn parse_ncx_titles(xml: &str, ncx_dir: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let mut reader = Reader::from_str(xml);
    let mut in_text = false;
    let mut text = String::new();
    let mut pending_title: Option<String> = None;
    while let Ok(event) = reader.read_event() {
        match &event {
            Event::Start(element) => {
                let name = local_name(element.name().as_ref()).to_ascii_lowercase();
                if name == "text" {
                    in_text = true;
                    text.clear();
                } else if name == "content" {
                    let attrs = attrs_map(element);
                    if let (Some(title), Some(src)) = (pending_title.take(), attr_ci(&attrs, "src"))
                    {
                        let target = normalize_path(ncx_dir, &src);
                        if !target.is_empty() {
                            map.entry(target).or_insert(title);
                        }
                    }
                }
            }
            Event::End(end) => {
                let name = local_name(end.name().as_ref()).to_ascii_lowercase();
                if name == "text" && in_text {
                    let value = collapse_ws(&text);
                    if !value.is_empty() {
                        pending_title = Some(value);
                    }
                    in_text = false;
                }
            }
            Event::Eof => break,
            _ => {
                if in_text {
                    push_plain_event(&event, &mut text);
                }
            }
        }
    }
    map
}

// ---------------------------------------------------------------------------
// Extraction
// ---------------------------------------------------------------------------

/// Extract an EPUB into metadata, sanitized chapters, resources and cover.
pub fn extract(path: &Path, work_id: i64) -> Result<ExtractedBook, ExtractError> {
    let mut zip = EpubZip::open(path)?;
    let opf_path = find_opf_path(&mut zip)
        .ok_or_else(|| ExtractError("EPUB is missing its OPF package document".to_owned()))?;
    let opf_xml = zip
        .read_text(&opf_path)
        .ok_or_else(|| ExtractError("EPUB OPF package document is unreadable".to_owned()))?;
    let opf_dir = parent_dir(&opf_path).to_owned();
    let opf = parse_opf(&opf_xml)?;

    // Manifest lookups.
    let by_id: HashMap<String, usize> = opf
        .items
        .iter()
        .enumerate()
        .map(|(index, item)| (item.id.clone(), index))
        .collect();

    // Collect resources (everything that is not an XHTML/HTML document or the
    // package/NCX container) in manifest order.
    let mut resources: Vec<ExtractedResource> = Vec::new();
    let mut resource_hrefs: HashSet<String> = HashSet::new();
    let mut resource_index: HashMap<String, usize> = HashMap::new();
    for item in &opf.items {
        let media = base_mime(&item.media_type);
        if item.is_document()
            || media == "application/oebps-package+xml"
            || media == "application/x-dtbncx+xml"
            || item.href.to_ascii_lowercase().ends_with(".ncx")
        {
            continue;
        }
        let archive_path = normalize_path(&opf_dir, &item.href);
        let href = normalize_path("", &item.href);
        if href.is_empty() || resource_hrefs.contains(&href) {
            continue;
        }
        let Some(bytes) = zip.read(&archive_path) else {
            continue;
        };
        let mime = super::urlpath::normalized_mime_or_guess(&item.media_type, &item.href)
            .unwrap_or_else(|| "application/octet-stream".to_owned());
        resource_hrefs.insert(href.clone());
        resource_index.insert(href.clone(), resources.len());
        resources.push(ExtractedResource { href, mime, bytes });
    }

    // Chapter title map from nav.xhtml, falling back to NCX.
    let mut titles: HashMap<String, String> = HashMap::new();
    if let Some(nav_item) = opf.items.iter().find(|item| item.is_nav()) {
        let nav_rel = normalize_path("", &nav_item.href);
        let nav_archive = normalize_path(&opf_dir, &nav_item.href);
        if let Some(nav_xml) = zip.read_text(&nav_archive) {
            titles = parse_nav_titles(&nav_xml, parent_dir(&nav_rel));
        }
    }
    if titles.is_empty()
        && let Some(ncx_item) = opf.items.iter().find(|item| {
            base_mime(&item.media_type) == "application/x-dtbncx+xml"
                || item.href.to_ascii_lowercase().ends_with(".ncx")
        })
    {
        let ncx_rel = normalize_path("", &ncx_item.href);
        let ncx_archive = normalize_path(&opf_dir, &ncx_item.href);
        if let Some(ncx_xml) = zip.read_text(&ncx_archive) {
            titles = parse_ncx_titles(&ncx_xml, parent_dir(&ncx_rel));
        }
    }

    // Spine order → chapter documents.
    let mut ordered: Vec<&ManifestItem> = Vec::new();
    for idref in &opf.spine {
        if let Some(index) = by_id.get(idref) {
            let item = &opf.items[*index];
            if item.is_document() {
                ordered.push(item);
            }
        }
    }
    if ordered.is_empty() {
        let mut fallback: Vec<&ManifestItem> = opf
            .items
            .iter()
            .filter(|item| item.is_document() && !item.is_nav())
            .collect();
        fallback.sort_by(|a, b| {
            crate::read::series_order::natural_cmp(&a.href, &b.href).then_with(|| a.id.cmp(&b.id))
        });
        ordered = fallback;
    }

    let mut chapters: Vec<ExtractedChapter> = Vec::new();
    for (index, item) in ordered.iter().enumerate() {
        let chapter_rel = normalize_path("", &item.href);
        let archive_path = normalize_path(&opf_dir, &item.href);
        let Some(bytes) = zip.read(&archive_path) else {
            continue;
        };
        let markup = super::xml::decode_markup(&bytes);
        let body = extract_html_body(&markup);
        let rewrite = ResourceRewrite {
            work_id,
            chapter_dir: parent_dir(&chapter_rel).to_owned(),
            resources: resource_hrefs.clone(),
        };
        let html = sanitize_chapter(body, Some(rewrite));
        let title = titles
            .get(&chapter_rel)
            .cloned()
            .or_else(|| element_text_by_tag(&markup, "title"))
            .or_else(|| element_text_by_tag(&markup, "h1"))
            .or_else(|| element_text_by_tag(&markup, "h2"))
            .filter(|title| !title.is_empty())
            .unwrap_or_else(|| format!("Chapter {}", index + 1));
        chapters.push(ExtractedChapter {
            title,
            word_count: super::sanitize::count_words(&html),
            html,
        });
    }
    if chapters.is_empty() {
        return Err(ExtractError(
            "EPUB has no readable spine chapters".to_owned(),
        ));
    }

    // Embedded cover: manifest `cover-image` property or `<meta name="cover">`.
    let cover_item = opf
        .items
        .iter()
        .find(|item| item.is_cover_image())
        .or_else(|| {
            opf.cover_meta.as_deref().and_then(|meta| {
                let meta_clean = meta.trim();
                opf.items.iter().find(|item| {
                    item.id == meta_clean
                        || item.href == meta_clean
                        || normalize_path("", &item.href) == normalize_path("", meta_clean)
                        || basename(&percent_decode(&item.href)) == meta_clean
                })
            })
        });
    let mut cover = cover_item.and_then(|item| {
        let archive_path = normalize_path(&opf_dir, &item.href);
        let bytes = zip.read(&archive_path)?;
        let sniffed = sniff_image_mime(&bytes);
        let declared = base_mime(&item.media_type);
        let mime = match sniffed {
            Some(mime) if is_raster_image_mime(mime) => mime,
            _ if is_raster_image_mime(&declared) => {
                // Declared raster but magic unknown: keep only when the
                // declared type matches what the bytes plausibly are; never
                // trust a declared raster type for SVG content.
                return None;
            }
            _ => return None,
        };
        Some(ExtractedCover {
            bytes,
            mime: mime.to_owned(),
            source: normalize_path("", &item.href),
        })
    });
    // First-image fallback when no cover is declared (a declared cover always
    // wins). Only raster magic is accepted; SVG/HTML is never a cover.
    if cover.is_none() {
        for item in &opf.items {
            let declared = base_mime(&item.media_type);
            if !is_raster_image_mime(&declared) {
                continue;
            }
            let archive_path = normalize_path(&opf_dir, &item.href);
            let Some(bytes) = zip.read(&archive_path) else {
                continue;
            };
            let Some(sniffed) = sniff_image_mime(&bytes) else {
                continue;
            };
            if !is_raster_image_mime(sniffed) {
                continue;
            }
            cover = Some(ExtractedCover {
                bytes,
                mime: sniffed.to_owned(),
                source: normalize_path("", &item.href),
            });
            break;
        }
    }

    let (series, series_index) = declared_series_from_metas(&opf);
    let title = opf.title.filter(|value| !value.trim().is_empty());
    let language = opf.language.filter(|value| !value.trim().is_empty());
    let year = opf.date.as_deref().and_then(parse_year);
    let overview = opf.description.as_deref().and_then(clean_overview);
    let publisher = opf.publisher.filter(|value| !value.trim().is_empty());
    Ok(ExtractedBook {
        title,
        authors: opf.authors,
        language,
        year,
        overview,
        tags: opf.subjects,
        publisher,
        series,
        series_index,
        cover,
        chapters,
        resources,
    })
}

/// Resolve the declared series from OPF `<meta>` entries:
///
/// * EPUB2/Calibre: `<meta name="calibre:series" content="…">` plus
///   `calibre:series_index`.
/// * EPUB3: `<meta property="belongs-to-collection">Name</meta>` (preferring a
///   collection whose `collection-type` refines to `series`) plus
///   `<meta refines="#id" property="group-position">N</meta>`.
fn declared_series_from_metas(opf: &Opf) -> (Option<String>, Option<f64>) {
    let parse_index = |raw: &str| {
        raw.trim()
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && *v >= 0.0)
    };
    let mut series: Option<String> = None;
    let mut index: Option<f64> = None;
    if let Some(entry) = opf
        .metas
        .iter()
        .find(|entry| entry.name_is("calibre:series"))
        .and_then(|entry| entry.content.as_deref())
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        series = Some(entry.to_owned());
    }
    if let Some(entry) = opf
        .metas
        .iter()
        .find(|entry| entry.name_is("calibre:series_index"))
        .and_then(|entry| entry.content.as_deref())
    {
        index = parse_index(entry);
    }
    if series.is_none() {
        let collections: Vec<&MetaEntry> = opf
            .metas
            .iter()
            .filter(|entry| entry.property_is("belongs-to-collection"))
            .filter(|entry| !entry.text.trim().is_empty())
            .collect();
        let is_series_collection = |entry: &MetaEntry| -> bool {
            let Some(id) = entry.id.as_deref() else {
                return false;
            };
            let reference = format!("#{id}");
            opf.metas.iter().any(|meta| {
                meta.property_is("collection-type")
                    && meta.refines.as_deref() == Some(reference.as_str())
                    && meta.text.trim().eq_ignore_ascii_case("series")
            })
        };
        let chosen = collections
            .iter()
            .find(|entry| is_series_collection(entry))
            .or_else(|| collections.first())
            .copied();
        if let Some(entry) = chosen {
            series = Some(entry.text.trim().to_owned());
            let reference = entry.id.as_deref().map(|id| format!("#{id}"));
            let position = opf
                .metas
                .iter()
                .find(|meta| meta.property_is("group-position"))
                .filter(|meta| match (&reference, meta.refines.as_deref()) {
                    (Some(expected), Some(actual)) => actual == expected,
                    (Some(_), None) => false,
                    (None, _) => true,
                });
            if let Some(position) = position {
                index = parse_index(&position.text);
            }
        }
    }
    (series, index)
}

/// Cheap series probe used by the scanner's folder-majority vote before a
/// full extraction: reads only `META-INF/container.xml` + the OPF metadata.
#[must_use]
pub fn probe_series(path: &Path) -> Option<(String, Option<f64>)> {
    let mut zip = EpubZip::open(path).ok()?;
    let opf_path = find_opf_path(&mut zip)?;
    let xml = zip.read_text(&opf_path)?;
    let opf = parse_opf(&xml).ok()?;
    let (series, index) = declared_series_from_metas(&opf);
    let series = series.filter(|value| !value.trim().is_empty())?;
    Some((series, index))
}

/// Extract a chapter's plain text for tests/debugging: not used by the
/// pipeline (chapters are stored as sanitized HTML).
#[must_use]
pub fn chapter_text(html: &str) -> String {
    html_to_text(html)
}
