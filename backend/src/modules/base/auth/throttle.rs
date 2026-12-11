//! Sign-in throttling: wrong passwords are counted per e-mail and per client address, and past the
//! limit sign-in answers `429` until the window ends.
//!
//! Both counters matter. The per-e-mail one stops guessing against one account from many
//! addresses; the per-address one stops one address trying many accounts. Only wrong passwords
//! count, so a user who signs in correctly is never slowed down by their own logins. A limiter that
//! cannot be reached lets the request through (see `core::ratelimit`).

use std::sync::Arc;

use sha2::{Digest, Sha256};

use crate::core::error::{ApiError, ApiResult};
use crate::core::ratelimit::RateLimiter;
use crate::core::state::AppState;
use crate::modules::base::auth::codes;

pub struct LoginThrottle {
    limiter: Arc<dyn RateLimiter>,
    per_identity: u32,
    per_ip: u32,
    window_secs: u64,
}

/// The e-mail, lower-cased and hashed, so Redis keys never hold an address.
fn identity_key(email: &str) -> String {
    let digest = Sha256::digest(email.trim().to_lowercase().as_bytes());
    let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("login:id:{}", &hex[..32])
}

/// `None` when the address is unknown: counting every unknown caller together would let one
/// of them lock out all the others.
fn ip_key(ip: &str) -> Option<String> {
    (ip != "unknown").then(|| format!("login:ip:{ip}"))
}

impl LoginThrottle {
    pub fn new(state: &AppState) -> Self {
        LoginThrottle {
            limiter: state.limiter.clone(),
            per_identity: state.config.login_max_failures_per_identity,
            per_ip: state.config.login_max_failures_per_ip,
            window_secs: state.config.login_failure_window_secs,
        }
    }

    /// `429` when this e-mail or this address has used up its failures.
    pub async fn check(&self, email: &str, ip: &str) -> ApiResult<()> {
        let mut keys = vec![(identity_key(email), self.per_identity)];
        keys.extend(ip_key(ip).map(|key| (key, self.per_ip)));
        for (key, max) in keys {
            if max == 0 {
                continue;
            }
            if let Some(window) = self.limiter.peek(&key).await {
                if window.count >= max {
                    return Err(ApiError::too_many_requests(
                        "Too many failed sign-in attempts. Try again later.",
                    )
                    .with_code(codes::TOO_MANY_ATTEMPTS)
                    .with_retry_after(window.resets_in_secs.max(1)));
                }
            }
        }
        Ok(())
    }

    /// One wrong password, against the e-mail and the address.
    pub async fn record_failure(&self, email: &str, ip: &str) {
        self.limiter
            .hit(&identity_key(email), self.window_secs)
            .await;
        if let Some(key) = ip_key(ip) {
            self.limiter.hit(&key, self.window_secs).await;
        }
    }
}
