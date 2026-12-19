/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::collections::BTreeSet;
use std::sync::Arc;

use dupe::Dupe;
use flow_common::files;
use flow_common::flow_import_specifier::FlowImportSpecifier;
use flow_common::flow_import_specifier::Userland;
use flow_common_modulename::Modulename;
use flow_common_utils::utils_js;
use flow_data_structure_wrapper::ord_set::FlowOrdSet;
use flow_data_structure_wrapper::smol_str::FlowSmolStr;
use flow_heap::parse::TypedParse;
use flow_heap::parsing_heaps::Transaction;
use flow_heap::resolved_requires::Dependency;
use flow_heap::resolved_requires::ResolvedRequires;
use flow_imports_exports::exports::Export;
use flow_imports_exports::exports::Exports;
use flow_imports_exports::imports;
use flow_monitor_rpc::monitor_rpc;
use flow_monitor_rpc::server_status;
use flow_parser::file_key::FileKey;
use flow_utils_concurrency::map_reduce;
use flow_utils_concurrency::thread_pool::ThreadPool;

use crate::export_index;
use crate::export_index::ExportIndex;
use crate::export_index::Kind;
use crate::export_index::Source;
use crate::export_search;
use crate::export_search::ExportSearch;

fn inferred_name_of_modulename(module_name: &str) -> FlowSmolStr {
    // for filenames: /foo/bar/baz.bliffl.js -> baz.bliff.js
    // for strings: @example/foo -> foo
    let str = std::path::Path::new(module_name)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(module_name);
    // remove suffixes, e.g. baz.bliffl.js -> baz
    let stripped = match str.find('.') {
        Some(index) => &str[..index],
        None => str,
    };
    // convert hyphens to camel case
    FlowSmolStr::new(utils_js::camelize(stripped))
}

/// The heap state an index pass reads. Re-indexing a changed file reads its exports as of the
/// last commit, to know which entries to remove, and as of this recheck, to know which to add.
#[derive(Clone, Copy)]
enum HeapVersion {
    Committed,
    Latest,
}

impl HeapVersion {
    fn provider(self, transaction: &Transaction, dependency: &Dependency) -> Option<FileKey> {
        match self {
            HeapVersion::Committed => transaction.get_provider_committed(dependency),
            HeapVersion::Latest => transaction.get_provider(dependency),
        }
    }

    fn typed_parse(self, transaction: &Transaction, file: &FileKey) -> Option<TypedParse> {
        match self {
            HeapVersion::Committed => transaction.get_typed_parse_committed(file),
            HeapVersion::Latest => transaction.get_typed_parse(file),
        }
    }
}

// In this module, we will generate a stream of resolved module information, for indexing star
// re-exports.
// The stream starts from the module we want to export. Given a mref with in the module, it will
// resolve information to reach the imported module's export, and so on.
// The stream is completely lazy. For modules without star re-exports, it will have zero cost.
mod module_resolution_lazy_stream {
    use super::*;

    pub(super) struct StreamResult<'a> {
        pub(super) typed_parse: TypedParse,
        pub(super) file_key: FileKey,
        pub(super) next: Box<dyn Fn(&str) -> Option<StreamResult<'a>> + 'a>,
    }

    pub(super) fn get_dep_and_next_resolver<'a>(
        transaction: &'a Transaction,
        version: HeapVersion,
        file_key: FileKey,
        typed_parse: TypedParse,
    ) -> Box<dyn Fn(&str) -> Option<StreamResult<'a>> + 'a> {
        Box::new(move |mref: &str| next(transaction, version, &file_key, &typed_parse, mref))
    }

    fn next<'a>(
        transaction: &'a Transaction,
        version: HeapVersion,
        _file_key: &FileKey,
        typed_parse: &TypedParse,
        mref: &str,
    ) -> Option<StreamResult<'a>> {
        let specifier = FlowImportSpecifier::userland(FlowSmolStr::new(mref));
        let resolved_requires: ResolvedRequires = typed_parse.resolved_requires_unsafe();
        let resolved_modules = resolved_requires.get_resolved_modules();
        let requires = typed_parse.requires();
        let idx = requires.iter().position(|r| *r == specifier);
        let dependency = idx
            .and_then(|i| resolved_modules.get(i))
            .and_then(|rm| rm.to_result().ok());
        let dependency = dependency?;
        let dep_file_key = version.provider(transaction, &dependency)?;
        let dep_parse = version.typed_parse(transaction, &dep_file_key)?;
        let next_fn: Box<dyn Fn(&str) -> Option<StreamResult<'a>> + 'a> = {
            let dep_file_key = dep_file_key.dupe();
            let dep_parse = dep_parse.dupe();
            Box::new(move |mref: &str| next(transaction, version, &dep_file_key, &dep_parse, mref))
        };
        Some(StreamResult {
            typed_parse: dep_parse,
            file_key: dep_file_key,
            next: next_fn,
        })
    }
}

fn entries_of_exports_helper<'a>(
    module_name: &str,
    get_dep_and_next_resolver: &dyn Fn(
        &str,
    )
        -> Option<module_resolution_lazy_stream::StreamResult<'a>>,
    visited_deps: &mut BTreeSet<FileKey>,
    include_values: bool,
    exports: &Exports,
    acc: &mut Vec<(FlowSmolStr, Kind)>,
) {
    let mut has_named = false;
    for export in exports.iter() {
        match export {
            Export::DefaultType(name_opt) => {
                let name_from_modulename = inferred_name_of_modulename(module_name);
                acc.push((name_from_modulename.dupe(), Kind::DefaultType));
                match name_opt {
                    Some(name) if name.as_str() != name_from_modulename.as_str() => {
                        acc.push((name.dupe(), Kind::DefaultType));
                    }
                    _ => {}
                }
            }
            Export::Default(name_opt) => {
                if include_values {
                    let name_from_modulename = inferred_name_of_modulename(module_name);
                    acc.push((name_from_modulename.dupe(), Kind::Default));
                    match name_opt {
                        Some(name) if name.as_str() != name_from_modulename.as_str() => {
                            acc.push((name.dupe(), Kind::Default));
                        }
                        _ => {}
                    }
                }
            }
            Export::Named(name) => {
                if include_values {
                    has_named = true;
                    acc.push((name.dupe(), Kind::Named));
                }
            }
            Export::NamedType(name) => {
                acc.push((name.dupe(), Kind::NamedType));
            }
            Export::Module(module_specifier, sub_exports) => {
                let sub_module_name = match module_specifier {
                    FlowImportSpecifier::Userland(u) => u.display(),
                };
                let sub_exports = Exports::new(sub_exports.clone());
                entries_of_exports_helper(
                    sub_module_name,
                    get_dep_and_next_resolver,
                    visited_deps,
                    include_values,
                    &sub_exports,
                    acc,
                );
            }
            Export::ReExportModule(mref) => {
                with_reexports(
                    mref,
                    module_name,
                    get_dep_and_next_resolver,
                    visited_deps,
                    include_values,
                    acc,
                );
            }
            Export::ReExportModuleTypes(mref) => {
                with_reexports(
                    mref,
                    module_name,
                    get_dep_and_next_resolver,
                    visited_deps,
                    false,
                    acc,
                );
            }
        }
    }
    if has_named {
        acc.push((inferred_name_of_modulename(module_name), Kind::Namespace));
    }
}

fn with_reexports<'a>(
    mref: &Userland,
    module_name: &str,
    get_dep_and_next_resolver: &dyn Fn(
        &str,
    )
        -> Option<module_resolution_lazy_stream::StreamResult<'a>>,
    visited_deps: &mut BTreeSet<FileKey>,
    include_values: bool,
    acc: &mut Vec<(FlowSmolStr, Kind)>,
) {
    match get_dep_and_next_resolver(mref.display()) {
        None => {}
        Some(module_resolution_lazy_stream::StreamResult {
            typed_parse,
            file_key,
            next,
        }) => {
            if visited_deps.contains(&file_key) {
                return;
            }
            visited_deps.insert(file_key.dupe());
            let dep_exports = typed_parse.exports_unsafe();
            entries_of_exports_helper(
                module_name,
                &*next,
                visited_deps,
                include_values,
                &dep_exports,
                acc,
            );
        }
    }
}

fn entries_of_exports<'a>(
    module_name: &str,
    get_dep_and_next_resolver: &dyn Fn(
        &str,
    )
        -> Option<module_resolution_lazy_stream::StreamResult<'a>>,
    exports: &Exports,
) -> Vec<(FlowSmolStr, Kind)> {
    let mut visited_deps = BTreeSet::new();
    let mut acc = Vec::new();
    entries_of_exports_helper(
        module_name,
        get_dep_and_next_resolver,
        &mut visited_deps,
        true,
        exports,
        &mut acc,
    );
    acc
}

// [add_exports] adds [exports] to [index].
// For default and namespace exports, [module_name] is used as the exported name
// (converted to a valid identifier firist).
fn add_exports<'a>(
    source: &Source,
    module_name: &str,
    get_dep_and_next_resolver: &dyn Fn(
        &str,
    )
        -> Option<module_resolution_lazy_stream::StreamResult<'a>>,
    exports: &Exports,
    index: &mut ExportIndex,
) {
    let names = entries_of_exports(module_name, get_dep_and_next_resolver, exports);
    for (name, kind) in names {
        export_index::add(&name, source.clone(), kind, index);
    }
}

fn add_imports(
    imports_list: &imports::Imports,
    resolved_requires: &ResolvedRequires,
    requires: &[FlowImportSpecifier],
    transaction: &Transaction,
    version: HeapVersion,
    index: &mut ExportIndex,
) {
    for import in imports_list.iter() {
        match &import.source {
            imports::Source::Global => {
                let name = &import.export;
                export_index::add(name, Source::Global, Kind::NamedType, index);
                export_index::add(name, Source::Global, Kind::Named, index);
            }
            imports::Source::UnresolvedSource(mref) => {
                let idx = requires.iter().position(|r| r == mref);
                let result = idx.and_then(|i| resolved_requires.get_resolved_modules().get(i));

                let kind_and_name = |module_name: &Userland| -> (Kind, FlowSmolStr) {
                    match &import.kind {
                        imports::Kind::Default => (Kind::Default, import.export.dupe()),
                        imports::Kind::Named => (Kind::Named, import.export.dupe()),
                        imports::Kind::Namespace => {
                            (Kind::Namespace, FlowSmolStr::new(module_name.display()))
                        }
                        imports::Kind::NamedType => (Kind::NamedType, import.export.dupe()),
                        imports::Kind::Unknown => panic!("Unknown Kind"),
                    }
                };

                match result {
                    Some(rm) => match rm.to_result() {
                        Ok(dependency) => {
                            let module_name = dependency.to_modulename();
                            let inferred = inferred_name_of_modulename(module_name.as_str());
                            let userland = Userland::from_smol_str(inferred);
                            let (kind, name) = kind_and_name(&userland);
                            match &module_name {
                                Modulename::Filename(fn_key) => {
                                    let file_key = Source::FileKey(fn_key.dupe());
                                    export_index::add(&name, file_key, kind, index);
                                }
                                Modulename::Haste(_) => {
                                    if let Some(file) = version.provider(transaction, &dependency) {
                                        let file_key = Source::FileKey(file);
                                        export_index::add(&name, file_key, kind, index);
                                    }
                                }
                            }
                        }
                        Err(Some(FlowImportSpecifier::Userland(u))) => {
                            let (kind, name) = kind_and_name(&u);
                            export_index::add(&name, Source::Builtin(u), kind, index);
                        }
                        Err(None) => {
                            let FlowImportSpecifier::Userland(u) = mref;
                            let (kind, name) = kind_and_name(u);
                            export_index::add(&name, Source::Builtin(u.dupe()), kind, index);
                        }
                    },
                    None => {}
                }
            }
        }
    }
}

// [add_exports_of_checked_file] extracts the
// exports of [file_key] from its [typed_parse] entry in shared memory. [haste_info]
// is used to fetch the module name from [file_key].
fn add_exports_of_checked_file(
    transaction: &Transaction,
    version: HeapVersion,
    file_key: &FileKey,
    typed_parse: &TypedParse,
    haste_info: Option<&flow_common_modulename::HasteModuleInfo>,
    index: &mut ExportIndex,
) {
    let source = Source::FileKey(file_key.dupe());
    let exports = typed_parse.exports_unsafe();
    let module_name = match haste_info {
        Some(info) => Modulename::Haste(info.clone()),
        None => Modulename::Filename(files::chop_flow_ext(file_key)),
    };
    let module_name_str = module_name.as_str();
    let get_dep_and_next_resolver = module_resolution_lazy_stream::get_dep_and_next_resolver(
        transaction,
        version,
        file_key.dupe(),
        typed_parse.dupe(),
    );
    add_exports(
        &source,
        module_name_str,
        &*get_dep_and_next_resolver,
        &exports,
        index,
    );
}

// Adds builtins to [index]. See [Exports.of_builtins] for how libdefs
// are converted as if they "export" things.
fn add_exports_of_builtins(lib_exports: &Exports, index: &mut ExportIndex) {
    for export in lib_exports.iter() {
        match export {
            Export::Module(FlowImportSpecifier::Userland(module_name), sub_exports) => {
                let source = Source::Builtin(module_name.dupe());
                let sub_exports = Exports::new(sub_exports.clone());
                add_exports(
                    &source,
                    module_name.display(),
                    &|_: &str| None,
                    &sub_exports,
                    index,
                );
            }
            Export::Named(name) => {
                export_index::add(name, Source::Global, Kind::Named, index);
            }
            Export::NamedType(name) => {
                export_index::add(name, Source::Global, Kind::NamedType, index);
            }
            Export::DefaultType(_) => {}
            Export::Default(_) => {}
            Export::ReExportModule(_) => {}
            Export::ReExportModuleTypes(_) => {}
        }
    }
}

// [index_file] reads the exports of [file_key] from
// shared memory and adds all of the current exports to [new_available_exports], and all of the
// previous exports to [old_available_exports].
fn index_file(
    transaction: &Transaction,
    file_key: &FileKey,
    new_available_exports: &mut ExportIndex,
    old_available_exports: &mut ExportIndex,
    imports_to_add: &mut ExportIndex,
    imports_to_remove: &mut ExportIndex,
) {
    if let flow_parser::file_key::FileKeyInner::ResourceFile(_) = file_key.inner() {
        return;
    }
    if file_key
        .as_str()
        .starts_with(flow_parser::file_key::FLOWLIB_MARKER)
    {
        return;
    }

    if let Some(old_parse) = transaction.get_typed_parse_committed(file_key) {
        let old_imports = old_parse.imports_unsafe();
        let old_haste_info = transaction.get_haste_info_committed(file_key);
        let old_resolved_requires = old_parse.resolved_requires_unsafe();
        let old_requires = old_parse.requires();
        add_exports_of_checked_file(
            transaction,
            HeapVersion::Committed,
            file_key,
            &old_parse,
            old_haste_info.as_ref(),
            old_available_exports,
        );
        add_imports(
            &old_imports,
            &old_resolved_requires,
            &old_requires,
            transaction,
            HeapVersion::Committed,
            imports_to_remove,
        );
    }

    if let Some(new_parse) = transaction.get_typed_parse(file_key) {
        let new_imports = new_parse.imports_unsafe();
        let new_haste_info = transaction.get_haste_info(file_key);
        let new_resolved_requires = new_parse.resolved_requires_unsafe();
        let new_requires = new_parse.requires();
        add_exports_of_checked_file(
            transaction,
            HeapVersion::Latest,
            file_key,
            &new_parse,
            new_haste_info.as_ref(),
            new_available_exports,
        );
        add_imports(
            &new_imports,
            &new_resolved_requires,
            &new_requires,
            transaction,
            HeapVersion::Latest,
            imports_to_add,
        );
    }
}

fn has_export_star(transaction: &Transaction, file_key: &FileKey) -> bool {
    transaction.get_typed_parse(file_key).is_some_and(|parse| {
        parse.exports_unsafe().iter().any(|export| {
            matches!(
                export,
                Export::ReExportModule(_) | Export::ReExportModuleTypes(_)
            )
        })
    })
}

// Indexes all of the files in [parsed] and returns two [ExportIndex]es: the first is
// all of the exports to add to the final index, and the second are to be removed.
// The latter is important because exports are indexed by the export name, not the
// filename; it would be expensive to walk the entire export index to check each exported
// name to see if a changed file used to export it. Instead, we re-index the previous
// version of the file to know what to remove. The files in [export_star_only] are indexed
// only if they have an `export *`.
pub fn index(
    pool: &ThreadPool,
    transaction: &Arc<Transaction>,
    parsed: &BTreeSet<FileKey>,
    export_star_only: &FlowOrdSet<FileKey>,
) -> (ExportIndex, ExportIndex, ExportIndex, ExportIndex) {
    let parsed: Vec<_> = parsed
        .iter()
        .map(|file| (file.dupe(), false))
        .chain(
            export_star_only
                .iter()
                .filter(|file| !parsed.contains(*file))
                .map(|file| (file.dupe(), true)),
        )
        .collect();
    let total_count = parsed.len() as i32;

    let transaction = transaction.dupe();
    let job = move |files: Vec<(FileKey, bool)>| {
        let mut new_available_exports = export_index::empty();
        let mut old_available_exports = export_index::empty();
        let mut imports_to_add = export_index::empty();
        let mut imports_to_remove = export_index::empty();
        for (file_key, export_star_only) in &files {
            if *export_star_only && !has_export_star(&transaction, file_key) {
                continue;
            }
            index_file(
                &transaction,
                file_key,
                &mut new_available_exports,
                &mut old_available_exports,
                &mut imports_to_add,
                &mut imports_to_remove,
            );
        }
        let count = files.len() as i32;
        (
            new_available_exports,
            old_available_exports,
            imports_to_add,
            imports_to_remove,
            count,
        )
    };

    flow_hh_logger::info!("Indexing files: creating index...");
    monitor_rpc::status_update(server_status::Event::IndexingProgress(
        server_status::Progress {
            finished: 0,
            total: Some(total_count),
        },
    ));

    // each job returns `ExportIndex`es. we cons them onto lists and merge them all
    // afterwards because the merge function blocks talking to workers so it needs to
    // be as fast as possible in order to keep the workers busy. [Export_index.merge]
    // was found to be slow enough for this to matter. Using a large max_size reduces
    // the number of batches (and thus merge_all work) while still providing enough
    // batches for good load balancing across workers.
    let next = map_reduce::make_next(
        pool.num_workers(),
        None::<fn(i32, i32, i32)>,
        Some(16000),
        parsed,
    );
    let (new_available_exports, old_available_exports, imports_to_add, imports_to_remove, _count) =
        map_reduce::call(
            pool,
            next,
            move |acc: &mut (
                Vec<ExportIndex>,
                Vec<ExportIndex>,
                Vec<ExportIndex>,
                Vec<ExportIndex>,
                i32,
            ),
                  files| {
                let (
                    new_available_exports,
                    old_available_exports,
                    imports_to_add,
                    imports_to_remove,
                    count,
                ) = job(files);
                acc.0.push(new_available_exports);
                acc.1.push(old_available_exports);
                acc.2.push(imports_to_add);
                acc.3.push(imports_to_remove);
                acc.4 += count;
            },
            |acc,
             (
                mut new_available_exports,
                mut old_available_exports,
                mut imports_to_add,
                mut imports_to_remove,
                count,
            )| {
                let (
                    new_available_exports_acc,
                    old_available_exports_acc,
                    imports_to_add_acc,
                    imports_to_remove_acc,
                    finished,
                ) = acc;
                *finished += count;
                monitor_rpc::status_update(server_status::Event::IndexingProgress(
                    server_status::Progress {
                        finished: *finished,
                        total: Some(total_count),
                    },
                ));
                new_available_exports_acc.append(&mut new_available_exports);
                old_available_exports_acc.append(&mut old_available_exports);
                imports_to_add_acc.append(&mut imports_to_add);
                imports_to_remove_acc.append(&mut imports_to_remove);
            },
        );

    flow_hh_logger::info!("Indexing files: indexing post-process...");
    monitor_rpc::status_update(server_status::Event::IndexingPostProcess);

    let new_available_exports = export_index::merge_all(new_available_exports);
    let old_available_exports = export_index::merge_all(old_available_exports);
    let imports_to_add = export_index::merge_all(imports_to_add);
    let imports_to_remove = export_index::merge_all(imports_to_remove);

    (
        new_available_exports,
        old_available_exports,
        imports_to_add,
        imports_to_remove,
    )
}

// Initializes an [ExportSearch] with the exports of all of the [parsed] files
// as well as the builtin libdefs.
pub fn init(
    pool: &ThreadPool,
    transaction: &Arc<Transaction>,
    libs: &Exports,
    parsed: &BTreeSet<FileKey>,
) -> ExportSearch {
    let (new_available_exports, _old_available_exports, imports_to_add, _imports_to_remove) =
        index(pool, transaction, parsed, &FlowOrdSet::new());
    flow_hh_logger::info!("Indexing files: adding exports of builtins...");
    let mut exports_to_add = new_available_exports;
    add_exports_of_builtins(libs, &mut exports_to_add);
    flow_hh_logger::info!("Indexing files: merging exports-imports...");
    let final_export_index = export_index::merge_export_import(&imports_to_add, &exports_to_add);
    flow_hh_logger::info!("Indexing files: initing...");
    let search = export_search::init(final_export_index);
    monitor_rpc::status_update(server_status::Event::IndexingEnd);
    search
}

// [update] updates the exports for all of the [dirty_files], and for the files in
// [export_star_only] that have an `export *`, in the [previous] [ExportSearch].
pub fn update(
    pool: &ThreadPool,
    transaction: &Arc<Transaction>,
    dirty_files: &BTreeSet<FileKey>,
    export_star_only: &FlowOrdSet<FileKey>,
    previous: &ExportSearch,
) -> ExportSearch {
    let (new_available_exports, old_available_exports, imports_to_add, imports_to_remove) =
        index(pool, transaction, dirty_files, export_star_only);
    let removed = export_index::merge(&old_available_exports, &imports_to_remove);
    let result = export_search::update(&removed, &new_available_exports, &imports_to_add, previous);
    monitor_rpc::status_update(server_status::Event::IndexingEnd);
    result
}

pub mod for_test {
    use flow_data_structure_wrapper::smol_str::FlowSmolStr;

    pub fn inferred_name_of_modulename(module_name: &str) -> FlowSmolStr {
        super::inferred_name_of_modulename(module_name)
    }
}
