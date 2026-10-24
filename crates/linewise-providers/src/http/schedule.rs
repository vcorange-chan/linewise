//! Process-local transport admission only. Never retries a request or persists state.
use crate::{NotSentCause, ProviderError};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Condvar, Mutex, OnceLock,
    },
    time::{Duration, Instant},
};

pub(super) type Account = (String, String);
#[derive(Clone)]
struct Entry {
    id: u64,
    account: Account,
    limit: u16,
}
#[derive(Default)]
struct State {
    next_id: u64,
    waiting: VecDeque<Entry>,
    running: BTreeMap<u64, Entry>,
    cooldown: BTreeMap<Account, (Instant, Duration)>,
}
#[derive(Default)]
pub(super) struct Schedule {
    state: Mutex<State>,
    changed: Condvar,
}
pub(super) fn shared() -> Arc<Schedule> {
    static SHARED: OnceLock<Arc<Schedule>> = OnceLock::new();
    SHARED.get_or_init(|| Arc::new(Schedule::default())).clone()
}
fn cancelled_before_send() -> ProviderError {
    ProviderError::NotSent {
        cause: NotSentCause::TransportBeforeSend {
            detail: "provider request cancelled while waiting; request was not sent".into(),
        },
    }
}
impl State {
    fn remaining(&self, account: &Account) -> Duration {
        self.cooldown
            .get(account)
            .map(|(start, duration)| duration.saturating_sub(start.elapsed()))
            .unwrap_or_default()
    }
    fn ready(&self, entry: &Entry) -> bool {
        if self.running.len() >= 4 || !self.remaining(&entry.account).is_zero() {
            return false;
        }
        if self
            .waiting
            .iter()
            .take_while(|other| other.id != entry.id)
            .any(|other| other.account == entry.account)
        {
            return false;
        }
        let same_account = |other: &&Entry| other.account == entry.account;
        let limit = self
            .waiting
            .iter()
            .chain(self.running.values())
            .filter(same_account)
            .map(|other| other.limit)
            .min()
            .unwrap_or(entry.limit);
        self.running.values().filter(same_account).count() < usize::from(limit)
    }
}
impl Schedule {
    pub(super) fn acquire(
        self: &Arc<Self>,
        account: Account,
        limit: u16,
        cancelled: &AtomicBool,
    ) -> Result<Permit, ProviderError> {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        let id = state.next_id;
        state.next_id += 1;
        state.waiting.push_back(Entry {
            id,
            account: account.clone(),
            limit,
        });
        loop {
            let index = state
                .waiting
                .iter()
                .position(|entry| entry.id == id)
                .expect("queued admission exists");
            if cancelled.load(Ordering::Acquire) {
                state.waiting.remove(index);
                self.changed.notify_all();
                return Err(cancelled_before_send());
            }
            if state.ready(&state.waiting[index]) {
                let entry = state
                    .waiting
                    .remove(index)
                    .expect("queued admission exists");
                state.running.insert(id, entry);
                self.changed.notify_all();
                return Ok(Permit {
                    schedule: self.clone(),
                    id,
                    account,
                });
            }
            // The existing task token has no wake callback. Poll only while queued;
            // an in-flight HTTP result retains its existing terminal/unknown semantics.
            state = self
                .changed
                .wait_timeout(state, Duration::from_millis(25))
                .unwrap_or_else(|error| error.into_inner())
                .0;
        }
    }
}
pub(super) struct Permit {
    schedule: Arc<Schedule>,
    id: u64,
    account: Account,
}
impl Permit {
    pub(super) fn rate_limited(&self, retry_after_ms: Option<u64>) {
        let duration = Duration::from_millis(retry_after_ms.unwrap_or(1000));
        let mut state = self
            .schedule
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if duration > state.remaining(&self.account) {
            state
                .cooldown
                .insert(self.account.clone(), (Instant::now(), duration));
        }
        self.schedule.changed.notify_all();
    }
}
impl Drop for Permit {
    fn drop(&mut self) {
        let mut state = self
            .schedule
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        state.running.remove(&self.id);
        state
            .cooldown
            .retain(|_, (start, duration)| start.elapsed() < *duration);
        self.schedule.changed.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::mpsc, thread};
    fn account(name: &str) -> Account {
        (name.into(), "credential-ref".into())
    }
    fn queued(gate: &Schedule, count: usize) {
        let start = Instant::now();
        while gate.state.lock().unwrap().waiting.len() != count {
            assert!(
                start.elapsed() < Duration::from_secs(2),
                "admission was not queued"
            );
            thread::sleep(Duration::from_millis(1));
        }
    }
    #[test]
    fn account_fifo_uses_lowest_pending_limit_and_releases_it_after_exit() {
        let gate = Arc::new(Schedule::default());
        let first = gate
            .acquire(account("same"), 4, &AtomicBool::new(false))
            .unwrap();
        let (started, received) = mpsc::channel();
        let (release, released) = mpsc::channel();
        let second_gate = gate.clone();
        let second_started = started.clone();
        let second = thread::spawn(move || {
            let _permit = second_gate
                .acquire(account("same"), 1, &AtomicBool::new(false))
                .unwrap();
            second_started.send(2).unwrap();
            released.recv().unwrap();
        });
        queued(&gate, 1);
        let third_gate = gate.clone();
        let third = thread::spawn(move || {
            let _permit = third_gate
                .acquire(account("same"), 4, &AtomicBool::new(false))
                .unwrap();
            started.send(3).unwrap();
        });
        queued(&gate, 2);
        assert!(received.try_recv().is_err());
        drop(first);
        assert_eq!(received.recv_timeout(Duration::from_secs(2)).unwrap(), 2);
        assert!(received.try_recv().is_err());
        release.send(()).unwrap();
        assert_eq!(received.recv_timeout(Duration::from_secs(2)).unwrap(), 3);
        second.join().unwrap();
        third.join().unwrap();
        let permits: Vec<_> = (0..4)
            .map(|_| {
                gate.acquire(account("same"), 4, &AtomicBool::new(false))
                    .unwrap()
            })
            .collect();
        assert_eq!(permits.len(), 4); // Earlier limit one was not learned permanently.
    }
    #[test]
    fn cooling_account_holds_no_network_slot_and_cancellation_removes_waiter() {
        let gate = Arc::new(Schedule::default());
        let permit = gate
            .acquire(account("cooling"), 1, &AtomicBool::new(false))
            .unwrap();
        permit.rate_limited(None);
        assert!(
            gate.state.lock().unwrap().remaining(&account("cooling")) > Duration::from_millis(900)
        );
        drop(permit);
        let token = Arc::new(AtomicBool::new(false));
        let waiting_gate = gate.clone();
        let waiting_token = token.clone();
        let waiter =
            thread::spawn(move || waiting_gate.acquire(account("cooling"), 1, &waiting_token));
        queued(&gate, 1);
        let others: Vec<_> = (0..4)
            .map(|n| {
                gate.acquire(account(&format!("other-{n}")), 4, &AtomicBool::new(false))
                    .unwrap()
            })
            .collect();
        assert_eq!(gate.state.lock().unwrap().running.len(), 4);
        token.store(true, Ordering::Release);
        assert!(matches!(
            waiter.join().unwrap(),
            Err(ProviderError::NotSent { .. })
        ));
        queued(&gate, 0);
        drop(others);
        assert!(gate.state.lock().unwrap().running.is_empty());
    }
    #[test]
    fn global_network_limit_queues_instead_of_rejecting_and_cancellation_leaks_no_slot() {
        let gate = Arc::new(Schedule::default());
        let mut permits: Vec<_> = (0..4)
            .map(|n| {
                gate.acquire(account(&format!("account-{n}")), 4, &AtomicBool::new(false))
                    .unwrap()
            })
            .collect();
        let pending = gate.clone();
        let (tx, rx) = mpsc::channel();
        let worker = thread::spawn(move || {
            let _permit = pending
                .acquire(account("fifth"), 4, &AtomicBool::new(false))
                .unwrap();
            tx.send(()).unwrap();
        });
        queued(&gate, 1);
        assert!(rx.try_recv().is_err());
        permits.pop();
        rx.recv_timeout(Duration::from_secs(2)).unwrap();
        worker.join().unwrap();
        drop(permits);
        assert!(gate.state.lock().unwrap().running.is_empty());
    }
    #[test]
    fn explicit_retry_after_is_not_shortened_by_a_later_rate_limit() {
        let gate = Arc::new(Schedule::default());
        let permit = gate
            .acquire(account("same"), 4, &AtomicBool::new(false))
            .unwrap();
        permit.rate_limited(Some(2500));
        permit.rate_limited(None);
        assert!(
            gate.state.lock().unwrap().remaining(&account("same")) > Duration::from_millis(2400)
        );
        let begin = Instant::now();
        permit.rate_limited(Some(u64::MAX)); // No Instant overflow or wrapping deadline.
        assert!(gate.state.lock().unwrap().remaining(&account("same")) > Duration::from_secs(3600));
        assert!(begin.elapsed() < Duration::from_secs(1));
    }
}
