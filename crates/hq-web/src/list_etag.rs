//! The ETag on the notifications list.

use axum::response::{IntoResponse, Response};

use crate::error::ApiError;
use crate::notifications_api::NotificationsResponse;

/// The list as JSON with an ETag over its bytes. A client that sends back the ETag it holds gets
/// 304 and no body while nothing changed, so a phone that polls a server HQ over mobile data
/// pays a few hundred bytes a poll instead of the whole list.
pub(crate) fn with_etag(res: &NotificationsResponse, headers: &axum::http::HeaderMap) -> Response {
    use axum::http::{StatusCode, header};
    use sha2::{Digest, Sha256};
    let body = match serde_json::to_vec(res) {
        Ok(body) => body,
        Err(e) => return ApiError::internal(e).into_response(),
    };
    let digest = Sha256::digest(&body);
    let hex: String = digest[..16].iter().map(|b| format!("{b:02x}")).collect();
    let etag = format!("\"{hex}\"");
    let held = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.split(',').any(|t| t.trim() == etag));
    if held {
        return (StatusCode::NOT_MODIFIED, [(header::ETAG, etag)]).into_response();
    }
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "application/json".to_string()),
            (header::ETAG, etag),
        ],
        body,
    )
        .into_response()
}
