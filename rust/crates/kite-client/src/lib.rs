//! Kite Connect client: auth, REST, WebSocket, binary parser.
//!
//! Milestone 0 implements `auth` (token refresh) and a minimal `rest` (profile).
//! `websocket` and `parser` are stubs filled in at Milestone 1.

pub mod auth;
pub mod parser;
pub mod rest;
pub mod websocket;

pub use auth::KiteAuth;
pub use rest::{KiteRest, Profile};
pub use websocket::KiteWebSocket;

/// Base URL for the Kite REST API.
pub const KITE_API_BASE: &str = "https://api.kite.trade";

/// Kite API version header value sent on every request.
pub const KITE_API_VERSION: &str = "3";
