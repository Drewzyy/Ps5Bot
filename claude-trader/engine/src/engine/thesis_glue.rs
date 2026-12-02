//! The engine side of the followed X accounts (SPEC 4e-2): turns new posts into thesis signals for the coins our feed follows,
//! keeps the book of live signals the boost and the x-thesis lane read, judges every signal 30 minutes after its post, and mutes an
//! account with a poor record. Paper only. No handle to any trade code except the read-only trade store and the journal.

use super::*;
use crate::xmon::follow::{AccountView, PostRow, Signal};
use crate::xmon::thesis::{self, ThesisCtx};
use std::collections::HashMap;

/// The live signals by coin. Rebuilt every few seconds from the stored signals.
#[derive(Default)]
pub struct Book {
    inner: std::sync::Mutex<HashMap<String, Vec<ThesisCtx>>>,
}

impl Book {
    pub fn set(&self, m: HashMap<String, Vec<ThesisCtx>>) {
        *self.inner.lock().unwrap() = m;
    }

    /// What the lanes and the picker know about one coin: the newest post's signal, with the points of every live signal on the coin
    /// added up and held to `boost_max` (never above 6). None when no followed account named the coin.
    pub fn for_mint(&self, mint: &str, boost_max: f64) -> Option<ThesisCtx> {
        let g = self.inner.lock().unwrap();
        let v = g.get(mint)?;
        let newest = v.iter().max_by_key(|c| c.post_ms)?;
        let total: f64 = v.iter().map(|c| c.points).sum();
        let mut out = newest.clone();
        out.points = total.min(boost_max).min(crate::picker::THESIS_MAX_POINTS);
        // the lane may enter when any live signal on the coin allows it
        out.lane_ok = v.iter().any(|c| c.lane_ok);
        Some(out)
    }

    pub fn len(&self) -> usize {
        self.inner.lock().unwrap().len()
    }
}

/// The coins the feed follows right now: (mint, symbol).
fn live_coins(ctx: &Ctx) -> Vec<(String, String)> {
    ctx.life.lock().unwrap().values().map(|c| (c.t.mint.clone(), c.t.symbol.clone())).collect()
}

fn write_account(ctx: &Ctx, handle: &str, now: i64) {
    let f = &ctx.xmon.follow;
    let Some(a) = f.account(handle) else { return };
    let stats = f.stats(handle);
    let points = f.points_for(&a, &stats);
    let verdict = f.verdict(&a, &stats);
    let view = AccountView { account: a, stats, points, verdict };
    crate::vault::on_follow_account(&ctx.db, &view, &f.signals_of(handle, 60), now);
}

struct Cand {
    kind: &'static str,
    mint: String,
    symbol: String,
    theme: String,
}

/// Make the signals of one post: every coin (address, or ticker that matches exactly one live coin) and every active meta it names.
fn make_signals(ctx: &Ctx, post: &PostRow, now: i64) -> usize {
    let f = &ctx.xmon.follow;
    let c = &f.cfg;
    let Some(account) = f.account(&post.handle) else { return 0 };
    if account.muted {
        return 0;
    }
    let ex = thesis::extract(&post.text);
    let live = live_coins(ctx);
    let mut cands: Vec<Cand> = vec![];
    let base = |kind: &str, mint: &str, symbol: &str, theme: &str, state: &str, why: &str| Signal {
        ts: now,
        handle: post.handle.clone(),
        post_id: post.post_id.clone(),
        post_url: post.url(),
        post_text: post.text.clone(),
        post_ms: post.post_ms,
        kind: kind.into(),
        mint: mint.into(),
        symbol: symbol.into(),
        theme: theme.into(),
        state: state.into(),
        skip_reason: why.into(),
        ..Default::default()
    };
    let mut made = 0;
    for ca in &ex.cas {
        if let Some((m, s)) = live.iter().find(|(m, _)| m == ca) {
            cands.push(Cand { kind: "ca", mint: m.clone(), symbol: s.clone(), theme: String::new() });
        } else if !f.has_signal(&post.post_id, ca, "") {
            let id = f.add_signal(&base("ca", ca, "", "", "untracked", "the coin is not one our feed follows, so there is no price history to judge it by"));
            log_signal(ctx, &f.signal(id).unwrap_or_default(), "untracked", now);
            made += 1;
        }
    }
    for t in &ex.tickers {
        let hits: Vec<&(String, String)> = live.iter().filter(|(_, s)| s.eq_ignore_ascii_case(t)).collect();
        match hits.len() {
            0 => {}
            1 => cands.push(Cand { kind: "ticker", mint: hits[0].0.clone(), symbol: hits[0].1.clone(), theme: String::new() }),
            n => {
                if !f.has_signal(&post.post_id, "", &format!("${t}")) {
                    let id = f.add_signal(&base("ticker", "", t, &format!("${t}"), "untracked", &format!("${t} matches {n} live coins, so it could be any of them")));
                    log_signal(ctx, &f.signal(id).unwrap_or_default(), "untracked", now);
                    made += 1;
                }
            }
        }
    }
    // a theme the post names that is an active meta right now: the meta's runner is the target, every coin of the meta gets the boost
    for m in ctx.trader.metas.views().into_iter().filter(|m| m.active && m.source == "words") {
        if !ex.words.iter().any(|w| *w == m.label) {
            continue;
        }
        if cands.iter().any(|k| m.coins.iter().any(|mc| mc.mint == k.mint)) {
            continue; // the post already named a coin of this meta
        }
        cands.push(Cand { kind: "theme", mint: m.runner_mint.clone(), symbol: m.runner_symbol.clone(), theme: m.label.clone() });
    }
    let stats = f.stats(&post.handle);
    let acct_points = f.points_for(&account, &stats);
    for k in cands {
        if f.has_signal(&post.post_id, &k.mint, &k.theme) {
            continue;
        }
        let trades = ctx.trader.feed.store.snapshot(&k.mint);
        let p0 = thesis::price_at(&trades, post.post_ms).or_else(|| thesis::first_price_after(&trades, post.post_ms)).or_else(|| thesis::last_price(&trades)).unwrap_or(0.0);
        let pre = thesis::rise_before(&trades, post.post_ms, c.pre_rise_mins);
        let guard = thesis::exit_liquidity(&trades, post.post_ms, now, c.pre_rise_pct, c.pre_rise_mins, c.big_sell_pct_supply);
        let points = if k.kind == "theme" { acct_points * c.theme_boost_share } else { acct_points };
        let mut s = base(k.kind, &k.mint, &k.symbol, &k.theme, "open", guard.as_deref().unwrap_or(""));
        s.price0 = p0;
        s.mcap0 = p0 * crate::pump::SUPPLY_TOKENS;
        s.pre_rise_pct = pre;
        s.points = if guard.is_some() { 0.0 } else { points };
        let id = f.add_signal(&s);
        log_signal(ctx, &f.signal(id).unwrap_or(s), if guard.is_some() { "skipped" } else { "open" }, now);
        made += 1;
    }
    made
}

fn log_signal(ctx: &Ctx, s: &Signal, what: &str, now: i64) {
    let age = ((now - s.post_ms) / 1000).max(0);
    let target = match s.kind.as_str() {
        "theme" => format!("the theme \"{}\" (runner {})", s.theme, s.symbol),
        _ => format!("{} {}", if s.symbol.is_empty() { "a coin".to_string() } else { s.symbol.clone() }, if s.kind == "ca" { "(by address)" } else { "(by ticker)" }),
    };
    let text = match what {
        "open" => format!("Thesis signal: @{} named {target} {age} s ago. +{:.1} points for the coin. {}", s.handle, s.points, s.post_url),
        "skipped" => format!("Thesis signal skipped: @{} named {target} {age} s ago, but {}. {}", s.handle, s.skip_reason, s.post_url),
        _ => format!("Thesis signal not tracked: @{} named {target}: {}. {}", s.handle, s.skip_reason, s.post_url),
    };
    ctx.hub.log(format!("THESIS {text}"));
    ctx.hub.emit(EngineEvent::Activity { ts: now, agent: AgentId::ThesisFinder, text: text.clone(), mint: if s.mint.is_empty() { None } else { Some(s.mint.clone()) }, source_url: Some(s.post_url.clone()) });
    ctx.db.insert_decision(&DecisionRow {
        ts: now,
        mint: s.mint.clone(),
        symbol: s.symbol.clone(),
        stage: "thesis-signal".into(),
        outcome: if what == "open" { "pass" } else { "block" }.into(),
        reason: match what {
            "skipped" => "THESIS_EXIT_LIQUIDITY".into(),
            "untracked" => "THESIS_UNTRACKED".into(),
            _ => String::new(),
        },
        detail: text.clone(),
        verdict: String::new(),
    });
    ctx.trader.learner.add_note(now, "thesis-signal", &text, &s.post_url, &s.mint);
}

/// Judge every signal whose window is over: from the price at the post, did the coin go up `hitPct` or down `missPct` first?
fn judge_due(ctx: &Ctx, now: i64) {
    let f = &ctx.xmon.follow;
    let c = &f.cfg;
    let window = c.outcome_mins as i64 * 60_000;
    let mut touched: Vec<String> = vec![];
    for s in f.signals_in_state("open") {
        if now < s.post_ms + window {
            continue;
        }
        let trades = ctx.trader.feed.store.snapshot(&s.mint);
        let out = thesis::judge(&trades, s.post_ms, s.price0, window, c.hit_pct, c.miss_pct);
        f.judge_signal(s.id, out.as_ref(), now);
        let text = match &out {
            Some(o) => format!("Thesis signal judged: @{} on {}: {} (peak {:+.0}%, low {:+.0}%, {:+.0}% after {} min). {}", s.handle, if s.symbol.is_empty() { s.theme.clone() } else { s.symbol.clone() }, o.label, o.peak_pct, o.low_pct, o.end_pct, c.outcome_mins, s.post_url),
            None => format!("Thesis signal not judged: @{} on {}: the coin made no trade in the {} minutes after the post. {}", s.handle, if s.symbol.is_empty() { s.theme.clone() } else { s.symbol.clone() }, c.outcome_mins, s.post_url),
        };
        ctx.hub.log(format!("THESIS {text}"));
        ctx.trader.learner.add_note(now, "thesis-judged", &text, &s.post_url, &s.mint);
        if !touched.contains(&s.handle) {
            touched.push(s.handle.clone());
        }
    }
    for h in touched {
        if let Some(note) = f.review_account(&h, now) {
            let text = format!("Muted @{h} automatically. {note}");
            ctx.hub.log(format!("THESIS {text}"));
            ctx.hub.emit(EngineEvent::Activity { ts: now, agent: AgentId::ThesisFinder, text: text.clone(), mint: None, source_url: Some(format!("https://x.com/{h}")) });
            ctx.trader.learner.add_note(now, "thesis-mute", &text, &format!("https://x.com/{h}"), "");
            crate::notify::emit(crate::notify::Event::Health { ts: now, kind: "x-account".into(), text });
        }
        write_account(ctx, &h, now);
    }
}

/// The book of live signals: open, not skipped, inside the outcome window. A theme signal reaches every coin of its meta.
fn rebuild_book(ctx: &Ctx, now: i64) {
    let f = &ctx.xmon.follow;
    let window = f.cfg.outcome_mins as i64 * 60_000;
    let metas = ctx.trader.metas.views();
    let mut m: HashMap<String, Vec<ThesisCtx>> = HashMap::new();
    for s in f.signals_in_state("open") {
        if !s.skip_reason.is_empty() || s.points <= 0.0 || now - s.post_ms > window || s.mint.is_empty() {
            continue;
        }
        let mk = |lane_ok: bool| ThesisCtx { signal_id: s.id, handle: s.handle.clone(), post_url: s.post_url.clone(), post_ms: s.post_ms, kind: s.kind.clone(), lane_ok, points: s.points, pre_rise_pct: s.pre_rise_pct, pre_rise_limit_pct: f.cfg.pre_rise_pct, big_sell_limit_pct: f.cfg.big_sell_pct_supply };
        if s.kind == "theme" {
            if let Some(meta) = metas.iter().find(|x| x.label == s.theme && x.active) {
                for mc in &meta.coins {
                    m.entry(mc.mint.clone()).or_default().push(mk(mc.mint == s.mint));
                }
                continue;
            }
        }
        m.entry(s.mint.clone()).or_default().push(mk(true));
    }
    ctx.thesis.set(m);
}

/// Every few seconds: new posts become signals, due signals are judged, the book is rebuilt. Nothing here can buy or sell.
pub fn thesis_tick(ctx: &Ctx, now: i64) {
    let f = &ctx.xmon.follow;
    if !f.cfg.enabled {
        ctx.thesis.set(HashMap::new());
        return;
    }
    let mut touched: Vec<String> = vec![];
    for post in f.take_new() {
        if make_signals(ctx, &post, now) > 0 && !touched.contains(&post.handle) {
            touched.push(post.handle.clone());
        }
    }
    judge_due(ctx, now);
    rebuild_book(ctx, now);
    for h in touched {
        write_account(ctx, &h, now);
    }
}

/// A command from Settings > X Monitor > Followed accounts. Returns the plain answer.
pub fn follow_command(ctx: &Ctx, cmd: &str, now: i64) -> String {
    let f = &ctx.xmon.follow;
    let (verb, arg) = cmd.split_once(':').unwrap_or((cmd, ""));
    let res: Result<String, String> = match verb {
        "xf-add" => f.add(arg, "user", now).map(|h| format!("Following @{h}. Its recent posts are read about every {} minutes.", f.cfg.min_poll_mins)),
        "xf-accept" => f.add(arg, "auto", now).map(|h| format!("Following @{h} (from Auto-discover).")),
        "xf-remove" => f.remove(arg).map(|h| format!("Stopped following @{h}. Its record stays in the journal.")),
        "xf-discover" => {
            f.set_discover(arg == "on");
            Ok(format!("Auto-discover is {}. It only suggests accounts; it never adds one.", if arg == "on" { "on" } else { "off" }))
        }
        "xf-dismiss" => f.dismiss(arg, now).map(|h| format!("Hidden: @{h} will not be suggested again.")),
        "xf-mute" | "xf-unmute" => crate::xmon::follow::normalize_handle(arg).and_then(|h| {
            let mute = verb == "xf-mute";
            if f.set_muted(&h, mute, false, if mute { "Muted by you." } else { "" }, now) {
                Ok(if mute { format!("Muted @{h}. No signals are made from it.") } else { format!("Unmuted @{h}. It is read again and its signals count again.") })
            } else {
                Err(format!("@{h} is not on the list."))
            }
        }),
        _ => Err("unknown command".into()),
    };
    match res {
        Ok(text) => {
            ctx.xmon.emit_view(now);
            if let Ok(h) = crate::xmon::follow::normalize_handle(arg) {
                write_account(ctx, &h, now);
            }
            ctx.hub.log(format!("THESIS {text}"));
            text
        }
        Err(e) => e,
    }
}
