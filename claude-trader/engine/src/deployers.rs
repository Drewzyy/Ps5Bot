//! Deployer reputation table and the serial-launch screen (SPEC 6g). PAPER ONLY.
//!
//! Built from our own events: every create event (creator, coin, time) and every migration event (the coin bonded). Per creator the
//! table keeps launches, bonds and the bond rate for the whole history and for the last 30 days; wallets funded by the same funder as
//! the creator (the funder data the funder check already gathers) count as one operator.
//!
//! Tiers use the cutoffs of madeonsol's deployer tiers (VENDOR claim, no published method, survivorship risk: "34 elite deployers graduate
//! 71% against 1 to 2%"): proven = at least 5 launches, at least 5 bonds, bond rate at least 40% for the whole history and at least 50%
//! over the last 30 days. A proven creator gets a small bounded score boost (default 4 points, hard cap 6). A creator with at least 5
//! launches and no bond at all is blocked. Both need history: until our own create events cover `historyDaysNeeded` days the table
//! says "building" and neither the boost nor the block acts, because a coin needs time to bond and a short history would block anyone.
//!
//! Serial-launch screen (arXiv 2610.41597, Gafarov, DATA on the pattern, no thresholds; the one hour and two coin numbers are ours):
//! skip a coin whose creator launched at least 2 other coins in the last hour. The count is logged on every coin.

use crate::config::{DeployerCfg, DEPLOYER_BOOST_HARD_MAX};
use crate::db::Db;
use rusqlite::params;
use serde::{Deserialize, Serialize};

const DAY_MS: i64 = 86_400_000;

pub fn record_create(db: &Db, mint: &str, creator: &str, ts: i64) {
    if mint.is_empty() || creator.is_empty() {
        return;
    }
    db.with_conn(|c| {
        let _ = c.execute("INSERT OR IGNORE INTO dep_launches(mint,creator,ts) VALUES(?,?,?)", params![mint, creator, ts]);
        // keep 40 days: the recent window is 30
        let _ = c.execute("DELETE FROM dep_launches WHERE ts < ?", params![ts - 40 * DAY_MS]);
    });
}

pub fn record_migration(db: &Db, mint: &str, ts: i64) {
    if mint.is_empty() {
        return;
    }
    db.with_conn(|c| {
        let _ = c.execute("UPDATE dep_launches SET bonded_ts=? WHERE mint=? AND bonded_ts=0", params![ts, mint]);
        let _ = c.execute("INSERT OR IGNORE INTO dep_grads(mint,ts) VALUES(?,?)", params![mint, ts]);
        let _ = c.execute("DELETE FROM dep_grads WHERE ts < ?", params![ts - 40 * DAY_MS]);
    });
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Stats {
    pub launches: u32,
    pub bonds: u32,
    pub recent_launches: u32,
    pub recent_bonds: u32,
}

impl Stats {
    pub fn lifetime_rate_pct(&self) -> f64 {
        if self.launches == 0 { 0.0 } else { self.bonds as f64 / self.launches as f64 * 100.0 }
    }
    pub fn recent_rate_pct(&self) -> f64 {
        if self.recent_launches == 0 { 0.0 } else { self.recent_bonds as f64 / self.recent_launches as f64 * 100.0 }
    }
}

/// Stats of a set of wallets that count as one operator.
pub fn stats_for(db: &Db, wallets: &[String], now_ms: i64, recent_days: u32) -> Stats {
    if wallets.is_empty() {
        return Stats::default();
    }
    let since = now_ms - recent_days as i64 * DAY_MS;
    let marks = vec!["?"; wallets.len()].join(",");
    let sql = format!("SELECT COUNT(*), COALESCE(SUM(bonded_ts>0),0), COALESCE(SUM(ts>=?),0), COALESCE(SUM(ts>=? AND bonded_ts>0),0) FROM dep_launches WHERE creator IN ({marks})");
    db.with_conn(|c| {
        let Ok(mut st) = c.prepare(&sql) else { return Stats::default() };
        let mut p: Vec<rusqlite::types::Value> = vec![since.into(), since.into()];
        p.extend(wallets.iter().map(|w| rusqlite::types::Value::Text(w.clone())));
        st.query_row(rusqlite::params_from_iter(p), |r| Ok(Stats { launches: r.get::<_, i64>(0)? as u32, bonds: r.get::<_, i64>(1)? as u32, recent_launches: r.get::<_, i64>(2)? as u32, recent_bonds: r.get::<_, i64>(3)? as u32 })).unwrap_or_default()
    })
}

/// The creator plus the wallets the same funder funded (when that funder is not a hub that funds a crowd, like an exchange).
pub fn operator_wallets(db: &Db, creator: &str, hub_max: usize) -> Vec<String> {
    let mut v = vec![creator.to_string()];
    if let Some((funder, _, _, status)) = db.funder_get(creator) {
        if status == "ok" && !funder.is_empty() {
            let funded = db.wallets_funded_by(&funder);
            if funded.len() <= hub_max {
                for w in funded {
                    if !v.contains(&w) {
                        v.push(w);
                    }
                }
            }
        }
    }
    v
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Tier {
    /// No launch of this creator seen before this one.
    #[default]
    New,
    Neutral,
    Good,
    Proven,
    Blocked,
}

impl Tier {
    pub fn name(&self) -> &'static str {
        match self {
            Tier::New => "new",
            Tier::Neutral => "neutral",
            Tier::Good => "good",
            Tier::Proven => "proven",
            Tier::Blocked => "blocked",
        }
    }
}

/// The tier of a set of stats. Pure.
pub fn tier(s: &Stats, c: &DeployerCfg) -> Tier {
    if s.launches == 0 {
        return Tier::New;
    }
    if s.launches >= c.block_min_launches && s.bonds == 0 {
        return Tier::Blocked;
    }
    if s.launches >= c.proven_min_launches && s.bonds >= c.proven_min_bonds && s.recent_launches > 0 && s.lifetime_rate_pct() >= c.proven_lifetime_rate_pct && s.recent_rate_pct() >= c.proven_recent_rate_pct {
        return Tier::Proven;
    }
    if s.launches >= c.good_min_launches && s.bonds >= c.good_min_bonds && s.recent_launches > 0 && s.lifetime_rate_pct() >= c.good_lifetime_rate_pct && s.recent_rate_pct() >= c.good_recent_rate_pct {
        return Tier::Good;
    }
    Tier::Neutral
}

/// Days our create events cover (0 when there are none).
pub fn history_days(db: &Db, now_ms: i64) -> f64 {
    let oldest: Option<i64> = db.with_conn(|c| c.query_row("SELECT MIN(ts) FROM dep_launches", [], |r| r.get::<_, Option<i64>>(0)).ok().flatten());
    match oldest {
        Some(o) => ((now_ms - o).max(0) as f64 / DAY_MS as f64 * 10.0).round() / 10.0,
        None => 0.0,
    }
}

pub fn building(db: &Db, c: &DeployerCfg, now_ms: i64) -> bool {
    history_days(db, now_ms) < c.history_days_needed as f64
}

/// What the entry rules use for one creator.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Judgement {
    pub tier: Tier,
    pub stats: Stats,
    /// True while our history is too short: no boost and no block.
    pub building: bool,
    pub boost_points: f64,
    /// Plain reason the creator is blocked (None = not blocked).
    pub block: Option<String>,
    /// Other launches of this creator (same wallet) in the serial window, and the plain skip reason when it reaches the limit.
    pub serial_other: u32,
    pub serial_skip: Option<String>,
}

pub fn judge(db: &Db, c: &DeployerCfg, creator: &str, mint: &str, now_ms: i64, hub_max: usize) -> Judgement {
    if !c.enabled || creator.is_empty() {
        return Judgement::default();
    }
    let wallets = operator_wallets(db, creator, hub_max);
    // this coin's own create event is already stored: it is not an earlier launch
    let mut stats = stats_for(db, &wallets, now_ms, c.recent_days);
    let own_creator: Option<String> = db.with_conn(|cx| cx.query_row("SELECT creator FROM dep_launches WHERE mint=?", params![mint], |r| r.get::<_, String>(0)).ok());
    if own_creator.map(|o| wallets.contains(&o)).unwrap_or(false) {
        stats.launches = stats.launches.saturating_sub(1);
        stats.recent_launches = stats.recent_launches.saturating_sub(1);
    }
    let building = building(db, c, now_ms);
    let t = tier(&stats, c);
    let mut j = Judgement { tier: t, stats, building, ..Default::default() };
    if !building {
        match t {
            Tier::Proven => j.boost_points = c.proven_boost_points.clamp(0.0, DEPLOYER_BOOST_HARD_MAX),
            Tier::Blocked => j.block = Some(format!("this creator has launched {} coins and none reached the DEX", stats.launches)),
            _ => {}
        }
    }
    if c.serial_enabled {
        j.serial_other = serial_other(db, creator, mint, now_ms, c.serial_window_mins);
        j.serial_skip = serial_skip(c, j.serial_other);
    }
    j
}

/// Other coins this creator wallet launched in the last `window_mins`.
pub fn serial_other(db: &Db, creator: &str, mint: &str, now_ms: i64, window_mins: u32) -> u32 {
    let from = now_ms - window_mins as i64 * 60_000;
    db.with_conn(|c| c.query_row("SELECT COUNT(*) FROM dep_launches WHERE creator=? AND mint<>? AND ts>=? AND ts<=?", params![creator, mint, from, now_ms], |r| r.get::<_, i64>(0)).unwrap_or(0) as u32)
}

pub fn serial_skip(c: &DeployerCfg, other: u32) -> Option<String> {
    if c.serial_enabled && other >= c.serial_max_other {
        Some(format!("serial launcher: this creator launched {other} other coins in the last {} minutes", c.serial_window_mins))
    } else {
        None
    }
}

// ------------------------------------------------------------------ graduation rate (market mode input)

/// (launches, graduations) between two times, from our own create and migration events.
pub fn launches_and_grads(db: &Db, from_ms: i64, to_ms: i64) -> (u32, u32) {
    db.with_conn(|c| {
        let l = c.query_row("SELECT COUNT(*) FROM dep_launches WHERE ts>? AND ts<=?", params![from_ms, to_ms], |r| r.get::<_, i64>(0)).unwrap_or(0);
        let g = c.query_row("SELECT COUNT(*) FROM dep_grads WHERE ts>? AND ts<=?", params![from_ms, to_ms], |r| r.get::<_, i64>(0)).unwrap_or(0);
        (l as u32, g as u32)
    })
}

// ------------------------------------------------------------------ the table the screen shows

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct DeployerRow {
    pub creator: String,
    pub launches: u32,
    pub bonds: u32,
    pub lifetime_rate_pct: f64,
    pub recent_launches: u32,
    pub recent_rate_pct: f64,
    pub tier: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct DeployerView {
    pub enabled: bool,
    pub building: bool,
    pub history_days: f64,
    pub days_needed: u32,
    pub creators: u32,
    pub launches: u32,
    pub bonds: u32,
    pub proven: u32,
    pub good: u32,
    pub blocked: u32,
    pub rows: Vec<DeployerRow>,
    pub grad_rate_24h_pct: Option<f64>,
    pub note: String,
}

pub fn view(db: &Db, c: &DeployerCfg, now_ms: i64, hub_max: usize) -> DeployerView {
    let days = history_days(db, now_ms);
    let building = days < c.history_days_needed as f64;
    let creators: Vec<String> = db.with_conn(|cx| {
        let Ok(mut st) = cx.prepare("SELECT creator FROM dep_launches GROUP BY creator HAVING COUNT(*) >= 2 ORDER BY COUNT(*) DESC LIMIT 400") else { return vec![] };
        st.query_map([], |r| r.get::<_, String>(0)).map(|it| it.flatten().collect()).unwrap_or_default()
    });
    let mut rows = vec![];
    let (mut proven, mut good, mut blocked) = (0, 0, 0);
    for w in &creators {
        let wallets = operator_wallets(db, w, hub_max);
        let s = stats_for(db, &wallets, now_ms, c.recent_days);
        let t = tier(&s, c);
        match t {
            Tier::Proven => proven += 1,
            Tier::Good => good += 1,
            Tier::Blocked => blocked += 1,
            _ => {}
        }
        rows.push(DeployerRow { creator: w.clone(), launches: s.launches, bonds: s.bonds, lifetime_rate_pct: (s.lifetime_rate_pct() * 10.0).round() / 10.0, recent_launches: s.recent_launches, recent_rate_pct: (s.recent_rate_pct() * 10.0).round() / 10.0, tier: t.name().into() });
    }
    let rank = |t: &str| match t { "proven" => 0, "good" => 1, "blocked" => 2, _ => 3 };
    rows.sort_by(|a, b| rank(&a.tier).cmp(&rank(&b.tier)).then(b.launches.cmp(&a.launches)));
    rows.truncate(15);
    let (total_l, total_b): (i64, i64) = db.with_conn(|cx| cx.query_row("SELECT COUNT(*), COALESCE(SUM(bonded_ts>0),0) FROM dep_launches", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap_or((0, 0)));
    let total_creators: i64 = db.with_conn(|cx| cx.query_row("SELECT COUNT(DISTINCT creator) FROM dep_launches", [], |r| r.get(0)).unwrap_or(0));
    let (l24, g24) = launches_and_grads(db, now_ms - DAY_MS, now_ms);
    let note = if building {
        format!("Building: our own create events cover {days:.1} of the {} days needed, so no creator gets a boost or a block yet. A coin needs time to bond, and a short history would mislead.", c.history_days_needed)
    } else {
        "Cutoffs are from a vendor (madeonsol), a claim without a published method. A proven creator gets a small score boost; a creator with 5 or more launches and no bond is blocked.".to_string()
    };
    DeployerView { enabled: c.enabled, building, history_days: days, days_needed: c.history_days_needed, creators: total_creators as u32, launches: total_l as u32, bonds: total_b as u32, proven, good, blocked, rows, grad_rate_24h_pct: if l24 >= 50 { Some((g24 as f64 / l24 as f64 * 1000.0).round() / 10.0) } else { None }, note }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> DeployerCfg {
        DeployerCfg::default()
    }

    fn db() -> Db {
        Db::open(":memory:").unwrap()
    }

    /// `launches` coins from `creator`, the first `bonds` of them bonded, spread over `span_days` ending now.
    fn seed(db: &Db, creator: &str, launches: u32, bonds: u32, now: i64, span_days: f64) {
        for i in 0..launches {
            let ts = now - ((span_days * DAY_MS as f64) * (1.0 - i as f64 / launches.max(1) as f64)) as i64 - 1000 * (i as i64 + 1);
            let mint = format!("{creator}-m{i}");
            record_create(db, &mint, creator, ts);
            if i < bonds {
                record_migration(db, &mint, ts + 600_000);
            }
        }
    }

    #[test]
    fn tiers_follow_the_cutoffs() {
        let c = cfg();
        let s = |l, b, rl, rb| Stats { launches: l, bonds: b, recent_launches: rl, recent_bonds: rb };
        assert_eq!(tier(&s(0, 0, 0, 0), &c), Tier::New);
        assert_eq!(tier(&s(10, 5, 4, 2), &c), Tier::Proven); // 50% lifetime, 50% recent
    }

    #[test]
    fn proven_needs_all_four_cutoffs() {
        let c = cfg();
        let s = |l, b, rl, rb| Stats { launches: l, bonds: b, recent_launches: rl, recent_bonds: rb };
        assert_eq!(tier(&s(12, 5, 4, 2), &c), Tier::Proven); // 41.7% lifetime, 50% recent
        assert_eq!(tier(&s(13, 5, 4, 2), &c), Tier::Good); // 38.5% lifetime fails 40, still good (>= 25%)
        assert_eq!(tier(&s(10, 5, 4, 1), &c), Tier::Neutral); // recent 25% fails 50, and good needs 30% recent
    }

    #[test]
    fn good_and_neutral() {
        let c = cfg();
        let s = |l, b, rl, rb| Stats { launches: l, bonds: b, recent_launches: rl, recent_bonds: rb };
        assert_eq!(tier(&s(4, 3, 2, 1), &c), Tier::Good); // 75% lifetime, 50% recent
        assert_eq!(tier(&s(10, 3, 5, 1), &c), Tier::Neutral); // 30% lifetime ok for good (>=25) but recent 20% < 30
        assert_eq!(tier(&s(2, 0, 2, 0), &c), Tier::Neutral); // too few launches to block
        // no recent launch: no recent evidence, never proven
        assert_eq!(tier(&s(10, 8, 0, 0), &c), Tier::Neutral);
    }

    #[test]
    fn five_launches_and_no_bond_is_blocked() {
        let c = cfg();
        assert_eq!(tier(&Stats { launches: 5, bonds: 0, recent_launches: 5, recent_bonds: 0 }, &c), Tier::Blocked);
        assert_eq!(tier(&Stats { launches: 4, bonds: 0, recent_launches: 4, recent_bonds: 0 }, &c), Tier::Neutral);
        assert_eq!(tier(&Stats { launches: 9, bonds: 1, recent_launches: 9, recent_bonds: 1 }, &c), Tier::Neutral);
    }

    #[test]
    fn the_table_is_built_from_create_and_migration_events() {
        let d = db();
        let now = 1_800_000_000_000i64;
        seed(&d, "A", 6, 4, now, 10.0);
        let s = stats_for(&d, &["A".into()], now, 30);
        assert_eq!((s.launches, s.bonds, s.recent_launches, s.recent_bonds), (6, 4, 6, 4));
        // a migration for a coin we never saw changes no creator but counts as a graduation
        record_migration(&d, "stranger", now);
        assert_eq!(stats_for(&d, &["A".into()], now, 30).bonds, 4);
        assert_eq!(launches_and_grads(&d, now - 20 * DAY_MS, now + DAY_MS).1, 5);
        // the recent window ignores old launches
        record_create(&d, "old", "A", now - 40 * DAY_MS + 5000);
        assert_eq!(stats_for(&d, &["A".into()], now, 30).recent_launches, 6);
    }

    #[test]
    fn building_until_enough_days_then_boost_and_block_act() {
        let d = db();
        let now = 1_800_000_000_000i64;
        // two days of history: building
        seed(&d, "P", 10, 7, now, 2.0);
        seed(&d, "Z", 6, 0, now, 2.0);
        let j = judge(&d, &cfg(), "P", "new-mint", now, 25);
        assert!(j.building);
        assert_eq!((j.boost_points, j.block.is_none()), (0.0, true), "no boost while building");
        assert_eq!(j.tier, Tier::Proven, "the tier is still computed and shown");
        let z = judge(&d, &cfg(), "Z", "new-mint", now, 25);
        assert!(z.building && z.block.is_none(), "no block while building");
        // a creator whose history reaches 5 days
        let d2 = db();
        seed(&d2, "P", 10, 7, now, 5.0);
        seed(&d2, "Z", 6, 0, now, 5.0);
        let j = judge(&d2, &cfg(), "P", "new-mint", now, 25);
        assert!(!j.building);
        assert_eq!(j.tier, Tier::Proven);
        assert!((j.boost_points - 4.0).abs() < 1e-9);
        let z = judge(&d2, &cfg(), "Z", "new-mint", now, 25);
        assert_eq!(z.tier, Tier::Blocked);
        assert!(z.block.as_deref().unwrap().contains("none reached the DEX"));
    }

    #[test]
    fn the_boost_is_bounded_by_the_hard_cap() {
        let d = db();
        let now = 1_800_000_000_000i64;
        seed(&d, "P", 10, 8, now, 6.0);
        let c = DeployerCfg { proven_boost_points: 50.0, ..cfg() };
        let j = judge(&d, &c, "P", "x", now, 25);
        assert!(j.boost_points <= DEPLOYER_BOOST_HARD_MAX + 1e-9 && j.boost_points > 0.0);
    }

    #[test]
    fn a_coins_own_create_event_is_not_an_earlier_launch() {
        let d = db();
        let now = 1_800_000_000_000i64;
        seed(&d, "Z", 4, 0, now, 6.0);
        record_create(&d, "this-one", "Z", now);
        // 4 earlier launches plus this coin: still not 5 earlier launches
        let j = judge(&d, &cfg(), "Z", "this-one", now, 25);
        assert_eq!(j.stats.launches, 4);
        assert_eq!(j.tier, Tier::Neutral);
    }

    #[test]
    fn funded_wallets_count_as_one_operator() {
        let d = db();
        let now = 1_800_000_000_000i64;
        // three wallets funded by one funder, each with 2 launches and no bond: together 6
        for (i, w) in ["W1", "W2", "W3"].iter().enumerate() {
            d.funder_put(w, "FUNDER", now - 5 * DAY_MS, 1, now, "ok");
            seed(&d, w, 2, 0, now, 6.0 + i as f64 * 0.01);
        }
        let j = judge(&d, &cfg(), "W1", "w1-new", now, 25);
        assert_eq!(j.stats.launches, 6);
        assert_eq!(j.tier, Tier::Blocked);
        // a hub funder (funds a crowd) does not merge wallets
        let j2 = judge(&d, &cfg(), "W1", "w1-new", now, 2);
        assert_eq!(j2.stats.launches, 2);
    }

    #[test]
    fn serial_launcher_skip_counts_other_coins_in_the_last_hour() {
        let d = db();
        let now = 1_800_000_000_000i64;
        record_create(&d, "a", "S", now - 50 * 60_000);
        record_create(&d, "b", "S", now - 20 * 60_000);
        record_create(&d, "c", "S", now - 2 * 3_600_000); // too old
        record_create(&d, "me", "S", now);
        assert_eq!(serial_other(&d, "S", "me", now, 60), 2);
        let j = judge(&d, &cfg(), "S", "me", now, 25);
        assert_eq!(j.serial_other, 2);
        assert!(j.serial_skip.as_deref().unwrap().contains("2 other coins in the last 60 minutes"));
        // one other coin is fine
        let k = judge(&d, &cfg(), "S", "b", now - 30 * 60_000, 25);
        assert_eq!(k.serial_other, 1);
        assert!(k.serial_skip.is_none());
        // off means no skip
        let off = DeployerCfg { serial_enabled: false, ..cfg() };
        assert!(judge(&d, &off, "S", "me", now, 25).serial_skip.is_none());
    }

    #[test]
    fn the_view_says_building_and_lists_tiers() {
        let d = db();
        let now = 1_800_000_000_000i64;
        seed(&d, "P", 10, 7, now, 1.0);
        let v = view(&d, &cfg(), now, 25);
        assert!(v.building && v.note.contains("Building"));
        assert_eq!(v.proven, 1);
        let d2 = db();
        seed(&d2, "P", 10, 7, now, 5.0);
        seed(&d2, "Z", 6, 0, now, 5.0);
        let v = view(&d2, &cfg(), now, 25);
        assert!(!v.building);
        assert_eq!((v.proven, v.blocked), (1, 1));
        assert_eq!(v.rows[0].tier, "proven");
    }
}
