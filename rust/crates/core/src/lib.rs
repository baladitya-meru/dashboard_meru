//! Hot-path core: tick store, IV solver, Greeks, pricing, positions, option chain.
//!
//!
//! Milestone 0 ships the [`tick_store`] (real) plus typed stubs for the compute
//! modules, which are implemented in their milestones:
//!   - `pricing` / `iv_solver` / `greeks` → Milestone 3
//!   - `position` (PositionManager) → Milestone 2
//!   - `chain` (ChainRegistry + snapshot builder) → Milestone 3.5

pub mod chain;
pub mod greeks;
pub mod iv_solver;
pub mod position;
pub mod pricing;
pub mod tick_store;

pub use greeks::{compute_greeks, compute_position_greeks, Greeks, PositionGreeks};
pub use position::{Position, PositionManager, Side};
pub use tick_store::TickStore;
