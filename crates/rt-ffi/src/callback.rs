//! Callbacks — C-callable function pointers that report into a queue.
//!
//! A library that takes a callback wants a real function address. But JS cannot
//! receive a call from inside a native call: the engine borrows `OpState` for the
//! whole body of an op, so a nested op from a JS handler would panic on the
//! already-borrowed cell, and V8 cannot be driven re-entrantly from a plain
//! `extern "C"` trampoline. So a callback **records** its arguments and the
//! engine delivers them from `Ffi::drain_callbacks` when the caller next drains —
//! the same tick, right after the native call returns.
//!
//! # The pool, and why there is one
//!
//! A function pointer carries no identity beyond its address, and this crate
//! deliberately carries no `libffi`: closures would be a new dependency and a new
//! `unsafe` surface. Instead there is a fixed pool of distinct trampolines. The
//! address *is* the callback id, and the signature registered for that slot says
//! how to read its arguments.
//!
//! Every trampoline takes the same eight machine-word slots, because on the
//! x86-64 System V and AArch64 AAPCS64 ABIs an `int`, a `long` and a pointer all
//! travel in general-purpose registers or in stack slots of one word. A callee
//! may therefore declare more slots than the caller passes: the extra registers
//! and stack words exist, and are ignored here because the registered signature
//! names the arity.
//!
//! # What a callback cannot do
//!
//! Return a value. The C caller reads the return register immediately, and there
//! is no JS to ask yet; the trampoline returns 0. Use a callback for listeners
//! and notifications, not for comparators like `qsort`.

use std::cell::RefCell;
use std::ffi::c_void;

use crate::error::Error;
use crate::signature::Signature;

/// How many callbacks may be live at once.
pub const POOL: usize = 16;

/// How many machine-word arguments a callback may take.
pub const SLOTS: usize = 8;

/// How many recorded calls are buffered before the oldest is dropped.
const QUEUE_LIMIT: usize = 4096;

type Slot = u64;
type Trampoline = extern "C" fn(Slot, Slot, Slot, Slot, Slot, Slot, Slot, Slot) -> Slot;

/// Identifies one trampoline in the pool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CallbackId(u32);

impl CallbackId {
    /// The pool index, always `<` [`POOL`].
    pub const fn index(self) -> usize {
        self.0 as usize
    }

    /// The id as a number, for table keys.
    pub const fn raw(self) -> u32 {
        self.0
    }
}

/// One recorded invocation.
#[derive(Debug, Clone)]
pub struct Call {
    /// Which callback was called.
    pub id: CallbackId,
    /// The argument slots, truncated to the registered arity.
    pub slots: Vec<Slot>,
}

struct Entry {
    signature: Signature,
}

thread_local! {
    static ENTRIES: RefCell<Vec<Option<Entry>>> = const { RefCell::new(Vec::new()) };
    static QUEUE: RefCell<Vec<Call>> = const { RefCell::new(Vec::new()) };
}

macro_rules! trampoline {
    ($name:ident, $index:expr) => {
        extern "C" fn $name(
            a: Slot,
            b: Slot,
            c: Slot,
            d: Slot,
            e: Slot,
            f: Slot,
            g: Slot,
            h: Slot,
        ) -> Slot {
            record($index, [a, b, c, d, e, f, g, h]);
            0
        }
    };
}

trampoline!(trampoline_0, 0);
trampoline!(trampoline_1, 1);
trampoline!(trampoline_2, 2);
trampoline!(trampoline_3, 3);
trampoline!(trampoline_4, 4);
trampoline!(trampoline_5, 5);
trampoline!(trampoline_6, 6);
trampoline!(trampoline_7, 7);
trampoline!(trampoline_8, 8);
trampoline!(trampoline_9, 9);
trampoline!(trampoline_10, 10);
trampoline!(trampoline_11, 11);
trampoline!(trampoline_12, 12);
trampoline!(trampoline_13, 13);
trampoline!(trampoline_14, 14);
trampoline!(trampoline_15, 15);

const TRAMPOLINES: [Trampoline; POOL] = [
    trampoline_0,
    trampoline_1,
    trampoline_2,
    trampoline_3,
    trampoline_4,
    trampoline_5,
    trampoline_6,
    trampoline_7,
    trampoline_8,
    trampoline_9,
    trampoline_10,
    trampoline_11,
    trampoline_12,
    trampoline_13,
    trampoline_14,
    trampoline_15,
];

fn record(index: usize, slots: [Slot; SLOTS]) {
    let arity = ENTRIES.with(|entries| {
        entries
            .borrow()
            .get(index)
            .and_then(|entry| entry.as_ref())
            .map(|entry| entry.signature.arity().min(SLOTS))
    });
    let Some(arity) = arity else {
        return;
    };
    QUEUE.with(|queue| {
        let mut queue = queue.borrow_mut();
        if queue.len() >= QUEUE_LIMIT {
            queue.remove(0);
        }
        queue.push(Call {
            id: CallbackId(index as u32),
            slots: slots[..arity].to_vec(),
        });
    });
}

/// Claim a pool slot for `signature`.
pub fn register(signature: Signature) -> Result<CallbackId, Error> {
    if signature.arity() > SLOTS {
        return Err(Error::BadSignature {
            signature: signature.to_string(),
            reason: "a callback takes at most 8 arguments",
        });
    }
    ENTRIES.with(|entries| {
        let mut entries = entries.borrow_mut();
        while entries.len() < POOL {
            entries.push(None);
        }
        let slot = entries
            .iter()
            .position(Option::is_none)
            .ok_or(Error::Exhausted { what: "callback" })?;
        entries[slot] = Some(Entry { signature });
        Ok(CallbackId(slot as u32))
    })
}

/// Release a pool slot; a call already in the queue is still delivered.
pub fn release(id: CallbackId) -> bool {
    ENTRIES.with(|entries| {
        let mut entries = entries.borrow_mut();
        let slot = entries.get_mut(id.index());
        match slot {
            Some(entry) if entry.is_some() => {
                *entry = None;
                true
            }
            _ => false,
        }
    })
}

/// The address to hand to C as a function pointer.
pub fn address(id: CallbackId) -> *mut c_void {
    TRAMPOLINES[id.index()] as *const () as *mut c_void
}

/// The signature registered for a slot, if it is live.
pub fn signature(id: CallbackId) -> Option<Signature> {
    ENTRIES.with(|entries| {
        entries
            .borrow()
            .get(id.index())
            .and_then(|entry| entry.as_ref())
            .map(|entry| entry.signature.clone())
    })
}

/// Take every recorded call, oldest first.
pub fn drain() -> Vec<Call> {
    QUEUE.with(|queue| std::mem::take(&mut *queue.borrow_mut()))
}

/// The id an address names, when the address is one of ours.
pub fn id_of(address: *mut c_void) -> Option<CallbackId> {
    TRAMPOLINES
        .iter()
        .position(|trampoline| *trampoline as *const () as *mut c_void == address)
        .map(|index| CallbackId(index as u32))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::signature::CType;

    #[test]
    fn a_trampoline_records_its_arguments() {
        let signature = Signature::new(CType::Void, [CType::Ptr, CType::I32]).expect("signature");
        let id = register(signature).expect("slot");
        let call: Trampoline = unsafe { std::mem::transmute(address(id)) };
        let _ = call(0x1234, 7, 0, 0, 0, 0, 0, 0);
        let calls = drain();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].id, id);
        assert_eq!(calls[0].slots, vec![0x1234, 7]);
        assert!(release(id));
    }

    #[test]
    fn a_released_callback_records_nothing() {
        let signature = Signature::new(CType::Void, [CType::I32]).expect("signature");
        let id = register(signature).expect("slot");
        assert!(release(id));
        let call: Trampoline = unsafe { std::mem::transmute(address(id)) };
        let _ = call(1, 0, 0, 0, 0, 0, 0, 0);
        assert!(drain().is_empty());
    }

    #[test]
    fn addresses_are_unique_and_identify_their_slot() {
        let signature = Signature::new(CType::Void, []).expect("signature");
        let first = register(signature.clone()).expect("slot");
        let second = register(signature).expect("slot");
        assert_ne!(address(first), address(second));
        assert_eq!(id_of(address(first)), Some(first));
        assert_eq!(id_of(address(second)), Some(second));
        release(first);
        release(second);
    }

    #[test]
    fn too_many_arguments_is_rejected() {
        let signature = Signature::new(CType::Void, [CType::I32; 9]).expect("signature");
        assert!(register(signature).is_err());
    }
}
