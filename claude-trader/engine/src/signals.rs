//! Graded Scam Shield signals taken from traders' stated rules in six video transcripts (Spyzer, Setuh, TJR and Insentos). They are
//! SOURCED CLAIMS, not verified results: every threshold is the trader's own number or our reading of it. Each signal is measured on
//! every coin that reaches the end of the watch and logged (decision stage `signals`), so the learning loop and the Lab can count what
//! each one would have blocked. Only some can block; the text says which. Pure functions: no network here.
//!
//! The holder balance and funding checks need extra node calls per holder (`holder_checks.rs`, run only for a coin that reaches a
//! lane's decision point), so their inputs are optional: with no data the signal says "not measured" and never blocks (a missing
//! measurement is not a block, and the engine logs that it was missing).

use crate::config::SignalCfg;
use crate::pump::Trade;

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Signal {
    pub name: &'static str,
    /// The measured number (NaN-free: 0 when not measured).
    pub value: f64,
    pub measured: bool,
    pub flag: bool,
    pub block: bool,
    pub text: String,
}

pub struct SignalInput<'a> {
    pub trades: &'a [Trade],
    pub t0: i64,
    pub now_ms: i64,
    /// Market cap in SOL now.
    pub mcap_sol: f64,
    pub progress_pct: f64,
    pub launch_price: f64,
    /// Holders that are not the curve or a pool, biggest first, as percent of the supply.
    pub holder_pcts: Vec<f64>,
    /// SOL balance and token amount of the top holders (same order), when the extra calls were made.
    pub holder_sol: Option<Vec<f64>>,
    pub holder_tokens: Option<Vec<f64>>,
    /// First funding time (ms) of the top holders, when known.
    pub holder_funded_ms: Option<Vec<Option<i64>>>,
    /// The funder and holder checks came back clean (used by the one-way candle rule).
    pub funder_and_holders_clean: bool,
    /// Fee rate per side in percent (protocol and creator fee).
    pub fee_pct_per_side: f64,
}

fn mean_sd(v: &[f64]) -> (f64, f64) {
    if v.is_empty() {
        return (0.0, 0.0);
    }
    let m = v.iter().sum::<f64>() / v.len() as f64;
    let var = v.iter().map(|x| (x - m).powi(2)).sum::<f64>() / v.len() as f64;
    (m, var.sqrt())
}

fn cv(v: &[f64]) -> f64 {
    let (m, sd) = mean_sd(v);
    if m.abs() < 1e-12 { 0.0 } else { sd / m.abs() }
}

fn not_measured(name: &'static str, why: &str) -> Signal {
    Signal { name, value: 0.0, measured: false, flag: false, block: false, text: format!("not measured: {why}") }
}

/// Spyzer: cumulative volume against market cap.
pub fn volume_vs_mcap(c: &SignalCfg, i: &SignalInput) -> Signal {
    let vol: f64 = i.trades.iter().map(|t| t.sol).sum();
    if i.mcap_sol <= 0.0 {
        return not_measured("volume_vs_mcap", "no market cap");
    }
    let ratio = vol / i.mcap_sol;
    let young = (i.now_ms - i.t0) < c.volume_max_age_mins as i64 * 60_000;
    let low = ratio < c.volume_min_ratio;
    Signal { name: "volume_vs_mcap", value: ratio, measured: true, flag: low, block: low && young && c.block_volume, text: format!("volume {vol:.1} SOL is {ratio:.2}x the market cap of {:.1} SOL (Spyzer: under {}x on a coin under {} min old is blocked)", i.mcap_sol, c.volume_min_ratio, c.volume_max_age_mins) }
}

/// The largest group of values (as a number) whose coefficient of variation is under `max_cv`, found among runs of neighbours in the
/// sorted list (the tightest group of any size always sits in a run). Groups with a mean of zero do not count. Returns (size, its CV).
fn tightest_group(v: &[f64], max_cv: f64) -> (u32, f64) {
    let mut s: Vec<f64> = v.iter().copied().filter(|x| x.is_finite()).collect();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mut best = (0u32, 0.0);
    for k in (2..=s.len()).rev() {
        let mut min_cv = f64::MAX;
        for w in s.windows(k) {
            if w.iter().sum::<f64>() > 1e-9 {
                min_cv = min_cv.min(cv(w));
            }
        }
        if min_cv < max_cv {
            best = (k as u32, min_cv);
            break;
        }
    }
    best
}

/// Setuh: holders with near-identical wallet SOL balances (coefficient of variation under `similarityCv`), or identical token amounts.
/// Blocked when at least `similarityBlockOf` of the top `similarityTop` match. Unreadable balances are left out, never counted as a match.
pub fn holder_similarity(c: &SignalCfg, i: &SignalInput) -> Signal {
    let n = (c.similarity_top as usize).clamp(2, 5);
    let sol: Option<Vec<f64>> = i.holder_sol.as_ref().filter(|v| v.len() >= 2).map(|v| v.iter().take(n).copied().collect());
    let tok: Option<Vec<f64>> = i.holder_tokens.as_ref().filter(|v| v.len() >= 2).map(|t| t.iter().take(n).copied().collect());
    if sol.is_none() && tok.is_none() {
        return not_measured("holder_similarity", "wallet balances were not read (they are read only for a coin that reaches a lane decision)");
    }
    let (m_sol, c_v) = sol.as_ref().map(|v| tightest_group(v, c.similarity_cv)).unwrap_or((0, 0.0));
    let m_tok = tok
        .as_ref()
        .map(|t| {
            let mut s = t.clone();
            s.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            let med = s[s.len() / 2];
            t.iter().filter(|x| med > 0.0 && ((**x - med).abs() / med) < 0.01).count() as u32
        })
        .unwrap_or(0);
    let matching = m_sol.max(m_tok);
    let flag = matching >= 3;
    let known = sol.as_ref().map(|v| v.len()).unwrap_or(0);
    Signal { name: "holder_similarity", value: if m_sol >= 2 { c_v } else { 0.0 }, measured: true, flag, block: matching >= c.similarity_block_of, text: format!("{matching} of the top {n} holders have near-identical wallet balances or token amounts (balances read for {known}; Setuh: blocked at {} of 5, balances within a coefficient of variation of {})", c.similarity_block_of, c.similarity_cv) }
}

/// Setuh: top holders first funded within the same window. Needs at least 3 known funding times; unknown ones never count.
pub fn funding_cluster(c: &SignalCfg, i: &SignalInput) -> Signal {
    let Some(times) = i.holder_funded_ms.as_ref() else { return not_measured("funding_cluster", "first-funding times were not read (they are read only for a coin that reaches a lane decision)") };
    let known = times.iter().take(5).filter(|x| x.is_some()).count();
    if known < 3 {
        return not_measured("funding_cluster", &format!("first-funding time known for only {known} of the top 5 holders"));
    }
    let mut t: Vec<i64> = times.iter().take(5).filter_map(|x| *x).collect();
    t.sort();
    let w = c.funding_window_mins as i64 * 60_000;
    let best = (0..t.len()).map(|a| t.iter().filter(|x| **x >= t[a] && **x - t[a] <= w).count()).max().unwrap_or(0) as u32;
    Signal { name: "funding_cluster", value: best as f64, measured: true, flag: best >= 3, block: best >= c.funding_block_of, text: format!("{best} of the top 5 holders were first funded within {} minutes of each other ({known} funding times known; Setuh: blocked at {})", c.funding_window_mins, c.funding_block_of) }
}

/// Setuh: price at least `onewayMult` times the launch price within the first seconds with zero sells.
pub fn one_way_launch(c: &SignalCfg, i: &SignalInput) -> Signal {
    if i.launch_price <= 0.0 {
        return not_measured("one_way_launch", "no launch price");
    }
    let until = i.t0 + c.oneway_secs as i64 * 1000;
    let w: Vec<&Trade> = i.trades.iter().filter(|t| t.recv_ms <= until).collect();
    let sells = w.iter().filter(|t| !t.is_buy).count();
    let peak = w.iter().map(|t| t.price()).fold(0.0, f64::max);
    let mult = peak / i.launch_price;
    let flag = !w.is_empty() && sells == 0 && mult >= c.oneway_mult;
    Signal { name: "one_way_launch", value: mult, measured: true, flag, block: flag && !i.funder_and_holders_clean, text: format!("{mult:.1}x the launch price in the first {} s with {sells} sells (Setuh: a one-way candle is a bundle; blocked unless the funder and holder checks are clean)", c.oneway_secs) }
}

/// Spyzer: botted chart. Near-identical trade sizes, or a staircase of equal jumps with flat stretches between them.
pub fn botted_chart(c: &SignalCfg, i: &SignalInput) -> Signal {
    let mut buys: Vec<&Trade> = i.trades.iter().filter(|t| t.is_buy).collect();
    buys.sort_by_key(|t| (t.recv_ms, t.slot));
    if buys.len() < 15 {
        return not_measured("botted_chart", "fewer than 15 buys");
    }
    let sizes: Vec<f64> = buys.iter().map(|t| t.sol).collect();
    let size_cv = cv(&sizes);
    let same = size_cv < c.botted_size_cv;
    // staircase: consecutive price steps that are either flat or one of a few equal jumps
    let prices: Vec<f64> = buys.iter().map(|t| t.price()).filter(|p| *p > 0.0).collect();
    let steps: Vec<f64> = prices.windows(2).map(|w| w[1] / w[0] - 1.0).collect();
    let jumps: Vec<f64> = steps.iter().copied().filter(|s| *s > 0.002).collect();
    let flats = steps.iter().filter(|s| s.abs() <= 0.002).count();
    let stair = jumps.len() >= 4 && flats >= 4 && cv(&jumps) < 0.1;
    Signal { name: "botted_chart", value: size_cv, measured: true, flag: same || stair, block: same && stair, text: format!("trade size spread {size_cv:.2}{}{} (Spyzer: identical sizes and a staircase chart mean a botted chart; blocked when both show)", if same { ", near-identical sizes" } else { "" }, if stair { ", staircase pattern" } else { "" }) }
}

/// Spyzer: concentration of the holders that are not the curve.
pub fn concentration(c: &SignalCfg, i: &SignalInput) -> Signal {
    if i.holder_pcts.is_empty() {
        return not_measured("concentration", "no holder list");
    }
    let top1 = i.holder_pcts[0];
    let top10: f64 = i.holder_pcts.iter().take(10).sum();
    let flag = top1 > c.top1_flag_pct || top10 > c.top10_flag_pct;
    let block = top1 > c.top1_block_pct || top10 > c.top10_block_pct;
    Signal { name: "concentration", value: top1, measured: true, flag, block, text: format!("biggest holder {top1:.1}% (flag over {}%, block over {}%), top 10 together {top10:.1}% (flag over {}%, block over {}%)", c.top1_flag_pct, c.top1_block_pct, c.top10_flag_pct, c.top10_block_pct) }
}

/// TJR and Insentos (the Axiom "global fees paid" filter): fees paid by all traders, estimated from the decoded volume.
pub fn fees_paid(c: &SignalCfg, i: &SignalInput) -> Signal {
    let vol: f64 = i.trades.iter().map(|t| t.sol).sum();
    let fees = vol * i.fee_pct_per_side / 100.0;
    let required = i.progress_pct >= c.fees_required_progress_pct;
    let low = fees < c.fees_min_sol;
    Signal { name: "fees_paid", value: fees, measured: true, flag: low, block: low && required, text: format!("about {fees:.2} SOL of fees paid so far (volume {vol:.1} SOL times {}%); at least {} SOL is required at {:.0}% progress and above", i.fee_pct_per_side, c.fees_min_sol, c.fees_required_progress_pct) }
}

/// Spyzer: "an uptrend is higher highs and higher lows; it is fine to be a little late; do not catch a falling knife". The structure of
/// the 15 s candles is logged on every coin (+1 bullish, -1 bearish, 0 range or unreadable). It never blocks by itself: a lane that wants
/// it asks for "structure not bearish" at entry (SPEC 6e).
pub fn market_structure(c: &SignalCfg, i: &SignalInput) -> Signal {
    let s = crate::structure::analyze(i.trades, i.t0, c.structure_candle_secs, i.now_ms);
    if s.candles < 5 {
        return not_measured("market_structure", &format!("only {} finished {} s candles (needs 5)", s.candles, c.structure_candle_secs));
    }
    Signal { name: "market_structure", value: s.score(), measured: true, flag: s.bearish(), block: false, text: format!("{} (Spyzer: higher highs and higher lows is an uptrend; do not catch a falling knife)", s.text) }
}

pub fn evaluate(c: &SignalCfg, i: &SignalInput) -> Vec<Signal> {
    if !c.enabled {
        return vec![];
    }
    vec![volume_vs_mcap(c, i), holder_similarity(c, i), funding_cluster(c, i), one_way_launch(c, i), botted_chart(c, i), concentration(c, i), fees_paid(c, i), market_structure(c, i)]
}

/// The first blocking signal, as a short code and plain text.
pub fn first_block(sigs: &[Signal]) -> Option<(String, String)> {
    sigs.iter().find(|s| s.block).map(|s| (format!("SIGNAL_{}", s.name.to_uppercase()), s.text.clone()))
}

/// One line per coin for the decisions table, the journal and Obsidian.
pub fn detail_json(sigs: &[Signal]) -> String {
    serde_json::to_string(sigs).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: i64 = 1_800_000_000_000;

    fn tr(user: &str, buy: bool, sec: f64, price: f64, sol: f64) -> Trade {
        Trade { mint: "M".into(), user: user.into(), is_buy: buy, sol, tokens: sol / price, slot: 1000 + (sec * 2.5) as u64, signature: format!("{user}{sec}"), recv_ms: T0 + (sec * 1000.0) as i64, v_sol: price * 1e9, v_tokens: 1e9, real_sol: 10.0, ..Default::default() }
    }

    fn input(trades: &[Trade]) -> SignalInput<'_> {
        SignalInput { trades, t0: T0, now_ms: T0 + 90_000, mcap_sol: 40.0, progress_pct: 20.0, launch_price: 3.0e-8, holder_pcts: vec![2.0, 1.5, 1.2, 1.0, 0.9, 0.8, 0.7, 0.6, 0.5, 0.4], holder_sol: None, holder_tokens: None, holder_funded_ms: None, funder_and_holders_clean: false, fee_pct_per_side: 1.25 }
    }

    fn cfg() -> SignalCfg {
        SignalCfg::default()
    }

    #[test]
    fn volume_under_half_the_market_cap_blocks_a_young_coin_and_the_ratio_is_always_logged() {
        let few = vec![tr("a", true, 5.0, 3e-8, 3.0)];
        let s = volume_vs_mcap(&cfg(), &input(&few));
        assert!(s.measured && s.flag && !s.block, "logged and flagged, but the block is off by default");
        let on = SignalCfg { block_volume: true, ..cfg() };
        let s = volume_vs_mcap(&on, &input(&few));
        assert!(s.measured && s.flag && s.block && (s.value - 3.0 / 40.0).abs() < 1e-9, "{s:?}");
        let many: Vec<Trade> = (0..10).map(|i| tr(&format!("u{i}"), true, i as f64, 3e-8, 3.0)).collect();
        let s = volume_vs_mcap(&cfg(), &input(&many));
        assert!(!s.block && !s.flag && (s.value - 0.75).abs() < 1e-9);
        // an old coin is flagged but not blocked
        let mut old = input(&few);
        old.now_ms = T0 + 2 * 3_600_000;
        let s = volume_vs_mcap(&on, &old);
        assert!(s.flag && !s.block);
    }

    #[test]
    fn similar_wallet_balances_flag_and_four_of_five_block_and_no_data_never_blocks() {
        let t: Vec<Trade> = vec![];
        let mut i = input(&t);
        assert!(!holder_similarity(&cfg(), &i).measured);
        i.holder_sol = Some(vec![1.50, 1.52, 1.49, 1.51, 4.0]);
        let s = holder_similarity(&cfg(), &i);
        assert!(s.measured && s.block, "{s:?}");
        i.holder_sol = Some(vec![1.50, 1.52, 9.0, 0.3, 4.0]);
        let s = holder_similarity(&cfg(), &i);
        assert!(!s.block, "{s:?}");
        i.holder_sol = Some(vec![1.0, 7.0, 2.0, 30.0, 4.0]);
        i.holder_tokens = Some(vec![1000.0, 1000.0, 1000.0, 1000.0, 1000.0]);
        assert!(holder_similarity(&cfg(), &i).block, "identical token amounts count too");
    }

    #[test]
    fn balances_that_could_not_be_read_are_left_out_and_never_count_as_a_match() {
        let t: Vec<Trade> = vec![];
        let mut i = input(&t);
        // only 3 of the 5 balances are known and alike: 3 matches, flagged but under the block line of 4
        i.holder_sol = Some(vec![1.50, 1.52, 1.49]);
        let s = holder_similarity(&cfg(), &i);
        assert!(s.measured && s.flag && !s.block, "{s:?}");
        // 4 known and alike blocks even though the fifth was unreadable
        i.holder_sol = Some(vec![1.50, 1.52, 1.49, 1.51]);
        assert!(holder_similarity(&cfg(), &i).block);
        // all-zero balances are not a "match"
        i.holder_sol = Some(vec![0.0; 5]);
        assert!(!holder_similarity(&cfg(), &i).block);
        // the spread rule uses the coefficient of variation: 1.0 to 1.3 is spread 0.11, within 0.15, but 1.0 to 1.6 is not
        i.holder_sol = Some(vec![1.0, 1.1, 1.2, 1.3, 9.0]);
        assert!(holder_similarity(&cfg(), &i).block);
        i.holder_sol = Some(vec![1.0, 1.2, 1.4, 1.6, 9.0]);
        assert!(!holder_similarity(&cfg(), &i).block);
        // token amounts alone (no balances read) can still show identical wallets
        i.holder_sol = None;
        i.holder_tokens = Some(vec![2.0, 2.0, 2.0, 2.0, 0.5]);
        assert!(holder_similarity(&cfg(), &i).block);
    }

    #[test]
    fn fewer_than_three_known_funding_times_is_not_measured_and_never_blocks() {
        let t: Vec<Trade> = vec![];
        let mut i = input(&t);
        let h = 3_600_000i64;
        i.holder_funded_ms = Some(vec![Some(T0 - h), Some(T0 - h), None, None, None]);
        let s = funding_cluster(&cfg(), &i);
        assert!(!s.measured && !s.block && s.text.contains("only 2 of the top 5"), "{s:?}");
        i.holder_funded_ms = Some(vec![Some(T0 - h), Some(T0 - h + 1000), Some(T0 - h + 2000), None, None]);
        let s = funding_cluster(&cfg(), &i);
        assert!(s.measured && s.flag && !s.block, "3 of 5 flags, 4 are needed to block: {s:?}");
    }

    #[test]
    fn four_of_five_top_holders_funded_in_one_hour_block() {
        let t: Vec<Trade> = vec![];
        let mut i = input(&t);
        assert!(!funding_cluster(&cfg(), &i).measured);
        let h = 3_600_000i64;
        i.holder_funded_ms = Some(vec![Some(T0 - 100 * h), Some(T0 - 100 * h + 10 * 60_000), Some(T0 - 100 * h + 20 * 60_000), Some(T0 - 100 * h + 50 * 60_000), Some(T0 - 5 * h)]);
        assert!(funding_cluster(&cfg(), &i).block);
        i.holder_funded_ms = Some(vec![Some(T0 - 100 * h), Some(T0 - 80 * h), Some(T0 - 60 * h), Some(T0 - 40 * h), None]);
        let s = funding_cluster(&cfg(), &i);
        assert!(!s.block && !s.flag, "{s:?}");
    }

    #[test]
    fn a_one_way_launch_candle_blocks_unless_the_funder_and_holder_checks_are_clean() {
        let up: Vec<Trade> = (0..8).map(|k| tr(&format!("b{k}"), true, 1.0 + k as f64 * 2.0, 3e-8 * (1.0 + k as f64 * 0.2), 0.5)).collect();
        let mut i = input(&up);
        let s = one_way_launch(&cfg(), &i);
        assert!(s.flag && s.block, "{s:?}");
        i.funder_and_holders_clean = true;
        let s = one_way_launch(&cfg(), &i);
        assert!(s.flag && !s.block);
        // a sell inside the window: not one-way
        let mut with_sell = up.clone();
        with_sell.push(tr("s", false, 9.0, 3e-8 * 2.0, 0.1));
        assert!(!one_way_launch(&cfg(), &input(&with_sell)).flag);
        // a slow rise: not one-way
        let slow: Vec<Trade> = (0..8).map(|k| tr(&format!("b{k}"), true, 1.0 + k as f64 * 2.0, 3e-8 * (1.0 + k as f64 * 0.02), 0.5)).collect();
        assert!(!one_way_launch(&cfg(), &input(&slow)).flag);
    }

    #[test]
    fn a_botted_chart_has_identical_sizes_and_a_staircase_and_both_together_block() {
        // identical sizes with a staircase: equal jumps, then flat, repeated
        let mut price = 3e-8;
        let mut v = vec![];
        for k in 0..24 {
            if k % 2 == 0 {
                price *= 1.01;
            }
            v.push(tr(&format!("b{k}"), true, k as f64 * 2.0, price, 0.5));
        }
        let s = botted_chart(&cfg(), &input(&v));
        assert!(s.flag && s.block, "{s:?}");
        // varied sizes, rising unevenly: clean
        let v2: Vec<Trade> = (0..24).map(|k| tr(&format!("b{k}"), true, k as f64 * 2.0, 3e-8 * (1.0 + (k as f64 * 0.37).sin().abs() * 0.3 + k as f64 * 0.01), 0.2 + (k % 7) as f64 * 0.35)).collect();
        let s = botted_chart(&cfg(), &input(&v2));
        assert!(!s.flag && !s.block, "{s:?}");
        // identical sizes only: flagged, not blocked
        let v3: Vec<Trade> = (0..24).map(|k| tr(&format!("b{k}"), true, k as f64 * 2.0, 3e-8 * (1.0 + (k as f64 * 0.37).sin().abs() * 0.3 + k as f64 * 0.01), 0.5)).collect();
        let s = botted_chart(&cfg(), &input(&v3));
        assert!(s.flag && !s.block, "{s:?}");
        assert!(!botted_chart(&cfg(), &input(&v[..10])).measured);
    }

    #[test]
    fn concentration_flags_over_3_5_and_blocks_over_8_for_one_holder_and_20_and_35_for_the_top_10() {
        let t: Vec<Trade> = vec![];
        let mut i = input(&t);
        let s = concentration(&cfg(), &i);
        assert!(!s.flag && !s.block);
        i.holder_pcts = vec![3.6, 1.0];
        let s = concentration(&cfg(), &i);
        assert!(s.flag && !s.block);
        i.holder_pcts = vec![8.1];
        assert!(concentration(&cfg(), &i).block);
        i.holder_pcts = vec![3.0; 8];
        let s = concentration(&cfg(), &i);
        assert!(s.flag && !s.block, "24% in the top 10 flags only");
        i.holder_pcts = vec![3.4; 10];
        let s = concentration(&cfg(), &i);
        assert!(s.flag && !s.block, "34% together flags, it is under the 35% block line");
        i.holder_pcts = vec![3.6; 10];
        assert!(concentration(&cfg(), &i).block, "36% together blocks");
    }

    #[test]
    fn fees_paid_is_logged_always_and_blocks_only_near_migration() {
        let few = vec![tr("a", true, 5.0, 3e-8, 10.0)];
        let mut i = input(&few);
        let s = fees_paid(&cfg(), &i);
        assert!(s.flag && !s.block && (s.value - 0.125).abs() < 1e-9, "{s:?}");
        i.progress_pct = 85.0;
        assert!(fees_paid(&cfg(), &i).block);
        let lots = vec![tr("a", true, 5.0, 3e-8, 200.0)];
        let mut j = input(&lots);
        j.progress_pct = 90.0;
        assert!(!fees_paid(&cfg(), &j).flag, "2.5 SOL of fees passes");
    }

    #[test]
    fn evaluate_returns_every_signal_in_a_fixed_order_and_can_be_switched_off() {
        let t: Vec<Trade> = vec![];
        let i = input(&t);
        let v = evaluate(&cfg(), &i);
        assert_eq!(v.iter().map(|s| s.name).collect::<Vec<_>>(), ["volume_vs_mcap", "holder_similarity", "funding_cluster", "one_way_launch", "botted_chart", "concentration", "fees_paid", "market_structure"]);
        assert_eq!(first_block(&v), None, "nothing blocks an empty coin by default");
        let v2 = evaluate(&SignalCfg { block_volume: true, ..cfg() }, &i);
        assert_eq!(first_block(&v2).map(|b| b.0), Some("SIGNAL_VOLUME_VS_MCAP".into()));
        assert!(detail_json(&v).contains("\"volume_vs_mcap\""));
        let off = SignalCfg { enabled: false, ..cfg() };
        assert!(evaluate(&off, &i).is_empty());
    }

    #[test]
    fn market_structure_is_logged_on_every_coin_flags_a_falling_market_and_never_blocks() {
        // 12 candles of 15 s with lower highs and lower lows
        let prices = [30.0, 24.0, 28.0, 21.0, 25.0, 18.0, 22.0, 15.0, 19.0, 12.0, 16.0, 9.0];
        let down: Vec<Trade> = prices.iter().enumerate().flat_map(|(i, p)| vec![tr(&format!("u{i}"), true, i as f64 * 15.0 + 3.0, p * 1e-9, 1.0), tr(&format!("v{i}"), true, i as f64 * 15.0 + 9.0, (p - 1.0) * 1e-9, 1.0)]).collect();
        let mut inp = input(&down);
        inp.now_ms = T0 + 12 * 15_000;
        let s = market_structure(&cfg(), &inp);
        assert!(s.measured && s.flag && !s.block && s.value == -1.0, "{s:?}");
        assert!(s.text.contains("lower highs and lower lows") && s.text.contains("Spyzer"));
        // too few candles: not measured, never a block
        let few = vec![tr("a", true, 5.0, 3e-8, 1.0)];
        let mut i2 = input(&few);
        i2.now_ms = T0 + 30_000;
        let s2 = market_structure(&cfg(), &i2);
        assert!(!s2.measured && !s2.block);
        // it is part of the logged row on every coin
        assert!(evaluate(&cfg(), &inp).iter().any(|x| x.name == "market_structure"));
    }
}
