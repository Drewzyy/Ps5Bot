//! "Scam checks report card": for each graded signal (SPEC 7d, `signals.rs`), how many coins it flagged or blocked, and how those coins
//! did over the next 15 minutes, as missed winners (a buy at the decision price would have made money after costs) and dodged losers.
//! Built from the logged `signals` decisions (every coin that reached the end of the watch, plus the coins that reached a lane
//! decision with the holder checks) and the recorded trades of each coin. A coin with no recorded trade after the decision is
//! "unknown". It is an observation: nothing here changes a setting by itself.

use crate::db::Db;
use crate::learning::{NEAR_WINDOW_MS, SIM_COST_PCT};
use crate::pump::Trade;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Followed coins a signal needs before the card says anything about it.
pub const MIN_JUDGED: u32 = 20;

/// (stored name, plain name), in the order of `signals::evaluate`.
pub const SIGNALS: [(&str, &str); 7] = [
    ("volume_vs_mcap", "Volume against market cap"),
    ("holder_similarity", "Holder balance similarity"),
    ("funding_cluster", "Funding time cluster"),
    ("one_way_launch", "One-way launch candle"),
    ("botted_chart", "Botted chart"),
    ("concentration", "Holder concentration"),
    ("fees_paid", "Fees paid"),
];

/// Coins in one group and how they did.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Tally {
    pub n: u32,
    /// Would have made money after costs over the next 15 minutes.
    pub missed_winners: u32,
    /// Would have lost.
    pub dodged_losers: u32,
    /// No price data after the decision.
    pub unknown: u32,
    /// Average simulated result in percent over the winners and losers (0 when none).
    pub mean_pct: f64,
}

impl Tally {
    pub fn judged(&self) -> u32 {
        self.missed_winners + self.dodged_losers
    }
}

#[derive(Debug, Clone, Default)]
struct Acc {
    t: Tally,
    sum: f64,
}

impl Acc {
    fn add(&mut self, result: Option<f64>) {
        self.t.n += 1;
        match result {
            None => self.t.unknown += 1,
            Some(r) => {
                self.sum += r;
                if r > 0.0 {
                    self.t.missed_winners += 1;
                } else {
                    self.t.dodged_losers += 1;
                }
            }
        }
    }
    fn done(mut self) -> Tally {
        let j = self.t.judged();
        self.t.mean_pct = if j > 0 { self.sum / j as f64 } else { 0.0 };
        self.t
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SignalStat {
    pub signal: String,
    pub name: String,
    /// Coins on which the signal could be measured.
    pub measured: u32,
    pub flagged: Tally,
    pub blocked: Tally,
    /// Plain verdict from the numbers above.
    pub verdict: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SignalCard {
    pub built_ms: i64,
    pub window_mins: u32,
    pub min_judged: u32,
    /// Coins with a logged signal row.
    pub coins: u32,
    pub rows: Vec<SignalStat>,
    /// Every coin with a logged signal row, for comparison.
    pub all: Tally,
    pub note: String,
}

#[derive(Deserialize)]
struct Rec {
    name: String,
    #[serde(default)]
    measured: bool,
    #[serde(default)]
    flag: bool,
    #[serde(default)]
    block: bool,
}

/// What a buy at `ts` would have made by the end of the next 15 minutes, in percent after costs. None = no price before or after.
pub fn result_after(trades: &[Trade], ts: i64) -> Option<f64> {
    let base = trades.iter().filter(|t| t.recv_ms <= ts && t.price() > 0.0).max_by_key(|t| (t.slot, t.recv_ms))?.price();
    let end = trades.iter().filter(|t| t.recv_ms > ts && t.recv_ms <= ts + NEAR_WINDOW_MS && t.price() > 0.0).max_by_key(|t| (t.slot, t.recv_ms))?.price();
    Some((end / base - 1.0) * 100.0 - SIM_COST_PCT)
}

/// `rows`: (ts, mint, detail JSON of the signals), any order. `trades`: recorded trades per coin.
pub fn build(rows: &[(i64, String, String)], trades: &HashMap<String, Vec<Trade>>, now_ms: i64) -> SignalCard {
    // per coin and signal: the newest row in which the signal was measured, else the newest row
    let mut per: HashMap<&str, HashMap<String, (i64, bool, bool, bool)>> = HashMap::new();
    let mut all_rows: HashMap<&str, i64> = HashMap::new();
    let mut parsed: Vec<(i64, &str, Vec<Rec>)> = rows.iter().filter_map(|(ts, m, d)| serde_json::from_str::<Vec<Rec>>(d).ok().map(|v| (*ts, m.as_str(), v))).collect();
    parsed.sort_by_key(|p| p.0);
    for (ts, mint, recs) in parsed {
        let e = all_rows.entry(mint).or_insert(ts);
        *e = (*e).min(ts);
        let coin = per.entry(mint).or_default();
        for r in recs {
            let cur = coin.get(&r.name).copied();
            if r.measured || cur.map(|c| !c.1).unwrap_or(true) {
                coin.insert(r.name, (ts, r.measured, r.flag, r.block));
            }
        }
    }
    let mut cache: HashMap<(String, i64), Option<f64>> = HashMap::new();
    let mut result_for = |mint: &str, ts: i64| -> Option<f64> { *cache.entry((mint.to_string(), ts)).or_insert_with(|| trades.get(mint).and_then(|t| result_after(t, ts))) };
    let mut all = Acc::default();
    for (mint, ts) in &all_rows {
        all.add(result_for(mint, *ts));
    }
    let mut rows_out = vec![];
    for (sig, name) in SIGNALS {
        let (mut measured, mut f, mut b) = (0u32, Acc::default(), Acc::default());
        for (mint, coin) in &per {
            let Some((ts, m, flag, block)) = coin.get(sig).copied() else { continue };
            if !m {
                continue;
            }
            measured += 1;
            if flag || block {
                f.add(result_for(mint, ts));
            }
            if block {
                b.add(result_for(mint, ts));
            }
        }
        let (flagged, blocked) = (f.done(), b.done());
        rows_out.push(SignalStat { signal: sig.into(), name: name.into(), measured, verdict: String::new(), flagged, blocked });
    }
    let all = all.done();
    for r in &mut rows_out {
        r.verdict = verdict(r, &all);
    }
    let note = format!("Each coin is followed for {} minutes after the signal was logged, as if bought at that price and sold at the end, minus {SIM_COST_PCT}% costs. Coins without recorded trades afterwards are counted as unknown. Observations only: nothing is changed by this table.", NEAR_WINDOW_MS / 60_000);
    SignalCard { built_ms: now_ms, window_mins: (NEAR_WINDOW_MS / 60_000) as u32, min_judged: MIN_JUDGED, coins: all_rows.len() as u32, rows: rows_out, all, note }
}

fn verdict(r: &SignalStat, all: &Tally) -> String {
    if r.measured == 0 {
        return "Never measured yet".into();
    }
    let (set, what) = if r.blocked.n > 0 { (&r.blocked, "blocked") } else { (&r.flagged, "flagged") };
    if set.n == 0 {
        return "Never fired".into();
    }
    if set.judged() < MIN_JUDGED {
        return format!("Not enough followed coins yet ({} of {MIN_JUDGED})", set.judged());
    }
    let m = set.mean_pct;
    if m > 0.0 && m > all.mean_pct {
        format!("May cost money: the {what} coins did better than average ({m:+.1}% against {:+.1}%)", all.mean_pct)
    } else if m < all.mean_pct - 2.0 {
        format!("Looks useful: the {what} coins did worse than average ({m:+.1}% against {:+.1}%)", all.mean_pct)
    } else {
        format!("No clear effect ({m:+.1}% against {:+.1}% for all coins)", all.mean_pct)
    }
}

fn tally_text(t: &Tally) -> String {
    format!("{} / {} / {}", t.missed_winners, t.dodged_losers, t.unknown)
}

/// The table for the Obsidian Lessons note.
pub fn card_text(c: &SignalCard) -> String {
    let mut s = format!("## Scam checks report card\n\n{} coins had their signals logged. Cells show missed winners / dodged losers / unknown over the next {} minutes.\n\n", c.coins, c.window_mins);
    s.push_str("| Signal | Measured | Flagged | Flagged: winners / losers / unknown | Flagged avg result | Blocked | Blocked: winners / losers / unknown | Verdict |\n|---|---|---|---|---|---|---|---|\n");
    for r in &c.rows {
        s.push_str(&format!("| {} | {} | {} | {} | {:+.1}% | {} | {} | {} |\n", r.name, r.measured, r.flagged.n, tally_text(&r.flagged), r.flagged.mean_pct, r.blocked.n, tally_text(&r.blocked), r.verdict));
    }
    s.push_str(&format!("\nAll coins with logged signals: {} ({}), average {:+.1}%.\n\n{}\n", c.all.n, tally_text(&c.all), c.all.mean_pct, c.note));
    s
}

/// One plain sentence per signal for the learning journal.
pub fn observations(c: &SignalCard) -> Vec<(String, String)> {
    c.rows
        .iter()
        .map(|r| {
            let text = if r.measured == 0 {
                format!("Signal {}: not measured on any coin yet, so nothing can be said about it.", r.name)
            } else {
                format!(
                    "Signal {}: measured on {} coins, flagged {}, blocked {}. Of the {} blocked coins, {} would have made money after costs over the next {} minutes (missed winners), {} would have lost (dodged losers), {} are unknown. The flagged coins averaged {:+.1}% against {:+.1}% for all coins. {}. An observation only, nothing was changed.",
                    r.name, r.measured, r.flagged.n, r.blocked.n, r.blocked.n, r.blocked.missed_winners, c.window_mins, r.blocked.dodged_losers, r.blocked.unknown, r.flagged.mean_pct, c.all.mean_pct, r.verdict
                )
            };
            (r.signal.clone(), text)
        })
        .collect()
}

/// Logged `signals` rows since `since_ms`: (ts, mint, detail).
pub fn rows_since(db: &Db, since_ms: i64) -> Vec<(i64, String, String)> {
    db.with_conn(|c| {
        let Ok(mut st) = c.prepare("SELECT ts, mint, COALESCE(detail,'') FROM decisions WHERE stage='signals' AND ts>=? ORDER BY ts") else { return vec![] };
        st.query_map(params![since_ms], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map(|it| it.flatten().collect()).unwrap_or_default()
    })
}

/// Write the per-signal sentences to the learning journal (kind `signal`), replacing the ones of the earlier run.
pub fn write_observations(db: &Db, c: &SignalCard, ts: i64) {
    db.with_conn(|conn| {
        let _ = conn.execute("CREATE TABLE IF NOT EXISTS learning_notes(id INTEGER PRIMARY KEY AUTOINCREMENT, ts INTEGER, kind TEXT, text TEXT, source_url TEXT, mint TEXT)", []);
        let _ = conn.execute("DELETE FROM learning_notes WHERE kind='signal'", []);
        for (sig, text) in observations(c) {
            let _ = conn.execute("INSERT INTO learning_notes(ts,kind,text,source_url,mint) VALUES(?,?,?,?,?)", params![ts, "signal", text, "", sig]);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: i64 = 1_800_000_000_000;

    fn tr(sec: i64, price: f64) -> Trade {
        Trade { is_buy: true, sol: 1.0, tokens: 1.0 / price, slot: 1000 + sec as u64, recv_ms: T0 + sec * 1000, v_sol: price * 1e9, v_tokens: 1e9, ..Default::default() }
    }

    fn detail(flag: &[&str], block: &[&str], measured: &[&str]) -> String {
        let v: Vec<serde_json::Value> = SIGNALS
            .iter()
            .map(|(n, _)| serde_json::json!({"name": n, "value": 0.0, "measured": measured.contains(n) || flag.contains(n) || block.contains(n), "flag": flag.contains(n) || block.contains(n), "block": block.contains(n), "text": "x"}))
            .collect();
        serde_json::to_string(&v).unwrap()
    }

    /// `up` coins double in the next 15 minutes, `down` coins halve, `none` coins have no later trade.
    fn market(up: usize, down: usize, none: usize) -> (Vec<(i64, String, String)>, HashMap<String, Vec<Trade>>, usize) {
        let mut rows = vec![];
        let mut trades = HashMap::new();
        for (i, kind) in std::iter::repeat("u").take(up).chain(std::iter::repeat("d").take(down)).chain(std::iter::repeat("n").take(none)).enumerate() {
            let mint = format!("{kind}{i}");
            let end = match kind {
                "u" => 2.0e-8,
                "d" => 0.5e-8,
                _ => 0.0,
            };
            let mut v = vec![tr(0, 1.0e-8), tr(5, 1.0e-8)];
            if end > 0.0 {
                v.push(tr(300, end));
            }
            trades.insert(mint.clone(), v);
            // every coin is blocked by the botted chart and flagged by concentration
            rows.push((T0 + 10_000, mint, detail(&["concentration"], &["botted_chart"], &["volume_vs_mcap", "fees_paid"])));
        }
        (rows, trades, up + down + none)
    }

    #[test]
    fn a_blocked_coin_is_a_missed_winner_when_it_would_have_made_money_after_costs() {
        let t = vec![tr(0, 1.0e-8), tr(5, 1.0e-8), tr(300, 1.02e-8)];
        let r = result_after(&t, T0 + 10_000).unwrap();
        assert!((r - (2.0 - SIM_COST_PCT)).abs() < 1e-6, "+2% is under the cost: {r}");
        assert!(result_after(&[tr(0, 1.0e-8)], T0 + 10_000).is_none(), "no trade afterwards");
        let late = vec![tr(0, 1.0e-8), tr(1200, 3.0e-8)];
        assert!(result_after(&late, T0 + 10_000).is_none(), "a trade after the 15 minute window does not count");
        assert!(result_after(&[tr(300, 1.0e-8)], T0 + 10_000).is_none(), "no price at the decision");
    }

    #[test]
    fn the_card_counts_flagged_and_blocked_coins_and_splits_them_into_winners_losers_and_unknown() {
        let (rows, trades, n) = market(6, 20, 3);
        let c = build(&rows, &trades, T0);
        assert_eq!(c.coins as usize, n);
        let botted = c.rows.iter().find(|r| r.signal == "botted_chart").unwrap();
        assert_eq!((botted.measured, botted.flagged.n, botted.blocked.n), (29, 29, 29));
        assert_eq!((botted.blocked.missed_winners, botted.blocked.dodged_losers, botted.blocked.unknown), (6, 20, 3));
        assert!(botted.blocked.mean_pct < 0.0 && botted.verdict.starts_with("No clear effect"), "same as all coins: {botted:?}");
        let conc = c.rows.iter().find(|r| r.signal == "concentration").unwrap();
        assert_eq!((conc.flagged.n, conc.blocked.n), (29, 0), "flagged only");
        let vol = c.rows.iter().find(|r| r.signal == "volume_vs_mcap").unwrap();
        assert_eq!((vol.measured, vol.flagged.n), (29, 0));
        assert_eq!(vol.verdict, "Never fired");
        let one = c.rows.iter().find(|r| r.signal == "one_way_launch").unwrap();
        assert_eq!(one.verdict, "Never measured yet");
        assert_eq!((c.all.missed_winners, c.all.dodged_losers, c.all.unknown), (6, 20, 3));
    }

    #[test]
    fn a_signal_that_blocks_winners_is_called_out_and_one_that_blocks_losers_is_called_useful() {
        // rows: every coin measured by botted_chart; only the doubling coins are blocked by it, only the halving ones by fees_paid
        let (mut rows, trades, _) = market(25, 25, 0);
        for r in rows.iter_mut() {
            r.2 = if r.1.starts_with('u') { detail(&[], &["botted_chart"], &["fees_paid"]) } else { detail(&[], &["fees_paid"], &["botted_chart"]) };
        }
        let c = build(&rows, &trades, T0);
        let botted = c.rows.iter().find(|r| r.signal == "botted_chart").unwrap();
        assert!(botted.verdict.starts_with("May cost money"), "{}", botted.verdict);
        let fees = c.rows.iter().find(|r| r.signal == "fees_paid").unwrap();
        assert!(fees.verdict.starts_with("Looks useful"), "{}", fees.verdict);
        let few = build(&rows[..3], &trades, T0);
        assert!(few.rows.iter().find(|r| r.signal == "botted_chart").unwrap().verdict.starts_with("Not enough followed coins"));
    }

    #[test]
    fn a_later_measured_row_replaces_an_unmeasured_one_and_an_unmeasured_row_never_replaces_a_measured_one() {
        let (_, trades, _) = market(1, 0, 0);
        let mint = trades.keys().next().unwrap().clone();
        let first = (T0 + 10_000, mint.clone(), detail(&[], &[], &["fees_paid"]));
        let second = (T0 + 20_000, mint.clone(), detail(&["holder_similarity"], &["holder_similarity"], &[]));
        let third = (T0 + 30_000, mint.clone(), detail(&[], &[], &[]));
        let c = build(&[first, second, third], &trades, T0);
        let h = c.rows.iter().find(|r| r.signal == "holder_similarity").unwrap();
        assert_eq!((h.measured, h.blocked.n), (1, 1), "measured at the decision point");
        assert_eq!(c.rows.iter().find(|r| r.signal == "fees_paid").unwrap().measured, 1, "an unmeasured later row does not erase it");
        assert_eq!(c.coins, 1);
    }

    #[test]
    fn the_table_and_the_journal_sentences_are_plain_and_cover_every_signal() {
        let (rows, trades, _) = market(6, 20, 3);
        let c = build(&rows, &trades, T0);
        let text = card_text(&c);
        assert!(text.contains("## Scam checks report card") && text.contains("| Botted chart | 29 | 29 | 6 / 20 / 3 |"), "{text}");
        assert!(!text.contains('\u{2014}'));
        let obs = observations(&c);
        assert_eq!(obs.len(), 7);
        assert!(obs.iter().all(|(_, t)| !t.contains('\u{2014}') && !t.is_empty()));
        assert!(obs.iter().find(|(s, _)| s == "one_way_launch").unwrap().1.contains("not measured on any coin"));
        let b = &obs.iter().find(|(s, _)| s == "botted_chart").unwrap().1;
        assert!(b.contains("6 would have made money") && b.contains("20 would have lost"), "{b}");
    }

    #[test]
    fn rows_come_from_the_decision_log_and_the_journal_keeps_one_note_per_signal() {
        let db = Db::open(":memory:").unwrap();
        let (rows, trades, _) = market(2, 2, 0);
        for (ts, mint, d) in &rows {
            db.insert_decision(&crate::db::DecisionRow { ts: *ts, mint: mint.clone(), symbol: "S".into(), stage: "signals".into(), outcome: "block".into(), reason: String::new(), detail: d.clone(), verdict: String::new() });
        }
        db.insert_decision(&crate::db::DecisionRow { ts: T0, mint: "x".into(), symbol: "S".into(), stage: "chain".into(), outcome: "pass".into(), reason: String::new(), detail: "{}".into(), verdict: String::new() });
        let got = rows_since(&db, T0);
        assert_eq!(got.len(), 4);
        assert!(rows_since(&db, T0 + 1_000_000).is_empty());
        let c = build(&got, &trades, T0);
        write_observations(&db, &c, T0);
        write_observations(&db, &c, T0 + 1);
        let notes = crate::learning::notes_all(&db);
        let sig: Vec<_> = notes.iter().filter(|n| n.1 == "signal").collect();
        assert_eq!(sig.len(), 7, "the earlier run's notes were replaced");
        assert_eq!(sig[0].0, T0 + 1);
    }
}
