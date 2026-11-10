use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use dnsrex::cell::{self, SyncConfig};
use dnsrex::control::client;
use dnsrex::server::Shared;
use dnsrex::zone::Db;

const DATA: &str = "\
. example.com:ns1.example.com:hostmaster.example.com:1:3600:600:86400:60
& example.com:ns1.example.com
= ns1.example.com:192.0.2.53
= www.example.com:192.0.2.80
";

fn unique(name: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!("dnsrex-{name}-{}-{nanos}", std::process::id()))
}

fn free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

#[tokio::test]
async fn remote_publish_fans_out_to_a_second_cell() {
    let primary_root = unique("remote-primary");
    let secondary_root = unique("remote-secondary");
    std::fs::create_dir_all(&primary_root).unwrap();
    std::fs::create_dir_all(&secondary_root).unwrap();

    let primary = cell::open(&primary_root, "dns", "remote-primary").unwrap();
    let secondary = cell::open(&secondary_root, "dns", "remote-secondary").unwrap();
    let primary_shared = Arc::new(Shared::new(Db::empty()));
    let secondary_shared = Arc::new(Shared::new(Db::empty()));
    let primary_port = free_port();
    let secondary_port = free_port();
    let token = "test-token".to_string();

    cell::spawn(
        secondary.clone(),
        Arc::clone(&secondary_shared),
        SyncConfig {
            peers: Vec::new(),
            token: Some(token.clone()),
            accept: Some(format!("127.0.0.1:{secondary_port}").parse().unwrap()),
        },
    )
    .unwrap();
    cell::spawn(
        primary.clone(),
        Arc::clone(&primary_shared),
        SyncConfig {
            peers: vec![format!("127.0.0.1:{secondary_port}")],
            token: Some(token.clone()),
            accept: Some(format!("127.0.0.1:{primary_port}").parse().unwrap()),
        },
    )
    .unwrap();

    tokio::time::sleep(Duration::from_millis(200)).await;
    let ack = client::publish(
        &format!("127.0.0.1:{primary_port}"),
        Some(&token),
        0,
        "test-remote",
        DATA,
    )
    .await
    .unwrap();
    assert!(ack.seq > 0);

    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while std::time::Instant::now() < deadline {
        if secondary.seq() >= primary.seq()
            && secondary_shared.serving_seq.load(std::sync::atomic::Ordering::SeqCst) > 0
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(secondary.seq() >= primary.seq());
    assert!(primary_shared
        .serving_seq
        .load(std::sync::atomic::Ordering::SeqCst)
        >= 1);
    let bytes = secondary.get(cell::KEY).unwrap().unwrap();
    let db = cell::load(&bytes).unwrap();
    let answer = db.lookup(
        &dnsrex::name::Name::from_text("www.example.com").unwrap(),
        dnsrex::record::A,
    );
    assert_eq!(answer.answers.len(), 1);

    primary_shared.stop();
    secondary_shared.stop();
    let _ = std::fs::remove_dir_all(primary_root);
    let _ = std::fs::remove_dir_all(secondary_root);
}

#[tokio::test]
async fn publish_then_push_reaches_a_second_cell() {
    let primary_root = unique("primary");
    let secondary_root = unique("secondary");
    std::fs::create_dir_all(&primary_root).unwrap();
    std::fs::create_dir_all(&secondary_root).unwrap();

    let published = cell::publish(
        &primary_root,
        "dns",
        "primary",
        DATA,
        "test-publisher",
    )
    .unwrap();
    assert!(published.seq > 0);

    let primary = cell::open(&primary_root, "dns", "primary").unwrap();
    let secondary = cell::open(&secondary_root, "dns", "secondary").unwrap();
    let primary_shared = Arc::new(Shared::new(Db::empty()));
    let secondary_shared = Arc::new(Shared::new(Db::empty()));
    let port = free_port();
    let addr = format!("127.0.0.1:{port}").parse().unwrap();
    let token = "test-token".to_string();

    cell::spawn(
        secondary.clone(),
        Arc::clone(&secondary_shared),
        SyncConfig {
            peers: Vec::new(),
            token: Some(token.clone()),
            accept: Some(addr),
        },
    )
    .unwrap();
    cell::spawn(
        primary.clone(),
        Arc::clone(&primary_shared),
        SyncConfig {
            peers: vec![format!("127.0.0.1:{port}")],
            token: Some(token),
            accept: None,
        },
    )
    .unwrap();

    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while std::time::Instant::now() < deadline {
        if secondary.seq() >= primary.seq()
            && secondary_shared.serving_seq.load(std::sync::atomic::Ordering::SeqCst) > 0
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    assert!(secondary.seq() >= primary.seq());
    assert!(secondary_shared
        .serving_seq
        .load(std::sync::atomic::Ordering::SeqCst)
        > 0);
    let bytes = secondary.get(cell::KEY).unwrap().unwrap();
    let db = cell::load(&bytes).unwrap();
    let answer = db.lookup(
        &dnsrex::name::Name::from_text("www.example.com").unwrap(),
        dnsrex::record::A,
    );
    assert_eq!(answer.answers.len(), 1);

    primary_shared.stop();
    secondary_shared.stop();
    let _ = std::fs::remove_dir_all(primary_root);
    let _ = std::fs::remove_dir_all(secondary_root);
}
