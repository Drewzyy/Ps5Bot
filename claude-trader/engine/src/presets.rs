//! Trader presets: the Axiom filter sets two traders state they use (SOURCED CLAIMS, not verified results).
//!
//! - Setuh ("How I Turned $50 into $500,000"): new pairs minimum market cap $7k; final stretch age at most 40 min, dev at most 5%,
//!   insiders at most 20%, pro traders at least 10, minimum market cap $8k.
//! - TJR and Insentos: new pairs minimum volume $50; final stretch minimum market cap $15k; migrated minimum liquidity $1k and
//!   minimum market cap $35k; global fees paid at least 1.5 SOL.
//!
//! A lane can run "behind" a preset (`laneOptions.<lane>.preset`, or Settings > Strategy Lab > Trader presets): after the lane's own
//! rule says enter, the preset must pass too. Our lanes buy on the bonding curve only, so the "migrated" filters are written and
//! tested but no lane reaches that stage. USD lines use the SOL price the app holds (about $150 when it could not be read).
//!
//! Honest approximations: Axiom's "pro traders" is a list of wallets that trade well; we have no such list, so the count of real
//! traders (wallets that are not the creator and have fewer than `proTraderBotTradeCount` trades on the coin, the same reading as the
//! Setuh dip lane) stands in for it. Insiders are measured only after the Scam Shield holder read; where they are not measured (the
//! Lab replay) that one filter is skipped and the note says so, every other filter still applies.

use crate::config::PresetsCfg;
use crate::pump::{Trade, SUPPLY_TOKENS};
use crate::strategies::CoinInfo;
use std::collections::HashMap;

pub const SETUH: &str = "setuh";
pub const TJR: &str = "tjr";

/// Plain label for the UI.
pub fn label(preset: &str) -> &'static str {
    match preset {
        SETUH => "Setuh preset",
        TJR => "TJR and Insentos preset",
        _ => "No preset",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    NewPairs,
    FinalStretch,
    Migrated,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PresetInput {
    pub stage: Stage,
    pub mcap_usd: f64,
    pub volume_usd: f64,
    pub age_mins: f64,
    pub creator_pct: f64,
    pub insiders_pct: Option<f64>,
    pub real_traders: u32,
    pub fees_sol: f64,
    pub liquidity_usd: f64,
}

pub fn stage_of(progress_pct: f64, final_stretch_from_pct: f64) -> Stage {
    if progress_pct >= 100.0 {
        Stage::Migrated
    } else if progress_pct >= final_stretch_from_pct {
        Stage::FinalStretch
    } else {
        Stage::NewPairs
    }
}

/// Measure a coin for a preset from its trades.
pub fn input_from(cfg: &PresetsCfg, trades: &[Trade], c: &CoinInfo, now_ms: i64) -> Option<PresetInput> {
    let last = trades.iter().filter(|t| t.recv_ms <= now_ms).max_by_key(|t| (t.slot, t.recv_ms))?;
    let usd = if c.sol_usd > 0.0 { c.sol_usd } else { 150.0 };
    let fee = if c.fee_pct > 0.0 { c.fee_pct } else { 1.25 };
    let progress = last.real_sol / crate::curve::GRADUATION_REAL_SOL * 100.0;
    let volume: f64 = trades.iter().filter(|t| t.recv_ms <= now_ms).map(|t| t.sol).sum();
    let mut counts: HashMap<&str, u32> = HashMap::new();
    for t in trades.iter().filter(|t| t.recv_ms <= now_ms && t.user != c.creator) {
        *counts.entry(t.user.as_str()).or_default() += 1;
    }
    let bot_at = cfg.setuh.pro_trader_bot_trade_count.max(2);
    Some(PresetInput {
        stage: stage_of(progress, cfg.final_stretch_from_pct),
        mcap_usd: last.price() * SUPPLY_TOKENS * usd,
        volume_usd: volume * usd,
        age_mins: (now_ms - c.t0) as f64 / 60_000.0,
        creator_pct: crate::setups::creator_pct(trades, c),
        insiders_pct: c.insiders_pct,
        real_traders: counts.values().filter(|n| **n < bot_at).count() as u32,
        fees_sol: volume * fee / 100.0,
        liquidity_usd: last.v_sol * usd,
    })
}

/// Run one preset. Ok(note) when it passes, Err(plain reason) when a filter fails.
pub fn check(preset: &str, cfg: &PresetsCfg, i: &PresetInput) -> Result<String, String> {
    match preset {
        SETUH => {
            let s = &cfg.setuh;
            match i.stage {
                Stage::NewPairs => {
                    if i.mcap_usd < s.new_pairs_min_mcap_usd {
                        return Err(format!("Setuh preset, new pairs: market cap ${:.0} (needs ${:.0})", i.mcap_usd, s.new_pairs_min_mcap_usd));
                    }
                    Ok(format!("Setuh preset, new pairs: market cap ${:.0}", i.mcap_usd))
                }
                Stage::FinalStretch | Stage::Migrated => {
                    if i.age_mins > s.final_stretch_max_age_mins {
                        return Err(format!("Setuh preset, final stretch: {:.0} min old (limit {:.0})", i.age_mins, s.final_stretch_max_age_mins));
                    }
                    if i.creator_pct > s.final_stretch_max_dev_pct {
                        return Err(format!("Setuh preset, final stretch: dev holds {:.1}% (limit {:.0}%)", i.creator_pct, s.final_stretch_max_dev_pct));
                    }
                    let ins = match i.insiders_pct {
                        Some(p) if p > s.final_stretch_max_insiders_pct => return Err(format!("Setuh preset, final stretch: insiders hold {p:.0}% (limit {:.0}%)", s.final_stretch_max_insiders_pct)),
                        Some(p) => format!("insiders {p:.0}%"),
                        None => "insiders not measured, that filter skipped".to_string(),
                    };
                    if i.real_traders < s.final_stretch_min_pro_traders {
                        return Err(format!("Setuh preset, final stretch: {} real traders (needs {}; pro traders approximated)", i.real_traders, s.final_stretch_min_pro_traders));
                    }
                    if i.mcap_usd < s.final_stretch_min_mcap_usd {
                        return Err(format!("Setuh preset, final stretch: market cap ${:.0} (needs ${:.0})", i.mcap_usd, s.final_stretch_min_mcap_usd));
                    }
                    Ok(format!("Setuh preset, final stretch: {:.0} min, dev {:.1}%, {ins}, {} real traders, market cap ${:.0}", i.age_mins, i.creator_pct, i.real_traders, i.mcap_usd))
                }
            }
        }
        TJR => {
            let t = &cfg.tjr;
            match i.stage {
                Stage::NewPairs => {
                    if i.volume_usd < t.new_pairs_min_volume_usd {
                        return Err(format!("TJR preset, new pairs: volume ${:.0} (needs ${:.0})", i.volume_usd, t.new_pairs_min_volume_usd));
                    }
                    Ok(format!("TJR preset, new pairs: volume ${:.0}", i.volume_usd))
                }
                Stage::FinalStretch => {
                    if i.mcap_usd < t.final_stretch_min_mcap_usd {
                        return Err(format!("TJR preset, final stretch: market cap ${:.0} (needs ${:.0})", i.mcap_usd, t.final_stretch_min_mcap_usd));
                    }
                    if i.fees_sol < t.min_global_fees_sol {
                        return Err(format!("TJR preset, final stretch: global fees {:.2} SOL (needs {})", i.fees_sol, t.min_global_fees_sol));
                    }
                    Ok(format!("TJR preset, final stretch: market cap ${:.0}, fees {:.2} SOL", i.mcap_usd, i.fees_sol))
                }
                Stage::Migrated => {
                    if i.liquidity_usd < t.migrated_min_liquidity_usd || i.mcap_usd < t.migrated_min_mcap_usd {
                        return Err(format!("TJR preset, migrated: liquidity ${:.0} and market cap ${:.0} (need ${:.0} and ${:.0})", i.liquidity_usd, i.mcap_usd, t.migrated_min_liquidity_usd, t.migrated_min_mcap_usd));
                    }
                    if i.fees_sol < t.min_global_fees_sol {
                        return Err(format!("TJR preset, migrated: global fees {:.2} SOL (needs {})", i.fees_sol, t.min_global_fees_sol));
                    }
                    Ok("TJR preset, migrated: passed".to_string())
                }
            }
        }
        _ => Ok(String::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(stage: Stage) -> PresetInput {
        PresetInput { stage, mcap_usd: 20_000.0, volume_usd: 300.0, age_mins: 12.0, creator_pct: 2.0, insiders_pct: Some(10.0), real_traders: 14, fees_sol: 2.0, liquidity_usd: 5000.0 }
    }

    #[test]
    fn stages_follow_progress() {
        assert_eq!(stage_of(10.0, 40.0), Stage::NewPairs);
        assert_eq!(stage_of(40.0, 40.0), Stage::FinalStretch);
        assert_eq!(stage_of(100.0, 40.0), Stage::Migrated);
    }

    #[test]
    fn setuh_new_pairs_needs_7k_and_final_stretch_needs_age_dev_insiders_traders_and_8k() {
        let c = PresetsCfg::default();
        assert!(check(SETUH, &c, &input(Stage::NewPairs)).is_ok());
        assert!(check(SETUH, &c, &PresetInput { mcap_usd: 6_900.0, ..input(Stage::NewPairs) }).is_err());
        assert!(check(SETUH, &c, &input(Stage::FinalStretch)).is_ok());
        for bad in [
            PresetInput { age_mins: 41.0, ..input(Stage::FinalStretch) },
            PresetInput { creator_pct: 5.5, ..input(Stage::FinalStretch) },
            PresetInput { insiders_pct: Some(21.0), ..input(Stage::FinalStretch) },
            PresetInput { real_traders: 9, ..input(Stage::FinalStretch) },
            PresetInput { mcap_usd: 7_900.0, ..input(Stage::FinalStretch) },
        ] {
            assert!(check(SETUH, &c, &bad).is_err(), "{bad:?}");
        }
        // insiders not measured: that one filter is skipped and the note says so
        let note = check(SETUH, &c, &PresetInput { insiders_pct: None, ..input(Stage::FinalStretch) }).unwrap();
        assert!(note.contains("not measured"), "{note}");
    }

    #[test]
    fn tjr_needs_50_dollars_of_volume_15k_and_fees_and_the_migrated_lines() {
        let c = PresetsCfg::default();
        assert!(check(TJR, &c, &input(Stage::NewPairs)).is_ok());
        assert!(check(TJR, &c, &PresetInput { volume_usd: 49.0, ..input(Stage::NewPairs) }).is_err());
        assert!(check(TJR, &c, &input(Stage::FinalStretch)).is_ok());
        assert!(check(TJR, &c, &PresetInput { mcap_usd: 14_000.0, ..input(Stage::FinalStretch) }).is_err());
        assert!(check(TJR, &c, &PresetInput { fees_sol: 1.0, ..input(Stage::FinalStretch) }).is_err());
        let mig = PresetInput { mcap_usd: 40_000.0, liquidity_usd: 1_500.0, ..input(Stage::Migrated) };
        assert!(check(TJR, &c, &mig).is_ok());
        assert!(check(TJR, &c, &PresetInput { liquidity_usd: 900.0, ..mig.clone() }).is_err());
        assert!(check(TJR, &c, &PresetInput { mcap_usd: 30_000.0, ..mig }).is_err());
    }

    #[test]
    fn no_preset_always_passes() {
        assert!(check("none", &PresetsCfg::default(), &input(Stage::NewPairs)).is_ok());
    }
}
