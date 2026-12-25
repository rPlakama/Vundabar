# Vundabar — Read metadata review: Luthesca capability gap analysis & implementation

**Status:** analysis + implementation deliverable for the Read metadata (ingestion + identify/matching + review/locks/auto-match) workstream.
**Reference (read-only, clean-room):** `Luthesca/` — `README.md` (features), `docs/moontier/expected-metadata.md` (§0, §4–§8), `crates/luthesca-metadata/src/{matcher,provider,providers/*}.rs`, `crates/luthesca-server/src/server/metadata/{mod,review,apply,worker,runtime}.rs`, `formats/archives/comic_info.rs`, `scanner/fallbacks.rs`. **Only behaviour, field names and edge cases were learned; no Luthesca source/SQL/CSS/JS was copied.** All Rust here was written for Vundabar.
**Code baseline:** Vundabar `HEAD` `d74be96` + this working tree (Vundabar files listed in §9).
**Test library (read-only):** `/home/rplakama/Projects/litelature-dir` (5 libraries, 1167 works) — scanned only by `literature-audit`; this document references its ground-truth findings from `docs/literature-metadata-report.md` + team messages, not a scan performed here.
**Verification:** see §8 (commands + results); `tests/read_metadata_ingest.rs` (4 tests), `tests/read_metadata_ingest_epub.rs` (3 tests) and `tests/read_metadata_matching.rs` (4 tests) are the executable specification (helpers in `tests/read_metadata_support/mod.rs`).

---

## 0. TL;DR

* **Ingestion parity is implemented** for everything the moontier/literature collection needs:
  - `ComicInfo.xml` full-field parsing for **CBZ, CBR and CB7** (Title, Series, Volume, Number, Writer/Penciller, Summary, Genre/Tags, Language/**LanguageISO**, Year/CoverDate, Publisher, Manga, Count, Web, Notes, Translator, Inker, CoverArtist, GTIN, Format/AgeRating), bounded to 16 MiB; RAR reads via bounded `unrar p`, 7z via `sevenz-rust2`.
  - PDF `/Info` `/Title` + `/Author` parsed from the **same single `mutool info` call** as the page count.
  - EPUB OPF: `calibre:series`/`calibre:series_index`, EPUB3 `belongs-to-collection`/`group-position`/`collection-type`, `dc:publisher`, first-manifest-image cover fallback, `Unknown` author filtering.
  - FB2 `<sequence name number>`; existing FB2/DOCX/MOBI/TXT/HTML/RTF metadata paths untouched.
  - Folder-derived series with container-layer skipping (`mangas/mangas/<Series>`, `novels/<Series>/EPUB`), cleaned folder names, **60% folder declared-majority** (canonical metadata spelling, divergent works stay grouped, e.g. `Aportecaria` → *The Apothecary Diaries*), books/articles never build folder series.
  - Filename order: **leading `cNNN[.N]` / `chNNN[.N]` chapter markers** (`c003.1: Volume 1 Extras` → 3.1, `c017: Chapter 17 - Volume 6 {f}` → 17; beats any Volume/Chapter keyword later in the name — Bugle Call 88-work series zero inversions), then `Vol.`/`Volume`/`vNN`, `Chapter`/`Capítulo`/`Ch.`/`Cap.`, bare trailing numbers, `_N` fractions (`051_1` → 51.1), pure numeric stems (`1.epub`..`222.epub`), `[Caps. A-B]` evidence range; metadata order always wins.
  - Fallback title cleaning (`[Group] Title (2020) [Caps. …]` → `Title`), no invented authors/tags/years/languages/overviews; placeholder authors (`Unknown`/`N/A`/`Anonymous`…) and doujinshi fandom `<Series>` are not treated as library series.
  - Covers: embedded (EPUB/FB2), first manifest image (image-only EPUB, e.g. GED), sibling `cover.*`/`folder.*`, archive first page (CBZ **and CBR**, when `unrar` is available), PDF/DjVu page 0. `cover_source` recorded.
  - `sort_title` = natural title for standalone works; `<series natural key>|!<numeric order>` for series works (with `~<natural title>` for unordered ones) so `Vol. 2` < `Vol. 10`, `Capítulo 2` < `Capítulo 10`, GED `1` < `100`.
  - `metadata_json` now records resolved values **and provenance** (`source`, `sources{title,author,series,order,tags,language,year,overview,cover}`, `comicinfo_fields`, `declared_series*`, `series_source`, `series_order*`, `opf_*`, `pdf_*`, `publisher`, `manga`, `web`, `notes`, `language`+`language_normalized`, `tags_source`, `cover_source`, …) while preserving admin-applied external metadata, external covers and `do_not_match` locks across rescans.
* **Providers/identify parity is implemented for the core flow:** 6 providers (AniList, MangaDex, MangaUpdates, RanobeDB, OpenLibrary, Hardcover), by-id direct lookups (`provider:id`, provider URLs), ISBN lookups (OpenLibrary/RanobeDB/Hardcover), bracket tags, title-only provider queries with author/year hints kept for scoring, series-aware default query, `supported_kinds` filter, kind/format alignment, failed/missing-key diagnostics (`failed_providers`, `provider_status`), and `authors` end-to-end through apply → approve.
* **Review/locks/auto-match subset implemented:** `review` list/detail/dismiss, `do_not_match` locks, and an admin-triggered background auto-match sweep with same-title cross-provider consensus, conservative auto-apply (cover/missing overview/year/author only — **never overwrites the title**), and provenance. The full Luthesca auto-match worker (scheduled per-library matching, per-provider rate-limit governor, persistent queue, UI) is **not** implemented — see §6.
* **Not implemented / known gaps:** loose image-directory libraries (`GED capitulo-NN/*.webp`, `The Bugle Call` jpg dirs), `init.html` edge-title heuristic, external cover fallback from `<Series>/ReZero - vNN …-poster.jpg`, Hardcover token in settings UI (env-only), full Luthesca live-search/review UI, per-provider rate limits, field-level locks, automatic scan-triggered matching.

---

## 1. Architecture / file map

| Area | Files |
| :--- | :--- |
| Ingestion (formats) | `server/crates/vundabar-server/src/read/formats/comic_info.rs` (parse + field map), `archive.rs` (`read_comic_info_bytes`, bounded RAR/7z/ZIP entry read), `pdf_info.rs` (`mutool info` parser), `pdf_djvu.rs` (`pdf_probe`), `epub.rs` (OPF series/publisher/first-image cover/`probe_series`), `fb2.rs` (`<sequence>`), `scan_extract.rs` (unified extraction result), `fallback.rs` (title/folder/filename rules), `work_meta.rs` + `work_meta_tests.rs` (resolution + `metadata_json`), `series_resolve.rs` (declared-series probing + folder-majority), `metadata_store.rs` (persist + external preservation), `discover.rs` (series folder), `media.rs` (`purge_work_content_keep_cover`) |
| Scanner | `read/scanner.rs` (orchestration), `read/series_order.rs` (`work_sort_key`, `order_sort_component`; existing natural ordering untouched) |
| Metadata crate | `vundabar-metadata/src/matcher.rs` (public API + magic/ISBN/URL), `matcher_score.rs` (private scoring module re-exported), `matcher_tests.rs`, `read_providers/mod.rs` (config/request/outcome/search orchestration), `read_providers/http.rs` (real endpoints + base normalisation), `read_providers/parsers.rs` + `parsers_tests.rs` |
| API | `read/metadata_api.rs` (identify, apply, queue approve/reject, query planning, provider selection), `read/metadata_review.rs` (review/dismiss/locks/match), `read/identify_store.rs` (`candidate_json` authors, external cover provenance, approve) |
| DTOs | `vundabar-types/src/read_identify.rs` (`MetadataProviderId`, `IdentifyCandidate`, `IdentifySearchResponse`, `IdentifyProviderStatus`, `ApplyIdentifyRequest/Response`, `MetadataMatch*`, `MetadataLocks*`; re-exported from `read.rs` + crate root), `read_works` schema unchanged |
| Tests | `server/crates/vundabar-server/tests/read_metadata_ingest.rs` (4), `read_metadata_ingest_epub.rs` (3), `read_metadata_matching.rs` (4), helpers `tests/read_metadata_support/mod.rs`; unit tests in `comic_info`, `fallback`, `pdf_info`, `work_meta`, `series_order`, `matcher`, `read_providers` |
| Small shared edits | `read/mod.rs` +1 line (`pub mod metadata_review;`); `tests/read_formats.rs` 1-line CB7 fixture title (`<Title>Seven Archive</Title>` so the archive-filtering test keeps its work title under now-parsed ComicInfo) |

No migration was added: `read_works.metadata_json` / `external_id` / `read_series` / tags / authors tables already carried everything; new fields live in `metadata_json`. DTO additions are optional (`#[serde(default)]` / `skip_serializing_if`) so old clients and web UI keep working.

---

## 2. Ingestion capability matrix (Luthesca vs Vundabar)

Legend: ✅ implemented & tested here; ◐ implemented with caveat; ❌ not implemented (documented).

| Capability | Luthesca behaviour (ref) | Vundabar before | Vundabar now | Handling / evidence |
| :--- | :--- | :--- | :--- | :--- |
| CBZ `ComicInfo.xml` read | ZIP root/shallow entry (`comic_info.rs`, `probes.rs`) | ❌ not read at all | ✅ | `comic_info::read_comic_info` + `archive::read_comic_info_bytes`; root preferred, else shallowest, lexicographic tie-break; 16 MiB cap (`MAX_COMIC_INFO_BYTES`); malformed XML → `None` (scan never fails). Unit tests `comic_info::tests::*`; integration `comic_info_fields_folder_majority_and_filename_order` |
| CBR `ComicInfo.xml` read | ❌ not read in Luthesca (latent GAP G9; 0/85 in collection) | ❌ | ✅ | `unrar lb -p-` lists entries, bounded `unrar p -inul -p- -- <entry>` streams through 16 MiB cap (`read_rar_entry_limited`, kills child on overflow); integration `cbr_comicinfo_and_first_page_cover_are_ingested` (skips when `unrar` absent) |
| CB7 `ComicInfo.xml` read | ❌ (7z probe never reads it) | ❌ | ✅ | `sevenz-rust2` entry listing/read with size cap |
| Fields parsed | Title, Series, Number, Volume, Writer\|Penciller, Summary (Luthesca only; §4.1) | none | ✅ all requested + more | Title, Series, Volume, Number, Writer, Penciller, Summary (HTML stripped, 4000 cap), Genre, Tags (comma/semicolon split, dedupe case-insensitive, ≤64 tags, ≤128 chars), Language (raw), **LanguageISO** fallback (trim+lowercase), Year (else CoverDate year), Publisher, Manga, Count, Web, Notes, Translator, Inker, CoverArtist, GTIN, Format, AgeRating. `comicinfo_fields` lists extracted element names in document order |
| `Genre`/`Tags` → `read_tags` / `read_work_tags` | Genre dropped (GAP G3) | ❌ | ✅ | Split on `,` `;` newline; deduped case-insensitively; capped; also `metadata_json.tags_source="comicinfo"` |
| `Language` → `read_works.language` | dropped (GAP G4) | ❌ | ✅ | `<Language>` else `<LanguageISO>`; raw value in `language` (e.g. `es`, `pt-BR`, `en`), lowercase in `language_normalized`; `sources.language="comicinfo"` |
| `Year`, `Publisher`, `Manga`, `Count`, `Web`, `Notes`, credits | no schema columns (GAP G7) | ❌ | ◐ stored in `metadata_json` | `year` has a DB column (ComicInfo Year/CoverDate fills it); `publisher`, `manga`, `count`, `web`, `notes`, `translator`, `inker`, `cover_artist`, `gtin` live in `metadata_json` (no migration / no DTO field). Reading direction (`YesAndRightToLeft`) is recorded but the readers are not yet steered by it |
| Author = Writer else Penciller | yes (Luthesca) | ❌ CBZ authors lost | ✅ | First author string → `read_works.author`, `read_authors`/`read_work_authors`; placeholder values filtered |
| `Summary` → overview | yes | ❌ | ✅ | HTML stripped, whitespace collapsed, capped 4000; `overview` column + `sources.overview` |
| Fallback title cleaning | raw stems today; expected §5.3 cleaned (GAP G6) | raw stem | ✅ | `fallback::clean_title_from_stem`: drops `[...]`/`(...)` (tolerant of unbalanced), `_`→space, collapse/trim; keeps volume markers (`The Boxer 001 (2020) …` → `The Boxer 001`; `[Group] …` → `The Boxer 010`; `Vol. 81 [Caps…]` → `Vol. 81`); integration `fallback_titles_and_filename_orders_sort_numerically` |
| Folder-derived series | ❌ none (GAP G1) | first path component only | ✅ | `fallback::series_folder_for` skips leading generic container dirs (`mangas`, `manga`, `comics`, `novels`, `books`, `articles`, `library`, …) and uses the first non-container directory; nested subfolders (`novels/<Series>/EPUB/…`) skipped; root files standalone; **books/articles libraries never build folder series** (`folder_enabled = library.kind != "books"`) |
| Folder cleaning | release-tail strip, bracket/paren drop, `_` rules | raw folder | ✅ | `fallback::clean_folder_series`: e.g. `Blood on the Tracks (2020-2024) (Digital) (LuCaZ)` → `Blood on the Tracks`; `JoJo no Kimyou na Bouken Part 8_ JoJolion` → `… Part 8: JoJolion`; `Mushoku Tensei_ Jobless Reincarnation (LN) - [Completo] _ Traduzido por …` → `Mushoku Tensei: Jobless Reincarnation` (majority usually overrides) |
| Folder metadata majority (≥60%) | expected §5.1; canonical declared spelling wins | ❌ | ✅ | `series_resolve::resolve_file_series`: cheap metadata-only probe (ComicInfo/OPF) before extraction; unchanged works reuse stored `metadata_json.declared_series`; **≥60% of all works in the folder** must agree (case/punctuation-insensitive via `normalize_title`), most frequent declared spelling wins; every folder work is grouped under it (divergent declared series recorded in `declared_series` with `series_source="folder_metadata_majority"`); otherwise cleaned folder name (`series_source="folder"`); root-level works use their own declared series (`series_source="metadata"`) |
| Declared series from EPUB | `calibre:series`/`belongs-to-collection` expected | ❌ | ✅ | `epub::parse_opf` `<meta>` collection: `calibre:series` + `calibre:series_index`; EPUB3 `belongs-to-collection` (prefers `collection-type=series`) + `group-position`; `opf_series`/`opf_series_index` recorded |
| Declared series from FB2 | `<sequence name number>` | ❌ | ✅ | `fb2.rs` `handle_metadata_start` handles `<sequence>` (empty or start), name/number; metadata order + `series_index` |
| Doujinshi / fandom `<Series>` | (not handled by Luthesca; real collection has 15) | n/a | ✅ | `ComicInfo::is_doujinshi` = `Format` contains `doujin` or `AgeRating` contains `adults only`/`18+`/`mature`; such `<Series>` is ignored as a series source (root-level stays standalone; folders keep cleaned folder name). Generic values (`original`, `original work`, `various`, `none`, `n/a`) are never series. Integration `doujinshi_and_generic_series_are_not_library_series` |
| `Unknown`/placeholder author | n/a | `Unknown` stored | ✅ | `work_meta::is_placeholder_author` filters `unknown`, `n/a`, `na`, `none`, `null`, `anonymous`, `not available` (case-insensitive) for all formats; `sources.author="none"` when nothing remains |
| `dc:creator`/`dc:language`/`dc:date`/`dc:description`/`dc:subject` | yes | ✅ (kept) | ✅ | Existing EPUB extraction retained; `dc:publisher` added; subjects → tags (`tags_source="opf"`); Unknown creator filtered; GED `Capítulo N` title now wins over filename |
| EPUB cover | declared cover; first-image nice-to-have | declared only | ✅ | Declared (`cover-image`/`meta name=cover`) first; else first manifest raster image (sniffed raster only; SVG never accepted) — fixes image-only EPUBs (GED 222). `cover_source="embedded"`; integration asserts first-image fallback |
| CBR cover | no scan-time cover (GAP G5) | ✅ actually existed via `first_archive_page` when `unrar` present | ✅ | Confirmed + regression-tested (`cbr_comicinfo_and_first_page_cover_are_ingested`); fails soft when `unrar` missing (`page_count=0`, `tool_missing`) |
| PDF `/Info` title/author | MuPDF `/Info` | ❌ | ✅ | `pdf_info::parse_mutool_info` parses the `Info object` block and `Pages:` from one `mutool info` run; literal/hex/UTF-16BE strings, escapes; missing/empty stays `None`; `source="pdf_info"`, `pdf_title`/`pdf_author` raw, filename fallback |
| Filename order | expected §5.2 (447 works) | ❌ (sort_title = title natural only) | ✅ | `fallback::parse_filename_order`: **leading `cNNN[.N]`/`chNNN[.N]`** (`leading_c_chapter`, chapter order, beats later Volume/Chapter keywords; requires digits+boundary so `Ch. 12`/`Chapter`/`Capítulo`/`covid` never match; Bugle Call `c001..c046` + `cNNN.1` extras = 88-work test zero inversions), volume (`Vol.`/`Volume`/`vNN`, `_N` fractions), chapter (`Chapter`/`Capítulo`/`Chap`/`Ch.`/`Cap.`, accents folded), bare trailing number (`The Boxer 001`, `051_1` → 51.1), pure numeric stem (`1.epub` → 1), `[Caps. A-B]` → `chapter_range` evidence only. `series_order_kind` = `volume`/`chapter`; `volume`/`number` keys; metadata order wins |
| Series order / sorting | `works.series_order` numeric, DB sorts by it | no `series_order` column; `sort_title` natural title | ✅ via `sort_title` | `series_order::work_sort_key(series, order, title)`: standalone → `natural_key(title)`; series+order → `<natural_key(series)>|!<16-digit scaled order>`; series without order → `<natural_key(series)>|~<natural_key(title)>`. `read_series.sort_title` remains `natural_key(title)`. Library list/series detail/neighbors all use `sort_title`, so series stay contiguous and numeric. `read_works.sort_title` no longer equals `natural_key(title)` for series works (verify audit assumption; `read_catalog` seeded tests unaffected) |
| Cover fallback from sibling `cover.*`/`folder.*` | yes | ✅ | ✅ retained | `artwork_extract::find_sibling_cover`; `cover_source="sibling"` |
| Cover provenance | n/a | ❌ | ✅ | `cover_source`: `embedded` (EPUB/FB2 embedded or first manifest image), `sibling`, `first_page` (archive page 0 / PDF/DjVu rendered page 0), `external` (admin/auto-match cover), `none`; mirrored in `sources.cover` (external may be absent from `sources` until rescan) |
| External metadata preservation on rescan | locks/apply semantics; implementation is Luthesca's own | ❌ overwritten on every re-extract | ✅ | `metadata_store::apply_extract`: existing `metadata_json.metadata_source` marks admin-applied external metadata → title/sort/author/year/language/overview kept, author/tag relations skipped, file facts (pages/chapters/word count/series/order/provenance) refresh; `cover_source="external"` keeps artwork/palette rows and cache file (`purge_work_content_keep_cover`); `do_not_match` and other unknown keys survive merge. Integration `rescan_preserves_external_metadata_and_external_cover` |
| External overview/year/authors on auto-match | n/a | — | ✅ | Auto-match fills only missing overview/year/author and candidate cover; keeps title; sets `metadata_source`/`provider_id`/`identified_at`/`auto_matched*` |
| `metadata_json` | n/a (Luthesca has columns) | `{authors,tags,has_cover}` | ✅ full provenance | Keys documented in §3 |
| `read_works.external_id` | provider id? | unused for local works | ◐ | Not written by identify/apply (provider id lives in `metadata_json.provider_id` / `auto_matched_provider_id`); `external_id` kept for AO3. No schema/DTO change needed; noted so audit doesn't expect it on local works |
| No migration | — | — | ✅ | Additive data kept in `metadata_json`; `read_works`/`read_series`/`read_authors`/`read_tags` schemas unchanged |
| Loose image dirs / img_dir | Luthesca supports (`img_dir` grouping) | ❌ | ❌ | Out of scope this round: `.webp`/`.jpg` files remain `RasterImage` ignored (`GED capitulo-NN/*.webp`, `The Bugle Call` 5 jpg dirs). Recorded as format gap in the literature report |
| `init.html` edge title | — | `init` | ◐ unchanged | `novels/RE: Zero/init.html` stays a reflowable work titled by the HTML extractor (`init`); not special-cased (HTML edge; noted as residual) |
| Re:Zero poster fallback | sibling `-poster.jpg` | ❌ | ❌ | 5 novels without embedded cover (`Re: Zero` v44–46 etc.) stay without cover; the 40 `…-poster.jpg` files are sidecars named `<title>-poster.jpg`, not `cover.*`; not used as fallback (could be a follow-up: sibling `<stem>-poster.jpg`). Recorded as limitation |
| Multi-author archive string | single string | — | ✅ | Writer/Penciller string is one author entry (does not split `Last, First`) |
| `tags` cap | Luthesca drops >128 chars | no cap | ✅ | ≤64 tags, each ≤128 chars; over-long declared values dropped (matches literature ground truth tolerating the 291-char book subject drop) |

---

## 3. `metadata_json` schema (resolved + provenance)

Written by `work_meta::resolve` and merged/preserved by `metadata_store::apply_extract`. All key names verified by `read_metadata_ingest` / `read_metadata_matching` and matched to `literature-audit`'s collector.

| Key | Type | Meaning |
| :--- | :--- | :--- |
| `source` | string | dominant container source: `comicinfo` (ComicInfo present with ≥1 extracted field), `opf` (EPUB with any declared field), `fb2`, `pdf_info`, else `filename` |
| `sources` | object | per-field provenance: `title`, `author`, `series`, `order`, `tags`, `language`, `year`, `overview` ∈ `comicinfo|opf|fb2|pdf_info|filename|folder|none`; `cover` ∈ `embedded|sibling|first_page|none` (external after apply) |
| `comicinfo_present` / `comicinfo_fields` | bool / string[] | archives only: sidecar found (even if empty) and extracted element names in document order (`Title`, `Series`, `Volume`, `Number`, `Writer`, `Penciller`, `Summary`, `Genre`, `Tags`, `Language`, `LanguageISO`, `Year` (also when derived from `CoverDate`), `Publisher`, `Manga`, `Count`, `Web`, `Notes`, `Translator`, `Inker`, `CoverArtist`, `GTIN`, `Format`, `AgeRating`) |
| `declared_series` / `declared_series_source` | string\|null / string\|null | raw container series declaration (even when overridden by folder majority) + its source (`comicinfo`/`opf`/`fb2`); generic/doujinshi values are not declared |
| `series_source` | string | `metadata` (root-level declared), `folder`, `folder_metadata_majority`, `none` |
| `series_order` / `series_order_kind` / `series_order_source` | number\|null / `volume`\|`chapter`\|null / `metadata`\|`filename`\|`none` | effective numeric order used for `sort_title`; kind (`ComicInfo Number` only → `chapter`; `Volume` present → `volume`; OPF/FB2 index → `volume`; filename v/Vol → volume, chapter/bare/numeric → chapter); source |
| `volume` / `number` | number\|null | declared `ComicInfo Volume` / `Number` when present, else filename volume / chapter(+bare) value (`051_1` → 51.1) |
| `chapter_range` | `[a,b]`\|null | `[Caps. A-B]` evidence range (never used as order) |
| `opf_series` / `opf_series_index` | string/number\|null | EPUB only: raw OPF declarations |
| `pdf_title` / `pdf_author` | string\|null | PDF only: raw `/Info` values |
| `folder_series` | string\|null | cleaned folder candidate (diagnostics; null for books/articles) |
| `publisher` / `language` / `language_normalized` | string\|null | publisher (ComicInfo/OPF); raw declared language and lowercase form |
| `manga` / `count` / `web` / `notes` / `translator` / `inker` / `cover_artist` / `gtin` | value\|null | ComicInfo extras |
| `tags_source` | string | `comicinfo` (Genre+Tags), `opf` (subjects), `fb2` (genres), `docx` (keywords), `none` |
| `tags` / `authors` | string[] | resolved tags/authors (compat with earlier schema) |
| `cover_source` / `has_cover` | string / bool | cover provenance (`embedded|sibling|first_page|external|none`) and whether artwork was cached |
| `metadata_source` / `provider_id` / `identified_at` | string / string / number | set by admin approval (or auto-match): identifies applied external metadata; presence marks the work as externally matched (rescans preserve; auto-match skips; `GET /read/works/{id}` reports `metadata_source`) |
| `auto_matched` / `auto_matched_provider` / `auto_matched_provider_id` / `auto_matched_score` / `auto_matched_title` / `auto_matched_query` | bool/string/string/number/string/string | auto-match provenance (candidate title kept here because the work title is never overwritten) |
| `do_not_match` | bool | *Do Not Match* lock (set/cleared via `PATCH /admin/metadata/locks`); auto-match skips locked works, manual identify still works |

Existing keys `authors`, `tags`, `has_cover` retained. Rescan merge order: previous `metadata_json` → file-derived keys overwritten → external keys (`metadata_source`, `provider_id`, `identified_at`, and `cover_source` when the external cover is preserved) restored; unknown keys (`do_not_match`, …) survive.

---

## 4. Provider matrix (6 providers)

| Provider | Search | By-id (`provider:id` / URL) | ISBN | Kind filter (`supported_kinds` default) | Format hint | Auth / notes |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **AniList** | GraphQL POST `{base}/` with `Page.media(search, type: MANGA, format_in, sort: SEARCH_MATCH)`; formats by kind (`NOVEL` for novel; `MANGA, ONE_SHOT` for manga/comic; all three for book/unknown). **Novel fallback:** if the `NOVEL` query returns 0 candidates, one retry with `["MANGA","ONE_SHOT"]`; those candidates carry their real `format_hint="manga"` plus `media_fallback=true` (kind-mismatch penalty waived only for that provider-owned fallback — fixes GED image-web-novel / AniList-MANGA entries without weakening normal Novel-vs-manga protection) | `Media(id, type: MANGA)`; numeric ids only (`anilist.co/manga/<id>`, `anilist:<id>`) | — (returns empty) | `manga, comic, novel, book` | `format` lowercased (`manga`, `one_shot`, `novel`, …) + optional `media_fallback` | no key; live shape verified with curl (`Golden Kamuy`); fallback covered by `read_metadata_anilist_fallback`; default base `https://graphql.anilist.co` |
| **MangaDex** | `GET {base}/manga?title=…&limit=…&includes%5B%5D=author&includes%5B%5D=cover_art` | `GET {base}/manga/{uuid}?includes…` (uuid chars `[A-Za-z0-9-]`) | — | `manga, comic` | `manga` | no key; live search verified with curl; default base `https://api.mangadex.org` |
| **MangaUpdates** | `POST {base}/v1/series/search` `{search, stype:"title", page:1, perpage, type:["Novel"] when kind=novel}` | `GET {base}/v1/series/{id}` (record at top level) | — | `manga, comic` | record `type` lowercased (`manga`, `novel`, …) | no key; live search/by-id verified with curl (`Golden Kamuy`); `{base}` normalises to end with `/v1` |
| **RanobeDB** | `GET {root}/books?q=…&limit=…&page=1`; **root normalisation**: base ending `/api/v0` used as-is, else `/api/v0` appended (so legacy `https://ranobedb.org` works) | `GET {root}/series/{numeric-id}` (reads `series.romaji/title`, staff authors, first book cover) | `GET {root}/books?q={isbn}&limit=…` | `novel` | `novel` | no key; live `/books` + `/series/1` verified with curl. **Pre-existing 404 fixed** (old code called `/api/books`); default settings value remains `https://ranobedb.org` (operator settings should ideally use `https://ranobedb.org/api/v0` — both work) |
| **OpenLibrary** | `GET {base}/search.json?q=…&limit=…` | `GET {base}/works/{id}.json` (+ `/authors/{key}.json` for up to 3 author names; falls back to `/books/{id}.json` for edition OLIDs) | `GET {base}/search.json?q=isbn%3A{isbn}&limit=…`; hit scores `1.0` | `book, novel` | `book` | no key; live search verified with curl; by-id/ISBN covered by mock integration tests |
| **Hardcover** | GraphQL POST `{base}/v1/graphql` (`search(query:$q, query_type:"Book", per_page, page)`) | `books_by_pk(id:$id)` | `editions(isbn_13/isbn_10)` | `book, novel` | `book` | **requires personal API token**: env `VUNDABAR_HARDCOVER_API_KEY` (falls back to no token; no DB/settings storage, never logged/returned). Without token → `ProviderError::Config` (`provider_status.error="missing_api_key"`, **not** in `failed_providers`, **zero HTTP request**). Live endpoint returns 400 without `Authorization` (verified with curl); with-token path not live-tested here |

Common provider properties:
* Requests go through `SafeHttpClient` (strict by default; operator allowlist only when `security.allow_private_provider_endpoints` and only for the configured provider `host:port`; candidate cover URLs always use the strict client).
* Parse failures/upstream errors never abort other providers; `ProviderRun { provider, ok, candidates, error }` → `IdentifySearchResponse.provider_status`; upstream/parse/SSRF failures → `failed_providers`; safe categories: `http_status_<n>`, `parse`, `request_failed`, `ssrf_blocked`, `response_too_large`, `missing_api_key`.
* Query encoding: spaces → `+`, UTF-8 percent-encoded; ISBNs digits-only; provider ids sanitized (charset/length) before entering URLs.
* No rate-limit governor in Vundabar (Luthesca has per-provider requests/min + backoff). Auto-match is admin-triggered and sequential; for large sweeps expect provider throttling/429 (reported as `http_status_429`). **Gap.**
* No ping/health endpoint implemented (`POST /admin/external/metadata/providers/{id}/ping` in Luthesca). Diagnostics are per-identify via `provider_status`; a dedicated ping route is a candidate follow-up (see §6).

---

## 5. Matcher / identify parity

| Aspect | Luthesca | Vundabar now | Status |
| :--- | :--- | :--- | :--- |
| Title normalization | strip `[...]`/`(...)`, fold diacritics/punctuation, drop trailing `vol/v/ch/c/book/part N` and compact `v01`/`c02`, drop leading article | `match_title` in `matcher_score.rs`: same rules on top of `normalize_title` (folding/punctuation) — note `normalize_title` itself keeps its documented behaviour (no bracket/article stripping) so existing callers/voting stay stable | ✅ |
| Similarity | `0.55·JW + 0.45·token-set`, exact 1.0 | same blend; `0.86` floor **only when the candidate title extends the query** (`Dune` → `Dune Messiah`), never for short subsets (`Deep Sea Embers` vs `Deep Sea` ≈ 0.86 → ×0.92 + kind = 0.87 < 0.90) | ✅ (improves baseline false positives) |
| Media-kind alignment | kind vs candidate format: match +0.08, mismatch −0.18, unknown +0.04; non-exact ×0.92 | same with `IdentifyCandidate.format_hint` (AniList/MangaDex/MangaUpdates/RanobeDB/OpenLibrary/Hardcover); `kind_matches` maps manga/comic → manga|manhwa|manhua|one_shot|doujinshi|comic; novel → novel|light_novel|web_novel|book; book → book|novel|light_novel | ✅ |
| Author hint | `author` query field; author overlap +0.06 | `Title by Author` / `Title - Author` in query → `author_hint`: 18% author similarity blend; trailing `(YYYY)` removed from the author slice so year does not dilute it | ◐ (no separate author field on `ProviderSearchRequest`; query-string hint only; `by` form requires the literal ` by `) |
| Year hint | year match +0.04 (tolerance ±1) | `(YYYY)`/`[YYYY]` in query: exact +0.03, mismatch −0.02; hints are stripped before provider calls | ◐ (slightly different weights) |
| External ID match | candidate external ids / query ids → 1.0 | by-id lookup + `provider_id` hint → candidate with matching id scores 1.0 (not title-scored); ISBN lookup hit scores 1.0 | ✅ |
| Magic input | URLs (anilist/mangadex/mangaupdates/ranobedb/openlibrary/hardcover), `provider:id`, `[alid-…]` tags, bare ISBN-10/13 with checksum | same: URLs (including `openlibrary.org/books/…`, `mangadex.org/title/<uuid>`, `ranobedb.org/series/…`, `hardcover.app/books/…`), `provider:id`, `[alid|md|mu|rdb|olid|hc|isbn-…]` bracket tags, `isbn:` / `urn:isbn:` / bare ISBN-10/13 **with checksum validation** | ✅ |
| Provider-facing query | title (author field separate) | `matcher::provider_query`: strips `by author` / `- author` / `(YYYY)`; author/year hints remain in `score_query` only — `Title - Author` no longer destroys recall | ✅ |
| Default query | auto-match targets series; manual identify has explicit/typed title | omitted `q`: **series title when the work belongs to a series**, else cleaned title; scoring query enriched with `by <first author>` and `(year)` (hints only); response `query` echoes the effective query. Explicit `q` is used as typed | ✅ (Luthesca-equivalent for noisy fallback titles) |
| Auto-match decision | 0.90 accept, 0.08 margin, review min 0.40 | same thresholds (`ACCEPT_THRESHOLD=0.90`, `AMBIGUITY_MARGIN=0.08`, `REVIEW_THRESHOLD=0.40`); cross-provider **same normalized title** at the top is treated as consensus (not ambiguity); different-title runner-up within 0.08 → no auto-apply | ✅ (auto-match applies only consensus/AutoAccept) |
| Alt titles / synonyms / candidate external ids | candidates carry `alt_titles`, `external_ids`, `format_hint`, `url` | `format_hint` added; **no** `alt_titles`/`external_ids`/`url` on `IdentifyCandidate` (not in DTO); AniList native/romaji title + English chosen but not matched as alternatives; OpenLibrary single-volume noise not filtered beyond kind/title | ❌ gap (documented; candidate DTO unchanged to keep web/API compatibility) |
| `dj`/doujin/adaptation penalty | not in Luthesca code read; literature audit suggested word penalties | kind alignment + non-exact ×0.92 + no subset floor reduce doujin/adaptation hits; no explicit `dj`/`doujinshi` token penalty (AniList/MangaUpdates format hints only distinguish manga/novel, not doujin) | ◐ |
| Ranking | sort by confidence | sort by score desc, then provider name, then provider_id (deterministic); by-id hint breaks ties with 1.0 | ✅ |

**Threshold consequences (literature clean/stored sample expectations):**
* `JoJolion` (manga): OpenLibrary is filtered out by `supported_kinds`; AniList `JoJo's Bizarre Adventure: Part 8—JoJolion`/MangaDex candidates compete; a single-volume OpenLibrary record can no longer win.
* `Mushoku Tensei` (novel): AniList novel / RanobeDB candidates exact match score 1.0; MangaUpdates doujin candidates are non-exact (≤0.92×blend + kind match) and sort below; a `dj - LAVA` title does not reach 0.90 unless it normalizes exactly to the query.
* `Deep Sea Embers`: OpenLibrary `Deep Sea` is no longer auto-accepted (≈0.87); exact RanobeDB/AniList `Deep Sea Embers` scores 1.0.
* `Apotecaria` (folder typo): default query is the cleaned series title (`The Apothecary Diaries` when majority wins; otherwise `Apotecaria`) — with majority, AniList/RanobeDB English title matches exactly; the OpenLibrary `Apotecaria de Santa Maria de Vallbona` record scores well below 0.90 (kind match only +0.08, non-exact ×0.92, no subset floor).
* `Vagabond - Takehiko Inoue`: providers receive `Vagabond`; AniList/MangaUpdates recall is preserved and author hint boosts the matching author.
* `Re:Zero`, `Overlord`, `Lord of Mysteries`, `Shadow Slave` (novel vs manga adaptation): kind alignment favours novel candidates for novel libraries; exact-title cross-provider consensus is auto-applicable only when all same-title top candidates are compatible with the work kind (mismatched kind is penalised −0.18 and cannot tie at 1.0). Where manga/novel titles are identical and both format hints match the work kind, the tie is left for review rather than guessed.

---

## 6. Workflow / API matrix & auto-match/review/locks

| Capability | Luthesca | Vundabar now | Status / notes |
| :--- | :--- | :--- | :--- |
| Manual identify (search candidates for a work) | live search with query/selector | `GET /api/v1/read/works/{id}/identify?q=&limit=` → `IdentifySearchResponse`; default series-aware; magic input; kind-filtered; per-provider status | ✅ (existing route, extended) |
| Select candidate → apply | apply candidate fields + cover | `POST /read/works/{id}/identify/apply` → **enqueues** review item (`applied:false, queued_for_review:true`); supports optional `authors` now | ✅ |
| Admin queue approve/reject | review queue | `GET /admin/metadata/queue?status=&limit=`, `POST .../queue/{id}/approve` (applies title/overview/year/tags/**authors**, strict cover fetch with SSRF guard; cover failure logs `metadata.cover` warning but metadata still applies), `POST .../queue/{id}/reject`; 404 unknown, 409 non-pending | ✅ (existing, authors + external cover provenance added) |
| Review list/detail/dismiss | dedicated review queue with candidates/confidence 40–100% | `GET /admin/metadata/review` (pending items; same `MetadataQueueResponse` shape), `GET /admin/metadata/review/{work_id}` (pending items for work; `pending` = returned count), `POST /admin/metadata/review/{work_id}/dismiss` (rejects all pending items for work; idempotent; 404 unknown work) | ◐ (routes added; confidence not stored on manual candidates; auto-match does not enqueue ambiguous suggestions — see below) |
| Field locks / Do Not Match | per-work `do_not_match`, excluded from auto-match | `PATCH /admin/metadata/locks` `{work_ids:[…], locked:bool}` (1–200 ids, 404 unknown work), `GET /admin/metadata/locks` → `{work_ids}`; stored as `metadata_json.do_not_match`; survives rescans; auto-match skips locked; manual identify unaffected | ✅ (whole-work lock only; no per-field locks) |
| Trigger auto-match | worker auto-matches new works; manual trigger | `POST /admin/metadata/match` `{work_id?, library_id?, limit?}` (1–100, default 20) → `{job_id:"metadata-match-<uuid>", works}`; background task publishes `JobProgressDto` via `state.jobs` + SSE `job_progress` (`kind="metadata_match"`); `GET /admin/metadata/match/{job_id}` → `JobProgressDto`; progress message `matched X, skipped Y, failed Z`; 409 no enabled provider / no eligible work. Eligibility: local works with `library_id`, not `metadata_source`, not `do_not_match`, at least one enabled provider for the work kind; oldest ids first; selection fetches up to `3×limit` then filters | ◐ subset implemented; no scheduler/scan hook, no per-library auto scheduling, no persistent job/queue |
| Auto-match application | apply matched metadata/cover; ambiguous to review | Confident (`AutoAccept` incl. same-title consensus) → enqueue + immediately approve with **title pinned to the current work title**, overview/year/author only when missing, candidate cover attempted via strict SSRF client; sets `metadata_source`/`provider_id`/`identified_at` + `auto_matched*`; skipped works (including ambiguous/no candidate) are left untouched and **not** enqueued | ◐ conservative subset; no auto title overwrite (avoids clobbering `Capítulo N` / `Vol. 81` with series titles); ambiguous results are not queued automatically (manual identify/apply remains) |
| Provider ping/health | `POST /admin/external/metadata/providers/{id}/ping` | Not implemented; per-identify `provider_status` + `failed_providers` provide diagnostics | ❌ gap (follow-up) |
| Provider settings | admin UI incl. optional Hardcover API key | existing `metadata_providers` settings (`id/name/enabled/base_url/supported_kinds`) unchanged; Hardcover token env-only `VUNDABAR_HARDCOVER_API_KEY`; RanobeDB base auto-normalised | ◐ (no key in settings DTO/UI; no admin UI changes this round — web untouched) |
| Review/identify UI | dedicated UI | No web UI added for identify/review/auto-match/locks (lead/design-web owns `web/**`); API only | ❌ UI gap (explicitly out of scope) |
| Auto-match notifications | SSE/worker | SSE `job_progress` via existing `state.jobs`; no separate event type | ✅ (existing event bus) |

### New/changed routes (all admin routes require `AdminUser`; mutations require CSRF; Bearer API keys with admin account + admin scope as per existing rules)

| Method & path | Request / query | Response |
| :--- | :--- | :--- |
| `GET /api/v1/read/works/{id}/identify` | `q?`, `limit?` (1–25, default 10) | `IdentifySearchResponse { work_id, query, candidates, providers_enabled, failed_providers?, provider_status? }`; candidate adds optional `format_hint`; `query` = effective query (series/title default or explicit `q`) |
| `POST /api/v1/read/works/{id}/identify/apply` | `ApplyIdentifyRequest` (+ optional `authors: [string]`, ≤20 × ≤200 chars) | `ApplyIdentifyResponse { work, applied:false, queued_for_review:true }` |
| `GET /api/v1/admin/metadata/queue` | `status?`, `limit?` | `MetadataQueueResponse` (unchanged) |
| `POST /api/v1/admin/metadata/queue/{id}/approve` | empty/`{}` | `ApplyIdentifyResponse { work, applied:true, queued_for_review:false }`; applies candidate authors/tags/title/overview/year; external cover cached → `cover_source="external"` |
| `POST /api/v1/admin/metadata/queue/{id}/reject` | empty/`{}` | `{ ok: true }` |
| `GET /api/v1/admin/metadata/review` | `limit?` | `MetadataQueueResponse` (pending items; pending first/newest first) |
| `GET /api/v1/admin/metadata/review/{work_id}` | `limit?` | `MetadataQueueResponse` (items for that work; `pending` = number of returned items) |
| `POST /api/v1/admin/metadata/review/{work_id}/dismiss` | empty/`{}` | `{ ok: true }` |
| `GET /api/v1/admin/metadata/locks` | — | `MetadataLocksResponse { work_ids: [i64] }` (sorted) |
| `PATCH /api/v1/admin/metadata/locks` | `MetadataLocksUpdate { work_ids: [i64], locked: bool }` | `{ ok: true }`; 404 unknown work; 422 invalid count/id; CSRF required |
| `POST /api/v1/admin/metadata/match` | `MetadataMatchRequest { work_id?, library_id?, limit? }` (empty body/`{}` allowed? body must be JSON object; `ApiJson` requires JSON body; use `{}`) | `MetadataMatchAccepted { job_id, works }`; 409 no enabled providers / no eligible works |
| `GET /api/v1/admin/metadata/match/{job_id}` | — | `JobProgressDto`; 404 unknown |

**Not in `docs/api.md` yet** (owned by lead/docs): these routes/DTOs are documented here; `/admin/metadata/review*`, `/locks`, `/match*` and the optional identify fields should be merged into `docs/api.md` §7.5/§10.8 and `docs/operator.md` (Hardcover env, auto-match behaviour).

---

## 7. Literature test library expectations (what should change vs baseline)

Baseline (from `literature-audit`): 1167 works; mangas 945 (618 CBZ + 222 EPUB GED + 60 CBR + 45 PDF), novels 204 (203 EPUB + 1 HTML), doujinshi 15, books 2, articles 1; baseline titles = file stems (1166/1167), authors 420 (EPUB creators only), tags 59 (OPF subjects), language 428 (EPUB only), year 98, overview 22, covers 939, series 80 folders with raw names, 11 groups with declared series (3 `original` doujinshi).

Expected with this code (to be measured by `literature-audit`'s final run):

| Area | Expected change |
| :--- | :--- |
| Works | unchanged **1167** (no new formats; loose rasters/scripts/sqlite still skipped) |
| Titles | OPF titles win for all 427 EPUBs (incl. **GED 222 `Capítulo N`**, no longer `1`..`222`); ComicInfo `Title` for 187 CBZ + generated/tachiyomi samples; fallback cleaned stems for the rest (no `[Caps…]`/`(2020)`/`_` noise); `Golden Kamuy - Satoru Noda - Vol. N`; PDFs keep `/Info` where present (16 Mob Psycho titles/authors), else cleaned stem; CBR clean stems (`Vol. 92`, `Trigun Maximum - Volume N`); `init.html` still `init` |
| Authors | +270 CBZ ComicInfo Writer/Penciller, +15 doujinshi Writer (`aoin`/`alp`), PDF `/Info` author; **GED `Unknown` filtered** (222 fewer bogus authors); ~466 declared authors expected (up from 420) |
| Tags | ComicInfo Genre+Tags now ingested (Tokyo Ghoul Horror/Supernatural/Drama/Seinen; doujinshi `Tags` incl. adult tags per declared-value semantics; Golden Kamuy/Vagabond sh-generated have none) + EPUB subjects; expected ~246 works with tags (up from 59) |
| Language | ComicInfo `Language` (`es` ×145 Tokyo Ghoul) + `LanguageISO` (`en` ×15 doujinshi) + OPF; expected ~346 works (up from 428? — note baseline 428 included GED 222 `en` + 203 novels + 2 books + 1 html = 428; new total ≈ 428 + 145 + 15 = 588? Careful: baseline 428 = EPUB creators? language 428 = 427 EPUB + 1 HTML? Audit's declared language count: OPF 427 + ComicInfo 160 = 587 declared; expected DB non-null ≈ 587; audit will measure) |
| Year / overview | ComicInfo `Year` (125) + `CoverDate`; ComicInfo `Summary` (42) + OPF descriptions (22); no invented values |
| Series | 80 folder groups; cleaned names (`The Greatest Estate Developer`, `Golden Kamuy`, `Blood on the Tracks`, `Hells Paradise`, `The Boxer`, `Vinland Saga`, …); declared majority canonicalises 5 groups (`Aportecaria` → *The Apothecary Diaries*, `Konosuba` → *Konosuba: God's Blessing on This Wonderful World!*, `Mushoku Tensei`, `RE: Zero` → *Re:Zero (Web Novel Edition)*, `RE: Zero Ex` → *Re:Zero Ex*); doujinshi 12 root standalone + `Sex…` folder retains cleaned folder name; books/articles standalone; distinct series ≈ 80–82 (Luthesca GT 77; folder-only names yield more because typing variants are not alias-merged) |
| Order | filename order for 60 CBR + 45 PDF + CBZ without ComicInfo numbers + CBR; ComicInfo Number/Volume for 255 CBZ; OPF series_index for 61/89 EPUB; GED numeric 1..222; `[Caps. A-B]` recorded; sort_title numeric (`Vol. 2` < `Vol. 10`, `Capítulo 2` < `Capítulo 10`, GED 1 < 100) |
| Covers | GED 222 first-manifest-image covers; CBZ first-page (530), CBR first-page (85, needs `unrar`), PDF page 0 (46), EPUB declared/first-image (200+); Re:Zero 5 without cover remain (poster fallback not implemented); Tsugihagu gets first-image cover if manifest has an image |
| Identify | default query = series title/cleaned title (no more `Vol. 81 [Caps…]`, `1.epub` → `100` false positives); clean-title queries keep exact 1.0; stored-title queries with ` - Author` hints keep recall + author boost; kind filtering removes OpenLibrary from manga and AniList/MangaDex from novel where unsupported by `supported_kinds`? (AniList supports novel; MangaDex/MangaUpdates filtered for novels); RanobeDB now returns candidates (no 404); Hardcover reports `missing_api_key` (no 400 noise); `anilist:30642`/URL/`openlibrary:OL893414W`/ISBN return exact hits with score 1.0 |
| Apply/review | apply with `authors` now persists authors on approve; tags/title/overview/year/cover as before; dismiss/locks/auto-match routes testable; auto-match on clean samples applies only consensus/AutoAccept (same-title cross-provider) and never overwrites titles; ambiguous/different-title results skipped |
| Residuals | loose image dirs (`GED capitulo-NN/*.webp`, `The Bugle Call` 5 jpg dirs) not catalogued; `init.html` = `init`; Re:Zero 5 covers; `Trigun`/`Vagabond` declared order uses ComicInfo; Hardcover needs env token; no web UI for review/auto-match |

**Audit cross-check notes:** `read_works.sort_title` is intentionally no longer `natural_key(title)` for series works — verify ordering via `/read/series/{id}` + `ORDER BY sort_title`; `read_series.sort_title` remains natural. `read_works.external_id` stays NULL for local works (provider ids in `metadata_json`). `source` enum has no `mixed` (dominant container source rules above). `sources.cover` for external covers: `metadata_json.cover_source="external"` and `sources.cover` still reflects the file cover until a rescan (external preservation restores `cover_source` only; if audit reads `sources.cover`, treat `cover_source` as authoritative).

---

## 8. Verification

Commands run in the repo dev shell (`XDG_CACHE_HOME=$PWD/.nix-cache XDG_STATE_HOME=$PWD/.nix-state NIX_CONFIG='eval-cache = false' nix develop .# --command bash -c '…'`):

| Gate | Command | Result |
| :--- | :--- | :--- |
| Metadata unit tests | `cargo test -p vundabar-metadata --lib` | **55 passed** (`matcher_tests` incl. kind alignment/consensus/magic/ISBN/bracket tags; provider base normalisation/categories; parsers; watch/http/artwork suites) |
| New ingestion integration | `VUNDABAR_LITERATURE_TESTS=1 cargo test -p vundabar-server --test read_metadata_ingest --test read_metadata_ingest_epub` | **4 + 3 passed** (real GED smoke in the 3; CBR skips only if `unrar` absent) |
| New matching integration | `cargo test -p vundabar-server --test read_metadata_matching` | **4 passed** |
| AniList fallback integration | `cargo test -p vundabar-server --test read_metadata_anilist_fallback` | **1 passed** (NOVEL→0→MANGA/ONE_SHOT retry: exactly 2 requests, `format_hint="manga"`, `media_fallback=true`, exact title+author/year → score 1.0, provider_status ok/1 candidate) |
| Bugle Call order unit test | `cargo test -p vundabar-server --lib read::formats::fallback` | **7 passed** (incl. 88-work `cNNN`/`cNNN.1` set zero inversions + extras after their chapter + existing Boxer/Vol/Caps/`_N` cases) |
| Bugle Call order unit test | `cargo test -p vundabar-server --lib read::formats::fallback` | **7 passed** (incl. 88-work `cNNN`/`cNNN.1` set zero inversions + extras after their chapter + existing Boxer/Vol/Caps/`_N` cases) |
| Server lib unit tests | `cargo test -p vundabar-server --lib` | **180 passed** |
| Existing read/security suites | `cargo test -p vundabar-server --test read_formats --test read_reflowable --test read_scan --test read_catalog --test read_library_state --test read_identify --test read_ao3_translate --test read_translation --test security_read --test security_read_content --test security_read_artwork --test security_ssrf_identify --test security_ssrf_providers` | all green: read_formats 5, read_reflowable 3, read_scan 5, read_catalog 5, read_library_state 3, read_identify 5, read_ao3_translate 3, read_translation 3, security_read 1, security_read_content 2, security_read_artwork 1, security_ssrf_identify 1, security_ssrf_providers 2 |
| Format | `cargo fmt --all` | clean |
| Clippy | `cargo clippy -p vundabar-metadata --all-targets -- -D warnings` and `cargo clippy -p vundabar-server --lib --tests --no-deps -- -D warnings` | both PASS (0 warnings) |
| Modularity | `bash scripts/check-modularity.sh` | **PASS** (all 477 files <800 LOC; zero unwrap/expect/panic; no secret leaks). Largest touched: `read_metadata_matching.rs` 752, `media.rs` 650, `read_metadata_ingest_epub.rs` 362, `read_metadata_ingest.rs` 356, `read_metadata_support/mod.rs` 146; `matcher.rs` 404 / `matcher_score.rs` 518 / `matcher_tests.rs` 419; `work_meta.rs` 570 / `work_meta_tests.rs` 258; `metadata_api.rs` 467; `metadata_review.rs` 586; `read.rs` 673 / `read_identify.rs` 168 |
| Final binary (audit fixes) | `cargo build -p vundabar-server` | `server/target/debug/vundabar-server` built **23:19:19**; sha256 prefix `0622944b8e259b2d` (supersedes 22:57:25 `c84dd00a…`; source unchanged after this build) |
| Real API shape probes (curl, 2026-12-24) | OpenLibrary `/search.json`; AniList GraphQL search; MangaDex `/manga?title=…`; MangaUpdates `/v1/series/search` + `/v1/series/{id}`; RanobeDB `/api/v0/books` + `/api/v0/series/1`; Hardcover `/v1/graphql` (400 without auth) | shapes match the parsers; by-id/ISBN paths covered by mock integration tests; end-to-end live identify is exercised by `literature-audit`'s final run |

Real-file smoke (`VUNDABAR_LITERATURE_TESTS=1`, test `real_ged_epub_smoke_from_literature_library`): copies real `1.epub` + `100.epub` from the GED library and scans a temp library: titles `Capítulo 1`/`Capítulo 100`, author `NULL` (`Unknown` filtered), series `The Greatest Estate Developer` (cleaned folder, `series_source="folder"`), `series_order` 1/100 from numeric filename, `sort_title` 1 < 100, `cover_source="embedded"` with 2 cached covers (webp first manifest image), `word_count=0`, `language="en"`.

---

## 9. Files changed / added (this workstream)

**Added**
- `server/crates/vundabar-server/src/read/formats/comic_info.rs` (462) + unit tests
- `server/crates/vundabar-server/src/read/formats/fallback.rs` (≈560) + unit tests
- `server/crates/vundabar-server/src/read/formats/pdf_info.rs` (292) + unit tests
- `server/crates/vundabar-server/src/read/formats/fallback.rs` (755; + leading `cNNN` order), `work_meta.rs` (570), `work_meta_tests.rs` (258)
- `server/crates/vundabar-server/src/read/formats/series_resolve.rs` (≈280)
- `server/crates/vundabar-server/src/read/formats/metadata_store.rs` (≈228)
- `server/crates/vundabar-server/src/read/metadata_review.rs` (586)
- `server/crates/vundabar-server/tests/read_metadata_ingest.rs` (356), `read_metadata_ingest_epub.rs` (362), `read_metadata_matching.rs` (752), `read_metadata_anilist_fallback.rs` (118), `read_metadata_support/mod.rs` (146)
- `server/crates/vundabar-metadata/src/matcher_score.rs` (518), `matcher_tests.rs` (419)
- `server/crates/vundabar-metadata/src/read_providers/http.rs` (≈620), `parsers_tests.rs` (155)
- `server/crates/vundabar-types/src/read_identify.rs` (168)
- `docs/metadata-review.md` (this file)

**Modified**
- `server/crates/vundabar-metadata/src/read_providers/{mod,parsers}.rs`, `matcher.rs`
- `server/crates/vundabar-server/src/read/formats/{archive,discover,docx,epub,fb2,mobi,mod,pdf_djvu,reflowable,scan_extract,txt_html,media}.rs`
- `server/crates/vundabar-server/src/read/{scanner.rs,series_order.rs,metadata_api.rs,identify_store.rs,mod.rs}`
- `server/crates/vundabar-types/src/read.rs`
- `server/crates/vundabar-server/tests/read_formats.rs` (1-line CB7 fixture title; see §1)

Nothing under `web/**`, `admin/**`, `mobile/**`, `flake.nix`, `scripts/**`, `TASKS.md`, `README.md`, or migrations was changed by this workstream. No `git add`/`commit` performed.

---

## 10. Known limitations, risks and follow-ups

1. **No DTO fields for publisher/volume/number/series_order/manga** — values live in `metadata_json` (audit reads DB; web/API unchanged). Exposing them to the web would need additive `ReadWorkCard` fields + web work.
2. **Web UI absent** for identify review, auto-match, locks, provider status/ping, Hardcover token; admin settings still expose the original 6-provider list with `base_url` only. `docs/api.md` / `docs/operator.md` not updated by this workstream (routes/DTOs documented here; lead to merge).
3. **Hardcover token env-only** (`VUNDABAR_HARDCOVER_API_KEY`). No key in DB/UI; with-token live path not verified (no token available); missing key is diagnostic (`missing_api_key`), not counted as failure.
4. **RanobeDB default settings** still `https://ranobedb.org`; request layer normalises to `/api/v0`, but changing the default in `settings.rs` to `https://ranobedb.org/api/v0` would be cleaner (settings.rs is outside this workstream's ownership).
5. **Auto-match is a conservative subset**: admin-triggered, synchronous per-work sequential, ≤100 works per call, in-memory job snapshot (not persisted; lost on restart), no per-provider rate limit/backoff, no scheduler/scan hook, no persistent review suggestions; ambiguous/low-score results are not queued automatically; auto-apply never changes the title; auto-match sets `metadata_source` (first successful match locks the work from later sweeps until the key is cleared).
6. **No provider ping/health endpoint**, no per-provider rate governor, no `alt_titles`/synonym matching, no explicit `dj`/doujin word penalty; MangaDex has no format field (`format_hint="manga"`), OpenLibrary/Hardcover are `book`.
7. **Loose image directories** (`img_dir`) remain unsupported; `init.html` title heuristic; `<stem>-poster.jpg` sibling cover fallback not implemented.
8. **CBR/CB7 ComicInfo** needs `unrar`/`sevenz-rust2` (RAR read soft-fails when tool missing; page count becomes 0 with typed 503 on page routes).
9. **`read_works.sort_title` semantics changed** for series works (series-prefixed numeric key). External consumers that assumed `sort_title == natural_key(title)` must use `natural_key` mentally or the API ordering; `read_series.sort_title` unchanged. `apply_review_item` (manual identify approve) writes `natural_key(new_title)` to `sort_title` — an approved rename loses the series-order prefix until the next rescan (minor inconsistency; not exercised in tests beyond existing read_identify expectations, which assert `natural_key`).
10. **External cover + tag/author preservation**: once `metadata_source` is set, rescans keep admin-applied title/author/year/language/overview and do not refresh authors/tags from the file; `series_id` is not re-resolved on rescan (update path keeps the created series; changed file folder moves are not re-grouped — pre-existing scanner behaviour). Auto-match only fills missing fields, so later file-declared metadata cannot replace auto-matched values without clearing `metadata_source`.
11. **`read_formats.rs` one-line fixture change** was required because ComicInfo is now honoured (`<Title>x</Title>`); the test's CB7 fixture title is now `Seven Archive`. No other existing test changes were required.
12. **Default identify query remains series-aware** when the work has a series (`series.title`), else the cleaned title: this is required for GED (`Capítulo N` → *The Greatest Estate Developer*) and bare volume/number fallback titles; audit-observed regressions on `hells-paradise`/`overlord`/`re-zero` default clean queries were not addressed by a title-vs-series heuristic (no safe rule distinguishes them; the series title is still the higher-signal query and exact title matches score 1.0 under `match_title`). Recorded as an accepted limitation.
13. **`read/mod.rs`** gained one line (`pub mod metadata_review;`) and `metadata_api::router()` merges `metadata_review::router()`; `media.rs` gained `purge_work_content_keep_cover` used by the scanner to preserve external covers.

---

## 11. Suggested follow-ups (ordered)

1. Web UI wiring for review/locks/auto-match + provider status/ping; expose `metadata_json` provenance in admin diagnostics.
2. `docs/api.md` §7.5/§10.8 + `docs/operator.md` updates for the new routes/DTOs, Hardcover env token, auto-match semantics.
3. Provider rate-limit governor + persistent auto-match queue/scheduler (scan hook), review suggestion storage with confidence, optional `alt_titles` matching.
4. Loose image-directory library support, `<stem>-poster.jpg` cover fallback, sibling cover name variants.
5. Optional additive `ReadWorkCard` fields (`publisher`, `series_order`, `volume`, `number`, `manga`) and reading-direction handling in fixed-page readers.
