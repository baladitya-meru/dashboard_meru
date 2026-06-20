//! Kite authentication / daily token model.
//!
//! Kite access tokens expire daily at ~6 AM IST. Phase 1 has no automation: the
//! operator pastes the `request_token` each morning and the `refresh-token` CLI
//! calls [`KiteAuth::generate_session`].

use std::sync::Arc;

use anyhow::{bail, Context, Result};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::sync::RwLock;

use crate::{KITE_API_BASE, KITE_API_VERSION};

/// Holds Kite credentials and the current (in-memory) access token.
#[derive(Clone)]
pub struct KiteAuth {
    api_key: String,
    api_secret: String,
    access_token: Arc<RwLock<Option<String>>>,
    token_expiry: Arc<RwLock<Option<DateTime<Utc>>>>,
    http: reqwest::Client,
}

impl KiteAuth {
    pub fn new(api_key: String, api_secret: String) -> Self {
        Self {
            api_key,
            api_secret,
            access_token: Arc::new(RwLock::new(None)),
            token_expiry: Arc::new(RwLock::new(None)),
            http: reqwest::Client::new(),
        }
    }

    /// Build from `KITE_API_KEY` / `KITE_API_SECRET` (and optional `KITE_ACCESS_TOKEN`).
    pub fn from_env() -> Result<Self> {
        let api_key = std::env::var("KITE_API_KEY").context("KITE_API_KEY not set")?;
        let api_secret = std::env::var("KITE_API_SECRET").context("KITE_API_SECRET not set")?;
        let auth = Self::new(api_key, api_secret);
        if let Ok(token) = std::env::var("KITE_ACCESS_TOKEN") {
            if !token.is_empty() {
                // Best-effort seed; non-async context so use try_write.
                if let Ok(mut guard) = auth.access_token.try_write() {
                    *guard = Some(token);
                }
            }
        }
        Ok(auth)
    }

    pub fn api_key(&self) -> &str {
        &self.api_key
    }

    /// The Kite login URL the operator opens to obtain a `request_token`.
    pub fn login_url(&self) -> String {
        format!(
            "https://kite.zerodha.com/connect/login?v=3&api_key={}",
            self.api_key
        )
    }

    /// Exchange a `request_token` for an `access_token`.
    ///
    /// `checksum = SHA256(api_key + request_token + api_secret)`.
    pub async fn generate_session(&self, request_token: &str) -> Result<String> {
        let checksum = {
            let mut hasher = Sha256::new();
            hasher.update(self.api_key.as_bytes());
            hasher.update(request_token.as_bytes());
            hasher.update(self.api_secret.as_bytes());
            hex::encode(hasher.finalize())
        };

        let params = [
            ("api_key", self.api_key.as_str()),
            ("request_token", request_token),
            ("checksum", checksum.as_str()),
        ];

        let resp = self
            .http
            .post(format!("{KITE_API_BASE}/session/token"))
            .header("X-Kite-Version", KITE_API_VERSION)
            .form(&params)
            .send()
            .await
            .context("session/token request failed")?;

        let body: SessionResponse = resp
            .json()
            .await
            .context("failed to decode session/token response")?;

        if body.status != "success" {
            bail!(
                "Kite session failed: {}",
                body.message.unwrap_or_else(|| "unknown error".into())
            );
        }
        let token = body
            .data
            .context("session/token response missing data")?
            .access_token;

        self.set_token(token.clone()).await;
        Ok(token)
    }

    /// The current access token, if one has been set.
    pub async fn current_token(&self) -> Option<String> {
        self.access_token.read().await.clone()
    }

    /// Set the access token (e.g. after refresh or loading from cache).
    pub async fn set_token(&self, token: String) {
        *self.access_token.write().await = Some(token);
        // Tokens are valid until ~6 AM IST next day; record a coarse expiry.
        *self.token_expiry.write().await = Some(Utc::now() + chrono::Duration::hours(18));
    }

    /// Drop the current token (e.g. on 403).
    pub async fn invalidate(&self) {
        *self.access_token.write().await = None;
        *self.token_expiry.write().await = None;
    }
}

#[derive(Deserialize)]
struct SessionResponse {
    status: String,
    data: Option<SessionData>,
    message: Option<String>,
}

#[derive(Deserialize)]
struct SessionData {
    access_token: String,
}
