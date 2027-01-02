//! Subsonic / OpenSubsonic edge routes (`/rest/{endpoint}`, including `.view`
//! aliases and `POST application/x-www-form-urlencoded` per `formPost`).
//!
//! Translates every allowlisted Subsonic request into closed IPC frames
//! (`ExternalRequest::Subsonic` / `ExternalRequest::SubsonicStream`) sent to
//! `vundabar-internal` over `ext.sock`. Never talks directly to the core server
//! over TCP and never forwards raw credentials inside the RPC `params` map.

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::Router;
use axum::extract::{Path, Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::Response;
use axum::routing::get;
use serde_json::{Value, json};
use vundabar_bridge_proto::{
    ExternalError, ExternalRequest, hex_decode_utf8, is_subsonic_json_endpoint,
    is_subsonic_stream_endpoint, is_valid_bearer_token_format, looks_like_md5_token,
    normalize_subsonic_endpoint, parse_single_byte_range, parse_subsonic_urlencoded,
    subsonic_envelope_to_xml,
};

use crate::EdgeState;

const SUBSONIC_VERSION: &str = "1.16.1";

pub fn router() -> Router<Arc<EdgeState>> {
    Router::new().route(
        "/rest/{endpoint}",
        get(handle_subsonic)
            .post(handle_subsonic)
            .head(handle_subsonic),
    )
}

fn parse_urlencoded_into(map: &mut BTreeMap<String, String>, input: &str) {
    parse_subsonic_urlencoded(input, |key, value| {
        if matches!(key.as_str(), "id" | "albumId" | "artistId")
            && let Some(existing) = map.get_mut(&key)
            && !existing.is_empty()
            && !value.is_empty()
        {
            existing.push(',');
            existing.push_str(&value);
            return;
        }
        map.insert(key, value);
    });
}

fn format_response(body: &Value, xml: bool) -> Response {
    if xml {
        let rendered = subsonic_envelope_to_xml(body);
        let mut resp = Response::new(axum::body::Body::from(rendered));
        *resp.status_mut() = StatusCode::OK;
        resp.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/xml; charset=utf-8"),
        );
        return resp;
    }
    let bytes = serde_json::to_vec(body).unwrap_or_else(|_| {
        b"{\"subsonic-response\":{\"status\":\"failed\",\"version\":\"1.16.1\",\"openSubsonic\":true,\"error\":{\"code\":0,\"message\":\"serialization failure\"}}}".to_vec()
    });
    let mut resp = Response::new(axum::body::Body::from(bytes));
    *resp.status_mut() = StatusCode::OK;
    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    resp
}

fn subsonic_err_response(code: u32, message: &str, xml: bool) -> Response {
    let body = json!({
        "subsonic-response": {
            "status": "failed",
            "version": SUBSONIC_VERSION,
            "type": "vundabar",
            "openSubsonic": true,
            "error": { "code": code, "message": message },
        }
    });
    format_response(&body, xml)
}

fn map_bridge_error(err: &ExternalError, xml: bool) -> Response {
    let (code, msg) = match err.status {
        401 => (40, "Wrong username or password"),
        403 => (50, err.message.as_str()),
        404 => (70, err.message.as_str()),
        _ => (0, err.message.as_str()),
    };
    subsonic_err_response(code, msg, xml)
}

enum ExtractedAuth {
    Token(String),
    TokenUnsupported,
    Missing,
}

fn extract_auth_and_strip_params(
    headers: &HeaderMap,
    params: &mut BTreeMap<String, String>,
) -> ExtractedAuth {
    let api_key = params.remove("apiKey").or_else(|| params.remove("apikey"));
    let password = params.remove("p");
    let token_param = params.remove("t");
    let _salt = params.remove("s");

    if let Some(raw) = headers.get(header::AUTHORIZATION)
        && let Ok(text) = raw.to_str()
        && let Some(tok) = text
            .strip_prefix("Bearer ")
            .or_else(|| text.strip_prefix("bearer "))
    {
        let trimmed = tok.trim();
        if is_valid_bearer_token_format(trimmed) {
            return ExtractedAuth::Token(trimmed.to_owned());
        }
        return ExtractedAuth::Missing;
    }

    if let Some(k) = api_key {
        let trimmed = k.trim();
        if is_valid_bearer_token_format(trimmed) {
            return ExtractedAuth::Token(trimmed.to_owned());
        }
        return ExtractedAuth::Missing;
    }

    if let Some(p) = password {
        let decoded = match p.trim().strip_prefix("enc:") {
            Some(hex) => hex_decode_utf8(hex).unwrap_or_default(),
            None => p.trim().to_owned(),
        };
        if is_valid_bearer_token_format(&decoded) {
            return ExtractedAuth::Token(decoded);
        }
        return ExtractedAuth::Missing;
    }

    if let Some(t) = token_param {
        let trimmed = t.trim();
        if looks_like_md5_token(trimmed) {
            return ExtractedAuth::TokenUnsupported;
        }
        if is_valid_bearer_token_format(trimmed) {
            return ExtractedAuth::Token(trimmed.to_owned());
        }
        return ExtractedAuth::Missing;
    }

    ExtractedAuth::Missing
}

async fn handle_subsonic(
    State(state): State<Arc<EdgeState>>,
    Path(raw_endpoint): Path<String>,
    req: Request,
) -> Response {
    let method = req.method().clone();
    let headers = req.headers().clone();
    let query_str = req.uri().query().unwrap_or_default().to_owned();
    let is_form = method == Method::POST
        && headers
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|ct| {
                ct.to_ascii_lowercase()
                    .starts_with("application/x-www-form-urlencoded")
            });

    let mut params = BTreeMap::new();
    if is_form
        && let Ok(bytes) = axum::body::to_bytes(req.into_body(), 64 * 1024).await
        && let Ok(text) = std::str::from_utf8(&bytes)
    {
        parse_urlencoded_into(&mut params, text);
    }
    if !query_str.is_empty() {
        parse_urlencoded_into(&mut params, &query_str);
    }

    let xml = params
        .get("f")
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("xml"));
    let endpoint = normalize_subsonic_endpoint(&raw_endpoint).to_owned();

    if !is_subsonic_json_endpoint(&endpoint) && !is_subsonic_stream_endpoint(&endpoint) {
        return subsonic_err_response(70, "Endpoint not found", xml);
    }

    let bearer = if endpoint == "getOpenSubsonicExtensions" {
        let _ = extract_auth_and_strip_params(&headers, &mut params);
        None
    } else {
        match extract_auth_and_strip_params(&headers, &mut params) {
            ExtractedAuth::Token(t) => Some(t),
            ExtractedAuth::TokenUnsupported => {
                return subsonic_err_response(
                    41,
                    "Subsonic token auth is not supported; set a Vundabar API key as apiKey or password",
                    xml,
                );
            }
            ExtractedAuth::Missing => {
                return subsonic_err_response(40, "Wrong username or password", xml);
            }
        }
    };

    if is_subsonic_stream_endpoint(&endpoint) {
        let Some(id) = params
            .get("id")
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
        else {
            return subsonic_err_response(0, "missing id", xml);
        };
        let range = headers
            .get(header::RANGE)
            .and_then(|v| v.to_str().ok())
            .and_then(|r| parse_single_byte_range(r).ok());
        let format = params
            .get("format")
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        let max_bit_rate = params
            .get("maxBitRate")
            .and_then(|s| s.trim().parse::<u32>().ok())
            .filter(|&k| k > 0);
        return state
            .bridge
            .call_stream(
                bearer,
                ExternalRequest::SubsonicStream {
                    endpoint,
                    id,
                    range,
                    head_only: method == Method::HEAD,
                    format,
                    max_bit_rate,
                },
            )
            .await;
    }

    match state
        .bridge
        .call_json_raw(bearer, ExternalRequest::Subsonic { endpoint, params })
        .await
    {
        Ok(resp) => format_response(&resp.body, xml),
        Err(err) => map_bridge_error(&err, xml),
    }
}
