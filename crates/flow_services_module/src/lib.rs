/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;
use std::sync::LazyLock;

use dupe::Dupe;
use flow_common::files;
use flow_common::flow_import_specifier::FlowImportSpecifier;
use flow_common::options::ModuleNameMapper;
use flow_common::options::ModuleSystem;
use flow_common::options::Options;
use flow_common_modulename::HasteModuleInfo;
use flow_common_modulename::Modulename;
use flow_data_structure_wrapper::smol_str::FlowSmolStr;
use flow_heap::coarse_phantom_deps::AtomicBloomFilter;
use flow_heap::coarse_phantom_deps::CoarsePhantomDeps;
use flow_heap::coarse_phantom_deps::contains_missing_parent_dir_in_btree;
use flow_heap::coarse_phantom_deps::normalize_dir_key;
use flow_heap::heap_state::HeapReader;
use flow_heap::parse::Parse;
use flow_heap::parsing_heaps::Transaction;
use flow_heap::resolved_requires::Dependency;
use flow_heap::resolved_requires::ResolvedModule;
use flow_heap::resolved_requires::ResolvedRequires;
use flow_parser::file_key::FileKey;
use flow_parser_utils::export_condition_map::ExportResolution;
use flow_parser_utils::package_json::PackageJson;
use regex::Regex;
use vec1::Vec1;

fn choose_provider_and_warn_about_duplicates(
    options: &Options,
    m: &FlowSmolStr,
    errmap: &mut BTreeMap<FlowSmolStr, (FileKey, Vec1<FileKey>)>,
    providers: Vec<FileKey>,
    fallback: impl FnOnce() -> Option<FileKey>,
) -> Option<FileKey> {
    fn warn_duplicate_providers(
        m: &FlowSmolStr,
        provider: &FileKey,
        duplicates: Vec<FileKey>,
        acc: &mut BTreeMap<FlowSmolStr, (FileKey, Vec1<FileKey>)>,
    ) {
        let Ok(duplicates) = Vec1::try_from_vec(duplicates) else {
            return;
        };
        acc.insert(m.clone(), (provider.dupe(), duplicates));
    }

    let (mut definitions, mut implementations): (Vec<_>, Vec<_>) = providers
        .into_iter()
        .partition(files::has_haste_declaration_ext);

    if implementations.is_empty() && definitions.is_empty() {
        fallback()
    } else if definitions.is_empty() {
        let impl_ = implementations.remove(0);
        let duplicates = implementations;
        warn_duplicate_providers(m, &impl_, duplicates, errmap);
        Some(impl_)
    } else if implementations.is_empty() {
        let defn = definitions.remove(0);
        let duplicates = definitions;
        warn_duplicate_providers(m, &defn, duplicates, errmap);
        Some(defn)
    } else {
        let impl_ = implementations.remove(0);
        let dup_impls = implementations;
        let defn = definitions.remove(0);
        let dup_defns = definitions;

        let def_with_flow_ext_chopped = files::chop_haste_declaration_ext(&defn);
        let file_options = &options.file_options;
        let impl_with_platform_suffix_chopped =
            files::chop_platform_suffix_for_file(file_options, &impl_);

        if def_with_flow_ext_chopped != impl_with_platform_suffix_chopped {
            if files::chop_platform_suffix_for_file(file_options, &def_with_flow_ext_chopped)
                != impl_with_platform_suffix_chopped
            {
                warn_duplicate_providers(m, &defn, vec![impl_.dupe()], errmap);
            }
            warn_duplicate_providers(m, &impl_, dup_impls, errmap);
            warn_duplicate_providers(m, &defn, dup_defns, errmap);
            Some(defn)
        } else {
            warn_duplicate_providers(m, &impl_, dup_impls, errmap);
            warn_duplicate_providers(m, &defn, dup_defns, errmap);
            Some(defn)
        }
    }
}

fn module_name_candidates(options: &Options, name: &str) -> Vec1<String> {
    let mappers = &options.module_name_mappers;
    let root = &options.root;
    let root_str = root.to_string_lossy();
    let expand_project_root_token = |s: &str| files::expand_project_root_token(root, s);

    let best_path_rank = if !is_relative_or_absolute(name) {
        mappers
            .iter()
            .filter_map(|mapper| match mapper {
                ModuleNameMapper::Path { pattern, .. }
                    if pattern.match_specifier(name).is_some() =>
                {
                    Some(pattern.specificity_rank())
                }
                _ => None,
            })
            .max()
    } else {
        None
    };

    let mut mapped_names = Vec::new();
    for mapper in mappers.iter() {
        match mapper {
            ModuleNameMapper::Regex(regexp, template) => {
                let result = regexp.replace_all(name, template.as_str());
                let new_name = expand_project_root_token(&result);
                if new_name != name {
                    mapped_names.push(new_name);
                }
            }
            ModuleNameMapper::Path { pattern, target } => {
                if best_path_rank == Some(pattern.specificity_rank())
                    && let Some(matched) = pattern.match_specifier(name)
                {
                    let substituted = match matched {
                        Some(s) => target.replacen('*', s, 1),
                        None => target.clone(),
                    };
                    let expanded = expand_project_root_token(&substituted);
                    mapped_names.push(files::normalize_path(&root_str, &expanded));
                }
            }
        }
    }

    Vec1::from_vec_push(mapped_names, name.to_owned())
}

pub struct PackageInfo(Option<PackageJson>);

impl PackageInfo {
    pub fn new(package_json: Option<PackageJson>) -> Self {
        Self(package_json)
    }

    pub fn none() -> Self {
        Self(None)
    }
}

#[derive(Default)]
enum CoarseSink<'a> {
    #[default]
    FineGrained,
    Direct {
        options: &'a Options,
        coarse: &'a mut CoarsePhantomDeps,
        shared_bloom: Option<&'a AtomicBloomFilter>,
    },
    Buffered {
        missing: BTreeSet<Modulename>,
        missing_directories: BTreeSet<FlowSmolStr>,
    },
}

#[derive(Default)]
pub struct PhantomAcc<'a> {
    /// Dependencies stored on `ResolvedRequires`: all probes in fine-grained mode, or only
    /// existing auxiliary dependencies in coarse mode.
    deps: BTreeMap<Modulename, Option<Dependency>>,
    coarse: CoarseSink<'a>,
}

impl<'a> PhantomAcc<'a> {
    fn with_coarse(
        options: &'a Options,
        coarse: &'a mut CoarsePhantomDeps,
        shared_bloom: Option<&'a AtomicBloomFilter>,
    ) -> Self {
        Self {
            deps: BTreeMap::new(),
            coarse: CoarseSink::Direct {
                options,
                coarse,
                shared_bloom,
            },
        }
    }

    pub(crate) fn for_discovery(coarse: bool) -> PhantomAcc<'static> {
        if coarse {
            PhantomAcc {
                deps: BTreeMap::new(),
                coarse: CoarseSink::Buffered {
                    missing: BTreeSet::new(),
                    missing_directories: BTreeSet::new(),
                },
            }
        } else {
            PhantomAcc::default()
        }
    }

    pub fn keys(&self) -> impl Iterator<Item = &Modulename> {
        self.deps.keys()
    }

    pub(crate) fn is_coarse(&self) -> bool {
        !matches!(self.coarse, CoarseSink::FineGrained)
    }

    pub(crate) fn record_missing_directory(&mut self, dir: &str) {
        match &mut self.coarse {
            CoarseSink::FineGrained => {}
            CoarseSink::Direct { coarse, .. } => coarse.insert_missing_directory(dir),
            CoarseSink::Buffered {
                missing_directories,
                ..
            } => {
                let normalized = normalize_dir_key(dir);
                if !normalized.is_empty() && !missing_directories.contains(normalized.as_ref()) {
                    missing_directories.insert(FlowSmolStr::new(normalized.as_ref()));
                }
            }
        }
    }

    pub(crate) fn clear(&mut self) {
        self.deps.clear();
        if let CoarseSink::Buffered {
            missing,
            missing_directories,
        } = &mut self.coarse
        {
            missing.clear();
            missing_directories.clear();
        }
    }

    pub(crate) fn append(&mut self, other: &mut PhantomAcc<'_>) {
        self.deps.append(&mut other.deps);
        if let (
            CoarseSink::Buffered {
                missing: dst_missing,
                missing_directories: dst_dirs,
            },
            CoarseSink::Buffered {
                missing: src_missing,
                missing_directories: src_dirs,
            },
        ) = (&mut self.coarse, &mut other.coarse)
        {
            dst_missing.append(src_missing);
            dst_dirs.append(src_dirs);
        }
    }

    pub(crate) fn is_affected_by(&self, changed_modules: &HashSet<Modulename>) -> bool {
        if self.deps.keys().any(|m| changed_modules.contains(m)) {
            return true;
        }
        let CoarseSink::Buffered {
            missing,
            missing_directories,
        } = &self.coarse
        else {
            return false;
        };
        if missing.iter().any(|m| changed_modules.contains(m)) {
            return true;
        }
        !missing_directories.is_empty()
            && changed_modules.iter().any(|m| {
                matches!(m, Modulename::Filename(file) if contains_missing_parent_dir_in_btree(missing_directories, &file.to_absolute()))
            })
    }

    /// Consumes a sub-resolution's buffered probes as `(modulename, dep, is_missing)` triples.
    pub(crate) fn into_entries(self) -> Vec<(Modulename, Option<Dependency>, bool)> {
        let mut entries: Vec<_> = self
            .deps
            .into_iter()
            .map(|(mname, dep)| (mname, dep, false))
            .collect();
        if let CoarseSink::Buffered { missing, .. } = self.coarse {
            entries.extend(missing.into_iter().map(|mname| (mname, None, true)));
        }
        entries
    }
}

struct ModuleResolver<'a> {
    options: &'a Options,
    transaction: &'a Transaction,
    access: flow_heap::transaction::HeapAccess<'a>,
    symlink_paths: Option<&'a files::SymlinkMap>,
}

impl<'a> ModuleResolver<'a> {
    fn new(options: &'a Options, transaction: &'a Transaction) -> Self {
        let symlink_paths = transaction.symlink_paths();
        Self {
            options,
            transaction,
            access: transaction.latest_heap_reader(),
            symlink_paths: symlink_paths.is_complete().then_some(symlink_paths),
        }
    }

    fn get_requires_unsafe(&self, file: &FileKey) -> Arc<[FlowImportSpecifier]> {
        self.access.reader().get_requires_unsafe(file)
    }
}

mod discovery;

pub use discovery::DiscoveryCache;
pub use discovery::DiscoveryWave;
pub use discovery::LocalDiscoveryCache;
pub use discovery::PartialRequires;
pub use discovery::discover_import;
pub use discovery::discover_requires_batch;
pub use discovery::discover_requires_batch_coarse;
pub use discovery::discover_ts_reference;

trait ModuleLookup {
    fn discovery(&self) -> Option<&discovery::Discovery<'_>> {
        None
    }

    fn reader(&self) -> HeapReader<'_>;
    fn resolve_symlinks<'b>(&self, path: &'b str) -> Cow<'b, str>;
}

impl ModuleLookup for ModuleResolver<'_> {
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
}

static CURRENT_DIR_NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\.").unwrap());
static PARENT_DIR_NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\.\.").unwrap());
static ABSOLUTE_PATH_REGEXP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(/|[A-Za-z]:[/\\])").unwrap());

fn is_relative_or_absolute(r: &str) -> bool {
    CURRENT_DIR_NAME.is_match(r) || PARENT_DIR_NAME.is_match(r) || ABSOLUTE_PATH_REGEXP.is_match(r)
}

#[inline]
fn is_node_modules_package_json(options: &Options, file: &FileKey) -> bool {
    CoarsePhantomDeps::is_package_json(file)
        && files::under_node_modules(
            &options.file_options,
            options.root.as_path(),
            Path::new(file.as_str()),
        )
}

fn insert_coarse_missing(
    options: &Options,
    coarse: &mut CoarsePhantomDeps,
    shared_bloom: Option<&AtomicBloomFilter>,
    mname: Modulename,
) {
    match shared_bloom {
        Some(bloom) => bloom.insert_modulename(&mname),
        None => coarse.insert_modulename(&mname),
    }
    if let Modulename::Filename(file) = mname
        && is_node_modules_package_json(options, &file)
    {
        coarse.package_jsons.insert(file);
    }
}

fn record_phantom_dependency(
    mname: Modulename,
    dependency: Option<Dependency>,
    is_missing: bool,
    phantom_acc: Option<&mut PhantomAcc<'_>>,
) {
    let Some(acc) = phantom_acc else {
        return;
    };
    if !is_missing {
        acc.deps.insert(mname, dependency);
        return;
    }
    match &mut acc.coarse {
        CoarseSink::FineGrained => {
            acc.deps.insert(mname, dependency);
        }
        CoarseSink::Direct {
            options,
            coarse,
            shared_bloom,
        } => {
            insert_coarse_missing(options, coarse, *shared_bloom, mname);
        }
        CoarseSink::Buffered { missing, .. } => {
            missing.insert(mname);
        }
    }
}

trait ModuleSystemSig {
    fn exported_module(
        options: &Options,
        file: &FileKey,
        package_info: &PackageInfo,
    ) -> Option<HasteModuleInfo>;

    fn imported_module(
        options: &Options,
        transaction: &impl ModuleLookup,
        node_modules_containers: &BTreeMap<FlowSmolStr, BTreeSet<FlowSmolStr>>,
        importing_file: &FileKey,
        phantom_acc: Option<&mut PhantomAcc<'_>>,
        import_specifier: &FlowImportSpecifier,
    ) -> Result<Dependency, Option<FlowImportSpecifier>>;

    fn choose_provider(
        options: &Options,
        m: &str,
        errmap: &mut BTreeMap<FlowSmolStr, (FileKey, Vec1<FileKey>)>,
        files: Vec<FileKey>,
        fallback: impl FnOnce() -> Option<FileKey>,
    ) -> Option<FileKey>;
}

#[derive(Clone, Dupe)]
enum PackageResolution {
    Found(Dependency),
    BlockedByExports,
    NotFound,
}

impl PackageResolution {
    fn into_option(self) -> Option<Dependency> {
        match self {
            PackageResolution::Found(dep) => Some(dep),
            PackageResolution::BlockedByExports | PackageResolution::NotFound => None,
        }
    }
}

mod node {
    use std::collections::BTreeSet;
    use std::ops::ControlFlow;
    use std::path::Path;
    use std::sync::Arc;

    use flow_common::files;
    use flow_common::files::FileOptions;
    use flow_common::flow_import_specifier::FlowImportSpecifier;
    use flow_common::options::Options;
    use flow_common_modulename::Modulename;
    use flow_data_structure_wrapper::smol_str::FlowSmolStr;
    use flow_parser::file_key;
    use flow_parser::file_key::FileKey;
    use flow_parser_utils::package_json::PackageJson;
    use vec1::Vec1;

    use super::*;

    pub struct Node;

    impl super::ModuleSystemSig for Node {
        fn exported_module(
            _options: &Options,
            _file: &FileKey,
            _package_info: &PackageInfo,
        ) -> Option<HasteModuleInfo> {
            None
        }

        fn imported_module(
            options: &Options,
            transaction: &impl ModuleLookup,
            node_modules_containers: &BTreeMap<FlowSmolStr, BTreeSet<FlowSmolStr>>,
            importing_file: &FileKey,
            phantom_acc: Option<&mut PhantomAcc<'_>>,
            import_specifier: &FlowImportSpecifier,
        ) -> Result<Dependency, Option<FlowImportSpecifier>> {
            imported_module_impl(
                options,
                transaction,
                node_modules_containers,
                importing_file,
                phantom_acc,
                import_specifier,
            )
        }

        fn choose_provider(
            options: &Options,
            m: &str,
            errmap: &mut BTreeMap<FlowSmolStr, (FileKey, Vec1<FileKey>)>,
            files: Vec<FileKey>,
            _fallback: impl FnOnce() -> Option<FileKey>,
        ) -> Option<FileKey> {
            choose_provider_impl(options, m, files, errmap)
        }
    }

    fn path_if_exists(
        transaction: &impl ModuleLookup,
        file_options: &FileOptions,
        mut phantom_acc: Option<&mut PhantomAcc<'_>>,
        path: &str,
    ) -> Option<Dependency> {
        let file_key = if let Some(discovery) = transaction.discovery() {
            discovery.probe_file(path, phantom_acc.as_deref_mut())?
        } else {
            let path = transaction.resolve_symlinks(path);
            files::filename_from_string(file_options, &path)
        };
        let mname = Modulename::eponymous_module(file_key);

        let dependency = transaction.reader().get_dependency(&mname);
        match &dependency {
            Some(dep) if transaction.reader().get_provider(dep).is_some() => dependency,
            _ => {
                super::record_phantom_dependency(mname, dependency, true, phantom_acc);
                None
            }
        }
    }

    fn try_dts_counterpart(
        transaction: &impl ModuleLookup,
        file_options: &FileOptions,
        phantom_acc: Option<&mut PhantomAcc<'_>>,
        ts_lib_support: bool,
        path: &str,
    ) -> Option<Dependency> {
        if ts_lib_support {
            match files::js_to_dts(path) {
                Some(dts_path) => path_if_exists(transaction, file_options, phantom_acc, &dts_path),
                None => None,
            }
        } else {
            None
        }
    }

    fn try_ts_dts_counterpart(
        transaction: &impl ModuleLookup,
        file_options: &FileOptions,
        phantom_acc: Option<&mut PhantomAcc<'_>>,
        ts_lib_support: bool,
        path: &str,
    ) -> Option<Dependency> {
        if ts_lib_support {
            match files::ts_to_dts(path) {
                Some(dts_path) => path_if_exists(transaction, file_options, phantom_acc, &dts_path),
                None => None,
            }
        } else {
            None
        }
    }

    fn path_if_exists_with_file_exts(
        transaction: &impl ModuleLookup,
        file_options: &FileOptions,
        phantom_acc: Option<&mut PhantomAcc<'_>>,
        path: &str,
        file_exts: &[FlowSmolStr],
    ) -> Option<Dependency> {
        let mut phantom_acc = phantom_acc;
        for ext in file_exts {
            let full_path = format!("{}{}", path, ext);
            if let Some(result) = path_if_exists(
                transaction,
                file_options,
                phantom_acc.as_deref_mut(),
                &full_path,
            ) {
                return Some(result);
            }
        }
        None
    }

    fn package_json_file_key(transaction: &impl ModuleLookup, package_filename: &str) -> FileKey {
        let package_filename = transaction.resolve_symlinks(package_filename);
        FileKey::json_file_of_absolute(&package_filename)
    }

    /// Records the package.json at `package_filename`, read as `file_key`, as a dependency. When
    /// a symlink leads to it, the path through the link is recorded too: the heap knows the file
    /// only by its real path.
    fn record_package_json_dependency(
        transaction: &impl ModuleLookup,
        mut phantom_acc: Option<&mut PhantomAcc<'_>>,
        package_filename: &str,
        file_key: &FileKey,
    ) {
        let reader = transaction.reader();
        let file_mname = Modulename::eponymous_module(file_key.dupe());
        let file_dep = reader.get_dependency(&file_mname);
        let file_exists = file_dep
            .as_ref()
            .is_some_and(|dep| reader.get_provider(dep).is_some());
        super::record_phantom_dependency(
            file_mname,
            file_dep,
            !file_exists,
            phantom_acc.as_deref_mut(),
        );

        let link_key =
            FileKey::json_file_of_absolute(&files::lexically_normalize_path(package_filename));
        if link_key != *file_key {
            let link_mname = Modulename::eponymous_module(link_key);
            let link_dep = reader.get_dependency(&link_mname);
            // When the target `package.json` already exists, keep its symlink path on
            // `ResolvedRequires` so in-place edits and symlink retargets stay incremental
            // rather than triggering a full-repo coarse re-resolution.
            super::record_phantom_dependency(link_mname, link_dep, !file_exists, phantom_acc);
        }
    }

    fn parse_package(
        transaction: &impl ModuleLookup,
        phantom_acc: Option<&mut PhantomAcc<'_>>,
        package_filename: &str,
    ) -> Arc<PackageJson> {
        if let Some(discovery) = transaction.discovery() {
            return discovery.parse_package(package_filename, phantom_acc);
        }
        let file_key = package_json_file_key(transaction, package_filename);

        record_package_json_dependency(transaction, phantom_acc, package_filename, &file_key);

        transaction
            .reader()
            .get_package_info(&file_key)
            .unwrap_or_else(|| Arc::new(PackageJson::empty()))
    }

    fn parse_exports(
        transaction: &impl ModuleLookup,
        options: &Options,
        mut phantom_acc: Option<&mut PhantomAcc<'_>>,
        importing_file: &FileKey,
        package_dir: &str,
        subpath: Option<&str>,
        file_exts: &[FlowSmolStr],
    ) -> PackageResolution {
        let Some(subpath) = subpath else {
            return PackageResolution::NotFound;
        };
        let file_options = &options.file_options;
        let package_json_path = Path::new(package_dir).join("package.json");
        let package = parse_package(
            transaction,
            phantom_acc.as_deref_mut(),
            package_json_path.to_str().unwrap(),
        );

        let Some(exports) = package.exports() else {
            return PackageResolution::NotFound;
        };

        let ts_lib_support = options.typescript_library_definition_support;
        match exports.resolve_package(subpath, &options.node_package_export_conditions, |file| {
            let path = files::normalize_path(package_dir, file);
            let resolved = try_dts_counterpart(
                transaction,
                file_options,
                phantom_acc.as_deref_mut(),
                ts_lib_support,
                &path,
            )
            .or_else(|| {
                path_if_exists(transaction, file_options, phantom_acc.as_deref_mut(), &path)
            })
            .or_else(|| {
                try_ts_dts_counterpart(
                    transaction,
                    file_options,
                    phantom_acc.as_deref_mut(),
                    ts_lib_support,
                    &path,
                )
            })
            .or_else(|| {
                if file_key::has_dts_ext(&path) {
                    return None;
                }
                let ordered_platforms = ordered_allowed_implicit_platform_specific_import(
                    file_options,
                    importing_file.as_str(),
                    None,
                )?;
                for platform in &ordered_platforms {
                    let platform_path = format!("{}.{}", path, platform);
                    if let Some(result) = path_if_exists_with_file_exts(
                        transaction,
                        file_options,
                        phantom_acc.as_deref_mut(),
                        &platform_path,
                        file_exts,
                    ) {
                        return Some(result);
                    }
                }
                None
            })
            .or_else(|| {
                if file_key::has_dts_ext(&path) {
                    None
                } else {
                    path_if_exists_with_file_exts(
                        transaction,
                        file_options,
                        phantom_acc.as_deref_mut(),
                        &path,
                        file_exts,
                    )
                }
            });
            if let Some(dep) = resolved {
                ControlFlow::Break(Some(dep))
            } else if transaction
                .discovery()
                .is_some_and(|discovery| discovery.has_pending())
            {
                ControlFlow::Break(None)
            } else {
                ControlFlow::Continue(())
            }
        }) {
            ExportResolution::Matched(dep) => PackageResolution::Found(dep),
            ExportResolution::Blocked => PackageResolution::BlockedByExports,
            ExportResolution::NoMatchingCondition => PackageResolution::NotFound,
        }
    }

    fn parse_main(
        transaction: &impl ModuleLookup,
        file_options: &FileOptions,
        ts_lib_support: bool,
        mut phantom_acc: Option<&mut PhantomAcc<'_>>,
        package_filename: &str,
        file_exts: &[FlowSmolStr],
    ) -> Option<Dependency> {
        let package = parse_package(transaction, phantom_acc.as_deref_mut(), package_filename);
        package.main().and_then(|main| {
            let dir = Path::new(package_filename).parent()?.to_str()?;
            let path = files::normalize_path(dir, main.as_str());
            let path_w_index = Path::new(&path).join("index");
            let path_w_index_str = path_w_index.to_str()?;

            try_dts_counterpart(
                transaction,
                file_options,
                phantom_acc.as_deref_mut(),
                ts_lib_support,
                &path,
            )
            .or_else(|| {
                path_if_exists(transaction, file_options, phantom_acc.as_deref_mut(), &path)
            })
            .or_else(|| {
                try_ts_dts_counterpart(
                    transaction,
                    file_options,
                    phantom_acc.as_deref_mut(),
                    ts_lib_support,
                    &path,
                )
            })
            .or_else(|| {
                path_if_exists_with_file_exts(
                    transaction,
                    file_options,
                    phantom_acc.as_deref_mut(),
                    &path,
                    file_exts,
                )
            })
            .or_else(|| {
                path_if_exists_with_file_exts(
                    transaction,
                    file_options,
                    phantom_acc,
                    path_w_index_str,
                    file_exts,
                )
            })
        })
    }

    fn resolve_types_field(
        transaction: &impl ModuleLookup,
        file_options: &FileOptions,
        mut phantom_acc: Option<&mut PhantomAcc<'_>>,
        package_dir: &str,
        package: &PackageJson,
        file_exts: &[FlowSmolStr],
    ) -> Option<Dependency> {
        package.types().and_then(|file| {
            let path = files::normalize_path(package_dir, file.as_str());
            let path_w_index = Path::new(&path).join("index");
            let path_w_index_str = path_w_index.to_str()?;

            path_if_exists(transaction, file_options, phantom_acc.as_deref_mut(), &path)
                .or_else(|| {
                    path_if_exists_with_file_exts(
                        transaction,
                        file_options,
                        phantom_acc.as_deref_mut(),
                        &path,
                        file_exts,
                    )
                })
                .or_else(|| {
                    path_if_exists_with_file_exts(
                        transaction,
                        file_options,
                        phantom_acc,
                        path_w_index_str,
                        file_exts,
                    )
                })
        })
    }

    pub(super) fn resolve_package(
        options: &Options,
        transaction: &impl ModuleLookup,
        mut phantom_acc: Option<&mut PhantomAcc<'_>>,
        importing_file: &FileKey,
        subpath: Option<&str>,
        package_dir: &str,
    ) -> PackageResolution {
        let file_options = &options.file_options;
        let file_exts = &file_options.module_file_exts;
        let full_package_path = subpath
            .map(|s| files::normalize_path(package_dir, s))
            .unwrap_or_else(|| package_dir.to_string());

        let ts_lib_support = options.typescript_library_definition_support;
        let package_json_path = Path::new(package_dir).join("package.json");

        match parse_exports(
            transaction,
            options,
            phantom_acc.as_deref_mut(),
            importing_file,
            package_dir,
            subpath,
            file_exts,
        ) {
            PackageResolution::Found(dep) => return PackageResolution::Found(dep),
            PackageResolution::BlockedByExports => return PackageResolution::BlockedByExports,
            PackageResolution::NotFound => {}
        }

        let resolved = if ts_lib_support && (subpath.is_none() || subpath == Some(".")) {
            let package = parse_package(
                transaction,
                if subpath.is_none() {
                    phantom_acc.as_deref_mut()
                } else {
                    None
                },
                package_json_path.to_str().unwrap(),
            );
            if package.exports().is_none() {
                resolve_types_field(
                    transaction,
                    file_options,
                    phantom_acc.as_deref_mut(),
                    package_dir,
                    &package,
                    file_exts,
                )
            } else {
                None
            }
        } else {
            None
        }
        .or_else(|| {
            let package_json = Path::new(&full_package_path).join("package.json");
            parse_main(
                transaction,
                file_options,
                ts_lib_support,
                phantom_acc.as_deref_mut(),
                package_json.to_str().unwrap(),
                file_exts,
            )
        })
        .or_else(|| {
            let index_path = Path::new(&full_package_path).join("index");
            path_if_exists_with_file_exts(
                transaction,
                file_options,
                phantom_acc,
                index_path.to_str().unwrap(),
                file_exts,
            )
        });
        match resolved {
            Some(dep) => PackageResolution::Found(dep),
            None => PackageResolution::NotFound,
        }
    }

    pub(super) fn ordered_allowed_implicit_platform_specific_import(
        file_options: &FileOptions,
        importing_file: &str,
        explicit_available_platforms: Option<Vec<FlowSmolStr>>,
    ) -> Option<Vec<FlowSmolStr>> {
        use std::collections::BTreeSet;

        use flow_common::platform_set;

        let available_platform_set = platform_set::available_platforms(
            file_options,
            importing_file,
            explicit_available_platforms.as_deref(),
        )
        .map(|ps| ps.to_platform_string_set(file_options))?;

        let single_platform = if available_platform_set.len() == 1 {
            vec![available_platform_set.first().unwrap().clone()]
        } else {
            Vec::new()
        };

        let grouped_platform: Vec<FlowSmolStr> = file_options
            .multi_platform_extension_group_mapping
            .iter()
            .find_map(|(group_ext, platforms)| {
                let platforms_set: BTreeSet<FlowSmolStr> = platforms.iter().cloned().collect();
                if available_platform_set.is_subset(&platforms_set) {
                    group_ext.strip_prefix('.').map(FlowSmolStr::new)
                } else {
                    None
                }
            })
            .into_iter()
            .collect();

        let result: Vec<_> = single_platform
            .into_iter()
            .chain(grouped_platform)
            .collect();
        Some(result)
    }

    /// Resolves a TypeScript `/// <reference path="..." />` target as a file (never as a package).
    pub(super) fn resolve_reference_path(
        options: &Options,
        transaction: &impl ModuleLookup,
        mut phantom_acc: Option<&mut PhantomAcc<'_>>,
        relative_to_directory: &str,
        rel_path: &str,
    ) -> Option<Dependency> {
        let file_options = &options.file_options;
        let full_path = files::normalize_path(relative_to_directory, rel_path);
        let file_exts = &file_options.module_file_exts;
        let ts_lib_support = options.typescript_library_definition_support;
        try_dts_counterpart(
            transaction,
            file_options,
            phantom_acc.as_deref_mut(),
            ts_lib_support,
            &full_path,
        )
        .or_else(|| {
            path_if_exists(
                transaction,
                file_options,
                phantom_acc.as_deref_mut(),
                &full_path,
            )
        })
        .or_else(|| {
            try_ts_dts_counterpart(
                transaction,
                file_options,
                phantom_acc.as_deref_mut(),
                ts_lib_support,
                &full_path,
            )
        })
        .or_else(|| {
            path_if_exists_with_file_exts(
                transaction,
                file_options,
                phantom_acc,
                &full_path,
                file_exts,
            )
        })
    }

    pub(super) fn resolve_relative(
        options: &Options,
        transaction: &impl ModuleLookup,
        mut phantom_acc: Option<&mut PhantomAcc<'_>>,
        importing_file: &FileKey,
        relative_to_directory: &str,
        subpath: Option<&str>,
        rel_path: &str,
    ) -> PackageResolution {
        let file_options = &options.file_options;
        let package_path = files::normalize_path(relative_to_directory, rel_path);
        let full_path = subpath
            .map(|s| files::normalize_path(&package_path, s))
            .unwrap_or_else(|| package_path.clone());

        let file_exts = &file_options.module_file_exts;
        let ts_lib_support = options.typescript_library_definition_support;

        if let Some(subpath_str) = subpath
            && subpath_str != "."
        {
            match parse_exports(
                transaction,
                options,
                phantom_acc.as_deref_mut(),
                importing_file,
                &package_path,
                Some(subpath_str),
                file_exts,
            ) {
                PackageResolution::Found(dep) => return PackageResolution::Found(dep),
                PackageResolution::BlockedByExports => return PackageResolution::BlockedByExports,
                PackageResolution::NotFound => {}
            }
        }

        let file_result = match ordered_allowed_implicit_platform_specific_import(
            file_options,
            importing_file.as_str(),
            None,
        ) {
            None => try_dts_counterpart(
                transaction,
                file_options,
                phantom_acc.as_deref_mut(),
                ts_lib_support,
                &full_path,
            )
            .or_else(|| {
                path_if_exists(
                    transaction,
                    file_options,
                    phantom_acc.as_deref_mut(),
                    &full_path,
                )
            })
            .or_else(|| {
                try_ts_dts_counterpart(
                    transaction,
                    file_options,
                    phantom_acc.as_deref_mut(),
                    ts_lib_support,
                    &full_path,
                )
            })
            .or_else(|| {
                path_if_exists_with_file_exts(
                    transaction,
                    file_options,
                    phantom_acc.as_deref_mut(),
                    &full_path,
                    file_exts,
                )
            }),
            Some(ordered_platforms) => try_dts_counterpart(
                transaction,
                file_options,
                phantom_acc.as_deref_mut(),
                ts_lib_support,
                &full_path,
            )
            .or_else(|| {
                path_if_exists(
                    transaction,
                    file_options,
                    phantom_acc.as_deref_mut(),
                    &full_path,
                )
            })
            .or_else(|| {
                try_ts_dts_counterpart(
                    transaction,
                    file_options,
                    phantom_acc.as_deref_mut(),
                    ts_lib_support,
                    &full_path,
                )
            })
            .or_else(|| {
                for platform in &ordered_platforms {
                    let platform_path = format!("{}.{}", full_path, platform);
                    if let Some(result) = path_if_exists_with_file_exts(
                        transaction,
                        file_options,
                        phantom_acc.as_deref_mut(),
                        &platform_path,
                        file_exts,
                    ) {
                        return Some(result);
                    }
                }
                None
            })
            .or_else(|| {
                path_if_exists_with_file_exts(
                    transaction,
                    file_options,
                    phantom_acc.as_deref_mut(),
                    &full_path,
                    file_exts,
                )
            }),
        };
        if let Some(dep) = file_result {
            return PackageResolution::Found(dep);
        }
        resolve_package(
            options,
            transaction,
            phantom_acc,
            importing_file,
            subpath,
            &package_path,
        )
    }

    fn parse_package_name(specifier: &str) -> (String, String) {
        if specifier.is_empty() {
            return (String::new(), ".".to_string());
        }

        let initial_char = specifier.chars().next().unwrap();
        let first_separator_index = specifier.find('/');

        let separator_index = if initial_char == '@'
            && let Some(first_separator_index) = first_separator_index
        {
            specifier[first_separator_index + 1..]
                .find('/')
                .map(|i| first_separator_index + 1 + i)
        } else {
            first_separator_index
        };

        let package_name = if let Some(separator_index) = separator_index {
            specifier[..separator_index].to_string()
        } else {
            specifier.to_string()
        };

        let package_subpath = if let Some(separator_index) = separator_index {
            format!(".{}", &specifier[separator_index..])
        } else {
            ".".to_string()
        };

        (package_name, package_subpath)
    }

    pub(super) fn node_module(
        options: &Options,
        transaction: &impl ModuleLookup,
        node_modules_containers: &BTreeMap<FlowSmolStr, BTreeSet<FlowSmolStr>>,
        mut phantom_acc: Option<&mut PhantomAcc<'_>>,
        importing_file: &FileKey,
        possible_node_module_container_dir: &str,
        import_specifier: &str,
    ) -> PackageResolution {
        let file_options = &options.file_options;
        let (package_name, package_subpath) = parse_package_name(import_specifier);

        let existing_node_modules_dirs =
            node_modules_containers.get(possible_node_module_container_dir);
        for dirname in &file_options.node_resolver_dirnames {
            if existing_node_modules_dirs
                .is_some_and(|dirs| dirs.contains(&FlowSmolStr::new(dirname)))
                || (options.lazy_node_modules
                    && transaction.discovery().is_some_and(|discovery| {
                        discovery.deferred_directory(possible_node_module_container_dir, dirname)
                    }))
            {
                let result = if let Some(discovery) = transaction.discovery() {
                    discovery.resolve_node_module_package(
                        phantom_acc.as_deref_mut(),
                        importing_file,
                        possible_node_module_container_dir,
                        dirname,
                        &package_name,
                        &package_subpath,
                    )
                } else {
                    resolve_relative(
                        options,
                        transaction,
                        phantom_acc.as_deref_mut(),
                        importing_file,
                        possible_node_module_container_dir,
                        Some(&package_subpath),
                        &format!("{}{}{}", dirname, std::path::MAIN_SEPARATOR, package_name),
                    )
                };
                match result {
                    PackageResolution::Found(result) => return PackageResolution::Found(result),
                    PackageResolution::BlockedByExports => {
                        return PackageResolution::BlockedByExports;
                    }
                    PackageResolution::NotFound => {}
                }
                if transaction
                    .discovery()
                    .is_some_and(|discovery| discovery.has_pending())
                {
                    return PackageResolution::NotFound;
                }
            } else if Path::new(possible_node_module_container_dir)
                .starts_with(options.root.as_path())
            {
                if options.coarse_phantom_dependencies
                    && let Some(acc) = phantom_acc.as_deref_mut()
                    && acc.is_coarse()
                {
                    let missing_dir =
                        files::normalize_path(possible_node_module_container_dir, dirname);
                    acc.record_missing_directory(&missing_dir);
                    let resolved_container =
                        transaction.resolve_symlinks(possible_node_module_container_dir);
                    if resolved_container.as_ref() != possible_node_module_container_dir {
                        let real_missing_dir = files::normalize_path(&resolved_container, dirname);
                        acc.record_missing_directory(&real_missing_dir);
                    }
                } else if let Some(discovery) = transaction.discovery() {
                    discovery.record_missing_package_json(
                        possible_node_module_container_dir,
                        dirname,
                        &package_name,
                        phantom_acc.as_deref_mut(),
                    );
                } else {
                    // The crawl found no such directory here. A package installed into one later
                    // brings its package.json, which is what makes this resolution change.
                    let package_json_path = Path::new(possible_node_module_container_dir)
                        .join(dirname)
                        .join(&package_name)
                        .join("package.json");
                    let package_json_path = package_json_path.to_str().unwrap();
                    let file_key = package_json_file_key(transaction, package_json_path);
                    record_package_json_dependency(
                        transaction,
                        phantom_acc.as_deref_mut(),
                        package_json_path,
                        &file_key,
                    );
                }
            }
        }

        let Some(parent_str) = Path::new(possible_node_module_container_dir)
            .parent()
            .and_then(|p| p.to_str())
        else {
            return PackageResolution::NotFound;
        };
        if parent_str != possible_node_module_container_dir {
            node_module(
                options,
                transaction,
                node_modules_containers,
                phantom_acc,
                importing_file,
                parent_str,
                import_specifier,
            )
        } else {
            PackageResolution::NotFound
        }
    }

    pub(super) fn flow_typed_module(
        options: &Options,
        transaction: &impl ModuleLookup,
        mut phantom_acc: Option<&mut PhantomAcc<'_>>,
        importing_file: &FileKey,
        import_specifier: &str,
    ) -> Option<Dependency> {
        for relative_to_directory in &options.file_options.module_declaration_dirnames {
            if let Some(result) = resolve_relative(
                options,
                transaction,
                phantom_acc.as_deref_mut(),
                importing_file,
                relative_to_directory,
                Some("."),
                import_specifier,
            )
            .into_option()
            {
                return Some(result);
            }
        }
        None
    }

    // Maps a package name to its @types equivalent name (no subpath):
    //    "foo" -> "@types/foo"
    //    "@scope/foo" -> "@types/scope__foo"
    fn at_types_package_name(package_name: &str) -> String {
        let parts: Vec<&str> = package_name.split('/').collect();
        match parts.as_slice() {
            [scope, name] if scope.len() > 1 && scope.starts_with('@') => {
                format!("@types/{}__{}", &scope[1..], name)
            }
            _ => format!("@types/{}", package_name),
        }
    }

    pub(super) fn at_types_reference_specifier(
        importing_file: &FileKey,
        name: &str,
    ) -> Option<String> {
        if let Some(rest) = name.strip_prefix("@types/") {
            if rest.is_empty()
                || (!files::has_ts_ext(importing_file)
                    && AT_TYPES_EXCLUDED_PACKAGES.contains(&rest))
            {
                return None;
            }
            return Some(name.to_string());
        }
        let (package_name, package_subpath) = parse_package_name(name);
        if package_name.is_empty()
            || (!files::has_ts_ext(importing_file)
                && AT_TYPES_EXCLUDED_PACKAGES.contains(&package_name.as_str()))
        {
            return None;
        }
        Some(format!(
            "{}{}",
            at_types_package_name(&package_name),
            package_subpath
                .strip_prefix('.')
                .unwrap_or(&package_subpath)
        ))
    }

    pub(super) fn is_excluded_at_types_reference(importing_file: &FileKey, name: &str) -> bool {
        if files::has_ts_ext(importing_file) {
            return false;
        }
        let (package_name, _) = parse_package_name(name);
        AT_TYPES_EXCLUDED_PACKAGES.contains(&package_name.as_str())
    }

    // Packages whose types must come from Flow's own lib definitions (e.g.
    // lib/react.js) for Flow files, not from @types. Flow's JSX support
    // implicitly imports from the "react" builtin module, so @types/react must
    // never shadow it in Flow files. TypeScript files bypass this exclusion so
    // they resolve "react" from @types/react.
    const AT_TYPES_EXCLUDED_PACKAGES: &[&str] = &["react"];

    pub(super) fn resolve_at_types(
        options: &Options,
        transaction: &impl ModuleLookup,
        node_modules_containers: &BTreeMap<FlowSmolStr, BTreeSet<FlowSmolStr>>,
        phantom_acc: Option<&mut PhantomAcc<'_>>,
        importing_file: &FileKey,
        possible_node_module_container_dir: &str,
        import_specifier: &str,
    ) -> Option<Dependency> {
        if options.typescript_library_definition_support {
            let (package_name, package_subpath) = parse_package_name(import_specifier);
            if package_name.is_empty()
                || (!files::has_ts_ext(importing_file)
                    && AT_TYPES_EXCLUDED_PACKAGES.contains(&package_name.as_str()))
                // Don't rewrite an explicit @types/* import: e.g. `import '@types/foo'`
                // must not fall through to `@types/types__foo`.
                || package_name.starts_with("@types/")
            {
                None
            } else {
                let at_types_import = format!(
                    "{}{}",
                    at_types_package_name(&package_name),
                    package_subpath
                        .strip_prefix('.')
                        .unwrap_or(&package_subpath)
                );
                node_module(
                    options,
                    transaction,
                    node_modules_containers,
                    phantom_acc,
                    importing_file,
                    possible_node_module_container_dir,
                    &at_types_import,
                )
                .into_option()
            }
        } else {
            None
        }
    }

    // Resolve via node_modules, falling back to @types when the resolved provider
    // is untyped. This handles the common case where a package ships JS without
    // type declarations and a separate @types package provides them.
    pub(super) fn node_module_or_at_types(
        options: &Options,
        transaction: &impl ModuleLookup,
        node_modules_containers: &BTreeMap<FlowSmolStr, BTreeSet<FlowSmolStr>>,
        mut phantom_acc: Option<&mut PhantomAcc<'_>>,
        importing_file: &FileKey,
        possible_node_module_container_dir: &str,
        import_specifier: &str,
    ) -> Option<Dependency> {
        let result = node_module(
            options,
            transaction,
            node_modules_containers,
            phantom_acc.as_deref_mut(),
            importing_file,
            possible_node_module_container_dir,
            import_specifier,
        );
        if !options.typescript_library_definition_support {
            result.into_option()
        } else {
            let try_at_types = |phantom_acc: Option<&mut PhantomAcc<'_>>| {
                resolve_at_types(
                    options,
                    transaction,
                    node_modules_containers,
                    phantom_acc,
                    importing_file,
                    possible_node_module_container_dir,
                    import_specifier,
                )
            };
            match result {
                PackageResolution::BlockedByExports => None,
                PackageResolution::NotFound => {
                    if transaction
                        .discovery()
                        .is_some_and(|discovery| discovery.has_pending())
                    {
                        return None;
                    }
                    // No phantom dep needed here: the underlying [node_module] call already
                    // populated [phantom_acc] with the paths it tried, so re-resolution will
                    // trigger when any of those files appear.
                    try_at_types(phantom_acc)
                }
                PackageResolution::Found(dep) => {
                    let is_typed = match transaction.reader().get_provider(&dep) {
                        Some(file_addr) => transaction.reader().is_typed_file(&file_addr),
                        None => false,
                    };
                    if is_typed {
                        Some(dep)
                    } else {
                        match try_at_types(phantom_acc.as_deref_mut()) {
                            Some(at_types_result) => {
                                // Record the original (untyped) dep as a phantom so re-resolution
                                // fires when its typed status changes (commit_modules treats
                                // untyped<->typed transitions as "changed modules"), allowing the
                                // package's own types to override @types.
                                record_phantom_dependency(
                                    dep.to_modulename(),
                                    Some(dep),
                                    false,
                                    phantom_acc,
                                );
                                Some(at_types_result)
                            }
                            None => Some(dep),
                        }
                    }
                }
            }
        }
    }

    pub(super) fn resolve_root_relative(
        options: &Options,
        transaction: &impl ModuleLookup,
        mut phantom_acc: Option<&mut PhantomAcc<'_>>,
        importing_file: &FileKey,
        import_specifier: &str,
    ) -> Option<Dependency> {
        if !options.node_resolver_allow_root_relative {
            return None;
        }

        let dirnames = &options.node_resolver_root_relative_dirnames;
        let root = options.root.to_string_lossy();

        for (applicable_dirname_opt, dirname) in dirnames.iter() {
            let relative_to_directory = if dirname.is_empty() {
                root.to_string()
            } else {
                files::normalize_path(&root, dirname)
            };

            let applicable = applicable_dirname_opt
                .as_ref()
                .map(|prefix| files::is_file_key_prefix(prefix, importing_file.suffix()))
                .unwrap_or(true);

            if applicable {
                if let Some(result) = resolve_relative(
                    options,
                    transaction,
                    phantom_acc.as_deref_mut(),
                    importing_file,
                    &relative_to_directory,
                    None,
                    import_specifier,
                )
                .into_option()
                {
                    return Some(result);
                }
            }
        }

        None
    }

    fn resolve_import(
        options: &Options,
        transaction: &impl ModuleLookup,
        node_modules_containers: &BTreeMap<FlowSmolStr, BTreeSet<FlowSmolStr>>,
        importing_file: &FileKey,
        mut phantom_acc: Option<&mut PhantomAcc<'_>>,
        import_specifier: &str,
    ) -> Option<Dependency> {
        let file_buf;
        let importing_file_dir =
            if let Some(dir) = transaction.discovery().and_then(|d| d.importing_file_dir()) {
                dir
            } else {
                file_buf = importing_file.to_absolute();
                Path::new(&file_buf).parent()?.to_str()?
            };

        if super::is_relative_or_absolute(import_specifier) {
            resolve_relative(
                options,
                transaction,
                phantom_acc.as_deref_mut(),
                importing_file,
                importing_file_dir,
                None,
                import_specifier,
            )
            .into_option()
        } else {
            resolve_root_relative(
                options,
                transaction,
                phantom_acc.as_deref_mut(),
                importing_file,
                import_specifier,
            )
            .or_else(|| {
                flow_typed_module(
                    options,
                    transaction,
                    phantom_acc.as_deref_mut(),
                    importing_file,
                    import_specifier,
                )
            })
            .or_else(|| {
                node_module_or_at_types(
                    options,
                    transaction,
                    node_modules_containers,
                    phantom_acc,
                    importing_file,
                    importing_file_dir,
                    import_specifier,
                )
            })
        }
    }

    fn imported_module_impl(
        options: &Options,
        transaction: &impl ModuleLookup,
        node_modules_containers: &BTreeMap<FlowSmolStr, BTreeSet<FlowSmolStr>>,
        importing_file: &FileKey,
        mut phantom_acc: Option<&mut PhantomAcc<'_>>,
        import_specifier: &FlowImportSpecifier,
    ) -> Result<Dependency, Option<FlowImportSpecifier>> {
        match import_specifier {
            FlowImportSpecifier::Userland(userland) => {
                let candidates = super::module_name_candidates(options, userland.as_str());

                for candidate in candidates.as_slice() {
                    if let Some(m) = resolve_import(
                        options,
                        transaction,
                        node_modules_containers,
                        importing_file,
                        phantom_acc.as_deref_mut(),
                        candidate,
                    ) {
                        return Ok(m);
                    }
                    if transaction
                        .discovery()
                        .is_some_and(|discovery| discovery.has_pending())
                    {
                        return Err(None);
                    }
                }

                Err(None)
            }
        }
    }

    fn choose_provider_impl(
        options: &Options,
        m: &str,
        files: Vec<FileKey>,
        errmap: &mut BTreeMap<FlowSmolStr, (FileKey, Vec1<FileKey>)>,
    ) -> Option<FileKey> {
        let m = FlowSmolStr::new(m);
        let fallback = || None;
        super::choose_provider_and_warn_about_duplicates(options, &m, errmap, files, fallback)
    }
}

mod haste {
    use std::path::Path;

    use flow_common::files;
    use flow_common::flow_import_specifier::FlowImportSpecifier;
    use flow_common::options::Options;
    use flow_common_modulename::HasteModuleInfo;
    use flow_common_modulename::Modulename;
    use flow_data_structure_wrapper::smol_str::FlowSmolStr;
    use flow_parser::file_key::FileKey;
    use flow_parser::file_key::FileKeyInner;
    use vec1::Vec1;

    use super::*;

    pub struct Haste;

    impl super::ModuleSystemSig for Haste {
        fn exported_module(
            options: &Options,
            file: &FileKey,
            package_info: &PackageInfo,
        ) -> Option<HasteModuleInfo> {
            exported_module_impl(options, file, package_info)
        }

        fn imported_module(
            options: &Options,
            transaction: &impl ModuleLookup,
            node_modules_containers: &BTreeMap<FlowSmolStr, BTreeSet<FlowSmolStr>>,
            importing_file: &FileKey,
            phantom_acc: Option<&mut PhantomAcc<'_>>,
            import_specifier: &FlowImportSpecifier,
        ) -> Result<Dependency, Option<FlowImportSpecifier>> {
            imported_module_impl(
                options,
                transaction,
                node_modules_containers,
                importing_file,
                phantom_acc,
                import_specifier,
            )
        }

        fn choose_provider(
            options: &Options,
            m: &str,
            errmap: &mut BTreeMap<FlowSmolStr, (FileKey, Vec1<FileKey>)>,
            files: Vec<FileKey>,
            _fallback: impl FnOnce() -> Option<FileKey>,
        ) -> Option<FileKey> {
            choose_provider_impl(options, m, files, errmap)
        }
    }

    fn short_module_name_of(file: &FileKey) -> String {
        let path = file.as_str();
        let basename = Path::new(path)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(path);

        Path::new(basename)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(basename)
            .to_string()
    }

    fn is_mock(file: &FileKey) -> bool {
        let path = file.as_str();
        path.replace('\\', "/").contains("/__mocks__/")
    }

    fn is_within_node_modules(options: &Options, path: &str) -> bool {
        let root = &options.root;
        let file_options = &options.file_options;
        files::is_within_node_modules(root.as_path(), file_options, path)
    }

    fn exported_module_impl(
        options: &Options,
        file: &FileKey,
        package_info: &PackageInfo,
    ) -> Option<HasteModuleInfo> {
        let abs_path = file.to_absolute();
        match file.inner() {
            FileKeyInner::SourceFile(_) => {
                if is_mock(file) {
                    Some(HasteModuleInfo::mk(short_module_name_of(file).into()))
                } else {
                    let file = match files::dts_to_js(file) {
                        Some(js_file) if options.typescript_library_definition_support => js_file,
                        _ => file.dupe(),
                    };
                    files::haste_name_opt(&options.file_options, &file)
                        .map(|name| HasteModuleInfo::mk(name.into()))
                }
            }
            FileKeyInner::JsonFile(_) => {
                if let PackageInfo(Some(pkg)) = package_info {
                    if pkg.haste_commonjs() || !is_within_node_modules(options, &abs_path) {
                        pkg.name().map(|name| HasteModuleInfo::mk(name.dupe()))
                    } else {
                        None
                    }
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    fn package_dir_opt(transaction: &impl ModuleLookup, file: &FileKey) -> Option<String> {
        if transaction.reader().is_package_file(file) {
            use std::path::Path;
            let abs = file.to_absolute();
            Path::new(&abs)
                .parent()
                .and_then(|p| p.to_str())
                .map(|s| s.to_string())
        } else {
            None
        }
    }

    fn resolve_haste_module(
        options: &Options,
        transaction: &impl ModuleLookup,
        mut phantom_acc: Option<&mut PhantomAcc<'_>>,
        importing_file: &FileKey,
        importing_file_dir: &str,
        import_specifier: &str,
    ) -> PackageResolution {
        let (name, subpath) = parse_haste_name(import_specifier);

        let haste_info = HasteModuleInfo::mk(name.clone().into());
        let mname = Modulename::Haste(haste_info.clone());
        let dependency = transaction.reader().get_dependency(&mname);

        if let Some(provider_file) = dependency
            .as_ref()
            .and_then(|dep| transaction.reader().get_provider(dep))
            .filter(|provider_file| {
                options
                    .projects_options
                    .can_import_haste_module(importing_file.as_str(), provider_file.as_str())
            })
        {
            match (
                package_dir_opt(transaction, &provider_file),
                subpath.as_slice(),
            ) {
                (Some(package_dir), []) => {
                    record_phantom_dependency(mname, dependency, false, phantom_acc.as_deref_mut());
                    super::node::resolve_package(
                        options,
                        transaction,
                        phantom_acc.as_deref_mut(),
                        importing_file,
                        Some("."),
                        &package_dir,
                    )
                }
                (Some(package_dir), _) => {
                    record_phantom_dependency(mname, dependency, false, phantom_acc.as_deref_mut());
                    let package_subpath = format!("./{}", subpath.join("/"));
                    super::node::resolve_relative(
                        options,
                        transaction,
                        phantom_acc.as_deref_mut(),
                        importing_file,
                        importing_file_dir,
                        Some(&package_subpath),
                        &package_dir,
                    )
                }
                (None, []) => match dependency {
                    Some(dep) => PackageResolution::Found(dep),
                    None => PackageResolution::NotFound,
                },
                (None, _) => {
                    record_phantom_dependency(mname, dependency, false, phantom_acc.as_deref_mut());
                    PackageResolution::NotFound
                }
            }
        } else {
            let is_missing = !dependency
                .as_ref()
                .is_some_and(|dep| transaction.reader().get_provider(dep).is_some());
            record_phantom_dependency(mname, dependency, is_missing, phantom_acc);
            PackageResolution::NotFound
        }
    }

    fn parse_haste_name(import_specifier: &str) -> (String, Vec<String>) {
        let parts: Vec<&str> = import_specifier.split('/').collect();

        if parts.is_empty() {
            return (import_specifier.to_string(), vec![]);
        }

        if parts[0].starts_with('@') && parts.len() > 1 {
            let name = format!("{}/{}", parts[0], parts[1]);
            let subpath = parts[2..].iter().map(|s| s.to_string()).collect();
            (name, subpath)
        } else {
            let name = parts[0].to_string();
            let subpath = parts[1..].iter().map(|s| s.to_string()).collect();
            (name, subpath)
        }
    }

    fn resolve_haste_module_disallow_platform_specific(
        options: &Options,
        transaction: &impl ModuleLookup,
        mut phantom_acc: Option<&mut PhantomAcc<'_>>,
        importing_file: &FileKey,
        import_specifier: &str,
    ) -> PackageResolution {
        let importing_file_abs_buf;
        let importing_file_dir =
            if let Some(dir) = transaction.discovery().and_then(|d| d.importing_file_dir()) {
                dir
            } else {
                importing_file_abs_buf = importing_file.to_absolute();
                Path::new(&importing_file_abs_buf)
                    .parent()
                    .and_then(|p| p.to_str())
                    .unwrap_or("")
            };

        let result = resolve_haste_module(
            options,
            transaction,
            phantom_acc.as_deref_mut(),
            importing_file,
            importing_file_dir,
            import_specifier,
        );

        let file_options = &options.file_options;
        if file_options.multi_platform
            && let PackageResolution::Found(dep) = &result
            && let Some(haste_module_info) = dep.as_haste_module_info()
            && file_options
                .multi_platform_extensions
                .iter()
                .any(|ext| haste_module_info.module_name().ends_with(ext.as_str()))
        {
            record_phantom_dependency(dep.to_modulename(), Some(dep.dupe()), false, phantom_acc);
            return PackageResolution::NotFound;
        }

        result
    }

    fn resolve_import(
        options: &Options,
        transaction: &impl ModuleLookup,
        node_modules_containers: &BTreeMap<FlowSmolStr, BTreeSet<FlowSmolStr>>,
        importing_file: &FileKey,
        mut phantom_acc: Option<&mut PhantomAcc<'_>>,
        import_specifier: &str,
    ) -> Option<Dependency> {
        let importing_file_abs_buf;
        let importing_file_dir =
            if let Some(dir) = transaction.discovery().and_then(|d| d.importing_file_dir()) {
                dir
            } else {
                importing_file_abs_buf = importing_file.to_absolute();
                Path::new(&importing_file_abs_buf)
                    .parent()
                    .and_then(|p| p.to_str())
                    .unwrap_or("")
            };

        if super::is_relative_or_absolute(import_specifier) {
            return super::node::resolve_relative(
                options,
                transaction,
                phantom_acc.as_deref_mut(),
                importing_file,
                importing_file_dir,
                None,
                import_specifier,
            )
            .into_option();
        }

        let file_options = &options.file_options;

        let haste_result = if !file_options.multi_platform {
            resolve_haste_module(
                options,
                transaction,
                phantom_acc.as_deref_mut(),
                importing_file,
                importing_file_dir,
                import_specifier,
            )
        } else {
            let ordered_platforms = super::node::ordered_allowed_implicit_platform_specific_import(
                file_options,
                importing_file.as_str(),
                None,
            );
            if !import_specifier.contains('/')
                && let Some(ordered_platforms) = ordered_platforms
            {
                for platform in &ordered_platforms {
                    let platform_specifier = format!("{}.{}", import_specifier, platform);
                    match resolve_haste_module(
                        options,
                        transaction,
                        phantom_acc.as_deref_mut(),
                        importing_file,
                        importing_file_dir,
                        &platform_specifier,
                    ) {
                        PackageResolution::Found(result) => return Some(result),
                        PackageResolution::BlockedByExports | PackageResolution::NotFound => {
                            if transaction.discovery().is_some_and(|d| d.has_pending()) {
                                return None;
                            }
                        }
                    }
                }
            }
            resolve_haste_module_disallow_platform_specific(
                options,
                transaction,
                phantom_acc.as_deref_mut(),
                importing_file,
                import_specifier,
            )
        };

        match haste_result {
            PackageResolution::Found(result) => Some(result),
            PackageResolution::BlockedByExports => None,
            PackageResolution::NotFound => super::node::resolve_root_relative(
                options,
                transaction,
                phantom_acc.as_deref_mut(),
                importing_file,
                import_specifier,
            )
            .or_else(|| {
                super::node::flow_typed_module(
                    options,
                    transaction,
                    phantom_acc.as_deref_mut(),
                    importing_file,
                    import_specifier,
                )
            })
            .or_else(|| {
                super::node::node_module_or_at_types(
                    options,
                    transaction,
                    node_modules_containers,
                    phantom_acc,
                    importing_file,
                    importing_file_dir,
                    import_specifier,
                )
            }),
        }
    }

    fn imported_module_impl(
        options: &Options,
        transaction: &impl ModuleLookup,
        node_modules_containers: &BTreeMap<FlowSmolStr, BTreeSet<FlowSmolStr>>,
        importing_file: &FileKey,
        phantom_acc: Option<&mut PhantomAcc<'_>>,
        import_specifier: &FlowImportSpecifier,
    ) -> Result<Dependency, Option<FlowImportSpecifier>> {
        match import_specifier {
            FlowImportSpecifier::Userland(userland) => {
                let candidates = super::module_name_candidates(options, userland.as_str());
                let first_candidate = candidates.first();

                if let Some(m) = resolve_import(
                    options,
                    transaction,
                    node_modules_containers,
                    importing_file,
                    phantom_acc,
                    first_candidate,
                ) {
                    return Ok(m);
                }

                let mapped_name = if candidates.len() > 1 {
                    Some(FlowImportSpecifier::userland(FlowSmolStr::new(
                        first_candidate,
                    )))
                } else {
                    None
                };

                Err(mapped_name)
            }
        }
    }

    fn choose_provider_impl(
        options: &Options,
        m: &str,
        mut files: Vec<FileKey>,
        errmap: &mut BTreeMap<FlowSmolStr, (FileKey, Vec1<FileKey>)>,
    ) -> Option<FileKey> {
        if files.is_empty() {
            return None;
        }

        if files.len() == 1 {
            return Some(files.remove(0));
        }

        let (mocks, non_mocks): (Vec<_>, Vec<_>) = files.into_iter().partition(is_mock);

        let fallback = || mocks.first().map(|k| k.dupe());

        choose_provider_and_warn_about_duplicates(
            options,
            &FlowSmolStr::new(m),
            errmap,
            non_mocks,
            fallback,
        )
    }
}

pub type ErrorMap = BTreeMap<FlowSmolStr, (FileKey, Vec1<FileKey>)>;

pub fn exported_module(
    options: &Options,
    file: &FileKey,
    package_info: &PackageInfo,
) -> Option<HasteModuleInfo> {
    match options.module_system {
        ModuleSystem::Node => None,
        ModuleSystem::Haste => haste::Haste::exported_module(options, file, package_info),
    }
}

pub fn imported_module(
    options: &Options,
    transaction: &Transaction,
    node_modules_containers: &BTreeMap<FlowSmolStr, BTreeSet<FlowSmolStr>>,
    importing_file: &FileKey,
    phantom_acc: Option<&mut PhantomAcc<'_>>,
    import_specifier: &FlowImportSpecifier,
) -> Result<Dependency, Option<FlowImportSpecifier>> {
    if options.lazy_node_modules {
        return discover_import(
            options,
            transaction,
            node_modules_containers,
            importing_file,
            phantom_acc,
            import_specifier,
        )
        .0;
    }
    let resolver = ModuleResolver::new(options, transaction);
    imported_module_with_resolver(
        options,
        &resolver,
        node_modules_containers,
        importing_file,
        phantom_acc,
        import_specifier,
    )
}

fn imported_module_with_resolver(
    options: &Options,
    transaction: &impl ModuleLookup,
    node_modules_containers: &BTreeMap<FlowSmolStr, BTreeSet<FlowSmolStr>>,
    importing_file: &FileKey,
    phantom_acc: Option<&mut PhantomAcc<'_>>,
    import_specifier: &FlowImportSpecifier,
) -> Result<Dependency, Option<FlowImportSpecifier>> {
    // `react` is always provided by Flow's builtin libdefs for Flow files, even if a project
    // installs it. When `typescript_library_definition_support` is enabled, TypeScript files
    // resolve `"react"` via `@types/react` (avoiding untyped/runtime `node_modules/react/index.js`
    // and Haste mocks) and fall back to Flow's builtin libdef if `@types/react` is absent.
    if matches!(
        import_specifier,
        FlowImportSpecifier::Userland(userland) if userland.as_str() == "react"
    ) {
        if options.typescript_library_definition_support && files::has_ts_ext(importing_file) {
            let importing_file_abs_buf;
            let importing_file_dir =
                if let Some(dir) = transaction.discovery().and_then(|d| d.importing_file_dir()) {
                    Some(dir)
                } else {
                    importing_file_abs_buf = importing_file.to_absolute();
                    Path::new(&importing_file_abs_buf)
                        .parent()
                        .and_then(|p| p.to_str())
                };
            if let Some(importing_file_dir) = importing_file_dir
                && let Some(dep) = node::resolve_at_types(
                    options,
                    transaction,
                    node_modules_containers,
                    phantom_acc,
                    importing_file,
                    importing_file_dir,
                    "react",
                )
            {
                return Ok(dep);
            }
        }
        return Err(None);
    }

    match options.module_system {
        ModuleSystem::Node => node::Node::imported_module(
            options,
            transaction,
            node_modules_containers,
            importing_file,
            phantom_acc,
            import_specifier,
        ),
        ModuleSystem::Haste => haste::Haste::imported_module(
            options,
            transaction,
            node_modules_containers,
            importing_file,
            phantom_acc,
            import_specifier,
        ),
    }
}

pub fn choose_provider(
    options: &Options,
    m: &str,
    files: Vec<FileKey>,
    errmap: &mut ErrorMap,
) -> Option<FileKey> {
    match options.module_system {
        ModuleSystem::Node => node::Node::choose_provider(options, m, errmap, files, || None),
        ModuleSystem::Haste => haste::Haste::choose_provider(options, m, errmap, files, || None),
    }
}

fn resolve_require(
    resolver: &impl ModuleLookup,
    options: &Options,
    transaction: &Transaction,
    node_modules_containers: &BTreeMap<FlowSmolStr, BTreeSet<FlowSmolStr>>,
    file: &FileKey,
    phantom_acc: &mut PhantomAcc<'_>,
    import_specifier: &FlowImportSpecifier,
) -> ResolvedModule {
    match imported_module_with_resolver(
        options,
        resolver,
        node_modules_containers,
        file,
        Some(phantom_acc),
        import_specifier,
    ) {
        Ok(dependency) => transaction.resolved_module_for_dependency(&dependency),
        Err(None) => ResolvedModule::null(),
        Err(Some(spec)) => ResolvedModule::from_result(Err(Some(spec))),
    }
}

fn store_resolved_requires_in_transaction(
    transaction: &Transaction,
    file: &FileKey,
    resolved_modules: Vec<ResolvedModule>,
    phantom_acc: PhantomAcc<'_>,
) {
    let phantom_dependencies: Vec<Dependency> = phantom_acc
        .deps
        .into_iter()
        .map(|(mname, dep_opt)| match dep_opt {
            Some(dep) => dep,
            None => transaction.intern_dependency_from_modulename(mname),
        })
        .collect();
    let resolved_requires = ResolvedRequires::new(resolved_modules, phantom_dependencies);
    transaction.set_resolved_requires(file, resolved_requires);
}

fn store_resolved_requires_coarse(
    options: &Options,
    transaction: &Transaction,
    reader: &HeapReader<'_>,
    file: &FileKey,
    resolved_modules: Vec<ResolvedModule>,
    phantom_acc: PhantomAcc<'_>,
    coarse_out: Option<&mut CoarsePhantomDeps>,
    only_store_if_changed: bool,
) -> bool {
    let PhantomAcc { deps, coarse } = phantom_acc;
    if let (
        CoarseSink::Buffered {
            missing,
            missing_directories,
        },
        Some(coarse_out),
    ) = (coarse, coarse_out)
    {
        for mname in missing {
            insert_coarse_missing(options, coarse_out, None, mname);
        }
        coarse_out.missing_directories.extend(missing_directories);
    }
    let existing_dependencies: Vec<Dependency> = deps
        .into_iter()
        .map(|(mname, dep_opt)| {
            dep_opt.unwrap_or_else(|| transaction.intern_dependency_from_modulename(mname))
        })
        .collect();
    let resolved_requires = ResolvedRequires::new(resolved_modules, existing_dependencies);
    if only_store_if_changed
        && let Some(Parse::Typed(current)) = reader.get_parse(file)
        && current.resolved_requires().as_ref() == Some(&resolved_requires)
    {
        return false;
    }
    transaction.set_resolved_requires(file, resolved_requires);
    true
}

fn store_resolved_requires(
    resolver: &ModuleResolver<'_>,
    file: &FileKey,
    resolved_modules: Vec<ResolvedModule>,
    phantom_acc: PhantomAcc<'_>,
) {
    store_resolved_requires_in_transaction(
        resolver.transaction,
        file,
        resolved_modules,
        phantom_acc,
    );
}

pub fn add_parsed_resolved_requires(
    options: &Options,
    transaction: &Transaction,
    node_modules_containers: &BTreeMap<FlowSmolStr, BTreeSet<FlowSmolStr>>,
    file: &FileKey,
) -> Result<(), String> {
    let resolver = ModuleResolver::new(options, transaction);
    let requires = resolver.get_requires_unsafe(file);
    let mut phantom_acc = PhantomAcc::default();
    let resolved_modules = requires
        .iter()
        .map(|spec| {
            resolve_require(
                &resolver,
                options,
                transaction,
                node_modules_containers,
                file,
                &mut phantom_acc,
                spec,
            )
        })
        .collect();
    store_resolved_requires(&resolver, file, resolved_modules, phantom_acc);
    Ok(())
}

/// Resolves `file`'s requires while routing non-existent (phantom) lookups into
/// `coarse_phantoms` (and optionally `shared_bloom` for lock-free parallel writes across workers)
/// instead of storing them on `ResolvedRequires` or in `file_dependents` / `haste_dependents`.
///
/// When `only_store_if_changed` is true, writes `ResolvedRequires` only if it differs from the
/// current value in the transaction and returns whether it changed.
pub fn add_parsed_resolved_requires_coarse(
    options: &Options,
    transaction: &Transaction,
    node_modules_containers: &BTreeMap<FlowSmolStr, BTreeSet<FlowSmolStr>>,
    file: &FileKey,
    coarse_phantoms: &mut CoarsePhantomDeps,
    shared_bloom: Option<&AtomicBloomFilter>,
    only_store_if_changed: bool,
) -> bool {
    let resolver = ModuleResolver::new(options, transaction);
    let requires = resolver.get_requires_unsafe(file);
    let mut phantom_acc = PhantomAcc::with_coarse(options, coarse_phantoms, shared_bloom);
    let resolved_modules = requires
        .iter()
        .map(|spec| {
            resolve_require(
                &resolver,
                options,
                transaction,
                node_modules_containers,
                file,
                &mut phantom_acc,
                spec,
            )
        })
        .collect();
    let reader = resolver.reader();
    store_resolved_requires_coarse(
        options,
        resolver.transaction,
        &reader,
        file,
        resolved_modules,
        phantom_acc,
        None,
        only_store_if_changed,
    )
}

pub fn commit_modules(
    pool: &flow_utils_concurrency::thread_pool::ThreadPool,
    options: &Options,
    transaction: &Transaction,
    dirty_modules: flow_common_modulename::ModulenameSet,
) -> (
    flow_common_modulename::ModulenameSet,
    BTreeMap<FlowSmolStr, (FileKey, Vec1<FileKey>)>,
) {
    use flow_common_modulename::HasteModuleInfo;
    use flow_common_modulename::ModulenameSet;

    let debug = options.debug;
    if debug {
        flow_hh_logger::info!("Committing modules");
    }

    fn commit_haste(
        options: &Options,
        transaction: &Transaction,
        reader: &HeapReader<'_>,
        debug: bool,
        unchanged: &mut ModulenameSet,
        errmap: &mut BTreeMap<FlowSmolStr, (FileKey, Vec1<FileKey>)>,
        mname: &Modulename,
        haste_info: &HasteModuleInfo,
    ) {
        let name = haste_info.module_name();
        let haste_module = reader
            .get_haste_module(haste_info)
            .unwrap_or_else(|| panic!("Haste module not found: {:?}", haste_info));

        let all_providers = reader
            .haste_provider_candidates(haste_info)
            .into_iter()
            .collect();

        let old_provider = haste_module.get_provider();

        let new_provider = choose_provider(options, name, all_providers, errmap);

        match (&old_provider, &new_provider) {
            (_, None) => {
                if debug {
                    eprintln!("no remaining providers: {}", name);
                }
                transaction.set_haste_module_provider(haste_info, None);
            }
            (None, Some(p)) => {
                transaction.set_haste_module_provider(haste_info, Some(p.dupe()));
            }
            (Some(old_p), Some(new_p)) => {
                if old_p == new_p {
                    if debug {
                        eprintln!("unchanged provider: {} -> {}", name, new_p.as_str());
                    }
                    let old_typed =
                        reader
                            .get_parse_committed(new_p)
                            .and_then(|parse| match parse {
                                Parse::Typed(typed) => Some(typed),
                                _ => None,
                            });
                    let new_typed = reader.get_parse(new_p).and_then(|parse| match parse {
                        Parse::Typed(typed) => Some(typed),
                        _ => None,
                    });

                    match (old_typed, new_typed) {
                        (Some(_), None) | (None, Some(_)) => {}
                        _ => {
                            unchanged.insert(mname.clone());
                        }
                    }
                } else {
                    if debug {
                        eprintln!(
                            "new provider: {} -> {} replaces {}",
                            name,
                            new_p.as_str(),
                            old_p.as_str()
                        );
                    }
                    transaction.set_haste_module_provider(haste_info, Some(new_p.dupe()));
                }
            }
        }
    }

    fn commit_file(
        reader: &HeapReader<'_>,
        unchanged: &mut ModulenameSet,
        mname: &Modulename,
        file_key: &FileKey,
    ) {
        let get_parses = |key: &FileKey| -> (Option<Parse>, Option<Parse>) {
            (reader.get_parse_committed(key), reader.get_parse(key))
        };

        let decl_key = file_key.with_suffix(files::FLOW_EXT);
        let (old_decl_parse, new_decl_parse) = get_parses(&decl_key);
        let (old_impl_parse, new_impl_parse) = get_parses(file_key);

        match (
            old_decl_parse,
            new_decl_parse,
            old_impl_parse,
            new_impl_parse,
        ) {
            (None, None, None, None) => {
                unchanged.insert(mname.clone());
            }
            (None, Some(_), _, _)
            | (Some(_), None, _, _)
            | (None, None, Some(_), None)
            | (None, None, None, Some(_)) => {}
            (Some(old_parse), Some(new_parse), _, _)
            | (None, None, Some(old_parse), Some(new_parse)) => {
                let old_typed = matches!(old_parse, Parse::Typed(_));
                let new_typed = matches!(new_parse, Parse::Typed(_));

                match (old_typed, new_typed) {
                    (true, false) | (false, true) => {}
                    _ if reader.get_package_info_committed(file_key)
                        != reader.get_package_info(file_key) => {}
                    _ => {
                        unchanged.insert(mname.clone());
                    }
                }
            }
        }
    }

    const BATCH_SIZE: usize = 500;
    let modules: Vec<&Modulename> = dirty_modules.iter().collect();
    let work_items: Vec<Vec<&Modulename>> = modules
        .chunks(BATCH_SIZE)
        .map(|batch| batch.to_vec())
        .collect();

    let (unchanged, errmap) = flow_utils_concurrency::map_reduce::fold(
        pool,
        work_items,
        |acc: &mut (
            ModulenameSet,
            BTreeMap<FlowSmolStr, (FileKey, Vec1<FileKey>)>,
        ),
         batch| {
            let (unchanged, errmap) = acc;
            let access = transaction.latest_heap_reader();
            let reader = access.reader();
            for &mname in batch {
                match mname {
                    Modulename::Haste(haste_info) => {
                        commit_haste(
                            options,
                            transaction,
                            &reader,
                            debug,
                            unchanged,
                            errmap,
                            mname,
                            haste_info,
                        );
                    }
                    Modulename::Filename(file_key) => {
                        commit_file(&reader, unchanged, mname, file_key);
                    }
                }
            }
        },
        |acc: &mut (
            ModulenameSet,
            BTreeMap<FlowSmolStr, (FileKey, Vec1<FileKey>)>,
        ),
         other: (
            ModulenameSet,
            BTreeMap<FlowSmolStr, (FileKey, Vec1<FileKey>)>,
        )| {
            let (unchanged, errmap) = acc;
            let (other_unchanged, other_errmap) = other;
            unchanged.extend(other_unchanged);
            errmap.extend(other_errmap);
        },
    );

    let changed_modules: ModulenameSet = dirty_modules
        .into_iter()
        .filter(|m| !unchanged.contains(m))
        .collect();

    if debug {
        flow_hh_logger::info!("Committing modules Done");
    }

    (changed_modules, errmap)
}
