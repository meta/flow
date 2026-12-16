/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Bridge connecting Flow's parsing, module resolution, and `type_sig` phases to `tsrs_checker`
//! for TypeScript file type checking.
//!
//! Architecture:
//! - Target TS file: converted directly from Flow's `flow_parser::ast::Program` -> `tsrs_ast::SourceFile`
//!   (never re-parsed by `tsrs_parser`), then bound by `tsrs_binder`.
//! - Cross-file dependencies (both TS and Flow files): translated strictly from Flow's
//!   `flow_type_sig::packed_type_sig::Module` -> ambient `tsrs_ast::SourceFile`, then bound by `tsrs_binder`.
//! - Global libraries (`tslib`, `[libs]`, global `.d.ts`, `declare global`): translated strictly from
//!   Flow's `flow_type_sig::packed_type_sig::Builtins` -> global ambient `tsrs_ast::SourceFile`, cached
//!   in a shared `tsrs_core::arena::Region`.

pub mod ast_convert;
pub mod program;
pub mod sig_convert;

use std::collections::BTreeMap;
use std::hash::Hash;
use std::hash::Hasher;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::OnceLock;
use std::sync::RwLock;
use std::sync::Weak;

use dupe::Dupe;
use flow_parser::ast;
use flow_parser::ast::statement::StatementInner;
use flow_parser::file_key::FileKey;
use flow_parser::loc::Loc;
use flow_parser::loc::Position;
use flow_type_sig::compact_table::Table;
use flow_type_sig::packed_type_sig;
use rustc_hash::FxHashMap;
use rustc_hash::FxHashSet;
use tsrs_ast::CommentDirective;
use tsrs_ast::CommentDirectiveKind;
use tsrs_ast::Diagnostic;
use tsrs_ast::SourceFile;
use tsrs_core::CompilerOptions;
use tsrs_core::Context;
use tsrs_core::ModuleKind;
use tsrs_core::P;
use tsrs_core::alloc_str;
use tsrs_core::arena::Region;
use tsrs_core::tspath::Path;
use tsrs_diagnostics::Category;
use tsrs_module::ModeAwareCache;
use tsrs_module::ModeAwareCacheKey;
use tsrs_module::ResolvedModule;

use crate::program::FlowTsrsProgram;
pub use crate::program::ResolvedDepTarget;
pub use crate::program::TsrsDepProvider;
use crate::program::normalize_tsrs_file_name;
use crate::program::tsrs_path_of;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TsrsDiagnosticCategory {
    Warning,
    Error,
    Suggestion,
    Message,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TsrsRelatedInfo {
    pub code: i32,
    pub message: String,
    pub file_name: Option<String>,
    pub loc: Option<Loc>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TsrsDiagnostic {
    pub code: i32,
    pub category: TsrsDiagnosticCategory,
    pub message: String,
    pub message_chain: Vec<String>,
    pub file_name: Option<String>,
    pub start: Option<u32>,
    pub len: Option<u32>,
    pub loc: Loc,
    pub related: Vec<TsrsRelatedInfo>,
}

/// A dependency module provided strictly as its Flow `PackedTypeSig::Module` + resolved requires.
pub struct DepModuleSig<'a> {
    pub file_name: String,
    pub module: &'a packed_type_sig::Module<Loc>,
    pub locs: Option<&'a Table<Loc>>,
    /// Resolved import specifier -> resolved target file name (from Flow's module resolution).
    pub resolved_requires: BTreeMap<String, String>,
    /// True if this dependency is a global script (no import/export) whose top-level bindings
    /// contribute to the global scope (as in TypeScript multi-file script tests).
    pub is_global_script: bool,
}

/// Cached bound `SourceFile`s translated from Flow's `PackedTypeSig::Builtins`, including
/// pre-merged ambient module `SourceFile`s for every target in `builtins.augmented_modules`.
/// Holds the `Region` that owns the arena allocations for the cached builtins ASTs.
pub struct BuiltinsCache {
    _region: Region,
    pub source_file: P<SourceFile>,
    pub path: Path,
    pub augmented_files: FxHashMap<String, P<SourceFile>>,
    pub augmented_file_keys: FxHashMap<String, FileKey>,
    pub builtin_module_refs: FxHashMap<String, (Option<FileKey>, String)>,
}

impl BuiltinsCache {
    pub fn new(builtins: &packed_type_sig::Builtins<Loc>, lib_file_name: &str) -> Self {
        let region = Region::new(1 << 20);
        let (converted, path) = {
            let _scope = region.enter();
            let converted = sig_convert::convert_builtins_to_source_files(builtins, lib_file_name);
            let path = converted.source_file.path().clone();
            (converted, path)
        };
        Self {
            _region: region,
            source_file: converted.source_file,
            path,
            augmented_files: converted.augmented_files,
            augmented_file_keys: converted.augmented_file_keys,
            builtin_module_refs: converted.builtin_module_refs,
        }
    }
}

struct WeakBuiltinsEntry {
    owner: Weak<packed_type_sig::Builtins<Loc>>,
    cell: Arc<OnceLock<Arc<BuiltinsCache>>>,
}

// SAFETY-FREE note: `Region` and `P<SourceFile>` are Send + Sync once bound and immutable.
// Each entry retains a `Weak` to the owning `Arc<Builtins>` so replaced `BuiltinsGroup`s are
// swept cleanly (preventing both ABA address reuse and unbounded memory leaks), and a per-entry
// `OnceLock` serializes cold-start conversion across concurrent Flow workers.
pub struct SharedBuiltinsCache {
    entries: Mutex<Vec<WeakBuiltinsEntry>>,
}

impl Default for SharedBuiltinsCache {
    fn default() -> Self {
        Self::new()
    }
}

impl SharedBuiltinsCache {
    pub fn new() -> Self {
        Self {
            entries: Mutex::new(Vec::new()),
        }
    }

    pub fn get_or_build(
        &self,
        builtins: &Arc<packed_type_sig::Builtins<Loc>>,
        lib_file_name: &str,
    ) -> Arc<BuiltinsCache> {
        let target_ptr = Arc::as_ptr(builtins);
        let cell = {
            let mut guard = self.entries.lock().expect("builtins cache lock");
            guard.retain(|e| e.owner.strong_count() > 0);
            if let Some(found) = guard
                .iter()
                .find(|e| std::ptr::eq(e.owner.as_ptr(), target_ptr))
            {
                found.cell.dupe()
            } else {
                let cell = Arc::new(OnceLock::new());
                guard.push(WeakBuiltinsEntry {
                    owner: Arc::downgrade(builtins),
                    cell: cell.dupe(),
                });
                cell
            }
        };
        cell.get_or_init(|| Arc::new(BuiltinsCache::new(builtins, lib_file_name)))
            .dupe()
    }
}

const DEP_SIG_CACHE_SHARDS: usize = 64;

enum LoadedDep {
    Sig(Arc<packed_type_sig::Module<Loc>>),
    UntypedJs(String, ast::Program<Loc, Loc>),
}

struct DepSigShard {
    files: RwLock<FxHashMap<FileKey, Option<P<SourceFile>>>>,
    // Monotonically initialized `None -> Some`; must never be replaced or cleared while
    // `SharedDepSigCache` is alive because worker `Checker`s hold `P<SourceFile>` pointers into it.
    region: Mutex<Option<Region>>,
}

impl DepSigShard {
    fn new() -> Self {
        Self {
            files: RwLock::new(FxHashMap::default()),
            region: Mutex::new(None),
        }
    }
}

/// Cross-worker cache of bound ambient `tsrs_ast::SourceFile`s converted from Flow's
/// `PackedTypeSig::Module` (or untyped JS AST), partitioned across a fixed set of `Region`
/// shards so every dependency is deserialized, converted, and bound at most once per check.
pub struct SharedDepSigCache {
    shards: Vec<DepSigShard>,
}

impl Default for SharedDepSigCache {
    fn default() -> Self {
        Self::new()
    }
}

impl SharedDepSigCache {
    pub fn new() -> Self {
        let mut shards = Vec::with_capacity(DEP_SIG_CACHE_SHARDS);
        for _ in 0..DEP_SIG_CACHE_SHARDS {
            shards.push(DepSigShard::new());
        }
        Self { shards }
    }

    fn shard_for(&self, file_key: &FileKey) -> &DepSigShard {
        let mut hasher = rustc_hash::FxHasher::default();
        file_key.hash(&mut hasher);
        let idx = (hasher.finish() as usize) % self.shards.len();
        &self.shards[idx]
    }

    pub fn get_or_convert(
        &self,
        file_key: &FileKey,
        norm_path: &str,
        provider: &dyn TsrsDepProvider,
        compiler_options: &CompilerOptions,
    ) -> Option<P<SourceFile>> {
        let shard = self.shard_for(file_key);
        if let Some(&cached) = shard
            .files
            .read()
            .expect("dep sig cache read")
            .get(file_key)
        {
            return cached;
        }
        let loaded = if let Some(sig) = provider.load_module_sig(file_key) {
            LoadedDep::Sig(sig)
        } else if let Some((source, ast)) = provider.load_untyped_js(file_key) {
            LoadedDep::UntypedJs(source, ast)
        } else {
            shard
                .files
                .write()
                .expect("dep sig cache write")
                .entry(file_key.dupe())
                .or_insert(None);
            return None;
        };
        let mut region_guard = shard.region.lock().expect("dep sig region lock");
        if let Some(&cached) = shard
            .files
            .read()
            .expect("dep sig cache read")
            .get(file_key)
        {
            return cached;
        }
        let region = region_guard.get_or_insert_with(|| Region::new_in_large_slabs(1 << 20));
        let converted = {
            let _scope = region.enter();
            match loaded {
                LoadedDep::Sig(sig) => {
                    sig_convert::convert_module_sig_to_source_file(&sig, norm_path, false)
                }
                LoadedDep::UntypedJs(source, ast) => {
                    ast_convert::convert_flow_program_to_source_file(
                        norm_path,
                        &source,
                        &ast,
                        compiler_options,
                    )
                }
            }
        };
        let result = *shard
            .files
            .write()
            .expect("dep sig cache write")
            .entry(file_key.dupe())
            .or_insert(Some(converted));
        drop(region_guard);
        result
    }
}

/// Input to single-file TypeScript checking through `tsrs_checker`.
pub struct TsrsCheckInput<'a> {
    pub file_key: FileKey,
    pub file_name: String,
    pub source_text: &'a str,
    pub ast: &'a ast::Program<Loc, Loc>,
    /// Resolved import specifier -> target file name for the target file (from Flow).
    pub resolved_requires: BTreeMap<String, String>,
    /// Reachable dependencies, provided strictly via their Flow `PackedTypeSig::Module`.
    pub deps: &'a [DepModuleSig<'a>],
    /// Global builtins, provided strictly via Flow's `PackedTypeSig::Builtins`.
    pub builtins: Option<Arc<BuiltinsCache>>,
    /// Direct uncached builtins (used when caller does not supply a prebuilt `BuiltinsCache`).
    pub uncached_builtins: Option<&'a packed_type_sig::Builtins<Loc>>,
    pub compiler_options: CompilerOptions,
    pub current_directory: String,
    /// When true, include global diagnostics from `checker.get_global_diagnostics()`.
    pub include_global_diagnostics: bool,
}

/// Input for checking a single TypeScript file through a persistent [`TsrsWorkerSession`].
pub struct TsrsTargetInput<'a> {
    pub file_key: FileKey,
    pub file_name: String,
    pub source_text: &'a str,
    pub ast: &'a ast::Program<Loc, Loc>,
}

/// Default cap on lazily loaded dependencies per worker session before recycling the worker
/// `Checker` (bounds heap-allocated `tsrs_checker` `FxHashMap`s and `LazyDepCache` tables that are
/// outside `Region::allocated_bytes()`). Dependency `SourceFile`s remain shared in
/// [`SharedDepSigCache`], so recycling does not re-convert or re-bind them.
pub const DEFAULT_MAX_CACHED_DEPS: usize = 2048;
/// Default cap on per-worker `tsrs` arena capacity before recycling (64 MiB).
pub const DEFAULT_MAX_REGION_BYTES: usize = 64 * 1024 * 1024;

struct WorkerCheckerInner {
    // Drop order is load-bearing: `checker` holds pointers into `_region`, `_dep_cache`, and
    // `_builtins`, and `_region` owns `program` (whose drop list must run before `_dep_cache` and
    // `_builtins` drop).
    checker: Box<tsrs_checker::Checker>,
    program: P<FlowTsrsProgram>,
    checked_paths: FxHashSet<String>,
    _region: Region,
    _dep_cache: Option<Arc<SharedDepSigCache>>,
    _builtins: Option<Arc<BuiltinsCache>>,
}

struct ActiveTargetGuard(P<FlowTsrsProgram>);

impl Drop for ActiveTargetGuard {
    fn drop(&mut self) {
        self.0.clear_active_target();
    }
}

/// Per-worker persistent `tsrs_checker` session.
///
/// Builtins (`MasterContext` `PackedTypeSig::Builtins`) are merged into the worker's `Checker`
/// once per session, and cross-file dependencies are loaded lazily on demand from Flow's
/// `Transaction` (`PackedTypeSig::Module`) through the cross-worker [`SharedDepSigCache`] until
/// [`Self::clear`] or the configured budget triggers an O(1) region reset.
pub struct TsrsWorkerSession {
    builtins: Option<Arc<BuiltinsCache>>,
    dep_cache: Option<Arc<SharedDepSigCache>>,
    provider: Arc<dyn TsrsDepProvider>,
    compiler_options: CompilerOptions,
    current_directory: String,
    max_cached_deps: usize,
    max_region_bytes: usize,
    inner: Option<WorkerCheckerInner>,
}

impl TsrsWorkerSession {
    pub fn new(
        builtins: Option<Arc<BuiltinsCache>>,
        dep_cache: Option<Arc<SharedDepSigCache>>,
        provider: Arc<dyn TsrsDepProvider>,
        compiler_options: CompilerOptions,
        current_directory: String,
    ) -> Self {
        let current_directory = if current_directory.is_empty() {
            "/".to_string()
        } else {
            normalize_tsrs_file_name(&current_directory)
        };
        Self {
            builtins,
            dep_cache,
            provider,
            compiler_options,
            current_directory,
            max_cached_deps: DEFAULT_MAX_CACHED_DEPS,
            max_region_bytes: DEFAULT_MAX_REGION_BYTES,
            inner: None,
        }
    }

    /// Drops the cached `Checker` and worker `Region`. Shared `BuiltinsCache` and
    /// `SharedDepSigCache` are preserved so the next TS file rebuilds cheaply.
    pub fn clear(&mut self) {
        self.inner = None;
    }

    fn take_inner(&mut self) -> WorkerCheckerInner {
        let existing = self.inner.take().filter(|inner| {
            inner.program.cached_dep_count() < self.max_cached_deps
                && inner._region.allocated_bytes() < self.max_region_bytes
        });
        existing.unwrap_or_else(|| {
            // Use a registered `Region::new` rather than `new_scratch`: `BuiltinsCache` sets
            // `ANY_REGION = true`, so `enter_owner`/`enter_table_owner` look up `Region::containing`
            // and would fall back to the never-freed thread arena on an unregistered region.
            let region = Region::new(4 << 20);
            let (program, checker) = {
                let _scope = region.enter();
                let mut source_files: Vec<P<SourceFile>> = Vec::new();
                let mut default_lib_paths: FxHashSet<Path> = FxHashSet::default();
                if let Some(cached) = &self.builtins {
                    source_files.push(cached.source_file);
                    default_lib_paths.insert(cached.path.clone());
                }
                let options = P::new(self.compiler_options.clone());
                let program = P::new(FlowTsrsProgram::new_lazy(
                    options,
                    source_files,
                    default_lib_paths,
                    self.current_directory.clone(),
                    self.provider.dupe(),
                    self.builtins.dupe(),
                    self.dep_cache.dupe(),
                ));
                let checker = tsrs_checker::new_checker(program.get());
                (program, checker)
            };
            WorkerCheckerInner {
                checker,
                program,
                checked_paths: FxHashSet::default(),
                _region: region,
                _dep_cache: self.dep_cache.dupe(),
                _builtins: self.builtins.dupe(),
            }
        })
    }

    /// Checks one TypeScript file using Flow's AST for the target and Flow's `PackedTypeSig`
    /// loaded lazily on demand for dependencies.
    pub fn check_file(&mut self, input: &TsrsTargetInput<'_>) -> Vec<TsrsDiagnostic> {
        if crate::program::has_ts_nocheck_directive(input.source_text) {
            return Vec::new();
        }
        let target_norm_name = normalize_tsrs_file_name(&input.file_name);
        if needs_isolated_ast(input.ast) {
            return self.check_file_isolated_lazy(input, &target_norm_name, &[]);
        }

        // If this file was already checked earlier or loaded as an ambient dependency signature
        // in the persistent worker `Checker`, check it in an isolated checker instead of
        // discarding the worker's warm `Checker` and its memoized library/dependency types.
        if let Some(inner) = &self.inner
            && inner.program.cached_dep_count() < self.max_cached_deps
            && inner._region.allocated_bytes() < self.max_region_bytes
            && (inner.checked_paths.contains(&target_norm_name)
                || inner.program.has_cached_dep(&target_norm_name))
        {
            return self.check_file_isolated_lazy(input, &target_norm_name, &[]);
        }

        // Take ownership of `WorkerCheckerInner` for the duration of the check so any unwind
        // drops a potentially half-mutated `Checker` instead of reusing it on later files.
        let mut inner = self.take_inner();
        let outcome = {
            let _scope = inner._region.enter();
            let target_sf = ast_convert::convert_flow_program_to_source_file(
                &input.file_name,
                input.source_text,
                input.ast,
                &self.compiler_options,
            );
            // Safety net: if tsrs_binder found script-level globals, augmentations, ambient
            // modules, or UMD `export as namespace`, run an isolated checker so the persistent
            // worker checker's global symbol table is never polluted.
            if !tsrs_ast::is_external_or_common_js_module(target_sf)
                || !target_sf.module_augmentations().is_empty()
                || !target_sf.pattern_ambient_modules().is_empty()
                || target_sf.global_exports().is_some()
                || !target_sf.ambient_module_names().is_empty()
            {
                None
            } else {
                inner.program.set_active_target(
                    &target_norm_name,
                    input.file_key.dupe(),
                    target_sf,
                );
                let _target_guard = ActiveTargetGuard(inner.program);
                let check_ctx = Context::default();
                let sem_diags = inner
                    .checker
                    .get_diagnostics_exported(&check_ctx, target_sf);
                inner.checked_paths.insert(target_norm_name.clone());
                let active_referenced = inner.program.take_active_target_referenced();
                let augmenting_deps = inner.program.take_augmenting_deps();
                let diags = finalize_target_diagnostics(
                    target_sf,
                    &sem_diags,
                    &input.file_key,
                    &target_norm_name,
                    input.source_text,
                );
                Some((diags, active_referenced, augmenting_deps))
            }
        };
        match outcome {
            Some((diags, active_referenced, augmenting_deps)) => {
                // If a self-import or cycle bound cached dep links to `target_sf`, drop `inner`
                // rather than keeping it so `target_sf` never leaks into subsequent files.
                if !active_referenced {
                    self.inner = Some(inner);
                }
                if !augmenting_deps.is_empty() {
                    return self.check_file_isolated_lazy(
                        input,
                        &target_norm_name,
                        &augmenting_deps,
                    );
                }
                diags
            }
            None => {
                self.inner = Some(inner);
                self.check_file_isolated_lazy(input, &target_norm_name, &[])
            }
        }
    }

    fn check_file_isolated_lazy(
        &self,
        input: &TsrsTargetInput<'_>,
        target_norm_name: &str,
        initial_augmenting_deps: &[(FileKey, String)],
    ) -> Vec<TsrsDiagnostic> {
        let mut augmenting_deps: Vec<(FileKey, String)> = initial_augmenting_deps.to_vec();
        let mut seen_aug_paths: FxHashSet<String> = augmenting_deps
            .iter()
            .map(|(_, path)| path.clone())
            .collect();
        // Loop at most twice: pass 1 checks and discovers any transitive augmenting dep that
        // `initialize_checker()` needs in `source_files()`, pass 2 includes them up front.
        for pass in 0..2 {
            let region = Region::new(1 << 20);
            let (result, newly_discovered) = {
                let _scope = region.enter();
                let mut source_files: Vec<P<SourceFile>> = Vec::new();
                let mut default_lib_paths: FxHashSet<Path> = FxHashSet::default();
                if let Some(cached) = &self.builtins {
                    source_files.push(cached.source_file);
                    default_lib_paths.insert(cached.path.clone());
                }
                let mut preloaded_keys: Vec<(FileKey, String)> = Vec::new();
                for (dep_fk, dep_norm) in &augmenting_deps {
                    let dep_sf = if let Some(cache) = &self.dep_cache {
                        cache.get_or_convert(
                            dep_fk,
                            dep_norm,
                            self.provider.as_ref(),
                            &self.compiler_options,
                        )
                    } else {
                        self.provider.load_module_sig(dep_fk).map(|sig| {
                            sig_convert::convert_module_sig_to_source_file(&sig, dep_norm, false)
                        })
                    };
                    if let Some(dep_sf) = dep_sf {
                        source_files.push(dep_sf);
                        preloaded_keys.push((dep_fk.dupe(), dep_norm.clone()));
                    }
                }
                let target_sf = ast_convert::convert_flow_program_to_source_file(
                    &input.file_name,
                    input.source_text,
                    input.ast,
                    &self.compiler_options,
                );
                source_files.push(target_sf);
                let options = P::new(self.compiler_options.clone());
                let program = P::new(FlowTsrsProgram::new_lazy(
                    options,
                    source_files,
                    default_lib_paths,
                    self.current_directory.clone(),
                    self.provider.dupe(),
                    self.builtins.dupe(),
                    self.dep_cache.dupe(),
                ));
                for (dep_fk, dep_norm) in preloaded_keys {
                    program.register_file_key(&dep_norm, dep_fk);
                }
                program.set_active_target(target_norm_name, input.file_key.dupe(), target_sf);
                let _target_guard = ActiveTargetGuard(program);
                let mut checker = tsrs_checker::new_checker(program.get());
                let check_ctx = Context::default();
                let sem_diags = checker.get_diagnostics_exported(&check_ctx, target_sf);
                let newly_discovered = program.take_augmenting_deps();
                let result = finalize_target_diagnostics(
                    target_sf,
                    &sem_diags,
                    &input.file_key,
                    target_norm_name,
                    input.source_text,
                );
                drop(checker);
                (result, newly_discovered)
            };
            drop(region);
            let mut added = false;
            if pass == 0 {
                for (fk, path) in newly_discovered {
                    if seen_aug_paths.insert(path.clone()) {
                        augmenting_deps.push((fk, path));
                        added = true;
                    }
                }
            }
            if !added {
                return result;
            }
        }
        Vec::new()
    }
}

fn stmt_is_augmentation_or_global(stmt: &StatementInner<Loc, Loc>) -> bool {
    match stmt {
        StatementInner::DeclareModule { .. }
        | StatementInner::DeclareModuleExports { .. }
        | StatementInner::NamespaceExportDeclaration { .. } => true,
        StatementInner::DeclareNamespace { inner, .. } => {
            matches!(inner.id, ast::statement::declare_namespace::Id::Global(_))
        }
        StatementInner::ExportNamedDeclaration { inner, .. } => inner
            .declaration
            .as_ref()
            .is_some_and(|decl| stmt_is_augmentation_or_global(decl)),
        StatementInner::DeclareExportDeclaration { inner, .. } => {
            inner.declaration.as_ref().is_some_and(|decl| {
                matches!(
                    decl,
                    ast::statement::declare_export_declaration::Declaration::Namespace { .. }
                )
            })
        }
        _ => false,
    }
}

fn needs_isolated_ast(program: &ast::Program<Loc, Loc>) -> bool {
    let mut has_module_indicator = false;
    for stmt in program.statements.iter() {
        if stmt_is_augmentation_or_global(stmt) {
            return true;
        }
        match &**stmt {
            StatementInner::ImportDeclaration { .. }
            | StatementInner::ImportEqualsDeclaration { .. }
            | StatementInner::ExportNamedDeclaration { .. }
            | StatementInner::ExportDefaultDeclaration { .. }
            | StatementInner::ExportAssignment { .. }
            | StatementInner::DeclareExportDeclaration { .. } => {
                has_module_indicator = true;
            }
            _ => {}
        }
    }
    !has_module_indicator
}

fn finalize_target_diagnostics(
    target_sf: P<SourceFile>,
    sem_diags: &[P<Diagnostic>],
    target_file_key: &FileKey,
    target_norm_name: &str,
    source_text: &str,
) -> Vec<TsrsDiagnostic> {
    let mut raw_diags: Vec<P<Diagnostic>> = Vec::new();
    raw_diags.extend_from_slice(target_sf.bind_diagnostics());
    // Filter strictly by `P<SourceFile>` pointer identity so a cached dependency `SourceFile`
    // sharing the same path can never contribute diagnostics to this target check.
    for &d in sem_diags {
        if d.file().is_none_or(|f| f == target_sf) {
            raw_diags.push(d);
        }
    }
    let line_starts = compute_line_starts(source_text);
    let filtered = apply_comment_directives(
        &raw_diags,
        target_sf,
        &line_starts,
        source_text.len() as u32,
    );
    filtered
        .into_iter()
        .map(|d| extract_diagnostic(d, target_file_key, target_norm_name, &line_starts, false))
        .collect()
}

/// Checks a single TypeScript file using Flow's parsed AST (for the target file) and Flow's
/// `PackedTypeSig` (for all dependencies and global libs), delegating type checking to `tsrs_checker`.
pub fn check_ts_file(input: &TsrsCheckInput<'_>) -> Vec<TsrsDiagnostic> {
    if crate::program::has_ts_nocheck_directive(input.source_text) {
        return Vec::new();
    }
    let region = Region::new(1 << 20);
    let diagnostics = {
        let _scope = region.enter();
        check_ts_file_in_region(input)
    };
    drop(region);
    diagnostics
}

fn check_ts_file_in_region(input: &TsrsCheckInput<'_>) -> Vec<TsrsDiagnostic> {
    let mut source_files: Vec<P<SourceFile>> = Vec::new();
    let mut default_lib_paths: FxHashSet<Path> = FxHashSet::default();
    let mut resolved_modules: FxHashMap<Path, ModeAwareCache<P<ResolvedModule>>> =
        FxHashMap::default();

    // 1. Global builtins from Flow's PackedTypeSig::Builtins.
    let mut eager_augmented_files: FxHashMap<String, P<SourceFile>> = FxHashMap::default();
    let mut eager_builtin_module_refs: FxHashMap<String, (Option<FileKey>, String)> =
        FxHashMap::default();
    let mut builtins_lib_path: Option<Path> = None;
    if let Some(cached) = &input.builtins {
        source_files.push(cached.source_file);
        default_lib_paths.insert(cached.path.clone());
        builtins_lib_path = Some(cached.path.clone());
        eager_augmented_files.extend(cached.augmented_files.iter().map(|(k, &v)| (k.clone(), v)));
        eager_builtin_module_refs.extend(
            cached
                .builtin_module_refs
                .iter()
                .map(|(k, (fk, s))| (k.clone(), (fk.dupe(), s.clone()))),
        );
    } else if let Some(builtins) = input.uncached_builtins {
        let converted = sig_convert::convert_builtins_to_source_files(builtins, "/.lib/lib.d.ts");
        let path = converted.source_file.path().clone();
        default_lib_paths.insert(path.clone());
        builtins_lib_path = Some(path);
        source_files.push(converted.source_file);
        eager_augmented_files = converted.augmented_files;
        eager_builtin_module_refs = converted.builtin_module_refs;
    }

    // 2. Dependencies strictly from Flow's PackedTypeSig::Module (preferring pre-merged
    // `Builtins::augmented_modules` when present, unless the target itself is an augmenting file).
    let target_is_augmenting = needs_isolated_ast(input.ast);
    let typed_dep_paths: std::collections::HashSet<String> = input
        .deps
        .iter()
        .map(|d| normalize_tsrs_file_name(&d.file_name))
        .collect();
    let mut dep_requires_by_norm: FxHashMap<String, &BTreeMap<String, String>> =
        FxHashMap::default();
    for dep in input.deps {
        dep_requires_by_norm.insert(
            normalize_tsrs_file_name(&dep.file_name),
            &dep.resolved_requires,
        );
    }
    let resolve_eager_bref =
        |src_fk: &Option<FileKey>, raw_spec: &str, fallback_norm: Option<&str>| -> Option<String> {
            if let Some(fk) = src_fk {
                let src_norm = normalize_tsrs_file_name(&fk.to_absolute());
                if let Some(reqs) = dep_requires_by_norm.get(&src_norm)
                    && let Some(target) = reqs.get(raw_spec)
                {
                    return Some(target.clone());
                }
            }
            if let Some(fb) = fallback_norm
                && let Some(reqs) = dep_requires_by_norm.get(fb)
                && let Some(target) = reqs.get(raw_spec)
            {
                return Some(target.clone());
            }
            None
        };
    if let Some(lib_path) = &builtins_lib_path
        && !eager_builtin_module_refs.is_empty()
    {
        let mut cache: ModeAwareCache<P<ResolvedModule>> = ModeAwareCache::default();
        for (bref_spec, (src_fk, raw_spec)) in &eager_builtin_module_refs {
            if let Some(target) = resolve_eager_bref(src_fk, raw_spec, None) {
                let norm = normalize_tsrs_file_name(&target);
                let has_typed_sig = typed_dep_paths.contains(&norm);
                let rm = FlowTsrsProgram::make_resolved_module(raw_spec, &target, has_typed_sig);
                insert_resolved_module(&mut cache, bref_spec, rm);
            }
        }
        resolved_modules.insert(lib_path.clone(), cache);
    }
    for dep in input.deps {
        let dep_norm = normalize_tsrs_file_name(&dep.file_name);
        let used_augmented = !target_is_augmenting && eager_augmented_files.contains_key(&dep_norm);
        let dep_sf = if used_augmented {
            eager_augmented_files[&dep_norm]
        } else {
            sig_convert::convert_module_sig_to_source_file(
                dep.module,
                &dep.file_name,
                dep.is_global_script,
            )
        };
        let dep_path = dep_sf.path().clone();
        if !dep.resolved_requires.is_empty()
            || (used_augmented && !eager_builtin_module_refs.is_empty())
        {
            let mut cache: ModeAwareCache<P<ResolvedModule>> = ModeAwareCache::default();
            for (spec, target) in &dep.resolved_requires {
                let norm = normalize_tsrs_file_name(target);
                let has_typed_sig = typed_dep_paths.contains(&norm);
                let rm = FlowTsrsProgram::make_resolved_module(spec, target, has_typed_sig);
                insert_resolved_module(&mut cache, spec, rm);
            }
            if used_augmented {
                for (bref_spec, (src_fk, raw_spec)) in &eager_builtin_module_refs {
                    if let Some(target) = resolve_eager_bref(src_fk, raw_spec, Some(&dep_norm)) {
                        let norm = normalize_tsrs_file_name(&target);
                        let has_typed_sig = typed_dep_paths.contains(&norm);
                        let rm =
                            FlowTsrsProgram::make_resolved_module(raw_spec, &target, has_typed_sig);
                        insert_resolved_module(&mut cache, bref_spec, rm);
                    }
                }
            }
            resolved_modules.insert(dep_path, cache);
        }
        source_files.push(dep_sf);
    }

    // 3. Target file converted from Flow's already-parsed AST (never re-parsed by tsrs_parser).
    let target_sf = ast_convert::convert_flow_program_to_source_file(
        &input.file_name,
        input.source_text,
        input.ast,
        &input.compiler_options,
    );
    let target_path = target_sf.path().clone();
    if !input.resolved_requires.is_empty() {
        let mut cache: ModeAwareCache<P<ResolvedModule>> = ModeAwareCache::default();
        for (spec, target) in &input.resolved_requires {
            let norm = normalize_tsrs_file_name(target);
            let has_typed_sig = typed_dep_paths.contains(&norm);
            let rm = FlowTsrsProgram::make_resolved_module(spec, target, has_typed_sig);
            insert_resolved_module(&mut cache, spec, rm);
        }
        resolved_modules.insert(target_path, cache);
    }
    source_files.push(target_sf);

    let options = P::new(input.compiler_options.clone());
    let current_dir = if input.current_directory.is_empty() {
        "/".to_string()
    } else {
        normalize_tsrs_file_name(&input.current_directory)
    };
    let program = P::new(FlowTsrsProgram::new(
        options,
        source_files,
        resolved_modules,
        default_lib_paths,
        current_dir,
    ));

    let mut checker = tsrs_checker::new_checker(program.get());
    let mut raw_diags: Vec<P<Diagnostic>> = Vec::new();
    // Bind diagnostics on target file.
    raw_diags.extend_from_slice(target_sf.bind_diagnostics());
    // Semantic diagnostics on target file.
    let check_ctx = Context::default();
    let sem_diags = checker.get_diagnostics_exported(&check_ctx, target_sf);
    raw_diags.extend(sem_diags);
    if input.include_global_diagnostics {
        raw_diags.extend(checker.get_global_diagnostics());
    }

    // Apply TypeScript @ts-expect-error / @ts-ignore comment directives on target file.
    let line_starts = compute_line_starts(input.source_text);
    let filtered = apply_comment_directives(
        &raw_diags,
        target_sf,
        &line_starts,
        input.source_text.len() as u32,
    );

    let target_file_key = input.file_key.dupe();
    let target_norm_name = normalize_tsrs_file_name(&input.file_name);
    let result: Vec<TsrsDiagnostic> = filtered
        .into_iter()
        .map(|d| extract_diagnostic(d, &target_file_key, &target_norm_name, &line_starts, true))
        .collect();
    drop(checker);
    result
}

fn insert_resolved_module(
    cache: &mut ModeAwareCache<P<ResolvedModule>>,
    spec: &str,
    rm: P<ResolvedModule>,
) {
    let name = alloc_str(spec);
    cache.insert(
        ModeAwareCacheKey {
            name,
            mode: ModuleKind::NONE,
        },
        rm,
    );
    cache.insert(
        ModeAwareCacheKey {
            name,
            mode: ModuleKind::ESM,
        },
        rm,
    );
    cache.insert(
        ModeAwareCacheKey {
            name,
            mode: ModuleKind::COMMON_JS,
        },
        rm,
    );
}

fn apply_comment_directives(
    raw_diags: &[P<Diagnostic>],
    target_sf: P<SourceFile>,
    line_starts: &[u32],
    text_len: u32,
) -> Vec<P<Diagnostic>> {
    let directives: &[CommentDirective] = target_sf.comment_directives.get();
    if directives.is_empty() {
        return raw_diags.to_vec();
    }
    // Map each target-line (the line immediately following a directive comment) -> directive index.
    let mut line_to_directive: FxHashMap<usize, usize> = FxHashMap::default();
    for (idx, dir) in directives.iter().enumerate() {
        let end_off = dir.loc.end().source_offset().unwrap_or(0).min(text_len);
        let dir_line = offset_to_line(line_starts, end_off);
        line_to_directive.insert(dir_line + 1, idx);
    }
    let mut used = vec![false; directives.len()];
    let mut kept = Vec::with_capacity(raw_diags.len());
    for &d in raw_diags {
        let same_file = d.file() == Some(target_sf);
        if same_file {
            let pos = d.pos().unwrap_or(0).min(text_len);
            let line = offset_to_line(line_starts, pos);
            if let Some(&dir_idx) = line_to_directive.get(&line) {
                used[dir_idx] = true;
                continue;
            }
        }
        kept.push(d);
    }
    for (idx, dir) in directives.iter().enumerate() {
        if !used[idx] && dir.kind == CommentDirectiveKind::ExpectError {
            let unused = tsrs_ast::new_diagnostic(
                Some(target_sf),
                dir.loc,
                &tsrs_diagnostics::UNUSED_TS_EXPECT_ERROR_DIRECTIVE,
                &[],
            );
            kept.push(unused);
        }
    }
    kept
}

fn extract_diagnostic(
    d: P<Diagnostic>,
    target_file_key: &FileKey,
    target_norm_name: &str,
    target_line_starts: &[u32],
    include_related: bool,
) -> TsrsDiagnostic {
    let category = match d.category() {
        Category::Warning => TsrsDiagnosticCategory::Warning,
        Category::Error => TsrsDiagnosticCategory::Error,
        Category::Suggestion => TsrsDiagnosticCategory::Suggestion,
        Category::Message => TsrsDiagnosticCategory::Message,
    };
    let message = d.localize();
    let mut message_chain = Vec::new();
    flatten_chain(d.message_chain(), &mut message_chain);
    let file_name = d.file().map(|f| f.file_name().to_string());
    let start = d.pos();
    let len = d.len();
    let loc = match (d.file(), start, len) {
        (Some(sf), Some(pos), Some(l)) => {
            if sf.file_name() == target_norm_name {
                offsets_to_loc(
                    target_file_key,
                    target_line_starts,
                    pos,
                    pos.saturating_add(l),
                )
            } else {
                let starts = compute_line_starts(sf.text());
                let fk = FileKey::source_file_of_absolute(sf.file_name());
                offsets_to_loc(&fk, &starts, pos, pos.saturating_add(l))
            }
        }
        _ => Loc {
            source: Some(target_file_key.dupe()),
            start: Position { line: 1, column: 0 },
            end: Position { line: 1, column: 0 },
        },
    };
    let related = if include_related {
        d.related_information()
            .iter()
            .map(|&r| {
                let r_file_name = r.file().map(|f| f.file_name().to_string());
                let r_loc = match (r.file(), r.pos(), r.len()) {
                    (Some(sf), Some(pos), Some(l)) => {
                        if sf.file_name() == target_norm_name {
                            Some(offsets_to_loc(
                                target_file_key,
                                target_line_starts,
                                pos,
                                pos.saturating_add(l),
                            ))
                        } else {
                            let starts = compute_line_starts(sf.text());
                            let fk = FileKey::source_file_of_absolute(sf.file_name());
                            Some(offsets_to_loc(&fk, &starts, pos, pos.saturating_add(l)))
                        }
                    }
                    _ => None,
                };
                TsrsRelatedInfo {
                    code: r.code(),
                    message: r.localize(),
                    file_name: r_file_name,
                    loc: r_loc,
                }
            })
            .collect()
    } else {
        Vec::new()
    };
    TsrsDiagnostic {
        code: d.code(),
        category,
        message,
        message_chain,
        file_name,
        start,
        len,
        loc,
        related,
    }
}

fn flatten_chain(chain: &[P<Diagnostic>], out: &mut Vec<String>) {
    for &c in chain {
        out.push(c.localize());
        flatten_chain(c.message_chain(), out);
    }
}

pub fn compute_line_starts(text: &str) -> Vec<u32> {
    let mut starts = vec![0u32];
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\r' => {
                if i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                    i += 2;
                } else {
                    i += 1;
                }
                starts.push(i as u32);
            }
            b'\n' => {
                i += 1;
                starts.push(i as u32);
            }
            // UTF-8 encoding of U+2028 (LINE SEPARATOR) and U+2029 (PARAGRAPH SEPARATOR):
            // 0xE2 0x80 0xA8 and 0xE2 0x80 0xA9, matching flow_parser's line breaks.
            0xE2 if i + 2 < bytes.len()
                && bytes[i + 1] == 0x80
                && (bytes[i + 2] == 0xA8 || bytes[i + 2] == 0xA9) =>
            {
                i += 3;
                starts.push(i as u32);
            }
            _ => i += 1,
        }
    }
    starts
}

pub fn offset_to_line(line_starts: &[u32], offset: u32) -> usize {
    match line_starts.binary_search(&offset) {
        Ok(i) => i,
        Err(i) => i.saturating_sub(1),
    }
}

pub fn offsets_to_loc(file_key: &FileKey, line_starts: &[u32], start: u32, end: u32) -> Loc {
    let start_line = offset_to_line(line_starts, start);
    let end_line = offset_to_line(line_starts, end);
    Loc {
        source: Some(file_key.dupe()),
        start: Position {
            line: (start_line + 1) as i32,
            column: start.saturating_sub(line_starts[start_line]) as i32,
        },
        end: Position {
            line: (end_line + 1) as i32,
            column: end.saturating_sub(line_starts[end_line]) as i32,
        },
    }
}

pub fn position_to_offset(line_starts: &[u32], text_len: u32, pos: Position) -> u32 {
    if pos.line <= 0 {
        return 0;
    }
    let idx = (pos.line as usize).saturating_sub(1);
    let base = line_starts.get(idx).copied().unwrap_or(text_len);
    let col = pos.column.max(0) as u32;
    base.saturating_add(col).min(text_len)
}

pub fn loc_to_range(line_starts: &[u32], text_len: u32, loc: &Loc) -> tsrs_core::TextRange {
    let s = position_to_offset(line_starts, text_len, loc.start);
    let e = position_to_offset(line_starts, text_len, loc.end).max(s);
    tsrs_core::TextRange::new(s, e)
}

/// Ensures `tsrs_path_of` stays used and accessible.
pub fn normalized_tsrs_path(name: &str) -> Path {
    tsrs_path_of(name)
}
