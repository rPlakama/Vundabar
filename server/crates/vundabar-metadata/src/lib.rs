//! `vundabar-metadata`: shared SSRF-safe HTTP client, local NFO/artwork
//! pipeline, external metadata providers + matching engine for Vundabar.
//!
//! `http_safe` is the single egress chokepoint for untrusted external fetches
//! (metadata providers, cover art, AO3). `nfo`, `artwork`, `watch_providers`
//! (Watch agent) and `read_providers`, `matcher` (Read agent) build on it.

pub mod artwork;
pub mod governor;
pub mod http_safe;
pub mod matcher;
pub mod music_providers;
pub mod nfo;
pub mod read_providers;
pub mod text;
pub mod watch_hygiene;
pub mod watch_providers;
pub mod watch_providers_extra;

pub use http_safe::{
    FetchedResponse, HttpError, HttpPolicy, MAX_IMAGE_BYTES, MAX_TEXT_BYTES, SafeHttpClient,
    authority_of, base_mime, canonical_raster_mime, client_for_provider,
    client_for_provider_with_timeout, is_public_ip, is_raster_image_mime, sniff_image_mime,
};
pub use text::{encode_query, percent_encode, strip_html_to_text};
