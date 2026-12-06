//! A build without sockets: the host makes the enrollment requests itself and passes the result to
//! `replicant_set_credentials`.

use crate::credentials::Credentials;

#[derive(Debug, thiserror::Error)]
pub enum EnrollError {
    #[error("invalid or expired token")]
    InvalidToken,
    #[error("enrollment request failed: {0}")]
    Http(String),
    #[error("enrollment response invalid or incomplete")]
    InvalidResponse,
    #[error("insecure base_url")]
    InsecureUrl,
    #[error("base_url must be an origin: a scheme, host and optional port")]
    NotAnOrigin,
}

pub async fn request(_base_url: &str, _email: &str) -> Result<(), EnrollError> {
    Err(not_here())
}

pub async fn claim(
    _base_url: &str,
    _email: &str,
    _token: &str,
) -> Result<Credentials, EnrollError> {
    Err(not_here())
}

fn not_here() -> EnrollError {
    EnrollError::Http("this build has no HTTP client".into())
}
