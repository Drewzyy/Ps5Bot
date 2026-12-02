//! Added paper lanes (SPEC 6d, second batch): sweep-reclaim, bos-fvg, proof-momentum, dip-reclaim, attention-early,
//! attention-early-clean and quick-scalp. PAPER ONLY. Pure rules like `strategies.rs`: each function looks at the trades known at
//! `now_ms` and answers wait, reject or enter, and the live watcher and the backtester call the same code.
//!
//! Honest status of every rule here: the first two are ADAPTATIONS of forex and futures ideas (liquidity sweep, break of structure,
//! fair value gap) that have no proven edge on bonding curves; proof-momentum and dip-reclaim are generic heuristics (the research on
//! the streamer they were first filed under found no actual rules from him); the attention and scalp lanes are inspired by what
//! traders said in public, none of whom published exact rules. Every threshold is our own untested starting guess.

use crate::config::{AttentionClean, AttentionEarly, BosFvg, DipReclaim, MetaBeta, MetaRunnerDip, MomentumRef, MontyDip, PresetMomentum, ProofMomentum, QuickScalp, SetuhDip, Strategies, SweepReclaim, XThesis};
use crate::curve::GRADUATION_REAL_SOL;
use crate::position::Plan;
use crate::pump::{Trade, SUPPLY_TOKENS};
use crate::strategies::{CoinInfo, Verdict};
use std::collections::HashSet;

/// What a rule found: the plain reason and the levels fixed at the signal (None for the lanes whose exits are plain percentages).
#[derive(Debug, Clone, PartialEq)]
pub struct Setup {
    pub reason: String,
    pub plan: Option<Plan>,
}

pub type Out = Result<Setup, Verdict>;

fn wait<T>(s: impl Into<String>) -> Result<T, Verdict> {
    Err(Verdict::Wait(s.into()))
}
fn reject<T>(s: impl Into<String>) -> Result<T, Verdict> {
    Err(Verdict::Reject(s.into()))
}

// ------------------------------------------------------------------ candles

/// One finished candle. Candles start at the coin's creation time (`t0`), so their edges fall on whole seconds of the coin's age.
#[derive(Debug, Clone, PartialEq)]
pub struct Candle {
    pub start_ms: i64,
    pub end_ms: i64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub buy_sol: f64,
    pub sell_sol: f64,
    pub real_sol: f64,
}

impl Candle {
    pub fn body(&self) -> f64 {
        (self.close - self.open).abs()
    }
}

/// Finished candles of `width_ms` up to `now_ms` (a candle counts once its end is at or before `now_ms`). A stretch with no trades
/// becomes flat candles at the last close with no volume, so "the last 12 candles" always means the last 12 slots of time.
pub fn candles(trades: &[Trade], t0: i64, width_ms: i64, now_ms: i64) -> Vec<Candle> {
    if width_ms <= 0 {
        return vec![];
    }
    let mut v: Vec<&Trade> = trades.iter().filter(|t| t.recv_ms <= now_ms && t.recv_ms >= t0 && t.price() > 0.0).collect();
    v.sort_by_key(|t| (t.recv_ms, t.slot));
    let Some(first) = v.first() else { return vec![] };
    let last_done = (now_ms - t0).div_euclid(width_ms) - 1; // index of the last finished slot
    let first_slot = (first.recv_ms - t0).div_euclid(width_ms);
    let mut out: Vec<Candle> = vec![];
    let mut i = 0usize;
    for slot in first_slot..=last_done {
        let (from, to) = (t0 + slot * width_ms, t0 + (slot + 1) * width_ms);
        let mut c: Option<Candle> = None;
        while i < v.len() && v[i].recv_ms < to {
            let t = v[i];
            i += 1;
            let p = t.price();
            let c2 = c.get_or_insert(Candle { start_ms: from, end_ms: to, open: p, high: p, low: p, close: p, buy_sol: 0.0, sell_sol: 0.0, real_sol: t.real_sol });
            c2.high = c2.high.max(p);
            c2.low = c2.low.min(p);
            c2.close = p;
            c2.real_sol = t.real_sol;
            if t.is_buy {
                c2.buy_sol += t.sol;
            } else {
                c2.sell_sol += t.sol;
            }
        }
        match c {
            Some(c) => out.push(c),
            None => {
                let (p, r) = out.last().map(|c| (c.close, c.real_sol)).unwrap_or((0.0, 0.0));
                if p > 0.0 {
                    out.push(Candle { start_ms: from, end_ms: to, open: p, high: p, low: p, close: p, buy_sol: 0.0, sell_sol: 0.0, real_sol: r });
                }
            }
        }
    }
    out
}

// ------------------------------------------------------------------ shared measurements

fn progress_pct(real_sol: f64) -> f64 {
    real_sol / GRADUATION_REAL_SOL * 100.0
}

fn latest(trades: &[Trade]) -> Option<&Trade> {
    trades.iter().max_by_key(|t| (t.slot, t.recv_ms))
}

fn creator_sold(trades: &[Trade], creator: &str) -> bool {
    trades.iter().any(|t| !t.is_buy && t.user == creator)
}

/// Share of the supply the creator holds now: the first buy plus later buys minus sells.
pub fn creator_pct(trades: &[Trade], c: &CoinInfo) -> f64 {
    let bought: f64 = trades.iter().filter(|t| t.user == c.creator && t.is_buy).map(|t| t.tokens).sum();
    let sold: f64 = trades.iter().filter(|t| t.user == c.creator && !t.is_buy).map(|t| t.tokens).sum();
    ((c.creator_initial_tokens + bought - sold).max(0.0)) / SUPPLY_TOKENS * 100.0
}

/// Distinct buyers other than the creator in (from, to].
fn buyers_between(trades: &[Trade], creator: &str, from: i64, to: i64) -> u32 {
    trades.iter().filter(|t| t.is_buy && t.user != creator && t.recv_ms > from && t.recv_ms <= to).map(|t| t.user.as_str()).collect::<HashSet<_>>().len() as u32
}

/// Buys divided by sells (trade counts) in the last `secs` seconds. No sells: the buy count.
fn count_ratio(trades: &[Trade], now_ms: i64, secs: u32) -> (f64, u32, u32) {
    let from = now_ms - secs as i64 * 1000;
    let w: Vec<&Trade> = trades.iter().filter(|t| t.recv_ms > from && t.recv_ms <= now_ms).collect();
    let buys = w.iter().filter(|t| t.is_buy).count() as u32;
    let sells = w.len() as u32 - buys;
    (if sells == 0 { buys as f64 } else { buys as f64 / sells as f64 }, buys, sells)
}

/// Real curve SOL at the last trade at or before `at_ms` (0 when there was none: the curve starts empty).
fn real_sol_at(trades: &[Trade], at_ms: i64) -> f64 {
    trades.iter().filter(|t| t.recv_ms <= at_ms).max_by_key(|t| (t.slot, t.recv_ms)).map(|t| t.real_sol).unwrap_or(0.0)
}

fn age_secs(c: &CoinInfo, now_ms: i64) -> f64 {
    (now_ms - c.t0) as f64 / 1000.0
}

// ------------------------------------------------------------------ cost versus R

/// The setup's risk R as a percent of the entry price: the distance to the structural stop, or the lane's percent stop when that is
/// closer. None when the lane has neither.
pub fn risk_pct(plan: Option<&Plan>, entry_price: f64, hard_stop_pct: f64) -> Option<f64> {
    let mut r: Option<f64> = None;
    if let Some(p) = plan {
        if entry_price > 0.0 && p.stop_price > 0.0 {
            r = Some((entry_price - p.stop_price) / entry_price * 100.0);
        }
    }
    if hard_stop_pct > -100.0 && hard_stop_pct < 0.0 {
        r = Some(r.map_or(-hard_stop_pct, |x| x.min(-hard_stop_pct)));
    }
    r
}

/// The cost rule: the round-trip cost (fees both ways, fixed fees, rent, price impact: the break-even move) must not be more than
/// `maxPct` percent of R. Returns the plain reason when it is.
pub fn cost_too_high(r_pct: f64, cost_pct: f64, max_pct_of_r: f64) -> Option<String> {
    if max_pct_of_r <= 0.0 {
        return None;
    }
    if r_pct <= 0.0 || cost_pct > r_pct * max_pct_of_r / 100.0 {
        return Some(format!("round-trip cost {cost_pct:.1}% is more than {max_pct_of_r:.0}% of R ({r_pct:.1}% to the stop)"));
    }
    None
}

// ------------------------------------------------------------------ sweep-reclaim (TJR adaptation)

/// Swing low = the lowest low of the last `swingLookback` candles. A candle low breaks it by `minSweepPct` or more, and a candle
/// closes back above the swing low within `reclaimWithin` candles (that candle is the signal). The candles from the sweep to the
/// reclaim need buy SOL at least `minFlowRatio` times sell SOL, `minBuyers` distinct buyers, and the curve must hold more SOL than
/// `curveRisingSecs` earlier. Stop: the sweep low minus `stopBufferPct`. Target: `targetR` times R.
pub fn sweep_reclaim(s: &SweepReclaim, trades: &[Trade], c: &CoinInfo, now_ms: i64) -> Out {
    if age_secs(c, now_ms) < s.min_age_secs as f64 {
        return wait("coin too young");
    }
    if creator_sold(trades, c.creator) {
        return reject("the creator has sold");
    }
    let Some(last) = latest(trades) else { return wait("no trades") };
    if progress_pct(last.real_sol) >= 90.0 {
        return reject("already at the graduation line");
    }
    let cs = candles(trades, c.t0, s.candle_secs as i64 * 1000, now_ms);
    let (lb, rw) = (s.swing_lookback as usize, s.reclaim_within as usize);
    let n = cs.len();
    if n < lb + 1 {
        return wait(format!("{n} candles (needs {})", lb + 1));
    }
    let mut swept = false;
    for si in n.saturating_sub(rw).max(lb)..n {
        let l = cs[si - lb..si].iter().map(|k| k.low).fold(f64::MAX, f64::min);
        if cs[si].low > l * (1.0 - s.min_sweep_pct / 100.0) {
            continue;
        }
        swept = true;
        // the first candle from the sweep on that closes back above the swing low, within the window
        let Some(ri) = (si..(si + rw).min(n)).find(|&k| cs[k].close > l) else { continue };
        if ri != n - 1 {
            continue; // an older reclaim: its moment has passed
        }
        let win = &cs[si..=ri];
        let (buy, sell) = (win.iter().map(|k| k.buy_sol).sum::<f64>(), win.iter().map(|k| k.sell_sol).sum::<f64>());
        if buy <= 0.0 || buy < s.min_flow_ratio * sell {
            return wait(format!("reclaim flow {buy:.2} SOL buys against {sell:.2} SOL sells (needs {}x)", s.min_flow_ratio));
        }
        let buyers = buyers_between(trades, c.creator, win[0].start_ms - 1, win[win.len() - 1].end_ms);
        let need = crate::launch_boost::relieve(s.min_buyers, c.boost_pts);
        if buyers < need {
            return wait(format!("{buyers} buyers in the reclaim (needs {need})"));
        }
        let (now_real, before) = (last.real_sol, real_sol_at(trades, now_ms - s.curve_rising_secs as i64 * 1000));
        if now_real <= before {
            return wait(format!("curve SOL {now_real:.1} is not above {before:.1} from {} s ago", s.curve_rising_secs));
        }
        let low = win.iter().map(|k| k.low).fold(f64::MAX, f64::min);
        let stop = low * (1.0 - s.stop_buffer_pct / 100.0);
        let price = last.price();
        let r_pct = (price - stop) / price * 100.0;
        if r_pct <= 0.0 {
            return wait("the stop is not below the price");
        }
        if r_pct > s.max_stop_pct {
            return wait(format!("the stop would be {r_pct:.1}% away (limit {}%)", s.max_stop_pct));
        }
        let reason = format!("swept {:.1}% under the {}-candle low and reclaimed it, {buyers} buyers, buys {buy:.2} against sells {sell:.2} SOL, stop {r_pct:.1}% away, target {}R", (1.0 - low / l) * 100.0, lb, s.target_r);
        return Ok(Setup { reason, plan: Some(Plan { stop_price: stop, final_r: s.target_r, ..Default::default() }) });
    }
    wait(if swept { "swept the low, waiting for the reclaim" } else { "no sweep of the swing low" })
}

// ------------------------------------------------------------------ bos-fvg (TJR adaptation)

/// Break of structure (a close above the high of the last `bosLookback` candles), leaving a three-candle gap (candle 1 high under
/// candle 3 low) whose middle candle has a body of at least `minBodyMult` times the average. Enter when the price comes back to the
/// middle of the gap within `entryWindowSecs`, with net buy flow of zero or more and more distinct buyers than just before.
/// Stop under the gap low. Half off at `halfAtR`, the rest at `finalR` or under the last swing low.
pub fn bos_fvg(b: &BosFvg, trades: &[Trade], c: &CoinInfo, now_ms: i64) -> Out {
    if age_secs(c, now_ms) < b.min_age_secs as f64 {
        return wait("coin too young");
    }
    if creator_sold(trades, c.creator) {
        return reject("the creator has sold");
    }
    let Some(last) = latest(trades) else { return wait("no trades") };
    if progress_pct(last.real_sol) >= 90.0 {
        return reject("already at the graduation line");
    }
    let w = b.candle_secs as i64 * 1000;
    let cs = candles(trades, c.t0, w, now_ms);
    let lb = b.bos_lookback as usize;
    let n = cs.len();
    if n < lb + 3 {
        return wait(format!("{n} candles (needs {})", lb + 3));
    }
    let price = last.price();
    let mut why = "no break of structure with a gap".to_string();
    for i in (lb + 2..n).rev() {
        let (c1, c2, c3) = (&cs[i - 2], &cs[i - 1], &cs[i]);
        if now_ms - c3.end_ms > b.entry_window_secs as i64 * 1000 {
            break;
        }
        if !(c1.high < c3.low) || c2.close <= c2.open {
            continue;
        }
        let avg_body = cs[i - 2 - lb..i - 2].iter().map(|k| k.body()).sum::<f64>() / lb as f64;
        if c2.body() < b.min_body_mult * avg_body || c2.body() <= 0.0 {
            continue;
        }
        // break of structure by the middle or the last candle of the gap
        let bos = |k: usize| cs[k].close > cs[k - lb..k].iter().map(|x| x.high).fold(0.0, f64::max);
        if !(bos(i - 1) || bos(i)) {
            why = "a gap formed without a break of structure".into();
            continue;
        }
        let mid = (c1.high + c3.low) / 2.0;
        let stop = c1.high * (1.0 - b.stop_buffer_pct / 100.0);
        if price < stop {
            why = "the price fell under the gap: setup invalid".into();
            continue;
        }
        if price > mid {
            why = format!("waiting for the pullback to the gap middle ({mid:.3e}, price {price:.3e})");
            continue;
        }
        let from = c3.end_ms;
        let net: f64 = trades.iter().filter(|t| t.recv_ms > from && t.recv_ms <= now_ms).map(|t| if t.is_buy { t.sol } else { -t.sol }).sum();
        if net < 0.0 {
            why = format!("net flow during the pullback is {net:+.2} SOL");
            continue;
        }
        let len = (now_ms - from).max(w);
        let (after, before) = (buyers_between(trades, c.creator, from, now_ms), buyers_between(trades, c.creator, from - len, from));
        if after <= before {
            why = format!("buyers are not rising ({after} now, {before} before)");
            continue;
        }
        let r_pct = (price - stop) / price * 100.0;
        if r_pct > b.max_stop_pct {
            why = format!("the stop would be {r_pct:.1}% away (limit {}%)", b.max_stop_pct);
            continue;
        }
        let plan = Plan { stop_price: stop, half_at_r: b.half_at_r, half_sell_pct: b.half_sell_pct, final_r: b.final_r, trail_candle_secs: b.candle_secs, trail_candles: b.trail_candles, trail_level: 0.0 };
        return Ok(Setup { reason: format!("break of structure left a gap, price is back at its middle, net flow {net:+.2} SOL, buyers {after} against {before}, stop {r_pct:.1}% away"), plan: Some(plan) });
    }
    wait(why)
}

// ------------------------------------------------------------------ proof-momentum (generic)

/// Curve progress `min..max` percent, at least `minBuyers` distinct buyers, buys over sells of the last `ratioWindowSecs` at least
/// `minBuySellRatio`, and the creator holds at most `maxCreatorPct` of the supply.
pub fn proof_momentum(p: &ProofMomentum, trades: &[Trade], c: &CoinInfo, now_ms: i64) -> Out {
    let Some(last) = latest(trades) else { return wait("no trades") };
    if creator_sold(trades, c.creator) {
        return reject("the creator has sold");
    }
    let prog = progress_pct(last.real_sol);
    if prog >= 90.0 {
        return reject("already at the graduation line");
    }
    if prog < p.min_progress_pct || prog > p.max_progress_pct {
        return wait(format!("progress {prog:.0}% (needs {:.0} to {:.0}%)", p.min_progress_pct, p.max_progress_pct));
    }
    let buyers = buyers_between(trades, c.creator, i64::MIN, now_ms);
    let need = crate::launch_boost::relieve(p.min_buyers, c.boost_pts);
    if buyers < need {
        return wait(format!("{buyers} unique buyers (needs {need})"));
    }
    let (ratio, buys, sells) = count_ratio(trades, now_ms, p.ratio_window_secs);
    if ratio < p.min_buy_sell_ratio {
        return wait(format!("buys over sells {ratio:.2} ({buys} to {sells}, needs {})", p.min_buy_sell_ratio));
    }
    let held = creator_pct(trades, c);
    if held > p.max_creator_pct {
        return wait(format!("the creator holds {held:.1}% (limit {}%)", p.max_creator_pct));
    }
    Ok(Setup { reason: format!("progress {prog:.0}%, {buyers} buyers, buys over sells {ratio:.2}, creator holds {held:.1}%"), plan: None })
}

// ------------------------------------------------------------------ dip-reclaim (generic)

/// Progress reached `minPeakProgressPct`, then the price pulled back `min..max` percent from its peak, then a candle closes above the
/// previous candle's high with buys over sells at least `minBuySellRatio` and more distinct buyers than the candle before. The stop sits
/// under the pullback low.
pub fn dip_reclaim(d: &DipReclaim, trades: &[Trade], c: &CoinInfo, now_ms: i64) -> Out {
    let Some(last) = latest(trades) else { return wait("no trades") };
    if creator_sold(trades, c.creator) {
        return reject("the creator has sold");
    }
    if progress_pct(last.real_sol) >= 90.0 {
        return reject("already at the graduation line");
    }
    let peak_prog = trades.iter().map(|t| progress_pct(t.real_sol)).fold(0.0, f64::max);
    if peak_prog < d.min_peak_progress_pct {
        return wait(format!("peak progress {peak_prog:.0}% (needs {:.0}%)", d.min_peak_progress_pct));
    }
    let Some(peak) = trades.iter().filter(|t| t.price() > 0.0).max_by(|a, b| a.price().partial_cmp(&b.price()).unwrap_or(std::cmp::Ordering::Equal)) else { return wait("no price") };
    let low = trades.iter().filter(|t| t.recv_ms >= peak.recv_ms && t.price() > 0.0).map(|t| t.price()).fold(f64::MAX, f64::min);
    let depth = (1.0 - low / peak.price()) * 100.0;
    if depth > d.max_pullback_pct {
        return reject(format!("pulled back {depth:.0}% (limit {:.0}%)", d.max_pullback_pct));
    }
    if depth < d.min_pullback_pct {
        return wait(format!("pulled back {depth:.0}% (needs {:.0}%)", d.min_pullback_pct));
    }
    let w = d.candle_secs as i64 * 1000;
    let cs = candles(trades, c.t0, w, now_ms);
    let n = cs.len();
    if n < 2 {
        return wait("not enough candles");
    }
    let (prev, cur) = (&cs[n - 2], &cs[n - 1]);
    if cur.close <= prev.high {
        return wait("the last candle did not close above the one before");
    }
    let (ratio, buys, sells) = count_ratio(trades, now_ms, d.ratio_window_secs);
    if ratio < d.min_buy_sell_ratio {
        return wait(format!("buys over sells {ratio:.2} ({buys} to {sells}, needs {})", d.min_buy_sell_ratio));
    }
    let (b_now, b_before) = (buyers_between(trades, c.creator, cur.start_ms - 1, cur.end_ms), buyers_between(trades, c.creator, prev.start_ms - 1, prev.end_ms));
    if b_now <= b_before {
        return wait(format!("buyers not rising ({b_now} against {b_before})"));
    }
    let stop = low * (1.0 - d.stop_buffer_pct / 100.0);
    if last.price() <= stop {
        return wait("the price is under the pullback low");
    }
    Ok(Setup { reason: format!("peak progress {peak_prog:.0}%, pulled back {depth:.0}%, candle closed above the last high, buys over sells {ratio:.2}, buyers {b_now} against {b_before}"), plan: Some(Plan { stop_price: stop, ..Default::default() }) })
}

// ------------------------------------------------------------------ attention-early and its clean version

/// Progress `min..max` percent, `minBuyers` distinct buyers and a buy to sell count ratio over the last `windowSecs`, and an X
/// community score above the running median plus a spread. No X score, or no bar yet: it skips, never passes.
pub fn attention_early(a: &AttentionEarly, trades: &[Trade], c: &CoinInfo, now_ms: i64) -> Out {
    let Some(last) = latest(trades) else { return wait("no trades") };
    if creator_sold(trades, c.creator) {
        return reject("the creator has sold");
    }
    let prog = progress_pct(last.real_sol);
    if prog >= 90.0 {
        return reject("already at the graduation line");
    }
    if prog < a.min_progress_pct || prog > a.max_progress_pct {
        return wait(format!("progress {prog:.0}% (needs {:.0} to {:.0}%)", a.min_progress_pct, a.max_progress_pct));
    }
    let buyers = buyers_between(trades, c.creator, now_ms - a.window_secs as i64 * 1000, now_ms);
    let need = crate::launch_boost::relieve(a.min_buyers, c.boost_pts);
    if buyers < need {
        return wait(format!("{buyers} buyers in {} s (needs {need})", a.window_secs));
    }
    let (ratio, buys, sells) = count_ratio(trades, now_ms, a.window_secs);
    if ratio < a.min_buy_sell_ratio {
        return wait(format!("buys over sells {ratio:.2} ({buys} to {sells}, needs {})", a.min_buy_sell_ratio));
    }
    let Some(score) = c.x_score else { return wait("no X community score for this coin (unknown never passes)") };
    let Some(bar) = c.x_bar else { return wait("no X score bar yet (too few scores seen)") };
    if score <= bar {
        return wait(format!("X score {score:.1} is not above the bar {bar:.1}"));
    }
    Ok(Setup { reason: format!("progress {prog:.0}%, {buyers} buyers in {} s, buys over sells {ratio:.2}, X score {score:.1} over the bar {bar:.1}", a.window_secs), plan: None })
}

/// Attention early plus: creator at most `maxCreatorPct`, the biggest holder that is not the curve at most `maxTopHolderPct`, and at
/// most `maxCreationSlotBuys` buys by other wallets in the creation slot. Unknown holder or slot data does not pass.
pub fn attention_clean(a: &AttentionEarly, k: &AttentionClean, trades: &[Trade], c: &CoinInfo, now_ms: i64) -> Out {
    let base = attention_early(a, trades, c, now_ms)?;
    let held = creator_pct(trades, c);
    if held > k.max_creator_pct {
        return wait(format!("the creator holds {held:.1}% (limit {}%)", k.max_creator_pct));
    }
    let Some(top) = c.top_holder_pct else { return wait("top holder not measured (unknown never passes)") };
    if top > k.max_top_holder_pct {
        return wait(format!("the top holder has {top:.1}% (limit {}%)", k.max_top_holder_pct));
    }
    let Some(slot) = c.create_slot else { return wait("creation slot not measured (unknown never passes)") };
    let mut seen: HashSet<&str> = HashSet::new();
    let slot_buys = c.launch_trades.iter().chain(trades.iter().filter(|t| t.slot == slot)).filter(|t| t.is_buy && t.user != c.creator && seen.insert(t.signature.as_str())).count() as u32;
    if slot_buys > k.max_creation_slot_buys {
        return wait(format!("{slot_buys} buys in the creation slot (limit {})", k.max_creation_slot_buys));
    }
    Ok(Setup { reason: format!("{}; clean: creator {held:.1}%, top holder {top:.1}%, {slot_buys} creation-slot buys", base.reason), plan: None })
}

// ------------------------------------------------------------------ quick-scalp

pub fn quick_scalp(q: &QuickScalp, trades: &[Trade], c: &CoinInfo, now_ms: i64) -> Out {
    let Some(last) = latest(trades) else { return wait("no trades") };
    if creator_sold(trades, c.creator) {
        return reject("the creator has sold");
    }
    let prog = progress_pct(last.real_sol);
    if prog >= q.max_progress_pct {
        return if prog >= 90.0 { reject("already at the graduation line") } else { wait(format!("progress {prog:.0}% (needs under {:.0}%)", q.max_progress_pct)) };
    }
    let buyers = buyers_between(trades, c.creator, now_ms - q.window_secs as i64 * 1000, now_ms);
    let need = crate::launch_boost::relieve(q.min_buyers, c.boost_pts);
    if buyers < need {
        return wait(format!("{buyers} buyers in {} s (needs {need})", q.window_secs));
    }
    let (ratio, buys, sells) = count_ratio(trades, now_ms, q.window_secs);
    if ratio < q.min_buy_sell_ratio {
        return wait(format!("buys over sells {ratio:.2} ({buys} to {sells}, needs {})", q.min_buy_sell_ratio));
    }
    let held = creator_pct(trades, c);
    if held >= q.max_creator_pct {
        return wait(format!("the creator holds {held:.1}% (needs under {}%)", q.max_creator_pct));
    }
    Ok(Setup { reason: format!("progress {prog:.0}%, {buyers} buyers in {} s, buys over sells {ratio:.2}, creator holds {held:.1}%", q.window_secs), plan: None })
}


// ------------------------------------------------------------------ setuh-dip (Setuh's stated method)

/// Setuh, "How I Turned $50 into $500,000": community coins only, age, dev, insiders, real traders and market cap filters, then the
/// 40-50% dip after an all-time high of at least 2x the launch price. Unknown X data is a skip, never a pass.
pub fn setuh_dip(d: &SetuhDip, trades: &[Trade], c: &CoinInfo, now_ms: i64) -> Out {
    let Some(last) = latest(trades) else { return wait("no trades") };
    if age_secs(c, now_ms) > d.max_age_mins as f64 * 60.0 {
        return reject(format!("older than {} minutes", d.max_age_mins));
    }
    if creator_sold(trades, c.creator) {
        return reject("the creator has sold");
    }
    match c.x_community {
        None => return wait("X data unknown: skipped (unknown never passes)"),
        Some(false) => return wait("no X community link"),
        Some(true) => {}
    }
    match c.ca_confirmed {
        None => return wait("X Monitor could not confirm the coin in the community bio or posts (unknown never passes)"),
        Some(false) => return wait("the community bio and posts do not mention the coin"),
        Some(true) => {}
    }
    let held = creator_pct(trades, c);
    if held > d.max_creator_pct {
        return reject(format!("the creator holds {held:.1}% (limit {}%)", d.max_creator_pct));
    }
    match c.insiders_pct {
        None => return wait("insiders not measured (unknown never passes)"),
        Some(p) if p > d.max_insiders_pct => return reject(format!("insiders hold {p:.0}% (limit {}%)", d.max_insiders_pct)),
        Some(_) => {}
    }
    let mut counts: std::collections::HashMap<&str, u32> = std::collections::HashMap::new();
    for t in trades.iter().filter(|t| t.user != c.creator) {
        *counts.entry(t.user.as_str()).or_default() += 1;
    }
    let real = counts.values().filter(|n| **n < d.bot_trade_count).count() as u32;
    let need = crate::launch_boost::relieve(d.min_traders, c.boost_pts);
    if real < need {
        return wait(format!("{real} real traders (needs {need})"));
    }
    let mcap = last.mcap_sol();
    if mcap < d.min_mcap_sol {
        return wait(format!("market cap {mcap:.0} SOL (needs {})", d.min_mcap_sol));
    }
    let ath = trades.iter().map(|t| t.price()).fold(0.0, f64::max);
    let mult = if c.launch_price > 0.0 { ath / c.launch_price } else { 0.0 };
    if mult < d.min_ath_mult {
        return wait(format!("all-time high only {mult:.1}x the launch price (needs {}x)", d.min_ath_mult));
    }
    let dip = (1.0 - last.price() / ath) * 100.0;
    if dip > d.max_dip_pct {
        return reject(format!("dipped {dip:.0}% from the all-time high (limit {}%)", d.max_dip_pct));
    }
    if dip < d.min_dip_pct {
        return wait(format!("dip {dip:.0}% (needs {} to {}%)", d.min_dip_pct, d.max_dip_pct));
    }
    Ok(Setup { reason: format!("community coin, {real} real traders, all-time high {mult:.1}x, now {dip:.0}% under it"), plan: None })
}

// ------------------------------------------------------------------ monty-dip-entry (and the 3x arm)

/// Buy the pullback, not the spike (Monty; the same idea from Insentos and TJR): after a momentum signal (distinct buyers and a buy to
/// sell ratio in a window), wait for a pullback of `minPullbackPct` to `maxPullbackPct` from the top within `windowSecs`. A move of
/// `verticalMult` times in one go with no pullback is skipped.
pub fn monty_dip(m: &MontyDip, trades: &[Trade], c: &CoinInfo, now_ms: i64) -> Out {
    let Some(last) = latest(trades) else { return wait("no trades") };
    if creator_sold(trades, c.creator) {
        return reject("the creator has sold");
    }
    if progress_pct(last.real_sol) >= 90.0 {
        return reject("already at the graduation line");
    }
    // when did the signal first hold? Look back over the window plus the signal window, in 5 s steps.
    let span = (m.window_secs + m.signal_window_secs) as i64 * 1000;
    let mut sig: Option<i64> = None;
    let mut at = (now_ms - span).max(c.t0 + m.signal_window_secs as i64 * 1000);
    while at <= now_ms {
        let b = buyers_between(trades, c.creator, at - m.signal_window_secs as i64 * 1000, at);
        if b >= crate::launch_boost::relieve(m.signal_buyers, c.boost_pts) {
            let (r, _, _) = count_ratio(trades, at, m.signal_window_secs);
            if r >= m.signal_ratio {
                sig = Some(at);
                break;
            }
        }
        at += 5000;
    }
    let Some(sig) = sig else { return wait("no momentum signal yet") };
    let before = trades.iter().filter(|t| t.recv_ms <= sig - m.signal_window_secs as i64 * 1000 && t.price() > 0.0).max_by_key(|t| t.recv_ms).map(|t| t.price()).or_else(|| trades.iter().filter(|t| t.price() > 0.0).min_by_key(|t| t.recv_ms).map(|t| t.price())).unwrap_or(0.0);
    let peak = trades.iter().filter(|t| t.recv_ms >= sig - m.signal_window_secs as i64 * 1000 && t.price() > 0.0).map(|t| t.price()).fold(0.0, f64::max);
    if peak <= 0.0 {
        return wait("no price");
    }
    let pull = (1.0 - last.price() / peak) * 100.0;
    let vertical = before > 0.0 && peak / before >= m.vertical_mult;
    if now_ms - sig > m.window_secs as i64 * 1000 && pull < m.min_pullback_pct {
        return reject(if vertical { "a vertical move with no pullback (skipped)".to_string() } else { format!("no {}% pullback within {} s of the signal", m.min_pullback_pct, m.window_secs) });
    }
    if pull < m.min_pullback_pct {
        return wait(format!("pullback {pull:.0}% (waiting for {} to {}%)", m.min_pullback_pct, m.max_pullback_pct));
    }
    if pull > m.max_pullback_pct {
        return wait(format!("pulled back {pull:.0}%, more than {}% (not a dip to buy)", m.max_pullback_pct));
    }
    Ok(Setup { reason: format!("momentum signal, then a {pull:.0}% pullback from the top within {} s", (now_ms - sig) / 1000), plan: None })
}


// ------------------------------------------------------------------ the preset momentum lanes

/// The existing momentum entry (the picker's score and entry gates, with the main lane's own thresholds) in the observation window,
/// and the trader preset on top of it (checked by `entry_gate`, after this rule says enter).
pub fn momentum_entry(p: &PresetMomentum, m: &MomentumRef, trades: &[Trade], c: &CoinInfo, now_ms: i64) -> Out {
    if latest(trades).is_none() {
        return wait("no trades");
    }
    let age = age_secs(c, now_ms);
    let min_age = m.entry.min_age_seconds as f64;
    if age < min_age {
        return wait(format!("{age:.0} s old (the observation needs {min_age:.0} s)"));
    }
    if age > min_age + p.decide_within_secs as f64 {
        return reject("not picked in the observation window");
    }
    let obs = crate::picker::observe(trades, c.creator, c.creator_initial_tokens, c.launch_price, 0.0, age, now_ms);
    let sc = crate::picker::score_parts(&obs, &m.observation, &m.entry, m.min_market_cap_sol, &crate::picker::DEFAULT_WEIGHTS);
    if !sc.picked {
        return wait(format!("momentum score {:.0} (needs {:.0}){}", sc.score, m.observation.min_score, if sc.gates.is_empty() { String::new() } else { format!("; gates: {}", sc.gates.join(", ")) }));
    }
    Ok(Setup { reason: format!("momentum score {:.0}, {} buyers, buys over sells {:.1}", sc.score, obs.unique_buyers, obs.ratio), plan: None })
}

// ------------------------------------------------------------------ meta lanes

fn meta_of<'a>(c: &'a CoinInfo) -> Result<&'a crate::meta::MetaCtx, Verdict> {
    let Some(m) = c.meta.as_ref() else { return Err(Verdict::Wait("no meta known for this coin".into())) };
    if !m.active {
        return Err(Verdict::Wait(format!("theme \"{}\" has {} coins but is not an active meta (volume under the line)", m.label, m.coins)));
    }
    Ok(m)
}

/// Beta play (Megga, Monty, Spyzer): a coin of an active meta that is not the runner, at most `maxRunnerMcapPct` of the runner's
/// market cap, with rising buys. The Scam Shield checks run in the shared veto. Skipped when the runner is already falling (the meta is
/// dying) and when a better-matching coin of the theme is gaining (the vamp guard).
pub fn meta_beta(b: &MetaBeta, trades: &[Trade], c: &CoinInfo, now_ms: i64) -> Out {
    let Some(last) = latest(trades) else { return wait("no trades") };
    let m = match meta_of(c) {
        Ok(m) => m,
        Err(v) => return Err(v),
    };
    if m.is_runner {
        return reject("this coin is the runner of its meta (the beta lane buys the smaller coins)");
    }
    if creator_sold(trades, c.creator) {
        return reject("the creator has sold");
    }
    if progress_pct(last.real_sol) >= 90.0 {
        return reject("already at the graduation line");
    }
    if m.runner_drop_pct >= b.runner_drop_exit_pct {
        return reject(format!("the runner {} is already {:.0}% under its peak: the meta is dying", m.runner_symbol, m.runner_drop_pct));
    }
    if let Some(v) = &m.vamp_by {
        return wait(format!("vamp guard: {v} matches the theme \"{}\" better and is gaining", m.label));
    }
    let share = if m.runner_mcap_sol > 0.0 { last.mcap_sol() / m.runner_mcap_sol * 100.0 } else { 100.0 };
    if share > b.max_runner_mcap_pct {
        return wait(format!("{share:.0}% of the runner's market cap (a beta stays under {:.0}%)", b.max_runner_mcap_pct));
    }
    let w = b.window_secs as i64 * 1000;
    let buyers = buyers_between(trades, c.creator, now_ms - w, now_ms);
    let need = crate::launch_boost::relieve(b.min_buyers, c.boost_pts);
    if buyers < need {
        return wait(format!("{buyers} buyers in {} s (needs {need})", b.window_secs));
    }
    let buys = |from: i64, to: i64| trades.iter().filter(|t| t.is_buy && t.user != c.creator && t.recv_ms > from && t.recv_ms <= to).count();
    let (now_buys, before) = (buys(now_ms - w, now_ms), buys(now_ms - 2 * w, now_ms - w));
    if now_buys <= before {
        return wait(format!("buys not rising ({now_buys} in the last {} s, {before} in the {} s before)", b.window_secs, b.window_secs));
    }
    Ok(Setup { reason: format!("beta of \"{}\": {share:.1}% of the runner {} market cap, {buyers} buyers in {} s, buys rising ({before} to {now_buys})", m.label, m.runner_symbol, b.window_secs), plan: None })
}

/// The runner of an active meta on a dip (Setuh's dip, applied to the meta leader): a high at least `minAthMult` times the launch
/// price, then a dip of `minDipPct` to `maxDipPct` from that high.
pub fn meta_runner_dip(d: &MetaRunnerDip, trades: &[Trade], c: &CoinInfo, now_ms: i64) -> Out {
    let Some(last) = latest(trades) else { return wait("no trades") };
    let m = match meta_of(c) {
        Ok(m) => m,
        Err(v) => return Err(v),
    };
    if !m.is_runner {
        return wait("not the runner of its meta");
    }
    if creator_sold(trades, c.creator) {
        return reject("the creator has sold");
    }
    if progress_pct(last.real_sol) >= 90.0 {
        return reject("already at the graduation line");
    }
    if let Some(v) = &m.vamp_by {
        return wait(format!("vamp guard: {v} matches the theme \"{}\" better and is gaining", m.label));
    }
    let _ = now_ms;
    let ath = trades.iter().map(|t| t.price()).fold(0.0, f64::max);
    let mult = if c.launch_price > 0.0 { ath / c.launch_price } else { 0.0 };
    if mult < d.min_ath_mult {
        return wait(format!("high only {mult:.1}x the launch price (needs {}x)", d.min_ath_mult));
    }
    let dip = (1.0 - last.price() / ath) * 100.0;
    if dip > d.max_dip_pct {
        return reject(format!("dipped {dip:.0}% from its high (limit {}%): the runner is breaking down", d.max_dip_pct));
    }
    if dip < d.min_dip_pct {
        return wait(format!("dip {dip:.0}% (needs {} to {}%)", d.min_dip_pct, d.max_dip_pct));
    }
    Ok(Setup { reason: format!("runner of \"{}\" ({} coins), high {mult:.1}x the launch price, now {dip:.0}% under it", m.label, m.coins), plan: None })
}

// ------------------------------------------------------------------ x-thesis (a coin a followed X account just named)

/// SPEC 4e-2. NOT copy trading and not "buy the post": the post makes a spike, so the lane waits for a pullback of at least `minPullbackPct`
/// from the high since the post, or buys in the first `fastWindowSecs` only while the price has moved less than `maxMoveFastPct`.
/// Within `entryWindowMins` of the post, the coin's own market cap under `maxMcapSol`, and the exit-liquidity guard clear (the coin did not
/// already rise a lot before the post, and no large holder sold after it). Scam Shield runs on top of this, like for every lane.
pub fn x_thesis(x: &XThesis, trades: &[Trade], c: &CoinInfo, now_ms: i64) -> Out {
    let Some(t) = &c.thesis else { return wait("no followed X account has named this coin") };
    if !t.lane_ok {
        return wait(format!("@{} named a theme, and this lane buys only the meta's runner", t.handle));
    }
    let age_ms = now_ms - t.post_ms;
    if age_ms > x.entry_window_mins as i64 * 60_000 {
        return reject(format!("the post by @{} is {} minutes old (the lane buys within {} minutes of a post)", t.handle, age_ms / 60_000, x.entry_window_mins));
    }
    if let Some(r) = t.pre_rise_pct {
        if r > t.pre_rise_limit_pct {
            return reject(format!("exit-liquidity guard: the coin rose {r:.0}% in the minutes before the post (limit {:.0}%)", t.pre_rise_limit_pct));
        }
    }
    if let Some((w, p)) = crate::xmon::thesis::big_sell_after(trades, t.post_ms, now_ms, t.big_sell_limit_pct) {
        let short: String = w.chars().take(6).collect();
        return reject(format!("exit-liquidity guard: a wallet ({short}...) sold {p:.1}% of the supply after the post"));
    }
    let Some(p0) = crate::xmon::thesis::price_at(trades, t.post_ms).or_else(|| crate::xmon::thesis::first_price_after(trades, t.post_ms)) else { return wait("no price at the time of the post yet") };
    let Some(cur) = crate::xmon::thesis::last_price(trades) else { return wait("no price yet") };
    let mcap = cur * crate::pump::SUPPLY_TOKENS;
    if mcap > x.max_mcap_sol {
        return reject(format!("market cap {mcap:.0} SOL is over the {:.0} SOL limit", x.max_mcap_sol));
    }
    let moved = (cur / p0 - 1.0) * 100.0;
    if moved <= x.stop_pct {
        return reject(format!("already {:.0}% under its price at the post: the thesis is not holding", -moved));
    }
    let high = trades.iter().filter(|tr| tr.recv_ms >= t.post_ms).map(|tr| tr.price()).fold(p0, f64::max);
    let pullback = if high > 0.0 { (1.0 - cur / high) * 100.0 } else { 0.0 };
    let age_secs = age_ms / 1000;
    if age_ms <= x.fast_window_secs as i64 * 1000 && moved < x.max_move_fast_pct {
        return Ok(Setup { reason: format!("named by @{} {age_secs} s ago ({}); price moved {moved:+.0}% since the post (under {:.0}%)", t.handle, t.kind, x.max_move_fast_pct), plan: None });
    }
    if pullback >= x.min_pullback_pct {
        return Ok(Setup { reason: format!("named by @{} {} min ago ({}); pulled back {pullback:.0}% from its high since the post, {moved:+.0}% from the post price", t.handle, age_ms / 60_000, t.kind), plan: None });
    }
    wait(format!("waiting for a {:.0}% pullback (now {pullback:.0}%, {moved:+.0}% since the post {age_secs} s ago)", x.min_pullback_pct))
}

// ------------------------------------------------------------------ options at entry (structure filter and presets)

/// The lane's options after its own rule said enter: the structure filter (Spyzer) and the trader preset. Some(reason) = not now.
pub fn entry_gate(style: &str, st: &Strategies, trades: &[Trade], c: &CoinInfo, now_ms: i64) -> Option<String> {
    let o = st.opts_for(style);
    if o.require_structure {
        let s = crate::structure::analyze(trades, c.t0, st.structure.candle_secs, now_ms);
        if s.bearish() {
            return Some(format!("structure filter (Spyzer): {}", s.text));
        }
    }
    if o.preset != "none" {
        let Some(i) = crate::presets::input_from(&st.presets, trades, c, now_ms) else { return Some("preset: no trades".into()) };
        if let Err(why) = crate::presets::check(&o.preset, &st.presets, &i) {
            return Some(why);
        }
    }
    None
}

// ------------------------------------------------------------------ entry points

/// The rule's answer for one of the added lanes, or None when `style` is not one of them.
pub fn setup_for(style: &str, st: &Strategies, trades: &[Trade], c: &CoinInfo, now_ms: i64) -> Option<Out> {
    Some(if style == st.sweep_reclaim.style {
        sweep_reclaim(&st.sweep_reclaim, trades, c, now_ms)
    } else if style == st.bos_fvg.style {
        bos_fvg(&st.bos_fvg, trades, c, now_ms)
    } else if style == st.proof_momentum.style {
        proof_momentum(&st.proof_momentum, trades, c, now_ms)
    } else if style == st.dip_reclaim.style {
        dip_reclaim(&st.dip_reclaim, trades, c, now_ms)
    } else if style == st.attention_early.style {
        attention_early(&st.attention_early, trades, c, now_ms)
    } else if style == st.attention_early_clean.style {
        attention_clean(&st.attention_early, &st.attention_early_clean, trades, c, now_ms)
    } else if style == st.quick_scalp.style {
        quick_scalp(&st.quick_scalp, trades, c, now_ms)
    } else if style == st.setuh_dip.style {
        setuh_dip(&st.setuh_dip, trades, c, now_ms)
    } else if style == st.monty_dip_entry.style {
        monty_dip(&st.monty_dip_entry, trades, c, now_ms)
    } else if style == st.monty_dip_entry_3x.style {
        monty_dip(&st.monty_dip_entry_3x, trades, c, now_ms)
    } else if style == st.meta_beta.style {
        meta_beta(&st.meta_beta, trades, c, now_ms)
    } else if style == st.meta_runner_dip.style {
        meta_runner_dip(&st.meta_runner_dip, trades, c, now_ms)
    } else if style == st.x_thesis.style {
        x_thesis(&st.x_thesis, trades, c, now_ms)
    } else if style == st.setuh_preset_momentum.style {
        momentum_entry(&st.setuh_preset_momentum, &st.momentum_ref, trades, c, now_ms)
    } else if style == st.tjr_preset_momentum.style {
        momentum_entry(&st.tjr_preset_momentum, &st.momentum_ref, trades, c, now_ms)
    } else {
        return None;
    })
}

pub fn verdict(style: &str, st: &Strategies, trades: &[Trade], c: &CoinInfo, now_ms: i64) -> Option<Verdict> {
    setup_for(style, st, trades, c, now_ms).map(|o| match o {
        Ok(s) => Verdict::Enter(s.reason),
        Err(v) => v,
    })
}

/// Candle edges are moments that matter even when no trade arrives.
pub fn is_special_time(style: &str, st: &Strategies, t0: i64, now_ms: i64) -> bool {
    let age = now_ms - t0;
    let secs = if style == st.sweep_reclaim.style {
        st.sweep_reclaim.candle_secs
    } else if style == st.bos_fvg.style {
        st.bos_fvg.candle_secs
    } else if style == st.dip_reclaim.style {
        st.dip_reclaim.candle_secs
    } else {
        return false;
    };
    secs > 0 && age > 0 && age % (secs as i64 * 1000) == 0
}

/// The running bar for the attention lanes: the median of the X scores seen plus `sdMult` standard deviations. None until
/// `min_samples` scores have been seen, so the lanes skip rather than guess.
pub fn x_bar(scores: &[f64], min_samples: usize, sd_mult: f64) -> Option<f64> {
    if scores.len() < min_samples.max(2) {
        return None;
    }
    let mut v = scores.to_vec();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let median = if v.len() % 2 == 1 { v[v.len() / 2] } else { (v[v.len() / 2 - 1] + v[v.len() / 2]) / 2.0 };
    let mean = v.iter().sum::<f64>() / v.len() as f64;
    let sd = (v.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (v.len() - 1) as f64).sqrt();
    Some(median + sd_mult * sd)
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: i64 = 1_800_000_000_000;

    fn at(sec: f64) -> i64 {
        T0 + (sec * 1000.0) as i64
    }

    /// A trade `sec` seconds after launch at `mult` times 3e-8 SOL per token.
    fn tr(user: &str, buy: bool, sec: f64, mult: f64, sol: f64, real: f64) -> Trade {
        let price = 3.0e-8 * mult;
        let v_tokens = 1.0e9;
        Trade { mint: "M".into(), user: user.into(), is_buy: buy, sol, tokens: sol / price, slot: 1000 + (sec * 2.5) as u64, signature: format!("{user}{sec}{buy}"), recv_ms: at(sec), v_sol: price * v_tokens, v_tokens, real_sol: real, ..Default::default() }
    }

    fn info<'a>() -> CoinInfo<'a> {
        CoinInfo { t0: T0, creator: "creator", launch_price: 3.0e-8, launch_trades: &[], create_slot: Some(1000), ..Default::default() }
    }

    fn st() -> Strategies {
        Strategies::default()
    }

    fn enters(o: &Out) -> bool {
        matches!(o, Ok(_))
    }

    fn why(o: &Out) -> String {
        match o {
            Err(Verdict::Wait(w)) | Err(Verdict::Reject(w)) | Err(Verdict::Enter(w)) => w.clone(),
            Ok(s) => s.reason.clone(),
        }
    }

    // ---------------------------------------------------------------- candles

    #[test]
    fn candles_close_on_the_coins_clock_and_quiet_stretches_become_flat_candles() {
        let t = vec![tr("a", true, 1.0, 1.0, 0.5, 5.0), tr("b", true, 3.0, 1.2, 0.5, 5.5), tr("c", false, 21.0, 1.1, 0.2, 5.4)];
        let cs = candles(&t, T0, 5000, at(25.0));
        assert_eq!(cs.len(), 5, "slots 0..=4 are finished");
        assert!((cs[0].open - 3.0e-8).abs() < 1e-15 && (cs[0].high - 3.6e-8).abs() < 1e-15 && (cs[0].close - 3.6e-8).abs() < 1e-15);
        assert_eq!(cs[0].buy_sol, 1.0);
        assert!(cs[1].buy_sol == 0.0 && cs[1].low == cs[1].high && (cs[1].close - 3.6e-8).abs() < 1e-15, "flat candle at the last close");
        assert_eq!(cs[4].sell_sol, 0.2);
        // a candle counts only once it has ended
        assert_eq!(candles(&t, T0, 5000, at(24.9)).len(), 4);
    }

    // ---------------------------------------------------------------- sweep-reclaim

    /// Calm trading to 70 s, then a candle that dips `dip` times the base price (a sell) and reclaims it with `buys` buys.
    fn sweep_market(dip: f64, sell_sol: f64, buyers: usize) -> Vec<Trade> {
        let mut v = vec![];
        for i in 0..28 {
            let s = i as f64 * 2.5;
            v.push(tr(&format!("b{}", i % 6), true, s, 1.0, 0.5, 5.0 + s * 0.05));
        }
        v.push(tr("seller", false, 71.0, dip, sell_sol, 8.5));
        for k in 0..buyers {
            v.push(tr(&format!("x{k}"), true, 72.0 + k as f64, 1.03, 0.5, 8.6 + k as f64 * 0.1));
        }
        v
    }

    #[test]
    fn sweep_reclaim_enters_after_a_sweep_and_a_reclaim_with_flow_and_buyers_and_sets_the_stop_under_the_sweep_low() {
        let o = sweep_reclaim(&SweepReclaim::default(), &sweep_market(0.98, 0.1, 3), &info(), at(75.0));
        assert!(enters(&o), "{}", why(&o));
        let plan = o.unwrap().plan.unwrap();
        assert!((plan.stop_price - 0.98 * 3.0e-8 * 0.995).abs() < 1e-15, "sweep low minus 0.5%");
        assert_eq!(plan.final_r, 2.0);
    }

    #[test]
    fn sweep_reclaim_says_no_without_a_sweep_with_weak_flow_with_few_buyers_or_a_far_stop() {
        let s = SweepReclaim::default();
        // no dip at all
        let calm = sweep_market(1.0, 0.1, 3);
        assert!(why(&sweep_reclaim(&s, &calm, &info(), at(75.0))).contains("no sweep"));
        // dipped but only 0.2% under the low: not a sweep
        assert!(!enters(&sweep_reclaim(&s, &sweep_market(0.998, 0.1, 3), &info(), at(75.0))));
        // sells too big: 1.5 SOL buys against 1.0 SOL sells is under 2x
        assert!(why(&sweep_reclaim(&s, &sweep_market(0.98, 1.0, 3), &info(), at(75.0))).contains("flow"));
        // two buyers only
        assert!(why(&sweep_reclaim(&s, &sweep_market(0.98, 0.1, 2), &info(), at(75.0))).contains("buyers"));
        // the dip is 20% deep: the stop would be about 25% away
        assert!(why(&sweep_reclaim(&s, &sweep_market(0.8, 0.1, 3), &info(), at(75.0))).contains("away"));
        // too young
        assert!(why(&sweep_reclaim(&s, &sweep_market(0.98, 0.1, 3), &info(), at(50.0))).contains("young"));
        // the moment passes once the next candle has finished
        assert!(!enters(&sweep_reclaim(&s, &sweep_market(0.98, 0.1, 3), &info(), at(80.0))));
    }

    #[test]
    fn sweep_reclaim_needs_the_curve_to_hold_more_sol_than_a_minute_earlier() {
        let mut m = sweep_market(0.98, 0.1, 3);
        for t in m.iter_mut() {
            t.real_sol = 9.0; // flat curve SOL for the whole run
        }
        assert!(why(&sweep_reclaim(&SweepReclaim::default(), &m, &info(), at(75.0))).contains("not above"));
    }

    // ---------------------------------------------------------------- bos-fvg

    /// 11 calm 15 s candles, a break of structure that leaves a gap (candles 11, 12, 13), then a pullback to `back` times the base price.
    fn fvg_market(back: f64, pullback_buyers: usize, pullback_sell_sol: f64) -> Vec<Trade> {
        let mut v = vec![];
        for k in 0..11 {
            let s = k as f64 * 15.0;
            v.push(tr(&format!("a{k}"), true, s + 1.0, 1.0, 0.3, 10.0));
            v.push(tr(&format!("b{k}"), true, s + 8.0, 1.001, 0.3, 10.0));
        }
        v.push(tr("c1a", true, 166.0, 1.0, 0.3, 10.0));
        v.push(tr("c1b", true, 172.0, 1.001, 0.3, 10.0)); // candle 11: high 1.001
        v.push(tr("c2a", true, 181.0, 1.002, 0.8, 11.0));
        v.push(tr("c2b", true, 190.0, 1.05, 1.5, 12.0)); // candle 12: big body, closes above everything before it
        v.push(tr("c3a", true, 196.0, 1.03, 0.5, 12.5));
        v.push(tr("c3b", true, 205.0, 1.06, 0.5, 13.0)); // candle 13: low 1.03 is above candle 11's high
        for k in 0..pullback_buyers {
            v.push(tr(&format!("p{k}"), true, 211.0 + k as f64 * 2.0, back + 0.003 * (pullback_buyers - k) as f64, 0.2, 13.0));
        }
        if pullback_sell_sol > 0.0 {
            v.push(tr("dumper", false, 214.5, back, pullback_sell_sol, 12.8));
        }
        v
    }

    #[test]
    fn bos_fvg_enters_on_the_pullback_to_the_gap_middle_with_flow_and_rising_buyers() {
        let o = bos_fvg(&BosFvg::default(), &fvg_market(1.012, 3, 0.0), &info(), at(216.0));
        assert!(enters(&o), "{}", why(&o));
        let plan = o.unwrap().plan.unwrap();
        assert!((plan.stop_price - 1.001 * 3.0e-8 * 0.995).abs() < 1e-14, "under the gap low (candle 11 high) minus 0.5%");
        assert_eq!((plan.half_at_r, plan.half_sell_pct, plan.final_r), (2.0, 50.0, 3.0));
        assert!(plan.trail_candle_secs == 15 && plan.trail_candles > 0);
    }

    #[test]
    fn bos_fvg_says_no_when_the_price_has_not_come_back_has_broken_down_or_flow_is_negative() {
        let b = BosFvg::default();
        assert!(why(&bos_fvg(&b, &fvg_market(1.045, 3, 0.0), &info(), at(216.0))).contains("waiting for the pullback"));
        assert!(why(&bos_fvg(&b, &fvg_market(0.99, 3, 0.0), &info(), at(216.0))).contains("invalid"));
        assert!(why(&bos_fvg(&b, &fvg_market(1.012, 3, 2.0), &info(), at(216.0))).contains("net flow"));
        assert!(why(&bos_fvg(&b, &fvg_market(1.012, 1, 0.0), &info(), at(216.0))).contains("not rising"));
        // past the 3 minute window
        assert!(!enters(&bos_fvg(&b, &fvg_market(1.012, 3, 0.0), &info(), at(216.0 + 200.0))));
    }

    #[test]
    fn bos_fvg_needs_a_gap_whose_middle_candle_is_big_enough() {
        let mut m = fvg_market(1.012, 3, 0.0);
        // shrink the middle candle: its close is only a hair above its open, still a gap but a small body
        for t in m.iter_mut() {
            if t.user == "c2b" {
                let price = 3.0e-8 * 1.0021;
                t.v_sol = price * t.v_tokens;
            }
        }
        assert!(!enters(&bos_fvg(&BosFvg::default(), &m, &info(), at(216.0))));
    }

    // ---------------------------------------------------------------- proof-momentum

    fn crowd(n: usize, real: f64, sells: usize) -> Vec<Trade> {
        let mut v: Vec<Trade> = (0..n).map(|i| tr(&format!("u{i}"), true, 20.0 + i as f64 * 4.0, 1.0 + i as f64 * 0.01, 0.4, real)).collect();
        v.extend((0..sells).map(|i| tr(&format!("s{i}"), false, 22.0 + i as f64 * 6.0, 1.0, 0.1, real)));
        v
    }

    #[test]
    fn proof_momentum_enters_at_35_to_60_percent_with_40_buyers_a_good_ratio_and_a_small_creator() {
        let p = ProofMomentum::default();
        let o = proof_momentum(&p, &crowd(45, 40.0, 20), &info(), at(210.0));
        assert!(enters(&o), "{}", why(&o));
        assert!(o.unwrap().plan.is_none(), "plain percent exits");
        assert!(why(&proof_momentum(&p, &crowd(39, 40.0, 10), &info(), at(210.0))).contains("39 unique buyers"));
        assert!(why(&proof_momentum(&p, &crowd(45, 40.0, 45), &info(), at(210.0))).contains("buys over sells"));
        assert!(why(&proof_momentum(&p, &crowd(45, 20.0, 5), &info(), at(210.0))).contains("progress"));
        assert!(why(&proof_momentum(&p, &crowd(45, 55.0, 5), &info(), at(210.0))).contains("progress"));
        let big = CoinInfo { creator_initial_tokens: 0.08 * SUPPLY_TOKENS, ..info() };
        assert!(why(&proof_momentum(&p, &crowd(45, 40.0, 5), &big, at(210.0))).contains("creator holds"));
        assert!(matches!(proof_momentum(&p, &crowd(45, 80.0, 5), &info(), at(210.0)), Err(Verdict::Reject(_))), "near graduation is for the other lane");
    }

    // ---------------------------------------------------------------- dip-reclaim

    /// Ran to 3x at 73% progress, fell back to `low`, and then a 60 s candle closes above the one before it.
    fn dip_market(low: f64, last_close: f64, sells: usize) -> Vec<Trade> {
        let mut v = vec![];
        for i in 0..10 {
            v.push(tr(&format!("r{i}"), true, 5.0 + i as f64 * 9.0, 1.0 + i as f64 * 0.22, 0.6, 10.0 + i as f64 * 6.0));
        }
        v.push(tr("top", true, 100.0, 3.0, 0.6, 62.0));
        for i in 0..sells {
            v.push(tr(&format!("d{i}"), false, 105.0 + i as f64 * 10.0, 3.0 - (3.0 - low) * (i + 1) as f64 / sells as f64, 0.5, 60.0 - i as f64));
        }
        v.push(tr("e1", true, 190.0, low, 0.3, 55.0)); // candle 3 [180, 240)
        v.push(tr("e2", true, 200.0, low * 1.02, 0.3, 55.5));
        for (k, u) in ["f1", "f2", "f3"].iter().enumerate() {
            v.push(tr(u, true, 245.0 + k as f64 * 10.0, last_close * (0.97 + 0.01 * k as f64 + 0.01), 0.4, 56.0)); // candle 4 [240, 300)
        }
        v.push(tr("f4", true, 295.0, last_close, 0.4, 56.5));
        v
    }

    #[test]
    fn dip_reclaim_enters_after_a_20_to_35_percent_pullback_from_a_70_percent_peak_and_a_higher_close() {
        let d = DipReclaim::default();
        let o = dip_reclaim(&d, &dip_market(2.3, 2.5, 5), &info(), at(300.0));
        assert!(enters(&o), "{}", why(&o));
        let plan = o.unwrap().plan.unwrap();
        assert!(plan.stop_price < 2.3 * 3.0e-8 && plan.stop_price > 2.2 * 3.0e-8, "just under the pullback low");
        // pullback too shallow, too deep, never reached 70%, candle did not close higher
        assert!(why(&dip_reclaim(&d, &dip_market(2.7, 2.8, 5), &info(), at(300.0))).contains("pulled back"));
        assert!(matches!(dip_reclaim(&d, &dip_market(1.8, 2.0, 5), &info(), at(300.0)), Err(Verdict::Reject(_))));
        let mut low_peak = dip_market(2.3, 2.5, 5);
        for t in low_peak.iter_mut() {
            t.real_sol = t.real_sol.min(50.0);
        }
        assert!(why(&dip_reclaim(&d, &low_peak, &info(), at(300.0))).contains("peak progress"));
        assert!(!enters(&dip_reclaim(&d, &dip_market(2.3, 2.1, 5), &info(), at(300.0))));
    }

    // ---------------------------------------------------------------- attention lanes and quick-scalp

    fn hot(n: usize, real: f64, sells: usize) -> Vec<Trade> {
        let mut v: Vec<Trade> = (0..n).map(|i| tr(&format!("u{i}"), true, 100.0 + i as f64 * 1.5, 1.0 + i as f64 * 0.01, 0.4, real)).collect();
        v.extend((0..sells).map(|i| tr(&format!("s{i}"), false, 101.0 + i as f64 * 5.0, 1.0, 0.1, real)));
        v
    }

    #[test]
    fn attention_early_needs_the_crowd_the_ratio_and_an_x_score_above_the_bar_and_unknown_never_passes() {
        let a = AttentionEarly::default();
        let t = hot(30, 15.0, 8);
        let ok = CoinInfo { x_score: Some(70.0), x_bar: Some(55.0), ..info() };
        let o = attention_early(&a, &t, &ok, at(150.0));
        assert!(enters(&o), "{}", why(&o));
        assert!(why(&attention_early(&a, &t, &CoinInfo { x_score: None, x_bar: Some(55.0), ..info() }, at(150.0))).contains("unknown never passes"));
        assert!(why(&attention_early(&a, &t, &CoinInfo { x_score: Some(70.0), x_bar: None, ..info() }, at(150.0))).contains("no X score bar"));
        assert!(why(&attention_early(&a, &t, &CoinInfo { x_score: Some(50.0), x_bar: Some(55.0), ..info() }, at(150.0))).contains("not above the bar"));
        assert!(why(&attention_early(&a, &hot(24, 15.0, 4), &ok, at(150.0))).contains("buyers"));
        assert!(why(&attention_early(&a, &hot(30, 15.0, 20), &ok, at(150.0))).contains("buys over sells"));
        assert!(why(&attention_early(&a, &hot(30, 4.0, 8), &ok, at(150.0))).contains("progress"));
        assert!(why(&attention_early(&a, &hot(30, 40.0, 8), &ok, at(150.0))).contains("progress"));
    }

    #[test]
    fn attention_clean_adds_the_creator_top_holder_and_creation_slot_filters() {
        let (a, k) = (AttentionEarly::default(), AttentionClean::default());
        let t = hot(30, 15.0, 8);
        let base = CoinInfo { x_score: Some(70.0), x_bar: Some(55.0), top_holder_pct: Some(6.0), ..info() };
        assert!(enters(&attention_clean(&a, &k, &t, &base, at(150.0))));
        assert!(why(&attention_clean(&a, &k, &t, &CoinInfo { top_holder_pct: Some(9.0), ..base.clone() }, at(150.0))).contains("top holder"));
        assert!(why(&attention_clean(&a, &k, &t, &CoinInfo { top_holder_pct: None, ..base.clone() }, at(150.0))).contains("unknown never passes"));
        assert!(why(&attention_clean(&a, &k, &t, &CoinInfo { creator_initial_tokens: 0.07 * SUPPLY_TOKENS, ..base.clone() }, at(150.0))).contains("creator holds"));
        assert!(why(&attention_clean(&a, &k, &t, &CoinInfo { create_slot: None, ..base.clone() }, at(150.0))).contains("creation slot"));
        let slot_buys: Vec<Trade> = (0..4).map(|i| Trade { slot: 1000, ..tr(&format!("snipe{i}"), true, 0.5, 1.0, 0.2, 1.0) }).collect();
        assert!(why(&attention_clean(&a, &k, &t, &CoinInfo { launch_trades: &slot_buys, ..base.clone() }, at(150.0))).contains("creation slot"));
        // without the X score even the clean lane skips
        assert!(!enters(&attention_clean(&a, &k, &t, &CoinInfo { x_score: None, ..base.clone() }, at(150.0))));
    }

    #[test]
    fn quick_scalp_enters_under_60_percent_with_25_buyers_a_ratio_and_a_creator_under_10() {
        let q = QuickScalp::default();
        assert!(enters(&quick_scalp(&q, &hot(30, 20.0, 10), &info(), at(150.0))));
        assert!(why(&quick_scalp(&q, &hot(30, 55.0, 10), &info(), at(150.0))).contains("progress"));
        assert!(why(&quick_scalp(&q, &hot(24, 20.0, 5), &info(), at(150.0))).contains("buyers"));
        assert!(why(&quick_scalp(&q, &hot(30, 20.0, 25), &info(), at(150.0))).contains("buys over sells"));
        assert!(why(&quick_scalp(&q, &hot(30, 20.0, 5), &CoinInfo { creator_initial_tokens: 0.1 * SUPPLY_TOKENS, ..info() }, at(150.0))).contains("creator holds"));
    }

    // ---------------------------------------------------------------- the running X bar, the cost rule, the entry points

    #[test]
    fn the_x_bar_is_the_median_plus_one_spread_and_does_not_exist_before_enough_scores() {
        assert_eq!(x_bar(&[10.0, 20.0], 5, 1.0), None);
        let v = [10.0, 20.0, 30.0, 40.0, 50.0];
        let sd = (1000.0f64 / 4.0).sqrt();
        assert!((x_bar(&v, 5, 1.0).unwrap() - (30.0 + sd)).abs() < 1e-9);
        assert!((x_bar(&v, 5, 0.0).unwrap() - 30.0).abs() < 1e-9);
    }

    #[test]
    fn the_cost_rule_rejects_a_setup_whose_round_trip_cost_is_over_20_percent_of_r() {
        assert!(cost_too_high(15.0, 8.0, 20.0).unwrap().contains("20%"));
        assert!(cost_too_high(15.0, 3.0, 20.0).is_none(), "3% is exactly 20% of 15%");
        assert!(cost_too_high(50.0, 8.0, 20.0).is_none());
        assert!(cost_too_high(15.0, 8.0, 0.0).is_none(), "0 turns the rule off");
        // R comes from the structural stop or the percent stop, whichever is closer
        let plan = Plan { stop_price: 0.9, ..Default::default() };
        assert!((risk_pct(Some(&plan), 1.0, -30.0).unwrap() - 10.0).abs() < 1e-9);
        assert!((risk_pct(Some(&plan), 1.0, -5.0).unwrap() - 5.0).abs() < 1e-9);
        assert!((risk_pct(None, 1.0, -30.0).unwrap() - 30.0).abs() < 1e-9);
        assert_eq!(risk_pct(None, 1.0, -100.0), None);
    }

    #[test]
    fn the_lanes_are_reachable_through_one_entry_point_and_candle_lanes_have_special_moments() {
        let s = st();
        for l in ["sweep-reclaim", "bos-fvg", "proof-momentum", "dip-reclaim", "attention-early", "attention-early-clean", "quick-scalp"] {
            assert!(setup_for(l, &s, &[], &info(), at(100.0)).is_some(), "{l}");
            assert!(s.styles().iter().any(|x| x == l));
        }
        assert!(setup_for("breakout", &s, &[], &info(), at(100.0)).is_none());
        assert!(is_special_time("sweep-reclaim", &s, T0, at(75.0)) && !is_special_time("sweep-reclaim", &s, T0, at(76.0)));
        assert!(is_special_time("bos-fvg", &s, T0, at(210.0)) && is_special_time("dip-reclaim", &s, T0, at(300.0)));
        assert!(!is_special_time("quick-scalp", &s, T0, at(300.0)));
        // the strategies entry point gives the same verdict
        let m = sweep_market(0.98, 0.1, 3);
        assert!(crate::strategies::verdict_for("sweep-reclaim", &s, &m, &info(), at(75.0)).is_enter());
    }

    #[test]
    fn config_exits_of_the_added_lanes_are_what_the_spec_says() {
        let base = crate::config::Config::from_json(include_str!("../../config.json")).unwrap();
        let st = &base.strategies;
        let pm = st.lane_config("proof-momentum", &base).unwrap().exits;
        assert_eq!((pm.tranches[0].at_pct, pm.tranches[0].sell_pct, pm.trailing_stop_pct, pm.hard_stop_pct), (100.0, 50.0, 30.0, -30.0));
        assert_eq!((pm.stall_exit.from_seconds, pm.stall_exit.min_pct), (900, 15.0));
        let ae = st.lane_config("attention-early-clean", &base).unwrap().exits;
        assert_eq!((ae.tranches[0].at_pct, ae.trailing_stop_pct, ae.hard_stop_pct, ae.stall_exit.from_seconds, ae.stall_exit.min_pct), (100.0, 25.0, -30.0, 300, 20.0));
        let qs = st.lane_config("quick-scalp", &base).unwrap().exits;
        assert_eq!((qs.tranches[0].at_pct, qs.tranches[0].sell_pct, qs.hard_stop_pct, qs.stall_exit.from_seconds, qs.stall_exit.min_pct), (25.0, 100.0, -15.0, 180, 5.0));
        assert_eq!(st.max_open_for("quick-scalp"), 2);
        assert_eq!(st.fixed_size_for("sweep-reclaim"), Some(0.1));
        assert_eq!(st.fixed_size_for("shadow-bos-fvg"), Some(0.1));
        assert_eq!(st.fixed_size_for("momentum"), None);
        assert!(st.uses_cost_rule("sweep-reclaim") && !st.uses_cost_rule("quick-scalp"));
        assert!(!st.near_graduation_applies("grad-confirm", "deep-sprint") && !st.near_graduation_applies("deep-sprint", "deep-sprint") && st.near_graduation_applies("momentum", "deep-sprint"));
    }

    // ---------------------------------------------------------------- setuh-dip and monty-dip-entry

    fn community_market(ath_mult: f64, last_mult: f64, traders: usize) -> Vec<Trade> {
        let mut v: Vec<Trade> = (0..traders).map(|i| tr(&format!("t{i:02}"), true, 10.0 + i as f64 * 8.0, 1.0 + (ath_mult - 1.0) * (i as f64 + 1.0) / traders as f64, 0.6, 20.0)).collect();
        v.push(tr("seller", false, 200.0, last_mult, 0.3, 18.0));
        v
    }

    fn setuh_info<'a>() -> CoinInfo<'a> {
        CoinInfo { x_community: Some(true), ca_confirmed: Some(true), insiders_pct: Some(10.0), ..info() }
    }

    #[test]
    fn setuh_dip_enters_on_the_40_to_50_percent_dip_after_a_2x_high_for_a_confirmed_community_coin() {
        let d = SetuhDip::default();
        let o = setuh_dip(&d, &community_market(3.5, 2.0, 12), &setuh_info(), at(210.0));
        assert!(enters(&o), "{}", why(&o));
        assert!(o.unwrap().plan.is_none());
        // unknown X data is a skip; a coin with no community link waits; the bio not tying the coin to it waits
        assert!(why(&setuh_dip(&d, &community_market(3.5, 2.0, 12), &CoinInfo { x_community: None, ..setuh_info() }, at(210.0))).contains("unknown never passes"));
        assert!(why(&setuh_dip(&d, &community_market(3.5, 2.0, 12), &CoinInfo { x_community: Some(false), ..setuh_info() }, at(210.0))).contains("no X community"));
        assert!(why(&setuh_dip(&d, &community_market(3.5, 2.0, 12), &CoinInfo { ca_confirmed: Some(false), ..setuh_info() }, at(210.0))).contains("do not mention"));
        assert!(why(&setuh_dip(&d, &community_market(3.5, 2.0, 12), &CoinInfo { ca_confirmed: None, ..setuh_info() }, at(210.0))).contains("unknown never passes"));
        // filters: age, dev, insiders, traders, market cap
        assert!(matches!(setuh_dip(&d, &community_market(3.5, 2.0, 12), &setuh_info(), at(41.0 * 60.0)), Err(Verdict::Reject(_))));
        assert!(why(&setuh_dip(&d, &community_market(3.5, 2.0, 12), &CoinInfo { creator_initial_tokens: 0.06 * SUPPLY_TOKENS, ..setuh_info() }, at(210.0))).contains("creator holds"));
        assert!(why(&setuh_dip(&d, &community_market(3.5, 2.0, 12), &CoinInfo { insiders_pct: Some(25.0), ..setuh_info() }, at(210.0))).contains("insiders hold"));
        assert!(why(&setuh_dip(&d, &community_market(3.5, 2.0, 12), &CoinInfo { insiders_pct: None, ..setuh_info() }, at(210.0))).contains("not measured"));
        assert!(why(&setuh_dip(&d, &community_market(3.5, 2.0, 9), &setuh_info(), at(210.0))).contains("real traders"));
        assert!(why(&setuh_dip(&d, &community_market(3.5, 1.7, 12), &setuh_info(), at(210.0))).contains("market cap"));
        // a wallet that trades 30 times is a bot and does not count
        let mut bots = community_market(3.5, 2.0, 10);
        bots.extend((0..30).map(|k| tr("bot", true, 20.0 + k as f64, 1.2, 0.01, 20.0)));
        assert!(why(&setuh_dip(&d, &bots, &setuh_info(), at(210.0))).contains("real traders"), "{}", why(&setuh_dip(&d, &bots, &setuh_info(), at(210.0))));
        // the dip: too small waits, too deep is rejected, a high under 2x waits
        assert!(why(&setuh_dip(&d, &community_market(3.5, 2.5, 12), &setuh_info(), at(210.0))).contains("dip"));
        assert!(matches!(setuh_dip(&d, &community_market(7.0, 3.4, 12), &setuh_info(), at(210.0)), Err(Verdict::Reject(_))));
        assert!(why(&setuh_dip(&d, &community_market(3.5, 2.0, 12), &CoinInfo { launch_price: 6.0e-8, ..setuh_info() }, at(210.0))).contains("all-time high"));
    }

    /// 30 buyers in about a minute (peak 1.58x), then a pullback trade to `back` times the launch price.
    fn monty_market(back: f64, start: f64) -> Vec<Trade> {
        let mut v = vec![tr("first", true, 1.0, start, 0.3, 5.0)];
        v.extend((0..30).map(|i| tr(&format!("u{i:02}"), true, 65.0 + i as f64 * 2.0, 1.0 + 0.02 * i as f64, 0.3, 10.0)));
        v.push(tr("pb", true, 140.0, back, 0.3, 10.0));
        v
    }

    #[test]
    fn monty_dip_waits_for_a_10_to_20_percent_pullback_after_the_signal_and_does_not_buy_the_spike() {
        let m = MontyDip::default();
        let o = monty_dip(&m, &monty_market(1.58 * 0.85, 1.0), &info(), at(145.0));
        assert!(enters(&o), "{}", why(&o));
        assert!(why(&monty_dip(&m, &monty_market(1.58, 1.0), &info(), at(145.0))).contains("pullback"), "the spike itself is not bought");
        assert!(why(&monty_dip(&m, &monty_market(1.58 * 0.95, 1.0), &info(), at(145.0))).contains("waiting for"));
        assert!(why(&monty_dip(&m, &monty_market(1.58 * 0.7, 1.0), &info(), at(145.0))).contains("more than"));
        // no pullback within 3 minutes of the signal: rejected
        assert!(matches!(monty_dip(&m, &monty_market(1.58, 1.0), &info(), at(115.0 + 200.0)), Err(Verdict::Reject(w)) if w.contains("pullback")));
        // 5k to 20k in one move with no pullback: skipped as a vertical move
        assert!(matches!(monty_dip(&m, &monty_market(1.58, 0.3), &info(), at(115.0 + 200.0)), Err(Verdict::Reject(w)) if w.contains("vertical")));
        // no signal: too few buyers
        assert!(why(&monty_dip(&m, &monty_market(1.3, 1.0)[..12], &info(), at(145.0))).contains("no momentum signal"));
    }

    #[test]
    fn the_monty_arms_differ_only_in_where_initials_come_out() {
        let base = crate::config::Config::from_json(include_str!("../../config.json")).unwrap();
        let st = &base.strategies;
        let a = st.lane_config("monty-dip-entry", &base).unwrap().exits;
        let b = st.lane_config("monty-dip-entry-3x", &base).unwrap().exits;
        assert_eq!((a.tranches[0].at_pct, a.tranches[0].sell_pct, a.trailing_stop_pct, a.hard_stop_pct), (100.0, 50.0, 25.0, -30.0));
        assert_eq!((b.tranches[0].at_pct, b.trailing_stop_pct, b.hard_stop_pct), (200.0, 25.0, -30.0));
        let s = st.lane_config("setuh-dip", &base).unwrap().exits;
        assert_eq!((s.tranches[0].at_pct, s.tranches[0].sell_pct, s.trailing_stop_pct, s.hard_stop_pct), (40.0, 50.0, 15.0, -6.5));
        assert_eq!(st.max_open_for("setuh-dip"), 3);
        assert!(setup_for("monty-dip-entry-3x", st, &[], &info(), at(10.0)).is_some() && setup_for("setuh-dip", st, &[], &info(), at(10.0)).is_some());
    }

    // ---------------------------------------------------------------- SPEC 6e: meta lanes, structure filter, presets

    use crate::meta::MetaCtx;

    fn beta_ctx() -> MetaCtx {
        MetaCtx { theme: "cyber".into(), label: "cyber".into(), active: true, coins: 4, is_runner: false, runner_mint: "RUN".into(), runner_symbol: "CYBER".into(), runner_mcap_sol: 600.0, runner_peak_mcap_sol: 650.0, runner_drop_pct: 5.0, coin_mcap_sol: 45.0, vamp_by: None }
    }

    /// 4 buyers in the first minute, 8 in the second: rising buys on a small coin (price 1.5x launch, about 45 SOL market cap).
    fn beta_market() -> Vec<Trade> {
        let mut v: Vec<Trade> = (0..4).map(|i| tr(&format!("a{i}"), true, 10.0 + i as f64 * 10.0, 1.2, 0.5, 8.0)).collect();
        v.extend((0..8).map(|i| tr(&format!("b{i}"), true, 62.0 + i as f64 * 6.0, 1.3 + i as f64 * 0.03, 0.5, 9.0)));
        v
    }

    #[test]
    fn meta_beta_buys_a_small_coin_of_an_active_meta_with_rising_buys() {
        let b = MetaBeta::default();
        let ci = CoinInfo { meta: Some(beta_ctx()), ..info() };
        let o = meta_beta(&b, &beta_market(), &ci, at(115.0));
        assert!(enters(&o), "{}", why(&o));
        assert!(o.unwrap().reason.contains("beta of \"cyber\""));
    }

    #[test]
    fn meta_beta_waits_or_rejects_for_each_rule() {
        let b = MetaBeta::default();
        let m = beta_market();
        let go = |ctx: Option<MetaCtx>, t: &[Trade]| meta_beta(&b, t, &CoinInfo { meta: ctx, ..info() }, at(115.0));
        assert!(why(&go(None, &m)).contains("no meta known"));
        assert!(why(&go(Some(MetaCtx { active: false, ..beta_ctx() }), &m)).contains("not an active meta"));
        assert!(matches!(go(Some(MetaCtx { is_runner: true, ..beta_ctx() }), &m), Err(Verdict::Reject(w)) if w.contains("runner")));
        // a beta reaches at most about 10% of the runner's market cap (Spyzer)
        assert!(why(&go(Some(MetaCtx { runner_mcap_sol: 300.0, ..beta_ctx() }), &m)).contains("of the runner"));
        // the meta is dying: the runner is 40% under its peak
        assert!(matches!(go(Some(MetaCtx { runner_drop_pct: 41.0, ..beta_ctx() }), &m), Err(Verdict::Reject(w)) if w.contains("dying")));
        // the vamp guard: a better matching coin of the theme is gaining
        assert!(why(&go(Some(MetaCtx { vamp_by: Some("CYBER2".into()), ..beta_ctx() }), &m)).contains("vamp guard"));
        // too few buyers, buys not rising, the creator sold
        assert!(why(&go(Some(beta_ctx()), &m[..8])).contains("buyers in"));
        let flat: Vec<Trade> = (0..8).map(|i| tr(&format!("a{i}"), true, 10.0 + i as f64 * 7.0, 1.3, 0.5, 8.0)).chain((0..6).map(|i| tr(&format!("b{i}"), true, 70.0 + i as f64 * 8.0, 1.3, 0.5, 9.0))).collect();
        assert!(why(&go(Some(beta_ctx()), &flat)).contains("not rising"));
        let mut sold = m.clone();
        sold.push(tr("creator", false, 100.0, 1.3, 0.5, 9.0));
        assert!(matches!(go(Some(beta_ctx()), &sold), Err(Verdict::Reject(w)) if w.contains("creator")));
    }

    #[test]
    fn the_meta_beta_lane_runs_on_the_shipped_exits_half_at_100_percent_trail_25_stop_30() {
        let base = crate::config::Config::from_json(include_str!("../../config.json")).unwrap();
        let e = base.strategies.lane_config("meta-beta", &base).unwrap().exits;
        assert_eq!((e.tranches[0].at_pct, e.tranches[0].sell_pct, e.trailing_stop_pct, e.hard_stop_pct), (100.0, 50.0, 25.0, -30.0));
        let r = base.strategies.lane_config("meta-runner-dip", &base).unwrap().exits;
        assert_eq!((r.tranches[0].at_pct, r.trailing_stop_pct, r.hard_stop_pct), (40.0, 15.0, -6.5));
        assert_eq!(base.strategies.meta_beta.runner_drop_exit_pct, 40.0);
        assert!(setup_for("meta-beta", &base.strategies, &[], &info(), at(10.0)).is_some() && setup_for("meta-runner-dip", &base.strategies, &[], &info(), at(10.0)).is_some());
    }

    #[test]
    fn meta_runner_dip_buys_the_runner_on_a_40_to_50_percent_dip_and_only_the_runner() {
        let d = MetaRunnerDip::default();
        let runner = MetaCtx { is_runner: true, runner_mint: "M".into(), ..beta_ctx() };
        let ci = CoinInfo { meta: Some(runner.clone()), ..info() };
        let m = community_market(3.5, 2.0, 12);
        let o = meta_runner_dip(&d, &m, &ci, at(210.0));
        assert!(enters(&o), "{}", why(&o));
        // not the runner, not an active meta, a dip too small, a dip too deep, a high under 2x
        assert!(why(&meta_runner_dip(&d, &m, &CoinInfo { meta: Some(beta_ctx()), ..info() }, at(210.0))).contains("not the runner"));
        assert!(why(&meta_runner_dip(&d, &m, &CoinInfo { meta: Some(MetaCtx { active: false, ..runner.clone() }), ..info() }, at(210.0))).contains("not an active meta"));
        assert!(why(&meta_runner_dip(&d, &community_market(3.5, 2.5, 12), &ci, at(210.0))).contains("dip"));
        assert!(matches!(meta_runner_dip(&d, &community_market(7.0, 3.4, 12), &ci, at(210.0)), Err(Verdict::Reject(w)) if w.contains("breaking down")));
        assert!(why(&meta_runner_dip(&d, &m, &CoinInfo { launch_price: 6.0e-8, ..ci.clone() }, at(210.0))).contains("high only"));
        assert!(why(&meta_runner_dip(&d, &m, &CoinInfo { meta: Some(MetaCtx { vamp_by: Some("X".into()), ..runner }), ..info() }, at(210.0))).contains("vamp guard"));
    }

    /// 15 s candles from (first price, second price) pairs in multiples of the launch price: two buys by two distinct wallets each.
    fn candle_market(pairs: &[(f64, f64)]) -> (Vec<Trade>, i64) {
        let mut v = vec![];
        for (k, (a, b)) in pairs.iter().enumerate() {
            v.push(tr(&format!("u{}", 2 * k), true, k as f64 * 15.0 + 3.0, *a, 1.0, 20.0));
            v.push(tr(&format!("u{}", 2 * k + 1), true, k as f64 * 15.0 + 9.0, *b, 1.0, 20.0));
        }
        (v, at(pairs.len() as f64 * 15.0 + 0.5))
    }

    /// An early high of 3.8x, then lower highs and lower lows down to 2.1x: a falling knife 45% under its high.
    const KNIFE: [(f64, f64); 11] = [(1.0, 1.6), (1.3, 2.4), (2.0, 3.0), (2.6, 3.8), (2.8, 3.3), (2.4, 3.0), (2.5, 3.1), (2.0, 2.7), (2.1, 2.8), (1.8, 2.3), (1.9, 2.1)];
    /// The same high and the same 2.1x price now, but higher highs and higher lows: the last higher low (1.8) still holds.
    const HEALTHY: [(f64, f64); 8] = [(1.0, 1.5), (1.5, 2.2), (1.4, 2.0), (1.6, 2.8), (1.9, 2.6), (1.8, 3.8), (2.3, 3.4), (3.0, 2.1)];

    fn dip_info<'a>() -> CoinInfo<'a> {
        setuh_info()
    }

    #[test]
    fn the_structure_filter_blocks_a_dip_in_a_falling_market_and_buys_one_whose_last_higher_low_holds() {
        let (knife, now_k) = candle_market(&KNIFE);
        let (healthy, now_h) = candle_market(&HEALTHY);
        let sk = crate::structure::analyze(&knife, T0, 15, now_k);
        let sh = crate::structure::analyze(&healthy, T0, 15, now_h);
        assert_eq!(sk.trend, crate::structure::Trend::Bearish, "{}", sk.text);
        assert_eq!(sh.trend, crate::structure::Trend::Bullish, "{}", sh.text);
        let mut st = st();
        // both are the same Setuh dip (high 3.8x, now 2.1x), so the lane's own rule says enter on both
        for (m, now) in [(&knife, now_k), (&healthy, now_h)] {
            let o = setuh_dip(&st.setuh_dip, m, &dip_info(), now);
            assert!(enters(&o), "{}", why(&o));
        }
        assert!(st.opts_for("setuh-dip").require_structure, "on by default for the dip lanes");
        // with the filter on (the default) the knife is a wait and the healthy dip enters
        match crate::strategies::verdict_for("setuh-dip", &st, &knife, &dip_info(), now_k) {
            Verdict::Wait(w) => assert!(w.contains("structure filter") && w.contains("lower highs"), "{w}"),
            other => panic!("{other:?}"),
        }
        assert!(crate::strategies::verdict_for("setuh-dip", &st, &healthy, &dip_info(), now_h).is_enter());
        // the option can be turned off for the lane
        st.lane_options.insert("setuh-dip".into(), crate::config::LaneOpts { require_structure: Some(false), ..Default::default() });
        assert!(crate::strategies::verdict_for("setuh-dip", &st, &knife, &dip_info(), now_k).is_enter());
        // and on for any other lane: quick-scalp has it off by default
        assert!(!Strategies::default().opts_for("quick-scalp").require_structure);
        let mut on = Strategies::default();
        on.lane_options.insert("quick-scalp".into(), crate::config::LaneOpts { require_structure: Some(true), ..Default::default() });
        assert!(entry_gate("quick-scalp", &on, &knife, &info(), now_k).is_some());
        assert!(entry_gate("quick-scalp", &on, &healthy, &info(), now_h).is_none());
        assert!(entry_gate("quick-scalp", &Strategies::default(), &knife, &info(), now_k).is_none());
    }

    /// 20 buyers in 60 s with a rising rate, price from 1.0x to `end` times the launch price, 10 SOL in the curve.
    fn momentum_market(end: f64) -> Vec<Trade> {
        (0..24).map(|i| tr(&format!("m{i:02}"), true, 2.0 + 62.0 * (i as f64 / 23.0).powf(0.6), 1.0 + (end - 1.0) * i as f64 / 23.0, 0.8, 10.0)).collect()
    }

    #[test]
    fn the_preset_momentum_lanes_run_the_momentum_entry_behind_their_preset() {
        let st = st();
        let ci = info();
        // the momentum entry on its own (no preset): enters at the observation window
        let m = momentum_market(1.8);
        let o = momentum_entry(&st.setuh_preset_momentum, &st.momentum_ref, &m, &ci, at(66.0));
        assert!(enters(&o), "{}", why(&o));
        assert!(why(&momentum_entry(&st.setuh_preset_momentum, &st.momentum_ref, &m, &ci, at(30.0))).contains("observation needs"));
        assert!(matches!(momentum_entry(&st.setuh_preset_momentum, &st.momentum_ref, &m, &ci, at(400.0)), Err(Verdict::Reject(w)) if w.contains("observation window")));
        // Setuh preset, new pairs: market cap at least $7k. 1.8x launch = 54 SOL = $8.1k at $150: passes
        assert!(crate::strategies::verdict_for("setuh-preset-momentum", &st, &m, &ci, at(66.0)).is_enter());
        // 1.3x = 39 SOL = $5.9k: the momentum entry still enters, the Setuh preset says wait, the TJR preset (volume at least $50) passes
        let small = momentum_market(1.3);
        assert!(enters(&momentum_entry(&st.setuh_preset_momentum, &st.momentum_ref, &small, &ci, at(66.0))), "the momentum entry alone is fine");
        match crate::strategies::verdict_for("setuh-preset-momentum", &st, &small, &ci, at(66.0)) {
            Verdict::Wait(w) => assert!(w.contains("Setuh preset, new pairs") && w.contains("market cap"), "{w}"),
            other => panic!("{other:?}"),
        }
        assert!(crate::strategies::verdict_for("tjr-preset-momentum", &st, &small, &ci, at(66.0)).is_enter());
        // TJR preset, new pairs: volume at least $50 (about 0.33 SOL): a nearly silent coin waits
        let quiet: Vec<Trade> = momentum_market(1.3).into_iter().map(|t| Trade { sol: 0.001, ..t }).collect();
        match crate::strategies::verdict_for("tjr-preset-momentum", &st, &quiet, &ci, at(66.0)) {
            Verdict::Wait(w) => assert!(w.contains("TJR preset") || w.contains("momentum score"), "{w}"),
            other => panic!("{other:?}"),
        }
        // a non-preset lane is not touched by presets, and the user can put any lane behind one
        assert!(entry_gate("quick-scalp", &st, &small, &ci, at(66.0)).is_none());
        let mut behind = st.clone();
        behind.lane_options.insert("quick-scalp".into(), crate::config::LaneOpts { preset: Some("setuh".into()), ..Default::default() });
        assert!(entry_gate("quick-scalp", &behind, &small, &ci, at(66.0)).unwrap().contains("Setuh preset"));
        assert!(entry_gate("quick-scalp", &behind, &m, &ci, at(66.0)).is_none());
    }

    #[test]
    fn the_preset_momentum_lanes_keep_the_momentum_exits_untouched() {
        let base = crate::config::Config::from_json(include_str!("../../config.json")).unwrap();
        for l in ["setuh-preset-momentum", "tjr-preset-momentum"] {
            let c = base.strategies.lane_config(l, &base).unwrap();
            assert_eq!(c.exits, base.exits, "{l}");
        }
    }

    // ---------------------------------------------------------------- x-thesis

    fn th(post_sec: f64) -> crate::xmon::thesis::ThesisCtx {
        crate::xmon::thesis::ThesisCtx { signal_id: 1, handle: "kolacct".into(), post_url: "https://x.com/kolacct/status/1".into(), post_ms: at(post_sec), kind: "ticker".into(), lane_ok: true, points: 3.0, pre_rise_pct: Some(10.0), pre_rise_limit_pct: 50.0, big_sell_limit_pct: 1.0 }
    }

    fn xt_info<'a>(post_sec: f64) -> CoinInfo<'a> {
        CoinInfo { thesis: Some(th(post_sec)), ..info() }
    }

    /// Price 1.0x at the post (100 s), then the given (second, multiple) points.
    fn xt_market(after: &[(f64, f64)]) -> Vec<Trade> {
        let mut v = vec![tr("a", true, 50.0, 1.0, 0.3, 6.0), tr("b", true, 99.0, 1.0, 0.3, 6.0)];
        for (i, (s, m)) in after.iter().enumerate() {
            v.push(tr(&format!("c{i}"), *m >= 1.0, *s, *m, if *m >= 1.0 { 0.3 } else { 0.05 }, 6.0));
        }
        v
    }

    #[test]
    fn x_thesis_buys_in_the_first_two_minutes_only_while_the_price_moved_under_25_percent() {
        let x = XThesis::default();
        let o = x_thesis(&x, &xt_market(&[(110.0, 1.1)]), &xt_info(100.0), at(115.0));
        assert!(enters(&o), "{}", why(&o));
        assert!(why(&o).contains("named by @kolacct") && why(&o).contains("moved +10%"), "{}", why(&o));
        // up 30% since the post: that is the spike, the lane waits
        let o = x_thesis(&x, &xt_market(&[(110.0, 1.3)]), &xt_info(100.0), at(115.0));
        assert!(!enters(&o) && why(&o).contains("waiting for a 10% pullback"), "{}", why(&o));
        // after the first 2 minutes the fast path is closed even for a small move
        let o = x_thesis(&x, &xt_market(&[(110.0, 1.1)]), &xt_info(100.0), at(100.0 + 130.0));
        assert!(!enters(&o), "{}", why(&o));
    }

    #[test]
    fn x_thesis_waits_for_a_pullback_of_10_percent_from_the_high_since_the_post() {
        let x = XThesis::default();
        // up 40% then back to 1.25 (over 10% under the 1.4 high)
        let m = xt_market(&[(110.0, 1.4), (200.0, 1.25)]);
        let o = x_thesis(&x, &m, &xt_info(100.0), at(205.0));
        assert!(enters(&o), "{}", why(&o));
        assert!(why(&o).contains("pulled back 11%"), "{}", why(&o));
        // only 5% under the high: keep waiting
        let m = xt_market(&[(110.0, 1.4), (200.0, 1.33)]);
        let o = x_thesis(&x, &m, &xt_info(100.0), at(205.0));
        assert!(matches!(o, Err(Verdict::Wait(_))), "{}", why(&o));
    }

    #[test]
    fn x_thesis_rejects_a_late_post_a_big_coin_a_failed_thesis_and_the_exit_liquidity_cases() {
        let x = XThesis::default();
        let good = xt_market(&[(110.0, 1.1)]);
        // 11 minutes after the post
        let o = x_thesis(&x, &good, &xt_info(100.0), at(100.0 + 11.0 * 60.0));
        assert!(matches!(&o, Err(Verdict::Reject(w)) if w.contains("11 minutes old")), "{}", why(&o));
        // the coin's own market cap over the limit (35x3e-8 x 1e9 = 105 SOL)
        let o = x_thesis(&x, &xt_market(&[(110.0, 3.6)]), &xt_info(100.0), at(115.0));
        assert!(matches!(&o, Err(Verdict::Reject(w)) if w.contains("over the 100 SOL limit")), "{}", why(&o));
        // 30% under the price at the post
        let o = x_thesis(&x, &xt_market(&[(110.0, 0.7)]), &xt_info(100.0), at(115.0));
        assert!(matches!(&o, Err(Verdict::Reject(w)) if w.contains("thesis is not holding")), "{}", why(&o));
        // the coin already rose 80% before the post (measured when the signal was made)
        let mut ci = xt_info(100.0);
        ci.thesis.as_mut().unwrap().pre_rise_pct = Some(80.0);
        let o = x_thesis(&x, &good, &ci, at(115.0));
        assert!(matches!(&o, Err(Verdict::Reject(w)) if w.contains("exit-liquidity guard") && w.contains("80%")), "{}", why(&o));
        // a wallet sold 2% of the supply after the post
        let mut dump = good.clone();
        dump.push(Trade { tokens: 2.0e7, ..tr("whale", false, 105.0, 1.05, 0.6, 6.0) });
        let o = x_thesis(&x, &dump, &xt_info(100.0), at(115.0));
        assert!(matches!(&o, Err(Verdict::Reject(w)) if w.contains("exit-liquidity guard") && w.contains("2.0%")), "{}", why(&o));
        // nobody named the coin, or only its theme: it waits, never rejects (a post may still come)
        assert!(matches!(x_thesis(&x, &good, &info(), at(115.0)), Err(Verdict::Wait(_))));
        let mut theme = xt_info(100.0);
        theme.thesis.as_mut().unwrap().lane_ok = false;
        assert!(matches!(x_thesis(&x, &good, &theme, at(115.0)), Err(Verdict::Wait(w)) if w.contains("only the meta's runner")));
    }

    #[test]
    fn the_x_thesis_lane_runs_on_the_shipped_exits_half_at_60_trail_20_stop_25_and_20_minutes() {
        let base = crate::config::Config::from_json(include_str!("../../config.json")).unwrap();
        let e = base.strategies.lane_config("x-thesis", &base).unwrap().exits;
        assert_eq!((e.tranches[0].at_pct, e.tranches[0].sell_pct, e.trailing_stop_pct, e.hard_stop_pct, e.max_hold_seconds), (60.0, 50.0, 20.0, -25.0, 1200));
        assert_eq!(base.strategies.extra_lane("x-thesis").unwrap().size_sol, 0.06);
        assert!(setup_for("x-thesis", &base.strategies, &[], &info(), at(10.0)).is_some());
    }
}
