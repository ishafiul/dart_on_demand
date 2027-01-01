//! One error type for every handler: `?` turns it into a status code and a
//! JSON body (`{"error": "...", "code": "not_found"}`).

use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Serialize;
use utoipa::ToSchema;

#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    #[error("{0}")]
    BadRequest(String),
    #[error("sign in first: send `Authorization: Bearer <token>` (run `dod login`)")]
    Unauthorized,
    /// The password is right, but the account takes a code too: none was
    /// sent, or a wrong one (`true`).
    #[error("{}", if *.0 { "that code isn't right, or it was used already: enter the one your authenticator app shows now, or a recovery code" } else { "enter the code from your authenticator app" })]
    TwoStep(bool),
    /// An admin requires two-step sign-in, and this account has none.
    #[error("this server requires two-step sign-in: set it up on the console's Account page first")]
    TwoStepSetup,
    #[error("{0}")]
    Forbidden(String),
    #[error("{0}")]
    NotFound(String),
    #[error("{0}")]
    Conflict(String),
    /// It was here, and someone removed it.
    #[error("{0}")]
    Gone(String),
    #[error("{0}")]
    TooLarge(String),
    /// Throttled: the message, and seconds until trying again is allowed.
    #[error("{0}")]
    TooMany(String, u64),
    /// Can't be done on this server now (no email, say); the message says why.
    #[error("{0}")]
    Unavailable(String),
    /// The bucket failed; the details are logged, not sent.
    #[error("bucket: {0}")]
    Bucket(String),
    #[error("database: {0}")]
    Db(#[from] sea_orm::DbErr),
    #[error("{0}")]
    Internal(String),
}

pub type ApiResult<T> = Result<T, ApiError>;

/// What every failed request returns.
#[derive(Serialize, ToSchema)]
pub struct ErrorBody {
    /// For people: what went wrong and what to do.
    pub error: String,
    /// For programs: `bad_request`, `unauthorized`, `two_step` (send
    /// a code too), `two_step_setup` (set it up first), `forbidden`,
    /// `not_found`, `conflict`, `gone`, `too_large`, `too_many`, `unavailable`, `internal`.
    pub code: String,
}

impl ApiError {
    fn status(&self) -> (StatusCode, &'static str) {
        match self {
            ApiError::BadRequest(_) => (StatusCode::BAD_REQUEST, "bad_request"),
            ApiError::Unauthorized => (StatusCode::UNAUTHORIZED, "unauthorized"),
            ApiError::TwoStep(_) => (StatusCode::UNAUTHORIZED, "two_step"),
            ApiError::TwoStepSetup => (StatusCode::FORBIDDEN, "two_step_setup"),
            ApiError::Forbidden(_) => (StatusCode::FORBIDDEN, "forbidden"),
            ApiError::NotFound(_) => (StatusCode::NOT_FOUND, "not_found"),
            ApiError::Conflict(_) => (StatusCode::CONFLICT, "conflict"),
            ApiError::Gone(_) => (StatusCode::GONE, "gone"),
            ApiError::TooLarge(_) => (StatusCode::PAYLOAD_TOO_LARGE, "too_large"),
            ApiError::TooMany(..) => (StatusCode::TOO_MANY_REQUESTS, "too_many"),
            ApiError::Bucket(_) | ApiError::Unavailable(_) => (StatusCode::SERVICE_UNAVAILABLE, "unavailable"),
            ApiError::Db(_) | ApiError::Internal(_) => (StatusCode::INTERNAL_SERVER_ERROR, "internal"),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code) = self.status();
        let error = match &self {
            ApiError::Bucket(_) => {
                tracing::error!("{self}");
                "the bucket is unavailable; try again shortly".to_string()
            }
            ApiError::Db(_) | ApiError::Internal(_) => {
                tracing::error!("{self}");
                "internal error".to_string()
            }
            other => other.to_string(),
        };
        let mut resp = (status, Json(ErrorBody { error, code: code.into() })).into_response();
        if let ApiError::TooMany(_, secs) = &self {
            resp.headers_mut().insert(header::RETRY_AFTER, secs.to_string().parse().unwrap());
        }
        if status == StatusCode::UNAUTHORIZED {
            resp.headers_mut().insert(header::WWW_AUTHENTICATE, "Bearer".parse().unwrap());
        }
        resp
    }
}

/// Runs blocking bucket I/O off the async threads.
pub async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> ApiResult<T> {
    tokio::task::spawn_blocking(f).await.map_err(|e| ApiError::Internal(e.to_string()))?.map_err(ApiError::Bucket)
}
