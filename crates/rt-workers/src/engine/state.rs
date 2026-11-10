//! The extension's construction config and the `op_worker_*` op state.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};

use rt_core::{Assets, ImportMap};
use rt_signals::CellId;

use crate::bus::{Inbox, MemberId};
use crate::host::WorkerHost;
use crate::Message;

use super::port::WorkerPort;

/// Construction-time configuration for the extension.
///
/// The parent runtime uses [`WorkerInner::parent`] (no port); a worker runtime
/// uses [`WorkerInner::worker`] with the channels its body received.
pub struct WorkerInner {
    root: PathBuf,
    port: Option<WorkerPort>,
    import_map: Option<ImportMap>,
    assets: Assets,
}

impl WorkerInner {
    /// Parent-side configuration: workers are spawned from `root`, and the
    /// `op_worker_*` parent ops are live. There is no `parentPort`.
    pub fn parent(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            port: None,
            import_map: None,
            assets: Assets::EMPTY,
        }
    }

    /// Worker-side configuration: the runtime's `op_worker_post_to_parent`/
    /// `op_worker_post_to_parent` op is wired to `outbound`. A
    /// worker may still spawn nested workers, so the host side is present too.
    pub fn worker(
        root: impl Into<PathBuf>,
        inbound: Receiver<Message>,
        outbound: Sender<Message>,
    ) -> Self {
        Self {
            root: root.into(),
            port: Some(WorkerPort { inbound, outbound }),
            import_map: None,
            assets: Assets::EMPTY,
        }
    }

    /// Give this runtime's workers the same embedded sources it resolves through.
    pub fn assets(mut self, assets: Assets) -> Self {
        self.assets = assets;
        self
    }

    /// Give this runtime's workers the same map this runtime resolves through.
    pub fn import_map(mut self, map: ImportMap) -> Self {
        self.import_map = Some(map);
        self
    }
}

/// This runtime's membership on the process-wide broadcast bus: the id that
/// identifies the sender, and the inbox its channels drain each tick.
pub(crate) struct BroadcastMember {
    pub(crate) id: MemberId,
    pub(crate) inbox: Inbox,
}

/// The `op_worker_*` state put into the runtime's [`OpState`](deno_core::OpState).
///
/// One per runtime. On the parent the [`WorkerHost`] owns the live workers; on a
/// worker the `port` serves `parentPort` (and the host is simply empty). The
/// `broadcast` membership exists while this runtime has at least one
/// `BroadcastChannel` open.
pub(crate) struct Workers {
    pub(crate) host: WorkerHost,
    pub(crate) root: PathBuf,
    pub(crate) import_map: Option<ImportMap>,
    pub(crate) assets: Assets,
    pub(crate) port: Option<WorkerPort>,
    pub(crate) port_cell: Option<CellId>,
    pub(crate) broadcast: Option<BroadcastMember>,
}

impl Workers {
    pub(crate) fn new(inner: WorkerInner) -> Self {
        Self {
            host: WorkerHost::new(),
            root: inner.root,
            import_map: inner.import_map,
            assets: inner.assets,
            port: inner.port,
            port_cell: None,
            broadcast: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parent_inner_has_no_port() {
        let inner = WorkerInner::parent("/repo");
        assert!(inner.port.is_none());
        assert_eq!(inner.root, PathBuf::from("/repo"));
    }
}
