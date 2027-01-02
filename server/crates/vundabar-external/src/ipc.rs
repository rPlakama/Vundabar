//! Typed IPC client connecting `vundabar-external` to `vundabar-internal`.

use std::path::PathBuf;
use std::time::Duration;

use axum::Json;
use axum::body::Body;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use futures_util::stream;
use tokio::net::UnixStream;
use vundabar_bridge_proto::{
    ExternalEnvelope, ExternalError, ExternalRequest, FrameError, RpcResponse,
    read_control_frame_timeout, read_stream_chunk, write_control_frame_timeout,
};

use crate::http::error_response;

/// Stateless client talking exclusively over `ext.sock`.
#[derive(Debug, Clone)]
pub struct BridgeClient {
    ext_socket: PathBuf,
    rpc_timeout: Duration,
}

impl BridgeClient {
    #[must_use]
    pub fn new(ext_socket: PathBuf, rpc_timeout_secs: u64) -> Self {
        Self {
            ext_socket,
            rpc_timeout: Duration::from_secs(rpc_timeout_secs),
        }
    }

    async fn exchange(
        &self,
        bearer_token: Option<String>,
        request: ExternalRequest,
    ) -> Result<(UnixStream, RpcResponse), ExternalError> {
        let mut stream =
            tokio::time::timeout(self.rpc_timeout, UnixStream::connect(&self.ext_socket))
                .await
                .map_err(|_| ExternalError::service_unavailable("bridge connect timeout"))?
                .map_err(|_| ExternalError::service_unavailable("bridge unavailable"))?;

        let env = ExternalEnvelope {
            bearer_token,
            request,
        };
        write_control_frame_timeout(&mut stream, &env, self.rpc_timeout)
            .await
            .map_err(|err| match err {
                FrameError::Timeout => ExternalError::service_unavailable("bridge write timeout"),
                _ => ExternalError::service_unavailable("bridge write failed"),
            })?;

        let resp: RpcResponse = read_control_frame_timeout(&mut stream, self.rpc_timeout)
            .await
            .map_err(|err| match err {
                FrameError::Timeout => {
                    ExternalError::service_unavailable("bridge response timeout")
                }
                _ => ExternalError::service_unavailable("bridge response failed"),
            })?;
        Ok((stream, resp))
    }

    /// Execute a JSON RPC call returning the raw envelope or error.
    pub async fn call_json_raw(
        &self,
        bearer_token: Option<String>,
        request: ExternalRequest,
    ) -> Result<vundabar_bridge_proto::ExternalJsonResponse, ExternalError> {
        let (_stream, resp) = self.exchange(bearer_token, request).await?;
        match resp {
            RpcResponse::Json(j) => Ok(j),
            RpcResponse::Error(err) => Err(err),
            RpcResponse::StreamStart(_) => {
                Err(ExternalError::internal("unexpected stream response"))
            }
        }
    }

    /// Execute a JSON RPC call.
    pub async fn call_json(
        &self,
        bearer_token: Option<String>,
        request: ExternalRequest,
    ) -> Response {
        let (_stream, resp) = match self.exchange(bearer_token, request).await {
            Ok(pair) => pair,
            Err(err) => return error_response(&err),
        };
        match resp {
            RpcResponse::Json(j) => {
                let status = StatusCode::from_u16(j.status).unwrap_or(StatusCode::OK);
                (status, Json(j.body)).into_response()
            }
            RpcResponse::Error(err) => error_response(&err),
            RpcResponse::StreamStart(_) => {
                error_response(&ExternalError::internal("unexpected stream response"))
            }
        }
    }

    /// Execute a streaming binary RPC call with zero RAM buffering.
    pub async fn call_stream(
        &self,
        bearer_token: Option<String>,
        request: ExternalRequest,
    ) -> Response {
        let (stream, resp) = match self.exchange(bearer_token, request).await {
            Ok(pair) => pair,
            Err(err) => return error_response(&err),
        };
        let hdr = match resp {
            RpcResponse::StreamStart(h) => h,
            RpcResponse::Error(err) => return error_response(&err),
            RpcResponse::Json(j) => {
                let status = StatusCode::from_u16(j.status).unwrap_or(StatusCode::OK);
                return (status, Json(j.body)).into_response();
            }
        };

        let status = StatusCode::from_u16(hdr.status).unwrap_or(StatusCode::OK);
        let byte_stream = stream::unfold(stream, |mut sock| async move {
            match tokio::time::timeout(Duration::from_secs(300), read_stream_chunk(&mut sock)).await
            {
                Ok(Ok(Some(chunk))) => {
                    Some((Ok::<Bytes, std::io::Error>(Bytes::from(chunk)), sock))
                }
                _ => None,
            }
        });
        let mut response = Response::new(Body::from_stream(byte_stream));
        *response.status_mut() = status;
        let headers = response.headers_mut();
        if let Ok(val) = HeaderValue::from_str(&hdr.content_type) {
            headers.insert(header::CONTENT_TYPE, val);
        }
        if let Some(len) = hdr.content_length
            && let Ok(val) = HeaderValue::from_str(&len.to_string())
        {
            headers.insert(header::CONTENT_LENGTH, val);
        }
        if let Some(range) = hdr.content_range
            && let Ok(val) = HeaderValue::from_str(&range)
        {
            headers.insert(header::CONTENT_RANGE, val);
        }
        if hdr.accept_ranges {
            headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
        }
        if let Some(etag) = hdr.etag
            && let Ok(val) = HeaderValue::from_str(&etag)
        {
            headers.insert(header::ETAG, val);
        }
        if let Some(cc) = hdr.cache_control
            && let Ok(val) = HeaderValue::from_str(&cc)
        {
            headers.insert(header::CACHE_CONTROL, val);
        }
        response
    }
}
