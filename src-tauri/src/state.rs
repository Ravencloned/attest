//! Shared application state, managed by Tauri and injected into commands.

use crate::model::Settings;
use crate::platform::FocusHandle;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::Instant;

/// Lock a mutex, recovering from poison. Our state has no multi-field
/// invariants that a panicking holder could leave half-updated, so the inner
/// data is still coherent — losing the whole app to a poisoned popup-debounce
/// timestamp would be strictly worse.
pub fn lock_or_recover<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// Ownership tracker for streamed generations.
///
/// The popup issues monotonically increasing gen ids (starting at 1). Two
/// races must be impossible:
/// - a LATE, older `generate` must never hijack ownership from a newer one
///   (`latest` only moves forward, via `fetch_max`);
/// - Esc/cancel must reliably abort whatever is in flight and must not be
///   lost to a concurrent `begin` — so cancellation is a separate
///   monotonic fence (`cancelled_upto`), not a sentinel value in `latest`,
///   and future ids are never poisoned by it.
#[derive(Default)]
pub struct GenTracker {
    /// Highest gen id that ever claimed ownership. 0 = none yet.
    latest: AtomicU64,
    /// All gen ids <= this fence are cancelled.
    cancelled_upto: AtomicU64,
}

impl GenTracker {
    /// Try to claim ownership for `gen_id`. Returns false when a newer
    /// generation already owns the slot or `gen_id` is behind the cancel
    /// fence — the caller should abort early without disturbing the owner.
    pub fn begin(&self, gen_id: u64) -> bool {
        let prev = self.latest.fetch_max(gen_id, Ordering::SeqCst);
        prev <= gen_id && self.cancelled_upto.load(Ordering::SeqCst) < gen_id
    }

    /// True once `gen_id` is no longer the generation the popup cares about
    /// (superseded by a newer one, or cancelled). Polled during streaming.
    pub fn is_superseded(&self, gen_id: u64) -> bool {
        self.latest.load(Ordering::SeqCst) != gen_id
            || self.cancelled_upto.load(Ordering::SeqCst) >= gen_id
    }

    /// Cancel every generation issued so far. `fetch_max` keeps the fence
    /// monotonic, so a racing older `cancel` can never un-cancel anything.
    pub fn cancel_all(&self) {
        self.cancelled_upto
            .fetch_max(self.latest.load(Ordering::SeqCst), Ordering::SeqCst);
    }
}

pub struct AppState {
    pub settings: Mutex<Settings>,
    /// The window focused before the popup opened (for insert-at-cursor).
    pub original_focus: Mutex<Option<FocusHandle>>,
    /// Last time the popup was shown, to debounce hotkey key-repeat.
    pub last_shown: Mutex<Option<Instant>>,
    /// Which generation the popup currently cares about (see [`GenTracker`]).
    pub gen: GenTracker,
    pub http: reqwest::Client,
    pub config_dir: PathBuf,
}

impl AppState {
    pub fn new(settings: Settings, config_dir: PathBuf) -> Self {
        let http = reqwest::Client::builder()
            .connect_timeout(std::time::Duration::from_secs(10))
            .timeout(std::time::Duration::from_secs(60))
            // SSRF hardening: `validate_base_url` gates only the INITIAL URL,
            // and reqwest's default policy follows up to 10 redirects — a
            // malicious provider could 3xx the completions POST (API key and
            // all) to an arbitrary internal/plaintext host. We talk to a
            // single fixed endpoint, so never follow redirects: a 3xx is a
            // non-2xx response that llm.rs surfaces as a provider error.
            .redirect(reqwest::redirect::Policy::none())
            .build()
            // Client::default() panics on the same TLS/resolver failure anyway
            // and would silently drop our timeouts — fail loudly instead.
            .expect("failed to build HTTP client (TLS backend unavailable?)");
        Self {
            settings: Mutex::new(settings),
            original_focus: Mutex::new(None),
            last_shown: Mutex::new(None),
            gen: GenTracker::default(),
            http,
            config_dir,
        }
    }

    pub fn resolved_timezone(&self) -> String {
        let tz = lock_or_recover(&self.settings).timezone.clone();
        if !tz.trim().is_empty() {
            return tz;
        }
        iana_time_zone::get_timezone().unwrap_or_else(|_| "UTC".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::GenTracker;

    #[test]
    fn newer_gen_takes_ownership_and_supersedes_older() {
        let t = GenTracker::default();
        assert!(t.begin(1));
        assert!(!t.is_superseded(1));
        assert!(t.begin(2));
        assert!(t.is_superseded(1));
        assert!(!t.is_superseded(2));
    }

    #[test]
    fn late_older_generate_cannot_hijack_a_newer_one() {
        // The old bug: gen 2 starts, then a delayed gen 1 command lands and
        // unconditionally stored its id, hijacking ownership.
        let t = GenTracker::default();
        assert!(t.begin(2));
        assert!(!t.begin(1), "stale gen must abort early");
        assert!(!t.is_superseded(2), "the newer gen must be undisturbed");
        assert!(t.is_superseded(1));
    }

    #[test]
    fn cancel_aborts_the_in_flight_generation() {
        let t = GenTracker::default();
        assert!(t.begin(3));
        t.cancel_all();
        assert!(t.is_superseded(3));
    }

    #[test]
    fn cancel_cannot_be_lost_to_a_late_begin_of_the_same_gen() {
        // The old bug: cancel stored the sentinel 0, then the (already
        // dispatched) generate stored its id right over it, resurrecting a
        // generation the user had cancelled.
        let t = GenTracker::default();
        assert!(t.begin(4));
        t.cancel_all();
        assert!(!t.begin(4), "a cancelled gen id must not re-take ownership");
        assert!(t.is_superseded(4));
    }

    #[test]
    fn cancel_does_not_poison_future_gen_ids() {
        let t = GenTracker::default();
        assert!(t.begin(5));
        t.cancel_all();
        assert!(t.begin(6), "the next generation must work normally");
        assert!(!t.is_superseded(6));
        assert!(t.is_superseded(5));
    }

    #[test]
    fn cancel_with_nothing_in_flight_is_harmless() {
        let t = GenTracker::default();
        t.cancel_all();
        assert!(t.begin(1));
        assert!(!t.is_superseded(1));
    }
}
