/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Fresh identifier generator avoiding collisions with user identifiers.

use std::collections::HashSet;

/// Generates collision-free synthetic identifier names with a given prefix.
#[derive(Debug, Default)]
pub struct GenId {
    prefix: String,
    used: HashSet<String>,
    counter: usize,
}

impl GenId {
    pub fn new(prefix: impl Into<String>) -> Self {
        Self {
            prefix: prefix.into(),
            used: HashSet::new(),
            counter: 0,
        }
    }

    pub fn add_usage(&mut self, name: &str) {
        self.used.insert(name.to_owned());
    }

    /// Pre-seed all identifier-like words appearing in `source` so synthetic
    /// identifiers and labels never collide with bindings, references, or
    /// labels appearing anywhere in the program (including after the lowering
    /// site).
    pub fn seed_from_source(&mut self, source: &str) {
        let mut start = None;
        for (idx, ch) in source.char_indices() {
            let is_part = ch.is_alphanumeric() || ch == '_' || ch == '$';
            match (start, is_part) {
                (None, true) if !ch.is_ascii_digit() => start = Some(idx),
                (Some(s), false) => {
                    self.used.insert(source[s..idx].to_owned());
                    start = None;
                }
                _ => {}
            }
        }
        if let Some(s) = start {
            self.used.insert(source[s..].to_owned());
        }
    }

    pub fn fresh(&mut self, base: &str) -> String {
        let candidate = format!("{}_{}", self.prefix, base);
        if !self.used.contains(&candidate) {
            self.used.insert(candidate.clone());
            return candidate;
        }
        loop {
            let idx = self.counter;
            self.counter += 1;
            let name = format!("{}_{}_{}", self.prefix, base, idx);
            if !self.used.contains(&name) {
                self.used.insert(name.clone());
                return name;
            }
        }
    }
}
