//! Option pricing models.
//!
//! We price with **Black-76** off the forward `F` for all our instruments
//! (NSE index options, MCX commodity options). Black-Scholes for dividend-paying
//! stock options is the *same* formula with `F = S·e^((r−q)T)` supplied by the
//! caller, so both `PricingModel` variants route through the forward formula.

use kite_types::InstrumentType;
use statrs::distribution::{ContinuousCDF, Normal};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PricingModel {
    /// Spot-based, dividend-yielding equities (caller supplies F = S·e^((r−q)T)).
    BlackScholes,
    /// Futures-based: NSE index options, MCX commodities.
    Black76,
}

const INV_SQRT_2PI: f64 = 0.398_942_280_401_432_7;

/// Standard normal PDF φ(x).
pub(crate) fn std_norm_pdf(x: f64) -> f64 {
    INV_SQRT_2PI * (-0.5 * x * x).exp()
}

/// Standard normal CDF N(x).
pub fn std_norm_cdf(x: f64) -> f64 {
    // statrs uses erfc internally — accurate across the tails.
    Normal::new(0.0, 1.0).expect("standard normal is valid").cdf(x)
}

/// `(d1, d2)` for Black-76. `None` if inputs are degenerate (t ≤ 0 or vol ≤ 0).
pub fn d1_d2(forward: f64, strike: f64, t: f64, vol: f64) -> Option<(f64, f64)> {
    if forward <= 0.0 || strike <= 0.0 || t <= 0.0 || vol <= 0.0 {
        return None;
    }
    let sqrt_t = t.sqrt();
    let d1 = ((forward / strike).ln() + 0.5 * vol * vol * t) / (vol * sqrt_t);
    let d2 = d1 - vol * sqrt_t;
    Some((d1, d2))
}

/// Price one option contract (per unit of underlying), Black-76.
///
/// `_model` is accepted for API symmetry; both variants use the forward formula
/// (see module docs). At/after expiry (`t ≤ 0`) or zero vol, returns the
/// discounted intrinsic value.
pub fn price_option(
    forward: f64,
    strike: f64,
    rate: f64,
    time_to_expiry: f64,
    vol: f64,
    option_type: InstrumentType,
    _model: PricingModel,
) -> f64 {
    let disc = (-rate * time_to_expiry).exp();

    let intrinsic = match option_type {
        InstrumentType::Ce => (forward - strike).max(0.0),
        InstrumentType::Pe => (strike - forward).max(0.0),
        _ => 0.0,
    };

    let Some((d1, d2)) = d1_d2(forward, strike, time_to_expiry, vol) else {
        return disc * intrinsic;
    };

    match option_type {
        InstrumentType::Ce => disc * (forward * std_norm_cdf(d1) - strike * std_norm_cdf(d2)),
        InstrumentType::Pe => disc * (strike * std_norm_cdf(-d2) - forward * std_norm_cdf(-d1)),
        _ => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const R: f64 = 0.0;

    #[test]
    fn atm_call_reference_value() {
        // F=K=100, r=0, T=1, vol=0.2 → ~7.9656 (standard Black-76 ATM value).
        let c = price_option(100.0, 100.0, R, 1.0, 0.2, InstrumentType::Ce, PricingModel::Black76);
        assert!((c - 7.9656).abs() < 1e-3, "got {c}");
    }

    #[test]
    fn put_call_parity_holds() {
        // C − P = e^{−rT}·(F − K)
        let (f, k, r, t, vol) = (105.0, 100.0, 0.065, 0.5, 0.25);
        let c = price_option(f, k, r, t, vol, InstrumentType::Ce, PricingModel::Black76);
        let p = price_option(f, k, r, t, vol, InstrumentType::Pe, PricingModel::Black76);
        let parity = (-r * t).exp() * (f - k);
        assert!((c - p - parity).abs() < 1e-9, "C−P={} parity={}", c - p, parity);
    }

    #[test]
    fn zero_vol_is_discounted_intrinsic() {
        let c = price_option(110.0, 100.0, 0.05, 1.0, 0.0, InstrumentType::Ce, PricingModel::Black76);
        assert!((c - (-0.05f64).exp() * 10.0).abs() < 1e-9, "got {c}");
    }

    #[test]
    fn non_option_prices_zero() {
        let v = price_option(100.0, 100.0, R, 1.0, 0.2, InstrumentType::Fut, PricingModel::Black76);
        assert_eq!(v, 0.0);
    }
}
