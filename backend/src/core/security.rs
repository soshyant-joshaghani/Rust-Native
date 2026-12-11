//! Passwords (bcrypt) and access tokens (HS256 JWT).
//!
//! A token carries the user's **security stamp**: a random value stored on the user row that is
//! replaced whenever the password changes or the account is deactivated. The API compares the two
//! on every request, so a stolen token stops working at once instead of at its expiry.
//!
//! The signing key is not `SECRET_KEY` itself but an HKDF-SHA256 subkey of it, so the same secret
//! can serve another purpose later without one key signing two different things.

use std::sync::OnceLock;

use chrono::Utc;
use hkdf::Hkdf;
use jsonwebtoken::{decode, encode, Algorithm, DecodingKey, EncodingKey, Header, Validation};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use uuid::Uuid;

/// The `aud` claim: a token minted for something else is not an access token of this API.
pub const AUDIENCE: &str = "foxg-api";

/// HKDF `info` for the access-token key. Change the suffix to invalidate every token at once.
const TOKEN_KEY_INFO: &[u8] = b"foxg/access-token/v1";

#[derive(Debug, Serialize, Deserialize)]
struct Claims {
    sub: String,
    exp: i64,
    aud: String,
    /// The user's `security_stamp` when the token was issued.
    stamp: String,
}

/// What a valid token says: who, and which stamp that person had.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenIdentity {
    pub subject: String,
    pub stamp: String,
}

/// A new random security stamp.
pub fn new_security_stamp() -> String {
    Uuid::new_v4().simple().to_string()
}

/// The 32-byte HS256 key derived from `SECRET_KEY`.
fn signing_key(secret: &str) -> [u8; 32] {
    let mut key = [0u8; 32];
    Hkdf::<Sha256>::new(None, secret.as_bytes())
        .expand(TOKEN_KEY_INFO, &mut key)
        .expect("32 bytes is a valid HKDF-SHA256 output length");
    key
}

/// bcrypt only looks at the first 72 bytes.
fn prepare(password: &str) -> Vec<u8> {
    let bytes = password.as_bytes();
    let end = bytes.len().min(72);
    bytes[..end].to_vec()
}

/// Produces `$2b$...` hashes.
pub fn hash_password(password: &str, cost: u32) -> Result<String, String> {
    bcrypt::hash(prepare(password), cost).map_err(|e| e.to_string())
}

/// `false` for a wrong password, and also for an empty or malformed hash: a row without a usable
/// hash can never sign in, and never makes this panic.
pub fn verify_password(password: &str, hashed: &str) -> bool {
    if hashed.is_empty() {
        return false;
    }
    bcrypt::verify(prepare(password), hashed).unwrap_or(false)
}

/// A real hash of a password nobody knows, at the configured cost. Verifying against it costs the
/// same as verifying against a user's hash, so an unknown e-mail takes as long to refuse as a
/// known one with a wrong password.
pub fn dummy_hash(cost: u32) -> &'static str {
    static HASH: OnceLock<String> = OnceLock::new();
    HASH.get_or_init(|| hash_password(&Uuid::new_v4().to_string(), cost).unwrap_or_default())
}

pub fn create_access_token(
    subject: &str,
    stamp: &str,
    secret: &str,
    expires_minutes: i64,
) -> Result<String, String> {
    create_token_with_exp(
        subject,
        stamp,
        secret,
        Utc::now().timestamp() + expires_minutes * 60,
    )
}

/// Explicit expiry (unix seconds); used by tests for expired tokens.
pub fn create_token_with_exp(
    subject: &str,
    stamp: &str,
    secret: &str,
    exp: i64,
) -> Result<String, String> {
    let claims = Claims {
        sub: subject.to_string(),
        exp,
        aud: AUDIENCE.to_string(),
        stamp: stamp.to_string(),
    };
    encode(
        &Header::new(Algorithm::HS256),
        &claims,
        &EncodingKey::from_secret(&signing_key(secret)),
    )
    .map_err(|e| e.to_string())
}

/// The identity inside a valid, unexpired HS256 token made for this API.
pub fn decode_access_token(token: &str, secret: &str) -> Result<TokenIdentity, String> {
    let mut validation = Validation::new(Algorithm::HS256);
    validation.leeway = 0;
    validation.set_audience(&[AUDIENCE]);
    validation.set_required_spec_claims(&["exp", "aud", "sub"]);
    decode::<Claims>(
        token,
        &DecodingKey::from_secret(&signing_key(secret)),
        &validation,
    )
    .map(|data| TokenIdentity {
        subject: data.claims.sub,
        stamp: data.claims.stamp,
    })
    .map_err(|e| e.to_string())
}
