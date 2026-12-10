/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

// This crate is the OSS-facing facade for the EdenFS watcher used by Flow.
// In fbcode builds the public API is provided by
// `flow_facebook_edenfs_watcher`, which re-exports the underlying
// `rust_edenfs_watcher` types. `rust_edenfs_watcher` is cross-platform:
// its notification mechanism uses `filedescriptor::socketpair` + `poll`
// (which works on Linux, macOS, and Windows via `WSAPoll`). Only OSS builds
// (where `crates/facebook/` is stripped by ShipIt) fall back to the
// in-file stub whose `is_available()` returns `false`.

#[cfg(fbcode_build)]
pub use flow_facebook_edenfs_watcher::ApplyIncomingChangesTelemetry;
#[cfg(fbcode_build)]
pub use flow_facebook_edenfs_watcher::AsyncTelemetry;
#[cfg(fbcode_build)]
pub use flow_facebook_edenfs_watcher::Changes;
#[cfg(fbcode_build)]
pub use flow_facebook_edenfs_watcher::Clock;
#[cfg(fbcode_build)]
pub use flow_facebook_edenfs_watcher::EdenfsWatcherError;
#[cfg(fbcode_build)]
pub use flow_facebook_edenfs_watcher::Instance;
#[cfg(fbcode_build)]
pub use flow_facebook_edenfs_watcher::InstanceGetChangesAsyncTelemetry;
#[cfg(fbcode_build)]
pub use flow_facebook_edenfs_watcher::Settings;
#[cfg(fbcode_build)]
pub use flow_facebook_edenfs_watcher::ShutdownHandle;
#[cfg(fbcode_build)]
pub use flow_facebook_edenfs_watcher::TranslationTelemetry;
#[cfg(fbcode_build)]
pub use flow_facebook_edenfs_watcher::WatchSpec;
#[cfg(fbcode_build)]
pub use flow_facebook_edenfs_watcher::add_hook_upon_clean_exit;
#[cfg(fbcode_build)]
pub use flow_facebook_edenfs_watcher::get_changes_async;
#[cfg(fbcode_build)]
pub use flow_facebook_edenfs_watcher::get_notification_fd;
#[cfg(fbcode_build)]
pub use flow_facebook_edenfs_watcher::hooks_upon_clean_exit;
#[cfg(fbcode_build)]
pub use flow_facebook_edenfs_watcher::init;
#[cfg(fbcode_build)]
pub use flow_facebook_edenfs_watcher::is_available;
#[cfg(fbcode_build)]
pub use flow_facebook_edenfs_watcher::is_instance_destroyed;
#[cfg(fbcode_build)]
pub use flow_facebook_edenfs_watcher::shutdown_handle;
#[cfg(fbcode_build)]
pub use flow_facebook_edenfs_watcher::sync_to_now;
#[cfg(fbcode_build)]
pub use flow_facebook_edenfs_watcher::watch_spec;

#[cfg(not(fbcode_build))]
mod stub {
    use std::path::PathBuf;
    use std::sync::Mutex;
    use std::sync::OnceLock;

    use flow_common::options::Options;

    pub struct TranslationTelemetry {
        pub commit_transition_count: isize,
        pub commit_transition_duration: isize,
        pub directory_rename_count: isize,
        pub directory_rename_duration: isize,
        pub raw_changes_count: isize,
        pub translated_files_count: isize,
        pub duration: isize,
    }

    pub struct ApplyIncomingChangesTelemetry {
        pub init_spurious_enters: isize,
        pub init_spurious_leaves: isize,
        pub duplicate_leaves: isize,
    }

    pub struct AsyncTelemetry {
        pub worker_restart_count: isize,
        pub notification_count: isize,
        pub aggregated_translation_telemetry: TranslationTelemetry,
        pub aggregated_apply_incoming_changes_telemetry: ApplyIncomingChangesTelemetry,
    }

    pub struct InstanceGetChangesAsyncTelemetry {
        pub duration: isize,
        pub async_telemetry: AsyncTelemetry,
    }

    pub struct WatchSpec {
        pub extensions: Vec<String>,
        pub file_names: Vec<String>,
        pub include_dirs: Vec<String>,
        pub exclude_dirs: Vec<String>,
    }

    pub struct Settings {
        pub root: PathBuf,
        pub watch_spec: WatchSpec,
        pub debug_logging: bool,
        pub timeout_secs: isize,
        pub throttle_time_ms: isize,
        pub report_telemetry: bool,
        pub state_tracking: bool,
        pub defer_states: Vec<String>,
        pub max_commit_distance: isize,
        pub mergebase_with: String,
        pub force_subprocess_mergebase: bool,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum Changes {
        FileChanges(Vec<String>),
        CommitTransition {
            from_commit: String,
            to_commit: String,
            file_changes: Vec<String>,
        },
        StateEnter(String),
        StateLeave(String),
        CommitDistanceExceeded {
            from_commit: String,
            to_commit: String,
            mergebase: String,
            changes_since_mergebase: Vec<String>,
        },
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum EdenfsWatcherError {
        EdenfsWatcherError(String),
        LostChanges(String),
        NonEdenMount,
    }

    pub type Clock = String;

    pub struct Instance {
        #[allow(dead_code)]
        pub handle: InstanceHandleFfi,
    }

    #[derive(Clone, Default)]
    pub struct ShutdownHandle(std::sync::Arc<std::sync::atomic::AtomicBool>);

    impl ShutdownHandle {
        pub fn new() -> Self {
            Self::default()
        }
        pub fn request(&self) {
            self.0.store(true, std::sync::atomic::Ordering::Release);
        }
        pub fn is_requested(&self) -> bool {
            self.0.load(std::sync::atomic::Ordering::Acquire)
        }
    }

    pub fn shutdown_handle(_instance: &Instance) -> ShutdownHandle {
        ShutdownHandle::new()
    }

    pub struct InstanceHandleFfi;

    pub fn init(_settings: Settings) -> Result<(Instance, Clock), EdenfsWatcherError> {
        panic!("not implemented")
    }

    pub fn get_changes_async(
        _instance: &Instance,
    ) -> Result<(Vec<Changes>, Clock, Option<serde_json::Value>), EdenfsWatcherError> {
        panic!("not implemented")
    }

    pub fn get_notification_fd(
        _instance: &Instance,
    ) -> Result<std::os::raw::c_int, EdenfsWatcherError> {
        panic!("not implemented")
    }

    pub fn sync_to_now(
        _instance: &Instance,
        _deadline: Option<std::time::Instant>,
    ) -> Result<bool, EdenfsWatcherError> {
        // Fail closed rather than crash: `--wait-for-filesystem` can reach this on a non-fbcode_build
        // build, and its contract is to surface an error the caller handles, not to panic.
        Err(EdenfsWatcherError::EdenfsWatcherError(
            "sync_to_now is not available outside fbcode_build".to_string(),
        ))
    }

    pub fn is_available() -> bool {
        false
    }

    pub fn watch_spec(_options: &Options) -> WatchSpec {
        panic!("not implemented")
    }

    pub fn hooks_upon_clean_exit() -> &'static Mutex<Vec<Box<dyn Fn() + Send + 'static>>> {
        static HOOKS: OnceLock<Mutex<Vec<Box<dyn Fn() + Send + 'static>>>> = OnceLock::new();
        HOOKS.get_or_init(|| Mutex::new(Vec::new()))
    }

    pub fn add_hook_upon_clean_exit(hook: Box<dyn Fn() + Send + 'static>) {
        let mut hooks = hooks_upon_clean_exit()
            .lock()
            .expect("edenfs hooks mutex poisoned");
        hooks.insert(0, hook);
    }

    pub fn is_instance_destroyed() -> bool {
        false
    }
}

#[cfg(not(fbcode_build))]
pub use stub::ApplyIncomingChangesTelemetry;
#[cfg(not(fbcode_build))]
pub use stub::AsyncTelemetry;
#[cfg(not(fbcode_build))]
pub use stub::Changes;
#[cfg(not(fbcode_build))]
pub use stub::Clock;
#[cfg(not(fbcode_build))]
pub use stub::EdenfsWatcherError;
#[cfg(not(fbcode_build))]
pub use stub::Instance;
#[cfg(not(fbcode_build))]
pub use stub::InstanceGetChangesAsyncTelemetry;
#[cfg(not(fbcode_build))]
pub use stub::Settings;
#[cfg(not(fbcode_build))]
pub use stub::ShutdownHandle;
#[cfg(not(fbcode_build))]
pub use stub::TranslationTelemetry;
#[cfg(not(fbcode_build))]
pub use stub::WatchSpec;
#[cfg(not(fbcode_build))]
pub use stub::add_hook_upon_clean_exit;
#[cfg(not(fbcode_build))]
pub use stub::get_changes_async;
#[cfg(not(fbcode_build))]
pub use stub::get_notification_fd;
#[cfg(not(fbcode_build))]
pub use stub::hooks_upon_clean_exit;
#[cfg(not(fbcode_build))]
pub use stub::init;
#[cfg(not(fbcode_build))]
pub use stub::is_available;
#[cfg(not(fbcode_build))]
pub use stub::is_instance_destroyed;
#[cfg(not(fbcode_build))]
pub use stub::shutdown_handle;
#[cfg(not(fbcode_build))]
pub use stub::sync_to_now;
#[cfg(not(fbcode_build))]
pub use stub::watch_spec;
