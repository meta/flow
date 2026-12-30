/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::borrow::Cow;
use std::cell::Cell;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::HashMap;
use std::collections::HashSet;
use std::collections::hash_map::DefaultHasher;
#[cfg(target_os = "linux")]
use std::ffi::OsString;
use std::hash::Hash;
use std::hash::Hasher;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::RwLock;

use dupe::Dupe;
use dupe::IterDupedExt;
use flow_common::files;
use flow_common::flow_import_specifier::FlowImportSpecifier;
use flow_common::options::Options;
use flow_common_modulename::Modulename;
use flow_data_structure_wrapper::ord_set::FlowOrdSet;
use flow_data_structure_wrapper::smol_str::FlowSmolStr;
use flow_heap::coarse_phantom_deps::CoarsePhantomDeps;
use flow_heap::heap_state::HeapReader;
use flow_heap::parsing_heaps::Transaction;
use flow_heap::resolved_requires::Dependency;
use flow_heap::resolved_requires::ResolvedModule;
use flow_heap::transaction::HeapAccess;
use flow_parser::dts_file_kind::TsReferenceDirective;
use flow_parser::file_key;
use flow_parser::file_key::FileKey;
use flow_parser::file_key::FileKeyInner;
use flow_parser_utils::package_json::PackageJson;

use crate::ModuleLookup;
use crate::PackageResolution;
use crate::PhantomAcc;
use crate::imported_module_with_resolver;
use crate::is_relative_or_absolute;
use crate::node;
use crate::record_phantom_dependency;
use crate::resolve_require;
use crate::store_resolved_requires_coarse;
use crate::store_resolved_requires_in_transaction;

const CACHE_SHARDS: usize = 256;

struct ShardedMap<K, V> {
    shards: [RwLock<HashMap<K, V>>; CACHE_SHARDS],
}

impl<K: Eq + Hash, V: Clone> ShardedMap<K, V> {
    fn new() -> Self {
        Self {
            shards: std::array::from_fn(|_| RwLock::new(HashMap::new())),
        }
    }

    fn shard_for<Q: Hash + ?Sized>(&self, key: &Q) -> &RwLock<HashMap<K, V>> {
        let mut hasher = DefaultHasher::new();
        key.hash(&mut hasher);
        &self.shards[(hasher.finish() as usize) % CACHE_SHARDS]
    }

    fn get<Q>(&self, key: &Q) -> Option<V>
    where
        K: std::borrow::Borrow<Q>,
        Q: Eq + Hash + ?Sized,
    {
        self.shard_for(key)
            .read()
            .expect("discovery cache lock should not be poisoned")
            .get(key)
            .cloned()
    }

    fn get_or_insert_with(&self, key: K, compute: impl FnOnce() -> V) -> V {
        let shard = self.shard_for(&key);
        if let Some(value) = shard
            .read()
            .expect("discovery cache lock should not be poisoned")
            .get(&key)
        {
            return value.clone();
        }
        let value = compute();
        let mut guard = shard
            .write()
            .expect("discovery cache lock should not be poisoned");
        guard.entry(key).or_insert(value).clone()
    }

    fn insert(&self, key: K, value: V) -> V {
        let shard = self.shard_for(&key);
        let mut guard = shard
            .write()
            .expect("discovery cache lock should not be poisoned");
        guard.entry(key).or_insert(value).clone()
    }

    fn clear(&self) {
        for shard in &self.shards {
            shard
                .write()
                .expect("discovery cache lock should not be poisoned")
                .clear();
        }
    }
}

#[cfg(target_os = "linux")]
#[derive(Clone, Copy)]
enum DirEntryKind {
    RegularFile,
    Directory,
    Other,
}

struct DirInfo {
    exists_as_dir: bool,
    real_parent: Option<PathBuf>,
    #[cfg(target_os = "linux")]
    entries: Option<HashMap<OsString, DirEntryKind>>,
}

#[derive(Hash, PartialEq, Eq, Clone)]
struct ProbeKey {
    path: String,
    linked: bool,
    package_json: bool,
}

struct ProbeEntry {
    declaration: Option<(FileKey, FileKey)>,
    implementation: Option<(FileKey, FileKey)>,
    logical_key: FileKey,
    real_phantom_key: Option<FileKey>,
}

#[derive(Hash, PartialEq, Eq, Clone)]
struct PackageResolveKey {
    container_dir: FlowSmolStr,
    dirname: FlowSmolStr,
    package_name: FlowSmolStr,
    subpath: FlowSmolStr,
    platforms: Option<Vec<FlowSmolStr>>,
    ts_only: bool,
}

struct CachedPackageResolve {
    result: PackageResolution,
    pending: Option<FileKey>,
    pending_packages: Vec<FileKey>,
    phantoms: Vec<(Modulename, Option<Dependency>, bool)>,
}

#[derive(Hash, PartialEq, Eq, Clone)]
struct MissingPackageJsonKey {
    container_dir: FlowSmolStr,
    dirname: FlowSmolStr,
    package_name: FlowSmolStr,
}

/// Shared caches for one `discover_dependencies` run across all workers and waves.
pub struct DiscoveryCache {
    project_root: String,
    flowlib_root: String,
    dirs: ShardedMap<PathBuf, Arc<DirInfo>>,
    probes: ShardedMap<ProbeKey, Arc<ProbeEntry>>,
    package_jsons: ShardedMap<FileKey, Arc<PackageJson>>,
    missing_package_jsons: ShardedMap<MissingPackageJsonKey, (FileKey, Option<FileKey>)>,
    /// Per-wave cache of `node_module` container package resolutions; cleared before each wave.
    package_resolves: ShardedMap<PackageResolveKey, Arc<CachedPackageResolve>>,
}

impl DiscoveryCache {
    pub fn new(_options: &Options) -> Self {
        let project_root = file_key::get_project_root();
        let flowlib_root = file_key::get_flowlib_root_opt().unwrap_or_default();
        Self {
            project_root,
            flowlib_root,
            dirs: ShardedMap::new(),
            probes: ShardedMap::new(),
            package_jsons: ShardedMap::new(),
            missing_package_jsons: ShardedMap::new(),
            package_resolves: ShardedMap::new(),
        }
    }

    fn strip_project_root_fast<'a>(&self, path: &'a str) -> Option<&'a str> {
        #[cfg(not(windows))]
        {
            if !self.project_root.is_empty() {
                return path.strip_prefix(&self.project_root);
            }
        }
        let _ = path;
        None
    }

    fn json_file_key(&self, path: &str) -> FileKey {
        if let Some(suffix) = self.strip_project_root_fast(path) {
            return FileKey::new(FileKeyInner::JsonFile(suffix.to_owned()));
        }
        FileKey::json_file_of_absolute(path)
    }

    fn filename_from_string(&self, file_options: &files::FileOptions, path: &str) -> FileKey {
        if (self.flowlib_root.is_empty() || !path.starts_with(&self.flowlib_root))
            && let Some(suffix) = self.strip_project_root_fast(path)
            && !suffix.is_empty()
            && !files::is_in_flowlib(file_options, path)
        {
            let ext = Path::new(suffix)
                .file_name()
                .and_then(|s| s.to_str())
                .and_then(|base| {
                    base.rfind('.')
                        .filter(|&idx| idx > 0)
                        .map(|idx| &base[idx..])
                });
            return match ext {
                Some(".json") => FileKey::new(FileKeyInner::JsonFile(suffix.to_owned())),
                Some(e) if file_options.module_resource_exts.contains(e) => {
                    FileKey::new(FileKeyInner::ResourceFile(suffix.to_owned()))
                }
                _ if files::is_configured_lib_file(file_options, path) => {
                    FileKey::lib_file_of_absolute(path)
                }
                _ => FileKey::new(FileKeyInner::SourceFile(suffix.to_owned())),
            };
        }
        files::filename_from_string(file_options, path)
    }

    fn importing_file_dir(&self, file: &FileKey) -> Option<String> {
        let suffix = file.suffix();
        #[cfg(not(windows))]
        if !self.project_root.is_empty()
            && !suffix.is_empty()
            && suffix != "-"
            && !suffix.starts_with('/')
            && !suffix.ends_with('/')
            && !suffix.contains("//")
            && !suffix.starts_with(file_key::FLOWLIB_MARKER)
            && !suffix.split('/').any(|seg| seg == "." || seg == "..")
        {
            let dir = match suffix.rfind('/') {
                Some(idx) => format!("{}{}", self.project_root, &suffix[..idx]),
                None => {
                    let trimmed = self.project_root.trim_end_matches('/');
                    if trimmed.is_empty() {
                        "/".to_owned()
                    } else {
                        trimmed.to_owned()
                    }
                }
            };
            return Some(dir);
        }
        let abs = file.to_absolute();
        Path::new(&abs)
            .parent()
            .and_then(|p| p.to_str())
            .map(str::to_owned)
    }

    pub fn clear_wave_cache(&self) {
        self.package_resolves.clear();
    }

    fn dir_info(&self, dir: &Path) -> Arc<DirInfo> {
        if let Some(info) = self.dirs.get(dir) {
            return info;
        }
        self.dirs
            .get_or_insert_with(dir.to_path_buf(), || Arc::new(load_dir_info(dir)))
    }

    fn load_package_json(&self, options: &Options, file: &FileKey) -> Arc<PackageJson> {
        self.package_jsons.get_or_insert_with(file.dupe(), || {
            let Ok(content) = std::fs::read_to_string(file.to_absolute()) else {
                return Arc::new(PackageJson::empty());
            };
            let node_main_fields: Vec<_> = options
                .node_main_fields
                .iter()
                .map(FlowSmolStr::new)
                .collect();
            let ((_loc, obj), parse_errors) = flow_parser::parse_package_json_file(
                false,
                None,
                None,
                Some(file.dupe()),
                Ok(content.as_str()),
            );
            if !parse_errors.is_empty() {
                Arc::new(PackageJson::empty())
            } else {
                Arc::new(PackageJson::parse(&node_main_fields, &obj))
            }
        })
    }
}

/// Unsynchronized per-worker cache sitting in front of [`DiscoveryCache`] for one wave to avoid
/// cross-core lock contention on hot packages.
#[derive(Default)]
pub struct LocalDiscoveryCache {
    probes: HashMap<ProbeKey, Arc<ProbeEntry>>,
    package_resolves: HashMap<PackageResolveKey, Arc<CachedPackageResolve>>,
    missing_package_jsons: HashMap<MissingPackageJsonKey, (FileKey, Option<FileKey>)>,
}

fn load_dir_info(dir: &Path) -> DirInfo {
    let Ok(real) = files::cached_canonicalize(dir) else {
        return DirInfo {
            exists_as_dir: false,
            real_parent: None,
            #[cfg(target_os = "linux")]
            entries: Some(HashMap::new()),
        };
    };
    #[cfg(target_os = "linux")]
    {
        match std::fs::read_dir(&real) {
            Ok(read_dir) => {
                let mut entries = HashMap::new();
                let mut complete = true;
                for entry in read_dir {
                    let Ok(entry) = entry else {
                        complete = false;
                        break;
                    };
                    let kind = match entry.file_type() {
                        Ok(ft) if ft.is_file() => DirEntryKind::RegularFile,
                        Ok(ft) if ft.is_dir() => DirEntryKind::Directory,
                        Ok(_) | Err(_) => DirEntryKind::Other,
                    };
                    entries.insert(entry.file_name(), kind);
                }
                DirInfo {
                    exists_as_dir: true,
                    real_parent: Some(real),
                    entries: complete.then_some(entries),
                }
            }
            Err(_) => {
                let exists_as_dir = real.is_dir();
                DirInfo {
                    exists_as_dir,
                    real_parent: Some(real),
                    entries: (!exists_as_dir).then(HashMap::new),
                }
            }
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        DirInfo {
            exists_as_dir: real.is_dir(),
            real_parent: Some(real),
        }
    }
}

enum ResolverAccess<'a> {
    Owned(HeapAccess<'a>),
    Borrowed(&'a HeapAccess<'a>),
}

impl ResolverAccess<'_> {
    fn reader(&self) -> HeapReader<'_> {
        match self {
            Self::Owned(access) => access.reader(),
            Self::Borrowed(access) => access.reader(),
        }
    }
}

/// Per-importer state used only while probing files in deferred directories.
pub(super) struct Discovery<'a> {
    options: &'a Options,
    transaction: &'a Transaction,
    access: ResolverAccess<'a>,
    symlink_paths: Option<&'a files::SymlinkMap>,
    not_found: Option<&'a FlowOrdSet<FileKey>>,
    shared_cache: Option<&'a DiscoveryCache>,
    local_cache: Option<&'a RefCell<LocalDiscoveryCache>>,
    importing_file_dir: Option<String>,
    linked_parent: Option<PathBuf>,
    // Only the first candidate per specifier matters until we know what it provides.
    pending: RefCell<Option<FileKey>>,
    // Unparsed package.json files read ahead to discover their entrypoint in the same wave.
    pending_packages: RefCell<Vec<FileKey>>,
    // Restricts file probes to TypeScript extensions during `/// <reference types="..." />`.
    ts_only: Cell<bool>,
}

impl ModuleLookup for Discovery<'_> {
    fn reader(&self) -> HeapReader<'_> {
        self.access.reader()
    }

    fn resolve_symlinks<'b>(&self, path: &'b str) -> Cow<'b, str> {
        let normalized_path = files::lexically_normalize_path(path);
        let resolved_path = match self.symlink_paths {
            Some(symlink_paths) => symlink_paths
                .try_resolve(&normalized_path)
                .unwrap_or_else(|| Cow::Borrowed(normalized_path.as_ref())),
            None => {
                let crawl_covers_path = files::initial_crawl_covers_path(
                    &self.options.file_options,
                    &self.options.root,
                    Path::new(normalized_path.as_ref()),
                );
                if crawl_covers_path {
                    files::canonicalize_path(&normalized_path)
                } else {
                    Cow::Borrowed(normalized_path.as_ref())
                }
            }
        };
        if resolved_path == path {
            Cow::Borrowed(path)
        } else {
            Cow::Owned(resolved_path.into_owned())
        }
    }

    fn discovery(&self) -> Option<&Discovery<'_>> {
        Some(self)
    }
}

impl<'a> Discovery<'a> {
    fn new(
        options: &'a Options,
        transaction: &'a Transaction,
        access: ResolverAccess<'a>,
        file: &FileKey,
        not_found: Option<&'a FlowOrdSet<FileKey>>,
        shared_cache: Option<&'a DiscoveryCache>,
        local_cache: Option<&'a RefCell<LocalDiscoveryCache>>,
    ) -> Self {
        let reader = access.reader();
        let linked_parent = files::linked_parent(&options.file_options, &options.root, file)
            .filter(|_| reader.get_parse(file).is_some())
            .map(|parent| {
                // A linked entry under dist/ can import ../src. The manifest was
                // discovered through the link and is keyed by its real path.
                parent
                    .ancestors()
                    .find(|dir| {
                        dir.join("package.json").to_str().is_some_and(|path| {
                            reader
                                .get_package_info(&FileKey::json_file_of_absolute(path))
                                .is_some()
                        })
                    })
                    .map(Path::to_path_buf)
                    .unwrap_or(parent)
            });
        let importing_file_dir = shared_cache.and_then(|cache| cache.importing_file_dir(file));
        let symlink_paths = transaction.symlink_paths();
        Self {
            options,
            transaction,
            access,
            symlink_paths: symlink_paths.is_complete().then_some(symlink_paths),
            not_found,
            shared_cache,
            local_cache,
            importing_file_dir,
            linked_parent,
            pending: RefCell::new(None),
            pending_packages: RefCell::new(Vec::new()),
            ts_only: Cell::new(false),
        }
    }

    fn with_ts_only<T>(&self, f: impl FnOnce() -> T) -> T {
        let prev = self.ts_only.replace(true);
        let result = f();
        self.ts_only.set(prev);
        result
    }

    pub(super) fn importing_file_dir(&self) -> Option<&str> {
        self.importing_file_dir.as_deref()
    }

    pub(super) fn has_pending(&self) -> bool {
        self.pending.borrow().is_some()
    }

    fn is_not_found(&self, file: &FileKey) -> bool {
        self.not_found.is_some_and(|files| files.contains(file))
    }

    fn dir_is_dir(&self, dir: &Path) -> bool {
        match self.shared_cache {
            Some(cache) => cache.dir_info(dir).exists_as_dir,
            None => dir.is_dir(),
        }
    }

    pub(super) fn deferred_directory(&self, parent: &str, dirname: &str) -> bool {
        let parent = Path::new(parent);
        let root = &self.options.root;
        let options = &self.options.file_options;
        // The initial walk already recorded ordinary containers. Only probe the
        // filesystem below deferred trees or when an include starts inside one.
        if self.linked_parent.is_none() && !files::under_node_modules(options, root, parent) {
            if options.implicitly_include_root && parent.starts_with(root.as_path()) {
                return false;
            }
            let dir = parent.join(dirname);
            return options
                .includes
                .stems()
                .iter()
                .any(|stem| stem.starts_with(&dir))
                && self.dir_is_dir(&dir);
        }
        self.dir_is_dir(&parent.join(dirname))
    }

    fn candidate_in_dir(
        &self,
        path: &Path,
        dir_info: Option<&DirInfo>,
        linked: bool,
    ) -> Option<FileKey> {
        if path
            .to_str()
            .is_some_and(|s| s.ends_with('/') || s.ends_with('\\'))
        {
            return None;
        }
        let options = self.options;
        if !files::is_lazy_node_module_candidate_path(
            &options.file_options,
            &options.root,
            path,
            linked,
        ) {
            return None;
        }
        if let Some(dir_info) = dir_info {
            if !dir_info.exists_as_dir {
                return None;
            }
            #[cfg(target_os = "linux")]
            if let Some(entries) = &dir_info.entries {
                let name = path.file_name()?;
                return match entries.get(name) {
                    None | Some(DirEntryKind::Directory) => None,
                    Some(DirEntryKind::RegularFile) => {
                        let real_parent = dir_info.real_parent.as_ref()?;
                        files::lazy_node_module_file_of_real_path(
                            &options.file_options,
                            &options.root,
                            path,
                            &real_parent.join(name),
                            linked,
                        )
                    }
                    Some(DirEntryKind::Other) => files::lazy_node_module_file(
                        &options.file_options,
                        &options.root,
                        path,
                        linked,
                    ),
                };
            }
        }
        files::lazy_node_module_file(&options.file_options, &options.root, path, linked)
    }

    fn filename_from_string(&self, path: &str) -> FileKey {
        match self.shared_cache {
            Some(cache) => cache.filename_from_string(&self.options.file_options, path),
            None => files::filename_from_string(&self.options.file_options, path),
        }
    }

    fn json_file_key(&self, path: &str) -> FileKey {
        match self.shared_cache {
            Some(cache) => cache.json_file_key(path),
            None => FileKey::json_file_of_absolute(path),
        }
    }

    fn compute_probe_entry(
        &self,
        normalized_path: &str,
        linked: bool,
        package_json: bool,
    ) -> ProbeEntry {
        let options = self.options;
        let logical = Path::new(normalized_path);
        let dir_info = self
            .shared_cache
            .and_then(|cache| logical.parent().map(|parent| cache.dir_info(parent)));
        let dir_info_ref = dir_info.as_deref();

        // A standalone .js.flow provides the name of the (possibly absent) .js next to its real path.
        let declaration = if !package_json && !normalized_path.ends_with(files::FLOW_EXT) {
            let flow_path = format!("{normalized_path}{}", files::FLOW_EXT);
            self.candidate_in_dir(Path::new(&flow_path), dir_info_ref, linked)
                .map(|file| {
                    let provider = files::chop_flow_ext(&file);
                    (file, provider)
                })
        } else {
            None
        };
        let implementation = if declaration.is_none() {
            self.candidate_in_dir(logical, dir_info_ref, linked)
                .map(|file| {
                    let provider = files::chop_flow_ext(&file);
                    (file, provider)
                })
        } else {
            None
        };
        let logical_key = if package_json {
            self.json_file_key(normalized_path)
        } else {
            self.filename_from_string(normalized_path)
        };
        let real_phantom_key = if declaration.is_none() && implementation.is_none() {
            compute_real_phantom_key(
                &options.file_options,
                self.shared_cache,
                logical,
                dir_info_ref,
                package_json,
            )
        } else {
            None
        };
        ProbeEntry {
            declaration,
            implementation,
            logical_key,
            real_phantom_key,
        }
    }

    fn get_probe_entry(
        &self,
        normalized_path: &str,
        linked: bool,
        package_json: bool,
    ) -> Arc<ProbeEntry> {
        let Some(shared) = self.shared_cache else {
            return Arc::new(self.compute_probe_entry(normalized_path, linked, package_json));
        };
        let key = ProbeKey {
            path: normalized_path.to_owned(),
            linked,
            package_json,
        };
        if let Some(local) = self.local_cache
            && let Some(entry) = local.borrow().probes.get(&key)
        {
            return entry.dupe();
        }
        let entry = shared.probes.get_or_insert_with(key.clone(), || {
            Arc::new(self.compute_probe_entry(normalized_path, linked, package_json))
        });
        if let Some(local) = self.local_cache {
            local.borrow_mut().probes.insert(key, entry.dupe());
        }
        entry
    }

    fn choose_candidate(
        &self,
        entry: &ProbeEntry,
        logical: &Path,
        linked: bool,
    ) -> Option<(FileKey, FileKey)> {
        match &entry.declaration {
            Some((file, provider)) if !self.is_not_found(file) => {
                Some((file.dupe(), provider.dupe()))
            }
            Some(_) => {
                // Rare: declaration existed when probed, then vanished during parse.
                let dir_info = self
                    .shared_cache
                    .and_then(|cache| logical.parent().map(|parent| cache.dir_info(parent)));
                self.candidate_in_dir(logical, dir_info.as_deref(), linked)
                    .filter(|f| !self.is_not_found(f))
                    .map(|file| {
                        let provider = files::chop_flow_ext(&file);
                        (file, provider)
                    })
            }
            None => match &entry.implementation {
                Some((file, provider)) if !self.is_not_found(file) => {
                    Some((file.dupe(), provider.dupe()))
                }
                _ => None,
            },
        }
    }

    fn record_file_key(&self, key: FileKey, is_missing: bool, acc: &mut PhantomAcc<'_>) {
        let mname = Modulename::eponymous_module(key);
        let dep = self.reader().get_dependency(&mname);
        record_phantom_dependency(mname, dep, is_missing, Some(acc));
    }

    fn record_phantom_file_key(&self, key: FileKey, acc: &mut PhantomAcc<'_>) {
        let mname = Modulename::eponymous_module(key);
        let dep = self.reader().get_dependency(&mname);
        let is_missing = !dep
            .as_ref()
            .is_some_and(|d| self.reader().get_provider(d).is_some());
        record_phantom_dependency(mname, dep, is_missing, Some(acc));
    }

    fn record_package_json_keys(
        &self,
        file: &FileKey,
        link: &FileKey,
        file_exists: bool,
        acc: &mut PhantomAcc<'_>,
    ) {
        self.record_file_key(file.dupe(), !file_exists, acc);
        if link != file {
            self.record_file_key(link.dupe(), !file_exists, acc);
        }
    }

    fn record_miss_real_phantom(
        &self,
        entry: &ProbeEntry,
        logical: &Path,
        package_json: bool,
        acc: &mut PhantomAcc<'_>,
    ) {
        if let Some(real_key) = &entry.real_phantom_key {
            self.record_phantom_file_key(real_key.dupe(), acc);
        } else if entry.declaration.is_some() || entry.implementation.is_some() {
            // Rare: entry originally hit on disk, then vanished into `not_found`.
            let dir_info = self
                .shared_cache
                .and_then(|cache| logical.parent().map(|parent| cache.dir_info(parent)));
            if let Some(real_key) = compute_real_phantom_key(
                &self.options.file_options,
                self.shared_cache,
                logical,
                dir_info.as_deref(),
                package_json,
            ) {
                self.record_phantom_file_key(real_key, acc);
            }
        }
    }

    pub(super) fn probe_file(
        &self,
        path: &str,
        phantom_acc: Option<&mut PhantomAcc<'_>>,
    ) -> Option<FileKey> {
        let options = self.options;
        let normalized_path = files::lexically_normalize_path(path);
        if self.ts_only.get() && !file_key::has_ts_ext(normalized_path.as_ref()) {
            return None;
        }
        let logical = Path::new(normalized_path.as_ref());
        let linked = self
            .linked_parent
            .as_ref()
            .is_some_and(|dir| logical.starts_with(dir));
        if !linked && !files::under_node_modules(&options.file_options, &options.root, logical) {
            let resolved = self.resolve_symlinks(path);
            return Some(self.filename_from_string(&resolved));
        }
        if self.has_pending() {
            return None;
        }
        let entry = self.get_probe_entry(&normalized_path, linked, false);
        if let Some((file, provider)) = self.choose_candidate(&entry, logical, linked) {
            if self.reader().get_parse(&file).is_none() {
                *self.pending.borrow_mut() = Some(file);
            }
            return Some(provider);
        }
        // Watchers report the real path when a higher-priority candidate appears
        // under a package symlink. Record the miss there as well as at the link.
        if let Some(acc) = phantom_acc {
            self.record_miss_real_phantom(&entry, logical, false, acc);
        }
        Some(entry.logical_key.dupe())
    }

    pub(super) fn parse_package(
        &self,
        package_filename: &str,
        mut phantom_acc: Option<&mut PhantomAcc<'_>>,
    ) -> Arc<PackageJson> {
        let options = self.options;
        let normalized_path = files::lexically_normalize_path(package_filename);
        let logical = Path::new(normalized_path.as_ref());
        let linked = self
            .linked_parent
            .as_ref()
            .is_some_and(|dir| logical.starts_with(dir));
        if !linked && !files::under_node_modules(&options.file_options, &options.root, logical) {
            let resolved = self.resolve_symlinks(package_filename);
            let file_key = self.json_file_key(&resolved);
            if let Some(acc) = phantom_acc.as_deref_mut() {
                let file_exists = self.reader().get_parse(&file_key).is_some();
                let link_key = self.json_file_key(&normalized_path);
                self.record_package_json_keys(&file_key, &link_key, file_exists, acc);
            }
            return self
                .reader()
                .get_package_info(&file_key)
                .unwrap_or_else(|| Arc::new(PackageJson::empty()));
        }
        if self.has_pending() {
            return Arc::new(PackageJson::empty());
        }
        let entry = self.get_probe_entry(&normalized_path, linked, true);
        if let Some((file, _)) = self.choose_candidate(&entry, logical, linked) {
            let file_exists = self.reader().get_parse(&file).is_some();
            if let Some(acc) = phantom_acc.as_deref_mut() {
                self.record_package_json_keys(&file, &entry.logical_key, file_exists, acc);
            }
            if file_exists {
                return self
                    .reader()
                    .get_package_info(&file)
                    .unwrap_or_else(|| Arc::new(PackageJson::empty()));
            }
            if let Some(shared) = self.shared_cache {
                self.pending_packages.borrow_mut().push(file.dupe());
                return shared.load_package_json(options, &file);
            }
            if phantom_acc.is_some() {
                *self.pending.borrow_mut() = Some(file);
            }
            return Arc::new(PackageJson::empty());
        }
        if let Some(acc) = phantom_acc {
            self.record_miss_real_phantom(&entry, logical, true, acc);
            self.record_phantom_file_key(entry.logical_key.dupe(), acc);
        }
        Arc::new(PackageJson::empty())
    }

    pub(super) fn record_missing_package_json(
        &self,
        container_dir: &str,
        dirname: &str,
        package_name: &str,
        phantom_acc: Option<&mut PhantomAcc<'_>>,
    ) {
        let Some(acc) = phantom_acc else {
            return;
        };
        if self.has_pending() {
            return;
        }
        let (file_key, link_key) = if let Some(shared) = self.shared_cache {
            let key = MissingPackageJsonKey {
                container_dir: FlowSmolStr::new(container_dir),
                dirname: FlowSmolStr::new(dirname),
                package_name: FlowSmolStr::new(package_name),
            };
            if let Some(local) = self.local_cache
                && let Some(cached) = local.borrow().missing_package_jsons.get(&key)
            {
                cached.clone()
            } else {
                let pair = shared
                    .missing_package_jsons
                    .get_or_insert_with(key.clone(), || {
                        missing_package_json_keys(
                            Some(shared),
                            container_dir,
                            dirname,
                            package_name,
                        )
                    });
                if let Some(local) = self.local_cache {
                    local
                        .borrow_mut()
                        .missing_package_jsons
                        .insert(key, pair.clone());
                }
                pair
            }
        } else {
            missing_package_json_keys(None, container_dir, dirname, package_name)
        };
        self.record_phantom_file_key(file_key, acc);
        if let Some(link_key) = link_key {
            self.record_phantom_file_key(link_key, acc);
        }
    }

    pub(super) fn resolve_node_module_package(
        &self,
        phantom_acc: Option<&mut PhantomAcc<'_>>,
        importing_file: &FileKey,
        container_dir: &str,
        dirname: &str,
        package_name: &str,
        package_subpath: &str,
    ) -> PackageResolution {
        let options = self.options;
        let Some(shared) = self.shared_cache else {
            return node::resolve_relative(
                options,
                self,
                phantom_acc,
                importing_file,
                container_dir,
                Some(package_subpath),
                &format!("{dirname}{}{package_name}", std::path::MAIN_SEPARATOR),
            );
        };
        let Some(acc) = phantom_acc else {
            return node::resolve_relative(
                options,
                self,
                None,
                importing_file,
                container_dir,
                Some(package_subpath),
                &format!("{dirname}{}{package_name}", std::path::MAIN_SEPARATOR),
            );
        };
        if self.linked_parent.is_some() || self.has_pending() {
            return node::resolve_relative(
                options,
                self,
                Some(acc),
                importing_file,
                container_dir,
                Some(package_subpath),
                &format!("{dirname}{}{package_name}", std::path::MAIN_SEPARATOR),
            );
        }
        let platforms = if options.file_options.multi_platform {
            node::ordered_allowed_implicit_platform_specific_import(
                &options.file_options,
                importing_file.as_str(),
                None,
            )
        } else {
            None
        };
        let key = PackageResolveKey {
            container_dir: FlowSmolStr::new(container_dir),
            dirname: FlowSmolStr::new(dirname),
            package_name: FlowSmolStr::new(package_name),
            subpath: FlowSmolStr::new(package_subpath),
            platforms,
            ts_only: self.ts_only.get(),
        };
        let cached = if let Some(local) = self.local_cache {
            local.borrow().package_resolves.get(&key).map(Dupe::dupe)
        } else {
            None
        };
        let cached = cached.or_else(|| {
            let entry = shared.package_resolves.get(&key)?;
            if let Some(local) = self.local_cache {
                local
                    .borrow_mut()
                    .package_resolves
                    .insert(key.clone(), entry.dupe());
            }
            Some(entry)
        });
        if let Some(entry) = cached {
            if let Some(file) = &entry.pending {
                *self.pending.borrow_mut() = Some(file.dupe());
            }
            if !entry.pending_packages.is_empty() {
                self.pending_packages
                    .borrow_mut()
                    .extend(entry.pending_packages.iter().duped());
            }
            for (mname, dep, is_missing) in &entry.phantoms {
                record_phantom_dependency(mname.clone(), dep.dupe(), *is_missing, Some(acc));
            }
            return entry.result.dupe();
        }
        let mut sub_phantom = PhantomAcc::for_discovery(acc.is_coarse());
        let saved_packages = std::mem::take(&mut *self.pending_packages.borrow_mut());
        let result = node::resolve_relative(
            options,
            self,
            Some(&mut sub_phantom),
            importing_file,
            container_dir,
            Some(package_subpath),
            &format!("{dirname}{}{package_name}", std::path::MAIN_SEPARATOR),
        );
        let pending = self.pending.borrow().dupe();
        let new_packages =
            std::mem::replace(&mut *self.pending_packages.borrow_mut(), saved_packages);
        self.pending_packages
            .borrow_mut()
            .extend(new_packages.iter().duped());
        let phantoms = if pending.is_none() && new_packages.is_empty() {
            let entries = sub_phantom.into_entries();
            for (mname, dep, is_missing) in &entries {
                record_phantom_dependency(mname.clone(), dep.dupe(), *is_missing, Some(acc));
            }
            entries
        } else {
            Vec::new()
        };
        let entry = Arc::new(CachedPackageResolve {
            result: result.dupe(),
            pending,
            pending_packages: new_packages,
            phantoms,
        });
        let entry = shared.package_resolves.insert(key.clone(), entry);
        if let Some(local) = self.local_cache {
            local.borrow_mut().package_resolves.insert(key, entry);
        }
        result
    }
}

fn missing_package_json_keys(
    shared_cache: Option<&DiscoveryCache>,
    container_dir: &str,
    dirname: &str,
    package_name: &str,
) -> (FileKey, Option<FileKey>) {
    let package_json_path = Path::new(container_dir)
        .join(dirname)
        .join(package_name)
        .join("package.json");
    let raw = package_json_path.to_str().expect("UTF-8 path");
    let make_json = |p: &str| match shared_cache {
        Some(cache) => cache.json_file_key(p),
        None => FileKey::json_file_of_absolute(p),
    };
    let file_key = make_json(raw);
    let normalized = files::lexically_normalize_path(raw);
    let link_key = if normalized.as_ref() != raw {
        let link = make_json(&normalized);
        (link != file_key).then_some(link)
    } else {
        None
    };
    (file_key, link_key)
}

fn compute_real_phantom_key(
    file_options: &files::FileOptions,
    shared_cache: Option<&DiscoveryCache>,
    logical: &Path,
    dir_info: Option<&DirInfo>,
    package_json: bool,
) -> Option<FileKey> {
    let parent = logical.parent()?;
    let real_buf;
    let real = match dir_info {
        Some(info) => info.real_parent.as_deref()?,
        None => {
            let Ok(canonical) = files::cached_canonicalize(parent) else {
                return None;
            };
            real_buf = canonical;
            real_buf.as_path()
        }
    };
    if real == parent {
        return None;
    }
    let name = logical.file_name()?;
    let real_path = real.join(name);
    let path_str = real_path.to_str()?;
    Some(if package_json {
        match shared_cache {
            Some(cache) => cache.json_file_key(path_str),
            None => FileKey::json_file_of_absolute(path_str),
        }
    } else {
        match shared_cache {
            Some(cache) => cache.filename_from_string(file_options, path_str),
            None => files::filename_from_string(file_options, path_str),
        }
    })
}

pub fn discover_import(
    options: &Options,
    transaction: &Transaction,
    node_modules_containers: &BTreeMap<FlowSmolStr, BTreeSet<FlowSmolStr>>,
    file: &FileKey,
    phantom_acc: Option<&mut PhantomAcc<'_>>,
    spec: &FlowImportSpecifier,
) -> (
    Result<Dependency, Option<FlowImportSpecifier>>,
    Option<FileKey>,
) {
    let lookup = Discovery::new(
        options,
        transaction,
        ResolverAccess::Owned(transaction.latest_heap_reader()),
        file,
        None,
        None,
        None,
    );
    let resolved = imported_module_with_resolver(
        options,
        &lookup,
        node_modules_containers,
        file,
        phantom_acc,
        spec,
    );
    (resolved, lookup.pending.take())
}

fn resolve_ts_reference_directive(
    lookup: &Discovery<'_>,
    options: &Options,
    node_modules_containers: &BTreeMap<FlowSmolStr, BTreeSet<FlowSmolStr>>,
    file: &FileKey,
    phantom_acc: &mut PhantomAcc<'_>,
    directive: &TsReferenceDirective,
) -> Option<Dependency> {
    if !(options.typescript_library_definition_support || options.tsrs_checker) {
        return None;
    }
    let file_buf;
    let importing_file_dir = if let Some(dir) = lookup.importing_file_dir() {
        dir
    } else {
        file_buf = file.to_absolute();
        Path::new(&file_buf).parent().and_then(|p| p.to_str())?
    };
    let resolved = match directive {
        TsReferenceDirective::Path(path) => {
            if path.is_empty() {
                None
            } else {
                node::resolve_reference_path(
                    options,
                    lookup,
                    Some(phantom_acc),
                    importing_file_dir,
                    path.as_str(),
                )
            }
        }
        TsReferenceDirective::Types(name) => {
            let name = name.as_str();
            if name.is_empty() || name == "@types" || name == "@types/" {
                None
            } else {
                lookup.with_ts_only(|| {
                    if is_relative_or_absolute(name) {
                        node::resolve_reference_path(
                            options,
                            lookup,
                            Some(phantom_acc),
                            importing_file_dir,
                            name,
                        )
                    } else {
                        let primary = if let Some(at_types_spec) =
                            node::at_types_reference_specifier(file, name)
                        {
                            let found = node::node_module(
                                options,
                                lookup,
                                node_modules_containers,
                                Some(phantom_acc),
                                file,
                                importing_file_dir,
                                &at_types_spec,
                            );
                            if matches!(found, PackageResolution::NotFound)
                                && !lookup.has_pending()
                                && !Path::new(importing_file_dir)
                                    .starts_with(options.root.as_path())
                            {
                                let root = options.root.to_string_lossy();
                                node::node_module(
                                    options,
                                    lookup,
                                    node_modules_containers,
                                    Some(phantom_acc),
                                    file,
                                    &root,
                                    &at_types_spec,
                                )
                                .into_option()
                            } else {
                                found.into_option()
                            }
                        } else {
                            None
                        };
                        if primary.is_some()
                            || lookup.has_pending()
                            || node::is_excluded_at_types_reference(file, name)
                        {
                            primary
                        } else {
                            let secondary = node::node_module(
                                options,
                                lookup,
                                node_modules_containers,
                                Some(phantom_acc),
                                file,
                                importing_file_dir,
                                name,
                            );
                            if matches!(secondary, PackageResolution::NotFound)
                                && !lookup.has_pending()
                                && !Path::new(importing_file_dir)
                                    .starts_with(options.root.as_path())
                            {
                                let root = options.root.to_string_lossy();
                                node::node_module(
                                    options,
                                    lookup,
                                    node_modules_containers,
                                    Some(phantom_acc),
                                    file,
                                    &root,
                                    name,
                                )
                                .into_option()
                            } else {
                                secondary.into_option()
                            }
                        }
                    }
                })
            }
        }
    };
    if let Some(dep) = &resolved {
        record_phantom_dependency(
            dep.to_modulename(),
            Some(dep.dupe()),
            false,
            Some(phantom_acc),
        );
    }
    resolved
}

pub fn discover_ts_reference(
    options: &Options,
    transaction: &Transaction,
    node_modules_containers: &BTreeMap<FlowSmolStr, BTreeSet<FlowSmolStr>>,
    file: &FileKey,
    directive: &TsReferenceDirective,
) -> (Option<Dependency>, Option<FileKey>) {
    let lookup = Discovery::new(
        options,
        transaction,
        ResolverAccess::Owned(transaction.latest_heap_reader()),
        file,
        None,
        None,
        None,
    );
    let mut phantom_acc = PhantomAcc::default();
    let resolved = resolve_ts_reference_directive(
        &lookup,
        options,
        node_modules_containers,
        file,
        &mut phantom_acc,
        directive,
    );
    (resolved, lookup.pending.take())
}

/// Partially resolved requires retained across waves so already-finalized specifiers are not
/// re-resolved while waiting on unrelated pending candidates.
pub struct PartialRequires {
    resolved_modules: Vec<ResolvedModule>,
    pending_indices: Vec<usize>,
    ts_refs_len: usize,
    pending_ts_refs: Vec<usize>,
    phantom_acc: PhantomAcc<'static>,
    linked_parent: Option<PathBuf>,
}

impl PartialRequires {
    fn is_affected_by(&self, changed_modules: &HashSet<Modulename>) -> bool {
        if changed_modules.is_empty() {
            return false;
        }
        self.phantom_acc.is_affected_by(changed_modules)
            || self.resolved_modules.iter().any(|rm| {
                rm.as_dependency()
                    .is_some_and(|dep| changed_modules.contains(&dep.to_modulename()))
            })
    }
}

/// Shared read-only inputs for one wave of [`discover_requires_batch`].
pub struct DiscoveryWave<'a> {
    pub options: &'a Options,
    pub transaction: &'a Transaction,
    pub node_modules_containers: &'a BTreeMap<FlowSmolStr, BTreeSet<FlowSmolStr>>,
    pub not_found: &'a FlowOrdSet<FileKey>,
    pub shared_cache: &'a DiscoveryCache,
    pub prev_changed_modules: &'a HashSet<Modulename>,
}

fn collect_pending(lookup: &Discovery<'_>, candidates: &mut BTreeSet<FileKey>) -> bool {
    let mut spec_pending = false;
    if let Some(candidate) = lookup.pending.take() {
        candidates.insert(candidate);
        spec_pending = true;
    }
    for pkg in lookup.pending_packages.borrow_mut().drain(..) {
        candidates.insert(pkg);
        spec_pending = true;
    }
    spec_pending
}

enum DiscoverFileResult {
    Pending(BTreeSet<FileKey>, PartialRequires),
    Finalized { changed: bool },
}

fn discover_requires_with_access(
    wave: &DiscoveryWave<'_>,
    access: &HeapAccess<'_>,
    file: &FileKey,
    local_cache: &RefCell<LocalDiscoveryCache>,
    partial: Option<PartialRequires>,
    coarse_phantoms: Option<&mut CoarsePhantomDeps>,
    only_store_if_changed: bool,
) -> DiscoverFileResult {
    let lookup = Discovery::new(
        wave.options,
        wave.transaction,
        ResolverAccess::Borrowed(access),
        file,
        Some(wave.not_found),
        Some(wave.shared_cache),
        Some(local_cache),
    );
    let reader = lookup.reader();
    let requires = reader.get_requires_unsafe(file);
    let ts_refs = reader.get_ts_reference_directives(file);
    let ts_refs_slice = ts_refs.as_deref().unwrap_or(&[]);
    let reusable = partial.filter(|state| {
        state.resolved_modules.len() == requires.len()
            && state.ts_refs_len == ts_refs_slice.len()
            && state.linked_parent == lookup.linked_parent
            && !state.is_affected_by(wave.prev_changed_modules)
    });
    let mut candidates = BTreeSet::new();
    let use_coarse = wave.options.coarse_phantom_dependencies && coarse_phantoms.is_some();
    let mut spec_phantoms = PhantomAcc::for_discovery(use_coarse);

    let (resolved_modules, phantom_acc, pending_indices, pending_ts_refs) =
        if let Some(mut state) = reusable {
            let mut next_pending = Vec::new();
            for idx in state.pending_indices {
                let spec = &requires[idx];
                let resolved = resolve_require(
                    &lookup,
                    wave.options,
                    wave.transaction,
                    wave.node_modules_containers,
                    file,
                    &mut spec_phantoms,
                    spec,
                );
                if collect_pending(&lookup, &mut candidates) {
                    next_pending.push(idx);
                    spec_phantoms.clear();
                } else {
                    state.resolved_modules[idx] = resolved;
                    state.phantom_acc.append(&mut spec_phantoms);
                }
            }
            let mut next_pending_ts_refs = Vec::new();
            for idx in state.pending_ts_refs {
                resolve_ts_reference_directive(
                    &lookup,
                    wave.options,
                    wave.node_modules_containers,
                    file,
                    &mut spec_phantoms,
                    &ts_refs_slice[idx],
                );
                if collect_pending(&lookup, &mut candidates) {
                    next_pending_ts_refs.push(idx);
                    spec_phantoms.clear();
                } else {
                    state.phantom_acc.append(&mut spec_phantoms);
                }
            }
            (
                state.resolved_modules,
                state.phantom_acc,
                next_pending,
                next_pending_ts_refs,
            )
        } else {
            let mut resolved_modules = Vec::with_capacity(requires.len());
            let mut pending_indices = Vec::new();
            let mut pending_ts_refs = Vec::new();
            let mut phantom_acc = PhantomAcc::for_discovery(use_coarse);
            for (idx, spec) in requires.iter().enumerate() {
                let resolved = resolve_require(
                    &lookup,
                    wave.options,
                    wave.transaction,
                    wave.node_modules_containers,
                    file,
                    &mut spec_phantoms,
                    spec,
                );
                if collect_pending(&lookup, &mut candidates) {
                    pending_indices.push(idx);
                    resolved_modules.push(ResolvedModule::null());
                    spec_phantoms.clear();
                } else {
                    resolved_modules.push(resolved);
                    phantom_acc.append(&mut spec_phantoms);
                }
            }
            for (idx, directive) in ts_refs_slice.iter().enumerate() {
                resolve_ts_reference_directive(
                    &lookup,
                    wave.options,
                    wave.node_modules_containers,
                    file,
                    &mut spec_phantoms,
                    directive,
                );
                if collect_pending(&lookup, &mut candidates) {
                    pending_ts_refs.push(idx);
                    spec_phantoms.clear();
                } else {
                    phantom_acc.append(&mut spec_phantoms);
                }
            }
            (
                resolved_modules,
                phantom_acc,
                pending_indices,
                pending_ts_refs,
            )
        };

    if !pending_indices.is_empty() || !pending_ts_refs.is_empty() {
        return DiscoverFileResult::Pending(
            candidates,
            PartialRequires {
                resolved_modules,
                pending_indices,
                ts_refs_len: ts_refs_slice.len(),
                pending_ts_refs,
                phantom_acc,
                linked_parent: lookup.linked_parent,
            },
        );
    }
    if use_coarse {
        let changed = store_resolved_requires_coarse(
            wave.options,
            lookup.transaction,
            &reader,
            file,
            resolved_modules,
            phantom_acc,
            coarse_phantoms,
            only_store_if_changed,
        );
        DiscoverFileResult::Finalized { changed }
    } else {
        store_resolved_requires_in_transaction(
            lookup.transaction,
            file,
            resolved_modules,
            phantom_acc,
        );
        DiscoverFileResult::Finalized { changed: true }
    }
}

/// Resolves a worker batch under a single heap read guard, calling `on_pending` for each importer
/// that still awaits newly discovered files.
pub fn discover_requires_batch(
    wave: &DiscoveryWave<'_>,
    batch: Vec<(FileKey, Option<PartialRequires>)>,
    local_cache: &RefCell<LocalDiscoveryCache>,
    should_cancel: impl Fn() -> bool,
    mut on_pending: impl FnMut(FileKey, BTreeSet<FileKey>, PartialRequires),
) {
    let access = wave.transaction.latest_heap_reader();
    for (file, partial) in batch {
        if should_cancel() {
            break;
        }
        if let DiscoverFileResult::Pending(candidates, partial) =
            discover_requires_with_access(wave, &access, &file, local_cache, partial, None, false)
        {
            on_pending(file, candidates, partial);
        }
    }
}

/// Coarse phantom variant of [`discover_requires_batch`]: routes non-existent lookups into
/// `coarse_phantoms`, skips storing unchanged `ResolvedRequires` for files not in `must_store`
/// (when `must_store` is `Some`), and reports finalized files whose `ResolvedRequires` changed via
/// `on_changed`.
#[expect(
    clippy::too_many_arguments,
    reason = "mirrors discover_requires_batch with coarse phantom sink and change filter"
)]
pub fn discover_requires_batch_coarse(
    wave: &DiscoveryWave<'_>,
    batch: Vec<(FileKey, Option<PartialRequires>)>,
    local_cache: &RefCell<LocalDiscoveryCache>,
    coarse_phantoms: &mut CoarsePhantomDeps,
    must_store: Option<&FlowOrdSet<FileKey>>,
    should_cancel: impl Fn() -> bool,
    mut on_pending: impl FnMut(FileKey, BTreeSet<FileKey>, PartialRequires),
    mut on_changed: impl FnMut(FileKey),
) {
    let access = wave.transaction.latest_heap_reader();
    for (file, partial) in batch {
        if should_cancel() {
            break;
        }
        let only_store_if_changed = must_store.is_some_and(|set| !set.contains(&file));
        match discover_requires_with_access(
            wave,
            &access,
            &file,
            local_cache,
            partial,
            Some(coarse_phantoms),
            only_store_if_changed,
        ) {
            DiscoverFileResult::Pending(candidates, partial) => {
                on_pending(file, candidates, partial);
            }
            DiscoverFileResult::Finalized { changed } => {
                if only_store_if_changed && changed {
                    on_changed(file);
                }
            }
        }
    }
}
