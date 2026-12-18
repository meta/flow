/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::cell::LazyCell;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use dupe::Dupe;
use flow_aloc::ALoc;
use flow_aloc::ALocTable;
use flow_aloc::LazyALocTable;
use flow_aloc::aloc_representation_do_not_use;
use flow_check_cache::CheckCache;
use flow_common::docblock::Docblock;
use flow_common::files;
use flow_common::flow_import_specifier::FlowImportSpecifier;
use flow_common::flow_import_specifier::Userland;
use flow_common::options::Options;
use flow_common::reason;
use flow_data_structure_wrapper::ord_map::FlowOrdMap;
use flow_data_structure_wrapper::smol_str::FlowSmolStr;
use flow_heap::parse::TypedParse;
use flow_heap::parsing_heaps::Transaction;
use flow_heap::resolved_requires::Dependency;
use flow_heap::resolved_requires::ResolvedModule;
use flow_parser::ast;
use flow_parser::dts_file_kind::DtsFileKind;
use flow_parser::file_key::FileKey;
use flow_parser::file_key::FileKeyInner;
use flow_parser::loc::LOC_NONE;
use flow_parser::loc::Loc;
use flow_parser_utils::file_sig::FileSig;
use flow_type_sig::compact_table::Index;
use flow_type_sig::compact_table::Table;
use flow_type_sig::packed_type_sig::Module as PackedTypeSigModule;
use flow_type_sig::signature_error::TolerableError;
use flow_type_sig::type_sig_options::TypeSigOptions;
use flow_type_sig::type_sig_pack as Pack;
use flow_typing::merge::mk_builtins;
use flow_typing::type_inference;
use flow_typing_context::ArenaId;
use flow_typing_context::ComponentId;
use flow_typing_context::Context;
use flow_typing_context::ContextArena;
use flow_typing_context::ContextId;
use flow_typing_context::ContextStore;
use flow_typing_context::Cx;
use flow_typing_context::LazyType;
use flow_typing_context::LocalDefEntry;
use flow_typing_context::MasterContext;
use flow_typing_context::Metadata;
use flow_typing_context::MkBuiltins;
use flow_typing_context::ModuleTypeThunk;
use flow_typing_context::RemoteRefEntry;
use flow_typing_context::ResolveRequire;
use flow_typing_context::ResolvedRequire;
use flow_typing_context::SigFile;
use flow_typing_context::SigFileId;
use flow_typing_context::docblock_overrides;
use flow_typing_context::mk_context_metadata;
use flow_typing_type::type_;
use flow_typing_type::type_::ModuleType;
use flow_typing_type::type_::Type;
use flow_typing_utils::type_sig_merge;
use flow_typing_utils::type_sig_merge::Exports;

/// Makes the context of a file in the arena of the given store with the first id. Its dependencies
/// are made in the dependency arena with the second id, which the store has to contain as well.
pub type MakeCx = Box<
    dyn for<'cx> FnMut(
        ContextStore<'cx>,
        ArenaId,
        ArenaId,
        FileKey,
        Vec<(FlowImportSpecifier, ResolvedModule)>,
        Arc<ast::Program<Loc, Loc>>,
        Arc<Docblock>,
        LazyALocTable,
    ) -> Context<'cx>,
>;

pub struct CheckFileAndCompEnv {
    pub make_cx: MakeCx,
    pub check_file: Box<
        dyn FnMut(
            &mut Context<'_>,
            &FileKey,
            &TypeSigOptions,
            Arc<FileSig>,
            &Metadata,
            &[flow_parser::ast::Comment<Loc>],
            &ast::Program<Loc, Loc>,
            &ast::Program<ALoc, ALoc>,
            Option<Arc<PackedTypeSigModule<Loc>>>,
        ) -> Result<
            ast::Program<ALoc, (ALoc, Type)>,
            flow_utils_concurrency::job_error::JobError,
        >,
    >,
    pub compute_env: Box<
        dyn FnMut(
            &mut Context<'_>,
            &TypeSigOptions,
            &ast::Program<Loc, Loc>,
            &ast::Program<ALoc, ALoc>,
            &FileSig,
        ) -> Result<(), flow_utils_concurrency::job_error::JobError>,
    >,
    pub check_tsrs_accs: Box<
        dyn FnMut(
            &FileKey,
            &Metadata,
            &[flow_parser::ast::Comment<Loc>],
            &ast::Program<Loc, Loc>,
            &[TolerableError<Loc>],
            LazyALocTable,
        ) -> (
            flow_typing_errors::flow_error::ErrorSet,
            flow_typing_errors::flow_error::ErrorSet,
            flow_typing_errors::error_suppressions::ErrorSuppressions,
        ),
    >,
}

fn typed_builtin_module_opt(
    cx: &mut Context<'_>,
    builtin_module_name: &Userland,
) -> Option<ModuleTypeThunk> {
    let (_reason, module) = cx.builtin_module_opt(builtin_module_name)?;
    Some(Rc::new(move |_cx: &mut Context<'_>| Ok(module.dupe())))
}

/// The module `file` with the TypeScript `declare module` blocks that augment it merged in, which
/// the builtins hold when blocks augment it.
fn typed_augmented_module_opt(cx: &mut Context<'_>, file: &FileKey) -> Option<ModuleTypeThunk> {
    let builtins = cx.builtins();
    let (_reason, module) = builtins.read_augmented_module_opt(cx, file)?;
    Some(Rc::new(move |_cx: &mut Context<'_>| Ok(module.dupe())))
}

fn unknown_module_t(cx: &mut Context<'_>, module_name: &FlowImportSpecifier) -> ResolvedRequire {
    match module_name {
        FlowImportSpecifier::Userland(user_land_module_name) => {
            match typed_builtin_module_opt(cx, user_land_module_name) {
                Some(typed) => ResolvedRequire::TypedModule(typed, None),
                None => ResolvedRequire::MissingModule,
            }
        }
    }
}

fn unchecked_module_t(
    cx: &mut Context<'_>,
    file_key: &FileKey,
    mref: &FlowImportSpecifier,
) -> ResolvedRequire {
    let loc = ALoc::of_loc(Loc {
        source: Some(file_key.dupe()),
        ..LOC_NONE
    });
    match mref {
        FlowImportSpecifier::Userland(user_land_module_name) => {
            match typed_builtin_module_opt(cx, user_land_module_name) {
                Some(typed) => ResolvedRequire::TypedModule(typed, Some(file_key.dupe())),
                None => ResolvedRequire::UncheckedModule(loc),
            }
        }
    }
}

/// The dependency arena `id` of the store of `cx`, the context of a file that imports dependencies.
fn dependency_arena<'s>(cx: &'s mut Context<'_>, id: ArenaId) -> &'s mut ContextArena {
    cx.store_mut()
        .arena_mut(id)
        .expect("a context that imports a dependency belongs to a store of the dependency arena")
}

fn get_lint_severities(
    metadata: &Metadata,
    options: &Options,
) -> flow_lint_settings::lint_settings::LintSettings<flow_lint_settings::severity::Severity> {
    let lint_severities = options.lint_severities.clone();
    let strict_mode = &options.strict_mode;
    flow_typing::merge::get_lint_severities(metadata, strict_mode, lint_severities)
}

/// This function is designed to be applied up to the unit argument and returns a
/// function which can be called repeatedly. The returned function closes over an
/// environment which defines caches that can be re-used when checking multiple
/// files.
///
/// The returned functions read the builtins of `cache`, so they can only be used with stores of
/// `cache`, until its builtins are cleared.
pub fn mk_check_file(
    transaction: Arc<Transaction>,
    options: Arc<Options>,
    all_unordered_libs: Arc<BTreeSet<FlowSmolStr>>,
    master_cx: &MasterContext,
    cache: &mut CheckCache,
    shared_tsrs: Option<Arc<crate::tsrs_check::SharedTsrsState>>,
) -> CheckFileAndCompEnv {
    let base_metadata = mk_context_metadata(&options, master_cx.global_libdefs());
    let has_module_name_mappers = !options.module_name_mappers.is_empty();
    let has_source_refs = options.ts_augmentation_support.global_enabled()
        && master_cx
            .builtins_group()
            .is_some_and(|g| !g.builtins.module_ref_sources.is_empty());

    let mk_builtins_fn = cache.builtins(|arena| {
        let source_resolver = has_source_refs.then(|| {
            let builtins_arena_id = arena.id();
            let tx = transaction.dupe();
            let libs = all_unordered_libs.dupe();
            let md = base_metadata.clone();
            Rc::new(
                move |cx: &mut Context<'_>,
                      source_file: &FileKey,
                      mref: &Userland,
                      mk_b: &MkBuiltins| {
                    let Some(parse) = tx.get_typed_parse(source_file) else {
                        return ResolvedRequire::MissingModule;
                    };
                    let spec = FlowImportSpecifier::Userland(mref.dupe());
                    let Some(resolved) = parse
                        .requires()
                        .iter()
                        .zip(
                            parse
                                .resolved_requires_unsafe()
                                .get_resolved_modules()
                                .iter(),
                        )
                        .find_map(|(r, m)| (r == &spec).then(|| m.to_result()))
                    else {
                        return ResolvedRequire::MissingModule;
                    };
                    dep_module_t(
                        cx,
                        &spec,
                        resolved,
                        &tx,
                        &libs,
                        &md,
                        mk_b,
                        builtins_arena_id,
                        has_module_name_mappers,
                    )
                },
            ) as flow_typing_utils::type_sig_merge::BuiltinSourceRequireResolver
        });
        mk_builtins(&base_metadata, master_cx, arena, source_resolver)
    });

    /// Create a type representing the exports of a dependency. For checked
    /// dependencies, we will create a "sig tvar" with a lazy thunk that evaluates
    /// to a ModuleT type.
    fn dep_module_t(
        cx: &mut Context<'_>,
        mref: &FlowImportSpecifier,
        resolved_module: Result<Dependency, Option<FlowImportSpecifier>>,
        transaction: &Arc<Transaction>,
        all_unordered_libs: &Arc<BTreeSet<FlowSmolStr>>,
        base_metadata: &Metadata,
        mk_builtins_fn: &MkBuiltins,
        dependencies: ArenaId,
        has_module_name_mappers: bool,
    ) -> ResolvedRequire {
        match resolved_module {
            Err(mapped_name) => {
                let m = mapped_name.as_ref().unwrap_or(mref);
                unknown_module_t(cx, m)
            }
            Ok(m) => match transaction.get_provider(&m) {
                None => {
                    let modulename = m.to_modulename();
                    unknown_module_t(
                        cx,
                        &FlowImportSpecifier::userland(FlowSmolStr::from(modulename.as_str())),
                    )
                }
                // A global libdef (a `[libs]` file) resolves like any other file,
                // but it is not a module: report a dedicated "not a module" error
                // at the import site instead of merging it.
                Some(dep_file_key)
                    if files::is_lib_file(all_unordered_libs, &dep_file_key)
                        || transaction.get_dts_file_kind(&dep_file_key)
                            == Some(DtsFileKind::GlobalLibdef) =>
                {
                    ResolvedRequire::GlobalLibdefModule(dep_file_key)
                }
                Some(dep_file_key) => match dep_file_key.inner() {
                    FileKeyInner::ResourceFile(_) => {
                        let builtin_typed = match mref {
                            FlowImportSpecifier::Userland(user_land_module_name) => {
                                typed_builtin_module_opt(cx, user_land_module_name).or_else(|| {
                                    if has_module_name_mappers {
                                        let abs_spec = Userland::from_smol_str(FlowSmolStr::from(
                                            dep_file_key.to_absolute(),
                                        ));
                                        typed_builtin_module_opt(cx, &abs_spec)
                                    } else {
                                        None
                                    }
                                })
                            }
                        };
                        match builtin_typed {
                            Some(typed) => {
                                ResolvedRequire::TypedModule(typed, Some(dep_file_key.dupe()))
                            }
                            None => {
                                let (reason, lazy_module) = type_sig_merge::merge_resource_module_t(
                                    cx,
                                    dep_file_key.dupe(),
                                    &dep_file_key.to_absolute(),
                                );
                                let thunk = type_sig_merge::force_module_type_thunk(
                                    cx.id(),
                                    type_::constraint::forcing_state::ModuleTypeForcingState::of_lazy_module(
                                        reason,
                                        lazy_module,
                                    ),
                                );
                                ResolvedRequire::TypedModule(thunk, Some(dep_file_key.dupe()))
                            }
                        }
                    }
                    // Like TypeScript, every file sees the module with the blocks that augment it
                    // merged in.
                    _ if cx.ts_augmentation_support().module_enabled()
                        && let Some(typed) = typed_augmented_module_opt(cx, &dep_file_key) =>
                    {
                        ResolvedRequire::TypedModule(typed, Some(dep_file_key.dupe()))
                    }
                    _ => match transaction.get_typed_parse(&dep_file_key) {
                        Some(parse) => ResolvedRequire::TypedModule(
                            sig_module_t(
                                &dep_file_key,
                                parse,
                                transaction,
                                all_unordered_libs,
                                base_metadata,
                                mk_builtins_fn,
                                dependencies,
                                has_module_name_mappers,
                            ),
                            Some(dep_file_key.dupe()),
                        ),
                        None => unchecked_module_t(cx, &dep_file_key, mref),
                    },
                },
            },
        }
    }

    fn sig_module_t(
        file_key: &FileKey,
        parse: TypedParse,
        transaction: &Arc<Transaction>,
        all_unordered_libs: &Arc<BTreeSet<FlowSmolStr>>,
        base_metadata: &Metadata,
        mk_builtins_fn: &MkBuiltins,
        dependencies: ArenaId,
        has_module_name_mappers: bool,
    ) -> ModuleTypeThunk {
        let file_key = file_key.dupe();
        let transaction = transaction.dupe();
        let all_unordered_libs = all_unordered_libs.dupe();
        let base_metadata = base_metadata.clone();
        let mk_builtins_fn = mk_builtins_fn.dupe();
        Rc::new(move |cx: &mut Context<'_>| {
            cx.add_reachable_dep(file_key.dupe());
            let (dep_cx, file) = match dependency_arena(cx, dependencies).dependency(&file_key) {
                Some(dependency) => dependency,
                None => {
                    let ccx = dependency_arena(cx, dependencies).dependency_component();
                    let dependency = dep_file(
                        cx,
                        dependencies,
                        ccx,
                        &file_key,
                        parse.dupe(),
                        &transaction,
                        &all_unordered_libs,
                        &base_metadata,
                        &mk_builtins_fn,
                        has_module_name_mappers,
                    );
                    dependency_arena(cx, dependencies).add_dependency(file_key.dupe(), dependency);
                    dependency
                }
            };
            let exports = cx.sig_file(file).exports.dupe();
            exports(&mut cx.switch_to(dep_cx))
        })
    }

    /// Create a Type_sig_merge.file record for a dependency, which we use to
    /// convert signatures into types. This function reads the signature for a file
    /// from shared memory and creates thunks (either lazy tvars or lazy types)
    /// that resolve to types. The context of the dependency and its signature file are made in
    /// the dependency arena, which the store of `cx`, the importing context, contains.
    fn dep_file(
        cx: &mut Context<'_>,
        dependencies: ArenaId,
        ccx: ComponentId,
        file_key: &FileKey,
        parse: TypedParse,
        transaction: &Arc<Transaction>,
        all_unordered_libs: &Arc<BTreeSet<FlowSmolStr>>,
        base_metadata: &Metadata,
        mk_builtins_fn: &MkBuiltins,
        has_module_name_mappers: bool,
    ) -> (ContextId, SigFileId) {
        let source = Some(file_key.dupe());

        let aloc_table = {
            let file_key = file_key.dupe();
            let packed_aloc_table = parse.aloc_table_unsafe(&file_key);
            Rc::new(LazyCell::new(Box::new(move || {
                Rc::new(ALocTable::unpack(file_key.dupe(), &packed_aloc_table))
            })
                as Box<dyn FnOnce() -> Rc<ALocTable>>))
        };

        let aloc = {
            let source = source.dupe();
            move |i: &Index<Loc>| -> ALoc {
                aloc_representation_do_not_use::make_keyed(source.dupe(), i.as_usize() as u32)
            }
        };
        let aloc = Rc::new(aloc);

        let type_sig = parse.type_sig_unsafe(file_key);

        let resolved_requires_data = parse.resolved_requires_unsafe();
        let requires = parse.requires();

        let resolved_requires: Rc<
            BTreeMap<FlowImportSpecifier, Rc<flow_lazy::Lazy<Cx, ResolvedRequire>>>,
        > = Rc::new(
            requires
                .iter()
                .zip(resolved_requires_data.get_resolved_modules().iter())
                .map(|(mref, m)| {
                    let key = mref.dupe();
                    let mref = mref.dupe();
                    let m = m.to_result();
                    let transaction = transaction.dupe();
                    let base_metadata = base_metadata.clone();
                    let mk_builtins_fn = mk_builtins_fn.dupe();
                    let all_unordered_libs = all_unordered_libs.dupe();
                    let resolved: Rc<flow_lazy::Lazy<Cx, ResolvedRequire>> =
                        Rc::new(flow_lazy::Lazy::new(move |cx: &mut Context<'_>| {
                            dep_module_t(
                                cx,
                                &mref,
                                m,
                                &transaction,
                                &all_unordered_libs,
                                &base_metadata,
                                &mk_builtins_fn,
                                dependencies,
                                has_module_name_mappers,
                            )
                        }));
                    (key, resolved)
                })
                .collect(),
        );

        let cx_id = {
            let docblock = parse.docblock_value_unsafe(file_key);
            let mut metadata = docblock_overrides(&docblock, file_key, base_metadata.clone());
            metadata.overridable.is_ts_global_augmentation =
                transaction.has_ts_global_augmentation(file_key);
            let resolved_requires = resolved_requires.dupe();
            let resolve_require: ResolveRequire =
                Rc::new(move |cx: &mut Context<'_>, mref: &FlowImportSpecifier| {
                    let lazy_val = resolved_requires.get(mref).unwrap_or_else(|| {
                        panic!(
                            "dep_file resolve_require: module reference not found: {:?}",
                            mref
                        )
                    });
                    lazy_val.get_forced(cx).dupe()
                });
            let budget = cx.budget();
            dependency_arena(cx, dependencies).add_context(
                ccx,
                metadata,
                file_key.dupe(),
                all_unordered_libs.dupe(),
                aloc_table,
                resolve_require,
                mk_builtins_fn.dupe(),
                budget,
            )
        };

        let dependencies_table = type_sig.module_refs.map(|mref| {
            let local_mref = mref.clone_unshared();
            let resolved = resolved_requires
                .get(&FlowImportSpecifier::Userland(local_mref.dupe()))
                .expect("module ref from type_sig should exist in resolved_requires")
                .dupe();
            (local_mref, resolved)
        });

        let file_loc = ALoc::of_loc(Loc {
            source: Some(file_key.dupe()),
            ..LOC_NONE
        });
        let reason = reason::mk_reason(None, file_loc);

        let file_id = dependency_arena(cx, dependencies).add_sig_file(|file_id| {
            let reason_for_forcing = reason.dupe();
            let aloc_for_exports = aloc.dupe();
            let module_name = FlowSmolStr::new(file_key.as_str());
            let type_sig = Rc::new(type_sig);
            let type_sig_for_exports = type_sig.dupe();
            let lazy_module: Rc<
                flow_lazy::Lazy<
                    Cx,
                    Result<ModuleType, flow_utils_concurrency::job_error::JobError>,
                >,
            > = Rc::new(flow_lazy::Lazy::new(move |src_cx: &mut Context<'_>| {
                let type_export = |idx: usize| -> type_sig_merge::LazyExport {
                    let ts = type_sig_for_exports.dupe();
                    let aloc = aloc_for_exports.dupe();
                    Rc::new(flow_lazy::Lazy::new(move |cx: &mut Context<'_>| {
                        let te = match &ts.module_kind {
                            Pack::ModuleKind::CJSModule { type_exports, .. }
                            | Pack::ModuleKind::ESModule { type_exports, .. } => {
                                type_exports[idx].map(&|i| (*aloc)(i))
                            }
                        };
                        type_sig_merge::merge_type_export(cx, &cx.sig_file(file_id), &te)
                    }))
                };
                let cjs_exports_fn = || -> type_sig_merge::LazyCjsExport {
                    let ts = type_sig_for_exports.dupe();
                    let aloc = aloc_for_exports.dupe();
                    Rc::new(flow_lazy::Lazy::new(move |cx: &mut Context<'_>| {
                        let packed = match &ts.module_kind {
                            Pack::ModuleKind::CJSModule {
                                exports: Some(packed),
                                ..
                            } => packed.map(&|i| (*aloc)(i)),
                            _ => {
                                unreachable!("cjs_exports_fn only constructed for CJS Some exports")
                            }
                        };
                        type_sig_merge::merge_cjs_export_t(cx, &cx.sig_file(file_id), &packed)
                    }))
                };
                let es_export = |idx: usize| -> type_sig_merge::LazyExport {
                    let ts = type_sig_for_exports.dupe();
                    let aloc = aloc_for_exports.dupe();
                    Rc::new(flow_lazy::Lazy::new(move |cx: &mut Context<'_>| {
                        let export = match &ts.module_kind {
                            Pack::ModuleKind::ESModule { exports, .. } => {
                                exports[idx].map(&|i| (*aloc)(i))
                            }
                            _ => unreachable!("es_export only constructed for ES modules"),
                        };
                        type_sig_merge::merge_export(cx, &cx.sig_file(file_id), &export)
                    }))
                };
                let exports_info = match &type_sig_for_exports.module_kind {
                    Pack::ModuleKind::CJSModule {
                        type_exports: type_exports_arr,
                        exports: exports_opt,
                        info,
                    } => {
                        let Pack::CJSModuleInfo {
                            type_export_keys,
                            type_stars,
                            strict,
                            platform_availability_set,
                            strictness_kind,
                        } = info.map(&|i| (*aloc_for_exports)(i));

                        assert_eq!(
                            type_export_keys.len(),
                            type_exports_arr.len(),
                            "type_export_keys and type_exports length mismatch"
                        );
                        let type_exports: BTreeMap<FlowSmolStr, type_sig_merge::LazyExport> =
                            type_export_keys
                                .into_iter()
                                .enumerate()
                                .map(|(idx, name)| (name, type_export(idx)))
                                .collect();

                        let exports: Option<type_sig_merge::LazyCjsExport> =
                            exports_opt.as_ref().map(|_| cjs_exports_fn());

                        Exports::CJSExports {
                            type_exports,
                            exports,
                            type_stars,
                            strict,
                            platform_availability_set,
                            strictness_kind,
                            is_ambient_module: false,
                            module_name: module_name.dupe(),
                        }
                    }
                    Pack::ModuleKind::ESModule {
                        type_exports: type_exports_arr,
                        exports: exports_arr,
                        ts_pending: ts_pending_arr,
                        info,
                    } => {
                        let Pack::ESModuleInfo {
                            type_export_keys,
                            type_stars,
                            export_keys,
                            stars,
                            ts_pending_keys,
                            strict,
                            platform_availability_set,
                            strictness_kind,
                        } = info.map(&|i| (*aloc_for_exports)(i));

                        assert_eq!(
                            type_export_keys.len(),
                            type_exports_arr.len(),
                            "type_export_keys and type_exports length mismatch"
                        );
                        let type_exports: BTreeMap<FlowSmolStr, type_sig_merge::LazyExport> =
                            type_export_keys
                                .into_iter()
                                .enumerate()
                                .map(|(idx, name)| (name, type_export(idx)))
                                .collect();

                        assert_eq!(
                            export_keys.len(),
                            exports_arr.len(),
                            "export_keys and exports length mismatch"
                        );
                        let exports: BTreeMap<FlowSmolStr, type_sig_merge::LazyExport> =
                            export_keys
                                .into_iter()
                                .enumerate()
                                .map(|(idx, name)| (name, es_export(idx)))
                                .collect();

                        assert_eq!(
                            ts_pending_keys.len(),
                            ts_pending_arr.len(),
                            "ts_pending_keys and ts_pending_arr length mismatch"
                        );
                        let ts_pending: Vec<(
                            FlowSmolStr,
                            type_sig_merge::LazyTsPendingClassified,
                        )> = ts_pending_keys
                            .into_iter()
                            .enumerate()
                            .map(|(idx, name)| {
                                let ts = type_sig_for_exports.dupe();
                                let aloc = aloc_for_exports.dupe();
                                let classified: type_sig_merge::LazyTsPendingClassified =
                                    Rc::new(flow_lazy::Lazy::new(move |cx: &mut Context<'_>| {
                                        let pending = match &ts.module_kind {
                                            Pack::ModuleKind::ESModule { ts_pending, .. } => {
                                                ts_pending[idx].map(&|i| (*aloc)(i))
                                            }
                                            _ => unreachable!(
                                                "ts_pending only constructed for ES modules"
                                            ),
                                        };
                                        type_sig_merge::classify_ts_pending_export(
                                            cx,
                                            &cx.sig_file(file_id),
                                            &pending,
                                            strictness_kind,
                                        )
                                    }));
                                (name, classified)
                            })
                            .collect();

                        Exports::ESExports {
                            type_exports,
                            exports,
                            ts_pending,
                            type_stars,
                            stars,
                            strict,
                            platform_availability_set,
                            strictness_kind,
                            is_ambient_module: false,
                            module_name: module_name.dupe(),
                        }
                    }
                };
                let module_type_lazy = type_sig_merge::merge_exports(
                    src_cx,
                    &src_cx.sig_file(file_id),
                    reason,
                    exports_info,
                );
                match module_type_lazy.get_forced(src_cx) {
                    Ok(m) => Ok(m.dupe()),
                    Err(e) => Err(e.dupe()),
                }
            }));
            let s = type_::constraint::forcing_state::ModuleTypeForcingState::of_lazy_module(
                reason_for_forcing,
                lazy_module,
            );
            let exports = type_sig_merge::force_module_type_thunk(cx_id, s);

            let local_defs = Table::init(type_sig.local_defs.len(), |i| {
                let aloc = aloc.dupe();
                let ts = type_sig.dupe();
                let entry: Rc<flow_lazy::Lazy<Cx, LocalDefEntry>> =
                    Rc::new(flow_lazy::Lazy::new(move |_cx: &mut Context<'_>| {
                        let def = ts.local_defs.get(Index::<()>::new(i));
                        let def = Rc::new(def.map(
                            &mut (),
                            |_, loc: &Index<Loc>| (*aloc)(loc),
                            |_, t: &Pack::Packed<Index<Loc>>| t.map(&|i| (*aloc)(i)),
                        ));
                        let loc = def.id_loc();
                        let name = def.name().dupe();
                        let reason = type_sig_merge::def_reason(&def);
                        let type_ = move |const_decl: bool,
                                          cx: &mut Context<'_>,
                                          reason: reason::Reason,
                                          def: Rc<Pack::PackedDef<ALoc>>|
                              -> Type {
                            let reason_for_tvar = reason.dupe();
                            let resolved: LazyType =
                                Rc::new(flow_lazy::Lazy::new(move |cx: &mut Context<'_>| {
                                    type_sig_merge::merge_def(
                                        cx,
                                        &cx.sig_file(file_id),
                                        reason,
                                        &def,
                                        const_decl,
                                    )
                                }));
                            type_sig_merge::mk_sig_tvar(cx, reason_for_tvar, resolved)
                        };
                        let reason2 = reason.dupe();
                        let def2 = def.dupe();
                        let general: LazyType =
                            Rc::new(flow_lazy::Lazy::new(move |cx: &mut Context<'_>| {
                                type_(false, cx, reason, def)
                            }));
                        let const_: LazyType =
                            Rc::new(flow_lazy::Lazy::new(move |cx: &mut Context<'_>| {
                                type_(true, cx, reason2, def2)
                            }));
                        (loc, name, general, const_)
                    }));
                entry
            });

            let remote_refs = Table::init(type_sig.remote_refs.len(), |i| {
                let aloc = aloc.dupe();
                let ts = type_sig.dupe();
                let entry: Rc<flow_lazy::Lazy<Cx, RemoteRefEntry>> =
                    Rc::new(flow_lazy::Lazy::new(move |cx: &mut Context<'_>| {
                        let rref = ts.remote_refs.get(Index::<()>::new(i));
                        let remote_ref = rref.map(&|i| (*aloc)(i));
                        let loc = remote_ref.loc().dupe();
                        let name = remote_ref.name().dupe();
                        let reason = type_sig_merge::remote_ref_reason(&remote_ref);
                        let reason2 = reason.dupe();
                        let remote_ref2 = remote_ref.clone();
                        let resolved: LazyType =
                            Rc::new(flow_lazy::Lazy::new(move |cx: &mut Context<'_>| {
                                type_sig_merge::merge_remote_ref(
                                    cx,
                                    &cx.sig_file(file_id),
                                    reason2,
                                    &remote_ref2,
                                )
                            }));
                        let t = type_sig_merge::mk_sig_tvar(cx, reason.dupe(), resolved);
                        let reason2 = reason.dupe();
                        let remote_ref2 = remote_ref.clone();
                        let resolved_for_extends: LazyType =
                            Rc::new(flow_lazy::Lazy::new(move |cx: &mut Context<'_>| {
                                type_sig_merge::merge_remote_ref_for_extends(
                                    cx,
                                    &cx.sig_file(file_id),
                                    reason2,
                                    &remote_ref2,
                                    true,
                                )
                            }));
                        let reason3 = reason.dupe();
                        let t_for_extends: LazyType =
                            Rc::new(flow_lazy::Lazy::new(move |cx: &mut Context<'_>| {
                                type_sig_merge::mk_sig_tvar(cx, reason3, resolved_for_extends)
                            }));
                        let reason2 = reason.dupe();
                        let resolved_for_type: LazyType =
                            Rc::new(flow_lazy::Lazy::new(move |cx: &mut Context<'_>| {
                                type_sig_merge::merge_remote_ref_for_type(
                                    cx,
                                    &cx.sig_file(file_id),
                                    reason2,
                                    &remote_ref,
                                )
                            }));
                        let t_for_type: LazyType =
                            Rc::new(flow_lazy::Lazy::new(move |cx: &mut Context<'_>| {
                                type_sig_merge::mk_sig_tvar(cx, reason, resolved_for_type)
                            }));
                        (loc, name, t, t_for_extends, t_for_type)
                    }));
                entry
            });

            let pattern_defs = Table::init(type_sig.pattern_defs.len(), |i| {
                let aloc = aloc.dupe();
                let ts = type_sig.dupe();
                let t: LazyType = Rc::new(flow_lazy::Lazy::new(move |cx: &mut Context<'_>| {
                    let def = ts.pattern_defs.get(Index::<()>::new(i));
                    let def = def.map(&|i| (*aloc)(i));
                    type_sig_merge::merge(FlowOrdMap::new(), cx, &cx.sig_file(file_id), &def)
                }));
                t
            });

            let patterns = Table::init(type_sig.patterns.len(), |i| {
                let aloc = aloc.dupe();
                let ts = type_sig.dupe();
                let t: LazyType = Rc::new(flow_lazy::Lazy::new(move |cx: &mut Context<'_>| {
                    let p = ts.patterns.get(Index::<()>::new(i));
                    let p = p.map(&|i| (*aloc)(i));
                    type_sig_merge::merge_pattern(cx, &cx.sig_file(file_id), &p)
                }));
                t
            });

            SigFile {
                dependencies: dependencies_table,
                exports,
                local_defs,
                remote_refs,
                pattern_defs,
                patterns,
            }
        });
        (cx_id, file_id)
    }

    let options = options.dupe();

    let make_cx: MakeCx = {
        let transaction = transaction.dupe();
        let all_unordered_libs = all_unordered_libs.dupe();
        let base_metadata = base_metadata.clone();
        let mk_builtins_fn = mk_builtins_fn.dupe();
        let options = options.dupe();
        Box::new(
            move |mut store,
                  own,
                  dependencies,
                  file_key,
                  resolved_modules: Vec<(FlowImportSpecifier, ResolvedModule)>,
                  ast,
                  docblock: Arc<Docblock>,
                  aloc_table| {
                let arena = store
                    .arena_mut(own)
                    .expect("the store has the arena the context is made in");
                let ccx = arena.add_component();
                let mut metadata = docblock_overrides(&docblock, &file_key, base_metadata.clone());
                metadata.overridable.is_ts_global_augmentation =
                    flow_parsing::parsing_service::has_ts_global_augmentation(
                        &options,
                        file_key.is_lib_file(),
                        &file_key,
                        &ast,
                    );
                // The files whose `declare module` blocks `FileSig::module_augmentations` lists.
                metadata.overridable.is_ts_module_augmentation =
                    options.ts_augmentation_support.module_enabled()
                        && !file_key.is_lib_file()
                        && files::has_ts_ext(&file_key)
                        && flow_parser::dts_file_kind::is_external_module(&ast);
                // The requires are resolved in the context, so it resolves none until it exists.
                let unresolved_require: ResolveRequire =
                    Rc::new(|_cx: &mut Context<'_>, mref: &FlowImportSpecifier| {
                        panic!("resolve_require: requires are not resolved yet: {:?}", mref)
                    });
                let budget = flow_utils_concurrency::check_budget::CheckBudget::new(
                    options
                        .merge_timeout
                        .map(std::time::Duration::from_secs_f64),
                );
                let cx_id = arena.add_context(
                    ccx,
                    metadata.clone(),
                    file_key.dupe(),
                    all_unordered_libs.dupe(),
                    aloc_table,
                    unresolved_require,
                    mk_builtins_fn.dupe(),
                    budget,
                );
                let mut cx = Context::new(store, cx_id);
                let has_module_name_mappers = !options.module_name_mappers.is_empty();
                let resolved_requires: HashMap<FlowImportSpecifier, ResolvedRequire> =
                    resolved_modules
                        .iter()
                        .map(|(mref, m)| {
                            let r = dep_module_t(
                                &mut cx,
                                mref,
                                m.to_result(),
                                &transaction,
                                &all_unordered_libs,
                                &base_metadata,
                                &mk_builtins_fn,
                                dependencies,
                                has_module_name_mappers,
                            );
                            (mref.dupe(), r)
                        })
                        .collect();
                cx.set_resolve_require(Rc::new(
                    move |_cx: &mut Context<'_>, mref: &FlowImportSpecifier| {
                        resolved_requires
                            .get(mref)
                            .unwrap_or_else(|| {
                                panic!("resolve_require: module reference not found: {:?}", mref)
                            })
                            .dupe()
                    },
                ));
                cx
            },
        )
    };

    let tsrs_session: Rc<std::cell::RefCell<Option<flow_tsrs::TsrsWorkerSession>>> =
        Rc::new(std::cell::RefCell::new(None));

    let check_tsrs_accs = {
        let options = options.dupe();
        let transaction = transaction.dupe();
        let all_unordered_libs = all_unordered_libs.dupe();
        let global_libdefs = master_cx.global_libdefs();
        let builtins_group = master_cx.builtins_group().cloned();
        let tsrs_session = tsrs_session.dupe();
        let shared_tsrs = shared_tsrs.dupe();
        Box::new(
            move |file_key: &FileKey,
                  metadata: &Metadata,
                  comments: &[flow_parser::ast::Comment<Loc>],
                  ast: &ast::Program<Loc, Loc>,
                  tolerable_errors: &[TolerableError<Loc>],
                  aloc_table: LazyALocTable| {
                let lint_severities = get_lint_severities(metadata, &options);
                let mut guard = tsrs_session.borrow_mut();
                let session = guard.get_or_insert_with(|| {
                    crate::tsrs_check::mk_tsrs_worker_session(
                        shared_tsrs.as_ref(),
                        transaction.dupe(),
                        options.dupe(),
                        all_unordered_libs.dupe(),
                        global_libdefs.dupe(),
                        builtins_group.as_ref(),
                    )
                });
                crate::tsrs_check::check_ts_file_accs(
                    session,
                    &lint_severities,
                    options.include_suppressions,
                    file_key,
                    comments,
                    ast,
                    tolerable_errors,
                    aloc_table,
                )
            },
        )
    };

    let check_file = {
        let options = options.dupe();
        let transaction = transaction.dupe();
        let all_unordered_libs = all_unordered_libs.dupe();
        let global_libdefs = master_cx.global_libdefs();
        let builtins_group = master_cx.builtins_group().cloned();
        let tsrs_session = tsrs_session.dupe();
        let shared_tsrs = shared_tsrs.dupe();
        Box::new(
            move |cx: &mut Context<'_>,
                  file_key: &FileKey,
                  type_sig_options: &TypeSigOptions,
                  file_sig: Arc<FileSig>,
                  metadata: &Metadata,
                  comments: &[flow_parser::ast::Comment<Loc>],
                  ast: &ast::Program<Loc, Loc>,
                  aloc_ast: &ast::Program<ALoc, ALoc>,
                  current_type_sig: Option<Arc<PackedTypeSigModule<Loc>>>| {
                // Dependency contexts this check switches to, including ones cached
                // from earlier files, report annotation inference errors here.
                let id = cx.id();
                cx.set_annot_error_dst(id);
                let lint_severities = get_lint_severities(metadata, &options);
                if options.tsrs_checker
                    && files::has_ts_ext(file_key)
                    && !file_key.is_lib_file()
                    && !cx.is_global_libdef(file_key)
                {
                    let mut guard = tsrs_session.borrow_mut();
                    let session = guard.get_or_insert_with(|| {
                        crate::tsrs_check::mk_tsrs_worker_session(
                            shared_tsrs.as_ref(),
                            transaction.dupe(),
                            options.dupe(),
                            all_unordered_libs.dupe(),
                            global_libdefs.dupe(),
                            builtins_group.as_ref(),
                        )
                    });
                    return Ok(crate::tsrs_check::check_ts_file_via_tsrs(
                        session,
                        &lint_severities,
                        cx,
                        file_key,
                        comments,
                        ast,
                        aloc_ast,
                    ));
                }
                type_inference::infer_file(
                    &lint_severities,
                    cx,
                    file_key,
                    file_sig,
                    metadata,
                    comments,
                    ast,
                    aloc_ast,
                    type_sig_options,
                    current_type_sig,
                )
            },
        )
    };

    let compute_env = Box::new(
        move |cx: &mut Context<'_>,
              type_sig_options: &TypeSigOptions,
              ast: &ast::Program<Loc, Loc>,
              aloc_ast: &ast::Program<ALoc, ALoc>,
              file_sig: &FileSig| {
            let id = cx.id();
            cx.set_annot_error_dst(id);
            type_inference::initialize_env(cx, type_sig_options, None, ast, aloc_ast, file_sig)
        },
    );

    CheckFileAndCompEnv {
        make_cx,
        check_file,
        compute_env,
        check_tsrs_accs,
    }
}
