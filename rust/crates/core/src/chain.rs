//! Option chain registry + snapshot builder.
//!
//! STUB — implemented in Milestone 3.5. Will hold the set of subscribed chain
//! instruments grouped by (underlying, expiry), the forward + India VIX tokens,
//! and day-open OI/IV baselines, and produce `option_chain_snapshot` +
//! `chain_header_snapshot` rows on the snapshot interval.
//!
//! Planned surface (do not rely on yet):
//!   ChainRegistry::load(cfg, db) -> Self
//!   fn all_tokens(&self) -> Vec<u64>                 // WS subscribe (Full mode)
//!   fn forward_and_vix_tokens(&self) -> Vec<u64>     // WS subscribe (Quote)
//!   fn slices(&self) -> Vec<(String, NaiveDate)>
