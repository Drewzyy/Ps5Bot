//! The market conditions risk dial (SPEC 6e). PAPER ONLY.
//!
//! Spyzer ("read the conditions", "slow market, do less") and Monty and Insentos ("in a bear market, fewer runners") say to trade
//! less when the market is poor. SOURCED CLAIMS, not verified results; every threshold is our own starting guess.
//!
//! Every 10 minutes the app reads five things it already has and gives each one a point: -1 (cold), 0 or +1 (hot).
//! 1. the SOL price trend over 24 h and over 7 days (the price feed used for the USD numbers; the 7 day trend comes from our own samples);
//! 2. launches per hour, the last 6 hours against the 7 day baseline;
//! 3. the share of coins that reached 30, 50 and 85 SOL in the curve, recent against baseline;
//! 4. the median peak market cap of the last 6 hours against the 7 day baseline;
//! 5. the win rate of our own lanes over the last day.
//! A factor with too little data counts 0 and says so. The points add up: Cold at or below minus 2, Hot at or above 2, else Normal.
//! Cold halves the trade size, allows half the open positions per lane and pauses the riskiest (fresh-launch) lanes. Hot is normal
//! size, never above the configured maximum: the dial can only reduce risk.

use crate::config::MarketModeCfg;
use crate::db::Db;
use rusqlite::params;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Hot,
    #[default]
    Normal,
    Cold,
}

impl Mode {
    pub fn name(&self) -> &'static str {
        match self {
            Mode::Hot => "hot",
            Mode::Normal => "normal",
            Mode::Cold => "cold",
        }
    }
    pub fn parse(s: &str) -> Mode {
        match s {
            "hot" => Mode::Hot,
            "cold" => Mode::Cold,
            _ => Mode::Normal,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Inputs {
    pub sol_24h_pct: Option<f64>,
    pub sol_7d_pct: Option<f64>,
    pub launches_per_hour: Option<f64>,
    pub baseline_launches_per_hour: Option<f64>,
    /// (recent share, baseline share) of coins that reached 30, 50 and 85 SOL in the curve (percent).
    pub reach: [Option<(f64, f64)>; 3],
    pub median_peak_mcap_recent: Option<f64>,
    pub median_peak_mcap_base: Option<f64>,
    pub win_rate_pct: Option<f64>,
    pub win_trades: u32,
    /// Launches and graduations (migrations) from our own events: the last 24 hours, and the six days before them (the baseline).
    pub grad_recent: Option<(u32, u32)>,
    pub grad_base: Option<(u32, u32)>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Factor {
    pub name: String,
    pub points: f64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reading {
    pub mode: Mode,
    pub points: f64,
    pub factors: Vec<Factor>,
}

fn factor(name: &str, points: f64, text: String) -> Factor {
    Factor { name: name.into(), points, text }
}

fn pm(x: f64) -> String {
    format!("{x:+.1}%")
}

/// Score the inputs. Pure.
pub fn evaluate(c: &MarketModeCfg, i: &Inputs) -> Reading {
    let mut f: Vec<Factor> = vec![];
    // 1. SOL price trend
    let mut sol = |label: &str, v: Option<f64>, down: f64, up: f64| {
        f.push(match v {
            None => factor(label, 0.0, format!("{label}: not enough price history yet (counts 0)")),
            Some(x) if x <= down => factor(label, -1.0, format!("{label}: SOL {} (at or under {down}%), cold", pm(x))),
            Some(x) if x >= up => factor(label, 1.0, format!("{label}: SOL {} (at or over +{up}%), hot", pm(x))),
            Some(x) => factor(label, 0.0, format!("{label}: SOL {} (flat)", pm(x))),
        });
    };
    sol("SOL 24 h", i.sol_24h_pct, c.sol_24h_down_pct, c.sol_24h_up_pct);
    sol("SOL 7 days", i.sol_7d_pct, c.sol_7d_down_pct, c.sol_7d_up_pct);
    // 2. launches per hour against the baseline
    let ratio_factor = |label: &str, recent: Option<f64>, base: Option<f64>, cold: f64, hot: f64, unit: &str| -> Factor {
        match (recent, base) {
            (Some(r), Some(b)) if b > 0.0 => {
                let q = r / b;
                if q <= cold {
                    factor(label, -1.0, format!("{label}: {r:.1}{unit} against a baseline of {b:.1}{unit} ({q:.2}x, at or under {cold}x), cold"))
                } else if q >= hot {
                    factor(label, 1.0, format!("{label}: {r:.1}{unit} against a baseline of {b:.1}{unit} ({q:.2}x, at or over {hot}x), hot"))
                } else {
                    factor(label, 0.0, format!("{label}: {r:.1}{unit} against a baseline of {b:.1}{unit} ({q:.2}x, normal)"))
                }
            }
            _ => factor(label, 0.0, format!("{label}: the baseline is still building (counts 0)")),
        }
    };
    f.push(ratio_factor("Launches per hour", i.launches_per_hour, i.baseline_launches_per_hour, c.launches_cold_ratio, c.launches_hot_ratio, ""));
    // 3. the share of coins reaching 30, 50, 85 SOL: the mean of the three recent-over-baseline ratios
    let mut ratios = vec![];
    let mut parts = vec![];
    for (k, line) in [30, 50, 85].iter().enumerate() {
        if let Some((r, b)) = i.reach[k] {
            parts.push(format!("{line} SOL {r:.1}% (baseline {b:.1}%)"));
            if b > 0.0 {
                ratios.push(r / b);
            }
        }
    }
    if ratios.is_empty() {
        f.push(factor("Coins reaching 30/50/85 SOL", 0.0, "Coins reaching 30/50/85 SOL: the baseline is still building (counts 0)".into()));
    } else {
        let q = ratios.iter().sum::<f64>() / ratios.len() as f64;
        let (p, w) = if q <= c.reach_cold_ratio { (-1.0, "cold") } else if q >= c.reach_hot_ratio { (1.0, "hot") } else { (0.0, "normal") };
        f.push(factor("Coins reaching 30/50/85 SOL", p, format!("Coins reaching 30/50/85 SOL: {} ({q:.2}x the baseline), {w}", parts.join(", "))));
    }
    // 4. median peak market cap
    f.push(ratio_factor("Median peak market cap", i.median_peak_mcap_recent, i.median_peak_mcap_base, c.mcap_cold_ratio, c.mcap_hot_ratio, " SOL"));
    // 5. our own lanes
    f.push(match i.win_rate_pct {
        Some(w) if i.win_trades >= c.win_rate_min_trades => {
            if w < c.win_rate_cold_pct {
                factor("Our win rate", -1.0, format!("Our win rate: {w:.0}% over {} trades (under {}%), cold", i.win_trades, c.win_rate_cold_pct))
            } else if w >= c.win_rate_hot_pct {
                factor("Our win rate", 1.0, format!("Our win rate: {w:.0}% over {} trades (at or over {}%), hot", i.win_trades, c.win_rate_hot_pct))
            } else {
                factor("Our win rate", 0.0, format!("Our win rate: {w:.0}% over {} trades (normal)", i.win_trades))
            }
        }
        _ => factor("Our win rate", 0.0, format!("Our win rate: {} closed trades so far, needs {} (counts 0)", i.win_trades, c.win_rate_min_trades)),
    });
    // 6. the daily graduation rate (graduations over launches, our own create and migration events), 24 h against the six days before
    f.push(match (i.grad_recent, i.grad_base) {
        (Some((rl, rg)), Some((bl, bg))) if rl >= c.grad_rate_min_launches && bl >= c.grad_rate_min_launches && bg > 0 => {
            let (r, b) = (rg as f64 / rl as f64 * 100.0, bg as f64 / bl as f64 * 100.0);
            let q = r / b;
            if q <= c.grad_rate_cold_ratio {
                factor("Graduation rate", -1.0, format!("Graduation rate: {r:.2}% of launches today against {b:.2}% before ({q:.2}x, at or under {}x), cold", c.grad_rate_cold_ratio))
            } else if q >= c.grad_rate_hot_ratio {
                factor("Graduation rate", 1.0, format!("Graduation rate: {r:.2}% of launches today against {b:.2}% before ({q:.2}x, at or over {}x), hot", c.grad_rate_hot_ratio))
            } else {
                factor("Graduation rate", 0.0, format!("Graduation rate: {r:.2}% of launches today against {b:.2}% before ({q:.2}x, normal)"))
            }
        }
        _ => factor("Graduation rate", 0.0, "Graduation rate: our own create and migration history is still building (counts 0)".into()),
    });
    let points: f64 = f.iter().map(|x| x.points).sum();
    let mode = if points >= c.hot_points {
        Mode::Hot
    } else if points <= -c.cold_points {
        Mode::Cold
    } else {
        Mode::Normal
    };
    Reading { mode, points, factors: f }
}

/// What the dashboard shows: the mode with its reasons, what it does, and the active metas (the Thesis Finder card).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct MarketView {
    pub ts: i64,
    pub enabled: bool,
    pub mode: Mode,
    pub since_ms: i64,
    pub updated_ms: i64,
    pub points: f64,
    pub factors: Vec<Factor>,
    pub size_mult: f64,
    pub open_mult: f64,
    pub paused_lanes: Vec<String>,
    pub sol_usd: f64,
    pub metas: Vec<crate::meta::MetaView>,
    pub demo: bool,
}

/// What the mode does to trading. Hot and Normal are the same (the dial never raises size above the configured maximum).
pub fn size_mult(c: &MarketModeCfg, m: Mode) -> f64 {
    if m == Mode::Cold { c.cold_size_mult.clamp(0.0, 1.0) } else { 1.0 }
}

/// Open positions a lane may hold now: its normal limit, halved in Cold (rounded down, at least 1).
pub fn max_open(c: &MarketModeCfg, m: Mode, normal: usize) -> usize {
    if m == Mode::Cold { ((normal as f64 * c.cold_open_mult.clamp(0.0, 1.0)).floor() as usize).max(1) } else { normal }
}

pub fn lane_paused(c: &MarketModeCfg, m: Mode, style: &str) -> bool {
    let base = style.strip_prefix("shadow-").unwrap_or(style);
    m == Mode::Cold && c.cold_paused_lanes.iter().any(|l| l == base)
}

// ------------------------------------------------------------------ SOL price history

/// Percent change of SOL over `hours` from our own samples (ts ms, USD), or None when the oldest sample is not old enough (it must
/// cover at least 90% of the span).
pub fn change_from_samples(samples: &[(i64, f64)], now_ms: i64, hours: u32) -> Option<f64> {
    let span = hours as i64 * 3_600_000;
    let now_price = samples.iter().filter(|s| s.0 <= now_ms).max_by_key(|s| s.0).map(|s| s.1).filter(|p| *p > 0.0)?;
    let oldest = samples.iter().map(|s| s.0).min()?;
    if now_ms - oldest < span * 9 / 10 {
        return None;
    }
    let target = now_ms - span;
    let then = samples.iter().min_by_key(|s| (s.0 - target).abs())?;
    if then.1 > 0.0 { Some((now_price / then.1 - 1.0) * 100.0) } else { None }
}

pub fn load_samples(db: &Db) -> Vec<(i64, f64)> {
    db.kv_get("sol.samples").and_then(|j| serde_json::from_str::<Vec<(i64, f64)>>(&j).ok()).unwrap_or_default()
}

/// Add a price sample and keep eight days of them.
pub fn push_sample(db: &Db, ts: i64, price: f64) -> Vec<(i64, f64)> {
    let mut v = load_samples(db);
    if price > 0.0 {
        v.push((ts, price));
    }
    v.retain(|s| ts - s.0 <= 8 * 86_400_000);
    db.kv_set("sol.samples", &serde_json::to_string(&v).unwrap_or_default());
    v
}

// ------------------------------------------------------------------ the trench (launches and what they reached)

/// One finished coin: when it launched and how far it got.
#[derive(Debug, Clone, PartialEq)]
pub struct TrenchCoin {
    pub mint: String,
    pub created_ms: i64,
    pub peak_real_sol: f64,
    pub peak_mcap_sol: f64,
}

pub fn trench_put(db: &Db, coins: &[TrenchCoin], now_ms: i64) {
    db.with_conn(|c| {
        let _ = c.execute("CREATE TABLE IF NOT EXISTS trench_coins(mint TEXT PRIMARY KEY, created_ms INTEGER NOT NULL, peak_real_sol REAL, peak_mcap_sol REAL)", []);
        let _ = c.execute("CREATE INDEX IF NOT EXISTS trench_created ON trench_coins(created_ms)", []);
        for k in coins {
            let _ = c.execute("INSERT OR REPLACE INTO trench_coins(mint,created_ms,peak_real_sol,peak_mcap_sol) VALUES(?,?,?,?)", params![k.mint, k.created_ms, k.peak_real_sol, k.peak_mcap_sol]);
        }
        let _ = c.execute("DELETE FROM trench_coins WHERE created_ms < ?", params![now_ms - 9 * 86_400_000]);
    });
}

fn median(v: &mut Vec<f64>) -> Option<f64> {
    if v.is_empty() {
        return None;
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    Some(if v.len() % 2 == 1 { v[v.len() / 2] } else { (v[v.len() / 2 - 1] + v[v.len() / 2]) / 2.0 })
}

struct Window {
    n: usize,
    reach: [f64; 3],
    median_mcap: Option<f64>,
}

fn window_stats(coins: &[(i64, f64, f64)]) -> Window {
    let n = coins.len();
    let share = |line: f64| if n == 0 { 0.0 } else { coins.iter().filter(|c| c.1 >= line).count() as f64 / n as f64 * 100.0 };
    let mut m: Vec<f64> = coins.iter().map(|c| c.2).collect();
    Window { n, reach: [share(30.0), share(50.0), share(85.0)], median_mcap: median(&mut m) }
}

/// The trench part of the inputs from the stored finished coins. A coin is stored about half an hour after its last trade, so the
/// windows end 35 minutes ago. Needs `minBaselineCoins` coins and 12 hours of baseline, else those factors stay unknown.
pub fn trench_inputs(db: &Db, c: &MarketModeCfg, now_ms: i64, inp: &mut Inputs) {
    let end = now_ms - 35 * 60_000;
    let recent_from = end - c.recent_hours as i64 * 3_600_000;
    let base_from = end - c.baseline_days as i64 * 86_400_000;
    let rows: Vec<(i64, f64, f64)> = db.with_conn(|cx| {
        let Ok(mut st) = cx.prepare("SELECT created_ms, COALESCE(peak_real_sol,0), COALESCE(peak_mcap_sol,0) FROM trench_coins WHERE created_ms > ? AND created_ms <= ?") else { return vec![] };
        st.query_map(params![base_from, end], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, f64>(1)?, r.get::<_, f64>(2)?))).map(|it| it.flatten().collect()).unwrap_or_default()
    });
    let Some(oldest) = rows.iter().map(|r| r.0).min() else { return };
    let span_h = ((end - oldest) as f64 / 3_600_000.0).max(1.0);
    let recent: Vec<(i64, f64, f64)> = rows.iter().filter(|r| r.0 > recent_from).copied().collect();
    let r = window_stats(&recent);
    let b = window_stats(&rows);
    if recent.len() >= 5 {
        inp.launches_per_hour = Some(r.n as f64 / c.recent_hours as f64);
        for k in 0..3 {
            inp.reach[k] = Some((r.reach[k], b.reach[k]));
        }
        inp.median_peak_mcap_recent = r.median_mcap;
    }
    if b.n >= c.min_baseline_coins as usize && span_h >= 12.0 {
        inp.baseline_launches_per_hour = Some(b.n as f64 / span_h);
        inp.median_peak_mcap_base = b.median_mcap;
    } else {
        // not enough baseline: the ratios stay unknown, the "reach" pair needs its baseline too
        inp.reach = [None, None, None];
        inp.median_peak_mcap_recent = None;
        inp.launches_per_hour = None;
    }
}


// ------------------------------------------------------------------ the log and lanes per mode (the learning loop and the Days note)

/// One change of the market mode, kept so the Days note and the learning loop can attribute trades to a mode.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModeLogRow {
    pub ts: i64,
    pub mode: Mode,
    pub points: f64,
    pub reasons: String,
}

pub fn mode_log_put(db: &Db, ts: i64, r: &Reading) {
    let reasons = r.factors.iter().filter(|f| f.points != 0.0).map(|f| f.text.clone()).collect::<Vec<_>>().join(" | ");
    db.with_conn(|c| {
        let _ = c.execute("CREATE TABLE IF NOT EXISTS market_modes(ts INTEGER NOT NULL, mode TEXT NOT NULL, points REAL, reasons TEXT)", []);
        let _ = c.execute("INSERT INTO market_modes(ts,mode,points,reasons) VALUES(?,?,?,?)", params![ts, r.mode.name(), r.points, reasons]);
    });
}

pub fn mode_log_between(db: &Db, from_ms: i64, to_ms: i64) -> Vec<ModeLogRow> {
    db.with_conn(|c| {
        let _ = c.execute("CREATE TABLE IF NOT EXISTS market_modes(ts INTEGER NOT NULL, mode TEXT NOT NULL, points REAL, reasons TEXT)", []);
        let Ok(mut st) = c.prepare("SELECT ts, mode, COALESCE(points,0), COALESCE(reasons,'') FROM market_modes WHERE ts>=? AND ts<? ORDER BY ts") else { return vec![] };
        st.query_map(params![from_ms, to_ms], |r| Ok(ModeLogRow { ts: r.get(0)?, mode: Mode::parse(&r.get::<_, String>(1)?), points: r.get(2)?, reasons: r.get(3)? })).map(|it| it.flatten().collect()).unwrap_or_default()
    })
}

/// Position id -> the market mode at its entry ("" for trades from before the dial existed).
pub fn trade_modes(db: &Db) -> std::collections::HashMap<i64, String> {
    db.with_conn(|c| {
        let Ok(mut st) = c.prepare("SELECT position_id, json FROM trade_features") else { return Default::default() };
        st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
            .map(|it| it.flatten().filter_map(|(id, j)| serde_json::from_str::<serde_json::Value>(&j).ok().map(|v| (id, v["marketMode"].as_str().unwrap_or("").to_string()))).collect())
            .unwrap_or_default()
    })
}

/// One lane in one mode.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LaneMode {
    pub lane: String,
    pub mode: String,
    pub trades: u32,
    pub wins: u32,
    pub pnl_sol: f64,
}

/// Trades per lane and mode: (lane, mode, pnl). A trade with no recorded mode counts as "unknown".
pub fn by_mode(rows: &[(String, String, f64)]) -> Vec<LaneMode> {
    let mut m: std::collections::BTreeMap<(String, String), LaneMode> = Default::default();
    for (lane, mode, pnl) in rows {
        let mode = if mode.is_empty() { "unknown".to_string() } else { mode.clone() };
        let e = m.entry((lane.clone(), mode.clone())).or_insert(LaneMode { lane: lane.clone(), mode, trades: 0, wins: 0, pnl_sol: 0.0 });
        e.trades += 1;
        if *pnl > 0.0 {
            e.wins += 1;
        }
        e.pnl_sol += pnl;
    }
    m.into_values().collect()
}

/// Plain sentences for the journal and the Days note.
pub fn mode_lines(v: &[LaneMode]) -> Vec<String> {
    v.iter().map(|l| format!("{} in {} mode: {} trades, {} wins ({:.0}%), net {:+.4} SOL", l.lane, l.mode, l.trades, l.wins, if l.trades > 0 { l.wins as f64 / l.trades as f64 * 100.0 } else { 0.0 }, l.pnl_sol)).collect()
}

/// The finished real-lane trades with their mode at entry, from SQLite (test lanes excluded).
pub fn closed_with_modes(db: &Db) -> Vec<(String, String, f64, i64)> {
    let modes = trade_modes(db);
    db.closed_trades_all().into_iter().filter(|p| !p.lane.starts_with("shadow")).map(|p| (p.lane.clone(), modes.get(&p.id).cloned().unwrap_or_default(), p.pnl_sol, p.exit_ms.unwrap_or(p.entry_ms))).collect()
}

#[cfg(test)]
mod log_tests {
    use super::*;

    #[test]
    fn the_mode_log_and_the_trades_per_mode_round_trip() {
        let db = Db::open(":memory:").unwrap();
        let r = evaluate(&MarketModeCfg::default(), &Inputs { sol_24h_pct: Some(-9.0), sol_7d_pct: Some(-20.0), ..Default::default() });
        assert_eq!(r.mode, Mode::Cold);
        mode_log_put(&db, 1000, &r);
        let rows = mode_log_between(&db, 0, 2000);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].mode, Mode::Cold);
        assert!(rows[0].reasons.contains("SOL 24 h"), "{}", rows[0].reasons);
        assert!(mode_log_between(&db, 2000, 3000).is_empty());
        let v = by_mode(&[("a".into(), "cold".into(), -0.1), ("a".into(), "cold".into(), 0.2), ("a".into(), "".into(), 0.05), ("b".into(), "hot".into(), 0.3)]);
        assert_eq!(v.len(), 3);
        let a_cold = v.iter().find(|l| l.lane == "a" && l.mode == "cold").unwrap();
        assert_eq!((a_cold.trades, a_cold.wins), (2, 1));
        assert!((a_cold.pnl_sol - 0.1).abs() < 1e-9);
        assert!(v.iter().any(|l| l.mode == "unknown"));
        assert!(mode_lines(&v)[0].contains("trades"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> MarketModeCfg {
        MarketModeCfg::default()
    }

    fn full(sol24: f64, sol7: f64, launches: f64, reach: f64, mcap: f64, win: f64) -> Inputs {
        Inputs {
            sol_24h_pct: Some(sol24),
            sol_7d_pct: Some(sol7),
            launches_per_hour: Some(launches),
            baseline_launches_per_hour: Some(100.0),
            reach: [Some((reach * 10.0, 10.0)), Some((reach * 4.0, 4.0)), Some((reach * 1.0, 1.0))],
            median_peak_mcap_recent: Some(mcap * 40.0),
            median_peak_mcap_base: Some(40.0),
            win_rate_pct: Some(win),
            win_trades: 40,
            grad_recent: None,
            grad_base: None,
        }
    }

    #[test]
    fn a_falling_sol_thin_trench_and_losing_lanes_make_it_cold() {
        let r = evaluate(&cfg(), &full(-8.0, -15.0, 60.0, 0.5, 0.7, 20.0));
        assert_eq!(r.mode, Mode::Cold, "{r:?}");
        assert!(r.points <= -2.0 && r.factors.len() == 7);
        assert!(r.factors.iter().all(|f| !f.text.is_empty()));
    }

    #[test]
    fn a_rising_sol_busy_trench_and_winning_lanes_make_it_hot() {
        let r = evaluate(&cfg(), &full(7.0, 12.0, 150.0, 1.6, 1.5, 55.0));
        assert_eq!(r.mode, Mode::Hot, "{r:?}");
    }

    #[test]
    fn mixed_or_unknown_inputs_stay_normal_and_unknown_factors_say_so() {
        let r = evaluate(&cfg(), &full(-8.0, 12.0, 100.0, 1.0, 1.0, 38.0));
        assert_eq!(r.mode, Mode::Normal);
        let none = evaluate(&cfg(), &Inputs::default());
        assert_eq!(none.mode, Mode::Normal);
        assert_eq!(none.points, 0.0);
        assert!(none.factors.iter().all(|f| f.text.contains("counts 0")), "{:?}", none.factors);
        // a win rate on too few trades does not count
        let few = Inputs { win_rate_pct: Some(5.0), win_trades: 3, ..Default::default() };
        assert_eq!(evaluate(&cfg(), &few).points, 0.0);
    }

    #[test]
    fn cold_halves_the_size_and_the_open_positions_and_pauses_the_fresh_launch_lanes_and_hot_never_raises_anything() {
        let c = cfg();
        assert_eq!(size_mult(&c, Mode::Cold), 0.5);
        assert_eq!(size_mult(&c, Mode::Normal), 1.0);
        assert_eq!(size_mult(&c, Mode::Hot), 1.0, "Hot is normal size, never above the configured maximum");
        assert_eq!(max_open(&c, Mode::Cold, 3), 1);
        assert_eq!(max_open(&c, Mode::Cold, 4), 2);
        assert_eq!(max_open(&c, Mode::Cold, 1), 1);
        assert_eq!(max_open(&c, Mode::Hot, 3), 3);
        assert!(lane_paused(&c, Mode::Cold, "attention-early"));
        assert!(lane_paused(&c, Mode::Cold, "shadow-quick-scalp"));
        assert!(!lane_paused(&c, Mode::Cold, "grad-confirm"));
        assert!(!lane_paused(&c, Mode::Normal, "attention-early"));
    }

    #[test]
    fn sol_change_needs_samples_that_cover_the_span() {
        let day = 86_400_000i64;
        let now = 10 * day;
        let s: Vec<(i64, f64)> = (0..=7).map(|d| (now - (7 - d) * day, 100.0 + d as f64 * 2.0)).collect();
        assert!((change_from_samples(&s, now, 24).unwrap() - (114.0 / 112.0 - 1.0) * 100.0).abs() < 1e-9);
        assert!((change_from_samples(&s, now, 168).unwrap() - 14.0).abs() < 1e-9);
        assert!(change_from_samples(&s[5..], now, 168).is_none(), "only 2 days of samples: no 7 day number");
        assert!(change_from_samples(&[], now, 24).is_none());
    }

    #[test]
    fn the_trench_inputs_come_from_stored_coins_and_wait_for_a_baseline() {
        let db = Db::open(":memory:").unwrap();
        let now = 20 * 86_400_000i64;
        let c = MarketModeCfg { min_baseline_coins: 50, ..cfg() };
        // 300 coins over the last 3 days, one every 14 minutes, a fifth of them reaching 30 SOL
        let coins: Vec<TrenchCoin> = (0..300).map(|i| TrenchCoin { mint: format!("m{i}"), created_ms: now - 40 * 60_000 - i * 14 * 60_000, peak_real_sol: if i % 5 == 0 { 35.0 } else { 3.0 }, peak_mcap_sol: if i % 5 == 0 { 120.0 } else { 40.0 } }).collect();
        trench_put(&db, &coins, now);
        let mut inp = Inputs::default();
        trench_inputs(&db, &c, now, &mut inp);
        assert!(inp.baseline_launches_per_hour.unwrap() > 3.0 && inp.launches_per_hour.is_some(), "{inp:?}");
        let (r, b) = inp.reach[0].unwrap();
        assert!((r - 20.0).abs() < 8.0 && (b - 20.0).abs() < 3.0, "{r} {b}");
        // too few coins: unknown
        let db2 = Db::open(":memory:").unwrap();
        trench_put(&db2, &coins[..20], now);
        let mut inp2 = Inputs::default();
        trench_inputs(&db2, &c, now, &mut inp2);
        assert!(inp2.launches_per_hour.is_none() && inp2.reach.iter().all(|x| x.is_none()));
    }

    #[test]
    fn the_graduation_rate_is_a_factor() {
        let c = cfg();
        let f = |i: &Inputs| evaluate(&c, i).factors.into_iter().find(|f| f.name == "Graduation rate").unwrap();
        // 1% of 1000 launches today against 2% of 4000 before: half the baseline, cold
        let cold = f(&Inputs { grad_recent: Some((1000, 10)), grad_base: Some((4000, 80)), ..Default::default() });
        assert_eq!(cold.points, -1.0, "{}", cold.text);
        // 4% against 2%: twice the baseline, hot
        let hot = f(&Inputs { grad_recent: Some((1000, 40)), grad_base: Some((4000, 80)), ..Default::default() });
        assert_eq!(hot.points, 1.0);
        let normal = f(&Inputs { grad_recent: Some((1000, 20)), grad_base: Some((4000, 80)), ..Default::default() });
        assert_eq!(normal.points, 0.0);
        // too few launches, no baseline, or a baseline with no graduation: counts 0 and says so
        assert!(f(&Inputs { grad_recent: Some((100, 1)), grad_base: Some((4000, 80)), ..Default::default() }).text.contains("building"));
        assert_eq!(f(&Inputs::default()).points, 0.0);
        assert_eq!(f(&Inputs { grad_recent: Some((1000, 10)), grad_base: Some((4000, 0)), ..Default::default() }).points, 0.0);
        // it adds to the other factors: a cold graduation rate and a cold SOL trend make the mode Cold
        let r = evaluate(&c, &Inputs { sol_24h_pct: Some(-9.0), grad_recent: Some((1000, 10)), grad_base: Some((4000, 80)), ..Default::default() });
        assert_eq!(r.mode, Mode::Cold);
    }
}
