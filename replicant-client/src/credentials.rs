//! The per-user sync credential.

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Credentials {
    pub api_key: String,
    pub secret: String,
    pub user_id: uuid::Uuid,
    /// Signs the join. Credentials stored by 0.6 have none; the engine's configured email is used.
    #[serde(default)]
    pub email: Option<String>,
}

/// Longest api key or secret, in bytes.
const MAX_CRED_LEN: usize = 128;

/// Whether these look like credentials a server issued.
pub fn is_valid(creds: &Credentials) -> bool {
    !creds.user_id.is_nil()
        && creds.api_key.starts_with("rpa_")
        && creds.api_key.len() <= MAX_CRED_LEN
        && creds.secret.starts_with("rps_")
        && creds.secret.len() <= MAX_CRED_LEN
}
