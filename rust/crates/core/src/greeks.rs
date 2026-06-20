//! Greeks engine — Black-76.
//!
//! All Greeks are **per unit of underlying, per contract** (no lot/lots scaling;
//! that happens at position aggregation). Units (matching `py_vollib` so the
//! cross-validation in §8.6 lines up):
//!   - `delta`  : dimensionless
//!   - `gamma`  : per 1.0 absolute move in F
//!   - `vega`   : per **1 vol point** (1% IV change)            [raw ÷ 100]
//!   - `theta`  : per **calendar day**                          [annual ÷ 365]
//!   - `vanna`  : ∂delta/∂σ, per vol point                      [raw ÷ 100]
//!   - `volga`  : ∂vega/∂σ, per vol point²                      [raw ÷ 10_000]
//!   - `charm`  : ∂delta/∂t, per calendar day (q = 0)           [annual ÷ 365]

use chrono::{DateTime, Utc};
use kite_types::InstrumentType;

use crate::iv_solver::solve_iv;
use crate::position::Position;
use crate::pricing::{d1_d2, std_norm_cdf, std_norm_pdf, PricingModel};
use crate::tick_store::TickStore;

/// Per-unit option Greeks.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Greeks {
    pub delta: f64,
    pub gamma: f64,
    pub vega: f64,
    pub theta: f64,
    pub vanna: f64,
    pub volga: f64,
    pub charm: f64,
}

/// Compute per-unit Greeks for one option. Returns zeros for degenerate inputs
/// (t ≤ 0, vol ≤ 0) or non-option instrument types.
pub fn compute_greeks(
    forward: f64,
    strike: f64,
    rate: f64,
    time_to_expiry: f64,
    vol: f64,
    option_type: InstrumentType,
    _model: PricingModel,
) -> Greeks {
    if !matches!(option_type, InstrumentType::Ce | InstrumentType::Pe) {
        return Greeks::default();
    }
    let Some((d1, d2)) = d1_d2(forward, strike, time_to_expiry, vol) else {
        return Greeks::default();
    };

    let t = time_to_expiry;
    let sqrt_t = t.sqrt();
    let disc = (-rate * t).exp();
    let pdf = std_norm_pdf(d1);

    let (delta, theta_annual) = match option_type {
        InstrumentType::Ce => {
            let delta = disc * std_norm_cdf(d1);
            let theta = -disc * forward * pdf * vol / (2.0 * sqrt_t)
                + rate * disc * forward * std_norm_cdf(d1)
                - rate * disc * strike * std_norm_cdf(d2);
            (delta, theta)
        }
        InstrumentType::Pe => {
            let delta = -disc * std_norm_cdf(-d1);
            let theta = -disc * forward * pdf * vol / (2.0 * sqrt_t)
                - rate * disc * forward * std_norm_cdf(-d1)
                + rate * disc * strike * std_norm_cdf(-d2);
            (delta, theta)
        }
        _ => unreachable!(),
    };

    let gamma = disc * pdf / (forward * vol * sqrt_t);
    let vega_raw = disc * forward * pdf * sqrt_t; // per 1.0 vol
    let vega = vega_raw / 100.0; // per vol point
    let theta = theta_annual / 365.0; // per calendar day
    let vanna = (-disc * pdf * d2 / vol) / 100.0; // per vol point
    let volga = (vega_raw * d1 * d2 / vol) / 10_000.0; // per vol point²
    // Charm with q = 0 (SPEC §18.2), per calendar day.
    let charm = (-disc * pdf * (2.0 * rate * t - d2 * vol * sqrt_t) / (2.0 * t * vol * sqrt_t)) / 365.0;

    Greeks {
        delta,
        gamma,
        vega,
        theta,
        vanna,
        volga,
        charm,
    }
}

/// Aggregated Greeks + MTM for a whole position (sum over legs, INR-scaled by
/// lot_size × lots × side sign).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PositionGreeks {
    pub delta: f64,
    pub gamma: f64,
    pub vega: f64,
    pub theta: f64,
    pub vanna: f64,
    pub volga: f64,
    pub charm: f64,
    /// Mark-to-market P&L vs leg entry prices.
    pub mtm: f64,
    /// Forward (future LTP) used for the computation.
    pub spot: f64,
}

/// Aggregate a position's Greeks from current ticks.
///
/// For each leg: solve IV from its current LTP off `forward`, compute per-unit
/// Greeks, and scale by `lot_size × lots × side_sign`. Legs without a tick, or
/// past expiry / with no solvable IV, contribute MTM only. `forward` is the
/// underlying's near-month future LTP (see `PositionManager::forward_token`).
pub fn compute_position_greeks(
    position: &Position,
    forward: f64,
    rate: f64,
    now: DateTime<Utc>,
    ticks: &TickStore,
) -> PositionGreeks {
    let today = now.date_naive();
    let mut agg = PositionGreeks {
        spot: forward,
        ..Default::default()
    };

    for leg in &position.legs {
        let Some(ltp) = ticks.ltp(leg.instrument_token) else {
            continue;
        };
        let qty = leg.lot_size as f64 * leg.lots as f64;
        let sign = leg.side.sign() as f64;

        // MTM is well-defined even when Greeks aren't (expiry / no IV).
        agg.mtm += sign * (ltp - leg.entry_price) * qty;

        let days = (leg.expiry - today).num_days().max(0) as f64;
        let ttm = days / 365.0;
        if ttm <= 0.0 {
            continue;
        }
        let Some(iv) = solve_iv(ltp, forward, leg.strike, rate, ttm, leg.instrument_type, PricingModel::Black76)
        else {
            continue;
        };
        let g = compute_greeks(forward, leg.strike, rate, ttm, iv, leg.instrument_type, PricingModel::Black76);
        let mult = qty * sign;
        agg.delta += g.delta * mult;
        agg.gamma += g.gamma * mult;
        agg.vega += g.vega * mult;
        agg.theta += g.theta * mult;
        agg.vanna += g.vanna * mult;
        agg.volga += g.volga * mult;
        agg.charm += g.charm * mult;
    }
    agg
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atm_call_delta_near_half_discounted() {
        // r=0, ATM: delta ≈ N(0.5·σ·√T) ≈ slightly above 0.5.
        let g = compute_greeks(100.0, 100.0, 0.0, 1.0, 0.2, InstrumentType::Ce, PricingModel::Black76);
        assert!(g.delta > 0.5 && g.delta < 0.6, "delta={}", g.delta);
        assert!(g.gamma > 0.0, "gamma={}", g.gamma);
        assert!(g.vega > 0.0, "vega={}", g.vega);
        assert!(g.theta < 0.0, "theta={}", g.theta); // long option decays
    }

    #[test]
    fn put_delta_is_negative() {
        let g = compute_greeks(100.0, 100.0, 0.0, 1.0, 0.2, InstrumentType::Pe, PricingModel::Black76);
        assert!(g.delta < 0.0 && g.delta > -1.0, "delta={}", g.delta);
    }

    #[test]
    fn call_put_gamma_and_vega_match() {
        let c = compute_greeks(105.0, 100.0, 0.05, 0.5, 0.25, InstrumentType::Ce, PricingModel::Black76);
        let p = compute_greeks(105.0, 100.0, 0.05, 0.5, 0.25, InstrumentType::Pe, PricingModel::Black76);
        assert!((c.gamma - p.gamma).abs() < 1e-12, "gamma c={} p={}", c.gamma, p.gamma);
        assert!((c.vega - p.vega).abs() < 1e-12, "vega c={} p={}", c.vega, p.vega);
    }

    #[test]
    fn vega_against_finite_difference() {
        // dPrice/dσ ≈ vega_per_point × 100  (since vega is per 1% point).
        let (f, k, r, t, vol) = (100.0, 100.0, 0.0, 1.0, 0.2);
        let g = compute_greeks(f, k, r, t, vol, InstrumentType::Ce, PricingModel::Black76);
        let h = 1e-4;
        let up = crate::pricing::price_option(f, k, r, t, vol + h, InstrumentType::Ce, PricingModel::Black76);
        let dn = crate::pricing::price_option(f, k, r, t, vol - h, InstrumentType::Ce, PricingModel::Black76);
        let fd = (up - dn) / (2.0 * h); // per 1.0 vol
        assert!((g.vega * 100.0 - fd).abs() < 1e-2, "vega·100={} fd={}", g.vega * 100.0, fd);
    }

    #[test]
    fn degenerate_inputs_are_zero() {
        let g = compute_greeks(100.0, 100.0, 0.0, 0.0, 0.2, InstrumentType::Ce, PricingModel::Black76);
        assert_eq!(g, Greeks::default());
    }
}
