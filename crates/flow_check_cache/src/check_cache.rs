/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use flow_typing_context::ArenaId;
use flow_typing_context::ContextArena;
use flow_typing_context::ContextStore;

/// The contexts that checking a file creates for its dependencies, and the context the builtins
/// are merged in, kept so that checking the next file can reuse them.
///
/// A check borrows the cache, so the cache can only be flushed between checks. All dependency
/// contexts share a single component context in the dependency arena.
pub struct CheckCache {
    /// The arena the builtins are merged in, once they are asked for.
    builtins: Option<ContextArena>,
    dependencies: ContextArena,
    capacity: usize,
}

impl CheckCache {
    /// A cache which is flushed by [CheckCache::trim] once it holds `capacity` dependencies.
    pub fn create(capacity: usize) -> Self {
        CheckCache {
            builtins: None,
            dependencies: ContextArena::new(),
            capacity,
        }
    }

    /// Has the contexts made with this cache find the builtins that `merge_builtins` merges into
    /// an arena the first time. The cached dependency contexts read these, so the cache has to be
    /// cleared whenever the libraries they come from change.
    pub fn ensure_builtins(&mut self, merge_builtins: impl FnOnce(&mut ContextArena)) {
        self.builtins.get_or_insert_with(|| {
            let mut arena = ContextArena::new();
            merge_builtins(&mut arena);
            arena
        });
    }

    /// The arena that owns the dependency contexts.
    pub fn dependencies(&self) -> ArenaId {
        self.dependencies.id()
    }

    /// Runs `f` with a store of `arena`, the arena of a checked file, that has the dependencies
    /// and then the builtins upstream.
    pub fn with_store<R>(
        &mut self,
        arena: &mut ContextArena,
        f: impl FnOnce(ContextStore<'_>) -> R,
    ) -> R {
        let mut builtins = self
            .builtins
            .as_mut()
            .map(|builtins| ContextStore::new(builtins, None));
        let mut dependencies = ContextStore::new(
            &mut self.dependencies,
            match &mut builtins {
                Some(builtins) => Some(builtins),
                None => None,
            },
        );
        f(ContextStore::new(arena, Some(&mut dependencies)))
    }

    /// Drops the dependency contexts. The builtins are kept.
    pub fn clear_dependencies(&mut self) {
        self.dependencies.clear();
    }

    /// Drops the dependency contexts once there are `capacity` of them, and tells whether it did.
    pub fn trim(&mut self) -> bool {
        let full = self.dependencies.dependency_count() >= self.capacity;
        if full {
            self.clear_dependencies();
        }
        full
    }

    /// Drops everything, the builtins included.
    pub fn clear(&mut self) {
        self.clear_dependencies();
        self.builtins = None;
    }
}
