use std::io;
use std::thread;
use std::time::Duration;

use super::unique;
use crate::open;
use crate::options::OpenOptions;

const TTL: Duration = Duration::from_millis(1);

#[test]
fn acquire_renew_and_release_fence_the_owner() {
    let cell = open(unique("lease"), OpenOptions::memory()).unwrap();
    let lease = cell.lease("node-a", Duration::from_secs(5)).unwrap();
    assert_eq!((lease.owner.as_str(), lease.epoch), ("node-a", 1));
    assert_eq!(cell.epoch(), 1);
    let observed = cell.owner().unwrap().unwrap();
    assert_eq!((observed.owner.as_str(), observed.epoch), ("node-a", 1));

    let renewed = cell
        .renew("node-a", lease.epoch, Duration::from_secs(10))
        .unwrap();
    assert_eq!(renewed.epoch, lease.epoch);

    cell.release("node-a", lease.epoch).unwrap();
    assert_eq!(cell.owner().unwrap(), None);
    assert_eq!(cell.epoch(), 1);
}

#[test]
fn a_live_lease_rejects_another_owner() {
    let cell = open(unique("held"), OpenOptions::memory()).unwrap();
    cell.lease("node-a", Duration::from_secs(5)).unwrap();

    let error = cell.lease("node-b", Duration::from_secs(5)).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
    let error = cell.renew("node-b", 1, Duration::from_secs(5)).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
}

#[test]
fn ownership_change_increments_the_epoch() {
    let cell = open(unique("epoch"), OpenOptions::memory()).unwrap();
    let first = cell.lease("node-a", Duration::from_secs(5)).unwrap();
    cell.release("node-a", first.epoch).unwrap();
    let second = cell.lease("node-b", Duration::from_secs(5)).unwrap();

    assert_eq!((first.epoch, second.epoch), (1, 2));
    assert!(second.epoch > first.epoch);
    assert_eq!(cell.owner().unwrap().map(|lease| lease.epoch), Some(2));
}

#[test]
fn an_expired_lease_is_free_and_the_takeover_bumps_the_epoch() {
    let cell = open(unique("expiry"), OpenOptions::memory()).unwrap();
    let first = cell.lease("node-a", TTL).unwrap();
    thread::sleep(Duration::from_millis(20));

    assert_eq!(cell.owner().unwrap(), None);
    let error = cell.renew("node-a", first.epoch, TTL).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);

    let second = cell.lease("node-b", Duration::from_secs(5)).unwrap();
    assert_eq!(second.epoch, first.epoch + 1);
}

#[test]
fn stale_owner_and_epoch_are_rejected() {
    let cell = open(unique("stale"), OpenOptions::memory()).unwrap();
    let lease = cell.lease("node-a", Duration::from_secs(5)).unwrap();

    assert_eq!(
        cell.renew("node-b", lease.epoch, Duration::from_secs(5))
            .unwrap_err()
            .kind(),
        io::ErrorKind::PermissionDenied
    );
    assert_eq!(
        cell.renew("node-a", lease.epoch + 1, Duration::from_secs(5))
            .unwrap_err()
            .kind(),
        io::ErrorKind::PermissionDenied
    );
    assert_eq!(
        cell.release("node-a", lease.epoch + 1).unwrap_err().kind(),
        io::ErrorKind::PermissionDenied
    );
}

#[test]
fn conditional_writes_follow_the_current_lease() {
    let cell = open(unique("conditional"), OpenOptions::memory()).unwrap();
    let lease = cell.lease("node-a", Duration::from_secs(5)).unwrap();
    cell.put_if("node-a", lease.epoch, b"k", b"v").unwrap();
    assert_eq!(cell.get(b"k").unwrap(), Some(b"v".to_vec()));

    assert_eq!(
        cell.put_if("node-b", lease.epoch, b"k", b"x")
            .unwrap_err()
            .kind(),
        io::ErrorKind::PermissionDenied
    );
    assert_eq!(
        cell.put_if("node-a", lease.epoch + 1, b"k", b"x")
            .unwrap_err()
            .kind(),
        io::ErrorKind::PermissionDenied
    );
    assert_eq!(
        cell.delete_if("node-b", lease.epoch, b"k")
            .unwrap_err()
            .kind(),
        io::ErrorKind::PermissionDenied
    );

    cell.delete_if("node-a", lease.epoch, b"k").unwrap();
    assert_eq!(cell.get(b"k").unwrap(), None);
}

#[test]
fn invalid_requests_are_values() {
    let cell = open(unique("invalid-lease"), OpenOptions::memory()).unwrap();
    assert_eq!(
        cell.lease("", Duration::from_secs(1)).unwrap_err().kind(),
        io::ErrorKind::InvalidInput
    );
    assert_eq!(
        cell.lease("node-a", Duration::ZERO).unwrap_err().kind(),
        io::ErrorKind::InvalidInput
    );
}
