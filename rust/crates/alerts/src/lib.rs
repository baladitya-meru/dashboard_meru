//! Alert engine.
//!
//! Milestone 0 ships the severity/category enums; the rule trait, registry,
//! dedup, and concrete rules arrive in Milestone 4.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlertSeverity {
    Yellow,
    Orange,
    Red,
    Black,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlertCategory {
    Greeks,
    Pnl,
    Position,
    Market,
    Operational,
}

/// A fired alert (subset; full payload/IDs added in M4).
#[derive(Debug, Clone)]
pub struct AlertFired {
    pub rule: String,
    pub severity: AlertSeverity,
    pub category: AlertCategory,
    pub message: String,
}

// TODO(M4): trait AlertRule { name, category, severity, check(&AlertContext) -> Option<AlertFired> }
//   + AlertEngine { rules, db_pool, notifier, dedup_window }.
