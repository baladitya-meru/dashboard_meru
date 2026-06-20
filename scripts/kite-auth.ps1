# Daily Kite auth, runnable from anywhere:
#   kite-auth                  -> prints the login URL
#   kite-auth <request_token>  -> exchanges it and writes .kite_token.json
# Always operates from the repo root so .env / token cache resolve correctly.
param([string]$RequestToken)
$ErrorActionPreference = "Stop"

$repo = Split-Path $PSScriptRoot -Parent
Push-Location $repo
try {
    if ($RequestToken) {
        cargo run --quiet --manifest-path rust\Cargo.toml --bin refresh-token -- --request-token $RequestToken
    } else {
        cargo run --quiet --manifest-path rust\Cargo.toml --bin refresh-token -- --login-url
    }
} finally {
    Pop-Location
}
