//! Narrative and meta detection (SPEC 6e). PAPER ONLY, pure clustering: no network here.
//!
//! The idea comes from traders who say it in public (SOURCED CLAIMS, not verified results): Megga ("every coin was cyber security, one
//! main runner and betas; pick the main runner of a narrative"), Monty ("a well-made beta play for a clean 2-3x"), Spyzer ("a beta
//! reaches at most about 10% of the runner's market cap", "is it the right coin yet" for vamps) and Insentos.
//!
//! Live coins are grouped into THEMES by the normalised words of their name and ticker and of their description, and by the X
//! post, community or account they link (the Thesis Finder clusters). A META is a theme with at least `minCoins` coins launched within
//! `windowMins` minutes and combined volume above `minVolumeSol`. The RUNNER of a meta is its coin with the highest market cap. The
//! beta lane buys a smaller coin of an active meta; the vamp guard skips a coin when another coin of the same theme matches the theme
//! name or link better and is gaining.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use crate::config::MetaCfg;

/// Words that name nothing: they never make a theme.
const STOP: &[&str] = &[
    "the", "and", "for", "with", "this", "that", "from", "your", "you", "our", "all", "can", "will", "buy", "sell", "hold", "hodl", "coin", "coins", "token", "tokens", "sol", "solana", "pump", "pumpfun", "fun", "moon", "gem", "gems", "official", "new", "crypto", "meme", "memecoin", "community", "cto", "launch", "fair", "degen", "ape", "apes", "lfg", "first", "best", "one", "just", "not", "are", "was", "has", "have", "its", "his", "her", "who", "what", "when", "why", "how", "now", "get", "got", "make", "made", "send", "like", "love", "into", "out", "up", "down", "cult", "based", "only", "ever", "mint", "trade", "trading", "chain", "dex", "https", "http", "www", "com", "xyz", "twitter",
];

/// A coin as the clustering sees it. Built by the engine from the launch message, the metadata and the trade store.
#[derive(Debug, Clone, Default)]
pub struct CoinEntry {
    pub mint: String,
    pub symbol: String,
    pub name: String,
    pub desc: String,
    /// The X story cluster of the coin (the Thesis Finder's post, community or account key), if it links one.
    pub x_key: Option<String>,
    pub t0: i64,
    pub mcap_sol: f64,
    pub peak_mcap_sol: f64,
    /// Trade volume (SOL) of the coin in the window.
    pub volume_sol: f64,
    /// Buys in the last 120 s and in the 120 s before that.
    pub buys_recent: u32,
    pub buys_before: u32,
    pub price_now: f64,
    pub price_2m_ago: f64,
}

/// What a lane knows about its coin's place in a meta.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MetaCtx {
    pub theme: String,
    pub label: String,
    pub active: bool,
    pub coins: u32,
    pub is_runner: bool,
    pub runner_mint: String,
    pub runner_symbol: String,
    pub runner_mcap_sol: f64,
    pub runner_peak_mcap_sol: f64,
    /// How far the runner is under its peak now (percent).
    pub runner_drop_pct: f64,
    pub coin_mcap_sol: f64,
    /// Symbol of a coin of the same theme that matches the theme better and is gaining (the vamp guard), if any.
    pub vamp_by: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetaCoinView {
    pub mint: String,
    pub symbol: String,
    pub mcap_sol: f64,
    /// Share of the runner's market cap (percent).
    pub runner_pct: f64,
    pub is_runner: bool,
    pub gaining: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetaView {
    pub theme: String,
    pub label: String,
    pub active: bool,
    pub coins: Vec<MetaCoinView>,
    pub runner_mint: String,
    pub runner_symbol: String,
    pub runner_mcap_sol: f64,
    pub runner_drop_pct: f64,
    pub volume_sol: f64,
    pub first_ms: i64,
    pub last_ms: i64,
    /// "x" when the theme comes from a shared X post, community or account, else "words".
    pub source: String,
}

// ------------------------------------------------------------------ words

/// Lowercase, letters and digits only, a trailing plural s dropped from longer words.
fn norm_word(w: &str) -> String {
    let w: String = w.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
    if w.len() > 4 && w.ends_with('s') && !w.ends_with("ss") { w[..w.len() - 1].to_string() } else { w }
}

pub fn words(s: &str, min_len: usize) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for raw in s.split(|c: char| !c.is_alphanumeric()) {
        let w = norm_word(raw);
        if w.len() >= min_len && !STOP.contains(&w.as_str()) && !w.chars().all(|c| c.is_ascii_digit()) && !out.contains(&w) {
            out.push(w);
        }
    }
    out
}

/// (strong terms from the name and ticker, weak terms from the description).
pub fn terms(e: &CoinEntry, min_len: usize) -> (Vec<String>, Vec<String>) {
    let mut strong = words(&e.name, min_len);
    for w in words(&e.symbol, min_len) {
        if !strong.contains(&w) {
            strong.push(w);
        }
    }
    // the whole ticker as one term ("CYBERSEC"), when it is long enough to name something
    let whole = norm_word(&e.symbol);
    if whole.len() >= min_len && !STOP.contains(&whole.as_str()) && !strong.contains(&whole) {
        strong.push(whole);
    }
    let weak: Vec<String> = words(&e.desc, min_len).into_iter().filter(|w| !strong.contains(w)).take(14).collect();
    (strong, weak)
}

/// How well a coin matches a theme term: ticker equal to it best, then name equal, then a word of the name, then the description.
/// A shared X cluster adds a point.
pub fn match_score(e: &CoinEntry, term: &str, x_theme: Option<&str>) -> f64 {
    let sym = norm_word(&e.symbol);
    let name_whole = norm_word(&e.name);
    let (strong, weak) = terms(e, 2);
    let mut s = 0.0;
    if sym == term {
        s += 3.0;
    } else if sym.contains(term) {
        s += 1.5;
    }
    if name_whole == term {
        s += 2.5;
    } else if strong.iter().any(|w| w == term) {
        s += 1.0;
    }
    if weak.iter().any(|w| w == term) {
        s += 0.3;
    }
    if let (Some(x), Some(k)) = (x_theme, e.x_key.as_deref()) {
        if x == k {
            s += 1.0;
        }
    }
    s
}

fn gaining(e: &CoinEntry) -> bool {
    e.buys_recent >= e.buys_before && e.buys_recent > 0 && (e.price_2m_ago <= 0.0 || e.price_now >= e.price_2m_ago)
}

// ------------------------------------------------------------------ clustering

#[derive(Debug, Clone, Default)]
pub struct Detected {
    pub metas: Vec<MetaView>,
    pub ctx: HashMap<String, MetaCtx>,
}

/// Cluster the coins and find the metas. `entries` holds only coins launched inside the window.
pub fn detect(cfg: &MetaCfg, entries: &[CoinEntry], now_ms: i64, x_labels: &HashMap<String, String>) -> Detected {
    let min_len = cfg.min_theme_len as usize;
    let mut out = Detected::default();
    if !cfg.enabled || entries.is_empty() {
        return out;
    }
    // theme -> member entry indexes (strong = term in the name or ticker, weak = description only)
    let mut strong: HashMap<String, Vec<usize>> = HashMap::new();
    let mut weak: HashMap<String, Vec<usize>> = HashMap::new();
    let mut xs: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, e) in entries.iter().enumerate() {
        let (s, w) = terms(e, min_len);
        for t in s {
            strong.entry(t).or_default().push(i);
        }
        for t in w {
            weak.entry(t).or_default().push(i);
        }
        if let Some(k) = &e.x_key {
            xs.entry(k.clone()).or_default().push(i);
        }
    }
    // candidate themes: (key, label, source, members)
    let mut cands: Vec<(String, String, &'static str, Vec<usize>, Option<String>)> = vec![];
    for (k, m) in &xs {
        if m.len() >= cfg.min_coins as usize {
            cands.push((format!("x:{k}"), x_labels.get(k).cloned().unwrap_or_else(|| k.clone()), "x", m.clone(), Some(k.clone())));
        }
    }
    for (t, m) in &strong {
        let mut all = m.clone();
        if let Some(w) = weak.get(t) {
            all.extend(w.iter().copied().filter(|i| !m.contains(i)));
        }
        if m.len() >= 2 && all.len() >= cfg.min_coins as usize {
            cands.push((t.clone(), t.clone(), "words", all, None));
        }
    }
    // a coin belongs to its biggest theme (X themes first, then the most members, then the longer word); each coin is in one theme
    cands.sort_by(|a, b| (b.2 == "x").cmp(&(a.2 == "x")).then(b.3.len().cmp(&a.3.len())).then(b.0.len().cmp(&a.0.len())).then(a.0.cmp(&b.0)));
    let mut taken: HashSet<usize> = HashSet::new();
    let window = cfg.window_mins as i64 * 60_000;
    for (key, label, source, members, xkey) in cands {
        let mine: Vec<usize> = members.into_iter().filter(|i| !taken.contains(i) && now_ms - entries[*i].t0 <= window).collect();
        if mine.len() < cfg.min_coins as usize {
            continue;
        }
        for i in &mine {
            taken.insert(*i);
        }
        let term = if source == "x" { String::new() } else { label.clone() };
        let x_theme = xkey.as_deref();
        let mut idx = mine.clone();
        idx.sort_by(|a, b| entries[*b].mcap_sol.partial_cmp(&entries[*a].mcap_sol).unwrap_or(std::cmp::Ordering::Equal));
        let runner = &entries[idx[0]];
        let volume: f64 = idx.iter().map(|i| entries[*i].volume_sol).sum();
        let active = volume >= cfg.min_volume_sol;
        let drop = if runner.peak_mcap_sol > 0.0 { ((1.0 - runner.mcap_sol / runner.peak_mcap_sol) * 100.0).max(0.0) } else { 0.0 };
        let scores: Vec<f64> = idx.iter().map(|i| if source == "x" { 1.0 + if entries[*i].x_key.as_deref() == x_theme { 1.0 } else { 0.0 } } else { match_score(&entries[*i], &term, None) }).collect();
        let first_ms = idx.iter().map(|i| entries[*i].t0).min().unwrap_or(now_ms);
        let mut coins: Vec<MetaCoinView> = vec![];
        for (n, i) in idx.iter().enumerate() {
            let e = &entries[*i];
            coins.push(MetaCoinView { mint: e.mint.clone(), symbol: e.symbol.clone(), mcap_sol: e.mcap_sol, runner_pct: if runner.mcap_sol > 0.0 { e.mcap_sol / runner.mcap_sol * 100.0 } else { 0.0 }, is_runner: n == 0, gaining: gaining(e) });
            // the vamp guard: a better-matching coin of the theme that is gaining
            let mut vamp_by = None;
            if cfg.vamp_guard {
                let me = scores[n];
                for (m, j) in idx.iter().enumerate() {
                    if m != n && scores[m] > me + 0.5 && gaining(&entries[*j]) {
                        vamp_by = Some(entries[*j].symbol.clone());
                        break;
                    }
                }
            }
            out.ctx.insert(e.mint.clone(), MetaCtx { theme: key.clone(), label: label.clone(), active, coins: idx.len() as u32, is_runner: n == 0, runner_mint: runner.mint.clone(), runner_symbol: runner.symbol.clone(), runner_mcap_sol: runner.mcap_sol, runner_peak_mcap_sol: runner.peak_mcap_sol, runner_drop_pct: drop, coin_mcap_sol: e.mcap_sol, vamp_by });
        }
        out.metas.push(MetaView { theme: key, label, active, coins, runner_mint: runner.mint.clone(), runner_symbol: runner.symbol.clone(), runner_mcap_sol: runner.mcap_sol, runner_drop_pct: drop, volume_sol: volume, first_ms, last_ms: now_ms, source: source.into() });
    }
    out.metas.sort_by(|a, b| b.active.cmp(&a.active).then(b.volume_sol.partial_cmp(&a.volume_sol).unwrap_or(std::cmp::Ordering::Equal)));
    out
}

// ------------------------------------------------------------------ the book

#[derive(Debug, Clone, Default)]
struct Reg {
    symbol: String,
    name: String,
    desc: String,
    t0: i64,
}

#[derive(Default)]
struct Inner {
    coins: HashMap<String, Reg>,
    found: Detected,
    updated_ms: i64,
}

/// The registry of live coins and the last clustering result. Shared by the engine (writes) and the trader (reads the runner).
#[derive(Default)]
pub struct MetaBook {
    inner: Mutex<Inner>,
}

impl MetaBook {
    pub fn register(&self, mint: &str, symbol: &str, name: &str, t0: i64) {
        let mut g = self.inner.lock().unwrap();
        g.coins.entry(mint.to_string()).or_insert_with(|| Reg { symbol: symbol.into(), name: name.into(), desc: String::new(), t0 });
    }
    pub fn set_description(&self, mint: &str, desc: &str) {
        if let Some(r) = self.inner.lock().unwrap().coins.get_mut(mint) {
            r.desc = desc.chars().take(300).collect();
        }
    }
    pub fn registered(&self) -> Vec<(String, String, String, String, i64)> {
        self.inner.lock().unwrap().coins.iter().map(|(m, r)| (m.clone(), r.symbol.clone(), r.name.clone(), r.desc.clone(), r.t0)).collect()
    }
    /// Drop coins older than `older_than_ms`.
    pub fn prune(&self, before_ms: i64) {
        self.inner.lock().unwrap().coins.retain(|_, r| r.t0 >= before_ms);
    }
    pub fn store(&self, d: Detected, now_ms: i64) {
        let mut g = self.inner.lock().unwrap();
        g.found = d;
        g.updated_ms = now_ms;
    }
    pub fn ctx_for(&self, mint: &str) -> Option<MetaCtx> {
        self.inner.lock().unwrap().found.ctx.get(mint).cloned()
    }
    pub fn views(&self) -> Vec<MetaView> {
        self.inner.lock().unwrap().found.metas.clone()
    }
    pub fn updated_ms(&self) -> i64 {
        self.inner.lock().unwrap().updated_ms
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: i64 = 1_800_000_000_000;
    static NOX: std::sync::LazyLock<HashMap<String, String>> = std::sync::LazyLock::new(HashMap::new);

    fn coin(mint: &str, symbol: &str, name: &str, desc: &str, mcap: f64, age_min: i64, vol: f64) -> CoinEntry {
        CoinEntry { mint: mint.into(), symbol: symbol.into(), name: name.into(), desc: desc.into(), x_key: None, t0: T0 - age_min * 60_000, mcap_sol: mcap, peak_mcap_sol: mcap, volume_sol: vol, buys_recent: 5, buys_before: 3, price_now: 1.0, price_2m_ago: 0.9 }
    }

    fn cfg() -> MetaCfg {
        MetaCfg::default()
    }

    #[test]
    fn words_are_normalised_and_generic_words_name_nothing() {
        let e = coin("m", "$CYBERS", "Cyber Security Coin", "the best cyber token on solana", 50.0, 5, 3.0);
        let (strong, weak) = terms(&e, 3);
        assert!(strong.contains(&"cyber".to_string()) && strong.contains(&"security".to_string()), "{strong:?}");
        assert!(!strong.contains(&"coin".to_string()) && !weak.contains(&"solana".to_string()), "{strong:?} {weak:?}");
    }

    #[test]
    fn three_coins_on_one_theme_with_enough_volume_are_a_meta_and_the_biggest_is_the_runner() {
        let es = vec![
            coin("a", "CYBER", "Cyber Security", "", 120.0, 30, 20.0),
            coin("b", "CYBERDOG", "Cyber Dog", "", 10.0, 20, 6.0),
            coin("c", "CYBRCAT", "Cyber Cat", "", 6.0, 10, 5.0),
            coin("d", "PEPE", "Frog", "", 30.0, 10, 5.0),
        ];
        let d = detect(&cfg(), &es, T0, &NOX);
        assert_eq!(d.metas.len(), 1, "{:?}", d.metas);
        let m = &d.metas[0];
        assert_eq!((m.label.as_str(), m.active, m.runner_symbol.as_str()), ("cyber", true, "CYBER"));
        assert_eq!(m.coins.len(), 3);
        assert!(d.ctx.get("d").is_none());
        let beta = d.ctx.get("b").unwrap();
        assert!(!beta.is_runner && beta.runner_mint == "a");
        assert!((beta.coin_mcap_sol / beta.runner_mcap_sol - 10.0 / 120.0).abs() < 1e-9);
    }

    #[test]
    fn fewer_than_three_coins_old_coins_or_thin_volume_are_not_an_active_meta() {
        let two = vec![coin("a", "CYBER", "Cyber Security", "", 100.0, 5, 50.0), coin("b", "CYBERDOG", "Cyber Dog", "", 10.0, 5, 50.0)];
        assert!(detect(&cfg(), &two, T0, &NOX).metas.is_empty());
        let old = vec![coin("a", "CYBER", "Cyber A", "", 100.0, 90, 50.0), coin("b", "CYBERDOG", "Cyber Dog", "", 10.0, 80, 50.0), coin("c", "CYBRCAT", "Cyber Cat", "", 8.0, 70, 50.0)];
        assert!(detect(&cfg(), &old, T0, &NOX).metas.is_empty(), "coins outside the 60 minute window do not count");
        let thin = vec![coin("a", "CYBER", "Cyber A", "", 100.0, 5, 1.0), coin("b", "CYBERDOG", "Cyber Dog", "", 10.0, 5, 1.0), coin("c", "CYBRCAT", "Cyber Cat", "", 8.0, 5, 1.0)];
        let d = detect(&cfg(), &thin, T0, &NOX);
        assert_eq!(d.metas.len(), 1);
        assert!(!d.metas[0].active, "found but not active: the volume is under the line");
    }

    #[test]
    fn a_shared_x_post_makes_a_theme_even_when_the_names_differ() {
        let mut es = vec![coin("a", "AAA", "Alpha", "", 40.0, 5, 20.0), coin("b", "BBB", "Bravo", "", 20.0, 5, 20.0), coin("c", "CCC", "Charlie", "", 10.0, 5, 20.0)];
        for e in es.iter_mut() {
            e.x_key = Some("post:42".into());
        }
        let d = detect(&cfg(), &es, T0, &NOX);
        assert_eq!(d.metas.len(), 1);
        assert_eq!(d.metas[0].source, "x");
        assert_eq!(d.metas[0].runner_symbol, "AAA");
    }

    #[test]
    fn the_runner_falling_from_its_peak_is_reported() {
        let mut es = vec![coin("a", "CYBER", "Cyber Security", "", 60.0, 30, 20.0), coin("b", "CYBERDOG", "Cyber Dog", "", 6.0, 20, 6.0), coin("c", "CYBRCAT", "Cyber Cat", "", 5.0, 10, 5.0)];
        es[0].peak_mcap_sol = 100.0;
        let d = detect(&cfg(), &es, T0, &NOX);
        assert!((d.ctx["b"].runner_drop_pct - 40.0).abs() < 1e-9);
    }

    #[test]
    fn the_vamp_guard_flags_a_coin_when_a_better_named_coin_of_the_theme_is_gaining() {
        let mut es = vec![coin("a", "CYBER", "Cyber", "", 100.0, 30, 20.0), coin("b", "CYBRSEC", "Cyber Sec", "", 10.0, 20, 6.0), coin("c", "CYBRCAT", "Cyber Cat", "", 8.0, 10, 5.0)];
        // "CYBER" is the exact ticker and name; the others only contain the word
        let d = detect(&cfg(), &es, T0, &NOX);
        assert_eq!(d.ctx["b"].vamp_by.as_deref(), Some("CYBER"), "{:?}", d.ctx["b"]);
        assert_eq!(d.ctx["c"].vamp_by.as_deref(), Some("CYBER"));
        assert_eq!(d.ctx["a"].vamp_by, None);
        // the better coin is dying (no buys, price falling): it is not "gaining", so no vamp
        es[0].buys_recent = 0;
        es[0].price_now = 0.5;
        let d = detect(&cfg(), &es, T0, &NOX);
        assert_eq!(d.ctx["b"].vamp_by, None);
        // the guard can be turned off
        es[0].buys_recent = 9;
        es[0].price_now = 1.0;
        let off = MetaCfg { vamp_guard: false, ..cfg() };
        assert_eq!(detect(&off, &es, T0, &NOX).ctx["b"].vamp_by, None);
    }

    #[test]
    fn the_book_keeps_the_registry_and_the_last_result_and_prunes_old_coins() {
        let b = MetaBook::default();
        b.register("a", "CYBER", "Cyber Security", T0 - 10_000);
        b.register("old", "OLD", "Old", T0 - 10_000_000);
        b.set_description("a", "a cyber security meta");
        b.prune(T0 - 3_600_000);
        let r = b.registered();
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].3, "a cyber security meta");
        assert!(b.ctx_for("a").is_none());
        let mut d = Detected::default();
        d.ctx.insert("a".into(), MetaCtx { theme: "cyber".into(), ..Default::default() });
        b.store(d, T0);
        assert_eq!(b.ctx_for("a").unwrap().theme, "cyber");
        assert_eq!(b.updated_ms(), T0);
    }
}
