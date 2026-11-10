//! The process-wide named broadcast bus behind `BroadcastChannel`.
//!
//! A runtime joins once and gets a private [`Inbox`]; posting a payload on a
//! name copies it into every *other* member's inbox. A member drains its inbox on
//! its own tick and hands the arrivals to its local channels. The sender is never
//! delivered to, so `BroadcastChannel`'s "never the sender" rule holds across
//! runtimes. The payload is type-erased and shared (`Arc`), so fan-out to N
//! members is N clones of one `Arc`.

use std::any::Any;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

/// A published message: shared, type-erased, immutable.
pub type Payload = Arc<dyn Any + Send + Sync>;

/// A member's pending arrivals, tagged by the name they were posted on.
pub type Inbox = Arc<Mutex<Vec<(String, Payload)>>>;

/// Identifies one runtime's membership on the bus.
pub type MemberId = u64;

/// The process-wide bus: a set of members, each with its own inbox.
pub struct BroadcastBus {
    members: Vec<(MemberId, Inbox)>,
    next: MemberId,
}

impl BroadcastBus {
    /// An empty bus.
    pub fn new() -> Self {
        Self {
            members: Vec::new(),
            next: 1,
        }
    }

    /// Join: allocate an id and a private inbox for the caller.
    pub fn join(&mut self) -> (MemberId, Inbox) {
        let id = self.next;
        self.next = self.next.wrapping_add(1).max(1);
        let inbox = Arc::new(Mutex::new(Vec::new()));
        self.members.push((id, Arc::clone(&inbox)));
        (id, inbox)
    }

    /// Leave: drop the member's inbox from the bus.
    pub fn leave(&mut self, id: MemberId) {
        self.members.retain(|(member, _)| *member != id);
    }

    /// Publish `payload` on `name` to every member except `from`.
    pub fn post(&self, from: MemberId, name: &str, payload: Payload) {
        for (id, inbox) in &self.members {
            if *id == from {
                continue;
            }
            lock(inbox).push((name.to_string(), Arc::clone(&payload)));
        }
    }
}

impl Default for BroadcastBus {
    fn default() -> Self {
        Self::new()
    }
}

/// Drain every arrival pending in `inbox`.
pub fn take(inbox: &Inbox) -> Vec<(String, Payload)> {
    std::mem::take(&mut *lock(inbox))
}

/// Join the process-wide bus every runtime shares.
pub fn join() -> (MemberId, Inbox) {
    lock(process()).join()
}

/// Leave the process-wide bus.
pub fn leave(id: MemberId) {
    lock(process()).leave(id);
}

/// Publish on the process-wide bus.
pub fn post(from: MemberId, name: &str, payload: Payload) {
    lock(process()).post(from, name, payload);
}

/// The single bus all runtimes of this process share.
fn process() -> &'static Mutex<BroadcastBus> {
    static BUS: OnceLock<Mutex<BroadcastBus>> = OnceLock::new();
    BUS.get_or_init(|| Mutex::new(BroadcastBus::new()))
}

/// Lock a mutex, ignoring a poisoned lock: a panicking holder must not wedge the
/// bus for every other runtime.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn post_reaches_every_member_except_the_sender() {
        let mut bus = BroadcastBus::new();
        let (a, a_inbox) = bus.join();
        let (b, b_inbox) = bus.join();
        let (_c, c_inbox) = bus.join();

        bus.post(a, "news", Arc::new(String::from("hello")));
        assert!(take(&a_inbox).is_empty(), "the sender receives nothing");
        for inbox in [&b_inbox, &c_inbox] {
            let arrivals = take(inbox);
            assert_eq!(arrivals.len(), 1);
            assert_eq!(arrivals[0].0, "news");
            let text = arrivals[0].1.downcast_ref::<String>().map(String::as_str);
            assert_eq!(text, Some("hello"));
        }

        bus.leave(a);
        bus.post(b, "news", Arc::new(1u32));
        assert!(
            take(&a_inbox).is_empty(),
            "a departed member receives nothing"
        );
        assert_eq!(take(&c_inbox).len(), 1, "remaining members still receive");
    }

    #[test]
    fn arrivals_are_tagged_by_name() {
        let mut bus = BroadcastBus::new();
        let (a, _a_inbox) = bus.join();
        let (_b, b_inbox) = bus.join();

        bus.post(a, "one", Arc::new(1u8));
        bus.post(a, "two", Arc::new(2u8));

        let names: Vec<String> = take(&b_inbox).into_iter().map(|(name, _)| name).collect();
        assert_eq!(names, vec!["one".to_string(), "two".to_string()]);
    }
}
