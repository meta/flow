/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Small MIT / Apache-2.0 crates vendored locally so `flow_oxc_linter` builds
//! without adding top-level entries to `third-party/rust/Cargo.toml`.

pub(crate) mod javascript_globals;
pub(crate) mod json_strip_comments;
pub(crate) mod language_tags;
pub(crate) mod nodejs_built_in_modules;
pub(crate) mod rust_lapper;
