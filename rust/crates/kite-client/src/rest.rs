//! Kite REST client.
//!
//! Milestone 0 implements only `profile()` (the hello-world verification).
//! `instruments`, `quote`, `historical_data`, `margins`, `positions` arrive in
//! later milestones, along with a 3 req/sec token-bucket rate limiter.

use std::sync::Arc;

use anyhow::{bail, Context, Result};
use serde::Deserialize;

use crate::auth::KiteAuth;
use crate::{KITE_API_BASE, KITE_API_VERSION};

/// Minimal Kite REST client.
pub struct KiteRest {
    http: reqwest::Client,
    auth: Arc<KiteAuth>,
    // TODO(M2+): rate_limiter: RateLimiter (3 req/sec token bucket)
}

impl KiteRest {
    pub fn new(auth: Arc<KiteAuth>) -> Self {
        Self {
            http: reqwest::Client::new(),
            auth,
        }
    }

    /// `Authorization: token api_key:access_token` header value.
    async fn auth_header(&self) -> Result<String> {
        let token = self
            .auth
            .current_token()
            .await
            .context("no access token; run `cargo run --bin refresh-token` first")?;
        Ok(format!("token {}:{}", self.auth.api_key(), token))
    }

    /// Fetch the logged-in user's profile (`GET /user/profile`).
    pub async fn profile(&self) -> Result<Profile> {
        let resp = self
            .http
            .get(format!("{KITE_API_BASE}/user/profile"))
            .header("X-Kite-Version", KITE_API_VERSION)
            .header("Authorization", self.auth_header().await?)
            .send()
            .await
            .context("user/profile request failed")?;

        let body: ProfileResponse = resp
            .json()
            .await
            .context("failed to decode user/profile response")?;

        if body.status != "success" {
            bail!(
                "Kite profile fetch failed: {}",
                body.message.unwrap_or_else(|| "unknown error".into())
            );
        }
        body.data.context("user/profile response missing data")
    }
}

/// Subset of the Kite user profile.
#[derive(Debug, Clone, Deserialize)]
pub struct Profile {
    pub user_id: String,
    pub user_name: String,
    #[serde(default)]
    pub email: String,
    #[serde(default)]
    pub broker: String,
}

#[derive(Deserialize)]
struct ProfileResponse {
    status: String,
    data: Option<Profile>,
    message: Option<String>,
}
