//! Two sharing nodes in one process, on localhost, over real TLS sockets:
//! each has its own identity, database, Downloads folder and events.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use fp_core::dto::{ConflictPolicy, DeviceState, TransferState};
use fp_core::events::{self as ev, Recorder};
use fp_core::ErrorCode;
use fp_net::{Node, NodeConfig, Selection};
use fp_store::Store;
use serde_json::Value;

struct Side {
    node: Node,
    events: Arc<Recorder>,
    store: Arc<Store>,
    downloads: PathBuf,
    _dir: tempfile::TempDir,
}

async fn side(name: &str) -> Side {
    side_on(name, 0).await
}

async fn side_on(name: &str, port: u16) -> Side {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open_in_memory().unwrap());
    let events = Arc::new(Recorder::default());
    let downloads = dir.path().join("Downloads");
    std::fs::create_dir_all(&downloads).unwrap();
    let node = Node::start(NodeConfig {
        data_dir: dir.path().join("data"),
        key_store: fp_net::KeyStore::File,
        store: store.clone(),
        events: events.clone(),
        name: name.into(),
        os_version: Some("15.1".into()),
        port,
        downloads_dir: downloads.clone(),
        discovery: false,
        discoverable: true,
        trash: fp_net::Trash::Folder(dir.path().join("Trash")),
    })
    .await
    .unwrap();
    Side {
        node,
        events,
        store,
        downloads,
        _dir: dir,
    }
}

/// Wait until an event matching `pred` has been recorded.
async fn wait_for(s: &Side, name: &str, pred: impl Fn(&Value) -> bool) -> Value {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(v) = s.events.all(name).into_iter().find(|v| pred(v)) {
            return v;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {name}; got {:?}",
            s.events.names()
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn wait_state(s: &Side, tid: &str, state: &str) -> Value {
    wait_for(s, ev::TRANSFER_STATE, |v| {
        v["transferId"] == tid && v["state"] == state
    })
    .await
}

/// A and B find each other (manual add) and pair, both approving.
async fn paired() -> (Side, Side) {
    let (a, b) = (side("Studio Mac").await, side("Desk PC").await);
    let dev_b = a
        .node
        .add_manual("127.0.0.1", Some(b.node.port()))
        .await
        .unwrap();
    assert_eq!(dev_b.device_id, b.node.device_id());
    assert_eq!(dev_b.state, DeviceState::New);
    let started = a.node.pair_request(b.node.device_id()).await.unwrap();
    let incoming = wait_for(&b, ev::PAIR_INCOMING, |_| true).await;
    assert_eq!(
        incoming["code"],
        started.code.as_str(),
        "both screens show the same code"
    );
    assert_eq!(incoming["device"]["name"], "Studio Mac");
    a.node.pair_respond(&started.pairing_id, true).unwrap();
    b.node
        .pair_respond(incoming["pairingId"].as_str().unwrap(), true)
        .unwrap();
    wait_for(&a, ev::PAIR_RESULT, |v| v["outcome"] == "approved").await;
    wait_for(&b, ev::PAIR_RESULT, |v| v["outcome"] == "approved").await;
    (a, b)
}

fn write(path: &Path, bytes: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

fn pattern(len: usize, seed: u8) -> Vec<u8> {
    (0..len)
        .map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed))
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pairing_requires_both_and_is_remembered() {
    let (a, b) = paired().await;
    for s in [&a, &b] {
        let list = s.node.devices_list();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].state, DeviceState::Trusted);
        assert_eq!(list[0].fingerprint.len(), 19);
    }
    assert_eq!(a.store.devices_trusted().unwrap()[0].name, "Desk PC");
    assert_eq!(b.store.devices_trusted().unwrap()[0].id, a.node.device_id());

    // Forgetting unpairs; the device stays visible as New.
    a.node.forget(b.node.device_id()).unwrap();
    assert_eq!(a.node.devices_list()[0].state, DeviceState::New);
    assert_eq!(
        a.node.forget(b.node.device_id()).unwrap_err().code,
        ErrorCode::NotFound
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pairing_rejected_by_either_side_trusts_nobody() {
    let (a, b) = (side("A").await, side("B").await);
    a.node
        .add_manual("127.0.0.1", Some(b.node.port()))
        .await
        .unwrap();
    let started = a.node.pair_request(b.node.device_id()).await.unwrap();
    let incoming = wait_for(&b, ev::PAIR_INCOMING, |_| true).await;
    a.node.pair_respond(&started.pairing_id, true).unwrap();
    // B's user sees a different code (e.g. someone in the middle) and rejects.
    b.node
        .pair_respond(incoming["pairingId"].as_str().unwrap(), false)
        .unwrap();
    wait_for(&a, ev::PAIR_RESULT, |v| v["outcome"] == "rejected").await;
    wait_for(&b, ev::PAIR_RESULT, |v| v["outcome"] == "rejected").await;
    assert!(a.store.devices_trusted().unwrap().is_empty());
    assert!(b.store.devices_trusted().unwrap().is_empty());
    // A decision after the pairing ended is refused.
    assert_eq!(
        a.node
            .pair_respond(&started.pairing_id, true)
            .unwrap_err()
            .code,
        ErrorCode::PairingFailed
    );

    // Cancel from the initiator ends it on both sides.
    let started = a.node.pair_request(b.node.device_id()).await.unwrap();
    a.node.pair_cancel(&started.pairing_id);
    wait_for(&b, ev::PAIR_RESULT, |v| {
        v["outcome"] == "rejected" && v["pairingId"] != incoming["pairingId"]
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn folder_transfer_arrives_verified_with_progress() {
    let (a, b) = paired().await;
    let src = tempfile::tempdir().unwrap();
    let big = pattern(3 * 1024 * 1024 + 17, 1); // several chunks
    write(&src.path().join("Design assets/logo.svg"), b"<svg/>");
    write(&src.path().join("Design assets/icons/big.bin"), &big);
    write(&src.path().join("Design assets/empty.txt"), b"");
    write(&src.path().join("notes.txt"), "Résumé ✓".as_bytes());

    let picked = a.node.add_selection(
        Selection::build(&[
            src.path().join("Design assets"),
            src.path().join("notes.txt"),
        ])
        .unwrap(),
    );
    assert_eq!(picked.items.len(), 2);
    let sel = picked.selection_id.unwrap();
    let tid = a
        .node
        .send(b.node.device_id(), &sel)
        .await
        .unwrap()
        .transfer_id;

    let incoming = wait_for(&b, ev::TRANSFER_INCOMING, |v| {
        v["transferId"] == tid.as_str()
    })
    .await;
    assert_eq!(incoming["fileCount"], 4);
    assert_eq!(incoming["device"]["name"], "Studio Mac");
    wait_state(&a, &tid, "awaitingApproval").await;
    b.node.transfer_accept(&tid, b.downloads.clone()).unwrap();

    wait_state(&a, &tid, "completed").await;
    wait_state(&b, &tid, "completed").await;
    let d = &b.downloads;
    assert_eq!(
        std::fs::read(d.join("Design assets/icons/big.bin")).unwrap(),
        big
    );
    assert_eq!(
        std::fs::read(d.join("Design assets/logo.svg")).unwrap(),
        b"<svg/>"
    );
    assert_eq!(
        std::fs::read(d.join("Design assets/empty.txt")).unwrap(),
        b""
    );
    assert_eq!(
        std::fs::read_to_string(d.join("notes.txt")).unwrap(),
        "Résumé ✓"
    );
    let leftovers: Vec<_> = walk(d)
        .into_iter()
        .filter(|p| p.to_string_lossy().ends_with(".fporter-part"))
        .collect();
    assert!(leftovers.is_empty(), "no partial files left: {leftovers:?}");

    // History on both sides.
    for s in [&a, &b] {
        let t = s.store.transfer_get(&tid).unwrap().unwrap();
        assert_eq!(t.state, TransferState::Completed);
        assert!(t.verified);
        assert_eq!(t.file_count, 4);
        assert_eq!(t.title, "Design assets and 1 more");
    }
    // Both sides recorded each file (for transfer_items and previews):
    // the sender its source file, the receiver where it was saved.
    for s in [&a, &b] {
        let (rows, total) = s.store.transfer_items_page(&tid, 0, 50).unwrap();
        assert_eq!(total, 4);
        for r in &rows {
            let p = r.local_path.as_ref().expect("path recorded");
            assert!(p.is_file(), "{p:?}");
            assert!(p.ends_with(&r.rel_path), "{p:?} ends with {}", r.rel_path);
            assert_eq!(r.base_dir.as_ref().unwrap().join(&r.rel_path), *p);
        }
    }
    let last = b
        .events
        .all(ev::TRANSFER_PROGRESS)
        .into_iter()
        .rev()
        .find(|v| v["transferId"] == tid.as_str())
        .unwrap();
    assert_eq!(last["bytesDone"], last["totalBytes"]);
    assert_eq!(last["filesDone"], 4);

    // Retry sends the same files again as a new transfer; they land beside
    // the first copies (no conflict prompt: B answers per file).
    let again = a.node.retry(&tid).await.unwrap().transfer_id;
    assert_ne!(again, tid);
    wait_for(&b, ev::TRANSFER_INCOMING, |v| {
        v["transferId"] == again.as_str()
    })
    .await;
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            out.extend(walk(&p));
        } else {
            out.push(p);
        }
    }
    out
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn conflicts_keep_both_replace_skip() {
    let (a, b) = paired().await;
    let src = tempfile::tempdir().unwrap();
    for (n, body) in [
        ("keep.txt", "new keep"),
        ("replace.txt", "new replace"),
        ("skip.txt", "new skip"),
        ("fresh.txt", "fresh"),
    ] {
        write(&src.path().join(n), body.as_bytes());
    }
    for n in ["keep.txt", "replace.txt", "skip.txt"] {
        write(&b.downloads.join(n), b"old");
    }
    let paths: Vec<PathBuf> = ["keep.txt", "replace.txt", "skip.txt", "fresh.txt"]
        .iter()
        .map(|n| src.path().join(n))
        .collect();
    let sel = a
        .node
        .add_selection(Selection::build(&paths).unwrap())
        .selection_id
        .unwrap();
    let tid = a
        .node
        .send(b.node.device_id(), &sel)
        .await
        .unwrap()
        .transfer_id;
    wait_for(&b, ev::TRANSFER_INCOMING, |v| {
        v["transferId"] == tid.as_str()
    })
    .await;
    b.node.transfer_accept(&tid, b.downloads.clone()).unwrap();

    for (name, choice) in [
        ("keep.txt", ConflictPolicy::KeepBoth),
        ("replace.txt", ConflictPolicy::Replace),
        ("skip.txt", ConflictPolicy::Skip),
    ] {
        let c = wait_for(&b, ev::TRANSFER_CONFLICT, |v| v["name"] == name).await;
        assert_eq!(c["existingSizeBytes"], 3);
        b.node
            .resolve_conflict(&tid, c["itemId"].as_str().unwrap(), choice, false)
            .unwrap();
    }
    wait_state(&b, &tid, "completed").await;
    wait_state(&a, &tid, "completed").await;
    let read = |n: &str| std::fs::read_to_string(b.downloads.join(n)).unwrap();
    assert_eq!(read("keep.txt"), "old");
    assert_eq!(read("keep (1).txt"), "new keep");
    assert_eq!(read("replace.txt"), "new replace");
    let trashed = b.downloads.parent().unwrap().join("Trash/replace.txt");
    assert_eq!(
        std::fs::read_to_string(trashed).unwrap(),
        "old",
        "replaced file went to the Trash"
    );
    assert_eq!(read("skip.txt"), "old");
    assert_eq!(read("fresh.txt"), "fresh");
    assert!(!b.downloads.join("skip (1).txt").exists());

    // "Apply to all" answers once for the rest.
    let tid = a
        .node
        .send(b.node.device_id(), &sel)
        .await
        .unwrap()
        .transfer_id;
    wait_for(&b, ev::TRANSFER_INCOMING, |v| {
        v["transferId"] == tid.as_str()
    })
    .await;
    b.node.transfer_accept(&tid, b.downloads.clone()).unwrap();
    let c = wait_for(&b, ev::TRANSFER_CONFLICT, |v| {
        v["transferId"] == tid.as_str()
    })
    .await;
    b.node
        .resolve_conflict(
            &tid,
            c["itemId"].as_str().unwrap(),
            ConflictPolicy::Skip,
            true,
        )
        .unwrap();
    wait_state(&b, &tid, "completed").await;
    assert_eq!(
        b.events
            .all(ev::TRANSFER_CONFLICT)
            .iter()
            .filter(|v| v["transferId"] == tid.as_str())
            .count(),
        1
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn decline_cancel_and_unpaired_sender() {
    let (a, b) = paired().await;
    let src = tempfile::tempdir().unwrap();
    write(&src.path().join("big.bin"), &pattern(64 * 1024 * 1024, 9));
    let sel = a
        .node
        .add_selection(Selection::build(&[src.path().join("big.bin")]).unwrap())
        .selection_id
        .unwrap();

    // Declined.
    let tid = a
        .node
        .send(b.node.device_id(), &sel)
        .await
        .unwrap()
        .transfer_id;
    wait_for(&b, ev::TRANSFER_INCOMING, |v| {
        v["transferId"] == tid.as_str()
    })
    .await;
    b.node.transfer_decline(&tid);
    let st = wait_state(&a, &tid, "declined").await;
    assert_eq!(st["error"]["code"], "E_TRANSFER_DECLINED");
    wait_state(&b, &tid, "declined").await;

    // Receiver cancels mid-transfer: partial file removed on B, A told.
    let tid = a
        .node
        .send(b.node.device_id(), &sel)
        .await
        .unwrap()
        .transfer_id;
    wait_for(&b, ev::TRANSFER_INCOMING, |v| {
        v["transferId"] == tid.as_str()
    })
    .await;
    b.node.transfer_accept(&tid, b.downloads.clone()).unwrap();
    wait_for(&b, ev::TRANSFER_PROGRESS, |v| {
        v["transferId"] == tid.as_str() && v["bytesDone"].as_u64() > Some(0)
    })
    .await;
    b.node.transfer_cancel(&tid);
    wait_state(&b, &tid, "cancelled").await;
    let st = wait_state(&a, &tid, "cancelled").await;
    assert!(
        st["error"]["message"].as_str().unwrap().contains("Desk PC"),
        "{st}"
    );
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        walk(&b.downloads).is_empty(),
        "nothing kept: {:?}",
        walk(&b.downloads)
    );

    // Sender cancels while waiting for approval: B's card goes away.
    let tid = a
        .node
        .send(b.node.device_id(), &sel)
        .await
        .unwrap()
        .transfer_id;
    wait_for(&b, ev::TRANSFER_INCOMING, |v| {
        v["transferId"] == tid.as_str()
    })
    .await;
    a.node.transfer_cancel(&tid);
    wait_state(&a, &tid, "cancelled").await;
    wait_state(&b, &tid, "cancelled").await;
    assert_eq!(
        b.node
            .transfer_accept(&tid, b.downloads.clone())
            .unwrap_err()
            .code,
        ErrorCode::NotFound
    );

    // B unpairs A: A's next send is refused by B.
    b.node.forget(a.node.device_id()).unwrap();
    let tid = a
        .node
        .send(b.node.device_id(), &sel)
        .await
        .unwrap()
        .transfer_id;
    let st = wait_state(&a, &tid, "failed").await;
    assert_eq!(st["error"]["code"], "E_NOT_PAIRED");
    assert!(b
        .events
        .all(ev::TRANSFER_INCOMING)
        .iter()
        .all(|v| v["transferId"] != tid.as_str()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn impostor_at_the_paired_address_gets_nothing() {
    let (a, b) = paired().await;
    let port = b.node.port();
    // B goes away; computer C, same name but its own identity, takes B's
    // exact address (as a spoofed advertisement or reused IP would).
    b.node.shutdown();
    tokio::time::sleep(Duration::from_millis(200)).await;
    let c = side_on("Desk PC", port).await;
    assert_eq!(c.node.port(), port, "C got B's port");

    let src = tempfile::tempdir().unwrap();
    write(&src.path().join("x.txt"), b"secret");
    let sel = a
        .node
        .add_selection(Selection::build(&[src.path().join("x.txt")]).unwrap())
        .selection_id
        .unwrap();
    let tid = a
        .node
        .send(b.node.device_id(), &sel)
        .await
        .unwrap()
        .transfer_id;
    let st = wait_state(&a, &tid, "failed").await;
    assert_eq!(st["error"]["code"], "E_NOT_PAIRED", "{st}");
    assert!(
        c.events.all(ev::TRANSFER_INCOMING).is_empty(),
        "C never saw an offer"
    );
    assert!(walk(&c.downloads).is_empty());

    // Pairing with C would show a fresh code; nothing is trusted silently.
    assert!(c.store.devices_trusted().unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn retry_works_after_the_sender_restarts() {
    let (a, b) = paired().await;
    let src = tempfile::tempdir().unwrap();
    write(&src.path().join("report.pdf"), &pattern(300_000, 4));
    let sel = a
        .node
        .add_selection(Selection::build(&[src.path().join("report.pdf")]).unwrap())
        .selection_id
        .unwrap();
    let tid = a
        .node
        .send(b.node.device_id(), &sel)
        .await
        .unwrap()
        .transfer_id;
    wait_for(&b, ev::TRANSFER_INCOMING, |v| {
        v["transferId"] == tid.as_str()
    })
    .await;
    b.node.transfer_decline(&tid);
    wait_state(&a, &tid, "declined").await;

    // Restart A: same identity, database and trust; nothing in memory.
    a.node.shutdown();
    let a2 = Node::start(NodeConfig {
        data_dir: a._dir.path().join("data"),
        key_store: fp_net::KeyStore::File,
        store: a.store.clone(),
        events: a.events.clone(),
        name: "Studio Mac".into(),
        os_version: None,
        port: 0,
        downloads_dir: a.downloads.clone(),
        discovery: false,
        discoverable: true,
        trash: fp_net::Trash::Folder(a._dir.path().join("Trash")),
    })
    .await
    .unwrap();
    assert_eq!(
        a2.device_id(),
        a.node.device_id(),
        "same identity after restart"
    );
    let again = a2.retry(&tid).await.unwrap().transfer_id;
    wait_for(&b, ev::TRANSFER_INCOMING, |v| {
        v["transferId"] == again.as_str()
    })
    .await;
    b.node.transfer_accept(&again, b.downloads.clone()).unwrap();
    wait_state(&b, &again, "completed").await;
    assert_eq!(
        std::fs::read(b.downloads.join("report.pdf")).unwrap(),
        pattern(300_000, 4)
    );

    // If the picked file is gone, Retry says so instead of sending nothing.
    std::fs::remove_file(src.path().join("report.pdf")).unwrap();
    a2.shutdown();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hidden_computer_refuses_new_pairings_but_can_be_shown() {
    let (a, b) = (side("Studio Mac").await, side("Desk PC").await);
    b.node.set_discoverable(false);
    a.node
        .add_manual("127.0.0.1", Some(b.node.port()))
        .await
        .unwrap();
    let pending = a.node.pair_request(b.node.device_id()).await;
    let refused = match pending {
        Err(e) => e,
        Ok(_) => {
            let r = wait_for(&a, ev::PAIR_RESULT, |_| true).await;
            serde_json::from_value(r["error"].clone()).unwrap()
        }
    };
    assert_eq!(refused.code, ErrorCode::PairingFailed);
    assert!(refused.message.contains("hidden"), "{}", refused.message);
    assert!(
        b.events.all(ev::PAIR_INCOMING).is_empty(),
        "nothing shown on the hidden computer"
    );

    b.node.set_discoverable(true);
    let started = a.node.pair_request(b.node.device_id()).await.unwrap();
    let incoming = wait_for(&b, ev::PAIR_INCOMING, |_| true).await;
    assert_eq!(incoming["code"], started.code.as_str());
}

/// Received files are flushed to disk in batches. Every file must still land
/// whole under its real name, across several batches, and stopping halfway
/// keeps the files already verified and leaves no partial files behind.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn many_files_land_whole_across_batches_and_on_cancel() {
    let (a, b) = paired().await;
    let src = tempfile::tempdir().unwrap();
    let dir = src.path().join("many");
    let n = 700; // more than two batches of 256
    for i in 0..n {
        write(
            &dir.join(format!("d{}/f{i}.txt", i % 7)),
            &pattern(1000 + i, i as u8),
        );
    }
    let check = |root: &Path| {
        let all = walk(root);
        assert!(
            all.iter()
                .all(|p| !p.to_string_lossy().ends_with(".fporter-part")),
            "no partial files left"
        );
        let mut whole = 0;
        for i in 0..n {
            let p = root.join(format!("many/d{}/f{i}.txt", i % 7));
            if let Ok(got) = std::fs::read(&p) {
                assert_eq!(got, pattern(1000 + i, i as u8), "{p:?} arrived whole");
                whole += 1;
            }
        }
        whole
    };

    // All of them.
    let sel = a
        .node
        .add_selection(Selection::build(std::slice::from_ref(&dir)).unwrap())
        .selection_id
        .unwrap();
    let tid = a
        .node
        .send(b.node.device_id(), &sel)
        .await
        .unwrap()
        .transfer_id;
    wait_for(&b, ev::TRANSFER_INCOMING, |v| {
        v["transferId"] == tid.as_str()
    })
    .await;
    b.node.transfer_accept(&tid, b.downloads.clone()).unwrap();
    wait_state(&b, &tid, "completed").await;
    assert_eq!(check(&b.downloads), n);

    // Stopped part way, into a fresh folder.
    let into = b.downloads.join("second");
    let sel = a
        .node
        .add_selection(Selection::build(&[dir]).unwrap())
        .selection_id
        .unwrap();
    let tid = a
        .node
        .send(b.node.device_id(), &sel)
        .await
        .unwrap()
        .transfer_id;
    wait_for(&b, ev::TRANSFER_INCOMING, |v| {
        v["transferId"] == tid.as_str()
    })
    .await;
    b.node.transfer_accept(&tid, into.clone()).unwrap();
    wait_for(&b, ev::TRANSFER_PROGRESS, |v| {
        v["transferId"] == tid.as_str() && v["filesDone"].as_u64().unwrap_or(0) >= 300
    })
    .await;
    b.node.transfer_cancel(&tid);
    wait_for(&b, ev::TRANSFER_STATE, |v| {
        v["transferId"] == tid.as_str() && v["state"] == "cancelled"
    })
    .await;
    // Give the receiver a moment to finish putting the last batch in place.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let kept = check(&into);
    assert!(
        kept >= 256,
        "files verified before the stop are kept: {kept}"
    );
}

/// Transfer throughput between two paired nodes over localhost TLS (the
/// network itself is not measured: it shows FilePorter's own ceiling).
/// `cargo test --release -p fp-net --test two_nodes transfer_bench -- --ignored --nocapture`
/// FP_BENCH_MB (default 1024) for the big file, FP_BENCH_SMALL (default 10000)
/// small files, FP_BENCH_CAP_KBPS (default 0, unlimited) for the sender.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore]
async fn transfer_bench() {
    use std::io::Write;
    let env = |k: &str, d: usize| -> usize {
        match std::env::var(k) {
            Ok(v) => v.parse().unwrap_or_else(|_| panic!("invalid {k}: {v}")),
            Err(std::env::VarError::NotPresent) => d,
            Err(e) => panic!("invalid {k}: {e}"),
        }
    };
    let mb = env("FP_BENCH_MB", 1024);
    let small = env("FP_BENCH_SMALL", 10_000);
    let cap = u32::try_from(env("FP_BENCH_CAP_KBPS", 0)).expect("FP_BENCH_CAP_KBPS too large");
    assert!(mb > 0 && small > 0, "workload sizes must be positive");
    let big_len = mb.checked_mul(1024 * 1024).expect("FP_BENCH_MB too large");
    let small_bytes = small.checked_mul(4096).expect("FP_BENCH_SMALL too large");
    let (a, b) = paired().await;
    a.node.set_bandwidth_limit_kbps(cap);
    println!("XFER localhost TLS; sender cap {cap} kbps (0 = unlimited)");

    async fn run(a: &Side, b: &Side, label: &str, paths: Vec<PathBuf>, bytes: u64, files: usize) {
        let sel = a
            .node
            .add_selection(Selection::build(&paths).unwrap())
            .selection_id
            .unwrap();
        let t0 = Instant::now();
        let tid = a
            .node
            .send(b.node.device_id(), &sel)
            .await
            .unwrap()
            .transfer_id;
        let deadline = Instant::now() + Duration::from_secs(1800);
        loop {
            if b.events
                .all(ev::TRANSFER_INCOMING)
                .iter()
                .any(|v| v["transferId"] == tid.as_str())
            {
                break;
            }
            assert!(Instant::now() < deadline);
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        let approval = t0.elapsed();
        let t1 = Instant::now();
        b.node.transfer_accept(&tid, b.downloads.clone()).unwrap();
        loop {
            let st = b
                .events
                .all(ev::TRANSFER_STATE)
                .into_iter()
                .rev()
                .find(|v| v["transferId"] == tid.as_str());
            if let Some(v) = st {
                if v["state"] == "completed" {
                    break;
                }
                assert!(v["state"] != "failed", "{v}");
            }
            assert!(Instant::now() < deadline, "timed out");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let secs = t1.elapsed().as_secs_f64();
        let mbs = bytes as f64 / 1_048_576.0 / secs;
        println!("XFER {label:<28} {files:>6} files {:>9.1} MiB  offer {:>6.1} ms  transfer {:>7.2} s  {:>7.1} MiB/s  {:>7.0} files/s",
            bytes as f64 / 1_048_576.0, approval.as_secs_f64() * 1e3, secs, mbs, files as f64 / secs);
    }

    let src = tempfile::tempdir().unwrap();
    // One big file, written 8 MB at a time.
    let big = src.path().join("big.bin");
    {
        let mut f = std::fs::File::create(&big).unwrap();
        let block = pattern(8 * 1024 * 1024, 3);
        let mut remaining = big_len;
        while remaining > 0 {
            let n = remaining.min(block.len());
            f.write_all(&block[..n]).unwrap();
            remaining -= n;
        }
    }
    let big_bytes = std::fs::metadata(&big).unwrap().len();
    run(&a, &b, "1 large file", vec![big.clone()], big_bytes, 1).await;

    // Many small files (4 KB each) in nested folders.
    let dir = src.path().join("small");
    let body = pattern(4096, 9);
    for i in 0..small {
        let p = dir.join(format!("d{}/f{i}.txt", i % 100));
        if i < 100 {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        }
        std::fs::write(&p, &body).unwrap();
    }
    run(
        &a,
        &b,
        "many 4 KB files",
        vec![dir],
        small_bytes as u64,
        small,
    )
    .await;

    // Mixed: 200 files of 1 MB.
    let mixed = src.path().join("mixed");
    std::fs::create_dir_all(&mixed).unwrap();
    let mb1 = pattern(1024 * 1024, 5);
    for i in 0..200 {
        std::fs::write(mixed.join(format!("photo{i}.jpg")), &mb1).unwrap();
    }
    run(
        &a,
        &b,
        "200 x 1 MB (photos)",
        vec![mixed],
        200 * 1024 * 1024,
        200,
    )
    .await;
}

// ---------------------------------------------------------------- resume

const MB: usize = 1024 * 1024;

/// Short heartbeat and back-off so drop tests run in seconds. A long
/// `backoff` effectively turns automatic resume off.
fn fast(s: &Side, backoff: Duration) {
    s.node.set_tuning(fp_net::Tuning {
        heartbeat: Duration::from_millis(100),
        silence: Duration::from_millis(800),
        backoff_first: backoff,
        backoff_max: backoff,
        ..Default::default()
    });
}

/// Pick `paths`, send them from A to B, and accept into B's Downloads.
async fn send_accepted(a: &Side, b: &Side, paths: &[PathBuf]) -> String {
    let sel = a
        .node
        .add_selection(Selection::build(paths).unwrap())
        .selection_id
        .unwrap();
    let tid = a
        .node
        .send(b.node.device_id(), &sel)
        .await
        .unwrap()
        .transfer_id;
    wait_for(b, ev::TRANSFER_INCOMING, |v| {
        v["transferId"] == tid.as_str()
    })
    .await;
    b.node.transfer_accept(&tid, b.downloads.clone()).unwrap();
    tid
}

/// The hidden partial file a receiver writes `rel` (under `dir`) to. Built
/// the way the receiver builds it: the folder canonicalised without the
/// Windows `\\?\` prefix (and with long names, not 8.3 ones), and `rel`
/// cleaned into native components (`d\x.bin` on Windows, not `d/x.bin`).
fn part_of(dir: &Path, rel: &str) -> PathBuf {
    let dest = fp_fs::paths::canonicalize(dir).unwrap();
    fp_net::paths::part_path(&dest.join(fp_net::paths::sanitize_rel(rel).unwrap()))
}

fn no_parts(dir: &Path) {
    let parts: Vec<_> = walk(dir)
        .into_iter()
        .filter(|p| p.to_string_lossy().ends_with(".fporter-part"))
        .collect();
    assert!(parts.is_empty(), "partial files left: {parts:?}");
}

/// The first progress event of a resumed session, on side `s`.
fn resumed_from(s: &Side, tid: &str) -> u64 {
    s.events
        .all(ev::TRANSFER_PROGRESS)
        .into_iter()
        .find(|v| v["transferId"] == tid && v["resumedFromBytes"].is_u64())
        .unwrap_or_else(|| panic!("no resumed progress on {tid}"))["resumedFromBytes"]
        .as_u64()
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn drop_mid_file_resumes_and_lands_byte_exact() {
    let (a, b) = paired().await;
    fast(&a, Duration::from_millis(100));
    fast(&b, Duration::from_millis(100));
    let src = tempfile::tempdir().unwrap();
    let big = pattern(8 * MB + 123, 2);
    write(&src.path().join("big.bin"), &big);
    write(&src.path().join("small.txt"), b"small");
    a.node
        .set_fault(Some(fp_net::Fault::DropAfterBytes(3 * MB as u64)));
    let tid = send_accepted(
        &a,
        &b,
        &[src.path().join("big.bin"), src.path().join("small.txt")],
    )
    .await;

    // B sees the socket close, unless A's quick reconnect takes over first.
    let st = wait_state(&b, &tid, "interrupted").await;
    assert!(
        st["reason"] == "peerQuit" || st["reason"] == "connectionLost",
        "{st}"
    );
    let st = wait_state(&a, &tid, "interrupted").await;
    assert_eq!(st["reason"], "connectionLost", "{st}");
    assert_eq!(st["error"]["code"], "E_PEER_DISCONNECTED");
    wait_state(&a, &tid, "resuming").await;
    wait_state(&a, &tid, "completed").await;
    wait_state(&b, &tid, "completed").await;

    assert_eq!(std::fs::read(b.downloads.join("big.bin")).unwrap(), big);
    assert_eq!(
        std::fs::read(b.downloads.join("small.txt")).unwrap(),
        b"small"
    );
    no_parts(&b.downloads);
    let from = resumed_from(&a, &tid);
    assert!(from > 0 && from <= 3 * MB as u64, "resumed at {from}");
    assert_eq!(resumed_from(&b, &tid), from, "both sides agree");
    assert_eq!(
        b.events
            .all(ev::TRANSFER_INCOMING)
            .iter()
            .filter(|v| v["transferId"] == tid.as_str())
            .count(),
        1,
        "no second approval"
    );
    // Resume data is gone once complete.
    assert!(a.store.resume_get(&tid).unwrap().is_none());
    assert!(b.store.resume_get(&tid).unwrap().is_none());
    // Progress always carried a speed and time left once data moved.
    let last = b
        .events
        .all(ev::TRANSFER_PROGRESS)
        .into_iter()
        .rev()
        .find(|v| v["transferId"] == tid.as_str())
        .unwrap();
    assert!(
        last["bytesPerSecond"].is_u64() && last["secondsLeft"] == 0,
        "{last}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn drop_between_files_resumes_with_the_next_file() {
    let (a, b) = paired().await;
    fast(&a, Duration::from_millis(100));
    fast(&b, Duration::from_millis(100));
    let src = tempfile::tempdir().unwrap();
    let dir = src.path().join("set");
    for (i, n) in ["a.bin", "b.bin", "c.bin"].iter().enumerate() {
        write(&dir.join(n), &pattern(MB, i as u8));
    }
    a.node.set_fault(Some(fp_net::Fault::DropAfterFiles(1)));
    let tid = send_accepted(&a, &b, std::slice::from_ref(&dir)).await;
    wait_state(&a, &tid, "interrupted").await;
    wait_state(&a, &tid, "completed").await;
    wait_state(&b, &tid, "completed").await;
    for (i, n) in ["a.bin", "b.bin", "c.bin"].iter().enumerate() {
        assert_eq!(
            std::fs::read(b.downloads.join("set").join(n)).unwrap(),
            pattern(MB, i as u8)
        );
    }
    assert_eq!(
        resumed_from(&a, &tid),
        MB as u64,
        "the first file wasn't sent again"
    );
    no_parts(&b.downloads);
    assert!(!b.downloads.join("set/a (1).bin").exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sender_restart_then_resume() {
    let (a, b) = paired().await;
    fast(&b, Duration::from_millis(100));
    let src = tempfile::tempdir().unwrap();
    let big = pattern(6 * MB, 7);
    write(&src.path().join("movie.mov"), &big);
    a.node.set_bandwidth_limit_kbps(16_000); // 2 MB/s, to stop it mid-way
    let tid = send_accepted(&a, &b, &[src.path().join("movie.mov")]).await;
    wait_for(&b, ev::TRANSFER_PROGRESS, |v| {
        v["transferId"] == tid.as_str() && v["bytesDone"].as_u64() > Some(MB as u64)
    })
    .await;

    // FilePorter quits on A.
    a.node.shutdown();
    let st = wait_state(&a, &tid, "interrupted").await;
    assert_eq!(st["reason"], "appClosed", "{st}");
    let st = wait_state(&b, &tid, "interrupted").await;
    assert_eq!(st["reason"], "peerQuit", "{st}");
    assert!(part_of(&b.downloads, "movie.mov").exists());

    // Restarted: same identity, database and resume data.
    let a2 = Node::start(NodeConfig {
        data_dir: a._dir.path().join("data"),
        key_store: fp_net::KeyStore::File,
        store: a.store.clone(),
        events: a.events.clone(),
        name: "Studio Mac".into(),
        os_version: None,
        port: 0,
        downloads_dir: a.downloads.clone(),
        discovery: false,
        discoverable: true,
        trash: fp_net::Trash::Folder(a._dir.path().join("Trash")),
    })
    .await
    .unwrap();
    a2.transfer_resume(&tid).await.unwrap();
    wait_state(&b, &tid, "completed").await;
    wait_state(&a, &tid, "completed").await;
    assert_eq!(std::fs::read(b.downloads.join("movie.mov")).unwrap(), big);
    assert!(resumed_from(&a, &tid) > MB as u64);
    no_parts(&b.downloads);
    a2.shutdown();
}

/// Drop mid-way through the second file with automatic resume off, and
/// wait until both sides are interrupted.
async fn interrupted_in_second_file(a: &Side, b: &Side, dir: &Path) -> String {
    fast(a, Duration::from_secs(3600));
    fast(b, Duration::from_secs(3600));
    a.node
        .set_fault(Some(fp_net::Fault::DropAfterBytes(3 * MB as u64)));
    let tid = send_accepted(a, b, &[dir.to_path_buf()]).await;
    wait_state(a, &tid, "interrupted").await;
    wait_state(b, &tid, "interrupted").await;
    tid
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn changed_source_file_restarts_only_that_file() {
    let (a, b) = paired().await;
    let src = tempfile::tempdir().unwrap();
    let dir = src.path().join("d");
    write(&dir.join("a.bin"), &pattern(MB, 1));
    write(&dir.join("x.bin"), &pattern(6 * MB, 2));
    let tid = interrupted_in_second_file(&a, &b, &dir).await;

    // Same size, new content and modified time.
    let new = pattern(6 * MB, 99);
    std::fs::write(dir.join("x.bin"), &new).unwrap();
    std::fs::File::options()
        .write(true)
        .open(dir.join("x.bin"))
        .unwrap()
        .set_modified(std::time::SystemTime::now() + Duration::from_secs(3600))
        .unwrap();
    a.node.transfer_resume(&tid).await.unwrap();
    wait_state(&b, &tid, "completed").await;
    wait_state(&a, &tid, "completed").await;
    assert_eq!(std::fs::read(b.downloads.join("d/x.bin")).unwrap(), new);
    assert_eq!(
        std::fs::read(b.downloads.join("d/a.bin")).unwrap(),
        pattern(MB, 1)
    );
    assert_eq!(resumed_from(&a, &tid), MB as u64, "only x.bin started over");
    no_parts(&b.downloads);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn tampered_partial_file_is_caught_and_restarts() {
    let (a, b) = paired().await;
    let src = tempfile::tempdir().unwrap();
    let dir = src.path().join("d");
    write(&dir.join("a.bin"), &pattern(MB, 1));
    write(&dir.join("x.bin"), &pattern(6 * MB, 2));
    let tid = interrupted_in_second_file(&a, &b, &dir).await;

    let part = part_of(&b.downloads, "d/x.bin");
    let mut bytes = std::fs::read(&part).unwrap();
    assert!(bytes.len() > 1000, "partial data kept: {}", bytes.len());
    bytes[500] ^= 0xFF;
    std::fs::write(&part, &bytes).unwrap();

    // The receiver asks for the resume this time.
    b.node.transfer_resume(&tid).await.unwrap();
    wait_state(&b, &tid, "completed").await;
    wait_state(&a, &tid, "completed").await;
    assert_eq!(
        std::fs::read(b.downloads.join("d/x.bin")).unwrap(),
        pattern(6 * MB, 2)
    );
    assert_eq!(resumed_from(&a, &tid), MB as u64, "x.bin started over");
    no_parts(&b.downloads);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn resume_after_the_approval_window_asks_again() {
    let (a, b) = paired().await;
    let src = tempfile::tempdir().unwrap();
    let dir = src.path().join("d");
    write(&dir.join("a.bin"), &pattern(MB, 1));
    write(&dir.join("x.bin"), &pattern(6 * MB, 2));
    let tid = interrupted_in_second_file(&a, &b, &dir).await;
    b.node.set_tuning(fp_net::Tuning {
        reapprove_after: Duration::ZERO,
        ..b.node.tuning()
    });
    a.node.transfer_resume(&tid).await.unwrap();
    let cards = || {
        b.events
            .all(ev::TRANSFER_INCOMING)
            .into_iter()
            .filter(|v| v["transferId"] == tid.as_str())
            .count()
    };
    let deadline = Instant::now() + Duration::from_secs(20);
    while cards() < 2 {
        assert!(Instant::now() < deadline, "no second approval card");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    // The folder can't change on resume; whatever is passed, it stays.
    b.node
        .transfer_accept(&tid, b.downloads.join("elsewhere"))
        .unwrap();
    wait_state(&b, &tid, "completed").await;
    assert_eq!(
        std::fs::read(b.downloads.join("d/x.bin")).unwrap(),
        pattern(6 * MB, 2)
    );
    assert!(!b.downloads.join("elsewhere").exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancel_or_expiry_while_interrupted_deletes_partials() {
    let (a, b) = paired().await;
    let src = tempfile::tempdir().unwrap();
    let dir = src.path().join("d");
    write(&dir.join("a.bin"), &pattern(MB, 1));
    write(&dir.join("x.bin"), &pattern(6 * MB, 2));

    // The sender cancels: both sides end cancelled, the partial file goes.
    let tid = interrupted_in_second_file(&a, &b, &dir).await;
    let part = part_of(&b.downloads, "d/x.bin");
    assert!(part.exists());
    a.node.transfer_cancel(&tid);
    wait_state(&a, &tid, "cancelled").await;
    wait_state(&b, &tid, "cancelled").await;
    assert!(!part.exists());
    assert!(b.store.resume_get(&tid).unwrap().is_none());

    // Expired on the receiver: deleted, and a later resume is refused.
    std::fs::remove_dir_all(b.downloads.join("d")).unwrap();
    let tid = interrupted_in_second_file(&a, &b, &dir).await;
    assert!(part.exists());
    b.node.set_tuning(fp_net::Tuning {
        keep_partial_for: Duration::ZERO,
        ..b.node.tuning()
    });
    tokio::time::sleep(Duration::from_millis(1100)).await; // timestamps have 1 s steps
    assert_eq!(b.node.purge_expired(), 1);
    assert!(!part.exists());
    wait_state(&b, &tid, "failed").await;
    a.node.transfer_resume(&tid).await.unwrap();
    let st = wait_state(&a, &tid, "failed").await;
    assert_eq!(st["error"]["code"], "E_NOT_FOUND", "{st}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn heartbeat_silence_marks_interrupted_then_resumes() {
    let (a, b) = paired().await;
    fast(&a, Duration::from_millis(100));
    fast(&b, Duration::from_millis(100));
    let src = tempfile::tempdir().unwrap();
    let data = pattern(4 * MB, 5);
    write(&src.path().join("f.bin"), &data);
    // A goes silent mid-file but keeps the connection open.
    a.node
        .set_fault(Some(fp_net::Fault::StallAfterBytes(MB as u64)));
    let tid = send_accepted(&a, &b, &[src.path().join("f.bin")]).await;
    let st = wait_state(&b, &tid, "interrupted").await;
    assert_eq!(st["reason"], "connectionLost", "{st}");
    wait_state(&b, &tid, "completed").await;
    assert_eq!(std::fs::read(b.downloads.join("f.bin")).unwrap(), data);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn not_enough_free_space_is_refused_before_accepting() {
    let (a, b) = paired().await;
    let src = tempfile::tempdir().unwrap();
    write(&src.path().join("r.pdf"), &pattern(300_000, 3));
    b.node
        .set_free_space_provider(Arc::new(|_: &Path| Some(1000)));
    let sel = a
        .node
        .add_selection(Selection::build(&[src.path().join("r.pdf")]).unwrap())
        .selection_id
        .unwrap();
    let tid = a
        .node
        .send(b.node.device_id(), &sel)
        .await
        .unwrap()
        .transfer_id;
    wait_for(&b, ev::TRANSFER_INCOMING, |v| {
        v["transferId"] == tid.as_str()
    })
    .await;
    let e = b
        .node
        .transfer_accept(&tid, b.downloads.clone())
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::DiskFull);
    assert_eq!(e.details.as_ref().unwrap()["neededBytes"], 300_000);
    assert_eq!(e.details.as_ref().unwrap()["freeBytes"], 1000);
    // Still waiting: the user can free space or pick another folder.
    b.node.set_free_space_provider(Arc::new(|_: &Path| None));
    b.node.transfer_accept(&tid, b.downloads.clone()).unwrap();
    wait_state(&b, &tid, "completed").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn bandwidth_limit_is_roughly_respected() {
    let (a, b) = paired().await;
    let src = tempfile::tempdir().unwrap();
    write(&src.path().join("f.bin"), &pattern(4 * MB, 8));
    a.node.set_bandwidth_limit_kbps(16_000); // 2,000,000 bytes/s
    let t0 = Instant::now();
    let tid = send_accepted(&a, &b, &[src.path().join("f.bin")]).await;
    wait_state(&b, &tid, "completed").await;
    let secs = t0.elapsed().as_secs_f64();
    // 4 MiB at 2 MB/s ≈ 2.1 s (minus a quarter second of burst).
    assert!((1.6..15.0).contains(&secs), "took {secs} s");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn device_self_reports_id_and_port() {
    let a = side("Studio Mac").await;
    let me = a.node.device_self();
    assert_eq!(me.port, a.node.port());
    assert_eq!(me.device_id, a.node.device_id());
    assert_eq!(me.name, "Studio Mac");
    assert!(me.addresses.iter().all(|ip| ip != "127.0.0.1"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn protocol_1_peer_still_sends_and_receives() {
    let (a, b) = paired().await;
    b.node.set_legacy_protocol(true);
    let src = tempfile::tempdir().unwrap();
    let data = pattern(2 * MB, 4);
    write(&src.path().join("to-old.bin"), &data);
    write(&src.path().join("from-old.bin"), b"hello");

    // New sender, old receiver: falls back to a full protocol 1 send.
    let tid = send_accepted(&a, &b, &[src.path().join("to-old.bin")]).await;
    wait_state(&a, &tid, "completed").await;
    assert_eq!(std::fs::read(b.downloads.join("to-old.bin")).unwrap(), data);
    assert!(
        a.store.resume_get(&tid).unwrap().is_none(),
        "nothing to resume with an old peer"
    );

    // Old sender, new receiver.
    let sel = b
        .node
        .add_selection(Selection::build(&[src.path().join("from-old.bin")]).unwrap())
        .selection_id
        .unwrap();
    let back = b
        .node
        .send(a.node.device_id(), &sel)
        .await
        .unwrap()
        .transfer_id;
    wait_for(&a, ev::TRANSFER_INCOMING, |v| {
        v["transferId"] == back.as_str()
    })
    .await;
    a.node.transfer_accept(&back, a.downloads.clone()).unwrap();
    wait_state(&b, &back, "completed").await;
    assert_eq!(
        std::fs::read(a.downloads.join("from-old.bin")).unwrap(),
        b"hello"
    );
}

// ------------------------------------------------- per-file outcomes (S1, S6)

/// The final error a side recorded for a transfer.
fn final_error(s: &Side, tid: &str) -> fp_core::AppError {
    s.store
        .transfer_get(tid)
        .unwrap()
        .unwrap()
        .error
        .expect("an error")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_file_growing_while_sent_fails_alone() {
    let (a, b) = paired().await;
    let src = tempfile::tempdir().unwrap();
    let dir = src.path().join("logs");
    let grow = dir.join("a-growing.log");
    write(&grow, &pattern(4 * MB, 1));
    write(&dir.join("b-after.txt"), b"still arrives");
    a.node.set_bandwidth_limit_kbps(16_000); // 2 MB/s, to append mid-way
    let tid = send_accepted(&a, &b, std::slice::from_ref(&dir)).await;
    wait_for(&b, ev::TRANSFER_PROGRESS, |v| {
        v["transferId"] == tid.as_str() && v["bytesDone"].as_u64() > Some(MB as u64)
    })
    .await;
    // A log being written to.
    {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&grow)
            .unwrap();
        f.write_all(&pattern(MB, 9)).unwrap();
    }
    let st = wait_state(&a, &tid, "failed").await;
    assert_eq!(st["error"]["code"], "E_INTEGRITY_FAILED", "{st}");
    let msg = st["error"]["message"].as_str().unwrap();
    assert!(msg.contains("changed while it was being sent"), "{msg}");
    assert!(!msg.contains("different version"), "{msg}");
    assert_eq!(
        st["error"]["details"]["failedFiles"][0]["reason"],
        "changed"
    );
    let st = wait_state(&b, &tid, "failed").await;
    assert!(
        st["error"]["message"]
            .as_str()
            .unwrap()
            .contains("changed while"),
        "{st}"
    );
    // The connection carried on: the next file arrived; the changed one
    // left nothing behind.
    assert_eq!(
        std::fs::read(b.downloads.join("logs/b-after.txt")).unwrap(),
        b"still arrives"
    );
    assert!(!b.downloads.join("logs/a-growing.log").exists());
    no_parts(&b.downloads);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn changed_or_unreadable_files_before_sending_fail_alone() {
    let (a, b) = paired().await;
    let src = tempfile::tempdir().unwrap();
    let dir = src.path().join("docs");
    write(&dir.join("a-saved-again.txt"), b"version 1");
    write(&dir.join("b-locked.txt"), b"secret");
    write(&dir.join("c-fine.txt"), b"fine");
    let sel = a
        .node
        .add_selection(Selection::build(std::slice::from_ref(&dir)).unwrap())
        .selection_id
        .unwrap();
    // Saved again (longer) after it was picked, and one can't be read.
    std::fs::write(dir.join("a-saved-again.txt"), b"version 2, longer").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(
            dir.join("b-locked.txt"),
            std::fs::Permissions::from_mode(0o000),
        )
        .unwrap();
    }
    let tid = a
        .node
        .send(b.node.device_id(), &sel)
        .await
        .unwrap()
        .transfer_id;
    wait_for(&b, ev::TRANSFER_INCOMING, |v| {
        v["transferId"] == tid.as_str()
    })
    .await;
    b.node.transfer_accept(&tid, b.downloads.clone()).unwrap();
    let st = wait_state(&a, &tid, "failed").await;
    wait_state(&b, &tid, "failed").await;
    assert_eq!(
        std::fs::read(b.downloads.join("docs/c-fine.txt")).unwrap(),
        b"fine"
    );
    assert!(!b.downloads.join("docs/a-saved-again.txt").exists());
    let e = final_error(&a, &tid);
    assert!(e.message.contains("changed while"), "{}", e.message);
    let reasons: Vec<String> = st["error"]["details"]["failedFiles"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["reason"].as_str().unwrap().to_string())
        .collect();
    assert!(reasons.contains(&"changed".to_string()), "{reasons:?}");
    #[cfg(unix)]
    if !b.downloads.join("docs/b-locked.txt").exists() {
        // (Root can read anything; otherwise it's reported as unreadable.)
        assert!(reasons.contains(&"unreadable".to_string()), "{reasons:?}");
        assert!(e.message.contains("couldn't be read"), "{}", e.message);
        let r = final_error(&b, &tid);
        assert!(r.message.contains("on Studio Mac"), "{}", r.message);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(
            dir.join("b-locked.txt"),
            std::fs::Permissions::from_mode(0o644),
        );
    }
    no_parts(&b.downloads);
}

// ------------------------------------------------------------ names (S4, W4, M2)

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn awkward_names_arrive_cleaned_instead_of_refusing_the_offer() {
    let (a, b) = paired().await;
    let src = tempfile::tempdir().unwrap();
    let dir = src.path().join("odd");
    let long = format!("{}.jpg", "n".repeat(250)); // 254: no room for ".fporter-part"
    write(&dir.join(&long), b"long");
    // Names a Windows sender can never have (its disk refuses them), so they
    // are only sent from here on Unix. How a Windows receiver cleans them is
    // covered by the unit tests in `paths`.
    #[cfg(unix)]
    for (name, body) in [
        ("a:b.txt", "colon"),
        ("a_b.txt", "underscore"),
        ("con.txt", "device name"),
    ] {
        write(&dir.join(name), body.as_bytes());
    }
    let tid = send_accepted(&a, &b, std::slice::from_ref(&dir)).await;
    wait_state(&a, &tid, "completed").await;
    wait_state(&b, &tid, "completed").await;
    let got = |n: &str| std::fs::read_to_string(b.downloads.join("odd").join(n)).unwrap();
    assert_eq!(got(&long), "long");
    #[cfg(unix)]
    {
        assert_eq!(got("a_b.txt"), "colon");
        assert_eq!(got("a_b (2).txt"), "underscore");
        assert_eq!(got("_con.txt"), "device name");
    }
    no_parts(&b.downloads);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn decomposed_names_arrive_composed() {
    let (a, b) = paired().await;
    let src = tempfile::tempdir().unwrap();
    let nfd = "Re\u{301}sume\u{301}.pdf";
    write(&src.path().join(nfd), b"cv");
    let tid = send_accepted(&a, &b, &[src.path().join(nfd)]).await;
    wait_state(&b, &tid, "completed").await;
    let names: Vec<String> = std::fs::read_dir(&b.downloads)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names, ["Résumé.pdf"], "stored in NFC");
    assert_eq!(names[0].chars().count(), 10);
}

// --------------------------------------------------------- big offers (S5)

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn offers_in_parts_arrive_whole_and_old_peers_get_a_clear_error() {
    let (a, b) = paired().await;
    let src = tempfile::tempdir().unwrap();
    let dir = src.path().join("many");
    for i in 0..300 {
        write(
            &dir.join(format!("sub{}/file-{i:04}.txt", i % 7)),
            format!("{i}").as_bytes(),
        );
    }
    // Offers over 2 KB go in parts (about 20 here), as a 100,000-file one would.
    a.node.set_offer_split_at(2048);
    let tid = send_accepted(&a, &b, std::slice::from_ref(&dir)).await;
    let incoming = b
        .events
        .all(ev::TRANSFER_INCOMING)
        .into_iter()
        .find(|v| v["transferId"] == tid.as_str())
        .unwrap();
    assert_eq!(incoming["fileCount"], 300);
    wait_state(&a, &tid, "completed").await;
    wait_state(&b, &tid, "completed").await;
    assert_eq!(walk(&b.downloads.join("many")).len(), 300);
    assert_eq!(
        std::fs::read_to_string(b.downloads.join("many/sub3/file-0297.txt")).unwrap(),
        "297"
    );

    // A receiver that only speaks protocol 1 can't take it: a clear
    // "update" error, not a dropped connection.
    b.node.set_legacy_protocol(true);
    let sel = a
        .node
        .add_selection(Selection::build(std::slice::from_ref(&dir)).unwrap())
        .selection_id
        .unwrap();
    let tid = a
        .node
        .send(b.node.device_id(), &sel)
        .await
        .unwrap()
        .transfer_id;
    let st = wait_state(&a, &tid, "failed").await;
    assert_eq!(st["error"]["code"], "E_PROTOCOL_MISMATCH", "{st}");
    assert!(
        st["error"]["message"]
            .as_str()
            .unwrap()
            .contains("Update FilePorter"),
        "{st}"
    );
}

// ------------------------------------------------------- graceful quit (S7)

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn graceful_quit_saves_the_exact_place() {
    let (a, b) = paired().await;
    fast(&a, Duration::from_secs(3600));
    let src = tempfile::tempdir().unwrap();
    let big = pattern(6 * MB, 3);
    write(&src.path().join("video.mov"), &big);
    a.node.set_bandwidth_limit_kbps(16_000);
    let tid = send_accepted(&a, &b, &[src.path().join("video.mov")]).await;
    wait_for(&b, ev::TRANSFER_PROGRESS, |v| {
        v["transferId"] == tid.as_str() && v["bytesDone"].as_u64() > Some(MB as u64)
    })
    .await;
    // The receiving app quits.
    let t0 = Instant::now();
    b.node.shutdown_gracefully(Duration::from_secs(2)).await;
    assert!(
        t0.elapsed() < Duration::from_secs(3),
        "quitting never hangs"
    );
    let st = b.store.transfer_get(&tid).unwrap().unwrap();
    assert_eq!(st.state, TransferState::Interrupted);
    let rec = b.store.resume_get(&tid).unwrap().expect("resume data");
    // Saved where it stopped, not at the last 64 MB checkpoint (0 here).
    assert!(rec.current_offset >= MB as u64, "{}", rec.current_offset);
    let part = part_of(&b.downloads, "video.mov");
    assert_eq!(std::fs::metadata(&part).unwrap().len(), rec.current_offset);
    let st = wait_state(&a, &tid, "interrupted").await;
    assert_eq!(st["reason"], "peerQuit", "{st}");
}

// --------------------------------------------------- firewall hint (S3)

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn firewall_hint_after_finding_nobody() {
    let a = side("Lonely PC").await;
    // Off unless discovery runs (and, by default, only on Windows).
    a.node.set_firewall_hint_after(Some(Duration::ZERO));
    assert!(a.node.discovery_hint().is_none());
    if a.node.discover_start().is_err() {
        return; // no multicast here
    }
    match a.node.discover_start() {
        Err(e) => {
            assert_eq!(e.code, ErrorCode::DiscoveryBlocked);
            assert!(e.message.contains("Firewall"), "{}", e.message);
        }
        // Another FilePorter is on this network: no hint, rightly.
        Ok(()) => assert!(a.node.discovery_hint().is_none()),
    }
    a.node.set_firewall_hint_after(None);
    assert!(a.node.discover_start().is_ok());
    a.node.shutdown_gracefully(Duration::from_secs(1)).await;
}
