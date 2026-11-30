//! Block-0 fee impact measurement (SPEC 6g). MEASUREMENT ONLY: nothing trades on it.
//!
//! pump.fun announced (kucoin, solanafloor and coingabbar, ANNOUNCEMENT level, rate not published in those articles) a flat fee on non-dev
//! buys made in the same block as a coin's creation, starting 2026-12-04, half of it going to the PUMP buyback and burn. If it works, the
//! supply of first-block snipers and bundles should drop. We log, for every coin that reaches the end of its first-minute watch, the
//! slot of its first buy and how many other wallets bought in the creation block and what share of the supply they got. The Lab panel
//! "Block-0 fee impact" compares the days before the start date with the days after. Coins only appear here once they reach the end of
//! the watch, so the shares are of watched coins, not of every launch.
//!
//! Graduation is read from our own migration events, so the newest days are still maturing: a coin needs time to bond.

use crate::config::Block0Cfg;
use crate::db::Db;
use crate::pump::{FeedMsg, Trade};
use crate::shield::ChainFacts;
use rusqlite::params;
use serde::{Deserialize, Serialize};

/// What one coin looked like at the creation block.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Obs {
    pub create_slot: u64,
    pub first_buy_slot: u64,
    pub block0_wallets: u32,
    pub block0_supply_pct: f64,
    /// False when the creation slot is unknown (the chain stage did not find it): the share is then not measured.
    pub known_slot: bool,
}

/// Pure: the creation block numbers of one coin from its trades and the creation-slot trades read from the chain.
pub fn measure(creator: &str, create_slot: Option<u64>, trades: &[Trade], launch_trades: &[Trade]) -> Obs {
    let first_buy_slot = launch_trades.iter().chain(trades.iter()).filter(|t| t.is_buy && t.user != creator && t.slot > 0).map(|t| t.slot).min().unwrap_or(0);
    let mut o = Obs { first_buy_slot, create_slot: create_slot.unwrap_or(0), ..Default::default() };
    if let Some(slot) = create_slot {
        let info = crate::strategies::CoinInfo { creator, launch_trades, create_slot: Some(slot), ..Default::default() };
        if let Some((w, pct)) = crate::strategies::block0(trades, &info) {
            o.block0_wallets = w;
            o.block0_supply_pct = (pct * 100.0).round() / 100.0;
            o.known_slot = true;
        }
    }
    o
}

pub fn observe(db: &Db, cfg: &Block0Cfg, t: &FeedMsg, trades: &[Trade], facts: &ChainFacts, now_ms: i64) {
    if !cfg.enabled {
        return;
    }
    let o = measure(&t.trader_public_key, facts.create_slot, trades, &facts.launch_trades);
    put(db, &t.mint, now_ms, &o);
}

pub fn put(db: &Db, mint: &str, now_ms: i64, o: &Obs) {
    db.with_conn(|c| {
        let _ = c.execute(
            "INSERT OR IGNORE INTO block0_obs(mint,ts,day,create_slot,first_buy_slot,block0_wallets,block0_supply_pct,known_slot) VALUES(?,?,?,?,?,?,?,?)",
            params![mint, now_ms, crate::timefmt::date_utc(now_ms), o.create_slot as i64, o.first_buy_slot as i64, o.block0_wallets as i64, o.block0_supply_pct, o.known_slot as i64],
        );
        let _ = c.execute("DELETE FROM block0_obs WHERE ts < ?", params![now_ms - 120 * 86_400_000]);
    });
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Period {
    pub label: String,
    pub days: u32,
    /// Coins logged, and how many of them had a known creation slot (the shares below use only those).
    pub coins: u32,
    pub measured: u32,
    /// Share of measured coins where at least `bundleMinWallets` other wallets traded in the creation block.
    pub bundled_pct: Option<f64>,
    pub mean_block0_supply_pct: Option<f64>,
    /// Median number of slots between the creation and the first buy by someone else (coins with a known creation slot and a first buy).
    pub median_first_buy_offset_slots: Option<f64>,
    /// Share of the logged coins that bonded (from our migration events). The newest days are still maturing.
    pub graduation_pct: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DayRow {
    pub day: String,
    pub coins: u32,
    pub bundled_pct: Option<f64>,
    pub graduation_pct: Option<f64>,
    pub after_fee: bool,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Block0View {
    pub enabled: bool,
    pub fee_start_date: String,
    pub started: bool,
    pub before: Period,
    pub after: Period,
    pub days: Vec<DayRow>,
    pub note: String,
}

struct Row {
    day: String,
    create_slot: i64,
    first_buy_slot: i64,
    wallets: u32,
    supply: f64,
    known: bool,
    bonded: bool,
}

fn median(v: &mut Vec<f64>) -> Option<f64> {
    if v.is_empty() {
        return None;
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    Some(if v.len() % 2 == 1 { v[v.len() / 2] } else { (v[v.len() / 2 - 1] + v[v.len() / 2]) / 2.0 })
}

fn r1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

fn period(label: &str, rows: &[&Row], bundle_min: u32) -> Period {
    let measured: Vec<&&Row> = rows.iter().filter(|r| r.known).collect();
    let mut days: Vec<&str> = rows.iter().map(|r| r.day.as_str()).collect();
    days.sort();
    days.dedup();
    let mut offs: Vec<f64> = measured.iter().filter(|r| r.first_buy_slot > 0 && r.create_slot > 0 && r.first_buy_slot >= r.create_slot).map(|r| (r.first_buy_slot - r.create_slot) as f64).collect();
    Period {
        label: label.into(),
        days: days.len() as u32,
        coins: rows.len() as u32,
        measured: measured.len() as u32,
        bundled_pct: if measured.is_empty() { None } else { Some(r1(measured.iter().filter(|r| r.wallets >= bundle_min).count() as f64 / measured.len() as f64 * 100.0)) },
        mean_block0_supply_pct: if measured.is_empty() { None } else { Some(r1(measured.iter().map(|r| r.supply).sum::<f64>() / measured.len() as f64)) },
        median_first_buy_offset_slots: median(&mut offs),
        graduation_pct: if rows.is_empty() { None } else { Some(r1(rows.iter().filter(|r| r.bonded).count() as f64 / rows.len() as f64 * 100.0)) },
    }
}

pub fn view(db: &Db, cfg: &Block0Cfg, now_ms: i64) -> Block0View {
    let rows: Vec<Row> = db.with_conn(|c| {
        let Ok(mut st) = c.prepare("SELECT b.day, b.create_slot, b.first_buy_slot, b.block0_wallets, b.block0_supply_pct, b.known_slot, COALESCE(d.bonded_ts,0)>0 FROM block0_obs b LEFT JOIN dep_launches d ON d.mint=b.mint ORDER BY b.ts") else { return vec![] };
        st.query_map([], |r| Ok(Row { day: r.get(0)?, create_slot: r.get(1)?, first_buy_slot: r.get(2)?, wallets: r.get::<_, i64>(3)? as u32, supply: r.get(4)?, known: r.get::<_, i64>(5)? != 0, bonded: r.get::<_, i64>(6)? != 0 })).map(|it| it.flatten().collect()).unwrap_or_default()
    });
    let started = crate::timefmt::date_utc(now_ms) >= cfg.fee_start_date;
    let before: Vec<&Row> = rows.iter().filter(|r| r.day < cfg.fee_start_date).collect();
    let after: Vec<&Row> = rows.iter().filter(|r| r.day >= cfg.fee_start_date).collect();
    let mut day_names: Vec<String> = rows.iter().map(|r| r.day.clone()).collect();
    day_names.sort();
    day_names.dedup();
    let days: Vec<DayRow> = day_names
        .iter()
        .rev()
        .take(14)
        .map(|d| {
            let rs: Vec<&Row> = rows.iter().filter(|r| &r.day == d).collect();
            let p = period("", &rs, cfg.bundle_min_wallets);
            DayRow { day: d.clone(), coins: p.coins, bundled_pct: p.bundled_pct, graduation_pct: p.graduation_pct, after_fee: *d >= cfg.fee_start_date }
        })
        .collect();
    let note = if !started {
        format!("The block-0 fee starts on {} (announced, the rate is not published yet). Until then this is the baseline: {} watched coins logged so far. After that date the two columns can be compared.", cfg.fee_start_date, before.len())
    } else if after.is_empty() {
        "The fee has started but no coin has been logged since. Leave the app running.".to_string()
    } else {
        "Before and after the start date, from our own logs. It shows what changed, not why: the market also moves day to day. Coins that reach the end of the first-minute watch only. The newest days' graduation rate is still maturing.".to_string()
    };
    Block0View { enabled: cfg.enabled, fee_start_date: cfg.fee_start_date.clone(), started, before: period("Before the fee", &before, cfg.bundle_min_wallets), after: period("After the fee", &after, cfg.bundle_min_wallets), days, note }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tr(user: &str, buy: bool, slot: u64, sig: &str, tokens: f64) -> Trade {
        Trade { mint: "M".into(), user: user.into(), is_buy: buy, sol: 1.0, tokens, slot, signature: sig.into(), recv_ms: 0, v_sol: 30.0, v_tokens: 1e9, real_sol: 0.0, mayhem: false, non_sol_quote: false, holder_reward: false }
    }

    #[test]
    fn measures_the_first_buy_slot_and_the_creation_block_share() {
        let launch = vec![tr("a", true, 100, "s1", 1e7 * 1e6), tr("b", true, 100, "s2", 2e7 * 1e6), tr("CREATOR", true, 100, "s0", 5e7 * 1e6)];
        let live = vec![tr("c", true, 103, "s3", 1.0)];
        let o = measure("CREATOR", Some(100), &live, &launch);
        assert_eq!((o.first_buy_slot, o.create_slot, o.block0_wallets, o.known_slot), (100, 100, 2, true));
        assert!(o.block0_supply_pct > 0.0);
        // the creator's own buy is not the first buy by someone else
        let only_creator = vec![tr("CREATOR", true, 100, "s0", 1.0)];
        assert_eq!(measure("CREATOR", Some(100), &[tr("c", true, 105, "s9", 1.0)], &only_creator).first_buy_slot, 105);
    }

    #[test]
    fn an_unknown_creation_slot_is_not_measured() {
        let o = measure("CREATOR", None, &[tr("c", true, 105, "s9", 1.0)], &[]);
        assert!(!o.known_slot);
        assert_eq!(o.block0_wallets, 0);
        assert_eq!(o.first_buy_slot, 105);
    }

    fn put_day(db: &Db, day_ms: i64, n: u32, bundled: u32, bonded: u32, prefix: &str) {
        for i in 0..n {
            let mint = format!("{prefix}{i}");
            let o = Obs { create_slot: 100, first_buy_slot: 100 + (i % 3) as u64, block0_wallets: if i < bundled { 6 } else { 0 }, block0_supply_pct: if i < bundled { 20.0 } else { 0.0 }, known_slot: true };
            put(db, &mint, day_ms + i as i64, &o);
            crate::deployers::record_create(db, &mint, "c", day_ms + i as i64);
            if i < bonded {
                crate::deployers::record_migration(db, &mint, day_ms + 1_000_000);
            }
        }
    }

    #[test]
    fn before_and_after_the_fee_date_are_compared() {
        let db = Db::open(":memory:").unwrap();
        let cfg = Block0Cfg::default();
        let d = |date: &str| -> i64 { // midnight UTC of a date inside the test window
            let base = 1_785_542_400_000i64; // 2026-08-01
            let mut ms = base;
            while crate::timefmt::date_utc(ms) != date {
                ms += 86_400_000;
            }
            ms + 3_600_000
        };
        put_day(&db, d("2026-11-30"), 10, 6, 1, "a");
        put_day(&db, d("2026-12-01"), 10, 4, 0, "b");
        put_day(&db, d("2026-12-05"), 10, 1, 2, "c");
        let v = view(&db, &cfg, d("2026-12-06"));
        assert!(v.started);
        assert_eq!((v.before.coins, v.before.days, v.after.coins, v.after.days), (20, 2, 10, 1));
        assert_eq!(v.before.bundled_pct, Some(50.0));
        assert_eq!(v.after.bundled_pct, Some(10.0));
        assert_eq!(v.before.graduation_pct, Some(5.0));
        assert_eq!(v.after.graduation_pct, Some(20.0));
        assert_eq!(v.days.len(), 3);
        assert!(v.days[0].after_fee && !v.days[2].after_fee);
        assert_eq!(v.before.median_first_buy_offset_slots, Some(1.0));
    }

    #[test]
    fn before_the_start_date_it_is_a_baseline() {
        let db = Db::open(":memory:").unwrap();
        let cfg = Block0Cfg::default();
        put_day(&db, 1_795_000_000_000, 4, 1, 0, "a");
        let v = view(&db, &cfg, 1_795_000_000_000 + 86_400_000);
        assert!(!v.started);
        assert!(v.note.contains("baseline") && v.note.contains("2026-12-04"));
        assert_eq!(v.after.coins, 0);
        assert_eq!(v.after.bundled_pct, None);
    }

    #[test]
    fn observe_respects_the_switch_and_writes_once_per_coin() {
        let db = Db::open(":memory:").unwrap();
        let msg = FeedMsg { mint: "M1".into(), trader_public_key: "CREATOR".into(), ..Default::default() };
        let facts = ChainFacts { create_slot: Some(100), launch_trades: vec![tr("a", true, 100, "s1", 1.0)], ..Default::default() };
        observe(&db, &Block0Cfg { enabled: false, ..Block0Cfg::default() }, &msg, &[], &facts, 1_000);
        assert_eq!(db.with_conn(|c| c.query_row("SELECT COUNT(*) FROM block0_obs", [], |r| r.get::<_, i64>(0)).unwrap()), 0);
        observe(&db, &Block0Cfg::default(), &msg, &[], &facts, 1_000);
        observe(&db, &Block0Cfg::default(), &msg, &[], &facts, 2_000);
        assert_eq!(db.with_conn(|c| c.query_row("SELECT COUNT(*) FROM block0_obs", [], |r| r.get::<_, i64>(0)).unwrap()), 1);
    }
}
