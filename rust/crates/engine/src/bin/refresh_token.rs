//! Daily Kite access-token refresh CLI.
//!
//! Usage:
//!   cargo run --bin refresh-token -- --request-token XXXXXXXX
//!
//! Obtain the request_token by opening the login URL (printed with --login-url)
//! and copying it from the redirect. Writes the token to the local cache file
//! (KITE_TOKEN_CACHE, default .kite_token.json) and verifies it by fetching the
//! user profile.

use std::sync::Arc;

use anyhow::Result;
use clap::Parser;
use kite_client::{KiteAuth, KiteRest};

#[derive(Parser, Debug)]
#[command(about = "Refresh the Kite Connect access token (daily)")]
struct Args {
    /// The request_token from the Kite login redirect.
    #[arg(long)]
    request_token: Option<String>,

    /// Print the Kite login URL and exit.
    #[arg(long)]
    login_url: bool,
}

#[tokio::main]
async fn main() -> Result<()> {
    dotenvy::dotenv().ok();
    tracing_subscriber::fmt().with_target(false).init();

    let args = Args::parse();
    let auth = Arc::new(KiteAuth::from_env()?);

    if args.login_url {
        println!("{}", auth.login_url());
        return Ok(());
    }

    let request_token = match args.request_token {
        Some(t) => t,
        None => {
            eprintln!("error: --request-token is required (or use --login-url to get one)");
            eprintln!("login URL: {}", auth.login_url());
            std::process::exit(2);
        }
    };

    let token = auth.generate_session(&request_token).await?;

    // Cache token locally so other tools / the engine can pick it up.
    let cache_path =
        std::env::var("KITE_TOKEN_CACHE").unwrap_or_else(|_| ".kite_token.json".to_string());
    let cache = serde_json::json!({
        "access_token": token,
        "generated_at": chrono::Utc::now().to_rfc3339(),
    });
    std::fs::write(&cache_path, serde_json::to_string_pretty(&cache)?)?;

    // Verify by fetching the profile (hello-world over REST).
    let rest = KiteRest::new(auth.clone());
    let profile = rest.profile().await?;

    println!("✓ Access token refreshed and cached to {cache_path}");
    println!(
        "  Authenticated as {} ({}) — valid until ~6 AM IST tomorrow.",
        profile.user_name, profile.user_id
    );
    Ok(())
}
