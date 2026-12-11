/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::time::Duration;
use std::time::Instant;

use flow_common_vcs::git;
use flow_common_vcs::hg;
use flow_common_vcs::vcs::Vcs;
use flow_common_vcs::vcs::{self};
use flow_common_vcs::vcs_utils;
use flow_server_env::monitor_prot;
use flow_server_env::monitor_prot::FileWatcherMetadata;
use flow_tokio_runtime::handle;

use crate::flow_server_monitor_options;
use crate::status_stream;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExitReason {
    WatcherStopped,
    WatcherDied,
    WatcherMissedChanges,
}

pub struct ChangesCondition {
    changed: AtomicBool,
    notify: tokio::sync::Notify,
}

impl ChangesCondition {
    fn new() -> Self {
        Self {
            changed: AtomicBool::new(false),
            notify: tokio::sync::Notify::new(),
        }
    }

    fn notify_changed(&self) {
        self.changed.store(true, Ordering::Release);
        self.notify.notify_waiters();
    }

    async fn wait(&self) {
        loop {
            let notified = self.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.changed.swap(false, Ordering::AcqRel) {
                return;
            }
            notified.await;
        }
    }
}

// TODO - Push-based API for dfind. While the FileWatcher API is push based, dfind is faking it
// by polling every seconds.
//
// If we decide we care about this, we could Build DfindServerLwt which can listen for events and
// write messages at the same time (we don't want to block the file watching if the writes block)
// OCaml's `FileWatcher.watcher` is a class with `val mutable` fields and
// per-instance `Lwt_mutex` for internal serialization. Rust expresses the same
// shape with `&self` methods plus interior mutability inside each impl. This
// avoids requiring callers to hold an outer `tokio::sync::Mutex<AnyWatcher>`,
// which would deadlock the polling loop against the command loop (the polling
// loop sleeps inside `wait_for_changed_files`; the command loop needs the
// watcher on every client request).
/// Why `Watcher::sync_to_now` could not confirm the subsequent read will reflect the current
/// on-disk state. Both variants are fail-closed: the caller surfaces the error instead of serving a
/// possibly-stale read.
#[derive(Debug, thiserror::Error)]
pub enum SyncToNowError {
    /// The watcher did not catch up to the on-disk state within the caller's timeout.
    #[error("file watcher did not catch up within {0:?}")]
    Timeout(Duration),
    /// A watcher operation failed while catching up.
    #[error("file watcher sync failed: {0}")]
    Failed(String),
}

pub trait Watcher: Send + Sync {
    fn name(&self) -> &str;
    fn debug(&self) -> bool;
    fn start_init(&self);
    fn wait_for_init(
        &self,
        timeout: Option<f64>,
    ) -> impl std::future::Future<Output = Result<(), String>> + Send;
    fn get_and_clear_changed_files(
        &self,
    ) -> impl std::future::Future<Output = (BTreeSet<String>, Option<FileWatcherMetadata>, bool)> + Send;
    fn wait_for_changed_files(&self) -> impl std::future::Future<Output = ()> + Send;
    /// Catch the watcher up to the current on-disk state before a read (opt-in via
    /// `--wait-for-filesystem`), within `timeout`. `Err` means the catch-up could not be confirmed,
    /// so the caller fails closed rather than serve a stale read. A watcher that cannot catch up
    /// keeps this default, which fails.
    fn sync_to_now(
        &self,
        _timeout: Duration,
    ) -> impl std::future::Future<Output = Result<(), SyncToNowError>> + Send {
        let reason = format!("the {} file watcher cannot catch up on demand", self.name());
        async move { Err(SyncToNowError::Failed(reason)) }
    }
    fn stop(&self) -> impl std::future::Future<Output = ()> + Send;
    fn waitpid(&self) -> impl std::future::Future<Output = ExitReason> + Send;
    fn getpid(&self) -> Option<i32>;
}

pub struct Dummy;

impl Dummy {
    pub fn new() -> Self {
        Dummy
    }
}

impl Watcher for Dummy {
    fn name(&self) -> &str {
        "dummy"
    }
    fn debug(&self) -> bool {
        false
    }
    fn start_init(&self) {}
    async fn wait_for_init(&self, _timeout: Option<f64>) -> Result<(), String> {
        Ok(())
    }
    async fn get_and_clear_changed_files(
        &self,
    ) -> (BTreeSet<String>, Option<FileWatcherMetadata>, bool) {
        (BTreeSet::new(), None, false)
    }
    async fn wait_for_changed_files(&self) {}
    // With no watching, there is nothing to catch up on.
    async fn sync_to_now(&self, _timeout: Duration) -> Result<(), SyncToNowError> {
        Ok(())
    }
    async fn stop(&self) {}
    async fn waitpid(&self) -> ExitReason {
        std::future::pending().await
    }
    fn getpid(&self) -> Option<i32> {
        None
    }
}
#[cfg(test)]
mod sync_to_now_default_tests {
    use super::*;

    /// A watcher that does not implement `sync_to_now`.
    struct NoCatchUp;

    impl Watcher for NoCatchUp {
        fn name(&self) -> &str {
            "no-catch-up"
        }
        fn debug(&self) -> bool {
            false
        }
        fn start_init(&self) {}
        async fn wait_for_init(&self, _timeout: Option<f64>) -> Result<(), String> {
            Ok(())
        }
        async fn get_and_clear_changed_files(
            &self,
        ) -> (BTreeSet<String>, Option<FileWatcherMetadata>, bool) {
            (BTreeSet::new(), None, false)
        }
        async fn wait_for_changed_files(&self) {}
        async fn stop(&self) {}
        async fn waitpid(&self) -> ExitReason {
            std::future::pending().await
        }
        fn getpid(&self) -> Option<i32> {
            None
        }
    }

    #[tokio::test]
    async fn a_watcher_without_catch_up_fails_the_read() {
        assert!(
            matches!(
                NoCatchUp.sync_to_now(Duration::from_secs(1)).await,
                Err(SyncToNowError::Failed(_))
            ),
            "a watcher that cannot catch up must not report success"
        );
    }

    #[tokio::test]
    async fn no_watching_has_nothing_to_catch_up_on() {
        assert!(Dummy.sync_to_now(Duration::from_secs(1)).await.is_ok());
    }
}

pub async fn changes_since_mergebase(
    mergebase_with: &str,
    watch_paths: &[PathBuf],
) -> BTreeSet<String> {
    fn fold_relative_paths(
        mut acc: BTreeSet<String>,
        root: &std::path::Path,
        paths: &[String],
    ) -> BTreeSet<String> {
        for change in paths {
            let path = root.join(change).to_string_lossy().to_string();
            acc.insert(path);
        }
        acc
    }

    async fn files_changed_since_mergebase_with(
        vcs: Vcs,
        root: &std::path::Path,
        mergebase_with: &str,
    ) -> Result<(String, Vec<String>), vcs_utils::ErrorStatus> {
        let root_str = root.to_string_lossy().to_string();
        match vcs {
            Vcs::Git => {
                git::files_changed_since_mergebase_with(Some(&root_str), mergebase_with).await
            }
            Vcs::Hg => {
                hg::files_changed_since_mergebase_with(Some(&root_str), mergebase_with).await
            }
        }
    }

    async fn fold_files_changed_since_mergebase_with(
        acc: BTreeSet<String>,
        vcs: Vcs,
        root: &std::path::Path,
        mergebase_with: &str,
    ) -> BTreeSet<String> {
        let vcs_name = vcs::name(vcs);
        match files_changed_since_mergebase_with(vcs, root, mergebase_with).await {
            Err(_) => {
                flow_hh_logger::error!(
                    "Not checking changes since mergebase! {} failed to determine the initial mergebase.",
                    vcs_name
                );
                acc
            }
            Ok((mergebase, changes)) => {
                flow_hh_logger::info!(
                    "{} reports the initial mergebase as {:?}, and {} changes",
                    vcs_name,
                    mergebase,
                    changes.len()
                );
                fold_relative_paths(acc, root, &changes)
            }
        }
    }

    async fn helper(
        mergebase_with: &str,
        mut seen_roots: BTreeSet<String>,
        mut acc: BTreeSet<String>,
        paths: &[PathBuf],
    ) -> BTreeSet<String> {
        for path in paths {
            match vcs::find_root(None, path) {
                Some((vcs, root)) => {
                    let root_str = root.to_string_lossy().to_string();
                    if seen_roots.contains(&root_str) {
                    } else {
                        seen_roots.insert(root_str);
                        acc = fold_files_changed_since_mergebase_with(
                            acc,
                            vcs,
                            &root,
                            mergebase_with,
                        )
                        .await;
                    }
                }
                None => {}
            }
        }
        acc
    }

    helper(
        mergebase_with,
        BTreeSet::new(),
        BTreeSet::new(),
        watch_paths,
    )
    .await
}

/// Query VCS for the current mergebase hash.
pub async fn query_mergebase(
    root: &std::path::Path,
    mergebase_with: &str,
) -> Result<String, String> {
    match vcs::find_root(None, root) {
        None => Err("no VCS root found".to_string()),
        Some((vcs, vcs_root)) => {
            let cwd = vcs_root.to_string_lossy().to_string();
            let result = match vcs {
                Vcs::Hg => hg::merge_base(Some(&cwd), ".", mergebase_with).await,
                Vcs::Git => git::merge_base(Some(&cwd), mergebase_with, "HEAD").await,
            };
            match result {
                Ok(hash) => Ok(hash),
                Err(vcs_utils::ErrorStatus::NotInstalled { path }) => {
                    Err(format!("VCS not installed at {}", path))
                }
                Err(vcs_utils::ErrorStatus::Errored(msg)) => Err(msg),
            }
        }
    }
}

pub mod watchman_file_watcher {
    use super::*;

    pub struct EnvShared {
        pub files: BTreeSet<String>,
        pub metadata: FileWatcherMetadata,
        pub is_initial: bool,
    }

    pub struct Env {
        pub instance: Arc<tokio::sync::Mutex<Option<flow_watchman::Env>>>,
        pub shared: Arc<std::sync::Mutex<EnvShared>>,
        pub listening_thread: Arc<tokio::sync::Mutex<Option<tokio::task::JoinHandle<ExitReason>>>>,
        pub changes_condition: Arc<ChangesCondition>,
        pub init_settings: flow_watchman::InitSettings,
    }

    pub mod watchman_listen_loop {
        use super::*;

        pub fn should_pause() -> bool {
            true
        }

        pub fn extract_hg_update_metadata(
            metadata: Option<&serde_json::Value>,
        ) -> (String, String) {
            match metadata {
                None => ("<UNKNOWN>".to_string(), "<UNKNOWN REV>".to_string()),
                Some(metadata) => {
                    let distance = match metadata.get("distance") {
                        Some(serde_json::Value::String(s)) => s.clone(),
                        Some(serde_json::Value::Number(n)) => n.to_string(),
                        _ => "<UNKNOWN>".to_string(),
                    };
                    let rev = match metadata.get("rev") {
                        Some(serde_json::Value::String(s)) => s.clone(),
                        _ => "<UNKNOWN REV>".to_string(),
                    };
                    (distance, rev)
                }
            }
        }

        pub fn log_state_enter(name: &str, metadata: Option<&serde_json::Value>) {
            let data = metadata.map(|m| m.to_string()).unwrap_or_default();
            flow_event_logger::file_watcher_event_started(name, &data);
        }

        pub fn log_state_leave(name: &str, metadata: Option<&serde_json::Value>) {
            let data = metadata.map(|m| m.to_string()).unwrap_or_default();
            flow_event_logger::file_watcher_event_finished(name, &data);
        }

        pub fn broadcast(env: &Env) {
            let shared = env.shared.lock().unwrap();
            if !shared.files.is_empty() || shared.metadata.missed_changes {
                env.changes_condition.notify_changed();
            }
        }

        pub async fn main(env: &Env) -> Result<(), flow_watchman::Failure> {
            let instance = {
                let mut guard = env.instance.lock().await;
                guard.take().expect("watchman instance missing")
            };
            let (instance, pushed_changes) = match flow_watchman::get_changes(instance).await {
                Ok((instance, pushed_changes)) => (instance, pushed_changes),
                Err(flow_watchman::Failure::Dead) => return Err(flow_watchman::Failure::Dead),
                Err(flow_watchman::Failure::Restarted) => {
                    status_stream::file_watcher_deferred("Watchman restart".to_string());
                    flow_hh_logger::error!(
                        "Watchman get_changes returned Restarted but env was consumed; treating as Dead"
                    );
                    return Err(flow_watchman::Failure::Dead);
                }
            };
            *env.instance.lock().await = Some(instance);
            match pushed_changes {
                flow_watchman::PushedChanges::FilesChanged {
                    changes,
                    changed_mergebase,
                } => {
                    // this event tells us all the files that changed. if changed_mergebase,
                    // then some of these changes are upstream files. we could avoid rechecking
                    // them if we re-init. we signal this by setting changed_mergebase.
                    {
                        let mut shared = env.shared.lock().unwrap();
                        shared.files.extend(changes);
                        let metadata = FileWatcherMetadata {
                            changed_mergebase,
                            missed_changes: false,
                        };
                        shared.metadata =
                            flow_monitor_rpc::monitor_prot::merge_file_watcher_metadata(
                                &shared.metadata,
                                &metadata,
                            );
                    }
                    broadcast(env);
                    Ok(())
                }
                flow_watchman::PushedChanges::MissedChanges {
                    prev_mergebase,
                    mergebase,
                    changes_since_mergebase,
                } => {
                    // When watchman restarts, we miss any filesystem changes that might happen while it's
                    // down. Likewise, if so many files change that Watchman's underlying file watchers
                    // can't keep up, it acts like it restarted. To re-synchronize, we need to recheck
                    // all of the files that could have changed while it wasn't watching:
                    //
                    // 1) a file that was previously unchanged is now changed
                    // 2) a changed file changed again
                    // 3) a previously changed file was reverted
                    // 4) the mergebase changed, changing some committed files
                    //
                    // Since watchman told us the changes since mergebase, we know about (1) and (2).
                    // We handle (3) by setting [missed_changes = true], which triggers a recheck of
                    // all focused (i.e. previously changed) files. But we can't incrementally
                    // handle (4): watchman can't tell us all the files that changed between the two
                    // mergebase commits (`hg` can, but it's not worth implementing this).
                    let changed_mergebase = prev_mergebase != mergebase;
                    if changed_mergebase {
                        flow_hh_logger::info!(
                            "Watchman missed changes, and the mergebase changed from {:?} to {:?}.",
                            prev_mergebase,
                            mergebase
                        );
                    } else {
                        flow_hh_logger::info!(
                            "Watchman missed changes, but the mergebase didn't change."
                        );
                    }
                    flow_hh_logger::info!(
                        "Watchman reports {} files have changed since the mergebase",
                        changes_since_mergebase.len()
                    );
                    {
                        let mut shared = env.shared.lock().unwrap();
                        shared.files.extend(changes_since_mergebase);
                        let metadata = FileWatcherMetadata {
                            changed_mergebase: Some(changed_mergebase),
                            missed_changes: true,
                        };
                        shared.metadata =
                            flow_monitor_rpc::monitor_prot::merge_file_watcher_metadata(
                                &shared.metadata,
                                &metadata,
                            );
                    }
                    broadcast(env);
                    Ok(())
                }
                flow_watchman::PushedChanges::StateEnter(name, metadata) => {
                    if name == "hg.update" {
                        let (distance, rev) = extract_hg_update_metadata(metadata.as_ref());
                        log_state_enter(&name, metadata.as_ref());
                        flow_hh_logger::info!(
                            "Watchman reports an hg.update just started. Moving {} revs from {}",
                            distance,
                            rev
                        );
                    } else if env.init_settings.defer_states.iter().any(|s| s == &name) {
                        log_state_enter(&name, metadata.as_ref());
                        flow_hh_logger::info!(
                            "Watchman reports {} just started. Filesystem notifications are paused.",
                            name
                        );
                        status_stream::file_watcher_deferred(name);
                    }
                    Ok(())
                }
                flow_watchman::PushedChanges::StateLeave(name, metadata) => {
                    if name == "hg.update" {
                        let (distance, rev) = extract_hg_update_metadata(metadata.as_ref());
                        log_state_leave(&name, metadata.as_ref());
                        flow_hh_logger::info!(
                            "Watchman reports an hg.update just finished. Moved {} revs to {}",
                            distance,
                            rev
                        );
                    } else if env.init_settings.defer_states.iter().any(|s| s == &name) {
                        log_state_leave(&name, metadata.as_ref());
                        flow_hh_logger::info!(
                            "Watchman reports {} ended. Filesystem notifications resumed.",
                            name
                        );
                        status_stream::file_watcher_ready();
                    }
                    Ok(())
                }
            }
        }

        pub fn catch(failure: &flow_watchman::Failure) -> flow_watchman::Failure {
            match failure {
                flow_watchman::Failure::Dead | flow_watchman::Failure::Restarted => {
                    flow_hh_logger::error!("Watchman unavailable. Exiting...");
                    failure.clone()
                }
            }
        }
    }

    pub async fn listen(env: Arc<Env>) -> ExitReason {
        loop {
            match watchman_listen_loop::main(&env).await {
                Ok(()) => {}
                Err(failure) => {
                    let failure = watchman_listen_loop::catch(&failure);
                    return match failure {
                        flow_watchman::Failure::Dead => ExitReason::WatcherDied,
                        flow_watchman::Failure::Restarted => ExitReason::WatcherMissedChanges,
                    };
                }
            }
        }
    }

    pub struct Watchman {
        // Wrapped behind interior mutability so methods can take `&self`,
        // matching OCaml's class-based shape with implicit field mutation.
        env: std::sync::Mutex<Option<Arc<Env>>>,
        init_thread: std::sync::Mutex<
            Option<tokio::task::JoinHandle<Result<(flow_watchman::Env, BTreeSet<String>), String>>>,
        >,
        init_settings: std::sync::Mutex<Option<flow_watchman::InitSettings>>,
        mergebase_with: String,
        server_options: flow_common::options::Options,
        watchman_options: flow_server_monitor_options::WatchmanOptions,
    }

    impl Watchman {
        pub fn new(
            mergebase_with: String,
            server_options: flow_common::options::Options,
            watchman_options: flow_server_monitor_options::WatchmanOptions,
        ) -> Self {
            Watchman {
                env: std::sync::Mutex::new(None),
                init_thread: std::sync::Mutex::new(None),
                init_settings: std::sync::Mutex::new(None),
                mergebase_with,
                server_options,
                watchman_options,
            }
        }

        fn get_env(&self) -> Arc<Env> {
            match self.env.lock().unwrap().as_ref() {
                None => panic!("Watchman was not initialized"),
                Some(env) => env.clone(),
            }
        }

        pub fn get_env_for_waitpid(&self) -> Arc<Env> {
            self.get_env()
        }

        fn log_watch_spec(&self) {
            let file_options = &self.server_options.file_options;
            let extensions =
                flow_server_file_watcher_spec::file_watcher_spec::get_suffixes(file_options);
            let file_names = flow_server_file_watcher_spec::file_watcher_spec::get_file_names(
                &self.server_options,
            );
            let include_dirs =
                flow_server_file_watcher_spec::file_watcher_spec::get_include_dirs_absolute(
                    &self.server_options,
                );
            flow_hh_logger::info!(
                "Watchman connection established with watch_spec: extensions=[{}], file_names=[{}], include_dirs=[{}], exclude_dirs=[{}]",
                extensions.join(", "),
                file_names.join(", "),
                include_dirs.join(", "),
                flow_server_file_watcher_spec::file_watcher_spec::EXCLUDE_DIRS.join(", ")
            );
        }
    }

    impl Watcher for Watchman {
        fn name(&self) -> &str {
            "watchman"
        }

        fn debug(&self) -> bool {
            self.watchman_options.debug
        }

        fn start_init(&self) {
            let flow_server_monitor_options::WatchmanOptions {
                debug,
                defer_states,
                sync_timeout,
            } = &self.watchman_options;
            let _file_options = &self.server_options.file_options;
            let watchman_expression_terms =
                flow_server_watchman_expression_terms::make(&self.server_options);
            let file_name_terms = Some(flow_server_watchman_expression_terms::file_name_terms(
                &self.server_options,
            ));
            let should_track_mergebase = self.server_options.lazy_mode;
            let settings = flow_watchman::InitSettings {
                debug_logging: *debug,
                defer_states: defer_states.clone(),
                expression_terms: watchman_expression_terms,
                file_name_terms,
                mergebase_with: self.mergebase_with.clone(),
                roots: flow_common::files::watched_paths(&self.server_options.file_options),
                should_track_mergebase,
                // Defer updates during `hg.update` and defer_states
                subscribe_mode: flow_watchman::SubscribeMode::DeferChanges,
                subscription_prefix: "flow_watcher".to_string(),
                sync_timeout: sync_timeout.map(|t| t as i64),
            };
            *self.init_settings.lock().unwrap() = Some(settings.clone());
            *self.init_thread.lock().unwrap() =
                Some(handle().spawn(async move { flow_watchman::init(settings).await }));
        }

        async fn wait_for_init(&self, timeout: Option<f64>) -> Result<(), String> {
            let init_thread = self
                .init_thread
                .lock()
                .unwrap()
                .take()
                .expect("init_thread should be set");
            let init_settings = self
                .init_settings
                .lock()
                .unwrap()
                .clone()
                .expect("init_settings should be set");
            let go = async move {
                match init_thread.await {
                    Ok(Ok((watchman, files))) => Ok((watchman, files)),
                    Ok(Err(msg)) => Err(msg),
                    Err(join_err) => {
                        let msg = format!("Failed to initialize watchman: {}", join_err);
                        flow_event_logger::watchman_uncaught_failure(&msg);
                        Err(msg)
                    }
                }
            };
            let result = match timeout {
                Some(timeout) => {
                    match tokio::time::timeout(Duration::from_secs_f64(timeout), go).await {
                        Ok(r) => r,
                        Err(_) => {
                            Err("Failed to initialize watchman: Watchman timed out".to_string())
                        }
                    }
                }
                None => go.await,
            };
            match result {
                Ok((watchman, files)) => {
                    if self.watchman_options.debug {
                        self.log_watch_spec();
                    }
                    let shared = Arc::new(std::sync::Mutex::new(EnvShared {
                        files,
                        metadata: monitor_prot::empty_file_watcher_metadata(),
                        is_initial: true,
                    }));
                    let new_env = Arc::new(Env {
                        instance: Arc::new(tokio::sync::Mutex::new(Some(watchman))),
                        shared,
                        listening_thread: Arc::new(tokio::sync::Mutex::new(None)),
                        changes_condition: Arc::new(ChangesCondition::new()),
                        init_settings,
                    });
                    let listen_env = new_env.clone();
                    let listening = handle().spawn(async move { listen(listen_env).await });
                    *new_env.listening_thread.lock().await = Some(listening);
                    *self.env.lock().unwrap() = Some(new_env);
                    Ok(())
                }
                Err(msg) => Err(msg),
            }
        }

        async fn get_and_clear_changed_files(
            &self,
        ) -> (BTreeSet<String>, Option<FileWatcherMetadata>, bool) {
            // Should we throw away metadata even if files is empty? glevi thinks that's fine, since we
            // probably don't care about hg updates or mergebase changing if no files were affected
            let env = self.get_env();
            let mut shared = env.shared.lock().unwrap();
            let ret = (
                std::mem::take(&mut shared.files),
                Some(shared.metadata.clone()),
                shared.is_initial,
            );
            shared.metadata = monitor_prot::empty_file_watcher_metadata();
            shared.is_initial = false;
            ret
        }

        async fn wait_for_changed_files(&self) {
            let env = self.get_env();
            env.changes_condition.wait().await;
        }

        async fn stop(&self) {
            // Flow doesn't own the watchman process, so it's not Flow's job to stop the watchman
            // process. What we can do, though, is stop listening to the messages
            let env = self.get_env();
            flow_hh_logger::info!("Canceling Watchman listening thread & closing connection");
            if let Some(handle) = env.listening_thread.lock().await.take() {
                handle.abort();
            }
            if let Some(instance) = env.instance.lock().await.as_ref() {
                flow_watchman::close(instance).await;
            }
        }

        async fn waitpid(&self) -> ExitReason {
            // If watchman dies, we can start it back up again and use clockspec to make sure we didn't
            // miss anything. So from the point of view of the FileWatcher abstraction, watchman never
            // dies and this method can just wait forever.
            //
            // However it's possible that something Really Really Bad might happen to watchman. If
            // the watchman listening thread itself dies, then we need to tell the monitor that this
            // file watcher is dead.
            let env = self.get_env().clone();
            // waitpid should return a thread that resolves when the listening_thread resolves. So why
            // don't we just return the listening_thread?
            //
            // It's because we need to return a cancelable thread. The listening_thread will be fulfilled
            // with [Watcher_stopped] when it is canceled, rather than rejected with [Lwt.Canceled] like
            // normal. That is the wrong behavior.
            //
            // So how do we wrap the listening_thread in a cancelable thread? By running it
            // asynchronously, having it signal when it resolves, and waiting for the signal
            let handle_opt = env.listening_thread.lock().await.take();
            match handle_opt {
                Some(handle) => match handle.await {
                    Ok(reason) => reason,
                    Err(_join_err) => ExitReason::WatcherStopped,
                },
                None => ExitReason::WatcherStopped,
            }
        }

        fn getpid(&self) -> Option<i32> {
            None
        }
    }
}

pub use watchman_file_watcher::Watchman;

pub mod edenfs_file_watcher {
    use futures::FutureExt;

    use super::*;

    pub struct EnvShared {
        pub files: BTreeSet<String>,
        pub metadata: FileWatcherMetadata,
        pub is_initial: bool,
        pub mergebase: Option<String>,
    }

    pub struct Env {
        pub instance: Arc<tokio::sync::Mutex<flow_edenfs_watcher::Instance>>,
        pub notification_fd: std::os::raw::c_int,
        pub shared: Arc<std::sync::Mutex<EnvShared>>,
        pub listening_thread: Arc<tokio::sync::Mutex<Option<tokio::task::JoinHandle<ExitReason>>>>,
        pub changes_condition: Arc<ChangesCondition>,
        pub root: PathBuf,
        pub mergebase_with: String,
        pub shared_sync: Arc<SharedSync>,
        pub shutdown: flow_edenfs_watcher::ShutdownHandle,
        pub backend_timeout: Duration,
    }

    /// Coordinates concurrent `sync_to_now` callers so EdenFS runs at most one sync at a time. A sync
    /// locks the instance across its journal read and drain, so only one can run; rather than queue a
    /// fresh sync per caller, concurrent `--wait-for-filesystem` callers latch on to the in-flight one
    /// and each returns once a sync has reached its own start point (cf. EdenFS `FileInode`, where
    /// concurrent readers latch on to a single in-progress blob load). `synced_through` is a lower
    /// bound on the instant the latest sync reached — sampled just before it reads the journal, so it
    /// never overstates progress. A later sync subsumes an earlier one, so a caller whose start is
    /// `<= synced_through` is already satisfied. Only the caller running the sync holds the instance
    /// lock; the waiters wait concurrently.
    pub struct SharedSync {
        state: std::sync::Mutex<SharedSyncState>,
        progress: tokio::sync::Notify,
    }

    struct SharedSyncState {
        running: bool,
        synced_through: Option<Instant>,
    }

    /// What a `sync_to_now` caller should do next, decided by [`SharedSync::classify`].
    enum Next {
        /// A completed sync already reached this caller's start; return immediately.
        Satisfied,
        /// No sync is running; this caller runs one.
        Run,
        /// A sync is running; latch on to it and wait for progress.
        Wait,
    }

    impl SharedSync {
        fn new() -> Self {
            Self {
                state: std::sync::Mutex::new(SharedSyncState {
                    running: false,
                    synced_through: None,
                }),
                progress: tokio::sync::Notify::new(),
            }
        }

        /// Decide what a caller that started at `started` should do, marking a sync running if this
        /// caller is the one to run it. A caller whose start is `<= synced_through` is already covered
        /// by a completed sync.
        fn classify(&self, started: Instant) -> Next {
            let mut state = self.state.lock().expect("EdenFS sync state poisoned");
            if state
                .synced_through
                .is_some_and(|reached| reached >= started)
            {
                Next::Satisfied
            } else if !state.running {
                state.running = true;
                Next::Run
            } else {
                Next::Wait
            }
        }

        /// Record how far a successful sync reached (a lower bound sampled before it ran). Monotonic:
        /// never moves `synced_through` backwards.
        fn mark_synced_through(&self, reached: Instant) {
            let mut state = self.state.lock().expect("EdenFS sync state poisoned");
            if state.synced_through.is_none_or(|prev| prev < reached) {
                state.synced_through = Some(reached);
            }
        }

        /// Clear the running flag and wake waiters. Called on every exit of a running sync — including
        /// panic/cancel — so a dropped sync can't leave the barrier busy forever.
        fn finish_run(&self) {
            self.state
                .lock()
                .expect("EdenFS sync state poisoned")
                .running = false;
            self.progress.notify_waiters();
        }
    }

    struct RunGuard(Arc<SharedSync>);

    impl Drop for RunGuard {
        fn drop(&mut self) {
            self.0.finish_run();
        }
    }

    #[derive(Debug, thiserror::Error)]
    enum OperationError {
        #[error("EdenFS operation exceeded its deadline")]
        Deadline,
        #[error("EdenFS watcher is shutting down")]
        Shutdown,
        #[error("EdenFS sync failed before draining changes: {0:?}")]
        SyncFailed(flow_edenfs_watcher::EdenfsWatcherError),
        #[error("EdenFS changes were recovered; freshness request failed: {0:?}")]
        Recovered(flow_edenfs_watcher::EdenfsWatcherError),
        #[error("EdenFS operation failed: {0:?}")]
        Backend(flow_edenfs_watcher::EdenfsWatcherError),
        #[error("EdenFS mergebase lookup failed: {0}")]
        Metadata(String),
        #[error("EdenFS native drain panicked")]
        NativePanic,
        #[error("EdenFS application panicked")]
        ApplyPanic,
        #[error("EdenFS operation task failed: {0}")]
        Task(tokio::task::JoinError),
    }

    struct LookupDeadline(Instant);

    impl LookupDeadline {
        fn new(cap: Duration) -> Self {
            Self(Instant::now() + cap)
        }

        fn instant(&self) -> Instant {
            self.0
        }

        fn expired(&self) -> OperationError {
            OperationError::Metadata("lookup deadline expired".to_owned())
        }

        async fn resolve<T>(
            &self,
            lookup: impl Future<Output = Result<T, OperationError>>,
        ) -> Result<T, OperationError> {
            if Instant::now() >= self.instant() {
                return Err(self.expired());
            }
            let result = tokio::time::timeout_at(self.instant().into(), lookup).await;
            if Instant::now() >= self.instant() {
                return Err(self.expired());
            }
            result.map_err(|_| self.expired())?
        }
    }

    struct OperationOwner {
        shared: Arc<std::sync::Mutex<EnvShared>>,
        changed: Arc<ChangesCondition>,
        run: Option<RunGuard>,
        shutdown: flow_edenfs_watcher::ShutdownHandle,
    }

    impl OperationOwner {
        fn new(env: &Env, run: Option<RunGuard>) -> Self {
            Self {
                shared: env.shared.clone(),
                changed: env.changes_condition.clone(),
                run,
                shutdown: env.shutdown.clone(),
            }
        }
    }

    impl OperationOwner {
        fn observe(&self, result: &Result<(), OperationError>) {
            if self.shutdown.is_requested() {
                return;
            }
            if let Err(err) = result {
                match err {
                    OperationError::Shutdown => {}
                    OperationError::SyncFailed(_) | OperationError::Recovered(_) => {
                        flow_hh_logger::warn!(
                            "EdenFS freshness request failed without new change loss: {err}"
                        );
                    }
                    OperationError::Deadline => {
                        flow_hh_logger::debug!(
                            "Owned EdenFS operation reached its caller deadline"
                        );
                    }
                    _ => {
                        flow_hh_logger::error!("Owned EdenFS operation failed: {err}");
                        {
                            let mut shared = match self.shared.lock() {
                                Ok(shared) => shared,
                                Err(poisoned) => poisoned.into_inner(),
                            };
                            shared.mergebase = None;
                            shared.metadata = monitor_prot::merge_file_watcher_metadata(
                                &shared.metadata,
                                &FileWatcherMetadata {
                                    changed_mergebase: Some(true),
                                    missed_changes: true,
                                },
                            );
                            self.shared.clear_poison();
                        }
                        self.changed.notify_changed();
                    }
                }
            }
        }
    }

    // The task, not its waiter, owns the instance until the native drain and
    // publication have both settled. Waiting for notifications happens before this.
    fn spawn_operation<T, B, D, A, F>(
        instance: Arc<tokio::sync::Mutex<T>>,
        deadline: Option<Instant>,
        drain: D,
        apply: A,
        mut owner: OperationOwner,
    ) -> tokio::task::JoinHandle<Result<(), OperationError>>
    where
        T: Send + 'static,
        B: Send + 'static,
        D: FnOnce(&mut T) -> Result<B, OperationError> + Send + 'static,
        A: FnOnce(Result<B, OperationError>, Instant) -> F + Send + 'static,
        F: Future<Output = Result<(), OperationError>> + Send + 'static,
    {
        tokio::spawn(async move {
            let _reset = owner.run.take();
            let lock = instance.lock_owned();
            let guard = match deadline {
                Some(deadline) => {
                    if Instant::now() >= deadline {
                        return Err(OperationError::Deadline);
                    }
                    tokio::time::timeout_at(deadline.into(), lock)
                        .await
                        .map_err(|_| OperationError::Deadline)?
                }
                None => lock.await,
            };
            if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
                return Err(OperationError::Deadline);
            }
            let reached = Instant::now();
            let native = tokio::task::spawn_blocking(move || {
                let mut guard = guard;
                let batch = if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
                    Err(OperationError::Deadline)
                } else {
                    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        drain(&mut guard)
                    })) {
                        Ok(result) => result,
                        Err(_) => Err(OperationError::NativePanic),
                    }
                };
                (guard, batch)
            })
            .await;
            let (guard, batch) = match native {
                Ok(result) => result,
                Err(err) => {
                    let result = Err(OperationError::Task(err));
                    owner.observe(&result);
                    return result;
                }
            };
            let result = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                apply(batch, reached)
            })) {
                Ok(future) => match std::panic::AssertUnwindSafe(future).catch_unwind().await {
                    Ok(result) => result,
                    Err(_) => Err(OperationError::ApplyPanic),
                },
                Err(_) => Err(OperationError::ApplyPanic),
            };
            owner.observe(&result);
            drop(guard);
            result
        })
    }

    fn sync_before_drain(
        shutdown: &flow_edenfs_watcher::ShutdownHandle,
        deadline: Instant,
        sync: impl FnOnce() -> Result<bool, flow_edenfs_watcher::EdenfsWatcherError>,
    ) -> Result<(), OperationError> {
        if shutdown.is_requested() {
            return Err(OperationError::Shutdown);
        }
        if Instant::now() >= deadline {
            return Err(OperationError::Deadline);
        }
        let caught_up = sync().map_err(|err| {
            if shutdown.is_requested() {
                OperationError::Shutdown
            } else if matches!(err, flow_edenfs_watcher::EdenfsWatcherError::LostChanges(_)) {
                OperationError::Backend(err)
            } else {
                OperationError::SyncFailed(err)
            }
        })?;
        if !caught_up || Instant::now() >= deadline {
            return Err(OperationError::Deadline);
        }
        Ok(())
    }

    async fn finish_sync_result<A, R, AF, RF>(
        batch: Result<Vec<flow_edenfs_watcher::Changes>, OperationError>,
        apply: A,
        recover: R,
    ) -> Result<(), OperationError>
    where
        A: FnOnce(Vec<flow_edenfs_watcher::Changes>) -> AF,
        R: FnOnce(flow_edenfs_watcher::EdenfsWatcherError) -> RF,
        AF: Future<Output = Result<(), OperationError>>,
        RF: Future<Output = Result<(), OperationError>>,
    {
        match batch {
            Ok(changes) => apply(changes).await,
            Err(OperationError::Backend(err)) => {
                recover(err.clone()).await?;
                Err(OperationError::Recovered(err))
            }
            Err(err) => Err(err),
        }
    }

    async fn await_sync(
        operation: tokio::task::JoinHandle<Result<(), OperationError>>,
        deadline: Instant,
        timeout: Duration,
    ) -> Result<(), SyncToNowError> {
        let result = tokio::time::timeout_at(deadline.into(), operation).await;
        if Instant::now() >= deadline {
            return Err(SyncToNowError::Timeout(timeout));
        }
        match result {
            Err(_) | Ok(Ok(Err(OperationError::Deadline))) => Err(SyncToNowError::Timeout(timeout)),
            Ok(Ok(Ok(()))) => Ok(()),
            Ok(Ok(Err(err))) => Err(SyncToNowError::Failed(err.to_string())),
            Ok(Err(err)) => Err(SyncToNowError::Failed(format!("EdenFS task failed: {err}"))),
        }
    }

    #[cfg(test)]
    mod shared_sync_tests {
        use super::*;

        #[test]
        fn coalesces_completed_runs() {
            let shared_sync = SharedSync::new();
            // Explicit, ordered instants -- don't rely on `Instant::now()` resolution between calls.
            let base = Instant::now();
            let early = base;
            let mid = base + Duration::from_millis(10);
            let reached = base + Duration::from_millis(20);
            let late = base + Duration::from_millis(30);

            // One caller runs the sync; a concurrent caller latches on (waits) rather than starting a
            // second one.
            assert!(matches!(shared_sync.classify(early), Next::Run));
            assert!(matches!(shared_sync.classify(mid), Next::Wait));

            // It reaches `reached` and finishes; every caller whose start is <= reached is satisfied.
            shared_sync.mark_synced_through(reached);
            shared_sync.finish_run();
            assert!(matches!(shared_sync.classify(early), Next::Satisfied));
            assert!(matches!(shared_sync.classify(mid), Next::Satisfied));

            // A caller that started after the last sync reached is not covered -> it runs a fresh one.
            assert!(matches!(shared_sync.classify(late), Next::Run));

            // A failed completed run releases ownership without recording progress.
            // Cancellation of its waiter is covered by the owned-operation tests below.
            shared_sync.finish_run();
            assert!(matches!(shared_sync.classify(late), Next::Run));
        }
    }

    #[cfg(test)]
    mod operation_tests {
        use tokio::sync::oneshot;

        use super::*;

        /// Bounds waits for an owner that must settle. Generous because a panicking owner first
        /// captures a backtrace, which takes over a second on Windows.
        const OWNER_SETTLES: Duration = Duration::from_secs(30);

        fn spawn_operation<T, B, D, A, F>(
            instance: Arc<tokio::sync::Mutex<T>>,
            deadline: Option<Instant>,
            drain: D,
            apply: A,
        ) -> tokio::task::JoinHandle<Result<(), OperationError>>
        where
            T: Send + 'static,
            B: Send + 'static,
            D: FnOnce(&mut T) -> Result<B, OperationError> + Send + 'static,
            A: FnOnce(Result<B, OperationError>, Instant) -> F + Send + 'static,
            F: Future<Output = Result<(), OperationError>> + Send + 'static,
        {
            super::spawn_operation(
                instance,
                deadline,
                drain,
                apply,
                OperationOwner {
                    shared: shared(),
                    changed: Arc::new(ChangesCondition::new()),
                    shutdown: flow_edenfs_watcher::ShutdownHandle::new(),
                    run: None,
                },
            )
        }

        fn shared() -> Arc<std::sync::Mutex<EnvShared>> {
            Arc::new(std::sync::Mutex::new(EnvShared {
                files: BTreeSet::new(),
                metadata: monitor_prot::empty_file_watcher_metadata(),
                is_initial: false,
                mergebase: Some("initial".to_owned()),
            }))
        }

        fn batch(mergebase: &str) -> Vec<flow_edenfs_watcher::Changes> {
            vec![flow_edenfs_watcher::Changes::CommitDistanceExceeded {
                from_commit: "before".to_owned(),
                to_commit: "after".to_owned(),
                mergebase: mergebase.to_owned(),
                changes_since_mergebase: vec![format!("{mergebase}.js")],
            }]
        }

        fn publish(shared: &std::sync::Mutex<EnvShared>, batch: Vec<flow_edenfs_watcher::Changes>) {
            edenfs_listen_loop::publish_changes(shared, &batch, None);
        }

        #[tokio::test]
        async fn drain_and_metadata_publication_are_one_ordered_operation() {
            let instance = Arc::new(tokio::sync::Mutex::new(()));
            let shared = shared();
            let (drained, drained_rx) = oneshot::channel();
            let (release, release_rx) = oneshot::channel();
            let old_shared = shared.clone();
            let old = spawn_operation(
                instance.clone(),
                None,
                |_| Ok(batch("old")),
                move |batch, _| async move {
                    drained.send(()).expect("test is waiting for the drain");
                    release_rx.await.expect("test releases publication");
                    publish(&old_shared, batch?);
                    Ok(())
                },
            );
            drained_rx.await.expect("old batch reached publication");
            assert!(
                instance.try_lock().is_err(),
                "drain guard must survive apply's await"
            );
            let new_shared = shared.clone();
            let new = spawn_operation(
                instance.clone(),
                None,
                |_| Ok(batch("new")),
                move |batch, _| async move {
                    publish(&new_shared, batch?);
                    Ok(())
                },
            );
            release.send(()).expect("old publication is waiting");
            old.await
                .expect("old task completes")
                .expect("old operation succeeds");
            new.await
                .expect("new task completes")
                .expect("new operation succeeds");
            let shared = shared.lock().expect("test shared state");
            assert_eq!(shared.mergebase.as_deref(), Some("new"));
            assert_eq!(
                shared.files,
                BTreeSet::from(["old.js".to_owned(), "new.js".to_owned()])
            );
            assert_eq!(shared.metadata.changed_mergebase, Some(true));
            assert!(shared.metadata.missed_changes);
        }

        #[tokio::test]
        async fn cancelled_waiter_keeps_native_and_apply_owned() {
            let instance = Arc::new(tokio::sync::Mutex::new(()));
            let shared = shared();
            let sync = Arc::new(SharedSync::new());
            let started = Instant::now();
            assert!(matches!(sync.classify(started), Next::Run));
            let run_guard = RunGuard(sync.clone());
            let (native_started, native_started_rx) = oneshot::channel();
            let (release_native, release_native_rx) = std::sync::mpsc::channel();
            let (apply_started, apply_started_rx) = oneshot::channel();
            let (release_apply, release_apply_rx) = oneshot::channel();
            let apply_shared = shared.clone();
            let apply_sync = sync.clone();
            let deadline = started + Duration::from_secs(5);
            let operation = super::spawn_operation(
                instance.clone(),
                Some(deadline),
                move |_| {
                    native_started.send(()).expect("test waits for native work");
                    release_native_rx.recv().expect("test releases native work");
                    Ok(batch("cancelled"))
                },
                move |batch, reached| async move {
                    apply_started.send(()).expect("test waits for apply");
                    release_apply_rx.await.expect("test releases apply");
                    publish(&apply_shared, batch?);
                    apply_sync.mark_synced_through(reached);
                    Ok(())
                },
                OperationOwner {
                    shared: shared.clone(),
                    changed: Arc::new(ChangesCondition::new()),
                    shutdown: flow_edenfs_watcher::ShutdownHandle::new(),
                    run: Some(run_guard),
                },
            );
            let waiter = tokio::spawn(await_sync(operation, deadline, Duration::from_secs(5)));
            native_started_rx.await.expect("native operation started");
            waiter.abort();
            assert!(waiter.await.expect_err("waiter was aborted").is_cancelled());
            assert!(instance.try_lock().is_err());
            assert!(matches!(sync.classify(started), Next::Wait));
            release_native.send(()).expect("native work remains owned");
            apply_started_rx.await.expect("apply remains owned");
            assert!(instance.try_lock().is_err());
            assert!(matches!(sync.classify(started), Next::Wait));
            let finished = sync.progress.notified();
            tokio::pin!(finished);
            finished.as_mut().enable();
            release_apply.send(()).expect("apply remains owned");
            tokio::time::timeout(OWNER_SETTLES, finished)
                .await
                .expect("owner settles");
            assert!(matches!(sync.classify(started), Next::Satisfied));
            assert_eq!(
                shared
                    .lock()
                    .expect("test shared state")
                    .mergebase
                    .as_deref(),
                Some("cancelled")
            );
            assert!(instance.try_lock().is_ok());
        }

        #[tokio::test]
        async fn expired_waiter_does_not_discard_drained_batch() {
            let instance = Arc::new(tokio::sync::Mutex::new(()));
            let shared = shared();
            let sync = Arc::new(SharedSync::new());
            let started = Instant::now();
            assert!(matches!(sync.classify(started), Next::Run));
            let run_guard = RunGuard(sync.clone());
            let (drained, drained_rx) = oneshot::channel();
            let (release, release_rx) = oneshot::channel();
            let apply_shared = shared.clone();
            let apply_sync = sync.clone();
            let deadline = started + Duration::from_millis(50);
            let operation = super::spawn_operation(
                instance.clone(),
                Some(deadline),
                |_| Ok(batch("expired")),
                move |batch, reached| async move {
                    drained.send(()).expect("test waits for drain");
                    release_rx.await.expect("test releases apply");
                    publish(&apply_shared, batch?);
                    apply_sync.mark_synced_through(reached);
                    Ok(())
                },
                OperationOwner {
                    shared: shared.clone(),
                    changed: Arc::new(ChangesCondition::new()),
                    shutdown: flow_edenfs_watcher::ShutdownHandle::new(),
                    run: Some(run_guard),
                },
            );
            drained_rx.await.expect("batch was drained");
            let result = await_sync(operation, deadline, Duration::from_millis(50)).await;
            assert!(matches!(result, Err(SyncToNowError::Timeout(_))));
            assert!(instance.try_lock().is_err());
            assert!(matches!(sync.classify(started), Next::Wait));
            let finished = sync.progress.notified();
            tokio::pin!(finished);
            finished.as_mut().enable();
            release.send(()).expect("apply survives timeout");
            tokio::time::timeout(OWNER_SETTLES, finished)
                .await
                .expect("owner settles");
            assert_eq!(
                shared
                    .lock()
                    .expect("test shared state")
                    .mergebase
                    .as_deref(),
                Some("expired")
            );
            assert!(matches!(sync.classify(started), Next::Satisfied));
        }

        #[tokio::test]
        async fn lock_deadline_expires_without_running_native_work() {
            let instance = Arc::new(tokio::sync::Mutex::new(()));
            let held = instance.clone().lock_owned().await;
            let deadline = Instant::now() + Duration::from_millis(20);
            let operation = spawn_operation(
                instance,
                Some(deadline),
                |_| -> Result<(), OperationError> { panic!("expired lock must not drain") },
                |batch, _| async move { batch },
            );
            assert!(matches!(
                operation.await.expect("task finishes"),
                Err(OperationError::Deadline)
            ));
            drop(held);
        }

        #[tokio::test]
        async fn mixed_transition_batch_keeps_cache_in_event_order() {
            let shared = shared();
            shared.lock().expect("test state").mergebase = Some("A".to_owned());
            let mut changes = batch("B");
            changes.push(flow_edenfs_watcher::Changes::CommitTransition {
                from_commit: "B".to_owned(),
                to_commit: "A".to_owned(),
                file_changes: vec!["upstream.js".to_owned()],
            });
            let budget = LookupDeadline(Instant::now() + Duration::from_secs(1));
            edenfs_listen_loop::apply_batch(&shared, changes, &budget, async {
                Ok("A".to_owned())
            })
            .await
            .expect("mixed batch applies");
            {
                let mut state = shared.lock().expect("test state");
                assert_eq!(state.mergebase.as_deref(), Some("A"));
                assert!(state.files.contains("B.js"));
                assert!(state.files.contains("upstream.js"));
                state.metadata = monitor_prot::empty_file_watcher_metadata();
            }
            publish(&shared, batch("B"));
            let state = shared.lock().expect("test state");
            assert_eq!(state.mergebase.as_deref(), Some("B"));
            assert_eq!(state.metadata.changed_mergebase, Some(true));
            assert!(
                state.metadata.missed_changes,
                "following long hop requires upstream reinit"
            );
        }

        #[tokio::test]
        async fn stalled_lookup_publishes_conservatively_and_releases_owner() {
            let instance = Arc::new(tokio::sync::Mutex::new(()));
            let shared = shared();
            let apply_shared = shared.clone();
            let operation = super::spawn_operation(
                instance.clone(),
                None,
                |_| {
                    Ok(vec![flow_edenfs_watcher::Changes::CommitTransition {
                        from_commit: "A".to_owned(),
                        to_commit: "B".to_owned(),
                        file_changes: vec!["drained.js".to_owned()],
                    }])
                },
                move |batch, _| async move {
                    let budget = LookupDeadline(Instant::now() + Duration::from_millis(20));
                    edenfs_listen_loop::apply_batch(
                        &apply_shared,
                        batch?,
                        &budget,
                        std::future::pending(),
                    )
                    .await
                },
                OperationOwner {
                    shared: shared.clone(),
                    changed: Arc::new(ChangesCondition::new()),
                    shutdown: flow_edenfs_watcher::ShutdownHandle::new(),
                    run: None,
                },
            );
            let result = operation.await.expect("owner settles");
            assert!(matches!(result, Err(OperationError::Metadata(_))));
            assert!(
                instance.try_lock().is_ok(),
                "stalled lookup cannot monopolize the instance"
            );
            let state = shared.lock().expect("test state");
            assert!(state.files.contains("drained.js"));
            assert!(state.mergebase.is_none());
            assert_eq!(state.metadata.changed_mergebase, Some(true));
            assert!(state.metadata.missed_changes);
        }

        #[tokio::test]
        async fn cancelled_waiter_still_observes_native_or_apply_panic() {
            for native_panic in [true, false] {
                let instance = Arc::new(tokio::sync::Mutex::new(()));
                let shared = shared();
                let sync = Arc::new(SharedSync::new());
                let started = Instant::now();
                assert!(matches!(sync.classify(started), Next::Run));
                let (ready, ready_rx) = oneshot::channel();
                let (release, release_rx) = std::sync::mpsc::channel();
                let apply_shared = shared.clone();
                let operation = super::spawn_operation(
                    instance,
                    None,
                    move |_| {
                        ready.send(()).expect("test waits for native work");
                        release_rx.recv().expect("test releases native work");
                        assert!(!native_panic, "injected native failure");
                        Ok(batch("before-panic"))
                    },
                    move |batch, _| async move {
                        publish(&apply_shared, batch?);
                        panic!("injected apply failure")
                    },
                    OperationOwner {
                        shared: shared.clone(),
                        changed: Arc::new(ChangesCondition::new()),
                        shutdown: flow_edenfs_watcher::ShutdownHandle::new(),
                        run: Some(RunGuard(sync.clone())),
                    },
                );
                let waiter = tokio::spawn(await_sync(
                    operation,
                    started + Duration::from_secs(5),
                    Duration::from_secs(5),
                ));
                ready_rx.await.expect("native work is running");
                waiter.abort();
                assert!(waiter.await.expect_err("waiter cancelled").is_cancelled());
                let finished = sync.progress.notified();
                tokio::pin!(finished);
                finished.as_mut().enable();
                release.send(()).expect("native work still owned");
                tokio::time::timeout(OWNER_SETTLES, finished)
                    .await
                    .expect("failure observed");
                assert!(matches!(sync.classify(started), Next::Run));
                let state = shared.lock().expect("test state");
                assert!(state.mergebase.is_none());
                assert_eq!(state.metadata.changed_mergebase, Some(true));
                assert!(state.metadata.missed_changes);
            }
        }

        #[test]
        fn unknown_long_hop_clears_previous_mergebase_authority() {
            let shared = shared();
            shared.lock().expect("test state").mergebase = Some("B".to_owned());
            publish(&shared, batch(""));
            {
                let mut state = shared.lock().expect("test state");
                assert!(state.mergebase.is_none());
                assert_eq!(state.metadata.changed_mergebase, Some(true));
                state.metadata = monitor_prot::empty_file_watcher_metadata();
            }
            publish(&shared, batch("B"));
            assert_eq!(
                shared
                    .lock()
                    .expect("test state")
                    .metadata
                    .changed_mergebase,
                Some(true)
            );
        }

        #[tokio::test]
        async fn late_failure_recovery_precedes_a_queued_fresh_drain() {
            for apply_failure in [false, true] {
                let instance = Arc::new(tokio::sync::Mutex::new(batch("lost")));
                let shared = shared();
                let (drained, drained_rx) = oneshot::channel();
                let (release, release_rx) = std::sync::mpsc::channel();
                let first = super::spawn_operation(
                    instance.clone(),
                    None,
                    move |queue| {
                        let taken = std::mem::take(queue);
                        drained.send(()).expect("test waits for destructive drain");
                        release_rx.recv().expect("test releases native completion");
                        if apply_failure {
                            Ok(taken)
                        } else {
                            Err(OperationError::Backend(
                                flow_edenfs_watcher::EdenfsWatcherError::EdenfsWatcherError(
                                    "late drain failure".to_owned(),
                                ),
                            ))
                        }
                    },
                    move |batch, _| async move {
                        batch?;
                        Err(OperationError::Metadata("late apply failure".to_owned()))
                    },
                    OperationOwner {
                        shared: shared.clone(),
                        changed: Arc::new(ChangesCondition::new()),
                        shutdown: flow_edenfs_watcher::ShutdownHandle::new(),
                        run: None,
                    },
                );
                drained_rx.await.expect("native queue was drained");
                let deadline = Instant::now() + Duration::from_millis(20);
                assert!(matches!(
                    await_sync(first, deadline, Duration::from_millis(20)).await,
                    Err(SyncToNowError::Timeout(_))
                ));
                let next_shared = shared.clone();
                let next = spawn_operation(
                    instance,
                    None,
                    move |queue| {
                        assert!(queue.is_empty());
                        let state = next_shared.lock().expect("test state");
                        assert!(
                            state.metadata.missed_changes,
                            "fresh drain overtook failure recovery"
                        );
                        assert_eq!(state.metadata.changed_mergebase, Some(true));
                        Ok(())
                    },
                    |batch, _| async move { batch },
                );
                release.send(()).expect("late completion remains owned");
                next.await
                    .expect("next operation settles")
                    .expect("recovery precedes fresh drain");
            }
        }

        #[test]
        fn clean_shutdown_and_non_lossy_sync_failure_preserve_state() {
            let shared = shared();
            let shutdown = flow_edenfs_watcher::ShutdownHandle::new();
            let owner = OperationOwner {
                shared: shared.clone(),
                changed: Arc::new(ChangesCondition::new()),
                run: None,
                shutdown: shutdown.clone(),
            };
            let error =
                sync_before_drain(&shutdown, Instant::now() + Duration::from_secs(1), || {
                    Err(flow_edenfs_watcher::EdenfsWatcherError::EdenfsWatcherError(
                        "transient RPC failure".to_owned(),
                    ))
                })
                .expect_err("sync fails before drain");
            assert!(matches!(error, OperationError::SyncFailed(_)));
            owner.observe(&Err(error));
            assert_eq!(
                shared.lock().expect("test state").mergebase.as_deref(),
                Some("initial")
            );
            assert!(!shared.lock().expect("test state").metadata.missed_changes);
            assert!(!owner.changed.changed.load(Ordering::Acquire));
            shutdown.request();
            owner.observe(&Err(OperationError::Backend(
                flow_edenfs_watcher::EdenfsWatcherError::EdenfsWatcherError("Canceled".to_owned()),
            )));
            assert_eq!(
                shared.lock().expect("test state").mergebase.as_deref(),
                Some("initial")
            );
            assert!(!shared.lock().expect("test state").metadata.missed_changes);
            assert!(!owner.changed.changed.load(Ordering::Acquire));
            assert!(matches!(
                sync_before_drain(
                    &shutdown,
                    Instant::now() + Duration::from_secs(1),
                    || panic!("shutdown must not start sync")
                ),
                Err(OperationError::Shutdown)
            ));
        }

        #[tokio::test]
        async fn completed_loss_recovery_does_not_invalidate_its_mergebase() {
            let shared = shared();
            let recovery_shared = shared.clone();
            let result = finish_sync_result(
                Err(OperationError::Backend(
                    flow_edenfs_watcher::EdenfsWatcherError::LostChanges("remounted".to_owned()),
                )),
                |_| async { panic!("lost changes require recovery, not batch application") },
                move |_| async move {
                    edenfs_listen_loop::publish_lost_changes(&recovery_shared, &Ok("M".to_owned()));
                    Ok(())
                },
            )
            .await;
            assert!(matches!(result, Err(OperationError::Recovered(_))));
            {
                let mut state = shared.lock().expect("test state");
                assert_eq!(state.mergebase.as_deref(), Some("M"));
                assert!(state.metadata.missed_changes);
                state.metadata = monitor_prot::empty_file_watcher_metadata();
            }
            let owner = OperationOwner {
                shared: shared.clone(),
                changed: Arc::new(ChangesCondition::new()),
                run: None,
                shutdown: flow_edenfs_watcher::ShutdownHandle::new(),
            };
            owner.observe(&result);
            assert_eq!(
                shared.lock().expect("test state").mergebase.as_deref(),
                Some("M")
            );
            edenfs_listen_loop::publish_changes(
                &shared,
                &[flow_edenfs_watcher::Changes::CommitTransition {
                    from_commit: "A".to_owned(),
                    to_commit: "B".to_owned(),
                    file_changes: vec![],
                }],
                Some("M"),
            );
            let state = shared.lock().expect("test state");
            assert_ne!(state.metadata.changed_mergebase, Some(true));
            assert!(!state.metadata.missed_changes);
        }

        #[tokio::test]
        async fn metadata_settlement_outlives_a_small_client_budget_without_reinit() {
            let shared = shared();
            let publish_shared = shared.clone();
            let (started, started_rx) = oneshot::channel();
            let (release, release_rx) = oneshot::channel();
            let deadline = Instant::now() + Duration::from_millis(50);
            let operation = super::spawn_operation(
                Arc::new(tokio::sync::Mutex::new(())),
                Some(deadline),
                |_| {
                    Ok(vec![flow_edenfs_watcher::Changes::CommitTransition {
                        from_commit: "A".to_owned(),
                        to_commit: "B".to_owned(),
                        file_changes: vec!["changed.js".to_owned()],
                    }])
                },
                move |batch, _| async move {
                    let budget = LookupDeadline::new(Duration::from_secs(30));
                    edenfs_listen_loop::apply_batch(&publish_shared, batch?, &budget, async {
                        started.send(()).expect("lookup starts");
                        release_rx
                            .await
                            .expect("lookup is released after client timeout");
                        Ok("initial".to_owned())
                    })
                    .await
                },
                OperationOwner {
                    shared: shared.clone(),
                    changed: Arc::new(ChangesCondition::new()),
                    run: None,
                    shutdown: flow_edenfs_watcher::ShutdownHandle::new(),
                },
            );
            started_rx.await.expect("metadata lookup starts");
            let observer = shared.clone();
            let result = await_sync(operation, deadline, Duration::from_millis(50)).await;
            assert!(matches!(result, Err(SyncToNowError::Timeout(_))));
            release.send(()).expect("owner still waits for lookup");
            let settled = Instant::now() + OWNER_SETTLES;
            loop {
                if observer
                    .lock()
                    .expect("test state")
                    .files
                    .contains("changed.js")
                {
                    break;
                }
                assert!(Instant::now() < settled, "metadata owner did not settle");
                tokio::task::yield_now().await;
            }
            let state = shared.lock().expect("test state");
            assert_eq!(state.mergebase.as_deref(), Some("initial"));
            assert_ne!(state.metadata.changed_mergebase, Some(true));
            assert!(!state.metadata.missed_changes);
        }

        #[tokio::test]
        async fn config_failure_before_caller_deadline_is_not_timeout() {
            let deadline = Instant::now() + Duration::from_secs(1);
            let operation = spawn_operation(
                Arc::new(tokio::sync::Mutex::new(())),
                Some(deadline),
                |_| -> Result<(), OperationError> {
                    Err(OperationError::Backend(
                        flow_edenfs_watcher::EdenfsWatcherError::EdenfsWatcherError(
                            "backend RPC cap".to_owned(),
                        ),
                    ))
                },
                |batch, _| async move { batch },
            );
            assert!(matches!(
                await_sync(operation, deadline, Duration::from_secs(1)).await,
                Err(SyncToNowError::Failed(_))
            ));
        }
    }

    /// Query a bounded mergebase without caching it ahead of older drained events.
    async fn check_mergebase(env: &Env, deadline: Instant) -> Result<String, OperationError> {
        let Some((vcs, root)) = vcs::find_root(None, &env.root) else {
            return Err(OperationError::Metadata("no VCS root found".to_owned()));
        };
        let cwd = root.to_string_lossy();
        let result = match vcs {
            Vcs::Hg => {
                hg::merge_base_with_deadline(Some(&cwd), ".", &env.mergebase_with, deadline).await
            }
            Vcs::Git => {
                git::merge_base_with_deadline(Some(&cwd), &env.mergebase_with, "HEAD", deadline)
                    .await
            }
        };
        result.map_err(|err| OperationError::Metadata(format!("{err:?}")))
    }

    /// Convert EdenFS watcher changes to a set of file paths and metadata updates.
    /// Note: The paths from EdenFS watcher are already absolute (the Rust code joins
    /// them with root_absolute), so we just add them directly without concatenating
    /// with root again.
    fn convert_changes(changes_list: &[flow_edenfs_watcher::Changes]) -> BTreeSet<String> {
        fn add_files(mut files: BTreeSet<String>, paths: &[String]) -> BTreeSet<String> {
            for path in paths {
                // Paths from EdenFS watcher are already absolute
                files.insert(path.clone());
            }
            files
        }
        let mut files: BTreeSet<String> = BTreeSet::new();
        for change in changes_list {
            match change {
                flow_edenfs_watcher::Changes::FileChanges(paths) => {
                    files = add_files(files, paths);
                }
                flow_edenfs_watcher::Changes::CommitTransition {
                    from_commit,
                    to_commit,
                    file_changes,
                } => {
                    flow_hh_logger::info!(
                        "EdenFS watcher reports commit transition from {} to {} with {} changed files",
                        from_commit,
                        to_commit,
                        file_changes.len()
                    );
                    files = add_files(files, file_changes);
                }
                flow_edenfs_watcher::Changes::StateEnter(_)
                | flow_edenfs_watcher::Changes::StateLeave(_) => {}
                flow_edenfs_watcher::Changes::CommitDistanceExceeded { .. } => {
                    // Handled inline in [main] below — needs env.mergebase to compute
                    // changed_mergebase against the Rust-supplied authoritative value
                    // without a second VCS shellout.
                }
            }
        }
        files
    }

    pub mod edenfs_listen_loop {
        use super::*;

        pub fn should_pause() -> bool {
            true
        }

        // [hg.transaction] is in [edenfs_defer_states] for correctness (we defer
        // file notifications during it), but Watchman's [Defer_changes] mode
        // coalesces it into [hg.update] and never surfaces it as a separate state
        // event. Skip the scuba log on EdenFS to keep [FILE_WATCHER_EVENT_*]
        // volume comparable to Watchman.
        fn should_log_state_to_scuba(name: &str) -> bool {
            name != "hg.transaction"
        }

        pub fn log_state_enter(name: &str) {
            if should_log_state_to_scuba(name) {
                flow_event_logger::file_watcher_event_started(name, "");
            }
        }

        pub fn log_state_leave(name: &str) {
            if should_log_state_to_scuba(name) {
                flow_event_logger::file_watcher_event_finished(name, "");
            }
        }

        pub fn broadcast(env: &Env) {
            let shared = env.shared.lock().unwrap();
            if !shared.files.is_empty() || shared.metadata.missed_changes {
                env.changes_condition.notify_changed();
            }
        }

        pub fn handle_state_changes(changes_list: &[flow_edenfs_watcher::Changes]) {
            for change in changes_list {
                match change {
                    flow_edenfs_watcher::Changes::StateEnter(name) => {
                        log_state_enter(name);
                        flow_hh_logger::info!(
                            "EdenFS reports {} just started. Filesystem notifications are paused.",
                            name
                        );
                        status_stream::file_watcher_deferred(name.clone());
                    }
                    flow_edenfs_watcher::Changes::StateLeave(name) => {
                        log_state_leave(name);
                        flow_hh_logger::info!(
                            "EdenFS reports {} ended. Filesystem notifications resumed.",
                            name
                        );
                        status_stream::file_watcher_ready();
                    }
                    flow_edenfs_watcher::Changes::FileChanges(_)
                    | flow_edenfs_watcher::Changes::CommitTransition { .. }
                    | flow_edenfs_watcher::Changes::CommitDistanceExceeded { .. } => {}
                }
            }
        }

        /// Wait for the notification fd to become readable, then get changes.
        /// Uses the persistent Lwt_unix.file_descr created once during init, so
        /// that Lwt's internal state for this fd stays consistent across calls.
        pub async fn wait_for_notification(
            env: &Env,
        ) -> Result<(), flow_edenfs_watcher::EdenfsWatcherError> {
            #[cfg(unix)]
            let fd = env.notification_fd;
            #[cfg(unix)]
            let wait_result = {
                // SAFETY: `fd` is the EdenFS notification fd owned by the watcher
                // instance held in `env.instance`, which outlives this call, so the
                // fd stays open and refers to the same file description for the
                // lifetime of the temporary `AsyncFd` below (dropped before
                // returning). A concurrently destroyed instance surfaces as EBADF,
                // which is handled as shutdown below.
                let registration = unsafe {
                    tokio::io::unix::AsyncFd::register_with_interest(
                        fd,
                        tokio::io::Interest::READABLE,
                    )
                };
                match registration.map_err(|e| e.into_parts().1) {
                    Ok(async_fd) => match async_fd.readable().await {
                        Ok(mut guard) => {
                            guard.clear_ready();
                            Ok(())
                        }
                        Err(e) if e.raw_os_error() == Some(libc::EBADF) => {
                            Err(flow_edenfs_watcher::EdenfsWatcherError::EdenfsWatcherError(
                                "Notification fd closed".to_string(),
                            ))
                        }
                        Err(e) => Err(flow_edenfs_watcher::EdenfsWatcherError::EdenfsWatcherError(
                            format!("AsyncFd readable error: {}", e),
                        )),
                    },
                    Err(e) if e.raw_os_error() == Some(libc::EBADF) => {
                        Err(flow_edenfs_watcher::EdenfsWatcherError::EdenfsWatcherError(
                            "Notification fd closed".to_string(),
                        ))
                    }
                    Err(e) => Err(flow_edenfs_watcher::EdenfsWatcherError::EdenfsWatcherError(
                        format!("AsyncFd registration error: {}", e),
                    )),
                }
            };
            #[cfg(windows)]
            let wait_result: Result<(), flow_edenfs_watcher::EdenfsWatcherError> = {
                // On Windows the notification handle is an AF_INET/SOCK_STREAM socket
                // created by `filedescriptor::socketpair` and owned by the EdenFS instance
                // (it is also drained by `get_changes_async`). We must only poll it, never
                // take ownership, so we wait with `filedescriptor::poll` (WSAPoll) on a
                // blocking thread rather than wrapping it in a `tokio::net::TcpStream`,
                // which would close the socket on drop. The finite timeout lets this task
                // be cancelled (e.g. on watcher stop) between iterations.
                let fd = env.notification_fd as filedescriptor::SocketDescriptor;
                loop {
                    let poll_outcome = tokio::task::spawn_blocking(move || {
                        let mut pollfds = [filedescriptor::pollfd {
                            fd,
                            events: filedescriptor::POLLIN,
                            revents: 0,
                        }];
                        filedescriptor::poll(&mut pollfds, Some(Duration::from_millis(250)))
                            .map(|ready| (ready, pollfds[0].revents))
                    })
                    .await;
                    match poll_outcome {
                        // Timed out with nothing ready: loop so an aborted task can unwind.
                        Ok(Ok((0, _))) => continue,
                        Ok(Ok((_, revents))) => {
                            if revents & filedescriptor::POLLIN != 0 {
                                break Ok(());
                            }
                            break Err(
                                flow_edenfs_watcher::EdenfsWatcherError::EdenfsWatcherError(
                                    format!("Notification socket closed (revents={})", revents),
                                ),
                            );
                        }
                        Ok(Err(err)) => {
                            break Err(
                                flow_edenfs_watcher::EdenfsWatcherError::EdenfsWatcherError(
                                    format!("Notification socket poll failed: {:?}", err),
                                ),
                            );
                        }
                        Err(join_err) => {
                            break Err(
                                flow_edenfs_watcher::EdenfsWatcherError::EdenfsWatcherError(
                                    format!("Notification poll task failed: {}", join_err),
                                ),
                            );
                        }
                    }
                }
            };
            #[cfg(not(any(unix, windows)))]
            let wait_result: Result<(), flow_edenfs_watcher::EdenfsWatcherError> =
                Err(flow_edenfs_watcher::EdenfsWatcherError::EdenfsWatcherError(
                    "EdenFS notification fd polling is not supported on this platform".to_string(),
                ));
            wait_result
        }

        pub(super) async fn main(env: Arc<Env>) -> Result<(), OperationError> {
            wait_for_notification(&env).await.map_err(|err| {
                if env.shutdown.is_requested() || flow_edenfs_watcher::is_instance_destroyed() {
                    OperationError::Shutdown
                } else {
                    OperationError::Backend(err)
                }
            })?;
            let instance = env.instance.clone();
            let owner = OperationOwner::new(&env, None);
            let operation = spawn_operation(
                instance,
                None,
                |instance| {
                    flow_edenfs_watcher::get_changes_async(instance)
                        .map(|(changes, _, _)| changes)
                        .map_err(OperationError::Backend)
                },
                move |batch, _| async move {
                    let result = match batch {
                        Ok(changes) => apply_result(&env, Ok(changes)).await,
                        Err(OperationError::Backend(err)) => apply_result(&env, Err(err)).await,
                        Err(err) => Err(err),
                    };
                    match result {
                        Err(OperationError::Metadata(msg)) => {
                            flow_hh_logger::warn!(
                                "EdenFS published changes without mergebase verification: {msg}"
                            );
                            Ok(())
                        }
                        result => result,
                    }
                },
                owner,
            );
            operation.await.map_err(OperationError::Task)?
        }

        pub(super) async fn apply_result(
            env: &Env,
            result: Result<
                Vec<flow_edenfs_watcher::Changes>,
                flow_edenfs_watcher::EdenfsWatcherError,
            >,
        ) -> Result<(), OperationError> {
            if env.shutdown.is_requested() || flow_edenfs_watcher::is_instance_destroyed() {
                return Err(OperationError::Shutdown);
            }
            match result {
                Err(flow_edenfs_watcher::EdenfsWatcherError::LostChanges(msg)) => {
                    flow_hh_logger::error!("EdenFS watcher lost changes: {msg}");
                    flow_event_logger::edenfs_watcher_lost_changes(&msg, &msg);
                    let budget = LookupDeadline::new(env.backend_timeout);
                    let lookup = budget.resolve(check_mergebase(env, budget.instant())).await;
                    publish_lost_changes(&env.shared, &lookup);
                    broadcast(env);
                    lookup.map(|_| ())
                }
                Err(err) => {
                    flow_event_logger::edenfs_watcher_error(&format!("{err:?}"), "");
                    Err(OperationError::Backend(err))
                }
                Ok(changes) => apply_changes(env, changes).await,
            }
        }

        pub(super) fn publish_lost_changes(
            state: &std::sync::Mutex<EnvShared>,
            lookup: &Result<String, OperationError>,
        ) {
            let mut shared = state.lock().expect("EdenFS state poisoned");
            let (mergebase, changed) = match lookup {
                Ok(mergebase) => (
                    Some(mergebase.clone()),
                    shared
                        .mergebase
                        .as_ref()
                        .is_none_or(|previous| previous != mergebase),
                ),
                Err(_) => (None, true),
            };
            shared.mergebase = mergebase;
            shared.metadata = monitor_prot::merge_file_watcher_metadata(
                &shared.metadata,
                &FileWatcherMetadata {
                    changed_mergebase: Some(changed),
                    missed_changes: true,
                },
            );
        }

        /// Fold one `get_changes_async` result into `shared` and wake waiters. Shared by the listen
        /// loop and `sync_to_now` so both process a drained batch identically.
        pub(super) async fn apply_changes(
            env: &Env,
            changes_list: Vec<flow_edenfs_watcher::Changes>,
        ) -> Result<(), OperationError> {
            handle_state_changes(&changes_list);
            let budget = LookupDeadline::new(env.backend_timeout);
            let result = apply_batch(
                &env.shared,
                changes_list,
                &budget,
                check_mergebase(env, budget.instant()),
            )
            .await;
            broadcast(env);
            result
        }

        pub(super) async fn apply_batch(
            shared: &std::sync::Mutex<EnvShared>,
            changes_list: Vec<flow_edenfs_watcher::Changes>,
            budget: &LookupDeadline,
            lookup: impl Future<Output = Result<String, OperationError>>,
        ) -> Result<(), OperationError> {
            let result = if changes_list.iter().any(|change| {
                matches!(
                    change,
                    flow_edenfs_watcher::Changes::CommitTransition { .. }
                )
            }) {
                Some(budget.resolve(lookup).await)
            } else {
                None
            };
            let mergebase = match &result {
                Some(Ok(mergebase)) => Some(mergebase.as_str()),
                _ => None,
            };
            publish_changes(shared, &changes_list, mergebase);
            match result {
                Some(Err(err)) => Err(err),
                _ => Ok(()),
            }
        }

        pub(super) fn publish_changes(
            shared: &std::sync::Mutex<EnvShared>,
            changes_list: &[flow_edenfs_watcher::Changes],
            transition_mergebase: Option<&str>,
        ) {
            let new_files = convert_changes(changes_list);
            let mut shared = shared.lock().expect("EdenFS state poisoned");
            shared.files.extend(new_files);
            // Handle CommitDistanceExceeded inline using the authoritative
            // mergebase Rust shipped. Mirrors the Watchman [Missed_changes]
            // branch: compute changed_mergebase by comparing against the cached
            // env.mergebase, update the cache, and union the changes — no second
            // VCS shellout.
            for change in changes_list {
                if let flow_edenfs_watcher::Changes::CommitTransition { .. } = change {
                    let changed = match (&shared.mergebase, transition_mergebase) {
                        (Some(previous), Some(current)) => previous != current,
                        _ => true,
                    };
                    shared.mergebase = transition_mergebase.map(str::to_owned);
                    shared.metadata = monitor_prot::merge_file_watcher_metadata(
                        &shared.metadata,
                        &FileWatcherMetadata {
                            changed_mergebase: Some(changed),
                            missed_changes: transition_mergebase.is_none(),
                        },
                    );
                } else if let flow_edenfs_watcher::Changes::CommitDistanceExceeded {
                    from_commit,
                    to_commit,
                    mergebase,
                    changes_since_mergebase,
                } = change
                {
                    let changed_mergebase = match &shared.mergebase {
                        Some(prev) => prev != mergebase,
                        None => true,
                    };
                    flow_hh_logger::info!(
                        "EdenFS watcher reports commit distance exceeded from {} to {} (mergebase={}{}, {} changes since mergebase)",
                        from_commit,
                        to_commit,
                        mergebase,
                        if changed_mergebase {
                            ", changed"
                        } else {
                            ", unchanged"
                        },
                        changes_since_mergebase.len()
                    );
                    // An unresolved long hop cannot leave the previous cache authoritative.
                    shared.mergebase = (!mergebase.is_empty()).then(|| mergebase.clone());
                    for p in changes_since_mergebase {
                        shared.files.insert(p.clone());
                    }
                    shared.metadata = flow_monitor_rpc::monitor_prot::merge_file_watcher_metadata(
                        &shared.metadata,
                        &FileWatcherMetadata {
                            changed_mergebase: Some(changed_mergebase),
                            missed_changes: true,
                        },
                    );
                }
            }
        }
    }

    pub async fn listen(env: Arc<Env>) -> ExitReason {
        loop {
            match edenfs_listen_loop::main(env.clone()).await {
                Ok(()) => {}
                Err(OperationError::Shutdown) => return ExitReason::WatcherStopped,
                Err(err) => {
                    if env.shutdown.is_requested() || flow_edenfs_watcher::is_instance_destroyed() {
                        return ExitReason::WatcherStopped;
                    }
                    flow_hh_logger::error!("EdenFS watcher unavailable. Exiting: {err}");
                    return match err {
                        OperationError::Backend(
                            flow_edenfs_watcher::EdenfsWatcherError::LostChanges(_),
                        ) => ExitReason::WatcherMissedChanges,
                        _ => ExitReason::WatcherDied,
                    };
                }
            }
        }
    }

    pub struct EdenFS {
        // Wrapped behind interior mutability so methods can take `&self`,
        // matching OCaml's class-based shape with implicit field mutation.
        env: std::sync::Mutex<Option<Arc<Env>>>,
        init_thread: std::sync::Mutex<
            Option<
                tokio::task::JoinHandle<
                    Result<
                        (flow_edenfs_watcher::Instance, flow_edenfs_watcher::Clock),
                        flow_edenfs_watcher::EdenfsWatcherError,
                    >,
                >,
            >,
        >,
        mergebase_with: String,
        server_options: flow_common::options::Options,
        edenfs_options: flow_server_monitor_options::EdenfsOptions,
        root_path: PathBuf,
        watch_paths: Vec<PathBuf>,
    }

    impl EdenFS {
        pub fn new(
            mergebase_with: String,
            server_options: flow_common::options::Options,
            edenfs_options: flow_server_monitor_options::EdenfsOptions,
        ) -> Self {
            let _file_options = &server_options.file_options;
            let root_path = (*server_options.root).clone();
            let watch_paths = flow_common::files::watched_paths(&server_options.file_options);
            EdenFS {
                env: std::sync::Mutex::new(None),
                init_thread: std::sync::Mutex::new(None),
                mergebase_with,
                server_options,
                edenfs_options,
                root_path,
                watch_paths,
            }
        }

        fn get_env(&self) -> Arc<Env> {
            match self.env.lock().unwrap().as_ref() {
                None => panic!("EdenFS watcher was not initialized"),
                Some(env) => env.clone(),
            }
        }

        pub fn get_env_for_waitpid(&self) -> Arc<Env> {
            self.get_env()
        }

        fn log_watch_spec(&self) {
            // Log absolute paths for consistency with Watchman's log format.
            // Note: The actual watch_spec passed to Rust uses relative paths.
            let file_options = &self.server_options.file_options;
            let extensions =
                flow_server_file_watcher_spec::file_watcher_spec::get_suffixes(file_options);
            let file_names = flow_server_file_watcher_spec::file_watcher_spec::get_file_names(
                &self.server_options,
            );
            let include_dirs =
                flow_server_file_watcher_spec::file_watcher_spec::get_include_dirs_absolute(
                    &self.server_options,
                );
            flow_hh_logger::info!(
                "EdenFS connection established with watch_spec: extensions=[{}], file_names=[{}], include_dirs=[{}], exclude_dirs=[{}]",
                extensions.join(", "),
                file_names.join(", "),
                include_dirs.join(", "),
                flow_server_file_watcher_spec::file_watcher_spec::EXCLUDE_DIRS.join(", ")
            );
        }
    }

    impl Watcher for EdenFS {
        fn name(&self) -> &str {
            "edenfs"
        }

        fn debug(&self) -> bool {
            self.edenfs_options.edenfs_debug
        }

        fn start_init(&self) {
            let flow_server_monitor_options::EdenfsOptions {
                edenfs_debug,
                edenfs_timeout_secs,
                edenfs_throttle_time_ms,
                edenfs_defer_states,
                edenfs_max_commit_distance,
                edenfs_force_subprocess_mergebase,
                edenfs_watchman_fallback: _,
            } = &self.edenfs_options;
            let settings = flow_edenfs_watcher::Settings {
                root: self.root_path.clone(),
                watch_spec: flow_edenfs_watcher::watch_spec(&self.server_options),
                debug_logging: *edenfs_debug,
                timeout_secs: *edenfs_timeout_secs as isize,
                throttle_time_ms: *edenfs_throttle_time_ms as isize,
                report_telemetry: true,
                state_tracking: true,
                defer_states: edenfs_defer_states.clone(),
                max_commit_distance: *edenfs_max_commit_distance as isize,
                mergebase_with: self.mergebase_with.clone(),
                force_subprocess_mergebase: *edenfs_force_subprocess_mergebase,
            };
            // `flow_edenfs_watcher::init` is a synchronous, blocking call: it builds its
            // own multi-threaded tokio runtime and drives it with `block_on`. It must run
            // on a blocking pool thread, not an async worker thread of `flow-tokio-runtime`
            // — `block_on` panics with "Cannot start a runtime from within a runtime" when
            // invoked from a thread already driving a runtime. (`spawn_blocking` returns a
            // `JoinHandle` with the same output type as `spawn`, so `wait_for_init` is
            // unchanged.)
            *self.init_thread.lock().unwrap() =
                Some(handle().spawn_blocking(move || flow_edenfs_watcher::init(settings)));
        }

        async fn wait_for_init(&self, timeout: Option<f64>) -> Result<(), String> {
            let init_thread = self
                .init_thread
                .lock()
                .unwrap()
                .take()
                .expect("init_thread should be set");
            let go = async move {
                match init_thread.await {
                    Ok(Ok((instance, _clock))) => Ok(instance),
                    Ok(Err(err)) => Err(format!("{:?}", err)),
                    Err(join_err) => {
                        let msg = format!("Failed to initialize EdenFS watcher: {}", join_err);
                        flow_event_logger::file_watcher_uncaught_failure(&msg);
                        Err(msg)
                    }
                }
            };
            let result = match timeout {
                Some(timeout) => {
                    match tokio::time::timeout(Duration::from_secs_f64(timeout), go).await {
                        Ok(r) => r,
                        Err(_) => Err("Failed to initialize EdenFS watcher: timed out".to_string()),
                    }
                }
                None => go.await,
            };
            match result {
                Ok(instance) => {
                    if self.edenfs_options.edenfs_debug {
                        self.log_watch_spec();
                    }
                    // Create the Lwt fd wrapper once and reuse it for the lifetime of the
                    // watcher. Recreating it on every poll call corrupts Lwt's internal
                    // state for the fd, causing wait_read to stop waking up.
                    let notification_fd = match flow_edenfs_watcher::get_notification_fd(&instance)
                    {
                        Ok(fd) => fd,
                        Err(err) => {
                            let msg = format!("{:?}", err);
                            return Err(format!("Failed to get EdenFS notification fd: {}", msg));
                        }
                    };
                    // Query VCS for the initial mergebase
                    let initial_mergebase =
                        match query_mergebase(&self.root_path, &self.mergebase_with).await {
                            Ok(hash) => {
                                flow_hh_logger::info!("EdenFS: initial mergebase is {:?}", hash);
                                Some(hash)
                            }
                            Err(_) => {
                                flow_hh_logger::warn!(
                                    "EdenFS: failed to determine initial mergebase"
                                );
                                None
                            }
                        };
                    let shared = Arc::new(std::sync::Mutex::new(EnvShared {
                        files: BTreeSet::new(),
                        metadata: monitor_prot::empty_file_watcher_metadata(),
                        is_initial: true,
                        mergebase: initial_mergebase,
                    }));
                    let shutdown = flow_edenfs_watcher::shutdown_handle(&instance);
                    let new_env = Arc::new(Env {
                        instance: Arc::new(tokio::sync::Mutex::new(instance)),
                        shutdown,
                        notification_fd,
                        shared,
                        listening_thread: Arc::new(tokio::sync::Mutex::new(None)),
                        changes_condition: Arc::new(ChangesCondition::new()),
                        root: self.root_path.clone(),
                        mergebase_with: self.mergebase_with.clone(),
                        shared_sync: Arc::new(SharedSync::new()),
                        backend_timeout: Duration::from_secs(u64::from(
                            self.edenfs_options.edenfs_timeout_secs,
                        )),
                    });
                    let listen_env = new_env.clone();
                    let listening = handle().spawn(async move { listen(listen_env).await });
                    *new_env.listening_thread.lock().await = Some(listening);
                    *self.env.lock().unwrap() = Some(new_env);
                    // For lazy mode, get initial files changed since mergebase.
                    // Unlike Watchman which returns initial files during init, we use the
                    // VCS-based approach like dfind to get files changed since mergebase.
                    if self.server_options.lazy_mode {
                        let changes =
                            changes_since_mergebase(&self.mergebase_with, &self.watch_paths).await;
                        let env = self.get_env();
                        let mut shared = env.shared.lock().unwrap();
                        shared.files.extend(changes);
                    }
                    Ok(())
                }
                Err(msg) => Err(msg),
            }
        }

        async fn get_and_clear_changed_files(
            &self,
        ) -> (BTreeSet<String>, Option<FileWatcherMetadata>, bool) {
            let env = self.get_env();
            let mut shared = env.shared.lock().unwrap();
            let ret = (
                std::mem::take(&mut shared.files),
                Some(shared.metadata.clone()),
                shared.is_initial,
            );
            shared.metadata = monitor_prot::empty_file_watcher_metadata();
            shared.is_initial = false;
            ret
        }

        async fn wait_for_changed_files(&self) {
            let env = self.get_env();
            env.changes_condition.wait().await;
        }

        async fn sync_to_now(&self, timeout: Duration) -> Result<(), SyncToNowError> {
            let started = Instant::now();
            let deadline = started + timeout;
            let env = self.get_env();
            loop {
                let progress = env.shared_sync.progress.notified();
                tokio::pin!(progress);
                progress.as_mut().enable();
                if Instant::now() >= deadline {
                    return Err(SyncToNowError::Timeout(timeout));
                }
                match env.shared_sync.classify(started) {
                    Next::Satisfied => return Ok(()),
                    Next::Run => {
                        let run_guard = RunGuard(env.shared_sync.clone());
                        let instance = env.instance.clone();
                        let apply_env = env.clone();
                        let operation = spawn_operation(
                            instance,
                            Some(deadline),
                            move |instance| {
                                let shutdown = flow_edenfs_watcher::shutdown_handle(instance);
                                sync_before_drain(&shutdown, deadline, || {
                                    flow_edenfs_watcher::sync_to_now(instance, Some(deadline))
                                })?;
                                flow_edenfs_watcher::get_changes_async(instance)
                                    .map(|(changes, _, _)| changes)
                                    .map_err(|err| {
                                        if shutdown.is_requested() {
                                            OperationError::Shutdown
                                        } else {
                                            OperationError::Backend(err)
                                        }
                                    })
                            },
                            move |batch, reached| {
                                let recovery_env = apply_env.clone();
                                finish_sync_result(
                                    batch,
                                    move |changes| async move {
                                        edenfs_listen_loop::apply_changes(&apply_env, changes)
                                            .await?;
                                        apply_env.shared_sync.mark_synced_through(reached);
                                        Ok(())
                                    },
                                    move |err| async move {
                                        edenfs_listen_loop::apply_result(&recovery_env, Err(err))
                                            .await
                                    },
                                )
                            },
                            OperationOwner::new(&env, Some(run_guard)),
                        );
                        return await_sync(operation, deadline, timeout).await;
                    }
                    Next::Wait => match tokio::time::timeout_at(deadline.into(), progress).await {
                        Ok(()) | Err(_) => {}
                    },
                }
            }
        }

        async fn stop(&self) {
            let env = self.get_env();
            env.shutdown.request();
            flow_hh_logger::info!("Canceling EdenFS listening thread");
            if let Some(handle) = env.listening_thread.lock().await.take() {
                handle.abort();
            }
            // The exit hook will call destroy_instance_ffi on the Rust instance,
            // which stops the worker thread and shuts down the Tokio runtime
            // before Folly's atexit handlers run.
        }

        async fn waitpid(&self) -> ExitReason {
            let env = self.get_env();
            let handle_opt = env.listening_thread.lock().await.take();
            match handle_opt {
                Some(handle) => match handle.await {
                    Ok(reason) => reason,
                    Err(_join_err) => ExitReason::WatcherStopped,
                },
                None => ExitReason::WatcherStopped,
            }
        }

        fn getpid(&self) -> Option<i32> {
            None
        }
    }
}

pub use edenfs_file_watcher::EdenFS;

pub mod dfind_file_watcher {
    use super::*;

    // dfind exposes a poll-based protocol: each `get_changes` call returns the
    // changes accumulated since the previous call (or empty), and never blocks
    // waiting for new ones. So unlike Watchman / EdenFS, the listen loop polls
    // on a fixed interval rather than blocking on a push.
    const POLL_INTERVAL: Duration = Duration::from_secs(1);

    pub struct EnvShared {
        pub files: BTreeSet<String>,
        pub is_initial: bool,
    }

    pub struct Env {
        pub instance: Arc<flow_dfind::Dfind>,
        pub shared: Arc<std::sync::Mutex<EnvShared>>,
        pub listening_thread: Arc<tokio::sync::Mutex<Option<tokio::task::JoinHandle<ExitReason>>>>,
        pub changes_condition: Arc<ChangesCondition>,
    }

    /// Poll the dfind daemon, draining its pending changes into `shared.files`
    /// and signalling waiters. This mirrors the Watchman / EdenFS listen loops:
    /// it is spawned once during init and the command loop never aborts it, so
    /// the destructive drain always lands in `shared.files` before any waiter is
    /// woken. (Driving the drain from inside the abortable `wait_for_changed_files`
    /// instead — as a naive poll would — drops the drained batch whenever the
    /// command loop cancels the wait, silently losing the change.)
    pub async fn listen(env: Arc<Env>) -> ExitReason {
        loop {
            match flow_dfind::get_changes(&env.instance).await {
                Ok(new_files) => {
                    if !new_files.is_empty() {
                        {
                            let mut shared = env.shared.lock().unwrap();
                            shared.files.extend(new_files);
                        }
                        env.changes_condition.notify_changed();
                    }
                }
                // dfind only reports Stopped once its handle is gone, i.e. after
                // `stop` took the instance. Treat it as the daemon going away.
                Err(flow_dfind::Error::Stopped) => {
                    flow_hh_logger::debug!("Connection to dfind broke");
                    return ExitReason::WatcherDied;
                }
                Err(err) => {
                    flow_hh_logger::debug!("dfind get_changes failed: {}", err);
                }
            }
            tokio::time::sleep(POLL_INTERVAL).await;
        }
    }

    pub struct DFind {
        // Built in `wait_for_init` once the daemon is ready; holds the listen
        // loop and the shared buffer it feeds.
        env: std::sync::Mutex<Option<Arc<Env>>>,
        // Set by `start_init`, consumed by `wait_for_init` when building `Env`.
        instance: std::sync::Mutex<Option<Arc<flow_dfind::Dfind>>>,
        watch_paths: std::sync::Mutex<Vec<PathBuf>>,
        mergebase_with: String,
        server_options: flow_common::options::Options,
    }

    impl DFind {
        pub fn new(mergebase_with: String, server_options: flow_common::options::Options) -> Self {
            DFind {
                env: std::sync::Mutex::new(None),
                instance: std::sync::Mutex::new(None),
                watch_paths: std::sync::Mutex::new(Vec::new()),
                mergebase_with,
                server_options,
            }
        }

        fn get_env(&self) -> Arc<Env> {
            match self.env.lock().unwrap().as_ref() {
                None => panic!("Dfind was not initialized"),
                Some(env) => env.clone(),
            }
        }
    }

    impl Watcher for DFind {
        fn name(&self) -> &str {
            "dfind"
        }

        fn debug(&self) -> bool {
            false
        }

        fn start_init(&self) {
            let file_options = &self.server_options.file_options;
            let watch_paths = flow_common::files::watched_paths(file_options);
            let log_file = {
                let flowconfig_name = &self.server_options.flowconfig_name;
                let tmp_dir = &self.server_options.temp_dir;
                let root = &self.server_options.root;
                flow_server_files::server_files_js::dfind_log_file(flowconfig_name, tmp_dir, root)
            };
            let init_args = flow_dfind::InitArgs {
                scuba_table: "flow_server_events".to_string(),
                roots: watch_paths.clone(),
            };
            let fds = flow_dfind::DaemonFds {
                log_file: PathBuf::from(log_file),
            };
            *self.watch_paths.lock().unwrap() = watch_paths;
            match flow_dfind::init(fds, init_args) {
                Ok(d) => {
                    *self.instance.lock().unwrap() = Some(Arc::new(d));
                }
                Err(err) => {
                    flow_hh_logger::error!("Failed to initialize dfind: {}", err);
                }
            }
        }

        async fn wait_for_init(&self, _timeout: Option<f64>) -> Result<(), String> {
            let instance = match self.instance.lock().unwrap().clone() {
                None => return Err("Failed to initialize dfind".to_string()),
                Some(d) => d,
            };
            flow_dfind::wait_until_ready(&instance).await;
            let mut initial_files = BTreeSet::new();
            if self.server_options.lazy_mode {
                let watch_paths = self.watch_paths.lock().unwrap().clone();
                let changes = changes_since_mergebase(&self.mergebase_with, &watch_paths).await;
                initial_files.extend(changes);
            }
            let shared = Arc::new(std::sync::Mutex::new(EnvShared {
                files: initial_files,
                is_initial: true,
            }));
            let new_env = Arc::new(Env {
                instance,
                shared,
                listening_thread: Arc::new(tokio::sync::Mutex::new(None)),
                changes_condition: Arc::new(ChangesCondition::new()),
            });
            let listen_env = new_env.clone();
            let listening = handle().spawn(async move { listen(listen_env).await });
            *new_env.listening_thread.lock().await = Some(listening);
            *self.env.lock().unwrap() = Some(new_env);
            Ok(())
        }

        async fn get_and_clear_changed_files(
            &self,
        ) -> (BTreeSet<String>, Option<FileWatcherMetadata>, bool) {
            let env = self.get_env();
            let mut shared = env.shared.lock().unwrap();
            let ret = (std::mem::take(&mut shared.files), None, shared.is_initial);
            shared.is_initial = false;
            ret
        }

        async fn wait_for_changed_files(&self) {
            let env = self.get_env();
            env.changes_condition.wait().await;
        }

        async fn stop(&self) {
            let env = self.get_env();
            flow_hh_logger::info!("Canceling dfind listening thread");
            if let Some(handle) = env.listening_thread.lock().await.take() {
                handle.abort();
            }
            flow_dfind::stop(&env.instance);
        }

        async fn waitpid(&self) -> ExitReason {
            std::future::pending().await
        }

        fn getpid(&self) -> Option<i32> {
            None
        }
    }
}

pub use dfind_file_watcher::DFind;

pub enum AnyWatcher {
    Dummy(Dummy),
    DFind(DFind),
    Watchman(Watchman),
    EdenFS(EdenFS),
}

impl AnyWatcher {
    pub fn name(&self) -> &str {
        match self {
            AnyWatcher::Dummy(w) => w.name(),
            AnyWatcher::DFind(w) => w.name(),
            AnyWatcher::Watchman(w) => w.name(),
            AnyWatcher::EdenFS(w) => w.name(),
        }
    }

    pub fn debug(&self) -> bool {
        match self {
            AnyWatcher::Dummy(w) => w.debug(),
            AnyWatcher::DFind(w) => w.debug(),
            AnyWatcher::Watchman(w) => w.debug(),
            AnyWatcher::EdenFS(w) => w.debug(),
        }
    }

    pub fn start_init(&self) {
        match self {
            AnyWatcher::Dummy(w) => w.start_init(),
            AnyWatcher::DFind(w) => w.start_init(),
            AnyWatcher::Watchman(w) => w.start_init(),
            AnyWatcher::EdenFS(w) => w.start_init(),
        }
    }

    pub async fn wait_for_init(&self, timeout: Option<f64>) -> Result<(), String> {
        match self {
            AnyWatcher::Dummy(w) => w.wait_for_init(timeout).await,
            AnyWatcher::DFind(w) => w.wait_for_init(timeout).await,
            AnyWatcher::Watchman(w) => w.wait_for_init(timeout).await,
            AnyWatcher::EdenFS(w) => w.wait_for_init(timeout).await,
        }
    }

    pub async fn get_and_clear_changed_files(
        &self,
    ) -> (BTreeSet<String>, Option<FileWatcherMetadata>, bool) {
        match self {
            AnyWatcher::Dummy(w) => w.get_and_clear_changed_files().await,
            AnyWatcher::DFind(w) => w.get_and_clear_changed_files().await,
            AnyWatcher::Watchman(w) => w.get_and_clear_changed_files().await,
            AnyWatcher::EdenFS(w) => w.get_and_clear_changed_files().await,
        }
    }

    pub async fn wait_for_changed_files(&self) {
        match self {
            AnyWatcher::Dummy(w) => w.wait_for_changed_files().await,
            AnyWatcher::DFind(w) => w.wait_for_changed_files().await,
            AnyWatcher::Watchman(w) => w.wait_for_changed_files().await,
            AnyWatcher::EdenFS(w) => w.wait_for_changed_files().await,
        }
    }

    pub async fn sync_to_now(&self, timeout: Duration) -> Result<(), SyncToNowError> {
        match self {
            AnyWatcher::Dummy(w) => w.sync_to_now(timeout).await,
            AnyWatcher::DFind(w) => w.sync_to_now(timeout).await,
            AnyWatcher::Watchman(w) => w.sync_to_now(timeout).await,
            AnyWatcher::EdenFS(w) => w.sync_to_now(timeout).await,
        }
    }

    pub async fn stop(&self) {
        match self {
            AnyWatcher::Dummy(w) => w.stop().await,
            AnyWatcher::DFind(w) => w.stop().await,
            AnyWatcher::Watchman(w) => w.stop().await,
            AnyWatcher::EdenFS(w) => w.stop().await,
        }
    }

    pub async fn waitpid(&self) -> ExitReason {
        match self {
            AnyWatcher::Dummy(w) => w.waitpid().await,
            AnyWatcher::DFind(w) => w.waitpid().await,
            AnyWatcher::Watchman(w) => w.waitpid().await,
            AnyWatcher::EdenFS(w) => w.waitpid().await,
        }
    }

    pub fn waitpid_owned(
        &self,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ExitReason> + Send + 'static>> {
        match self {
            AnyWatcher::Dummy(_) => Box::pin(std::future::pending()),
            AnyWatcher::DFind(_) => Box::pin(std::future::pending()),
            AnyWatcher::Watchman(w) => {
                let env = w.get_env_for_waitpid();
                Box::pin(async move {
                    let handle_opt = env.listening_thread.lock().await.take();
                    match handle_opt {
                        Some(handle) => match handle.await {
                            Ok(reason) => reason,
                            Err(_join_err) => ExitReason::WatcherStopped,
                        },
                        None => ExitReason::WatcherStopped,
                    }
                })
            }
            AnyWatcher::EdenFS(w) => {
                let env = w.get_env_for_waitpid();
                Box::pin(async move {
                    let handle_opt = env.listening_thread.lock().await.take();
                    match handle_opt {
                        Some(handle) => match handle.await {
                            Ok(reason) => reason,
                            Err(_join_err) => ExitReason::WatcherStopped,
                        },
                        None => ExitReason::WatcherStopped,
                    }
                })
            }
        }
    }

    pub fn getpid(&self) -> Option<i32> {
        match self {
            AnyWatcher::Dummy(w) => w.getpid(),
            AnyWatcher::DFind(w) => w.getpid(),
            AnyWatcher::Watchman(w) => w.getpid(),
            AnyWatcher::EdenFS(w) => w.getpid(),
        }
    }
}
