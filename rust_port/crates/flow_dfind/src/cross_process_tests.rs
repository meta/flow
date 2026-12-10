/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Cross-process regression tests for the dfind daemon protocol.
//!
//! These spawn the real dfind daemon (a re-exec of this test binary) and drive
//! it through the same `init` / `wait_until_ready` / `get_changes` path the
//! server monitor uses. The headline test guards against the busy-spin bug:
//! when the poll request was encoded as the unit type `()` (zero bincode
//! bytes), the daemon's `from_channel::<()>` never blocked, so its main loop
//! spun draining the empty accumulator and flooded the response channel with
//! empty `Updates`. A real file change then sat buried behind that backlog and
//! was never reported, leaving `flow check` with stale errors indefinitely.

use std::collections::BTreeSet;
use std::path::Path;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::AtomicU32;
use std::sync::atomic::Ordering;
use std::time::Duration;
use std::time::Instant;

use flow_daemon::check_entry_point;
use flow_daemon::descr_of_in_channel;

use crate::DaemonFds;
use crate::Dfind;
use crate::InitArgs;
use crate::dfind_server;

// The daemon re-execs this same test binary with `HH_SERVER_DAEMON` set. The
// child must have the "dfind" entry point registered before `check_entry_point`
// dispatches to it, so we register it (and dispatch) from a ctor that runs
// before libtest gains control. In a non-daemon process `check_entry_point`
// returns immediately and the tests run normally.
#[ctor::ctor(unsafe)]
fn register_dfind_entry_and_dispatch() {
    dfind_server::register();
    check_entry_point();
}

fn runtime() -> &'static tokio::runtime::Runtime {
    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("failed to build tokio runtime for dfind tests")
    })
}

/// A throwaway directory under the system temp dir, removed on drop so the test
/// cleans up even if it panics. Names are unique per process + call so parallel
/// tests never collide.
struct ScratchDir {
    path: PathBuf,
}

impl ScratchDir {
    fn new(tag: &str) -> Self {
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "flow-dfind-test-{}-{}-{}",
            std::process::id(),
            tag,
            n
        ));
        std::fs::create_dir_all(&path).expect("create scratch dir");
        // Canonicalize so the absolute paths the watcher reports line up with
        // what we compare against (e.g. /tmp may be a symlink to /private/tmp).
        let path = path.canonicalize().expect("canonicalize scratch dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn start_daemon(root: &Path, log_file: PathBuf) -> Dfind {
    crate::init(
        DaemonFds { log_file },
        InitArgs {
            scuba_table: "flow_test".to_string(),
            roots: vec![root.to_path_buf()],
        },
    )
    .expect("dfind init failed")
}

/// Poll `get_changes` until a reported path's file name matches `file_name`, or
/// `timeout` elapses. Returns the last observed change set either way so the
/// caller can produce a useful assertion message.
async fn poll_until_change(dfind: &Dfind, file_name: &str, timeout: Duration) -> BTreeSet<String> {
    let deadline = Instant::now() + timeout;
    loop {
        let changes = crate::get_changes(dfind).await.expect("get_changes failed");
        assert_eq!(changes.watcher_error, None);
        if changes.paths.iter().any(|p| p.ends_with(file_name)) || Instant::now() >= deadline {
            return changes.paths;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[test]
fn file_changes_are_reported_promptly() {
    let root = ScratchDir::new("root");
    // Keep the daemon log outside the watched root so writes to it don't
    // register as spurious file changes.
    let log_dir = ScratchDir::new("log");
    let log_file = log_dir.path().join("dfind.log");

    let dfind = start_daemon(root.path(), log_file);

    runtime().block_on(async {
        assert_eq!(
            crate::wait_until_initialized(&dfind, Some(Duration::from_secs(10)))
                .await
                .expect("dfind init handshake"),
            None,
        );

        // Nothing has changed yet: the root is a fresh empty directory and
        // watching is active by the time initialization completes.
        let initial = crate::get_changes(&dfind)
            .await
            .expect("get_changes failed");
        assert_eq!(initial.watcher_error, None);
        assert!(
            initial.paths.is_empty(),
            "unexpected initial changes: {initial:?}"
        );

        // Create a file under the watched root; the watcher must report it.
        let watched = root.path().join("watched_file.js");
        std::fs::write(&watched, "// initial\n").expect("write watched file");
        let changes = poll_until_change(&dfind, "watched_file.js", Duration::from_secs(10)).await;
        assert!(
            changes.iter().any(|p| p.ends_with("watched_file.js")),
            "dfind did not report the created file within the timeout. This is \
             the regression for the busy-spin bug where the daemon flooded the \
             response channel with empty updates and buried real changes. \
             Got: {:?}",
            changes
        );

        // A second edit must also be reported -- the daemon keeps blocking on
        // real poll requests rather than spinning and draining nothing.
        std::fs::write(&watched, "// edited\n").expect("rewrite watched file");
        let changes = poll_until_change(&dfind, "watched_file.js", Duration::from_secs(10)).await;
        assert!(
            changes.iter().any(|p| p.ends_with("watched_file.js")),
            "dfind did not report the second edit within the timeout. Got: {:?}",
            changes
        );
    });

    crate::stop(&dfind);
}

#[test]
fn change_reads_wait_for_the_reply_without_a_deadline() {
    let root = ScratchDir::new("root");
    let log_dir = ScratchDir::new("log");
    let dfind = start_daemon(root.path(), log_dir.path().join("dfind.log"));

    runtime().block_on(async {
        // The init handshake reads with a deadline, which stays set on the channel.
        assert_eq!(
            crate::wait_until_initialized(&dfind, Some(Duration::from_secs(10)))
                .await
                .expect("dfind init handshake"),
            None,
        );
        let changes = crate::get_changes(&dfind)
            .await
            .expect("get_changes failed");
        assert_eq!(changes.watcher_error, None);
    });

    // A read that timed out would leave its reply queued behind the next request, so a slow reply
    // must be waited for rather than turned into a watcher failure.
    let read_timeout = {
        let guard = dfind.inner.lock().expect("dfind handle mutex poisoned");
        let handle = guard.as_ref().expect("the daemon is still running");
        descr_of_in_channel(&handle.channels.0)
            .read_timeout()
            .expect("read the channel's timeout")
    };
    assert_eq!(
        read_timeout, None,
        "change replies are read without a deadline"
    );

    crate::stop(&dfind);
}

#[test]
fn a_daemon_that_exits_fails_the_change_read() {
    let root = ScratchDir::new("root");
    let log_dir = ScratchDir::new("log");
    let dfind = start_daemon(root.path(), log_dir.path().join("dfind.log"));

    runtime().block_on(async {
        assert_eq!(
            crate::wait_until_initialized(&dfind, Some(Duration::from_secs(10)))
                .await
                .expect("dfind init handshake"),
            None,
        );
        {
            let mut guard = dfind.inner.lock().expect("dfind handle mutex poisoned");
            let handle = guard.as_mut().expect("the daemon is still running");
            handle.child.kill().expect("kill the dfind daemon");
            handle.child.wait().expect("reap the dfind daemon");
        }
        // The closed channel ends the read (no deadline needed) and fails it.
        assert!(
            matches!(
                crate::get_changes(&dfind).await,
                Err(crate::Error::Protocol(_))
            ),
            "a change read from an exited daemon fails"
        );
    });

    crate::stop(&dfind);
}

#[test]
fn missing_external_root_is_unhealthy_but_other_roots_still_report_changes() {
    let project = ScratchDir::new("project");
    let outside = ScratchDir::new("outside");
    let missing = outside.path().join("generated");
    let dfind = crate::init(
        DaemonFds {
            log_file: outside.path().join("dfind.log"),
        },
        InitArgs {
            scuba_table: "flow_test".to_string(),
            roots: vec![project.path().to_path_buf(), missing.clone()],
        },
    )
    .expect("spawn dfind");

    let (error, observed) = runtime().block_on(async {
        let error = crate::wait_until_initialized(&dfind, Some(Duration::from_secs(10)))
            .await
            .expect("missing include must not kill dfind")
            .expect("missing include must not be reported as healthy");
        let initial = crate::get_changes(&dfind).await.expect("initial poll");
        assert_eq!(initial.watcher_error.as_deref(), Some(error.as_str()));
        assert!(initial.paths.is_empty());

        tokio::fs::create_dir(&missing)
            .await
            .expect("create generated include");
        let path = project.path().join("watched.js");
        tokio::fs::write(path, "// changed")
            .await
            .expect("edit covered root");
        let deadline = Instant::now() + Duration::from_secs(10);
        let observed = loop {
            let batch = crate::get_changes(&dfind).await.expect("poll dfind");
            assert_eq!(batch.watcher_error.as_deref(), Some(error.as_str()));
            if batch.paths.iter().any(|path| path.ends_with("watched.js")) {
                break true;
            }
            if Instant::now() >= deadline {
                break false;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        (error, observed)
    });

    crate::stop(&dfind);
    assert!(error.contains(&format!("{missing:?}")), "{error}");
    assert!(error.contains("failed to watch"), "{error}");
    assert!(
        observed,
        "watcher did not report an edit under the healthy root"
    );
}
