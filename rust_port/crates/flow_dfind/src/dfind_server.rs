/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::collections::BTreeSet;
use std::fs::File;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::OnceLock;
use std::sync::mpsc;

use flow_daemon::ChannelPair;
use flow_daemon::Entry;
use flow_daemon::register_entry_point;
use flow_daemon::try_from_channel;
use flow_daemon::try_to_channel;
use notify::Event;
use notify::EventKind;
use notify::RecommendedWatcher;
use notify::RecursiveMode;
use notify::Watcher as _;
use regex::Regex;
use serde::Deserialize;
use serde::Serialize;

use crate::Changes;

fn excludes() -> &'static [Regex] {
    static EXCLUDES: OnceLock<Vec<Regex>> = OnceLock::new();
    EXCLUDES.get_or_init(|| {
        [r".*/wiki/images/.*", r".*/\.git", r".*/\.svn", r".*/\.hg"]
            .iter()
            .map(|p| Regex::new(p).expect("dfind exclusion regex compiles"))
            .collect()
    })
}

fn is_excluded(path: &str) -> bool {
    excludes().iter().any(|re| re.is_match(path))
}

#[derive(Serialize, Deserialize, Debug)]
pub enum Msg {
    Initialized { watcher_error: Option<String> },
    InitFailed(String),
    Updates(Changes),
}

/// Poll request sent monitor -> daemon to ask for accumulated changes.
/// A unit type would have a zero-byte encoding, causing the daemon to busy-spin.
#[derive(Serialize, Deserialize, Debug)]
pub enum PollRequest {
    GetChanges,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Param {
    pub scuba_table: String,
    pub roots: Vec<PathBuf>,
    pub log_file: PathBuf,
}

#[derive(Default)]
struct Accumulator {
    paths: BTreeSet<String>,
    watch_errors: Vec<String>,
    event_error: Option<String>,
}

impl Accumulator {
    fn watcher_error(&self) -> Option<String> {
        if self.watch_errors.is_empty() && self.event_error.is_none() {
            return None;
        }
        Some(
            self.watch_errors
                .iter()
                .chain(self.event_error.iter())
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join("; "),
        )
    }

    fn drain(&mut self) -> Changes {
        Changes {
            paths: std::mem::take(&mut self.paths),
            watcher_error: self.watcher_error(),
        }
    }

    fn record_event(&mut self, result: Result<Event, notify::Error>) {
        let reason = match result {
            // A rescan can be attached to `Other` events, so check it before filtering.
            Ok(event) if event.need_rescan() => {
                let reason = if event.paths.is_empty() {
                    "dfind lost filesystem events (rescan required)".to_string()
                } else {
                    format!(
                        "dfind lost filesystem events (rescan required) for {:?}",
                        event.paths
                    )
                };
                self.record_paths(event.paths);
                reason
            }
            Err(err) => {
                let reason = format!("dfind notify error: {err}");
                self.record_paths(err.paths);
                reason
            }
            Ok(event) if matches!(event.kind, EventKind::Access(_) | EventKind::Other) => return,
            Ok(event) => {
                self.record_paths(event.paths);
                return;
            }
        };
        // Keep the first lost-event diagnostic without unbounded growth. Draining updates or
        // observing more events does not repair the gap in the stream.
        self.event_error.get_or_insert(reason);
    }

    fn record_paths(&mut self, paths: Vec<PathBuf>) {
        self.paths.extend(paths.into_iter().filter_map(|path| {
            let path = path.to_string_lossy();
            (!is_excluded(&path)).then(|| path.into_owned())
        }));
    }
}

fn run_daemon(param: Param, pair: ChannelPair<PollRequest, Msg>) {
    let ChannelPair(mut in_chan, mut out_chan) = pair;
    let Param {
        scuba_table,
        roots,
        log_file,
    } = param;
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64();

    let log = open_log_file(&log_file);
    write_log(
        &log,
        format_args!("dfind daemon starting (scuba_table={scuba_table:?}, roots={roots:?})"),
    );

    let result = (|| {
        let (tx, rx) = mpsc::channel::<Result<Event, notify::Error>>();
        let mut watcher: RecommendedWatcher = notify::recommended_watcher(tx)
            .map_err(|e| format!("dfind: failed to create watcher: {e}"))?;
        let acc = Arc::new(Mutex::new(Accumulator::default()));
        for root in &roots {
            if let Err(e) = watcher.watch(root, RecursiveMode::Recursive) {
                let issue = format!("dfind: failed to watch {root:?}: {e}");
                write_log(&log, format_args!("{issue}"));
                acc.lock()
                    .expect("dfind event mutex poisoned")
                    .watch_errors
                    .push(issue);
            }
        }
        let acc_for_watcher = Arc::clone(&acc);
        let log_for_watcher = Arc::clone(&log);
        std::thread::Builder::new()
            .name("flow-dfind-events".to_string())
            .spawn(move || event_loop(rx, acc_for_watcher, log_for_watcher))
            .map_err(|e| format!("dfind: failed to spawn event thread: {e}"))?;
        Ok((watcher, acc))
    })();
    // Keep the native watcher alive until the IPC connection closes.
    let (_watcher, acc) = match result {
        Ok(watching) => watching,
        Err(reason) => {
            write_log(&log, format_args!("{reason}"));
            if let Err(e) = try_to_channel(&mut out_chan, &Msg::InitFailed(reason), true) {
                write_log(
                    &log,
                    format_args!("dfind: failed to report init error: {e}"),
                );
            }
            return;
        }
    };

    let watcher_error = acc
        .lock()
        .expect("dfind event mutex poisoned")
        .watcher_error();
    if watcher_error.is_none() {
        write_log(&log, format_args!("dfind: ready"));
    } else {
        write_log(
            &log,
            format_args!("dfind: initialized with an unhealthy watcher"),
        );
    }
    if let Err(e) = try_to_channel(&mut out_chan, &Msg::Initialized { watcher_error }, true) {
        write_log(
            &log,
            format_args!("dfind: failed to send init response: {e}"),
        );
        return;
    }
    flow_hh_logger::log_duration("Initialization", t);

    loop {
        match try_from_channel(&mut in_chan, None) {
            Ok(PollRequest::GetChanges) => {}
            Err(e) => {
                write_log(&log, format_args!("dfind: poll connection closed: {e}"));
                return;
            }
        }
        let changes = acc.lock().expect("dfind event mutex poisoned").drain();
        let count = changes.paths.len();
        if count > 0 {
            write_log(&log, format_args!("dfind: sending {} file updates", count));
            flow_hh_logger::log!("Sending {} file updates", count);
        }
        if let Err(e) = try_to_channel(&mut out_chan, &Msg::Updates(changes), true) {
            write_log(&log, format_args!("dfind: failed to send updates: {e}"));
            return;
        }
    }
}

fn open_log_file(path: &PathBuf) -> Arc<Mutex<File>> {
    if let Some(parent) = path.parent() {
        if let Err(e) = std::fs::create_dir_all(parent) {
            eprintln!("dfind: failed to create log dir {:?}: {}", parent, e);
        }
    }
    match OpenOptions::new().create(true).append(true).open(path) {
        Ok(file) => Arc::new(Mutex::new(file)),
        Err(e) => {
            eprintln!("dfind: failed to open log file {:?}: {}", path, e);
            std::process::exit(2);
        }
    }
}

fn write_log(log: &Arc<Mutex<File>>, args: std::fmt::Arguments<'_>) {
    let mut g = match log.lock() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    };
    if let Err(e) = writeln!(*g, "{}", args) {
        eprintln!("dfind log write error: {}", e);
    }
}

fn event_loop(
    rx: mpsc::Receiver<Result<Event, notify::Error>>,
    acc: Arc<Mutex<Accumulator>>,
    log: Arc<Mutex<File>>,
) {
    while let Ok(result) = rx.recv() {
        let mut acc = acc.lock().expect("dfind event mutex poisoned");
        let had_error = acc.event_error.is_some();
        acc.record_event(result);
        if !had_error && let Some(reason) = &acc.event_error {
            write_log(&log, format_args!("{reason}"));
        }
    }
    let reason = "dfind notify event stream closed";
    write_log(&log, format_args!("{reason}"));
    acc.lock()
        .expect("dfind event mutex poisoned")
        .event_error
        .get_or_insert_with(|| reason.to_string());
}

pub fn entry_point() -> &'static Entry<Param, PollRequest, Msg> {
    static ENTRY: OnceLock<Entry<Param, PollRequest, Msg>> = OnceLock::new();
    ENTRY.get_or_init(|| register_entry_point("dfind", run_daemon))
}

pub fn register() {
    entry_point();
}

#[cfg(test)]
mod tests {
    use notify::event::Flag;

    use super::*;

    #[test]
    fn rescan_is_reported_with_changes_and_persists_after_draining() {
        let mut acc = Accumulator::default();
        acc.record_event(Ok(Event::new(EventKind::Other).set_flag(Flag::Rescan)));
        acc.record_event(Ok(
            Event::new(EventKind::Any).add_path(PathBuf::from("cookie"))
        ));
        let first = acc.drain();
        assert!(first.paths.contains("cookie"));
        assert_eq!(
            first.watcher_error.as_deref(),
            Some("dfind lost filesystem events (rescan required)")
        );

        let next = acc.drain();
        assert!(next.paths.is_empty());
        assert_eq!(next.watcher_error, first.watcher_error);
    }

    #[test]
    fn a_rescan_event_still_reports_the_paths_it_names() {
        let mut acc = Accumulator::default();
        acc.record_event(Ok(Event::new(EventKind::Modify(
            notify::event::ModifyKind::Any,
        ))
        .add_path(PathBuf::from("/repo/a.js"))
        .set_flag(Flag::Rescan)));
        let changes = acc.drain();
        assert!(changes.paths.contains("/repo/a.js"), "{:?}", changes.paths);
        assert!(
            changes
                .watcher_error
                .is_some_and(|reason| reason.contains("rescan required")),
            "the lost events are still reported"
        );
    }

    #[test]
    fn notify_error_keeps_affected_paths_and_does_not_replace_registration_errors() {
        let mut acc = Accumulator {
            watch_errors: vec!["could not watch missing directory".to_string()],
            ..Accumulator::default()
        };
        acc.record_event(Err(notify::Error::generic("permission denied")
            .add_path(PathBuf::from("affected"))
            .add_path(PathBuf::from("repo/.git/config"))));
        let changes = acc.drain();
        assert_eq!(changes.paths, BTreeSet::from(["affected".to_string()]));
        let first = changes.watcher_error.expect("watcher error");
        assert!(first.contains("missing directory"), "{first}");
        assert!(first.contains("permission denied"), "{first}");
        assert!(first.contains("affected"), "{first}");
        acc.record_event(Ok(Event::new(EventKind::Other).set_flag(Flag::Rescan)));
        assert_eq!(acc.drain().watcher_error.as_deref(), Some(first.as_str()));
    }
}
