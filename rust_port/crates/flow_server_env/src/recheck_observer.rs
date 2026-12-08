/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Reports files whose Flow state a recheck may affect.
//!
//! Flow already computes both lists: files whose parse changed or was removed, and files selected
//! for checking after the skip filter. Missed watcher updates and server reinitialization have
//! unknown scope. If the check filter excludes any `node_modules` dependents, Flow also reports
//! the dependent list before filtering.

use std::sync::OnceLock;

use flow_parser::file_key::FileKey;

/// Receives a file list, or `None` if any file may be affected. An attempt can report more than
/// once, repeat files, and still be cancelled. A report does not mean the recheck committed.
pub type OnRecheck = fn(Option<&[&FileKey]>);

static OBSERVER: OnceLock<OnRecheck> = OnceLock::new();

/// Sets the process's observer; false if one is already set.
pub fn set_recheck_observer(observer: OnRecheck) -> bool {
    OBSERVER.set(observer).is_ok()
}

/// Reports `files`, iterating them only if there is an observer.
pub fn notify<'a>(files: impl IntoIterator<Item = &'a FileKey>) {
    if let Some(observer) = OBSERVER.get() {
        let files: Vec<&FileKey> = files.into_iter().collect();
        observer(Some(&files));
    }
}

/// Reports unknown scope.
pub fn notify_unknown() {
    if let Some(observer) = OBSERVER.get() {
        observer(None);
    }
}
