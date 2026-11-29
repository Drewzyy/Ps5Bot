//! Extra node reads for two graded signals (SPEC 7d, Setuh): the SOL balance of the top holders and the time each was first funded.
//! They cost RPC calls, so they run ONLY for a coin that reached a lane's decision point (never for every launch), with at most 2
//! calls in flight, one answer cached per owner, and a pause after the node says 429. The holder list itself is the one the Scam
//! Shield already read (getTokenLargestAccounts + getMultipleAccounts); the first-funding read is the funder lookup of SPEC 7c
//! (`Rpc::first_funding`), and an answer the creator lookup already cached in the database is reused without a call.
//! Unknown (a failed, skipped or old-wallet read) never blocks. It is reported in `notes` so the engine can log it.

use crate::config::SignalCfg;
use crate::db::Db;
use async_trait::async_trait;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// A wallet balance answer is reused for this long.
pub const BALANCE_TTL_MS: i64 = 10 * 60_000;
/// A first-funding answer never changes, so it is kept long; a failed one is tried again after `ERR_TTL_MS`.
pub const FUNDING_TTL_MS: i64 = 7 * 86_400_000;
pub const ERR_TTL_MS: i64 = 60_000;
/// After a 429 no further calls are made for this long.
pub const BACKOFF_MS: i64 = 30_000;
pub const MAX_IN_FLIGHT: usize = 2;
/// A token account that holds nothing but its rent (2,039,280 lamports) is not a wallet balance: the owner could not be read.
pub const TOKEN_ACCOUNT_RENT_LAMPORTS: u64 = 2_039_280;
const CACHE_CAP: usize = 4000;

/// The two node reads, so tests can use a fake.
#[async_trait]
pub trait HolderRpc: Send + Sync {
    async fn balance_lamports(&self, owner: &str) -> Result<u64, String>;
    /// (status, funder, funded at ms, lamports), as `Rpc::first_funding`.
    async fn first_funding(&self, wallet: &str, fresh_hours: u32) -> Result<(String, String, i64, u64), String>;
}

#[async_trait]
impl HolderRpc for crate::rpc::Rpc {
    async fn balance_lamports(&self, owner: &str) -> Result<u64, String> {
        crate::rpc::Rpc::balance_lamports(self, owner).await
    }
    async fn first_funding(&self, wallet: &str, fresh_hours: u32) -> Result<(String, String, i64, u64), String> {
        crate::rpc::Rpc::first_funding(self, wallet, fresh_hours).await
    }
}

/// What the extra reads found for one coin. `None` = not measured.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HolderExtras {
    /// SOL balances of the owners that could be read (same order as the owners, unreadable ones left out).
    pub sol: Option<Vec<f64>>,
    /// Share of the supply of each owner (the token amounts, same order as the owners).
    pub tokens: Option<Vec<f64>>,
    /// First-funding time per owner (None = unknown).
    pub funded_ms: Option<Vec<Option<i64>>>,
    /// Plain notes on what could not be read, for the log.
    pub notes: Vec<String>,
    /// At least one node call was made for this coin.
    pub fresh: bool,
}

pub struct HolderChecks {
    rpc: Arc<dyn HolderRpc>,
    db: Arc<Db>,
    sem: tokio::sync::Semaphore,
    balances: Mutex<HashMap<String, (Option<u64>, i64)>>,
    funding: Mutex<HashMap<String, (Option<i64>, i64, bool)>>,
    backoff_until_ms: AtomicI64,
    logged: Mutex<HashSet<String>>,
}

impl HolderChecks {
    pub fn new(rpc: Arc<dyn HolderRpc>, db: Arc<Db>) -> Self {
        HolderChecks { rpc, db, sem: tokio::sync::Semaphore::new(MAX_IN_FLIGHT), balances: Default::default(), funding: Default::default(), backoff_until_ms: AtomicI64::new(0), logged: Default::default() }
    }

    /// True the first time it is asked about a coin (the engine writes the decision row once per coin).
    pub fn first_log(&self, mint: &str) -> bool {
        let mut g = self.logged.lock().unwrap();
        if g.len() > CACHE_CAP {
            g.clear();
        }
        g.insert(mint.to_string())
    }

    fn backing_off(&self, now: i64) -> bool {
        now < self.backoff_until_ms.load(Ordering::Relaxed)
    }

    fn note_error(&self, e: &str, now: i64) {
        if e.contains("429") {
            self.backoff_until_ms.store(now + BACKOFF_MS, Ordering::Relaxed);
        }
    }

    /// Balance in lamports. Ok(None) = unknown. `calls` counts node calls made.
    async fn balance(&self, owner: &str, now: i64, budget: Duration, calls: &std::sync::atomic::AtomicU32) -> Option<u64> {
        if let Some((v, at)) = self.balances.lock().unwrap().get(owner).copied() {
            if now - at < if v.is_some() { BALANCE_TTL_MS } else { ERR_TTL_MS } {
                return v;
            }
        }
        if self.backing_off(now) {
            return None;
        }
        let Ok(Ok(_permit)) = tokio::time::timeout(budget, self.sem.acquire()).await else { return None };
        // another coin may have answered while this one waited for a slot
        if let Some((Some(v), at)) = self.balances.lock().unwrap().get(owner).copied() {
            if now - at < BALANCE_TTL_MS {
                return Some(v);
            }
        }
        if self.backing_off(crate::rpc::now_ms()) {
            return None;
        }
        calls.fetch_add(1, Ordering::Relaxed);
        let res = tokio::time::timeout(budget, self.rpc.balance_lamports(owner)).await;
        let v = match res {
            Ok(Ok(l)) => Some(l),
            Ok(Err(e)) => {
                self.note_error(&e, crate::rpc::now_ms());
                None
            }
            Err(_) => None,
        };
        let mut g = self.balances.lock().unwrap();
        if g.len() > CACHE_CAP {
            g.clear();
        }
        g.insert(owner.to_string(), (v, now));
        v
    }

    /// First-funding time in ms. None = unknown (old wallet with many transactions, nothing found, or the read failed).
    async fn funded(&self, owner: &str, fresh_hours: u32, now: i64, budget: Duration, calls: &std::sync::atomic::AtomicU32) -> Option<i64> {
        if let Some((v, at, ok)) = self.funding.lock().unwrap().get(owner).copied() {
            if now - at < if ok { FUNDING_TTL_MS } else { ERR_TTL_MS } {
                return v;
            }
        }
        // the creator lookup may have answered already (same table, same wallet)
        if let Some((_, ms, checked, status)) = self.db.funder_get(owner) {
            if status != "error" && now - checked < FUNDING_TTL_MS {
                return (ms > 0).then_some(ms);
            }
        }
        if self.backing_off(now) {
            return None;
        }
        let Ok(Ok(_permit)) = tokio::time::timeout(budget, self.sem.acquire()).await else { return None };
        if self.backing_off(crate::rpc::now_ms()) {
            return None;
        }
        calls.fetch_add(1, Ordering::Relaxed);
        let res = tokio::time::timeout(budget, self.rpc.first_funding(owner, fresh_hours)).await;
        let (v, ok) = match res {
            Ok(Ok((_status, _funder, ms, _l))) => ((ms > 0).then_some(ms), true),
            Ok(Err(e)) => {
                self.note_error(&e, crate::rpc::now_ms());
                (None, false)
            }
            Err(_) => (None, false),
        };
        let mut g = self.funding.lock().unwrap();
        if g.len() > CACHE_CAP {
            g.clear();
        }
        g.insert(owner.to_string(), (v, now, ok));
        v
    }

    /// Measure the top owners (biggest first, curve and pools already left out): `owners` is (wallet, percent of the supply).
    /// At most `similarity_top` owners are read.
    pub async fn measure(&self, owners: &[(String, f64)], cfg: &SignalCfg, fresh_hours: u32, budget_ms: u64) -> HolderExtras {
        let n = (cfg.similarity_top as usize).clamp(1, 5).min(owners.len());
        if n == 0 {
            return HolderExtras { notes: vec!["no holder list, so the balance and funding checks were not run".into()], ..Default::default() };
        }
        let top = &owners[..n];
        let now = crate::rpc::now_ms();
        let budget = Duration::from_millis(budget_ms.max(500));
        let calls = std::sync::atomic::AtomicU32::new(0);
        let bal_futs = top.iter().map(|(o, _)| self.balance(o, now, budget, &calls));
        let fund_futs = top.iter().map(|(o, _)| self.funded(o, fresh_hours, now, budget, &calls));
        let (bals, funds) = futures_util::future::join(futures_util::future::join_all(bal_futs), futures_util::future::join_all(fund_futs)).await;
        let mut notes = vec![];
        let sol: Vec<f64> = bals.iter().filter_map(|b| b.filter(|l| *l != TOKEN_ACCOUNT_RENT_LAMPORTS)).map(|l| l as f64 / 1e9).collect();
        if sol.len() < n {
            notes.push(format!("wallet balance known for {} of {n} top holders", sol.len()));
        }
        let known_funded = funds.iter().filter(|f| f.is_some()).count();
        if known_funded < n {
            notes.push(format!("first-funding time known for {known_funded} of {n} top holders"));
        }
        if self.backing_off(now) {
            notes.push("the node said 429, so calls are paused for 30 s".into());
        }
        HolderExtras { sol: (sol.len() >= 2).then_some(sol), tokens: Some(top.iter().map(|(_, p)| *p).collect()), funded_ms: Some(funds), notes, fresh: calls.load(Ordering::Relaxed) > 0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, AtomicUsize};

    #[derive(Default)]
    struct Fake {
        balances: HashMap<String, u64>,
        funded: HashMap<String, i64>,
        bal_calls: AtomicU32,
        fund_calls: AtomicU32,
        in_flight: AtomicUsize,
        max_in_flight: AtomicUsize,
        fail_429: bool,
    }

    impl Fake {
        async fn enter(&self) {
            let n = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
            self.max_in_flight.fetch_max(n, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(15)).await;
            self.in_flight.fetch_sub(1, Ordering::SeqCst);
        }
    }

    #[async_trait]
    impl HolderRpc for Fake {
        async fn balance_lamports(&self, owner: &str) -> Result<u64, String> {
            self.bal_calls.fetch_add(1, Ordering::SeqCst);
            self.enter().await;
            if self.fail_429 {
                return Err("rpc rate limited (429)".into());
            }
            self.balances.get(owner).copied().ok_or_else(|| "rpc error: unknown".to_string())
        }
        async fn first_funding(&self, wallet: &str, _h: u32) -> Result<(String, String, i64, u64), String> {
            self.fund_calls.fetch_add(1, Ordering::SeqCst);
            self.enter().await;
            if self.fail_429 {
                return Err("rpc rate limited (429)".into());
            }
            match self.funded.get(wallet) {
                Some(ms) => Ok(("ok".into(), "F".into(), *ms, 1_000_000_000)),
                None => Ok(("old".into(), String::new(), 0, 0)),
            }
        }
    }

    const T0: i64 = 1_800_000_000_000;

    fn owners(n: usize) -> Vec<(String, f64)> {
        (0..n).map(|i| (format!("W{i}"), 2.0 - i as f64 * 0.1)).collect()
    }

    fn fake_same_hour() -> Fake {
        let mut f = Fake::default();
        for i in 0..6 {
            f.balances.insert(format!("W{i}"), 1_500_000_000 + i as u64 * 10_000_000);
            f.funded.insert(format!("W{i}"), T0 - 100 * 3_600_000 + i as i64 * 60_000);
        }
        f
    }

    fn checks(f: Fake) -> (Arc<Fake>, HolderChecks) {
        let f = Arc::new(f);
        (f.clone(), HolderChecks::new(f, Arc::new(Db::open(":memory:").unwrap())))
    }

    #[tokio::test]
    async fn the_top_five_owners_are_read_once_and_the_answers_are_cached_per_owner() {
        let (f, h) = checks(fake_same_hour());
        let cfg = SignalCfg::default();
        let x = h.measure(&owners(8), &cfg, 48, 2000).await;
        assert_eq!(x.sol.as_ref().unwrap().len(), 5, "only the top 5 are read: {x:?}");
        assert_eq!(x.funded_ms.as_ref().unwrap().iter().filter(|m| m.is_some()).count(), 5);
        assert_eq!(x.tokens.as_ref().unwrap().len(), 5);
        assert!(x.fresh && x.notes.is_empty(), "{x:?}");
        assert_eq!((f.bal_calls.load(Ordering::SeqCst), f.fund_calls.load(Ordering::SeqCst)), (5, 5));
        let again = h.measure(&owners(8), &cfg, 48, 2000).await;
        assert_eq!(again.sol, x.sol);
        assert!(!again.fresh, "everything came from the cache");
        assert_eq!((f.bal_calls.load(Ordering::SeqCst), f.fund_calls.load(Ordering::SeqCst)), (5, 5), "no new node calls");
    }

    #[tokio::test]
    async fn at_most_two_node_calls_are_in_flight_at_once() {
        let (f, h) = checks(fake_same_hour());
        h.measure(&owners(5), &SignalCfg::default(), 48, 5000).await;
        assert!(f.max_in_flight.load(Ordering::SeqCst) <= MAX_IN_FLIGHT, "{}", f.max_in_flight.load(Ordering::SeqCst));
        assert!(f.max_in_flight.load(Ordering::SeqCst) >= 1);
    }

    #[tokio::test]
    async fn a_429_pauses_further_calls_and_leaves_the_coin_unknown() {
        let (f, h) = checks(Fake { fail_429: true, ..fake_same_hour() });
        let x = h.measure(&owners(5), &SignalCfg::default(), 48, 2000).await;
        assert!(x.sol.is_none() && x.funded_ms.as_ref().unwrap().iter().all(|m| m.is_none()), "{x:?}");
        assert!(x.notes.iter().any(|n| n.contains("429")), "{:?}", x.notes);
        let calls = f.bal_calls.load(Ordering::SeqCst) + f.fund_calls.load(Ordering::SeqCst);
        assert!(calls <= 4, "the pause stops the rest: {calls} calls");
        let before = calls;
        h.measure(&owners(5), &SignalCfg::default(), 48, 2000).await;
        assert_eq!(f.bal_calls.load(Ordering::SeqCst) + f.fund_calls.load(Ordering::SeqCst), before, "no calls while paused");
    }

    #[tokio::test]
    async fn an_unreadable_owner_and_a_rent_only_balance_are_unknown_and_noted() {
        let mut f = fake_same_hour();
        f.balances.insert("W1".into(), TOKEN_ACCOUNT_RENT_LAMPORTS);
        f.balances.remove("W2");
        f.funded.remove("W3");
        let (_f, h) = checks(f);
        let x = h.measure(&owners(5), &SignalCfg::default(), 48, 2000).await;
        assert_eq!(x.sol.as_ref().unwrap().len(), 3);
        assert_eq!(x.funded_ms.as_ref().unwrap()[3], None);
        assert!(x.notes.iter().any(|n| n.contains("3 of 5")) && x.notes.iter().any(|n| n.contains("4 of 5")), "{:?}", x.notes);
    }

    #[tokio::test]
    async fn a_funding_time_the_creator_lookup_already_cached_costs_no_call() {
        let (f, h) = checks(fake_same_hour());
        h.db.funder_put("W0", "F", T0 - 5_000, 1_000_000_000, crate::rpc::now_ms(), "ok");
        let x = h.measure(&owners(1), &SignalCfg::default(), 48, 2000).await;
        assert_eq!(f.fund_calls.load(Ordering::SeqCst), 0);
        assert_eq!(x.funded_ms.unwrap(), vec![Some(T0 - 5_000)]);
        assert_eq!(f.bal_calls.load(Ordering::SeqCst), 1, "the balance is still read");
    }

    #[tokio::test]
    async fn no_owners_means_nothing_is_measured() {
        let (f, h) = checks(Fake::default());
        let x = h.measure(&[], &SignalCfg::default(), 48, 2000).await;
        assert!(x.sol.is_none() && x.funded_ms.is_none() && x.tokens.is_none() && !x.fresh);
        assert_eq!(f.bal_calls.load(Ordering::SeqCst), 0);
        assert!(h.first_log("M") && !h.first_log("M"));
    }
}
