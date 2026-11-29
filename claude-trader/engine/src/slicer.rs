//! Selling in pieces (Megga: "never clip 50% at once, sell into buys"; Spyzer). A STATED RULE of the traders, not a verified result.
//!
//! When one sell would move the curve price by more than `triggerImpactPct` (price impact from the curve math), it is split into
//! chunks of at most `chunkImpactPct` each, a few seconds apart, each preferably right after a buy trade on the coin. Paper fills
//! simulate this: every chunk fills against the curve as it is when that chunk goes out (our own earlier chunks do not move the live
//! curve in paper, which is the same assumption as "the buyers refill it between pieces"). Urgent exits (a dev sell, a rug, the kill
//! switch, an update) are never split. Our sizes are small, so this rarely triggers.

use crate::curve::Curve;

/// Price impact of selling `tokens` into `curve`, in percent of the spot price (0 when nothing moves).
pub fn impact_pct(curve: &Curve, tokens: f64) -> f64 {
    let p = curve.price();
    if tokens <= 0.0 || p <= 0.0 {
        return 0.0;
    }
    ((1.0 - curve.sell(tokens).0 / (p * tokens)) * 100.0).max(0.0)
}

/// The sizes (tokens) to sell one after the other. One element (the whole amount) when the sell moves the price by no more than
/// `trigger_pct`. Otherwise equal pieces, each moving the price by at most about `chunk_pct`, and at most `max_chunks` pieces.
pub fn plan_chunks(curve: &Curve, tokens: f64, trigger_pct: f64, chunk_pct: f64, max_chunks: u32) -> Vec<f64> {
    if tokens <= 0.0 || trigger_pct <= 0.0 || chunk_pct <= 0.0 || impact_pct(curve, tokens) <= trigger_pct {
        return vec![tokens];
    }
    // the largest piece whose impact stays within chunk_pct (impact grows with size, so a bisection finds it)
    let (mut lo, mut hi) = (0.0f64, tokens);
    for _ in 0..60 {
        let mid = (lo + hi) / 2.0;
        if impact_pct(curve, mid) <= chunk_pct {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    if lo <= 0.0 {
        return vec![tokens];
    }
    let n = ((tokens / lo).ceil() as u32).clamp(2, max_chunks.max(2));
    let each = tokens / n as f64;
    vec![each; n as usize]
}

/// SOL gained by the pieces compared with one clip, both measured against the same curve: the slippage saved (can be 0).
pub fn slippage_saved_sol(curve: &Curve, chunks: &[f64]) -> f64 {
    if chunks.len() < 2 {
        return 0.0;
    }
    let total: f64 = chunks.iter().sum();
    let pieces: f64 = chunks.iter().map(|c| curve.sell(*c).0).sum();
    (pieces - curve.sell(total).0).max(0.0)
}

/// Reasons that must never wait: the position is leaving because something is wrong, not because of a target.
pub fn is_urgent(reason: &str) -> bool {
    let r = reason.to_lowercase();
    ["kill", "update", "dev-sell", "cabal", "rug", "whale", "migration", "graduation", "hard-stop", "soft-stop", "stop-at-entry", "structure-stop", "reserve-stop", "bleeder", "dying", "recheck"].iter().any(|k| r.contains(k))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn curve() -> Curve {
        // a mid-life pump.fun curve: about 60 SOL of virtual SOL, 500M tokens
        Curve { v_sol: 60.0, v_tokens: 5.0e8, real_sol: 30.0 }
    }

    #[test]
    fn a_small_sell_is_one_piece() {
        let c = curve();
        let tokens = 1.0e5; // tiny against 5e8
        assert!(impact_pct(&c, tokens) < 0.1);
        assert_eq!(plan_chunks(&c, tokens, 3.0, 1.0, 12), vec![tokens]);
    }

    #[test]
    fn a_sell_over_3_percent_impact_is_split_into_pieces_of_about_1_percent_that_add_up() {
        let c = curve();
        let tokens = 3.0e7; // about 6% of the virtual tokens
        let whole = impact_pct(&c, tokens);
        assert!(whole > 3.0, "whole sell impact {whole}");
        let parts = plan_chunks(&c, tokens, 3.0, 1.0, 12);
        assert!(parts.len() >= 3 && parts.len() <= 12, "{} pieces", parts.len());
        assert!((parts.iter().sum::<f64>() - tokens).abs() < 1e-3);
        for p in &parts {
            assert!(impact_pct(&c, *p) <= 1.2, "piece impact {}", impact_pct(&c, *p));
        }
        assert!(slippage_saved_sol(&c, &parts) > 0.0);
    }

    #[test]
    fn the_piece_count_is_capped_and_a_one_piece_plan_saves_nothing() {
        let c = curve();
        let parts = plan_chunks(&c, 1.5e8, 3.0, 1.0, 5);
        assert_eq!(parts.len(), 5);
        assert_eq!(slippage_saved_sol(&c, &[1.0e6]), 0.0);
    }

    #[test]
    fn urgent_exits_are_never_split() {
        for r in ["kill-switch", "update", "dev-sell", "cabal-dump", "slow-rug", "migration", "hard-stop"] {
            assert!(is_urgent(r), "{r}");
        }
        for r in ["take-profit-1", "trailing-stop", "max-hold", "stall", "volume-taper", "swing-trail"] {
            assert!(!is_urgent(r), "{r}");
        }
    }
}
