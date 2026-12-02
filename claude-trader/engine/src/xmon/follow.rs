//! Followed X accounts (SPEC 4e-2): the list, their posts, the signals those posts made, each account's record and the
//! Auto-discover suggestions. SQLite only. No network, no trades.
//!
//! This is NOT copy trading. A followed account is a narrative source: what it names is checked like any other coin, and the account is
//! judged on its own record (did the coin go up 50% or down 50% in the next 30 minutes).

use super::model::{valid_handle, XTweet};
use crate::config::XFollow as Cfg;
use crate::db::Db;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};

const SUGGEST_REFRESH_MS: i64 = 60_000;
const TEXT_MAX: usize = 600;

/// Make a handle from what the user typed: "@Name", "name", or a link to the profile.
pub fn normalize_handle(input: &str) -> Result<String, String> {
    let mut s = input.trim();
    for p in ["https://", "http://"] {
        s = s.strip_prefix(p).unwrap_or(s);
    }
    for p in ["www.", "mobile."] {
        s = s.strip_prefix(p).unwrap_or(s);
    }
    for p in ["x.com/", "twitter.com/"] {
        s = s.strip_prefix(p).unwrap_or(s);
    }
    let s = s.trim_start_matches('@');
    let s = s.split(['/', '?', '#']).next().unwrap_or("");
    if valid_handle(s) {
        Ok(s.to_ascii_lowercase())
    } else {
        Err("That is not an X handle. Type it like @name (letters, digits and underscores, up to 15).".into())
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Account {
    pub handle: String,
    pub added_ms: i64,
    /// user | auto (accepted from Auto-discover)
    pub source: String,
    pub muted: bool,
    /// Muted by the app after a poor record (the user can undo it).
    pub muted_auto: bool,
    pub muted_ms: i64,
    pub mute_note: String,
    pub last_poll_ms: i64,
    pub last_ok_ms: i64,
    pub last_error: String,
    pub posts_seen: u32,
}

/// An account's record: judged signals only count when the coin traded in the 30 minutes after.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Stats {
    pub signals: u32,
    pub skipped: u32,
    pub untracked: u32,
    pub judged: u32,
    pub hits: u32,
    pub misses: u32,
    pub flats: u32,
    pub hit_rate_pct: f64,
    /// Average change at the end of the window over judged signals (percent).
    pub avg_end_pct: f64,
    pub last_signal_ms: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct AccountView {
    #[serde(flatten)]
    pub account: Account,
    #[serde(flatten)]
    pub stats: Stats,
    /// Points a new signal from this account adds now (0 when muted).
    pub points: f64,
    /// One plain sentence about its record.
    pub verdict: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Signal {
    pub id: i64,
    pub ts: i64,
    pub handle: String,
    pub post_id: String,
    pub post_url: String,
    pub post_text: String,
    pub post_ms: i64,
    /// ca | ticker | theme
    pub kind: String,
    pub mint: String,
    pub symbol: String,
    pub theme: String,
    /// open (followed for the outcome window) | judged | unknown (no trade in the window) | untracked (no price history to judge it by)
    pub state: String,
    pub skip_reason: String,
    pub price0: f64,
    pub mcap0: f64,
    pub pre_rise_pct: Option<f64>,
    pub points: f64,
    /// hit | miss | flat | "" (not judged)
    pub outcome: String,
    pub peak_pct: f64,
    pub low_pct: f64,
    pub end_pct: f64,
    pub resolved_ms: i64,
    /// Which paper trade the x-thesis lane made from it, if any (the position id).
    pub trade_id: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct SuggestPost {
    pub url: String,
    pub symbol: String,
    pub peak_sol: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Suggestion {
    pub handle: String,
    pub coins: u32,
    pub winners: u32,
    pub posts: Vec<SuggestPost>,
    pub reason: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct FollowView {
    pub enabled: bool,
    pub accounts: Vec<AccountView>,
    pub signals: Vec<Signal>,
    pub suggestions: Vec<Suggestion>,
    /// Auto-discover is on (it only suggests, it never adds).
    pub discover: bool,
    pub share_pct: u32,
    pub min_poll_mins: u32,
    pub max_accounts: u32,
    /// Pages the followed accounts used in the last hour, and the most they may use.
    pub pages_hour: u32,
    pub pages_budget: u32,
    /// Accounts muted and signals seen, in total.
    pub muted: u32,
    pub demo: bool,
}

/// A post the app has not turned into signals yet.
#[derive(Debug, Clone, PartialEq)]
pub struct PostRow {
    pub post_id: String,
    pub handle: String,
    pub post_ms: i64,
    pub text: String,
}

impl PostRow {
    pub fn url(&self) -> String {
        format!("https://x.com/{}/status/{}", self.handle, self.post_id)
    }
}

pub struct Follow {
    db: Arc<Db>,
    pub cfg: Cfg,
    sugg: Mutex<(i64, Vec<Suggestion>)>,
}

fn clip(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

impl Follow {
    pub fn new(db: Arc<Db>, cfg: Cfg) -> Follow {
        db.with_conn(|c| {
            let _ = c.execute_batch(
                "CREATE TABLE IF NOT EXISTS xf_accounts(handle TEXT PRIMARY KEY, added_ms INTEGER NOT NULL, source TEXT, muted INTEGER NOT NULL DEFAULT 0, muted_auto INTEGER NOT NULL DEFAULT 0, muted_ms INTEGER DEFAULT 0, mute_note TEXT, last_poll_ms INTEGER DEFAULT 0, last_ok_ms INTEGER DEFAULT 0, last_error TEXT);
                 CREATE TABLE IF NOT EXISTS xf_posts(post_id TEXT PRIMARY KEY, handle TEXT NOT NULL, ts INTEGER NOT NULL, post_ms INTEGER NOT NULL, text TEXT, state TEXT NOT NULL);
                 CREATE INDEX IF NOT EXISTS xf_posts_handle ON xf_posts(handle, ts);
                 CREATE TABLE IF NOT EXISTS xf_signals(id INTEGER PRIMARY KEY AUTOINCREMENT, ts INTEGER NOT NULL, handle TEXT NOT NULL, post_id TEXT, post_url TEXT, post_text TEXT, post_ms INTEGER, kind TEXT, mint TEXT, symbol TEXT, theme TEXT, state TEXT NOT NULL, skip_reason TEXT, price0 REAL, mcap0 REAL, pre_rise_pct REAL, points REAL, outcome TEXT, peak_pct REAL, low_pct REAL, end_pct REAL, resolved_ms INTEGER DEFAULT 0, trade_id INTEGER DEFAULT 0);
                 CREATE INDEX IF NOT EXISTS xf_signals_handle ON xf_signals(handle, ts);
                 CREATE INDEX IF NOT EXISTS xf_signals_mint ON xf_signals(mint, ts);
                 CREATE TABLE IF NOT EXISTS xf_dismissed(handle TEXT PRIMARY KEY, ts INTEGER);
                 CREATE TABLE IF NOT EXISTS trench_coins(mint TEXT PRIMARY KEY, created_ms INTEGER NOT NULL, peak_real_sol REAL, peak_mcap_sol REAL);
                 CREATE TABLE IF NOT EXISTS xf_polls(ts INTEGER NOT NULL, handle TEXT NOT NULL);",
            );
        });
        Follow { db, cfg, sugg: Mutex::new((0, vec![])) }
    }

    // ------------------------------------------------------------------ the list

    fn account_from(r: &rusqlite::Row) -> rusqlite::Result<Account> {
        Ok(Account {
            handle: r.get(0)?,
            added_ms: r.get(1)?,
            source: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
            muted: r.get::<_, i64>(3)? != 0,
            muted_auto: r.get::<_, i64>(4)? != 0,
            muted_ms: r.get::<_, Option<i64>>(5)?.unwrap_or(0),
            mute_note: r.get::<_, Option<String>>(6)?.unwrap_or_default(),
            last_poll_ms: r.get::<_, Option<i64>>(7)?.unwrap_or(0),
            last_ok_ms: r.get::<_, Option<i64>>(8)?.unwrap_or(0),
            last_error: r.get::<_, Option<String>>(9)?.unwrap_or_default(),
            posts_seen: 0,
        })
    }

    pub fn accounts(&self) -> Vec<Account> {
        self.db.with_conn(|c| {
            let Ok(mut st) = c.prepare("SELECT handle, added_ms, source, muted, muted_auto, muted_ms, mute_note, last_poll_ms, last_ok_ms, last_error FROM xf_accounts ORDER BY added_ms, handle") else { return vec![] };
            let rows: Vec<Account> = st.query_map([], Self::account_from).map(|it| it.flatten().collect()).unwrap_or_default();
            rows.into_iter()
                .map(|mut a| {
                    a.posts_seen = c.query_row("SELECT COUNT(*) FROM xf_posts WHERE handle=?", params![a.handle], |r| r.get::<_, i64>(0)).unwrap_or(0) as u32;
                    a
                })
                .collect()
        })
    }

    pub fn account(&self, handle: &str) -> Option<Account> {
        self.accounts().into_iter().find(|a| a.handle == handle)
    }

    pub fn is_followed(&self, handle: &str) -> bool {
        let h = handle.to_ascii_lowercase();
        self.db.with_conn(|c| c.query_row("SELECT 1 FROM xf_accounts WHERE handle=?", params![h], |_| Ok(())).optional().ok().flatten().is_some())
    }

    /// Add an account (or bring a removed one back). `source` is "user" or "auto".
    pub fn add(&self, input: &str, source: &str, now: i64) -> Result<String, String> {
        let h = normalize_handle(input)?;
        if self.is_followed(&h) {
            return Err(format!("@{h} is already on the list."));
        }
        if self.accounts().len() as u32 >= self.cfg.max_accounts {
            return Err(format!("The list is full ({} accounts). Remove one first: every account uses pages of the hourly budget.", self.cfg.max_accounts));
        }
        self.db.with_conn(|c| {
            let _ = c.execute("INSERT INTO xf_accounts(handle, added_ms, source, muted, muted_auto, muted_ms, mute_note, last_poll_ms, last_ok_ms, last_error) VALUES(?,?,?,0,0,0,'',0,0,'')", params![h, now, if source == "auto" { "auto" } else { "user" }]);
            let _ = c.execute("DELETE FROM xf_dismissed WHERE handle=?", params![h]);
        });
        Ok(h)
    }

    pub fn remove(&self, input: &str) -> Result<String, String> {
        let h = normalize_handle(input)?;
        let n = self.db.with_conn(|c| c.execute("DELETE FROM xf_accounts WHERE handle=?", params![h]).unwrap_or(0));
        if n == 0 {
            return Err(format!("@{h} is not on the list."));
        }
        Ok(h)
    }

    /// Mute or unmute. A mute keeps the record and stops the polling; `auto` marks one the app made by itself.
    pub fn set_muted(&self, handle: &str, muted: bool, auto: bool, note: &str, now: i64) -> bool {
        self.db.with_conn(|c| {
            c.execute(
                "UPDATE xf_accounts SET muted=?, muted_auto=?, muted_ms=?, mute_note=? WHERE handle=?",
                params![muted as i64, (muted && auto) as i64, if muted { now } else { 0 }, if muted { clip(note, 300) } else { String::new() }, handle],
            )
            .unwrap_or(0)
                > 0
        })
    }

    // ------------------------------------------------------------------ polling

    /// The account to read next, if one is due: not muted, not read for `minPollMins`; the one waiting longest first.
    pub fn next_due(&self, now: i64) -> Option<String> {
        if !self.cfg.enabled {
            return None;
        }
        let gap = self.cfg.min_poll_mins as i64 * 60_000;
        self.accounts().into_iter().filter(|a| !a.muted && now - a.last_poll_ms >= gap).min_by_key(|a| (a.last_poll_ms, a.added_ms)).map(|a| a.handle)
    }

    pub fn mark_polled(&self, handle: &str, now: i64) {
        self.db.with_conn(|c| {
            let _ = c.execute("UPDATE xf_accounts SET last_poll_ms=? WHERE handle=?", params![now, handle]);
            let _ = c.execute("INSERT INTO xf_polls(ts, handle) VALUES(?,?)", params![now, handle]);
            let _ = c.execute("DELETE FROM xf_polls WHERE ts < ?", params![now - 86_400_000]);
        });
    }

    /// Pages the followed accounts started in the last hour.
    pub fn polls_in_hour(&self, now: i64) -> u32 {
        self.db.with_conn(|c| c.query_row("SELECT COUNT(*) FROM xf_polls WHERE ts>=?", params![now - 3_600_000], |r| r.get::<_, i64>(0)).unwrap_or(0) as u32)
    }

    /// The most pages the followed accounts may use in an hour: their share of the hourly budget.
    pub fn page_budget(&self, max_loads_per_hour: u32) -> u32 {
        (max_loads_per_hour as u64 * self.cfg.share_pct as u64 / 100) as u32
    }

    pub fn note_poll_result(&self, handle: &str, ok: bool, err: &str, now: i64) {
        self.db.with_conn(|c| {
            if ok {
                let _ = c.execute("UPDATE xf_accounts SET last_ok_ms=?, last_error='' WHERE handle=?", params![now, handle]);
            } else {
                let _ = c.execute("UPDATE xf_accounts SET last_error=? WHERE handle=?", params![clip(err, 200), handle]);
            }
        });
    }

    // ------------------------------------------------------------------ posts

    /// Store the posts a read returned. New ones (not seen before, not retweets) wait for the engine to turn them into signals,
    /// unless they were already older than `maxPostAgeMins` when first seen: those are remembered and never become signals.
    /// Returns how many new posts are waiting.
    pub fn ingest(&self, handle: &str, posts: &[XTweet], now: i64) -> u32 {
        let max_age = self.cfg.max_post_age_mins as i64 * 60_000;
        let mut waiting = 0;
        self.db.with_conn(|c| {
            for p in posts.iter().take(40) {
                if p.id.is_empty() || p.is_retweet || p.text.trim().is_empty() {
                    continue;
                }
                // a post by someone else (a pinned retweet shown on the profile) is not this account's thesis
                if let Some(a) = &p.author {
                    if !a.screen_name.is_empty() && !a.screen_name.eq_ignore_ascii_case(handle) {
                        continue;
                    }
                }
                let post_ms = if p.created_at_ms > 0 { p.created_at_ms } else { now };
                let state = if now - post_ms > max_age { "old" } else { "new" };
                let n = c.execute("INSERT OR IGNORE INTO xf_posts(post_id, handle, ts, post_ms, text, state) VALUES(?,?,?,?,?,?)", params![p.id, handle, now, post_ms, clip(&p.text, TEXT_MAX), state]).unwrap_or(0);
                if n > 0 && state == "new" {
                    waiting += 1;
                }
            }
            let _ = c.execute("DELETE FROM xf_posts WHERE ts < ?", params![now - 14 * 86_400_000]);
        });
        waiting
    }

    /// The posts waiting for the engine, marked as taken.
    pub fn take_new(&self) -> Vec<PostRow> {
        self.db.with_conn(|c| {
            let rows: Vec<PostRow> = {
                let Ok(mut st) = c.prepare("SELECT post_id, handle, post_ms, COALESCE(text,'') FROM xf_posts WHERE state='new' ORDER BY post_ms") else { return vec![] };
                st.query_map([], |r| Ok(PostRow { post_id: r.get(0)?, handle: r.get(1)?, post_ms: r.get(2)?, text: r.get(3)? })).map(|it| it.flatten().collect()).unwrap_or_default()
            };
            for r in &rows {
                let _ = c.execute("UPDATE xf_posts SET state='done' WHERE post_id=?", params![r.post_id]);
            }
            rows
        })
    }

    // ------------------------------------------------------------------ signals

    fn signal_from(r: &rusqlite::Row) -> rusqlite::Result<Signal> {
        let s = |i: usize| -> rusqlite::Result<String> { Ok(r.get::<_, Option<String>>(i)?.unwrap_or_default()) };
        let f = |i: usize| -> rusqlite::Result<f64> { Ok(r.get::<_, Option<f64>>(i)?.unwrap_or(0.0)) };
        Ok(Signal {
            id: r.get(0)?,
            ts: r.get(1)?,
            handle: r.get(2)?,
            post_id: s(3)?,
            post_url: s(4)?,
            post_text: s(5)?,
            post_ms: r.get::<_, Option<i64>>(6)?.unwrap_or(0),
            kind: s(7)?,
            mint: s(8)?,
            symbol: s(9)?,
            theme: s(10)?,
            state: s(11)?,
            skip_reason: s(12)?,
            price0: f(13)?,
            mcap0: f(14)?,
            pre_rise_pct: r.get::<_, Option<f64>>(15)?,
            points: f(16)?,
            outcome: s(17)?,
            peak_pct: f(18)?,
            low_pct: f(19)?,
            end_pct: f(20)?,
            resolved_ms: r.get::<_, Option<i64>>(21)?.unwrap_or(0),
            trade_id: r.get::<_, Option<i64>>(22)?.unwrap_or(0),
        })
    }

    const SIGNAL_COLS: &'static str = "id, ts, handle, post_id, post_url, post_text, post_ms, kind, mint, symbol, theme, state, skip_reason, price0, mcap0, pre_rise_pct, points, outcome, peak_pct, low_pct, end_pct, resolved_ms, trade_id";

    pub fn add_signal(&self, s: &Signal) -> i64 {
        self.db.with_conn(|c| {
            let _ = c.execute(
                "INSERT INTO xf_signals(ts, handle, post_id, post_url, post_text, post_ms, kind, mint, symbol, theme, state, skip_reason, price0, mcap0, pre_rise_pct, points, outcome, peak_pct, low_pct, end_pct, resolved_ms, trade_id) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
                params![s.ts, s.handle, s.post_id, s.post_url, clip(&s.post_text, TEXT_MAX), s.post_ms, s.kind, s.mint, s.symbol, s.theme, s.state, s.skip_reason, s.price0, s.mcap0, s.pre_rise_pct, s.points, s.outcome, s.peak_pct, s.low_pct, s.end_pct, s.resolved_ms, s.trade_id],
            );
            c.last_insert_rowid()
        })
    }

    /// The newest signals first.
    pub fn signals(&self, limit: u32) -> Vec<Signal> {
        self.db.with_conn(|c| {
            let sql = format!("SELECT {} FROM xf_signals ORDER BY ts DESC, id DESC LIMIT ?", Self::SIGNAL_COLS);
            let Ok(mut st) = c.prepare(&sql) else { return vec![] };
            st.query_map(params![limit], Self::signal_from).map(|it| it.flatten().collect()).unwrap_or_default()
        })
    }

    pub fn signals_in_state(&self, state: &str) -> Vec<Signal> {
        self.db.with_conn(|c| {
            let sql = format!("SELECT {} FROM xf_signals WHERE state=? ORDER BY ts, id", Self::SIGNAL_COLS);
            let Ok(mut st) = c.prepare(&sql) else { return vec![] };
            st.query_map(params![state], Self::signal_from).map(|it| it.flatten().collect()).unwrap_or_default()
        })
    }

    pub fn signal(&self, id: i64) -> Option<Signal> {
        self.db.with_conn(|c| {
            let sql = format!("SELECT {} FROM xf_signals WHERE id=?", Self::SIGNAL_COLS);
            c.query_row(&sql, params![id], Self::signal_from).optional().ok().flatten()
        })
    }

    pub fn signals_of(&self, handle: &str, limit: u32) -> Vec<Signal> {
        self.db.with_conn(|c| {
            let sql = format!("SELECT {} FROM xf_signals WHERE handle=? ORDER BY ts DESC, id DESC LIMIT ?", Self::SIGNAL_COLS);
            let Ok(mut st) = c.prepare(&sql) else { return vec![] };
            st.query_map(params![handle, limit], Self::signal_from).map(|it| it.flatten().collect()).unwrap_or_default()
        })
    }

    /// Does this post already have a signal for this coin (or theme)?
    pub fn has_signal(&self, post_id: &str, mint: &str, theme: &str) -> bool {
        self.db.with_conn(|c| c.query_row("SELECT 1 FROM xf_signals WHERE post_id=? AND mint=? AND theme=?", params![post_id, mint, theme], |_| Ok(())).optional().ok().flatten().is_some())
    }

    /// Write a judged signal: the outcome of the window, or "unknown" when the coin made no trade in it.
    pub fn judge_signal(&self, id: i64, o: Option<&super::thesis::Outcome>, now: i64) {
        self.db.with_conn(|c| match o {
            Some(o) => {
                let _ = c.execute("UPDATE xf_signals SET state='judged', outcome=?, peak_pct=?, low_pct=?, end_pct=?, resolved_ms=? WHERE id=?", params![o.label, o.peak_pct, o.low_pct, o.end_pct, now, id]);
            }
            None => {
                let _ = c.execute("UPDATE xf_signals SET state='unknown', outcome='', resolved_ms=? WHERE id=?", params![now, id]);
            }
        });
    }

    pub fn set_trade(&self, id: i64, position_id: i64) {
        self.db.with_conn(|c| {
            let _ = c.execute("UPDATE xf_signals SET trade_id=? WHERE id=?", params![position_id, id]);
        });
    }

    // ------------------------------------------------------------------ the record of each account

    pub fn stats(&self, handle: &str) -> Stats {
        self.db.with_conn(|c| {
            let n = |sql: &str| -> u32 { c.query_row(sql, params![handle], |r| r.get::<_, i64>(0)).unwrap_or(0).max(0) as u32 };
            let judged = n("SELECT COUNT(*) FROM xf_signals WHERE handle=? AND state='judged'");
            let hits = n("SELECT COUNT(*) FROM xf_signals WHERE handle=? AND state='judged' AND outcome='hit'");
            let misses = n("SELECT COUNT(*) FROM xf_signals WHERE handle=? AND state='judged' AND outcome='miss'");
            let avg: f64 = c.query_row("SELECT COALESCE(AVG(end_pct),0) FROM xf_signals WHERE handle=? AND state='judged'", params![handle], |r| r.get(0)).unwrap_or(0.0);
            let last: i64 = c.query_row("SELECT COALESCE(MAX(ts),0) FROM xf_signals WHERE handle=?", params![handle], |r| r.get(0)).unwrap_or(0);
            Stats {
                signals: n("SELECT COUNT(*) FROM xf_signals WHERE handle=?"),
                skipped: n("SELECT COUNT(*) FROM xf_signals WHERE handle=? AND state!='untracked' AND COALESCE(skip_reason,'')!=''"),
                untracked: n("SELECT COUNT(*) FROM xf_signals WHERE handle=? AND state='untracked'"),
                judged,
                hits,
                misses,
                flats: judged.saturating_sub(hits + misses),
                hit_rate_pct: if judged > 0 { hits as f64 / judged as f64 * 100.0 } else { 0.0 },
                avg_end_pct: avg,
                last_signal_ms: last,
            }
        })
    }

    /// Points a new signal from this account adds to a coin's score (never above `boostMax`, which is never above 6).
    /// A muted account adds nothing. Without a record: the base. A good record earns the top; a poor one half the base.
    pub fn points_for(&self, a: &Account, s: &Stats) -> f64 {
        let c = &self.cfg;
        let max = c.boost_max.min(6.0);
        let base = c.boost_base.min(max);
        if a.muted {
            return 0.0;
        }
        if s.judged < c.good_min_signals {
            return base;
        }
        if s.hit_rate_pct >= c.good_hit_pct && s.avg_end_pct > 0.0 {
            return max;
        }
        if s.hit_rate_pct < c.mute_below_hit_pct {
            return base / 2.0;
        }
        base
    }

    /// One plain sentence about the record.
    pub fn verdict(&self, a: &Account, s: &Stats) -> String {
        if a.muted {
            return if a.muted_auto { format!("Muted automatically. {}", a.mute_note) } else { "Muted by you. No signals are made.".into() };
        }
        if s.judged == 0 {
            return if s.signals == 0 { "No signals yet. Its posts are read, nothing it named has been judged.".into() } else { format!("{} signal(s), none judged yet (a signal is judged {} minutes after the post).", s.signals, self.cfg.outcome_mins) };
        }
        let rate = format!("{} of {} judged signals went up {:.0}% ({:.0}%), average {:+.0}% after {} minutes", s.hits, s.judged, self.cfg.hit_pct, s.hit_rate_pct, s.avg_end_pct, self.cfg.outcome_mins);
        if s.judged < self.cfg.good_min_signals {
            format!("{rate}. Too few to say ({} needed for a rating).", self.cfg.good_min_signals)
        } else if s.hit_rate_pct >= self.cfg.good_hit_pct && s.avg_end_pct > 0.0 {
            format!("{rate}. A good record: the top boost.")
        } else if s.hit_rate_pct < self.cfg.mute_below_hit_pct {
            format!("{rate}. A poor record: half the base boost, muted after {} signals.", self.cfg.mute_min_signals)
        } else {
            format!("{rate}. An average record: the base boost.")
        }
    }

    /// After a signal is judged: an account below `muteBelowHitPct` after `muteMinSignals` judged signals is muted, with a note.
    /// Returns the note when it muted the account now.
    pub fn review_account(&self, handle: &str, now: i64) -> Option<String> {
        let a = self.account(handle)?;
        if a.muted {
            return None;
        }
        let s = self.stats(handle);
        if s.judged >= self.cfg.mute_min_signals && s.hit_rate_pct < self.cfg.mute_below_hit_pct {
            let note = format!("Only {} of {} judged signals ({:.0}%) went up {:.0}% within {} minutes, below the {:.0}% line. Press Unmute to bring it back.", s.hits, s.judged, s.hit_rate_pct, self.cfg.hit_pct, self.cfg.outcome_mins, self.cfg.mute_below_hit_pct);
            self.set_muted(handle, true, true, &note, now);
            return Some(note);
        }
        None
    }

    pub fn account_views(&self) -> Vec<AccountView> {
        self.accounts()
            .into_iter()
            .map(|a| {
                let stats = self.stats(&a.handle);
                let points = self.points_for(&a, &stats);
                let verdict = self.verdict(&a, &stats);
                AccountView { account: a, stats, points, verdict }
            })
            .collect()
    }

    // ------------------------------------------------------------------ Auto-discover

    /// Auto-discover on or off (on by default). It only ever suggests accounts; adding one is always the user's click.
    pub fn discover_on(&self) -> bool {
        self.db.kv_get("xf.discover").as_deref() != Some("0")
    }

    pub fn set_discover(&self, on: bool) {
        self.db.kv_set("xf.discover", if on { "1" } else { "0" });
        self.sugg.lock().unwrap().0 = 0;
    }

    pub fn dismiss(&self, input: &str, now: i64) -> Result<String, String> {
        let h = normalize_handle(input)?;
        self.db.with_conn(|c| {
            let _ = c.execute("INSERT OR REPLACE INTO xf_dismissed(handle, ts) VALUES(?,?)", params![h, now]);
        });
        self.sugg.lock().unwrap().0 = 0;
        Ok(h)
    }

    /// Accounts whose posts were the source tweet of several coins that later did well in our own data (Thesis Finder links against the
    /// peak each finished coin reached). Never added by itself. Not followed, not dismissed. Refreshed at most once a minute.
    pub fn suggestions(&self, now: i64) -> Vec<Suggestion> {
        if !self.discover_on() {
            return vec![];
        }
        {
            let g = self.sugg.lock().unwrap();
            if now - g.0 < SUGGEST_REFRESH_MS && g.0 > 0 {
                return g.1.clone();
            }
        }
        let out = self.compute_suggestions();
        *self.sugg.lock().unwrap() = (now, out.clone());
        out
    }

    pub fn compute_suggestions(&self) -> Vec<Suggestion> {
        let c = &self.cfg;
        // (author handle, mint, symbol, tweet id, peak real SOL) for finished coins whose link was a post by someone else
        let rows: Vec<(String, String, String, String, f64)> = self.db.with_conn(|cx| {
            let Ok(mut st) = cx.prepare(
                "SELECT lower(x.handle), x.mint, COALESCE(x.symbol,''), COALESCE(x.tweet_id,''), COALESCE(t.peak_real_sol,0)
                 FROM x_coins x JOIN trench_coins t ON t.mint = x.mint
                 WHERE x.kind='status' AND x.handle IS NOT NULL AND x.handle != ''
                   AND lower(x.handle) NOT IN (SELECT handle FROM xf_accounts)
                   AND lower(x.handle) NOT IN (SELECT handle FROM xf_dismissed)",
            ) else {
                return vec![];
            };
            st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))).map(|it| it.flatten().collect()).unwrap_or_default()
        });
        let mut by: std::collections::BTreeMap<String, Vec<(String, String, String, f64)>> = Default::default();
        for (h, mint, sym, tw, peak) in rows {
            by.entry(h).or_default().push((mint, sym, tw, peak));
        }
        let mut out: Vec<Suggestion> = vec![];
        for (handle, coins) in by {
            let winners: Vec<&(String, String, String, f64)> = coins.iter().filter(|k| k.3 >= c.suggest_winner_real_sol).collect();
            // several winning coins from ONE tweet are one post copied by launchers, not a source that repeats
            let tweets: std::collections::BTreeSet<&str> = winners.iter().map(|k| k.2.as_str()).collect();
            if (coins.len() as u32) < c.suggest_min_coins || (winners.len() as u32) < c.suggest_min_winners || tweets.len() < 2 {
                continue;
            }
            let mut best: Vec<&(String, String, String, f64)> = winners.clone();
            best.sort_by(|a, b| b.3.partial_cmp(&a.3).unwrap_or(std::cmp::Ordering::Equal));
            let posts = best.iter().take(3).map(|k| SuggestPost { url: format!("https://x.com/{handle}/status/{}", k.2), symbol: k.1.clone(), peak_sol: k.3 }).collect();
            out.push(Suggestion {
                reason: format!("{} of the {} coins that linked @{handle}'s posts reached {:.0} SOL in the curve, from {} different posts.", winners.len(), coins.len(), c.suggest_winner_real_sol, tweets.len()),
                handle,
                coins: coins.len() as u32,
                winners: winners.len() as u32,
                posts,
            });
        }
        out.sort_by(|a, b| b.winners.cmp(&a.winners).then(b.coins.cmp(&a.coins)).then(a.handle.cmp(&b.handle)));
        out.truncate(8);
        out
    }

    pub fn view(&self, now: i64, max_loads_per_hour: u32) -> FollowView {
        let accounts = self.account_views();
        FollowView {
            enabled: self.cfg.enabled,
            muted: accounts.iter().filter(|a| a.account.muted).count() as u32,
            accounts,
            signals: self.signals(25),
            suggestions: self.suggestions(now),
            discover: self.discover_on(),
            share_pct: self.cfg.share_pct,
            min_poll_mins: self.cfg.min_poll_mins,
            max_accounts: self.cfg.max_accounts,
            pages_hour: self.polls_in_hour(now),
            pages_budget: self.page_budget(max_loads_per_hour),
            demo: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xmon::model::XUser;

    const T0: i64 = 1_795_000_000_000;
    const MIN: i64 = 60_000;

    fn mk() -> (Follow, Arc<Db>) {
        let db = Arc::new(Db::open(":memory:").unwrap());
        // the table the Thesis Finder writes (XMon::new creates it in the app)
        db.with_conn(|c| {
            let _ = c.execute_batch("CREATE TABLE IF NOT EXISTS x_coins(mint TEXT PRIMARY KEY, ts INTEGER NOT NULL, symbol TEXT, name TEXT, url TEXT, kind TEXT, handle TEXT, tweet_id TEXT, community_id TEXT, rest_id TEXT, author_rest_id TEXT);");
        });
        (Follow::new(db.clone(), Cfg::default()), db)
    }

    fn post(id: &str, text: &str, ms: i64) -> XTweet {
        XTweet { id: id.into(), text: text.into(), created_at_ms: ms, ..Default::default() }
    }

    #[test]
    fn handles_are_cleaned_and_bad_ones_refused() {
        assert_eq!(normalize_handle("@CryptoKing").unwrap(), "cryptoking");
        assert_eq!(normalize_handle(" https://x.com/CryptoKing/status/1?s=2 ").unwrap(), "cryptoking");
        assert_eq!(normalize_handle("twitter.com/some_one").unwrap(), "some_one");
        for bad in ["", "@", "home", "https://x.com/i/communities/123", "has space", "waytoolonghandle_xx", "a-b"] {
            assert!(normalize_handle(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_list_adds_removes_refuses_duplicates_and_has_a_limit() {
        let (f, _) = mk();
        assert_eq!(f.add("@Alpha", "user", T0).unwrap(), "alpha");
        assert!(f.add("alpha", "user", T0).unwrap_err().contains("already"));
        assert_eq!(f.accounts().len(), 1);
        assert!(f.remove("nobody").is_err());
        assert_eq!(f.remove("@alpha").unwrap(), "alpha");
        assert!(f.accounts().is_empty());
        for i in 0..30 {
            f.add(&format!("acct{i}"), "user", T0).unwrap();
        }
        assert!(f.add("one_more", "user", T0).unwrap_err().contains("full"));
    }

    #[test]
    fn each_account_is_read_at_most_every_10_minutes_oldest_first_and_never_while_muted() {
        let (f, _) = mk();
        f.add("a", "user", T0).unwrap();
        f.add("b", "user", T0 + 1).unwrap();
        assert_eq!(f.next_due(T0).as_deref(), Some("a"));
        f.mark_polled("a", T0);
        assert_eq!(f.next_due(T0 + 1).as_deref(), Some("b"));
        f.mark_polled("b", T0 + 1);
        assert_eq!(f.next_due(T0 + 9 * MIN), None, "10 minutes have not passed");
        assert_eq!(f.next_due(T0 + 10 * MIN).as_deref(), Some("a"));
        f.set_muted("a", true, false, "", T0 + 10 * MIN);
        assert_eq!(f.next_due(T0 + 11 * MIN).as_deref(), Some("b"), "a muted account is not read");
        assert_eq!(f.polls_in_hour(T0 + 11 * MIN), 2);
        assert_eq!(f.page_budget(120), 48, "40% of the hourly budget");
        // a config can not poll faster than the floor: the validator refuses it
        let mut c = crate::config::Config::from_json(include_str!("../../../config.json")).unwrap();
        c.x_monitor.follow.min_poll_mins = 5;
        assert!(c.validate().is_err());
    }

    #[test]
    fn new_posts_wait_for_the_engine_old_ones_and_retweets_never_become_signals() {
        let (f, _) = mk();
        f.add("alpha", "user", T0).unwrap();
        let rt = XTweet { is_retweet: true, ..post("3", "RT $AAA", T0 - MIN) };
        let other = XTweet { author: Some(XUser { screen_name: "someoneelse".into(), ..Default::default() }), ..post("4", "$BBB", T0 - MIN) };
        let posts = vec![post("1", "fresh $AAA", T0 - 5 * MIN), post("2", "stale $OLD", T0 - 90 * MIN), rt, other, post("", "no id", T0)];
        assert_eq!(f.ingest("alpha", &posts, T0), 1);
        // the same read again adds nothing
        assert_eq!(f.ingest("alpha", &posts, T0 + MIN), 0);
        let new = f.take_new();
        assert_eq!(new.len(), 1);
        assert_eq!(new[0].post_id, "1");
        assert_eq!(new[0].url(), "https://x.com/alpha/status/1");
        assert!(f.take_new().is_empty(), "taken once");
        assert_eq!(f.account("alpha").unwrap().posts_seen, 2, "the old post is remembered so it is never read as new");
    }

    fn judged(f: &Follow, handle: &str, n_hit: u32, n_miss: u32, n_flat: u32, end: f64) {
        let mut t = T0;
        for (count, label) in [(n_hit, "hit"), (n_miss, "miss"), (n_flat, "flat")] {
            for _ in 0..count {
                t += 1;
                let id = f.add_signal(&Signal { ts: t, handle: handle.into(), post_id: format!("p{t}"), kind: "ticker".into(), mint: format!("m{t}"), state: "open".into(), ..Default::default() });
                f.judge_signal(id, Some(&super::super::thesis::Outcome { label: match label { "hit" => "hit", "miss" => "miss", _ => "flat" }, peak_pct: 60.0, low_pct: -10.0, end_pct: end, trades: 5 }), T0 + 40 * MIN);
            }
        }
    }

    #[test]
    fn an_account_is_rated_on_its_own_judged_signals_only() {
        let (f, _) = mk();
        f.add("alpha", "user", T0).unwrap();
        let s = f.stats("alpha");
        assert_eq!((s.signals, s.judged), (0, 0));
        let a = f.account("alpha").unwrap();
        assert_eq!(f.points_for(&a, &s), 3.0, "no record: the base boost");
        // skipped and untracked signals are counted but never judged
        f.add_signal(&Signal { ts: T0, handle: "alpha".into(), state: "open".into(), skip_reason: "exit liquidity".into(), mint: "x".into(), ..Default::default() });
        f.add_signal(&Signal { ts: T0, handle: "alpha".into(), state: "untracked".into(), mint: "y".into(), ..Default::default() });
        judged(&f, "alpha", 6, 2, 2, 12.0);
        let s = f.stats("alpha");
        assert_eq!((s.signals, s.skipped, s.untracked, s.judged, s.hits, s.misses, s.flats), (12, 1, 1, 10, 6, 2, 2));
        assert!((s.hit_rate_pct - 60.0).abs() < 1e-9 && (s.avg_end_pct - 12.0).abs() < 1e-9);
        assert_eq!(f.points_for(&a, &s), 6.0, "10 judged signals, 60% hit rate and a positive average: the top boost, never above 6");
        assert!(f.verdict(&a, &s).contains("A good record"));
    }

    #[test]
    fn a_good_hit_rate_with_a_negative_average_does_not_earn_the_top_boost() {
        let (f, _) = mk();
        f.add("alpha", "user", T0).unwrap();
        judged(&f, "alpha", 6, 2, 2, -8.0);
        let (a, s) = (f.account("alpha").unwrap(), f.stats("alpha"));
        assert_eq!(f.points_for(&a, &s), 3.0);
    }

    #[test]
    fn below_30_percent_after_15_signals_the_account_is_muted_with_a_note_and_an_undo() {
        let (f, _) = mk();
        f.add("bad", "user", T0).unwrap();
        judged(&f, "bad", 3, 8, 3, -20.0); // 14 judged, 21%: not yet
        assert_eq!(f.review_account("bad", T0), None, "14 signals is too few to mute");
        judged(&f, "bad", 1, 0, 0, -20.0); // 15 judged, 4 of 15 = 26.7%
        let note = f.review_account("bad", T0 + 50 * MIN).expect("muted");
        assert!(note.contains("4 of 15") && note.contains("27%") && note.contains("Unmute"), "{note}");
        let a = f.account("bad").unwrap();
        assert!(a.muted && a.muted_auto && !a.mute_note.is_empty());
        let s = f.stats("bad");
        assert_eq!(f.points_for(&a, &s), 0.0, "a muted account adds nothing");
        assert_eq!(f.next_due(T0 + 99 * MIN), None);
        assert!(f.verdict(&a, &s).starts_with("Muted automatically"));
        // the undo
        assert!(f.set_muted("bad", false, false, "", T0 + 60 * MIN));
        let a = f.account("bad").unwrap();
        assert!(!a.muted && !a.muted_auto && a.mute_note.is_empty());
        assert_eq!(f.next_due(T0 + 100 * MIN).as_deref(), Some("bad"));
        // a 30% account is not muted, a 25% one with fewer than 15 is not either
        f.add("ok", "user", T0).unwrap();
        judged(&f, "ok", 5, 8, 2, 1.0); // 15 judged, 33%
        assert_eq!(f.review_account("ok", T0), None);
        f.add("few", "user", T0).unwrap();
        judged(&f, "few", 0, 9, 0, -30.0);
        assert_eq!(f.review_account("few", T0), None);
    }

    #[test]
    fn a_signal_is_stored_with_its_post_link_text_and_outcome() {
        let (f, _) = mk();
        let id = f.add_signal(&Signal { ts: T0, handle: "alpha".into(), post_id: "9".into(), post_url: "https://x.com/alpha/status/9".into(), post_text: "$AAA is early".into(), post_ms: T0 - MIN, kind: "ticker".into(), mint: "MINT".into(), symbol: "AAA".into(), state: "open".into(), price0: 2e-8, points: 3.0, pre_rise_pct: Some(12.5), ..Default::default() });
        assert!(f.has_signal("9", "MINT", ""));
        assert!(!f.has_signal("9", "OTHER", ""));
        assert_eq!(f.signals_in_state("open").len(), 1);
        f.judge_signal(id, None, T0 + 31 * MIN);
        let s = f.signal(id).unwrap();
        assert_eq!((s.state.as_str(), s.outcome.as_str()), ("unknown", ""), "no trade in the window: unknown, not a miss");
        assert_eq!(s.pre_rise_pct, Some(12.5));
        assert_eq!(f.stats("alpha").judged, 0);
        f.set_trade(id, 77);
        assert_eq!(f.signal(id).unwrap().trade_id, 77);
    }

    fn coin(db: &Db, mint: &str, handle: &str, tweet: &str, peak: Option<f64>) {
        db.with_conn(|c| {
            let _ = c.execute("INSERT INTO x_coins(mint, ts, symbol, kind, handle, tweet_id) VALUES(?,?,?,?,?,?)", params![mint, T0, mint, "status", handle, tweet]);
            if let Some(p) = peak {
                let _ = c.execute("INSERT INTO trench_coins(mint, created_ms, peak_real_sol, peak_mcap_sol) VALUES(?,?,?,?)", params![mint, T0, p, p * 4.0]);
            }
        });
    }

    #[test]
    fn auto_discover_suggests_accounts_whose_posts_repeatedly_sourced_winners_and_never_adds_them() {
        let (f, db) = mk();
        // good source: 4 coins from 3 different posts, 3 of them reached 50+ SOL
        coin(&db, "m1", "GoodSource", "101", Some(70.0));
        coin(&db, "m2", "GoodSource", "102", Some(55.0));
        coin(&db, "m3", "GoodSource", "103", Some(85.0));
        coin(&db, "m4", "GoodSource", "103", Some(5.0));
        // one viral post copied by many launchers: winners, but ONE post
        coin(&db, "c1", "OnePost", "201", Some(60.0));
        coin(&db, "c2", "OnePost", "201", Some(60.0));
        coin(&db, "c3", "OnePost", "201", Some(60.0));
        // many coins, no winners
        coin(&db, "d1", "Spammer", "301", Some(3.0));
        coin(&db, "d2", "Spammer", "302", Some(2.0));
        coin(&db, "d3", "Spammer", "303", Some(1.0));
        // coins that have not finished (no peak row) say nothing
        coin(&db, "e1", "Pending", "401", None);
        coin(&db, "e2", "Pending", "402", None);
        coin(&db, "e3", "Pending", "403", None);
        let s = f.compute_suggestions();
        assert_eq!(s.len(), 1, "{s:?}");
        assert_eq!(s[0].handle, "goodsource");
        assert_eq!((s[0].coins, s[0].winners), (4, 3));
        assert_eq!(s[0].posts[0].url, "https://x.com/goodsource/status/103", "the post of the biggest winner first");
        assert!(s[0].reason.contains("3 of the 4 coins") && s[0].reason.contains("3 different posts"), "{}", s[0].reason);
        // suggesting is not following
        assert!(f.accounts().is_empty());
        // Auto-discover can be switched off: nothing is suggested then
        f.set_discover(false);
        assert!(f.suggestions(T0).is_empty() && !f.view(T0, 120).discover);
        f.set_discover(true);
        assert_eq!(f.suggestions(T0 + 1).len(), 1);
        // accept = add with source auto; then it is not suggested again
        f.add("@GoodSource", "auto", T0).unwrap();
        assert_eq!(f.account("goodsource").unwrap().source, "auto");
        assert!(f.compute_suggestions().is_empty());
        // dismiss hides one; adding it later clears the dismissal
        coin(&db, "n1", "Other", "501", Some(60.0));
        coin(&db, "n2", "Other", "502", Some(60.0));
        coin(&db, "n3", "Other", "503", Some(60.0));
        assert_eq!(f.compute_suggestions().len(), 1);
        f.dismiss("other", T0).unwrap();
        assert!(f.compute_suggestions().is_empty());
    }
}
