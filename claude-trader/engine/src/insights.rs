//! One view for the SPEC 6g panels: launch metadata, deployer reputation, block-0 fee impact and the post-grad-boost lane.

use crate::block0::Block0View;
use crate::boost_lane::{BoostLane, BoostView};
use crate::config::Config;
use crate::db::Db;
use crate::deployers::DeployerView;
use rusqlite::params;
use serde::{Deserialize, Serialize};

/// What the launch metadata boost did over the last day, from the `launch-meta` decision rows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct LaunchBoostView {
    pub enabled: bool,
    pub max_points: f64,
    pub coins: u32,
    pub telegram_pct: f64,
    pub mean_socials: f64,
    pub over_mcap_pct: f64,
    pub mean_boost: f64,
    pub serial_skips: u32,
    pub creator_blocks: u32,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct InsightsView {
    pub ts: i64,
    pub launch_boost: LaunchBoostView,
    pub deployers: DeployerView,
    pub block0: Block0View,
    pub boost: BoostView,
    pub demo: bool,
}

pub fn launch_boost_view(db: &Db, cfg: &Config, now_ms: i64) -> LaunchBoostView {
    let rows: Vec<String> = db.with_conn(|c| {
        let Ok(mut st) = c.prepare("SELECT detail FROM decisions WHERE stage='launch-meta' AND ts>? ORDER BY id DESC LIMIT 5000") else { return vec![] };
        st.query_map(params![now_ms - 86_400_000], |r| r.get::<_, String>(0)).map(|it| it.flatten().collect()).unwrap_or_default()
    });
    let vals: Vec<serde_json::Value> = rows.iter().filter_map(|j| serde_json::from_str(j).ok()).collect();
    let n = vals.len() as f64;
    let share = |f: &dyn Fn(&serde_json::Value) -> bool| if n == 0.0 { 0.0 } else { (vals.iter().filter(|v| f(v)).count() as f64 / n * 1000.0).round() / 10.0 };
    let min_mcap = cfg.launch_boost.min_initial_mcap_sol;
    LaunchBoostView {
        enabled: cfg.launch_boost.enabled,
        max_points: cfg.launch_boost.max_points,
        coins: vals.len() as u32,
        telegram_pct: share(&|v| v["telegram"].as_bool().unwrap_or(false)),
        mean_socials: if n == 0.0 { 0.0 } else { (vals.iter().map(|v| v["socials"].as_f64().unwrap_or(0.0)).sum::<f64>() / n * 100.0).round() / 100.0 },
        over_mcap_pct: share(&|v| v["initMcapSol"].as_f64().unwrap_or(0.0) > min_mcap),
        mean_boost: if n == 0.0 { 0.0 } else { (vals.iter().map(|v| v["launchBoost"].as_f64().unwrap_or(0.0)).sum::<f64>() / n * 100.0).round() / 100.0 },
        serial_skips: vals.iter().filter(|v| v["serialSkip"].as_bool().unwrap_or(false)).count() as u32,
        creator_blocks: vals.iter().filter(|v| v["block"].as_bool().unwrap_or(false)).count() as u32,
        note: "A Telegram link, the number of social links and an initial market cap over 30 SOL add up to 8 points of score (never more), and never carry a coin over the bar alone. Source: a 2026 study of 832,941 launches whose own corrections say the Telegram and market cap effects are lower bounds and the social count an upper bound. Every coin's numbers are logged so the learning loop can check them.".into(),
    }
}

pub fn build(db: &Db, cfg: &Config, boost: &BoostLane, now_ms: i64) -> InsightsView {
    InsightsView {
        ts: now_ms,
        launch_boost: launch_boost_view(db, cfg, now_ms),
        deployers: crate::deployers::view(db, &cfg.deployers, now_ms, cfg.filters.funder.hub_creators as usize),
        block0: crate::block0::view(db, &cfg.block0, now_ms),
        boost: boost.view(cfg.strategies.lab.min_trades, cfg.learning.bootstrap_resamples),
        demo: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::DecisionRow;

    #[test]
    fn the_launch_boost_summary_reads_the_logged_rows() {
        let db = Db::open(":memory:").unwrap();
        let now = 1_800_000_000_000i64;
        let row = |tg: bool, soc: u8, mc: f64, boost: f64, serial: bool, block: bool| DecisionRow { ts: now - 1000, mint: "m".into(), symbol: "S".into(), stage: "launch-meta".into(), outcome: "pass".into(), reason: String::new(), detail: serde_json::json!({"telegram": tg, "socials": soc, "initMcapSol": mc, "launchBoost": boost, "serialSkip": serial, "block": block}).to_string(), verdict: String::new() };
        db.insert_decision(&row(true, 3, 40.0, 8.0, false, false));
        db.insert_decision(&row(false, 0, 28.0, 0.0, true, false));
        db.insert_decision(&row(false, 1, 31.0, 4.0, false, true));
        let mut old = row(true, 3, 40.0, 8.0, false, false);
        old.ts = now - 3 * 86_400_000;
        db.insert_decision(&old);
        let v = launch_boost_view(&db, &Config::from_json(include_str!("../../config.json")).unwrap(), now);
        assert_eq!(v.coins, 3, "the old row is not in the last day");
        assert_eq!((v.telegram_pct, v.over_mcap_pct, v.serial_skips, v.creator_blocks), (33.3, 66.7, 1, 1));
        assert!((v.mean_socials - 1.33).abs() < 0.01 && (v.mean_boost - 4.0).abs() < 0.01);
    }

    #[test]
    fn the_whole_view_builds_on_an_empty_database() {
        let db = std::sync::Arc::new(Db::open(":memory:").unwrap());
        let cfg = Config::from_json(include_str!("../../config.json")).unwrap();
        let lane = BoostLane::new(cfg.post_grad_boost.clone(), cfg.fees.clone(), db.clone(), std::sync::Arc::new(NoChain), std::sync::Arc::new(NoPools));
        let v = build(&db, &cfg, &lane, 1_800_000_000_000);
        assert!(v.deployers.building && v.deployers.rows.is_empty());
        assert_eq!(v.boost.status, "not observed");
        assert!(!v.block0.started || v.block0.after.coins == 0);
        // it serialises for the app
        let j = serde_json::to_string(&v).unwrap();
        assert!(j.contains("\"launchBoost\"") && j.contains("\"deployers\"") && j.contains("\"block0\"") && j.contains("\"boost\""));
    }

    struct NoChain;
    #[async_trait::async_trait]
    impl crate::boost_lane::Chain for NoChain {
        async fn signatures(&self, _: &str, _: u32) -> Result<Vec<String>, String> {
            Ok(vec![])
        }
        async fn transaction(&self, _: &str) -> Result<serde_json::Value, String> {
            Err("none".into())
        }
    }
    struct NoPools;
    #[async_trait::async_trait]
    impl crate::boost_lane::Pools for NoPools {
        async fn pool(&self, _: &str) -> Result<crate::boost_lane::PoolState, String> {
            Err("none".into())
        }
    }
}
