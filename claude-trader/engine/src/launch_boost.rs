//! Launch metadata score boost (SPEC 6g). PAPER ONLY, a boost and never a lane.
//!
//! Source: arXiv 2607.02823 (832,941 launches; evidence level DATA, with the authors' corrigenda: the Telegram and initial market cap
//! effects are lower bounds, the social count is an upper bound, and the "24 h" graduation rate is really about 6 minutes of
//! graduations). Telegram link: 1.485% of coins graduated against 0.166% without (hazard ratio 5.40). Initial market cap over 30 SOL:
//! hazard ratio 4.51. No social links: 0.110% against 1.919% with all three. Effects shrink on fresh samples, so the boost is small:
//! at most 8 points out of 100, it never lets a coin over the bar alone, and the learning loop may move it by 20% (never above 8).
//!
//! The points reach the shared picker (the momentum score) directly. The strategy lanes have no 0 to 100 score, so for them the same
//! points lower the lane's buyer-count bar by that many percent (at most 8%). Both are logged as features on every coin.

use crate::config::{LaunchBoostCfg, LAUNCH_BOOST_HARD_MAX};
use crate::shield::rules::SocialLinks;
use serde::{Deserialize, Serialize};

/// What we know about the launch itself.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchFacts {
    pub telegram: bool,
    /// Website, X and Telegram links present (0 to 3).
    pub socials: u8,
    pub init_mcap_sol: f64,
}

pub fn facts(links: &SocialLinks, init_mcap_sol: f64) -> LaunchFacts {
    let has = |s: &str| !s.trim().is_empty();
    let socials = [&links.website, &links.twitter, &links.telegram].iter().filter(|s| has(s)).count() as u8;
    LaunchFacts { telegram: has(&links.telegram), socials, init_mcap_sol }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Boost {
    pub points: f64,
    pub telegram_pts: f64,
    pub socials_pts: f64,
    pub mcap_pts: f64,
}

/// The boost for a coin. Pure. Never above `LAUNCH_BOOST_HARD_MAX` whatever the config or the learning loop says.
pub fn boost(f: &LaunchFacts, c: &LaunchBoostCfg) -> Boost {
    if !c.enabled {
        return Boost::default();
    }
    let max = c.max_points.clamp(0.0, LAUNCH_BOOST_HARD_MAX);
    let total = c.telegram_share + c.socials_share + c.mcap_share;
    if total <= 0.0 || max <= 0.0 {
        return Boost::default();
    }
    let unit = max / total;
    let telegram_pts = if f.telegram { c.telegram_share * unit } else { 0.0 };
    let socials_pts = c.socials_share * unit * (f.socials.min(3) as f64 / 3.0);
    let mcap_pts = if f.init_mcap_sol > c.min_initial_mcap_sol { c.mcap_share * unit } else { 0.0 };
    let r = |x: f64| (x * 100.0).round() / 100.0;
    let points = (telegram_pts + socials_pts + mcap_pts).min(max);
    Boost { points: r(points), telegram_pts: r(telegram_pts), socials_pts: r(socials_pts), mcap_pts: r(mcap_pts) }
}

/// How a strategy lane uses the points: its buyer-count bar is lowered by that many percent (at least 1 stays). 0 points change nothing.
pub fn relieve(n: u32, points: f64) -> u32 {
    if points <= 0.0 || n <= 1 {
        return n;
    }
    let p = points.min(LAUNCH_BOOST_HARD_MAX + crate::config::DEPLOYER_BOOST_HARD_MAX);
    ((n as f64 * (1.0 - p / 100.0)).ceil() as u32).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn links(w: &str, x: &str, t: &str) -> SocialLinks {
        SocialLinks { website: w.into(), twitter: x.into(), telegram: t.into(), ..Default::default() }
    }

    #[test]
    fn counts_the_three_links_and_the_telegram_flag() {
        let f = facts(&links("https://a.io", "https://x.com/a", "https://t.me/a"), 31.0);
        assert_eq!((f.socials, f.telegram), (3, true));
        let f = facts(&links("", "https://x.com/a", ""), 30.0);
        assert_eq!((f.socials, f.telegram), (1, false));
        assert_eq!(facts(&links("", "  ", ""), 0.0).socials, 0);
    }

    #[test]
    fn full_marks_give_exactly_eight_points_and_never_more() {
        let c = LaunchBoostCfg::default();
        let b = boost(&LaunchFacts { telegram: true, socials: 3, init_mcap_sol: 45.0 }, &c);
        assert!((b.points - 8.0).abs() < 1e-9, "{b:?}");
        // a config or a learned value above the hard cap is clamped
        let big = LaunchBoostCfg { max_points: 50.0, ..c.clone() };
        assert!(boost(&LaunchFacts { telegram: true, socials: 3, init_mcap_sol: 45.0 }, &big).points <= 8.0 + 1e-9);
    }

    #[test]
    fn no_links_and_a_small_launch_get_nothing() {
        let c = LaunchBoostCfg::default();
        assert_eq!(boost(&LaunchFacts { telegram: false, socials: 0, init_mcap_sol: 28.0 }, &c).points, 0.0);
        // exactly 30 SOL is not over the line
        assert_eq!(boost(&LaunchFacts { telegram: false, socials: 0, init_mcap_sol: 30.0 }, &c).mcap_pts, 0.0);
    }

    #[test]
    fn each_part_counts_on_its_own() {
        let c = LaunchBoostCfg::default();
        let tg = boost(&LaunchFacts { telegram: true, socials: 0, init_mcap_sol: 0.0 }, &c);
        assert!((tg.points - 3.0).abs() < 1e-9);
        let two = boost(&LaunchFacts { telegram: false, socials: 2, init_mcap_sol: 0.0 }, &c);
        assert!((two.points - 2.0).abs() < 1e-9);
        let mc = boost(&LaunchFacts { telegram: false, socials: 0, init_mcap_sol: 31.0 }, &c);
        assert!((mc.points - 2.0).abs() < 1e-9);
    }

    #[test]
    fn the_learning_range_is_within_20_percent_and_off_means_zero() {
        let c = LaunchBoostCfg { max_points: 6.4, ..LaunchBoostCfg::default() };
        let b = boost(&LaunchFacts { telegram: true, socials: 3, init_mcap_sol: 45.0 }, &c);
        assert!((b.points - 6.4).abs() < 1e-9);
        let off = LaunchBoostCfg { enabled: false, ..LaunchBoostCfg::default() };
        assert_eq!(boost(&LaunchFacts { telegram: true, socials: 3, init_mcap_sol: 45.0 }, &off).points, 0.0);
    }

    #[test]
    fn a_lane_bar_is_lowered_by_the_points_in_percent_and_never_below_one() {
        assert_eq!(relieve(25, 0.0), 25);
        assert_eq!(relieve(25, 8.0), 23);
        assert_eq!(relieve(40, 8.0), 37);
        assert_eq!(relieve(1, 8.0), 1);
        assert_eq!(relieve(2, 8.0), 2);
        assert!(relieve(25, 8.0) >= 23);
    }
}
