//! XML-preserving SVG sanitizer for Read resources (security critical).
//!
//! A dedicated quick-xml event parser/serializer — not an HTML round-trip — so
//! canonical camelCase SVG element and attribute names (`viewBox`,
//! `preserveAspectRatio`, `clipPath`, `linearGradient`, `radialGradient`,
//! `stdDeviation`, `gradientUnits`, `patternUnits`, ...) survive unchanged.
//! The sanitizer strips `<script>`, `<style>`, `<foreignObject>`, animation
//! elements, `on*` event handlers, `javascript:`/`data:` URLs, non-local
//! `url(...)` paint references and every `href`/`xlink:href` that is not an
//! internal `#fragment` (internal `xlink:href` is rewritten to plain `href`).
//! It fails closed on malformed XML or a non-`<svg>` root.

use std::borrow::Cow;

use quick_xml::Reader;
use quick_xml::events::{BytesEnd, BytesStart, Event};

/// Why an SVG resource could not be sanitized (fail closed: the caller must
/// not serve the raw bytes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SvgError {
    /// The document is not well-formed XML or has no `<svg>` root.
    Malformed(String),
    /// The document exceeds the sanitizer's size budget.
    TooLarge,
}

impl std::fmt::Display for SvgError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Malformed(detail) => write!(f, "invalid SVG document: {detail}"),
            Self::TooLarge => write!(f, "SVG document too large"),
        }
    }
}

/// Maximum SVG input size accepted by the sanitizer (16 MiB).
pub const MAX_SVG_BYTES: usize = 16 * 1024 * 1024;

const SVG_NS: &str = "http://www.w3.org/2000/svg";

/// Canonicalize an SVG element name (lowercase lookup) to its safe canonical
/// spelling. `None` means the element (and its subtree) is dropped.
fn canonical_element(raw: &str) -> Option<&'static str> {
    let local = raw.rsplit(':').next().unwrap_or(raw).to_ascii_lowercase();
    Some(match local.as_str() {
        "svg" => "svg",
        "g" => "g",
        "defs" => "defs",
        "title" => "title",
        "desc" => "desc",
        "rect" => "rect",
        "circle" => "circle",
        "ellipse" => "ellipse",
        "line" => "line",
        "polyline" => "polyline",
        "polygon" => "polygon",
        "path" => "path",
        "text" => "text",
        "tspan" => "tspan",
        "textpath" => "textPath",
        "image" => "image",
        "use" => "use",
        "a" => "a",
        "lineargradient" => "linearGradient",
        "radialgradient" => "radialGradient",
        "stop" => "stop",
        "clippath" => "clipPath",
        "mask" => "mask",
        "pattern" => "pattern",
        "symbol" => "symbol",
        "marker" => "marker",
        "filter" => "filter",
        "fegaussianblur" => "feGaussianBlur",
        "feoffset" => "feOffset",
        "feblend" => "feBlend",
        "fecolormatrix" => "feColorMatrix",
        "fecomposite" => "feComposite",
        "femerge" => "feMerge",
        "femergenode" => "feMergeNode",
        "feflood" => "feFlood",
        "fedropshadow" => "feDropShadow",
        "feturbulence" => "feTurbulence",
        "fedisplacementmap" => "feDisplacementMap",
        "femorphology" => "feMorphology",
        "fecomponenttransfer" => "feComponentTransfer",
        "fefuncr" => "feFuncR",
        "fefuncg" => "feFuncG",
        "fefuncb" => "feFuncB",
        "fefunca" => "feFuncA",
        "feimage" => "feImage",
        "fetile" => "feTile",
        "feconvolvematrix" => "feConvolveMatrix",
        "fediffuselighting" => "feDiffuseLighting",
        "fespecularlighting" => "feSpecularLighting",
        "fedistantlight" => "feDistantLight",
        "fepointlight" => "fePointLight",
        "fespotlight" => "feSpotLight",
        _ => return None,
    })
}

/// Canonicalize a safe SVG attribute name (lowercase lookup) to its canonical
/// camelCase spelling. `None` means the attribute is dropped.
fn canonical_attr(raw: &str) -> Option<&'static str> {
    let lower = raw.to_ascii_lowercase();
    Some(match lower.as_str() {
        "id" => "id",
        "class" => "class",
        "width" => "width",
        "height" => "height",
        "viewbox" => "viewBox",
        "preserveaspectratio" => "preserveAspectRatio",
        "version" => "version",
        "role" => "role",
        "aria-label" => "aria-label",
        "aria-labelledby" => "aria-labelledby",
        "aria-hidden" => "aria-hidden",
        "focusable" => "focusable",
        "lang" => "lang",
        "xml:space" => "xml:space",
        "xml:lang" => "xml:lang",
        // Presentation attributes
        "fill" => "fill",
        "fill-opacity" => "fill-opacity",
        "fill-rule" => "fill-rule",
        "stroke" => "stroke",
        "stroke-width" => "stroke-width",
        "stroke-opacity" => "stroke-opacity",
        "stroke-linecap" => "stroke-linecap",
        "stroke-linejoin" => "stroke-linejoin",
        "stroke-dasharray" => "stroke-dasharray",
        "stroke-dashoffset" => "stroke-dashoffset",
        "stroke-miterlimit" => "stroke-miterlimit",
        "opacity" => "opacity",
        "color" => "color",
        "display" => "display",
        "visibility" => "visibility",
        "transform" => "transform",
        "transform-origin" => "transform-origin",
        "vector-effect" => "vector-effect",
        "paint-order" => "paint-order",
        "shape-rendering" => "shape-rendering",
        "color-interpolation" => "color-interpolation",
        "color-interpolation-filters" => "color-interpolation-filters",
        "image-rendering" => "image-rendering",
        "text-rendering" => "text-rendering",
        "color-rendering" => "color-rendering",
        "overflow" => "overflow",
        "clip-path" => "clip-path",
        "clip-rule" => "clip-rule",
        "mask" => "mask",
        "filter" => "filter",
        "marker-start" => "marker-start",
        "marker-mid" => "marker-mid",
        "marker-end" => "marker-end",
        "font-family" => "font-family",
        "font-size" => "font-size",
        "font-weight" => "font-weight",
        "font-style" => "font-style",
        "font-variant" => "font-variant",
        "text-anchor" => "text-anchor",
        "text-decoration" => "text-decoration",
        "dominant-baseline" => "dominant-baseline",
        "alignment-baseline" => "alignment-baseline",
        "letter-spacing" => "letter-spacing",
        "word-spacing" => "word-spacing",
        "writing-mode" => "writing-mode",
        "direction" => "direction",
        "unicode-bidi" => "unicode-bidi",
        "mix-blend-mode" => "mix-blend-mode",
        "isolation" => "isolation",
        "stop-color" => "stop-color",
        "stop-opacity" => "stop-opacity",
        "flood-color" => "flood-color",
        "flood-opacity" => "flood-opacity",
        "lighting-color" => "lighting-color",
        // Geometry
        "x" => "x",
        "y" => "y",
        "x1" => "x1",
        "y1" => "y1",
        "x2" => "x2",
        "y2" => "y2",
        "cx" => "cx",
        "cy" => "cy",
        "r" => "r",
        "rx" => "rx",
        "ry" => "ry",
        "fx" => "fx",
        "fy" => "fy",
        "fr" => "fr",
        "d" => "d",
        "points" => "points",
        "pathlength" => "pathLength",
        "dx" => "dx",
        "dy" => "dy",
        "rotate" => "rotate",
        "textlength" => "textLength",
        "lengthadjust" => "lengthAdjust",
        "startoffset" => "startOffset",
        "method" => "method",
        "spacing" => "spacing",
        "side" => "side",
        // Gradients, patterns, clipping, masks, markers, filters
        "gradientunits" => "gradientUnits",
        "gradienttransform" => "gradientTransform",
        "spreadmethod" => "spreadMethod",
        "offset" => "offset",
        "patternunits" => "patternUnits",
        "patterncontentunits" => "patternContentUnits",
        "patterntransform" => "patternTransform",
        "clippathunits" => "clipPathUnits",
        "maskunits" => "maskUnits",
        "maskcontentunits" => "maskContentUnits",
        "markerunits" => "markerUnits",
        "refx" => "refX",
        "refy" => "refY",
        "markerwidth" => "markerWidth",
        "markerheight" => "markerHeight",
        "orient" => "orient",
        "filterunits" => "filterUnits",
        "primitiveunits" => "primitiveUnits",
        "stddeviation" => "stdDeviation",
        "in" => "in",
        "in2" => "in2",
        "result" => "result",
        "mode" => "mode",
        "operator" => "operator",
        "k1" => "k1",
        "k2" => "k2",
        "k3" => "k3",
        "k4" => "k4",
        "values" => "values",
        "type" => "type",
        "tablevalues" => "tableValues",
        "slope" => "slope",
        "intercept" => "intercept",
        "amplitude" => "amplitude",
        "exponent" => "exponent",
        "basefrequency" => "baseFrequency",
        "numoctaves" => "numOctaves",
        "seed" => "seed",
        "stitchtiles" => "stitchTiles",
        "scale" => "scale",
        "xchannelselector" => "xChannelSelector",
        "ychannelselector" => "yChannelSelector",
        "radius" => "radius",
        "preservealpha" => "preserveAlpha",
        "targetx" => "targetX",
        "targety" => "targetY",
        "edgemode" => "edgeMode",
        "kernelmatrix" => "kernelMatrix",
        "order" => "order",
        "divisor" => "divisor",
        "bias" => "bias",
        "kernelunitlength" => "kernelUnitLength",
        "surfacescale" => "surfaceScale",
        "diffuseconstant" => "diffuseConstant",
        "specularconstant" => "specularConstant",
        "specularexponent" => "specularExponent",
        "azimuth" => "azimuth",
        "elevation" => "elevation",
        "pointsatx" => "pointsAtX",
        "pointsaty" => "pointsAtY",
        "pointsatz" => "pointsAtZ",
        "limitingconeangle" => "limitingConeAngle",
        _ => return None,
    })
}

/// Presentation attributes whose values may contain `url(...)` references and
/// must therefore be validated as local-only.
const URL_PRESENTATION_ATTRS: &[&str] = &[
    "fill",
    "stroke",
    "color",
    "clip-path",
    "mask",
    "filter",
    "marker-start",
    "marker-mid",
    "marker-end",
    "stop-color",
    "flood-color",
    "lighting-color",
    "cursor",
];

fn contains_dangerous_scheme(lower: &str) -> bool {
    lower.contains("javascript:")
        || lower.contains("vbscript:")
        || lower.contains("data:")
        || lower.contains("expression(")
}

/// Every `url(...)` must reference a local `#fragment`.
fn url_references_are_local(lower: &str) -> bool {
    let bytes = lower.as_bytes();
    let mut index = 0;
    while let Some(found) = lower[index..].find("url(") {
        let mut i = index + found + 4;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let quote = if i < bytes.len() && (bytes[i] == b'\'' || bytes[i] == b'"') {
            let q = bytes[i];
            i += 1;
            Some(q)
        } else {
            None
        };
        if i >= bytes.len() || bytes[i] != b'#' {
            return false;
        }
        i += 1;
        let fragment_start = i;
        while i < bytes.len() && bytes[i] != b')' && Some(bytes[i]) != quote {
            i += 1;
        }
        if i == fragment_start {
            return false;
        }
        if let Some(q) = quote {
            if i >= bytes.len() || bytes[i] != q {
                return false;
            }
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b')' {
            return false;
        }
        index = i + 1;
    }
    true
}

fn svg_attr_value(canonical: &str, value: &str) -> Option<String> {
    let trimmed = value.trim();
    let lower = trimmed.to_ascii_lowercase();
    if contains_dangerous_scheme(&lower) {
        return None;
    }
    if canonical == "href" {
        // Internal fragments only.
        if trimmed.len() <= 1 || !trimmed.starts_with('#') {
            return None;
        }
        if trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return None;
        }
        return Some(trimmed.to_owned());
    }
    if URL_PRESENTATION_ATTRS.contains(&canonical) && !url_references_are_local(&lower) {
        return None;
    }
    if lower.contains("://") && URL_PRESENTATION_ATTRS.contains(&canonical) {
        return None;
    }
    Some(trimmed.to_owned())
}

fn push_xml_attr(out: &mut String, name: &str, value: &str) {
    out.push(' ');
    out.push_str(name);
    out.push_str("=\"");
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c if c.is_control() && !matches!(c, '\t' | '\n' | '\r') => {}
            c => out.push(c),
        }
    }
    out.push('"');
}

fn push_xml_text(out: &mut String, text: &str) {
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            c if c.is_control() && !matches!(c, '\t' | '\n' | '\r') => {}
            c => out.push(c),
        }
    }
}

fn attr_unescape(raw: &str) -> String {
    quick_xml::escape::unescape(raw)
        .map(Cow::into_owned)
        .unwrap_or_else(|_| raw.to_owned())
}

fn resolve_reference(name: &str) -> Option<char> {
    match name {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some(' '),
        _ => {
            if let Some(hex) = name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
                u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
            } else if let Some(dec) = name.strip_prefix('#') {
                dec.parse::<u32>().ok().and_then(char::from_u32)
            } else {
                None
            }
        }
    }
}

/// Collect the sanitized attributes for an element. `root` allows `xmlns` and
/// `xmlns:xlink` declarations. Returns the serialized attribute string and
/// whether an explicit default `xmlns` was present.
fn sanitize_svg_attrs(element: &BytesStart<'_>, root: bool) -> Result<(String, bool), SvgError> {
    let mut out = String::new();
    let mut has_xmlns = false;
    for attr in element.attributes() {
        let attr = attr.map_err(|err| SvgError::Malformed(err.to_string()))?;
        let raw_name = attr.key.as_ref();
        let raw_value = attr_unescape(&attr.value);
        let lower_name = raw_name.to_ascii_lowercase();
        if lower_name.starts_with("on") || lower_name == "style" || lower_name == "src" {
            continue;
        }
        if lower_name == "xmlns" {
            if root {
                has_xmlns = true;
                push_xml_attr(&mut out, "xmlns", namespace_value(&raw_value));
            }
            continue;
        }
        if lower_name == "xmlns:xlink" {
            if root {
                push_xml_attr(&mut out, "xmlns:xlink", &raw_value);
            }
            continue;
        }
        let canonical = if lower_name == "href" || lower_name == "xlink:href" {
            "href"
        } else {
            match canonical_attr(raw_name) {
                Some(name) => name,
                None => continue,
            }
        };
        if let Some(value) = svg_attr_value(canonical, &raw_value) {
            push_xml_attr(&mut out, canonical, &value);
        }
    }
    Ok((out, has_xmlns))
}

/// Value used for the root `xmlns` attribute when the input declared one.
fn namespace_value(value: &str) -> &str {
    if value.is_empty() { SVG_NS } else { value }
}

fn element_local_name(element: &BytesStart<'_>) -> String {
    element.local_name().as_ref().to_owned()
}

fn end_local_name(end: &BytesEnd<'_>) -> String {
    end.local_name().as_ref().to_owned()
}

/// Sanitize an SVG document and return a well-formed `image/svg+xml` string.
///
/// Preserves canonical camelCase SVG names (`viewBox`, `preserveAspectRatio`,
/// `clipPath`, `linearGradient`, `radialGradient`, `stdDeviation`,
/// `gradientUnits`, `patternUnits`, ...), drops executable content, external
/// references and event handlers. Fails closed with [`SvgError`] on malformed
/// XML or a non-`<svg>` root.
pub fn sanitize_svg(input: &str) -> Result<String, SvgError> {
    if input.len() > MAX_SVG_BYTES {
        return Err(SvgError::TooLarge);
    }
    let mut reader = Reader::from_str(input);
    let mut out = String::with_capacity(input.len().min(64 * 1024) + 64);
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    let mut stack: Vec<&'static str> = Vec::new();
    let mut skip_depth: usize = 0;
    let mut root_seen = false;
    let mut root_closed = false;

    let malformed = |detail: &str| SvgError::Malformed(detail.to_owned());

    loop {
        let event = reader
            .read_event()
            .map_err(|err| SvgError::Malformed(err.to_string()))?;
        match event {
            Event::Start(element) => {
                if root_closed {
                    return Err(malformed("multiple root elements"));
                }
                if skip_depth > 0 {
                    skip_depth += 1;
                    continue;
                }
                let raw_name = element_local_name(&element);
                let Some(canonical) = canonical_element(&raw_name) else {
                    skip_depth = 1;
                    continue;
                };
                let is_root = !root_seen;
                if is_root && canonical != "svg" {
                    return Err(malformed("root element must be <svg>"));
                }
                if !is_root && stack.is_empty() {
                    return Err(malformed("multiple root elements"));
                }
                let (attrs, has_xmlns) = sanitize_svg_attrs(&element, is_root)?;
                out.push('<');
                out.push_str(canonical);
                out.push_str(&attrs);
                if is_root {
                    if !has_xmlns {
                        push_xml_attr(&mut out, "xmlns", SVG_NS);
                    }
                    root_seen = true;
                }
                out.push('>');
                stack.push(canonical);
            }
            Event::Empty(element) => {
                if root_closed {
                    return Err(malformed("multiple root elements"));
                }
                if skip_depth > 0 {
                    continue;
                }
                let raw_name = element_local_name(&element);
                let Some(canonical) = canonical_element(&raw_name) else {
                    continue;
                };
                let is_root = !root_seen;
                if is_root {
                    if canonical != "svg" {
                        return Err(malformed("root element must be <svg>"));
                    }
                } else if stack.is_empty() {
                    return Err(malformed("multiple root elements"));
                }
                let (attrs, has_xmlns) = sanitize_svg_attrs(&element, is_root)?;
                out.push('<');
                out.push_str(canonical);
                out.push_str(&attrs);
                if is_root {
                    if !has_xmlns {
                        push_xml_attr(&mut out, "xmlns", SVG_NS);
                    }
                    root_seen = true;
                    root_closed = true;
                }
                out.push_str("/>");
            }
            Event::End(end) => {
                if skip_depth > 0 {
                    skip_depth -= 1;
                    continue;
                }
                let raw_name = end_local_name(&end);
                let Some(canonical) = canonical_element(&raw_name) else {
                    continue;
                };
                let Some(expected) = stack.pop() else {
                    continue;
                };
                if expected != canonical {
                    return Err(malformed("mismatched closing tag"));
                }
                out.push_str("</");
                out.push_str(expected);
                out.push('>');
                if expected == "svg" {
                    root_closed = true;
                }
            }
            Event::Text(text) => {
                if skip_depth > 0 || stack.is_empty() {
                    continue;
                }
                let content = text.xml10_content();
                push_xml_text(&mut out, &content);
            }
            Event::CData(data) => {
                if skip_depth > 0 || stack.is_empty() {
                    continue;
                }
                let content = data.xml10_content();
                push_xml_text(&mut out, &content);
            }
            Event::GeneralRef(reference) => {
                if skip_depth > 0 || stack.is_empty() {
                    continue;
                }
                let name = reference.xml10_content();
                if let Some(ch) = resolve_reference(&name) {
                    let mut buffer = [0u8; 4];
                    push_xml_text(&mut out, ch.encode_utf8(&mut buffer));
                }
            }
            Event::Decl(_) | Event::Comment(_) | Event::PI(_) | Event::DocType(_) => {}
            Event::Eof => break,
        }
    }
    if !root_seen {
        return Err(malformed("missing <svg> root"));
    }
    if !root_closed || !stack.is_empty() {
        return Err(malformed("unclosed elements"));
    }
    Ok(out)
}

/// Sanitize raw SVG bytes (UTF-8; invalid sequences are replaced before
/// parsing, so malformed input fails closed rather than leaking bytes).
pub fn sanitize_svg_bytes(bytes: &[u8]) -> Result<String, SvgError> {
    if bytes.len() > MAX_SVG_BYTES {
        return Err(SvgError::TooLarge);
    }
    let text = String::from_utf8_lossy(bytes);
    sanitize_svg(text.trim_start_matches('\u{feff}'))
}
