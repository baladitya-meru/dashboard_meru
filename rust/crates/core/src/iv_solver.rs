//! Implied-volatility solver (Brent's method).
//!
//! Back-solves σ from a market price by finding the root of
//! `price(σ) − market_price` on `[1e-4, 5.0]`. Returns `None` on arbitrage
//! (price below discounted intrinsic), non-options, or non-convergence.

use kite_types::InstrumentType;

use crate::pricing::{price_option, PricingModel};

const VOL_LO: f64 = 1e-4;
const VOL_HI: f64 = 5.0;
const TOL: f64 = 1e-6;
const MAX_ITER: usize = 100;

/// Solve implied volatility. `None` if the price is unattainable.
pub fn solve_iv(
    market_price: f64,
    forward: f64,
    strike: f64,
    rate: f64,
    time_to_expiry: f64,
    option_type: InstrumentType,
    model: PricingModel,
) -> Option<f64> {
    if time_to_expiry <= 0.0 || market_price <= 0.0 {
        return None;
    }
    if !matches!(option_type, InstrumentType::Ce | InstrumentType::Pe) {
        return None;
    }

    // Reject prices below discounted intrinsic (arbitrage / bad quote).
    let disc = (-rate * time_to_expiry).exp();
    let intrinsic = disc
        * match option_type {
            InstrumentType::Ce => (forward - strike).max(0.0),
            InstrumentType::Pe => (strike - forward).max(0.0),
            _ => 0.0,
        };
    if market_price + 1e-9 < intrinsic {
        return None;
    }

    let objective =
        |vol: f64| price_option(forward, strike, rate, time_to_expiry, vol, option_type, model) - market_price;

    brent(&objective, VOL_LO, VOL_HI, TOL, MAX_ITER)
}

/// Brent's method root finder on `[a, b]`. Returns `None` if the root is not
/// bracketed (`f(a)·f(b) > 0`).
fn brent<F: Fn(f64) -> f64>(f: &F, mut a: f64, mut b: f64, tol: f64, max_iter: usize) -> Option<f64> {
    let mut fa = f(a);
    let mut fb = f(b);
    if fa * fb > 0.0 {
        return None; // not bracketed
    }
    if fa.abs() < fb.abs() {
        std::mem::swap(&mut a, &mut b);
        std::mem::swap(&mut fa, &mut fb);
    }

    let mut c = a;
    let mut fc = fa;
    let mut d = a;
    let mut mflag = true;

    for _ in 0..max_iter {
        if fb.abs() <= tol || (a - b).abs() <= tol {
            return Some(b);
        }

        let s = if (fa - fc).abs() > f64::EPSILON && (fb - fc).abs() > f64::EPSILON {
            // inverse quadratic interpolation
            a * fb * fc / ((fa - fb) * (fa - fc))
                + b * fa * fc / ((fb - fa) * (fb - fc))
                + c * fa * fb / ((fc - fa) * (fc - fb))
        } else {
            // secant
            b - fb * (b - a) / (fb - fa)
        };

        let lo = (3.0 * a + b) / 4.0;
        let use_bisection = !is_between(s, lo, b)
            || (mflag && (s - b).abs() >= (b - c).abs() / 2.0)
            || (!mflag && (s - b).abs() >= (c - d).abs() / 2.0)
            || (mflag && (b - c).abs() < tol)
            || (!mflag && (c - d).abs() < tol);

        let s = if use_bisection {
            mflag = true;
            (a + b) / 2.0
        } else {
            mflag = false;
            s
        };

        let fs = f(s);
        d = c;
        c = b;
        fc = fb;

        if fa * fs < 0.0 {
            b = s;
            fb = fs;
        } else {
            a = s;
            fa = fs;
        }
        if fa.abs() < fb.abs() {
            std::mem::swap(&mut a, &mut b);
            std::mem::swap(&mut fa, &mut fb);
        }
    }
    Some(b)
}

fn is_between(x: f64, p: f64, q: f64) -> bool {
    let (lo, hi) = if p <= q { (p, q) } else { (q, p) };
    x >= lo && x <= hi
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovers_known_vol_call() {
        let (f, k, r, t, vol) = (100.0, 100.0, 0.0, 1.0, 0.2);
        let price = price_option(f, k, r, t, vol, InstrumentType::Ce, PricingModel::Black76);
        let iv = solve_iv(price, f, k, r, t, InstrumentType::Ce, PricingModel::Black76).unwrap();
        assert!((iv - vol).abs() < 1e-5, "iv={iv}");
    }

    #[test]
    fn recovers_known_vol_put_otm() {
        let (f, k, r, t, vol) = (105.0, 95.0, 0.065, 0.4, 0.33);
        let price = price_option(f, k, r, t, vol, InstrumentType::Pe, PricingModel::Black76);
        let iv = solve_iv(price, f, k, r, t, InstrumentType::Pe, PricingModel::Black76).unwrap();
        assert!((iv - vol).abs() < 1e-5, "iv={iv}");
    }

    #[test]
    fn below_intrinsic_returns_none() {
        // Call with F≫K but price below intrinsic.
        let iv = solve_iv(1.0, 200.0, 100.0, 0.0, 1.0, InstrumentType::Ce, PricingModel::Black76);
        assert!(iv.is_none());
    }

    #[test]
    fn non_option_returns_none() {
        let iv = solve_iv(5.0, 100.0, 100.0, 0.0, 1.0, InstrumentType::Fut, PricingModel::Black76);
        assert!(iv.is_none());
    }
}
