//! Thesis signals from followed X accounts (SPEC 4e-2): what a post names, price checks around the post, and how a signal turned out.
//!
//! Pure functions only. Nothing here reads X, trades or touches the database. This is NOT copy trading: a followed account's post is
//! a narrative signal that is measured on its own record, and every coin still has to pass Scam Shield and the lane's own rules.

use crate::pump::{Trade, SUPPLY_TOKENS};

/// What one post names.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Extracted {
    /// Contract addresses (base58, 32 to 44 characters), in the order they appear.
    pub cas: Vec<String>,
    /// Cashtags without the dollar sign, upper case ("$bonk" gives "BONK").
    pub tickers: Vec<String>,
    /// Lower-case words that could name a theme (generic words are dropped).
    pub words: Vec<String>,
}

impl Extracted {
    pub fn is_empty(&self) -> bool {
        self.cas.is_empty() && self.tickers.is_empty() && self.words.is_empty()
    }
}

const B58: &str = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
/// A post with more cashtags than this is a list of coins, not a thesis about one: its tickers are ignored.
pub const MAX_TICKERS_PER_POST: usize = 5;

fn is_ca(tok: &str) -> bool {
    (32..=44).contains(&tok.len()) && tok.chars().all(|c| B58.contains(c)) && !tok.chars().all(|c| c.is_ascii_digit())
}

/// Read contract addresses, cashtags and theme words from a post's text.
pub fn extract(text: &str) -> Extracted {
    let mut out = Extracted::default();
    for tok in text.split(|c: char| !c.is_ascii_alphanumeric()) {
        if is_ca(tok) && !out.cas.iter().any(|c| c == tok) {
            out.cas.push(tok.to_string());
        }
    }
    // cashtags: "$" at the start or after a non-word character, then 2 to 12 letters or digits with at least one letter
    let chars: Vec<char> = text.chars().collect();
    let mut tags: Vec<String> = vec![];
    for (i, c) in chars.iter().enumerate() {
        if *c != '$' || (i > 0 && (chars[i - 1].is_alphanumeric() || chars[i - 1] == '_')) {
            continue;
        }
        let tag: String = chars[i + 1..].iter().take_while(|x| x.is_ascii_alphanumeric()).collect();
        if (2..=12).contains(&tag.len()) && tag.chars().any(|x| x.is_ascii_alphabetic()) {
            let up = tag.to_ascii_uppercase();
            if !tags.contains(&up) {
                tags.push(up);
            }
        }
    }
    if tags.len() <= MAX_TICKERS_PER_POST {
        out.tickers = tags;
    }
    // the words of the post without the addresses (an address is not a theme)
    let plain: String = text.split_whitespace().filter(|w| !is_ca(w.trim_matches(|c: char| !c.is_ascii_alphanumeric()))).collect::<Vec<_>>().join(" ");
    out.words = crate::meta::words(&plain, 3);
    out
}

// ------------------------------------------------------------------ price checks around a post

fn sorted(trades: &[Trade]) -> Vec<&Trade> {
    let mut v: Vec<&Trade> = trades.iter().filter(|t| t.price() > 0.0).collect();
    v.sort_by_key(|t| (t.recv_ms, t.slot));
    v
}

/// The price of the newest trade at or before `ms`.
pub fn price_at(trades: &[Trade], ms: i64) -> Option<f64> {
    sorted(trades).into_iter().filter(|t| t.recv_ms <= ms).next_back().map(|t| t.price())
}

/// The price of the first trade after `ms`.
pub fn first_price_after(trades: &[Trade], ms: i64) -> Option<f64> {
    sorted(trades).into_iter().find(|t| t.recv_ms > ms).map(|t| t.price())
}

/// The newest price known.
pub fn last_price(trades: &[Trade]) -> Option<f64> {
    sorted(trades).last().map(|t| t.price())
}

/// How far the coin rose in the `mins` minutes before the post (percent). The start is the price at that moment, or the first price
/// we saw when the coin is younger than that. None when there is no price before the post.
pub fn rise_before(trades: &[Trade], post_ms: i64, mins: u32) -> Option<f64> {
    let v = sorted(trades);
    let at_post = v.iter().filter(|t| t.recv_ms <= post_ms).next_back()?.price();
    let from = post_ms - mins as i64 * 60_000;
    let start = v.iter().filter(|t| t.recv_ms <= from).next_back().or_else(|| v.first()).map(|t| t.price())?;
    if start <= 0.0 {
        return None;
    }
    Some((at_post / start - 1.0) * 100.0)
}

/// The biggest single sale after the post by a wallet that sold at least `limit_pct` of the supply at once: (wallet, percent of supply).
/// Such a wallet held at least that much, so "a large holder sold right after the post". None when no one did.
pub fn big_sell_after(trades: &[Trade], post_ms: i64, until_ms: i64, limit_pct: f64) -> Option<(String, f64)> {
    trades
        .iter()
        .filter(|t| !t.is_buy && t.recv_ms >= post_ms && t.recv_ms <= until_ms)
        .map(|t| (t.user.clone(), t.tokens / SUPPLY_TOKENS * 100.0))
        .filter(|(_, p)| *p >= limit_pct)
        .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
}

/// The exit-liquidity guard (SPEC 4e-2): the reason to skip a coin, or None. KOLs and their friends sell into the spike a post causes.
pub fn exit_liquidity(trades: &[Trade], post_ms: i64, now_ms: i64, pre_rise_pct: f64, pre_rise_mins: u32, big_sell_pct: f64) -> Option<String> {
    if let Some(r) = rise_before(trades, post_ms, pre_rise_mins) {
        if r > pre_rise_pct {
            return Some(format!("the coin already rose {r:.0}% in the {pre_rise_mins} minutes before the post (limit {pre_rise_pct:.0}%): likely exit liquidity"));
        }
    }
    if let Some((w, p)) = big_sell_after(trades, post_ms, now_ms, big_sell_pct) {
        let short: String = w.chars().take(6).collect();
        return Some(format!("a wallet ({short}...) sold {p:.1}% of the supply right after the post: likely exit liquidity"));
    }
    None
}

// ------------------------------------------------------------------ how a signal turned out

#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    /// hit (up `hit_pct` first), miss (down `miss_pct` first) or flat
    pub label: &'static str,
    pub peak_pct: f64,
    pub low_pct: f64,
    pub end_pct: f64,
    pub trades: usize,
}

/// Judge a signal: from the post-time price `p0`, did the coin go up `hit_pct` or down `miss_pct` within the window? Whichever happens first
/// decides. None when the coin made no trade at all in the window (unknown, never counted).
pub fn judge(trades: &[Trade], start_ms: i64, p0: f64, window_ms: i64, hit_pct: f64, miss_pct: f64) -> Option<Outcome> {
    if p0 <= 0.0 {
        return None;
    }
    let (mut peak, mut low, mut end) = (0.0f64, 0.0f64, 0.0f64);
    let mut label: Option<&'static str> = None;
    let mut n = 0usize;
    for t in sorted(trades).into_iter().filter(|t| t.recv_ms > start_ms && t.recv_ms <= start_ms + window_ms) {
        let pct = (t.price() / p0 - 1.0) * 100.0;
        n += 1;
        peak = peak.max(pct);
        low = low.min(pct);
        end = pct;
        if label.is_none() {
            if pct >= hit_pct {
                label = Some("hit");
            } else if pct <= -miss_pct {
                label = Some("miss");
            }
        }
    }
    if n == 0 {
        return None;
    }
    Some(Outcome { label: label.unwrap_or("flat"), peak_pct: peak, low_pct: low, end_pct: end, trades: n })
}

// ------------------------------------------------------------------ what the x-thesis lane knows

/// A live signal on one coin, as the lane and the boost see it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ThesisCtx {
    /// The signal row this belongs to (for the link to the paper trade).
    pub signal_id: i64,
    pub handle: String,
    pub post_url: String,
    /// When the post was written (ms).
    pub post_ms: i64,
    /// ca | ticker | theme
    pub kind: String,
    /// The x-thesis lane may buy this coin for this signal (a theme signal is bought only on the meta's runner).
    pub lane_ok: bool,
    /// Points the signal adds to the coin's score and to the lanes' buyer bars (0 to 6).
    pub points: f64,
    /// How far the coin rose in the minutes before the post, measured when the signal was made.
    pub pre_rise_pct: Option<f64>,
    pub pre_rise_limit_pct: f64,
    /// A single sale of at least this share of the supply after the post skips the coin.
    pub big_sell_limit_pct: f64,
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: i64 = 1_800_000_000_000;
    const CA: &str = "7GCihgDB8fe6KNjn2MYtkzZcRjQy3t9GHdC8uHYmW2hr";
    const PUMP_CA: &str = "Dz9mQ9NzkBcCsuGPFJ3r1bS4wgqgpJ8cQ5pL7yq2pump";

    fn tr(ms: i64, price: f64, buy: bool, tokens: f64, user: &str) -> Trade {
        // price = v_sol / v_tokens
        Trade { mint: "M".into(), user: user.into(), is_buy: buy, sol: tokens * price, tokens, slot: (ms / 400) as u64, signature: format!("s{ms}"), recv_ms: ms, v_sol: price * 1e9, v_tokens: 1e9, real_sol: 10.0, mayhem: false, non_sol_quote: false, holder_reward: false }
    }

    #[test]
    fn a_post_gives_its_addresses_cashtags_and_theme_words() {
        let e = extract(&format!("Cyber security is the next meta. $CYBR is early, CA {CA} and also {PUMP_CA}. https://x.com/someone/status/1234567890 $100 $bonk"));
        assert_eq!(e.cas, vec![CA.to_string(), PUMP_CA.to_string()]);
        assert_eq!(e.tickers, vec!["CYBR".to_string(), "BONK".to_string()], "a price like $100 is not a ticker");
        assert!(e.words.contains(&"cyber".to_string()) && e.words.contains(&"security".to_string()), "{:?}", e.words);
        assert!(!e.words.iter().any(|w| w.len() >= 32), "an address is not a theme word");
    }

    #[test]
    fn nothing_named_gives_nothing_and_a_list_of_tickers_is_not_a_thesis() {
        assert!(extract("gm everyone").cas.is_empty());
        assert!(extract("gm everyone").tickers.is_empty());
        let list = extract("$AAA $BBB $CCC $DDD $EEE $FFF all of these");
        assert!(list.tickers.is_empty(), "six tickers in one post is a list, not a signal");
        let ok = extract("$AAA $BBB $CCC $DDD $EEE");
        assert_eq!(ok.tickers.len(), 5);
        // glued to a word, or too short or too long, is not a cashtag
        assert!(extract("cash$ABC x$DEF $A $ABCDEFGHIJKLM").tickers.is_empty());
        // not base58 (has 0, O, I or l) or the wrong length is not an address
        assert!(extract("0GCihgDB8fe6KNjn2MYtkzZcRjQy3t9GHdC8uHYmW2hr").cas.is_empty());
        assert!(extract("7GCihgDB8fe6KNjn2MYtkzZcRjQy3t9GHd").cas.len() == 1);
        assert!(extract("7GCihgDB8fe6KNjn2MYtkzZcR").cas.is_empty());
        assert!(extract("12345678901234567890123456789012345").cas.is_empty(), "digits only");
    }

    #[test]
    fn the_price_before_and_after_a_post() {
        let t = vec![tr(T0, 1.0, true, 1e6, "a"), tr(T0 + 60_000, 1.2, true, 1e6, "b"), tr(T0 + 240_000, 2.0, true, 1e6, "c"), tr(T0 + 300_000, 2.2, true, 1e6, "d")];
        assert_eq!(price_at(&t, T0 + 100_000), Some(1.2));
        assert_eq!(price_at(&t, T0 - 1), None);
        assert_eq!(first_price_after(&t, T0 + 100_000), Some(2.0));
        assert_eq!(last_price(&t), Some(2.2));
        // post at +300 s: 5 minutes before is the first price (the coin is younger), so 1.0 -> 2.2
        let r = rise_before(&t, T0 + 300_000, 5).unwrap();
        assert!((r - 120.0).abs() < 1e-6, "{r}");
        // post at +100 s: 1.0 -> 1.2
        assert!((rise_before(&t, T0 + 100_000, 5).unwrap() - 20.0).abs() < 1e-6);
        assert_eq!(rise_before(&t, T0 - 5, 5), None);
    }

    #[test]
    fn exit_liquidity_is_a_big_rise_before_the_post_or_a_big_sale_after_it() {
        let post = T0 + 600_000;
        // up 80% in the 5 minutes before the post
        let spike = vec![tr(T0, 1.0, true, 1e6, "a"), tr(post - 300_000, 1.0, true, 1e6, "a"), tr(post - 1_000, 1.8, true, 1e6, "b")];
        let why = exit_liquidity(&spike, post, post + 30_000, 50.0, 5, 1.0).unwrap();
        assert!(why.contains("rose 80%") && why.contains("exit liquidity"), "{why}");
        // flat before the post, then a wallet sells 2% of the supply right after it
        let dump = vec![tr(T0, 1.0, true, 1e6, "a"), tr(post - 1_000, 1.05, true, 1e6, "b"), tr(post + 10_000, 1.1, false, 20_000_000.0, "bigwallet")];
        let why = exit_liquidity(&dump, post, post + 30_000, 50.0, 5, 1.0).unwrap();
        assert!(why.contains("sold 2.0% of the supply"), "{why}");
        // the same sale BEFORE the post, or a small sale after it, is fine
        let fine = vec![tr(T0, 1.0, true, 1e6, "a"), tr(post - 10_000, 1.0, false, 20_000_000.0, "bigwallet"), tr(post + 10_000, 1.1, false, 5_000_000.0, "small")];
        assert_eq!(exit_liquidity(&fine, post, post + 30_000, 50.0, 5, 1.0), None);
        // 50% exactly is not above the limit
        let edge = vec![tr(post - 300_000, 1.0, true, 1e6, "a"), tr(post - 1_000, 1.5, true, 1e6, "b")];
        assert_eq!(exit_liquidity(&edge, post, post + 1_000, 50.0, 5, 1.0), None);
    }

    #[test]
    fn a_signal_is_a_hit_when_up_50_first_a_miss_when_down_50_first_else_flat() {
        let w = 30 * 60_000;
        let up = vec![tr(T0 + 1_000, 1.1, true, 1e6, "a"), tr(T0 + 120_000, 1.6, true, 1e6, "b"), tr(T0 + 600_000, 0.4, false, 1e6, "c")];
        let o = judge(&up, T0, 1.0, w, 50.0, 50.0).unwrap();
        assert_eq!(o.label, "hit", "up 60% came first, the later crash does not change it");
        assert!((o.peak_pct - 60.0).abs() < 1e-6 && (o.low_pct + 60.0).abs() < 1e-6 && (o.end_pct + 60.0).abs() < 1e-6);
        let down = vec![tr(T0 + 1_000, 0.45, false, 1e6, "a"), tr(T0 + 120_000, 2.0, true, 1e6, "b")];
        assert_eq!(judge(&down, T0, 1.0, w, 50.0, 50.0).unwrap().label, "miss");
        let flat = vec![tr(T0 + 1_000, 1.1, true, 1e6, "a"), tr(T0 + 120_000, 0.9, false, 1e6, "b")];
        assert_eq!(judge(&flat, T0, 1.0, w, 50.0, 50.0).unwrap().label, "flat");
        // trades after the window and before the post do not count; no trade in the window is unknown
        let late = vec![tr(T0 - 5_000, 3.0, true, 1e6, "a"), tr(T0 + w + 1_000, 3.0, true, 1e6, "b")];
        assert_eq!(judge(&late, T0, 1.0, w, 50.0, 50.0), None);
        assert_eq!(judge(&up, T0, 0.0, w, 50.0, 50.0), None);
    }
}
