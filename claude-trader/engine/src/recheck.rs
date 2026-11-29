//! "Would I buy this now" re-check while holding (Spyzer: "the difference between what you would buy now and what you hold is what you
//! sell"). A STATED RULE of the trader, not a verified result. PAPER ONLY.
//!
//! Every `recheck.everySecs` (30 s) the trader re-runs the lane's own entry measurements on the coin at its current price and gets a
//! strength: the lowest ratio of what the coin shows now to what the lane needed to enter (1.0 = still as strong as the entry bar).
//! If the strength is under `belowPctOfThreshold` (50%) of the bar, or the 15 s structure has turned bearish, the lane sells half of what is
//! left, once per position, and logs why. A lane opts in with `laneOptions.<lane>.recheck`; it is on by default for the slow lanes
//! (graduation confirm, deep sprint and the two meta lanes).
//!
//! Pure functions. The measurement per lane family:
//! - graduation confirm: curve progress now against its entry line;
//! - deep sprint: SOL in the curve now against its lower entry line;
//! - meta beta: distinct buyers in the window against its minimum, and buys now against buys in the window before (needs to be at least equal);
//! - everything else: the momentum bars (distinct buyers in 30 s and buys over sells) of the main lane.

use crate::config::{Config, Strategies};
use crate::curve::GRADUATION_REAL_SOL;
use crate::pump::Trade;
use crate::strategies::CoinInfo;
use std::collections::HashSet;

#[derive(Debug, Clone, PartialEq)]
pub struct Check {
    /// Lowest ratio of the current measurement to the entry bar.
    pub ratio: f64,
    pub bearish: bool,
    pub note: String,
}

impl Check {
    /// Some(reason) when the coin would now fail badly.
    pub fn fails(&self, below_pct: f64) -> Option<String> {
        if self.bearish {
            return Some(format!("the 15 s structure turned bearish ({})", self.note));
        }
        if self.ratio < below_pct / 100.0 {
            return Some(format!("entry strength {:.0}% of the bar (under {:.0}%): {}", self.ratio * 100.0, below_pct, self.note));
        }
        None
    }
}

fn buyers_in(trades: &[Trade], creator: &str, from: i64, to: i64) -> u32 {
    trades.iter().filter(|t| t.is_buy && t.user != creator && t.recv_ms > from && t.recv_ms <= to).map(|t| t.user.as_str()).collect::<HashSet<_>>().len() as u32
}

fn buys_in(trades: &[Trade], creator: &str, from: i64, to: i64) -> u32 {
    trades.iter().filter(|t| t.is_buy && t.user != creator && t.recv_ms > from && t.recv_ms <= to).count() as u32
}

pub fn evaluate(cfg: &Config, st: &Strategies, style: &str, trades: &[Trade], c: &CoinInfo, now_ms: i64) -> Check {
    let base = style.strip_prefix("shadow-").unwrap_or(style);
    let last = trades.iter().filter(|t| t.recv_ms <= now_ms).max_by_key(|t| (t.slot, t.recv_ms));
    let real = last.map(|t| t.real_sol).unwrap_or(0.0);
    let bearish = crate::structure::analyze(trades, c.t0, st.structure.candle_secs, now_ms).bearish();
    let structure_text = crate::structure::analyze(trades, c.t0, st.structure.candle_secs, now_ms).text;
    let (ratio, note) = if base == st.grad_confirm.style {
        let prog = real / GRADUATION_REAL_SOL * 100.0;
        (prog / st.grad_confirm.entry_pct.max(1.0), format!("progress {prog:.0}% against the {:.0}% entry line", st.grad_confirm.entry_pct))
    } else if base == cfg.sprint.style {
        (real / cfg.sprint.real_sol_min.max(1.0), format!("{real:.0} SOL in the curve against the {:.0} SOL entry line", cfg.sprint.real_sol_min))
    } else if base == st.meta_beta.style || base == st.meta_runner_dip.style {
        let b = &st.meta_beta;
        let w = b.window_secs as i64 * 1000;
        let buyers = buyers_in(trades, c.creator, now_ms - w, now_ms);
        let (now_buys, before) = (buys_in(trades, c.creator, now_ms - w, now_ms), buys_in(trades, c.creator, now_ms - 2 * w, now_ms - w));
        let r_buyers = buyers as f64 / b.min_buyers.max(1) as f64;
        let r_rise = if before == 0 { if now_buys > 0 { 1.0 } else { 0.0 } } else { now_buys as f64 / before as f64 };
        (r_buyers.min(r_rise), format!("{buyers} buyers in {} s (needs {}), buys {now_buys} against {before} before", b.window_secs, b.min_buyers))
    } else {
        let m = &st.momentum_ref;
        let buyers = buyers_in(trades, c.creator, now_ms - 30_000, now_ms);
        let buys = trades.iter().filter(|t| t.recv_ms > now_ms - 60_000 && t.recv_ms <= now_ms && t.is_buy).count() as f64;
        let sells = trades.iter().filter(|t| t.recv_ms > now_ms - 60_000 && t.recv_ms <= now_ms && !t.is_buy).count() as f64;
        let ratio = if sells == 0.0 { buys } else { buys / sells };
        let r1 = buyers as f64 / m.entry.min_unique_buyers30s.max(1) as f64;
        let r2 = ratio / m.entry.min_buy_sell_ratio.max(0.1);
        (r1.min(r2), format!("{buyers} buyers in 30 s (needs {}), buys over sells {ratio:.1} (needs {})", m.entry.min_unique_buyers30s, m.entry.min_buy_sell_ratio))
    };
    Check { ratio, bearish, note: if bearish { structure_text } else { note } }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: i64 = 1_800_000_000_000;

    fn tr(user: &str, buy: bool, sec: f64, price: f64, real: f64) -> Trade {
        Trade { mint: "M".into(), user: user.into(), is_buy: buy, sol: 1.0, tokens: 1.0 / price, slot: 1000 + (sec * 2.5) as u64, signature: format!("{user}{sec}{buy}"), recv_ms: T0 + (sec * 1000.0) as i64, v_sol: price * 1e9, v_tokens: 1e9, real_sol: real, ..Default::default() }
    }

    fn cfg() -> Config {
        Config::from_json(include_str!("../../config.json")).unwrap()
    }

    fn info<'a>() -> CoinInfo<'a> {
        CoinInfo { t0: T0, creator: "creator", launch_price: 3e-8, ..Default::default() }
    }

    #[test]
    fn graduation_confirm_is_judged_by_progress_against_its_entry_line() {
        let c = cfg();
        let st = &c.strategies;
        let healthy: Vec<Trade> = (0..40).map(|i| tr(&format!("w{i}"), true, i as f64, 3e-8 + i as f64 * 1e-9, 50.0)).collect();
        let k = evaluate(&c, st, "grad-confirm", &healthy, &info(), T0 + 40_000);
        assert!(k.ratio > 0.9, "{k:?}");
        let fallen: Vec<Trade> = (0..40).map(|i| tr(&format!("w{i}"), true, i as f64, 3e-8 + i as f64 * 1e-9, 20.0)).collect();
        let k = evaluate(&c, st, "grad-confirm", &fallen, &info(), T0 + 40_000);
        assert!(k.ratio < 0.5, "{k:?}");
        assert!(k.fails(st.recheck.below_pct_of_threshold).is_some());
    }

    #[test]
    fn a_meta_beta_with_buyers_drying_up_fails_and_one_with_rising_buys_does_not() {
        let c = cfg();
        let st = &c.strategies;
        // 8 buyers in the last 60 s, 5 in the 60 s before
        let mut good: Vec<Trade> = vec![];
        for i in 0..5 {
            good.push(tr(&format!("a{i}"), true, 10.0 + i as f64, 3e-8, 10.0));
        }
        for i in 0..8 {
            good.push(tr(&format!("b{i}"), true, 70.0 + i as f64 * 3.0, 3e-8, 10.0));
        }
        let now = T0 + 120_000;
        let k = evaluate(&c, st, "meta-beta", &good, &info(), now);
        assert!(k.fails(50.0).is_none() || k.bearish, "{k:?}");
        assert!(k.ratio >= 1.0, "{k:?}");
        // nobody is buying any more
        let dead: Vec<Trade> = good.iter().take(5).cloned().collect();
        let k = evaluate(&c, st, "meta-beta", &dead, &info(), now);
        assert!(k.ratio < 0.5, "{k:?}");
    }

    #[test]
    fn a_bearish_structure_fails_whatever_the_strength() {
        let c = cfg();
        let st = &c.strategies;
        // buyers still arriving but the price steps down in lower highs and lower lows
        let prices = [30.0, 24.0, 28.0, 21.0, 25.0, 18.0, 22.0, 15.0, 19.0, 12.0, 16.0, 9.0];
        let tr2: Vec<Trade> = prices.iter().enumerate().flat_map(|(i, p)| vec![tr(&format!("u{i}"), true, i as f64 * 15.0 + 3.0, p * 1e-9, 50.0), tr(&format!("v{i}"), true, i as f64 * 15.0 + 9.0, (p - 1.0) * 1e-9, 50.0)]).collect();
        let k = evaluate(&c, st, "grad-confirm", &tr2, &info(), T0 + 12 * 15_000);
        assert!(k.bearish, "{k:?}");
        assert!(k.fails(50.0).unwrap().contains("bearish"));
    }
}
