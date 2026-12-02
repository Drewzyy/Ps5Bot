//! Token Picker: observation-window scoring (SPEC 6 `observation` + `entry`).
//!
//! Score 0-100 from five parts, each at full weight once its config threshold is met and proportional below:
//!   buy/sell ratio 25, unique buyers 25, price change 20, rising volume slope 15, distinct wallets (holders proxy) 15.
//! The weights are Claude's starting values (tuned in paper mode). A token is "picked" only if the score reaches
//! `observation.minScore` AND every entry gate holds.

use crate::config::Config;
use crate::pump::Trade;
use std::collections::HashSet;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Observation {
    pub age_secs: f64,
    pub buys: u32,
    pub sells: u32,
    pub unique_buyers: u32,
    pub buyers_30s: u32,
    pub wallets: u32,
    pub ratio: f64,
    pub price_change_pct: f64,
    pub curve_sol: f64,
    pub mcap_sol: f64,
    pub buys_first_half: u32,
    pub buys_second_half: u32,
    /// Creator sales in the window as % of total supply.
    pub dev_sold_pct: f64,
    /// Creator sales as % of what the creator held (launch buy plus buys in the window). 100 if they sold with nothing known to sell.
    pub dev_sold_pct_of_holding: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Scored {
    pub score: f64,
    pub parts: Vec<(&'static str, f64)>,
    /// Entry gates that failed (plain language). Empty = all gates hold.
    pub gates: Vec<String>,
    pub picked: bool,
}

/// Summarise the trades seen for one token. `launch_price` and `launch_curve_sol` come from the create message.
pub fn observe(trades: &[Trade], creator: &str, creator_initial_tokens: f64, launch_price: f64, launch_real_sol: f64, age_secs: f64, now_ms: i64) -> Observation {
    let buys: Vec<&Trade> = trades.iter().filter(|t| t.is_buy).collect();
    let sells: Vec<&Trade> = trades.iter().filter(|t| !t.is_buy).collect();
    // The creator's own buys are not demand: they never count as a unique buyer or a wallet (they still count as buys and sells).
    let uniq: HashSet<&str> = buys.iter().filter(|t| t.user != creator).map(|t| t.user.as_str()).collect();
    let b30: HashSet<&str> = buys.iter().filter(|t| t.user != creator && now_ms - t.recv_ms <= 30_000).map(|t| t.user.as_str()).collect();
    let wallets: HashSet<&str> = trades.iter().filter(|t| t.user != creator).map(|t| t.user.as_str()).collect();
    let half = now_ms - (age_secs * 500.0) as i64; // midpoint of the observed window
    let first = buys.iter().filter(|t| t.recv_ms < half).count() as u32;
    let second = buys.iter().filter(|t| t.recv_ms >= half).count() as u32;
    let last = trades.iter().max_by_key(|t| (t.slot, t.recv_ms));
    let price_change = match last {
        Some(l) if launch_price > 0.0 => (l.price() / launch_price - 1.0) * 100.0,
        _ => 0.0,
    };
    let curve_sol = last.map(|l| l.real_sol).unwrap_or(launch_real_sol);
    let mcap = last.map(|l| l.mcap_sol()).unwrap_or(0.0);
    let ratio = if sells.is_empty() { buys.len() as f64 } else { buys.len() as f64 / sells.len() as f64 };
    // creator sells, as % of the tokens they bought in the window is unknown; use share of supply sold
    let dev_sold: f64 = sells.iter().filter(|t| t.user == creator).map(|t| t.tokens).sum::<f64>() / crate::pump::SUPPLY_TOKENS * 100.0;
    let dev_sold_tokens: f64 = sells.iter().filter(|t| t.user == creator).map(|t| t.tokens).sum();
    let dev_held: f64 = creator_initial_tokens + buys.iter().filter(|t| t.user == creator).map(|t| t.tokens).sum::<f64>();
    let dev_of_holding = if dev_sold_tokens <= 0.0 { 0.0 } else if dev_held <= 0.0 { 100.0 } else { (dev_sold_tokens / dev_held * 100.0).min(100.0) };
    Observation {
        age_secs,
        buys: buys.len() as u32,
        sells: sells.len() as u32,
        unique_buyers: uniq.len() as u32,
        buyers_30s: b30.len() as u32,
        wallets: wallets.len() as u32,
        ratio,
        price_change_pct: price_change,
        curve_sol,
        mcap_sol: mcap,
        buys_first_half: first,
        buys_second_half: second,
        dev_sold_pct: dev_sold,
        dev_sold_pct_of_holding: dev_of_holding,
    }
}

/// Plain label for a failed entry gate (the strings `score_with` and the engine produce), so the "Why no trades"
/// card can count them without showing numbers that differ on every coin.
pub fn gate_label(g: &str) -> &'static str {
    let g = g.to_lowercase();
    if g.starts_with("younger than") { "Coin too young"
    } else if g.starts_with("curve holds") { "Not enough SOL in the curve"
    } else if g.starts_with("buy/sell") { "Buy/sell ratio too low"
    } else if g.contains("buyers in 30 s") { "Too few buyers in the last 30 s"
    } else if g.starts_with("volume not rising") { "Buying not speeding up"
    } else if g.starts_with("market cap") { "Market cap under the minimum"
    } else if g.starts_with("creator is selling") { "Creator is selling"
    } else if g.starts_with("feed down") { "Feed was down"
    } else if g.contains("rugcheck") || g.contains("on-chain") { "RugCheck or on-chain check failed"
    } else if g.starts_with("scam shield pre-buy") { "Scam Shield pre-buy check"
    } else if g.starts_with("creator rule") { "Creator rule (reputation or serial launcher)"
    } else if g.starts_with("score carried") { "Score carried only by the launch boost"
    } else if g.starts_with("x monitor block") { "Blocked by X Monitor"
    } else if g.starts_with("score below") { "Score too low"
    } else { "Other entry rule" }
}

fn frac(v: f64, target: f64) -> f64 {
    if target <= 0.0 { 1.0 } else { (v / target).clamp(0.0, 1.0) }
}

/// Starting weights of the five score parts (they add up to 100). The learning review may move each by up to 20%.
pub const DEFAULT_WEIGHTS: [f64; 5] = [25.0, 25.0, 20.0, 15.0, 15.0];

pub fn score(o: &Observation, cfg: &Config) -> Scored {
    score_with(o, cfg, &DEFAULT_WEIGHTS)
}

/// Same scoring with explicit weights [ratio, buyers, price change, volume slope, wallets]. The result is scaled so a
/// perfect coin is always 100, whatever the weights add up to.
pub fn score_with(o: &Observation, cfg: &Config, w: &[f64; 5]) -> Scored {
    score_parts(o, &cfg.observation, &cfg.entry, cfg.feed.min_market_cap_sol, w)
}

/// The same scoring from the pieces of the config it reads (the preset momentum lanes hold copies of them).
pub fn score_parts(o: &Observation, ob: &crate::config::Observation, en: &crate::config::Entry, min_market_cap_sol: f64, w: &[f64; 5]) -> Scored {
    let scale = { let t: f64 = w.iter().sum(); if t > 0.0 { 100.0 / t } else { 1.0 } };
    let slope_ratio = if o.buys_first_half == 0 { if o.buys_second_half > 0 { 1.0 } else { 0.0 } } else { o.buys_second_half as f64 / o.buys_first_half as f64 };
    let parts = vec![
        ("buy/sell ratio", w[0] * scale * frac(o.ratio, ob.min_buy_sell_ratio)),
        ("unique buyers", w[1] * scale * frac(o.unique_buyers as f64, ob.min_unique_buyers as f64)),
        ("price change", w[2] * scale * frac(o.price_change_pct, ob.min_price_change_pct)),
        ("volume slope", w[3] * scale * slope_ratio.clamp(0.0, 1.0)),
        ("wallets", w[4] * scale * frac(o.wallets as f64, en.min_holders as f64)),
    ];
    let total: f64 = parts.iter().map(|p| p.1).sum();
    let mut gates = vec![];
    if o.age_secs < en.min_age_seconds as f64 {
        gates.push(format!("younger than {} s", en.min_age_seconds));
    }
    if o.curve_sol < en.curve_sol_min || o.curve_sol > en.curve_sol_max {
        gates.push(format!("curve holds {:.1} SOL (needs {}-{})", o.curve_sol, en.curve_sol_min, en.curve_sol_max));
    }
    if o.ratio < en.min_buy_sell_ratio {
        gates.push(format!("buy/sell {:.1} below {}", o.ratio, en.min_buy_sell_ratio));
    }
    if o.buyers_30s < en.min_unique_buyers30s {
        gates.push(format!("{} buyers in 30 s (needs {})", o.buyers_30s, en.min_unique_buyers30s));
    }
    if en.require_rising_volume_slope && o.buys_second_half <= o.buys_first_half {
        gates.push("volume not rising".into());
    }
    if o.mcap_sol < min_market_cap_sol {
        gates.push(format!("market cap {:.1} SOL below {:.1} SOL", o.mcap_sol, min_market_cap_sol));
    }
    // Tiered: small creator sales are tolerated (SPEC 6). Allowed when sold <= 1% of supply AND < 25% of their own holding.
    if o.dev_sold_pct > en.max_creator_sold_pct_of_supply || o.dev_sold_pct_of_holding >= en.max_creator_sold_pct_of_holding {
        gates.push(format!("creator is selling ({:.2}% of supply, {:.0}% of their holding)", o.dev_sold_pct, o.dev_sold_pct_of_holding));
    }
    let picked = total >= ob.min_score && gates.is_empty();
    Scored { score: (total * 10.0).round() / 10.0, parts, gates, picked }
}

/// Add the X community points to a base score (SPEC 4e). The rules, all tested:
/// - at most 15 points (`xmon::score::X_MAX_POINTS`), whatever the config says;
/// - X never changes an entry gate: every gate that failed still fails;
/// - X alone can never buy: the base score must already be within 15 points of `observation.minScore` (and at least half of it);
/// - a hard block from X (`blocked`) stops the buy with a gate, whatever the score;
/// - unknown, off or no link adds nothing and blocks nothing.
pub fn with_x(base: Scored, x: &crate::xmon::score::XEval, min_score: f64) -> Scored {
    use crate::xmon::score::{XStatus, X_MAX_POINTS};
    let mut s = base;
    if x.status == XStatus::Blocked {
        s.gates.push(format!("X Monitor block: {}", x.blocks.first().cloned().unwrap_or_else(|| x.reason.clone())));
        s.picked = false;
        s.parts.push(("X community", 0.0));
        return s;
    }
    let pts = if x.status == XStatus::Ready { (x.points as f64).min(X_MAX_POINTS) } else { 0.0 };
    let base_score = s.score;
    s.parts.push(("X community", pts));
    s.score = ((base_score + pts).min(100.0) * 10.0).round() / 10.0;
    let floor = (min_score - X_MAX_POINTS).max(min_score * 0.5);
    let needs_x_alone = s.score >= min_score && base_score < floor;
    s.picked = s.score >= min_score && s.gates.is_empty() && !needs_x_alone;
    s
}

/// The most the launch metadata and proven creator boosts can add together (SPEC 6g): 8 plus 6 points.
pub const MAX_BOOST_TOTAL: f64 = crate::config::LAUNCH_BOOST_HARD_MAX + crate::config::DEPLOYER_BOOST_HARD_MAX;

/// Add the launch metadata and proven creator boost (SPEC 6g), then the X community points. Rules, all tested:
/// - the boost is at most `MAX_BOOST_TOTAL` points whatever the config says;
/// - it never changes an entry gate: every gate that failed still fails;
/// - it can never carry a coin over the bar alone: the score without the boost must already be within `MAX_BOOST_TOTAL` of the bar and
///   at least half of it;
/// - zero points change nothing, so a coin without metadata scores exactly as before.
pub fn with_boost(raw: Scored, points: f64, x: &crate::xmon::score::XEval, min_score: f64) -> Scored {
    with_boosts(raw, points, 0.0, x, min_score)
}

/// The most points a followed X account's post can add to one coin's score (SPEC 4e-2). It is a narrative signal, never a reason to buy alone.
pub const THESIS_MAX_POINTS: f64 = 6.0;

/// `with_boost` plus the thesis points of a followed account's post (at most `THESIS_MAX_POINTS`, on top of the launch and creator points).
/// The same rule holds for the sum: it can never carry a coin over the bar alone. Zero thesis points change nothing.
pub fn with_boosts(raw: Scored, points: f64, thesis_points: f64, x: &crate::xmon::score::XEval, min_score: f64) -> Scored {
    let pts = if points.is_finite() { points.clamp(0.0, MAX_BOOST_TOTAL) } else { 0.0 };
    let th = if thesis_points.is_finite() { thesis_points.clamp(0.0, THESIS_MAX_POINTS) } else { 0.0 };
    if pts <= 0.0 && th <= 0.0 {
        return with_x(raw, x, min_score);
    }
    let before = raw.score;
    let mut s = raw;
    if pts > 0.0 {
        s.parts.push(("launch metadata and creator", (pts * 10.0).round() / 10.0));
    }
    if th > 0.0 {
        s.parts.push(("followed account's post", (th * 10.0).round() / 10.0));
    }
    s.score = ((before + pts + th).min(100.0) * 10.0).round() / 10.0;
    s.picked = s.score >= min_score && s.gates.is_empty();
    let mut out = with_x(s, x, min_score);
    let floor = (min_score - MAX_BOOST_TOTAL - if th > 0.0 { THESIS_MAX_POINTS } else { 0.0 }).max(min_score * 0.5);
    if out.picked && before < floor {
        out.picked = false;
        out.gates.push(if th > 0.0 && pts <= 0.0 { "score carried only by a followed account's post".into() } else { "score carried only by the launch boost".into() });
    }
    out
}

/// For the paper-only dip lane, which does not use the momentum entry gates: does the coin clear the bar with the same X rules
/// (not X-blocked, and X alone is not what carries it over)?
pub fn dip_ok(s: &Scored, min_score: f64) -> bool {
    let pts = s.parts.iter().find(|p| p.0 == "X community").map(|p| p.1).unwrap_or(0.0);
    let blocked = s.gates.iter().any(|g| g.starts_with("X Monitor block"));
    s.score >= min_score && !blocked && s.score - pts >= (min_score - crate::xmon::score::X_MAX_POINTS).max(min_score * 0.5)
}

/// Paper-only variant `dip-40pct` (SPEC 6): buy a coin that already passed the observation gate after it fell
/// 40-50% from its peak while buy volume is expanding again (last 15 s of buying above the 15 s before, with at
/// least 2 buys in the last 15 s). Returns the dip in percent when the signal fires.
pub fn dip_signal(trades: &[Trade], now_ms: i64, cfg: &Config) -> Option<f64> {
    let v = &cfg.entry.paper_variant;
    let peak = trades.iter().map(|t| t.price()).fold(0.0, f64::max);
    let last = trades.iter().max_by_key(|t| (t.slot, t.recv_ms))?;
    if peak <= 0.0 || last.price() <= 0.0 {
        return None;
    }
    let dip = (1.0 - last.price() / peak) * 100.0;
    if dip < v.min_dip_pct || dip > v.max_dip_pct {
        return None;
    }
    if v.confirm_volume_expanding {
        let vol = |from: i64, to: i64| trades.iter().filter(|t| t.is_buy && t.recv_ms >= from && t.recv_ms < to).map(|t| t.sol).sum::<f64>();
        let recent = vol(now_ms - 15_000, now_ms + 1);
        let before = vol(now_ms - 30_000, now_ms - 15_000);
        let n = trades.iter().filter(|t| t.is_buy && now_ms - t.recv_ms <= 15_000).count();
        if n < 2 || recent <= before {
            return None;
        }
    }
    Some(dip)
}

#[cfg(test)]
mod tests {
    #[test]
    fn gate_labels_group_the_strings_the_picker_makes() {
        assert_eq!(gate_label("curve holds 0.0 SOL (needs 4-40)"), "Not enough SOL in the curve");
        assert_eq!(gate_label("curve holds 51.2 SOL (needs 4-40)"), "Not enough SOL in the curve");
        assert_eq!(gate_label("buy/sell 1.6 below 2"), "Buy/sell ratio too low");
        assert_eq!(gate_label("0 buyers in 30 s (needs 5)"), "Too few buyers in the last 30 s");
        assert_eq!(gate_label("volume not rising"), "Buying not speeding up");
        assert_eq!(gate_label("market cap 28.0 SOL below 30.0 SOL"), "Market cap under the minimum");
        assert_eq!(gate_label("creator is selling (3.00% of supply, 40% of their holding)"), "Creator is selling");
        assert_eq!(gate_label("Scam Shield: RugCheck / on-chain check (RUGCHECK_DANGER)"), "RugCheck or on-chain check failed");
        assert_eq!(gate_label("Scam Shield pre-buy: WASH_VOLUME"), "Scam Shield pre-buy check");
        assert_eq!(gate_label("something new"), "Other entry rule");
    }

    use super::*;

    fn xe(status: crate::xmon::score::XStatus, points: u32) -> crate::xmon::score::XEval {
        let mut e = crate::xmon::score::XEval::empty(status, "test");
        e.points = points;
        e.score = points as f64 / 0.15;
        if status == crate::xmon::score::XStatus::Blocked {
            e.blocks = vec!["Reused account.".into()];
        }
        e
    }

    fn base(score: f64, gates: &[&str]) -> Scored {
        Scored { score, parts: vec![], gates: gates.iter().map(|g| g.to_string()).collect(), picked: score >= 80.0 && gates.is_empty() }
    }

    #[test]
    fn x_adds_its_points_to_the_score_and_lists_the_part() {
        use crate::xmon::score::XStatus::*;
        let s = with_x(base(70.0, &[]), &xe(Ready, 11), 80.0);
        assert_eq!(s.score, 81.0);
        assert!(s.picked, "70 + 11 reaches 80");
        assert_eq!(s.parts.last().unwrap(), &("X community", 11.0));
        let low = with_x(base(70.0, &[]), &xe(Ready, 5), 80.0);
        assert_eq!(low.score, 75.0);
        assert!(!low.picked);
    }

    #[test]
    fn x_can_never_add_more_than_15_points_even_if_the_eval_says_so() {
        use crate::xmon::score::XStatus::*;
        let s = with_x(base(66.0, &[]), &xe(Ready, 40), 80.0);
        assert_eq!(s.score, 81.0, "capped at +15");
        let s = with_x(base(64.0, &[]), &xe(Ready, 40), 80.0);
        assert!(!s.picked, "64 + 15 = 79");
    }

    #[test]
    fn x_alone_can_never_trigger_a_buy() {
        use crate::xmon::score::XStatus::*;
        // a coin with no activity at all and a perfect community
        let s = with_x(base(0.0, &["younger than 60 s"]), &xe(Ready, 15), 80.0);
        assert!(!s.picked);
        assert_eq!(s.score, 15.0);
        // even with every gate holding, a base far below the bar is not rescued
        let s = with_x(base(40.0, &[]), &xe(Ready, 15), 80.0);
        assert!(!s.picked);
        // and with a tiny minScore the base still has to be at least half of it
        let s = with_x(base(0.0, &[]), &xe(Ready, 15), 10.0);
        assert!(!s.picked, "base 0 never buys, even when 15 points beat the bar");
        let s = with_x(base(5.0, &[]), &xe(Ready, 15), 10.0);
        assert!(s.picked, "base 5 is half of the bar");
        // base just inside the allowed band (65 of 80) with a perfect X is the only way to rely on X
        assert!(with_x(base(65.0, &[]), &xe(Ready, 15), 80.0).picked);
        assert!(!with_x(base(64.9, &[]), &xe(Ready, 15), 80.0).picked);
    }

    #[test]
    fn x_never_loosens_an_entry_gate() {
        use crate::xmon::score::XStatus::*;
        let s = with_x(base(79.0, &["curve holds 1.0 SOL (needs 4-40)"]), &xe(Ready, 15), 80.0);
        assert!(!s.picked);
        assert_eq!(s.gates.len(), 1);
    }

    #[test]
    fn a_hard_block_from_x_stops_a_coin_that_would_otherwise_be_picked() {
        use crate::xmon::score::XStatus::*;
        let s = with_x(base(95.0, &[]), &xe(Blocked, 0), 80.0);
        assert!(!s.picked);
        assert!(s.gates[0].starts_with("X Monitor block:"));
        assert_eq!(s.score, 95.0, "the score is unchanged, the gate does the blocking");
    }

    #[test]
    fn unknown_off_and_no_link_add_nothing_and_block_nothing() {
        use crate::xmon::score::XStatus::*;
        for st in [Unknown, Off, NoLink] {
            let a = with_x(base(88.0, &[]), &xe(st, 12), 80.0);
            assert_eq!(a.score, 88.0, "{st:?}: points are ignored unless ready");
            assert!(a.picked, "{st:?}: an unknown X never turns a pick into a no-pick");
            let b = with_x(base(70.0, &[]), &xe(st, 12), 80.0);
            assert!(!b.picked, "{st:?}: and never turns a no-pick into a pick");
        }
    }

    fn cfg() -> Config {
        Config::from_json(include_str!("../../config.json")).unwrap()
    }

    fn tr(user: &str, buy: bool, ms: i64, v_sol: f64, real: f64) -> Trade {
        Trade { mint: "m".into(), user: user.into(), is_buy: buy, sol: 0.5, tokens: 1_000_000.0, slot: (ms / 400) as u64, signature: format!("s{ms}{user}"), recv_ms: ms, v_sol, v_tokens: 1.073e9 * 30.0 / v_sol, real_sol: real, ..Default::default() }
    }

    /// 12 distinct buyers, 2 sells, price up 40%, second half busier, 20 SOL in curve.
    fn hot_trades() -> Vec<Trade> {
        let mut v = vec![];
        for i in 0..4 {
            v.push(tr(&format!("b{i}"), true, 1_000 + i * 1000, 31.0 + i as f64, 1.0 + i as f64));
        }
        for i in 4..16 {
            v.push(tr(&format!("b{i}"), true, 31_000 + (i - 4) * 2000, 40.0 + i as f64, 8.0 + i as f64));
        }
        v.push(tr("s1", false, 40_000, 55.0, 24.0));
        v.push(tr("s2", false, 50_000, 56.0, 25.0));
        v
    }

    #[test]
    fn hot_token_scores_high_and_is_picked() {
        let t = hot_trades();
        let launch_price = 30.0 / 1.073e9;
        let o = observe(&t, "creator", 0.0, launch_price, 0.0, 60.0, 61_000);
        assert!(o.unique_buyers >= 12 && o.ratio >= 2.0 && o.price_change_pct > 5.0);
        let s = score(&o, &cfg());
        assert!(s.score >= 80.0, "score {} parts {:?}", s.score, s.parts);
        assert!(s.gates.is_empty(), "{:?}", s.gates);
        assert!(s.picked);
    }

    #[test]
    fn market_cap_gate_is_in_sol_and_fits_under_the_chase_rule() {
        use crate::shield::rules::chase_rule;
        use crate::shield::rules::Outcome;
        let c = cfg();
        assert_eq!(c.feed.min_market_cap_sol, 30.0);
        // A fresh launch starts near 28 SOL. A coin at 45 SOL after 60 s (1.6x) clears both rules.
        let launch = 27.96;
        let mut o = observe(&hot_trades(), "creator", 0.0, 30.0 / 1.073e9, 0.0, 60.0, 61_000);
        o.mcap_sol = 45.0;
        let s = score(&o, &c);
        assert!(!s.gates.iter().any(|g| g.contains("market cap")), "{:?}", s.gates);
        assert_eq!(chase_rule(launch, o.mcap_sol).outcome, Outcome::Pass);
        // Below the minimum is gated, and the number never depends on any dollar price.
        o.mcap_sol = 29.9;
        assert!(score(&o, &c).gates.iter().any(|g| g.contains("market cap")));
        // The whole passing band (30 to 3x launch) is non-empty.
        assert!(c.feed.min_market_cap_sol < 3.0 * launch);
        // And the gate is the same at any SOL price: score() takes no price argument.
        o.mcap_sol = 30.0;
        assert!(!score(&o, &c).gates.iter().any(|g| g.contains("market cap")));
        assert_eq!(chase_rule(launch, 30.0).outcome, Outcome::Pass);
    }

    #[test]
    fn dead_token_scores_low() {
        let o = observe(&[], "creator", 0.0, 30.0 / 1.073e9, 0.0, 60.0, 61_000);
        let s = score(&o, &cfg());
        assert!(s.score < 10.0);
        assert!(!s.picked);
        assert!(!s.gates.is_empty());
    }

    #[test]
    fn young_token_fails_age_gate_even_with_high_score() {
        let t = hot_trades();
        let o = observe(&t, "creator", 0.0, 30.0 / 1.073e9, 0.0, 30.0, 61_000);
        let s = score(&o, &cfg());
        assert!(s.gates.iter().any(|g| g.contains("younger")));
        assert!(!s.picked);
    }

    #[test]
    fn creator_selling_blocks_pick() {
        let mut t = hot_trades();
        t.push(tr("creator", false, 45_000, 50.0, 20.0));
        let o = observe(&t, "creator", 0.0, 30.0 / 1.073e9, 0.0, 60.0, 61_000);
        assert!(o.dev_sold_pct > 0.0);
        let s = score(&o, &cfg());
        assert!(s.gates.iter().any(|g| g.contains("creator is selling")));
        assert!(!s.picked);
    }

    #[test]
    fn score_parts_sum_to_total_and_cap_at_100() {
        let o = Observation { age_secs: 60.0, buys: 100, sells: 1, unique_buyers: 100, buyers_30s: 50, wallets: 100, ratio: 100.0, price_change_pct: 500.0, curve_sol: 20.0, mcap_sol: 100.0, buys_first_half: 10, buys_second_half: 90, dev_sold_pct: 0.0, dev_sold_pct_of_holding: 0.0 };
        let s = score(&o, &cfg());
        assert_eq!(s.score, 100.0);
        assert!((s.parts.iter().map(|p| p.1).sum::<f64>() - 100.0).abs() < 1e-9);
    }

    #[test]
    fn dip_signal_needs_a_40_to_50_percent_dip_and_expanding_volume() {
        let mut t = hot_trades(); // price rises to the peak
        let peak = t.iter().map(|x| x.price()).fold(0.0, f64::max);
        // price falls ~45% from the peak, then buying picks up in the last 15 s
        let mut dip = tr("d0", false, 100_000, 30.0, 10.0);
        dip.v_sol = 40.0;
        dip.v_tokens = dip.v_sol / (peak * 0.55);
        t.push(dip);
        for i in 0..3 {
            let mut b = tr(&format!("nb{i}"), true, 110_000 + i * 2000, 30.0, 10.0);
            b.v_sol = 40.0;
            b.v_tokens = b.v_sol / (peak * 0.55);
            b.sol = 1.0;
            t.push(b);
        }
        let d = dip_signal(&t, 118_000, &cfg()).expect("dip with expanding volume");
        assert!((d - 45.0).abs() < 0.5, "{d}");
        // no expanding volume: same dip but the buys are older than 30 s
        assert_eq!(dip_signal(&t, 200_000, &cfg()), None);
        // too shallow a dip
        let mut shallow = hot_trades();
        let last = shallow.last_mut().unwrap();
        last.v_tokens = last.v_sol / (peak * 0.9);
        assert_eq!(dip_signal(&shallow, 61_000, &cfg()), None);
    }

    fn dev_obs(sold_tokens: f64, initial_tokens: f64) -> Observation {
        let mut t = hot_trades();
        if sold_tokens > 0.0 {
            let mut x = tr("creator", false, 45_000, 50.0, 20.0);
            x.tokens = sold_tokens;
            t.push(x);
        }
        observe(&t, "creator", initial_tokens, 30.0 / 1.073e9, 0.0, 60.0, 61_000)
    }

    fn creator_gate(o: &Observation) -> bool {
        score(o, &cfg()).gates.iter().any(|g| g.contains("creator is selling"))
    }

    /// A coin with the given buys (user, seconds after launch, SOL) and sells, scored at 60 s the way the engine does it.
    fn scored(buys: &[(&str, i64, f64)], sells: &[(&str, i64)]) -> (Observation, Scored) {
        let mut v_sol = 30.0;
        let mut t: Vec<Trade> = vec![];
        let mut all: Vec<(String, bool, i64, f64)> = buys.iter().map(|b| (b.0.to_string(), true, b.1, b.2)).chain(sells.iter().map(|s| (s.0.to_string(), false, s.1, 0.3))).collect();
        all.sort_by_key(|a| a.2);
        let mut real = 0.0;
        for (u, buy, sec, sol) in all {
            v_sol += if buy { sol } else { -sol };
            real += if buy { sol } else { -sol };
            let mut x = tr(&u, buy, sec * 1000, v_sol, real);
            x.sol = sol;
            t.push(x);
        }
        let o = observe(&t, "creator", 0.0, 30.0 / 1.073e9, 0.0, 60.0, 60_000);
        let s = score(&o, &cfg());
        (o, s)
    }

    #[test]
    fn what_a_typical_quiet_coin_scores_and_what_the_bar_takes() {
        // nothing traded: 0
        let (_, s) = scored(&[], &[]);
        assert_eq!(s.score, 0.0);
        // ONE buy in the first half of the minute: about 30. This is the "score around 30" a quiet day shows.
        let (o, s) = scored(&[("a", 12, 0.3)], &[]);
        assert_eq!((o.unique_buyers, o.wallets), (1, 1));
        assert!((25.0..=35.0).contains(&s.score), "one early buy scores about 30: {} {:?}", s.score, s.parts);
        // three buyers, all early (activity fading, the normal pump.fun shape): the bar is still far away
        let (_, s) = scored(&[("a", 8, 0.3), ("b", 15, 0.3), ("c", 25, 0.3)], &[]);
        assert!(s.score < 80.0 && !s.picked && s.gates.iter().any(|g| g.contains("buyers in 30 s")), "{} {:?}", s.score, s.gates);
        // 5 buyers whose flow is speeding up: the score clears 80, so the SCORE is not what is wrong with a busy coin
        let busy: Vec<(&str, i64, f64)> = vec![("a", 10, 0.5), ("b", 35, 0.5), ("c", 40, 0.5), ("d", 45, 0.5), ("e", 50, 0.5), ("f", 55, 0.5)];
        let (o, s) = scored(&busy, &[]);
        assert!(o.buyers_30s >= 5 && o.buys_second_half > o.buys_first_half);
        assert!(s.score >= 80.0, "{} {:?}", s.score, s.parts);
    }

    #[test]
    fn the_creators_own_buys_never_count_as_unique_buyers_or_wallets() {
        let (o, s) = scored(&[("creator", 5, 1.0), ("creator", 20, 1.0), ("creator", 40, 1.0), ("a", 50, 0.3)], &[]);
        assert_eq!((o.unique_buyers, o.wallets, o.buyers_30s), (1, 1, 1), "the creator is not demand");
        assert_eq!(o.buys, 4, "their buys are still buys");
        let part = |n: &str| s.parts.iter().find(|p| p.0 == n).map(|p| p.1).unwrap();
        assert_eq!((part("unique buyers"), part("wallets")), (5.0, 1.0), "1 of 5 buyers and 1 of 15 wallets");
    }

    #[test]
    fn creator_selling_is_tiered_one_percent_of_supply_and_under_25_percent_of_holding() {
        let c = cfg();
        assert_eq!((c.entry.max_creator_sold_pct_of_supply, c.entry.max_creator_sold_pct_of_holding), (1.0, 25.0));
        let supply = crate::pump::SUPPLY_TOKENS;
        let init = supply * 0.08; // creator launched with 8% of supply
        // no sale: passes
        assert!(!creator_gate(&dev_obs(0.0, init)));
        // 10% of their bag = 0.8% of supply: passes both limits
        assert!(!creator_gate(&dev_obs(init * 0.10, init)));
        // 24.9% of the bag = 1.99% of supply: over the 1% of supply limit, blocked
        assert!(creator_gate(&dev_obs(init * 0.249, init)));
        // small bag: 3% of supply launch, sells 0.9% of supply = 30% of bag: blocked by the holding limit
        assert!(creator_gate(&dev_obs(supply * 0.009, supply * 0.03)));
        // small bag, small sale: 3% of supply launch, sells 0.5% of supply = 16.7% of bag: passes
        assert!(!creator_gate(&dev_obs(supply * 0.005, supply * 0.03)));
        // boundaries: exactly 1.0% of supply passes (needs a big enough bag), exactly 25% of the bag is blocked
        assert!(!creator_gate(&dev_obs(supply * 0.01, supply * 0.10)));
        assert!(creator_gate(&dev_obs(supply * 0.0100001, supply * 0.10)));
        assert!(creator_gate(&dev_obs(supply * 0.0075, supply * 0.03)));
        assert!(!creator_gate(&dev_obs(supply * 0.0074, supply * 0.03)));
        // sold with nothing known to sell (holding unknown): treated as 100% of the bag, blocked
        assert!(creator_gate(&dev_obs(1_000_000.0, 0.0)));
    }

    #[test]
    fn the_launch_boost_adds_points_and_zero_changes_nothing() {
        use crate::xmon::score::XStatus::*;
        let s = with_boost(base(74.0, &[]), 8.0, &xe(NoLink, 0), 80.0);
        assert_eq!(s.score, 82.0);
        assert!(s.picked);
        assert!(s.parts.iter().any(|p| p.0 == "launch metadata and creator" && p.1 == 8.0));
        let z = with_boost(base(74.0, &[]), 0.0, &xe(NoLink, 0), 80.0);
        assert_eq!((z.score, z.picked), (74.0, false));
        assert!(!z.parts.iter().any(|p| p.0 == "launch metadata and creator"));
        assert_eq!(with_boost(base(88.0, &[]), 0.0, &xe(NoLink, 0), 80.0), with_x(base(88.0, &[]), &xe(NoLink, 0), 80.0));
    }

    #[test]
    fn the_boost_is_bounded_never_loosens_a_gate_and_never_carries_a_coin_alone() {
        use crate::xmon::score::XStatus::*;
        // asked for 50 points, it gives at most 14
        let s = with_boost(base(60.0, &[]), 50.0, &xe(NoLink, 0), 80.0);
        assert_eq!(s.score, 74.0);
        // a failed gate still fails
        let g = with_boost(base(79.0, &["curve holds 1.0 SOL (needs 4-40)"]), 8.0, &xe(NoLink, 0), 80.0);
        assert!(!g.picked);
        // a coin 20 points under the bar is not carried over it: 60 + 14 = 74 never reaches 80, and 66 + 14 does only because 66 >= 80 - 14
        assert!(with_boost(base(66.0, &[]), 50.0, &xe(NoLink, 0), 80.0).picked);
        assert!(!with_boost(base(65.9, &[]), 50.0, &xe(NoLink, 0), 80.0).picked);
        // with a low bar the half-of-the-bar floor applies
        let low = with_boost(base(4.0, &[]), 14.0, &xe(NoLink, 0), 10.0);
        assert!(!low.picked && low.gates.iter().any(|g| g.starts_with("score carried only")));
        // the score never goes above 100
        assert_eq!(with_boost(base(98.0, &[]), 8.0, &xe(NoLink, 0), 80.0).score, 100.0);
    }

    #[test]
    fn the_boost_and_x_together_still_respect_the_floor() {
        use crate::xmon::score::XStatus::*;
        // raw 60 is 20 under the bar: boost 14 plus X 15 would make 89, but the raw score is under the floor of 66
        let s = with_boost(base(60.0, &[]), 14.0, &xe(Ready, 15), 80.0);
        assert!(!s.picked, "{s:?}");
        let ok = with_boost(base(70.0, &[]), 8.0, &xe(Ready, 4), 80.0);
        assert!(ok.picked, "{ok:?}");
    }

    #[test]
    fn the_new_gate_texts_have_plain_labels() {
        assert_eq!(gate_label("Creator rule: serial launcher"), "Creator rule (reputation or serial launcher)");
        assert_eq!(gate_label("score carried only by the launch boost"), "Score carried only by the launch boost");
    }

    #[test]
    fn a_followed_accounts_post_adds_at_most_6_points_on_top_never_loosens_a_gate_and_never_carries_a_coin_alone() {
        use crate::xmon::score::XStatus::*;
        // no thesis points: exactly the old behaviour
        assert_eq!(with_boosts(base(74.0, &[]), 8.0, 0.0, &xe(NoLink, 0), 80.0), with_boost(base(74.0, &[]), 8.0, &xe(NoLink, 0), 80.0));
        // 3 points: a named coin at 77 reaches 80
        let s = with_boosts(base(77.0, &[]), 0.0, 3.0, &xe(NoLink, 0), 80.0);
        assert_eq!((s.score, s.picked), (80.0, true));
        assert!(s.parts.iter().any(|p| p.0 == "followed account's post" && p.1 == 3.0));
        // asked for 50, it gives 6
        assert_eq!(with_boosts(base(60.0, &[]), 0.0, 50.0, &xe(NoLink, 0), 80.0).score, 66.0);
        // launch boost and thesis add up and stay separate caps (14 and 6)
        assert_eq!(with_boosts(base(50.0, &[]), 99.0, 99.0, &xe(NoLink, 0), 80.0).score, 70.0);
        // a failed gate still fails
        assert!(!with_boosts(base(79.0, &["curve holds 1.0 SOL (needs 4-40)"]), 0.0, 6.0, &xe(NoLink, 0), 80.0).picked);
        // a coin far under the bar is not carried over it by a post alone (80 - 14 - 6 = 60 is the lowest raw score that can ever be carried)
        assert!(!with_boosts(base(59.0, &[]), 0.0, 6.0, &xe(NoLink, 0), 80.0).picked);
        assert!(with_boosts(base(74.0, &[]), 0.0, 6.0, &xe(NoLink, 0), 80.0).picked);
        // with a low bar the half-of-the-bar floor applies and says so
        let low = with_boosts(base(4.0, &[]), 0.0, 6.0, &xe(NoLink, 0), 10.0);
        assert!(!low.picked && low.gates.iter().any(|g| g.contains("followed account's post")), "{low:?}");
        // NaN and negative values are nothing
        assert_eq!(with_boosts(base(70.0, &[]), 0.0, f64::NAN, &xe(NoLink, 0), 80.0).score, 70.0);
        assert_eq!(with_boosts(base(70.0, &[]), 0.0, -4.0, &xe(NoLink, 0), 80.0).score, 70.0);
    }
}
