use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::Duration;

use rt_cells::{open, Cell, CellId, LeaseRecord, OpenOptions};

static NEXT: AtomicU64 = AtomicU64::new(0);

#[test]
fn a_grant_survives_reopen_with_its_deadline() {
    let id = unique("lease-reopen");
    let dir = root("lease-reopen");
    let cell = open(id.clone(), OpenOptions::at(&dir)).unwrap();
    let lease = cell.lease("node-a", Duration::from_secs(60)).unwrap();

    let cell = reopen(cell, &id, &dir);
    let owner = cell.owner().unwrap().unwrap();
    assert_eq!((owner.owner.as_str(), owner.epoch), ("node-a", lease.epoch));
    assert_eq!(owner.expires_at, lease.expires_at);
    assert_eq!(cell.epoch(), lease.epoch);
}

#[test]
fn a_renewal_survives_reopen() {
    let id = unique("renew-reopen");
    let dir = root("renew-reopen");
    let cell = open(id.clone(), OpenOptions::at(&dir)).unwrap();
    let lease = cell.lease("node-a", Duration::from_secs(60)).unwrap();
    let renewed = cell
        .renew("node-a", lease.epoch, Duration::from_secs(120))
        .unwrap();

    let cell = reopen(cell, &id, &dir);
    let owner = cell.owner().unwrap().unwrap();
    assert_eq!(owner.epoch, renewed.epoch);
    assert_eq!(owner.expires_at, renewed.expires_at);
    assert_eq!(owner.ttl, Duration::from_secs(120));
}

#[test]
fn a_release_survives_reopen_and_the_epoch_advances() {
    let id = unique("release-reopen");
    let dir = root("release-reopen");
    let cell = open(id.clone(), OpenOptions::at(&dir)).unwrap();
    let lease = cell.lease("node-a", Duration::from_secs(60)).unwrap();
    cell.release("node-a", lease.epoch).unwrap();

    let cell = reopen(cell, &id, &dir);
    assert_eq!(cell.owner().unwrap(), None);
    assert_eq!(cell.epoch(), lease.epoch);
    let next = cell.lease("node-b", Duration::from_secs(60)).unwrap();
    assert_eq!(next.epoch, lease.epoch + 1);
}

#[test]
fn an_expired_lease_reopens_as_free_without_regressing_the_epoch() {
    let id = unique("expiry-reopen");
    let dir = root("expiry-reopen");
    let cell = open(id.clone(), OpenOptions::at(&dir)).unwrap();
    let lease = cell.lease("node-a", Duration::from_millis(5)).unwrap();
    thread::sleep(Duration::from_millis(30));

    let cell = reopen(cell, &id, &dir);
    assert_eq!(cell.owner().unwrap(), None);
    assert_eq!(cell.epoch(), lease.epoch);
    let next = cell.lease("node-b", Duration::from_secs(60)).unwrap();
    assert_eq!(next.epoch, lease.epoch + 1);
}

#[test]
fn the_epoch_never_regresses_across_release_and_reopen() {
    let id = unique("epoch-floor");
    let dir = root("epoch-floor");
    let cell = open(id.clone(), OpenOptions::at(&dir)).unwrap();

    let first = cell.lease("node-a", Duration::from_secs(60)).unwrap();
    cell.release("node-a", first.epoch).unwrap();
    let cell = reopen(cell, &id, &dir);
    let second = cell.lease("node-b", Duration::from_secs(60)).unwrap();
    cell.release("node-b", second.epoch).unwrap();
    let cell = reopen(cell, &id, &dir);
    let third = cell.lease("node-c", Duration::from_secs(60)).unwrap();

    assert_eq!((first.epoch, second.epoch, third.epoch), (1, 2, 3));
}

#[test]
fn stale_owner_and_epoch_are_rejected_after_reopen() {
    let id = unique("stale-reopen");
    let dir = root("stale-reopen");
    let cell = open(id.clone(), OpenOptions::at(&dir)).unwrap();
    let lease = cell.lease("node-a", Duration::from_secs(60)).unwrap();

    let cell = reopen(cell, &id, &dir);
    assert_eq!(
        cell.renew("node-b", lease.epoch, Duration::from_secs(60))
            .unwrap_err()
            .kind(),
        io::ErrorKind::PermissionDenied
    );
    assert_eq!(
        cell.renew("node-a", lease.epoch + 1, Duration::from_secs(60))
            .unwrap_err()
            .kind(),
        io::ErrorKind::PermissionDenied
    );
    assert_eq!(
        cell.release("node-a", lease.epoch + 1).unwrap_err().kind(),
        io::ErrorKind::PermissionDenied
    );
    assert_eq!(
        cell.put_if("node-b", lease.epoch, b"k", b"v")
            .unwrap_err()
            .kind(),
        io::ErrorKind::PermissionDenied
    );
    assert_eq!(
        cell.delete_if("node-a", lease.epoch + 1, b"k")
            .unwrap_err()
            .kind(),
        io::ErrorKind::PermissionDenied
    );
    cell.put_if("node-a", lease.epoch, b"k", b"v").unwrap();
}

#[test]
fn snapshot_and_later_log_records_reconstruct_the_lease() {
    let id = unique("snapshot-lease");
    let dir = root("snapshot-lease");
    let cell = open(id.clone(), OpenOptions::at(&dir)).unwrap();
    let lease = cell.lease("node-a", Duration::from_secs(60)).unwrap();
    cell.put(b"k", b"v").unwrap();
    cell.commit().unwrap();
    cell.snapshot().unwrap();
    let renewed = cell
        .renew("node-a", lease.epoch, Duration::from_secs(120))
        .unwrap();

    let cell = reopen(cell, &id, &dir);
    let owner = cell.owner().unwrap().unwrap();
    assert_eq!(owner.epoch, lease.epoch);
    assert_eq!(owner.expires_at, renewed.expires_at);
    assert_eq!(cell.get(b"k").unwrap(), Some(b"v".to_vec()));
}

#[test]
fn a_release_after_a_snapshot_still_wins_on_replay() {
    let id = unique("snapshot-release");
    let dir = root("snapshot-release");
    let cell = open(id.clone(), OpenOptions::at(&dir)).unwrap();
    let lease = cell.lease("node-a", Duration::from_secs(60)).unwrap();
    cell.snapshot().unwrap();
    cell.release("node-a", lease.epoch).unwrap();

    let cell = reopen(cell, &id, &dir);
    assert_eq!(cell.owner().unwrap(), None);
    assert_eq!(cell.epoch(), lease.epoch);
    assert_eq!(
        cell.lease("node-b", Duration::from_secs(60)).unwrap().epoch,
        lease.epoch + 1
    );
}

#[test]
fn duplicate_lease_records_are_idempotent_and_downgrades_are_rejected() {
    let cell = open(unique("replay-idempotent"), OpenOptions::memory()).unwrap();
    let lease = cell.lease("node-a", Duration::from_secs(60)).unwrap();
    let grant = LeaseRecord::grant(
        "node-a",
        lease.epoch,
        Duration::from_secs(60),
        lease.expires_at,
    );

    cell.apply_lease_record(&grant).unwrap();
    cell.apply_lease_record(&grant).unwrap();
    assert_eq!(cell.owner().unwrap().unwrap().expires_at, lease.expires_at);

    let downgrade = LeaseRecord::grant(
        "node-b",
        lease.epoch - 1,
        Duration::from_secs(60),
        lease.expires_at,
    );
    assert_eq!(
        cell.apply_lease_record(&downgrade).unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );

    let release = LeaseRecord::release("node-a", lease.epoch);
    cell.apply_lease_record(&release).unwrap();
    cell.apply_lease_record(&release).unwrap();
    assert_eq!(cell.owner().unwrap(), None);

    let resurrect = LeaseRecord::grant(
        "node-a",
        lease.epoch,
        Duration::from_secs(60),
        lease.expires_at,
    );
    assert_eq!(
        cell.apply_lease_record(&resurrect).unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
    assert_eq!(
        cell.lease("node-b", Duration::from_secs(60)).unwrap().epoch,
        lease.epoch + 1
    );
}

#[test]
fn a_cell_without_lease_records_opens_and_starts_at_epoch_zero() {
    let id = unique("legacy");
    let dir = root("legacy");
    let cell = open(id.clone(), OpenOptions::at(&dir)).unwrap();
    cell.put(b"k", b"v").unwrap();
    cell.commit().unwrap();
    cell.snapshot().unwrap();

    let cell = reopen(cell, &id, &dir);
    assert_eq!(cell.owner().unwrap(), None);
    assert_eq!(cell.epoch(), 0);
    assert_eq!(cell.get(b"k").unwrap(), Some(b"v".to_vec()));
    assert_eq!(
        cell.lease("node-a", Duration::from_secs(60)).unwrap().epoch,
        1
    );
}

#[test]
fn the_lease_record_encoding_is_versioned_and_deterministic() {
    let record = LeaseRecord::grant("node-a", 7, Duration::from_millis(250), 1_700_000_000_123);
    let encoded = record.encode().unwrap();

    assert_eq!(encoded[0], 1);
    assert_eq!(LeaseRecord::decode(&encoded).unwrap(), record);
    assert_eq!(record.encode().unwrap(), encoded);
    assert!(LeaseRecord::decode(&encoded[..encoded.len() - 1]).is_err());
}

fn reopen(cell: Cell, id: &CellId, dir: &Path) -> Cell {
    cell.evict().unwrap();
    open(id.clone(), OpenOptions::at(dir)).unwrap()
}

fn unique(name: &str) -> CellId {
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    CellId::new("test", format!("{name}-{}-{n}", std::process::id()))
}

fn root(name: &str) -> PathBuf {
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("jsrex-cells-{}-{name}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}
