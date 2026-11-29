//! Market structure on the 15 s candles (Spyzer: "an uptrend is higher highs and higher lows; it is fine to be a little late; do not
//! catch a falling knife"). A STATED RULE of the trader, not a verified result. Pure functions on trades, no network.
//!
//! Swings are found with a one-candle fractal: a swing high is a candle whose high is above the candle before it and not below the
//! candle after it (a swing low is the mirror). The last two swing highs and the last two swing lows give the trend:
//! higher highs and higher lows is bullish, lower highs and lower lows is bearish, anything else is a range. A break of structure is
//! a close beyond the last swing: above the last swing high (bullish) or below the last swing low (bearish, the last higher low has
//! failed). The graded signal `market_structure` logs this on every coin; a lane may also REQUIRE "structure not bearish" at entry.

use crate::pump::Trade;
use crate::setups::{candles, Candle};
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Trend {
    Bullish,
    Bearish,
    Range,
    /// Fewer than two swings on a side: the structure cannot be read yet.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Structure {
    pub trend: Trend,
    pub candles: usize,
    pub swing_highs: usize,
    pub swing_lows: usize,
    pub last_high: f64,
    pub last_low: f64,
    /// A close above the last swing high, after that swing formed.
    pub bos_up: bool,
    /// The price (or a close) is under the last swing low, after that swing formed: the last higher low has failed.
    pub bos_down: bool,
    pub text: String,
}

impl Structure {
    /// "Structure not bearish": no lower highs and lower lows, and the last swing low still holds. Unknown and range pass: only
    /// positive evidence of a falling market blocks.
    pub fn not_bearish(&self) -> bool {
        self.trend != Trend::Bearish && !self.bos_down
    }
    pub fn bearish(&self) -> bool {
        !self.not_bearish()
    }
    /// +1 bullish, -1 bearish, 0 range or unknown (the logged number).
    pub fn score(&self) -> f64 {
        if self.bearish() {
            -1.0
        } else if self.trend == Trend::Bullish {
            1.0
        } else {
            0.0
        }
    }
}

/// Indices of the swing highs and swing lows among the finished candles (the last candle cannot be confirmed, so it is never a swing).
fn swings(cs: &[Candle]) -> (Vec<usize>, Vec<usize>) {
    let (mut hi, mut lo) = (vec![], vec![]);
    for i in 1..cs.len().saturating_sub(1) {
        if cs[i].high > cs[i - 1].high && cs[i].high >= cs[i + 1].high {
            hi.push(i);
        }
        if cs[i].low < cs[i - 1].low && cs[i].low <= cs[i + 1].low {
            lo.push(i);
        }
    }
    (hi, lo)
}

/// The structure of a series of finished candles and the price now.
pub fn of_candles(cs: &[Candle], price_now: f64) -> Structure {
    let (hi, lo) = swings(cs);
    let n = cs.len();
    let mut s = Structure { trend: Trend::Unknown, candles: n, swing_highs: hi.len(), swing_lows: lo.len(), last_high: 0.0, last_low: 0.0, bos_up: false, bos_down: false, text: String::new() };
    if let Some(&i) = hi.last() {
        s.last_high = cs[i].high;
        s.bos_up = cs[i + 1..].iter().any(|c| c.close > cs[i].high);
    }
    if let Some(&i) = lo.last() {
        s.last_low = cs[i].low;
        let after_break = cs[i + 1..].iter().any(|c| c.close < cs[i].low);
        s.bos_down = after_break || (price_now > 0.0 && price_now < cs[i].low);
    }
    if hi.len() >= 2 && lo.len() >= 2 {
        let (h1, h2) = (cs[hi[hi.len() - 2]].high, cs[hi[hi.len() - 1]].high);
        let (l1, l2) = (cs[lo[lo.len() - 2]].low, cs[lo[lo.len() - 1]].low);
        s.trend = if h2 > h1 && l2 > l1 {
            Trend::Bullish
        } else if h2 < h1 && l2 < l1 {
            Trend::Bearish
        } else {
            Trend::Range
        };
    }
    let word = match s.trend {
        Trend::Bullish => "higher highs and higher lows",
        Trend::Bearish => "lower highs and lower lows",
        Trend::Range => "a range (no clear highs and lows pattern)",
        Trend::Unknown => "not enough swings to read yet",
    };
    s.text = format!(
        "{} 15 s candles, {} swing highs, {} swing lows: {}{}{}",
        n,
        hi.len(),
        lo.len(),
        word,
        if s.bos_up { "; broke above the last swing high" } else { "" },
        if s.bos_down { "; fell under the last swing low (the last higher low failed)" } else { "" }
    );
    s
}

/// Structure of a coin from its trades on candles of `candle_secs`, at `now_ms`. The price now is the last trade's price.
pub fn analyze(trades: &[Trade], t0: i64, candle_secs: u32, now_ms: i64) -> Structure {
    let cs = candles(trades, t0, candle_secs.max(1) as i64 * 1000, now_ms);
    let price = trades.iter().filter(|t| t.recv_ms <= now_ms && t.price() > 0.0).max_by_key(|t| (t.slot, t.recv_ms)).map(|t| t.price()).unwrap_or(0.0);
    of_candles(&cs, price)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(i: i64, o: f64, h: f64, l: f64, cl: f64) -> Candle {
        Candle { start_ms: i * 15_000, end_ms: (i + 1) * 15_000, open: o, high: h, low: l, close: cl, buy_sol: 0.0, sell_sol: 0.0, real_sol: 10.0 }
    }

    /// Zig-zag with the given highs and lows alternating (low, high, low, high ...), each candle closing at the midpoint.
    fn zigzag(lows: &[f64], highs: &[f64]) -> Vec<Candle> {
        let mut v = vec![];
        let mut i = 0;
        for k in 0..lows.len().max(highs.len()) {
            if k < lows.len() {
                v.push(c(i, lows[k] + 0.5, lows[k] + 1.0, lows[k], lows[k] + 0.6));
                i += 1;
            }
            if k < highs.len() {
                v.push(c(i, highs[k] - 0.5, highs[k], highs[k] - 1.0, highs[k] - 0.6));
                i += 1;
            }
        }
        v
    }

    #[test]
    fn higher_highs_and_higher_lows_are_bullish_and_the_last_higher_low_holding_passes() {
        let cs = zigzag(&[10.0, 12.0, 14.0], &[15.0, 18.0, 21.0]);
        let s = of_candles(&cs, 19.0);
        assert_eq!(s.trend, Trend::Bullish, "{}", s.text);
        assert!(s.not_bearish() && s.score() == 1.0);
        assert!(s.swing_highs >= 2 && s.swing_lows >= 2);
    }

    #[test]
    fn a_dip_that_stays_above_the_last_higher_low_still_passes_but_losing_it_is_a_falling_knife() {
        let cs = zigzag(&[10.0, 12.0, 14.0], &[15.0, 18.0, 21.0, 20.0]);
        // pulled back to 15: above the last higher low (14), structure still fine
        assert!(of_candles(&cs, 15.0).not_bearish());
        // below 14 the last higher low has failed
        let s = of_candles(&cs, 13.0);
        assert!(s.bos_down && s.bearish() && s.score() == -1.0, "{}", s.text);
    }

    #[test]
    fn lower_highs_and_lower_lows_are_bearish_and_a_range_or_too_few_swings_are_not_blocked() {
        let down = zigzag(&[20.0, 17.0, 14.0], &[24.0, 21.0, 18.0]);
        let s = of_candles(&down, 17.0);
        assert_eq!(s.trend, Trend::Bearish, "{}", s.text);
        assert!(s.bearish());
        let range = zigzag(&[10.0, 11.0, 12.0], &[16.0, 15.0, 14.0]);
        let r = of_candles(&range, 13.0);
        assert_eq!(r.trend, Trend::Range, "{}", r.text);
        assert!(r.not_bearish());
        let few = of_candles(&down[..3], 20.0);
        assert_eq!(few.trend, Trend::Unknown);
        assert!(few.not_bearish() && few.score() == 0.0);
    }

    #[test]
    fn a_close_above_the_last_swing_high_is_a_break_of_structure_up() {
        let mut cs = zigzag(&[10.0, 12.0], &[15.0, 18.0]);
        let n = cs.len() as i64;
        cs.push(c(n, 17.0, 19.5, 16.5, 19.0));
        let s = of_candles(&cs, 19.0);
        assert!(s.bos_up, "{}", s.text);
    }

    #[test]
    fn analyze_builds_the_candles_from_trades() {
        let t0 = 1_800_000_000_000i64;
        let tr = |sec: f64, p: f64| Trade { mint: "M".into(), user: "u".into(), is_buy: true, sol: 1.0, tokens: 1.0 / p, slot: 1000 + (sec * 2.5) as u64, signature: format!("s{sec}"), recv_ms: t0 + (sec * 1000.0) as i64, v_sol: p * 1e9, v_tokens: 1e9, real_sol: 10.0, ..Default::default() };
        let prices = [10.0, 15.0, 11.0, 18.0, 13.0, 21.0, 16.0, 24.0, 19.0];
        let trades: Vec<Trade> = prices.iter().enumerate().map(|(i, p)| tr(i as f64 * 15.0 + 7.0, *p * 1e-8)).collect();
        let s = analyze(&trades, t0, 15, t0 + 9 * 15_000);
        assert_eq!(s.trend, Trend::Bullish, "{}", s.text);
    }
}
