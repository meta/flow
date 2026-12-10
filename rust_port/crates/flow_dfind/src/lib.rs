/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;

use flow_daemon::Handle;
use flow_daemon::StdioFd;
use flow_daemon::kill;
use flow_daemon::null_fd;
use flow_daemon::spawn;
use flow_daemon::try_from_channel;
use flow_daemon::try_to_channel;
use serde::Deserialize;
use serde::Serialize;

pub mod dfind_server;

#[cfg(test)]
mod cross_process_tests;

use crate::dfind_server::Msg;
use crate::dfind_server::Param;
use crate::dfind_server::PollRequest;

/// A snapshot of pending changes and whether the watcher is still trustworthy.
#[derive(Debug, Serialize, Deserialize)]
pub struct Changes {
    pub paths: BTreeSet<String>,
    pub watcher_error: Option<String>,
}

#[derive(Debug)]
pub enum Error {
    InitFailed(String),
    Protocol(String),
    Stopped,
    Io(std::io::Error),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::InitFailed(reason) => f.write_str(reason),
            Error::Protocol(reason) => write!(f, "dfind protocol error: {reason}"),
            Error::Stopped => write!(f, "dfind watcher has been stopped"),
            Error::Io(e) => write!(f, "dfind io error: {}", e),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

#[derive(Debug, Clone)]
pub struct DaemonFds {
    pub log_file: PathBuf,
}

#[derive(Debug, Clone)]
pub struct InitArgs {
    pub scuba_table: String,
    pub roots: Vec<PathBuf>,
}

pub struct Dfind {
    inner: Arc<Mutex<Option<Handle<Msg, PollRequest>>>>,
}

pub fn init(fds: DaemonFds, args: InitArgs) -> Result<Dfind, Error> {
    let DaemonFds { log_file } = fds;
    let InitArgs { scuba_table, roots } = args;
    let entry = dfind_server::entry_point();
    let pretty_pid = std::process::id();
    let name = format!("file watching process for server {}", pretty_pid);

    let stdin_fd = StdioFd::Owned(null_fd());
    let stdout_fd = StdioFd::Owned(open_append(&log_file)?);
    let stderr_fd = StdioFd::Owned(open_append(&log_file)?);

    let param = Param {
        scuba_table,
        roots,
        log_file,
    };
    let handle = spawn(Some(&name), (stdin_fd, stdout_fd, stderr_fd), entry, param)?;
    Ok(Dfind {
        inner: Arc::new(Mutex::new(Some(handle))),
    })
}

fn open_append(path: &PathBuf) -> Result<std::fs::File, Error> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    Ok(std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?)
}

pub fn pid(d: &Dfind) -> Option<u32> {
    let g = match d.inner.lock() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    };
    g.as_ref().map(|h| h.child.id())
}

/// Wait for initialization, returning any coverage error separately from a fatal IPC/init error.
pub async fn wait_until_initialized(
    d: &Dfind,
    timeout: Option<Duration>,
) -> Result<Option<String>, Error> {
    let inner = Arc::clone(&d.inner);
    tokio::task::spawn_blocking(move || {
        let mut g = inner.lock().expect("dfind handle mutex poisoned");
        let h = g.as_mut().ok_or(Error::Stopped)?;
        match try_from_channel(&mut h.channels.0, timeout) {
            Ok(Msg::Initialized { watcher_error }) => Ok(watcher_error),
            Ok(Msg::InitFailed(reason)) => Err(Error::InitFailed(reason)),
            Ok(Msg::Updates(_)) => Err(Error::Protocol(
                "expected init response, got updates".into(),
            )),
            Err(e) => Err(Error::Protocol(format!(
                "failed to read init response: {e}"
            ))),
        }
    })
    .await
    .map_err(|e| Error::Protocol(format!("init task failed: {e}")))?
}

/// Drain changes without discarding a watcher health error, even if no paths changed.
pub async fn get_changes(d: &Dfind) -> Result<Changes, Error> {
    let inner = Arc::clone(&d.inner);
    tokio::task::spawn_blocking(move || {
        let mut g = inner.lock().expect("dfind handle mutex poisoned");
        let h = g.as_mut().ok_or(Error::Stopped)?;
        let mut paths = BTreeSet::new();
        loop {
            try_to_channel(&mut h.channels.1, &PollRequest::GetChanges, true)
                .map_err(|e| Error::Protocol(format!("failed to request updates: {e}")))?;
            // No read timeout: a timed-out read would leave the reply in the channel, out of step
            // with the next request. A daemon that exits closes the channel instead.
            let msg = try_from_channel(&mut h.channels.0, None)
                .map_err(|e| Error::Protocol(format!("failed to read updates: {e}")))?;
            let Msg::Updates(changes) = msg else {
                return Err(Error::Protocol(
                    "expected updates, got init response".into(),
                ));
            };
            let done = changes.paths.is_empty() || changes.watcher_error.is_some();
            paths.extend(changes.paths);
            if done {
                return Ok(Changes {
                    paths,
                    watcher_error: changes.watcher_error,
                });
            }
        }
    })
    .await
    .map_err(|e| Error::Protocol(format!("poll task failed: {e}")))?
}

pub fn stop(d: &Dfind) {
    let mut g = match d.inner.lock() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    };
    if let Some(handle) = g.take() {
        if let Err(e) = kill(handle) {
            tracing::warn!(target: "flow_dfind", "dfind stop: kill failed: {}", e);
        }
    }
}
