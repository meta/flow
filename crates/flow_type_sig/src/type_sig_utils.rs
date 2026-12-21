/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::rc::Rc;

use dupe::Dupe;
use flow_common::augmentation_index::ModuleAugmentationTarget;
use flow_common::flow_import_specifier::Userland;
use flow_common::packed_locs;
use flow_common::platform_set::PlatformSet;
use flow_common::type_strictness::TypeStrictnessKind;
use flow_data_structure_wrapper::smol_str::FlowSmolStr;
use flow_parser::ast::Program;
use flow_parser::ast::statement::StatementInner;
use flow_parser::ast::statement::declare_module;
use flow_parser::file_key::FileKey;
use flow_parser::loc::LOC_NONE;
use flow_parser::loc::Loc;

use crate::compact_table::Index;
use crate::compact_table::Indexed;
use crate::compact_table::Table;
use crate::packed_type_sig::Builtins;
use crate::packed_type_sig::GlobalAugmentations;
use crate::packed_type_sig::Module;
use crate::packed_type_sig::ModuleAugmentation;
use crate::packed_type_sig::ModuleDef;
use crate::packed_type_sig::TargetedModule;
use crate::packed_type_sig::TargetedRoot;
use crate::signature_error::BindingValidation;
use crate::type_sig::Errno;
use crate::type_sig_mark as mark;
use crate::type_sig_options::TypeSigOptions;
use crate::type_sig_pack as pack;
use crate::type_sig_parse as parse;

type BuiltinModules<'arena, 'ast> = BTreeMap<
    FlowSmolStr,
    (
        parse::LocNode<'ast>,
        Rc<RefCell<parse::Exports<'arena, 'ast>>>,
    ),
>;

/// The source modules that blocks augment.
type AugmentedModules<'arena, 'ast> = BTreeMap<
    FileKey,
    (
        parse::LocNode<'arena>,
        Rc<RefCell<parse::Exports<'arena, 'ast>>>,
    ),
>;

/// How a source module's own signature is packed.
pub struct OwnSignature<'a> {
    pub opts: &'a TypeSigOptions,
    pub strict: bool,
    pub platform_availability_set: Option<PlatformSet>,
}

/// A TypeScript module that the builtins read after the libraries: its `declare global` blocks,
/// its top-level `declare module` blocks that augment modules, and its exports when blocks augment
/// it.
pub struct BuiltinSourceModule<'a> {
    pub ast: &'a Program<Loc, Loc>,
    pub strictness_kind: TypeStrictnessKind,
    /// What the names of its top-level `declare module` blocks resolve to.
    pub module_augmentations: &'a BTreeMap<FlowSmolStr, ModuleAugmentationTarget>,
    /// For a module with `declare module` blocks or that blocks augment, how its own signature is
    /// packed. The builtins pack its blocks, and the module when blocks augment it, the same way.
    pub own_signature: Option<OwnSignature<'a>>,
    pub augmented: bool,
}

/// Resolved module-specifier edges between source modules parsed in `parse_libs`, used to follow
/// `export *` and named re-exports when merging TypeScript `declare module` augmentations.
pub type ReexportEdges = BTreeMap<(FileKey, Userland), FileKey>;

/// Collects the `module_refs` specifiers referenced by re-exports (`export *`, `export type *`,
/// `export { X } from ...`, `import { X } from ...; export { X }`) of `sig`.
pub fn reexport_module_refs(sig: &Module<Loc>) -> Vec<Userland> {
    let mut mref_indices: BTreeSet<usize> = BTreeSet::new();
    let push_remote =
        |r_idx: Index<pack::RemoteRef<Index<Loc>>>, out: &mut BTreeSet<usize>| match sig
            .remote_refs
            .get(r_idx)
        {
            pack::RemoteRef::Import { index, .. }
            | pack::RemoteRef::ImportType { index, .. }
            | pack::RemoteRef::ImportTypeof { index, .. } => {
                out.insert(index.as_usize());
            }
            _ => {}
        };
    let collect_type_exports = |type_exports: &[pack::TypeExport<Index<Loc>>],
                                out: &mut BTreeSet<usize>| {
        for te in type_exports {
            match te {
                pack::TypeExport::ExportTypeFrom(r_idx) => push_remote(*r_idx, out),
                pack::TypeExport::ExportTypeRef(pack::PackedRef::RemoteRef(rr)) => {
                    push_remote(rr.index, out);
                }
                _ => {}
            }
        }
    };
    match &sig.module_kind {
        pack::ModuleKind::CJSModule {
            type_exports, info, ..
        } => {
            collect_type_exports(type_exports, &mut mref_indices);
            for (_, mref_idx) in &info.type_stars {
                mref_indices.insert(mref_idx.as_usize());
            }
        }
        pack::ModuleKind::ESModule {
            type_exports,
            exports,
            ts_pending,
            info,
        } => {
            collect_type_exports(type_exports, &mut mref_indices);
            for exp in exports {
                match exp {
                    pack::Export::ExportFrom(r_idx) => push_remote(*r_idx, &mut mref_indices),
                    pack::Export::ExportRef(pack::PackedRef::RemoteRef(rr)) => {
                        push_remote(rr.index, &mut mref_indices);
                    }
                    _ => {}
                }
            }
            for pending in ts_pending {
                match pending {
                    pack::TsPendingExport::TsExportFrom { mref, .. } => {
                        mref_indices.insert(mref.as_usize());
                    }
                    pack::TsPendingExport::TsExportRef {
                        ref_,
                        import_provenance,
                        ..
                    } => {
                        if let Some((mref, _)) = import_provenance {
                            mref_indices.insert(mref.as_usize());
                        }
                        if let pack::PackedRef::RemoteRef(rr) = ref_ {
                            push_remote(rr.index, &mut mref_indices);
                        }
                    }
                }
            }
            for (_, mref_idx) in info.stars.iter().chain(info.type_stars.iter()) {
                mref_indices.insert(mref_idx.as_usize());
            }
        }
    }
    mref_indices
        .into_iter()
        .map(|i| sig.module_refs.get(Index::<Userland>::new(i)).dupe())
        .collect()
}

fn parse_libs<'arena: 'ast, 'ast>(
    opts: &TypeSigOptions,
    arenas: &'arena bumpalo::Bump,
    ordered_asts: &[(&'ast Program<Loc, Loc>, TypeStrictnessKind)],
    source_modules: &[BuiltinSourceModule<'ast>],
    reexport_edges: &ReexportEdges,
) -> (
    parse::scope::Scopes<'arena, 'ast>,
    parse::Tables<'arena, 'ast>,
    (
        BTreeMap<FlowSmolStr, parse::BindingNode<'arena, 'ast>>,
        BTreeMap<FlowSmolStr, parse::BindingNode<'arena, 'ast>>,
        BuiltinModules<'arena, 'ast>,
        BuiltinModules<'arena, 'ast>,
    ),
    AugmentedModules<'arena, 'ast>,
) {
    let mut scopes = parse::scope::Scopes::new();
    let global_scope = parse::scope::create_global(&mut scopes);
    let mut tbls = parse::Tables::new(
        arenas,
        TypeStrictnessKind::Flow,
        flow_parser_utils::jsdoc_type::JsdocTypeMap::empty(),
    );
    let is_builtin_source_module = |sm: &BuiltinSourceModule<'_>| {
        sm.ast.loc.source.as_ref().is_some_and(|file| {
            (file.is_lib_file()
                || file
                    .as_str()
                    .starts_with(flow_parser::file_key::FLOWLIB_MARKER))
                && !flow_common::files::has_ts_ext(file)
                && flow_common::files::has_builtin_ts_module_name(file.as_str())
        })
    };
    // The first binding of a name wins, so the libraries come from the one merged last to the
    // one merged first. Builtin module files sit ahead of user libdefs in merge order so user
    // libdef augmentations take precedence over bundled builtins.
    let mut lib_merge_order = BTreeMap::new();
    for (position, ast) in source_modules
        .iter()
        .filter(|sm| is_builtin_source_module(sm))
        .map(|sm| &sm.ast)
        .chain(ordered_asts.iter().rev().map(|(ast, _)| ast))
        .chain(
            source_modules
                .iter()
                .filter(|sm| !is_builtin_source_module(sm))
                .map(|sm| &sm.ast),
        )
        .enumerate()
    {
        if let Some(file) = ast.loc.source.dupe() {
            lib_merge_order.entry(file).or_insert(position);
        }
    }
    tbls.set_lib_merge_order(lib_merge_order);
    for (ast, strictness_kind) in ordered_asts {
        tbls.set_strictness_kind(*strictness_kind);
        // For builtins, each lib file is parsed separately into an unresolved global
        // scope. The parsed lib files are then combined before resolving names. The
        // proceses of combining deals with overridden definitions. Finally, the
        // resolved builtins are merged. Declared modules can depend on each other, so
        // they are treated like a cycle.
        for stmt in ast.statements.iter() {
            parse::statement(opts, global_scope, &mut scopes, &mut tbls, stmt);
        }
    }
    // Like TypeScript, the blocks that augment modules merge into them once every module is
    // parsed.
    let reexport_target_files: BTreeSet<&FileKey> = reexport_edges.values().collect();
    let mut augmentation_blocks = Vec::new();
    let mut parsed_modules = AugmentedModules::new();
    let mut active_augmented: BTreeSet<FileKey> = BTreeSet::new();
    for is_builtin_pass in [true, false] {
        for BuiltinSourceModule {
            ast,
            strictness_kind,
            module_augmentations,
            own_signature,
            augmented,
        } in source_modules
            .iter()
            .filter(|sm| is_builtin_source_module(sm) == is_builtin_pass)
        {
            tbls.set_strictness_kind(*strictness_kind);
            let file_opts;
            let aug_opts = if strictness_kind.is_typescript_loose() {
                file_opts = TypeSigOptions {
                    is_ts_file: true,
                    is_dts_file: ast
                        .loc
                        .source
                        .as_ref()
                        .is_some_and(|f| flow_parser::file_key::has_dts_ext(f.as_str())),
                    enable_enums: true,
                    enable_ts_syntax: true,
                    for_builtins: false,
                    is_lib_file: false,
                    ..opts.clone()
                };
                &file_opts
            } else {
                opts
            };
            let module_opts = match own_signature {
                Some(own) => own.opts,
                None => aug_opts,
            };
            let source_opts = Rc::new(module_opts.clone());
            let augmented = *augmented;
            let is_reexport_target = ast
                .loc
                .source
                .as_ref()
                .is_some_and(|f| reexport_target_files.contains(f));
            let track_module_exports = augmented || is_reexport_target;
            let builtin_module_name = if is_builtin_pass {
                ast.loc
                    .source
                    .as_ref()
                    .and_then(|f| flow_common::files::builtin_ts_module_specifier(f.as_str()))
            } else {
                None
            };
            let (strict, platform_availability_set) = match own_signature {
                Some(own) if track_module_exports => {
                    (own.strict, own.platform_availability_set.clone())
                }
                _ => (true, None),
            };
            tbls.set_current_source(if is_builtin_pass {
                None
            } else {
                ast.loc.source.dupe()
            });
            let module_scope = parse::scope::create_augmentation_module(
                &mut scopes,
                global_scope,
                strict,
                platform_availability_set,
                *strictness_kind,
            );
            let augmentation_scope =
                parse::scope::push_declare_global(&mut scopes, module_scope, global_scope);
            let mut has_umd_global = false;
            for stmt in ast.statements.iter() {
                if let flow_parser::ast::statement::StatementInner::DeclareNamespace {
                inner: decl, ..
            } = &**stmt
                && matches!(
                    decl.id,
                    flow_parser::ast::statement::declare_namespace::Id::Global(_)
                )
            {
                parse::declare_global(
                    aug_opts,
                    augmentation_scope,
                    &mut scopes,
                    &mut tbls,
                    decl.as_ref(),
                );
            } else if let flow_parser::ast::statement::StatementInner::NamespaceExportDeclaration {
                inner,
                ..
            } = &**stmt
            {
                parse::scope::bind_umd_global(&mut scopes, &mut tbls, module_scope, &inner.id);
                has_umd_global = true;
            } else if let StatementInner::DeclareModule { inner, .. } = &**stmt
                && let declare_module::Id::Literal((_, lit)) = &inner.id
                && let Some(target) = module_augmentations.get(&lit.value)
            {
                augmentation_blocks.push((
                    source_opts.dupe(),
                    *strictness_kind,
                    ast.loc.source.dupe(),
                    module_scope,
                    inner,
                    target,
                ));
            } else if own_signature.is_some() {
                tbls.set_source_opts(Some(source_opts.dupe()));
                parse::statement(module_opts, module_scope, &mut scopes, &mut tbls, stmt);
                tbls.set_source_opts(None);
            } else {
                parse::statement(aug_opts, module_scope, &mut scopes, &mut tbls, stmt);
            }
            }
            if track_module_exports && let Some(file) = ast.loc.source.dupe() {
                parse::scope::resolve_module_exports(module_opts, &mut scopes, &tbls, module_scope);
                let exports = parse::scope::exports_exn(&mut scopes, module_scope);
                let file_loc = tbls.push_loc(Loc {
                    source: Some(file.dupe()),
                    ..LOC_NONE
                });
                if augmented {
                    active_augmented.insert(file.dupe());
                }
                parsed_modules.insert(file, (file_loc.dupe(), exports.dupe()));
                if let Some(mod_name) = builtin_module_name {
                    parse::scope::bind_builtin_module(
                        &mut scopes,
                        &mut tbls,
                        global_scope,
                        file_loc,
                        FlowSmolStr::new_inline(mod_name),
                        exports,
                    );
                }
            } else if let Some(mod_name) = builtin_module_name {
                parse::scope::resolve_module_exports(module_opts, &mut scopes, &tbls, module_scope);
                let exports = parse::scope::exports_exn(&mut scopes, module_scope);
                let file_loc = tbls.push_loc(Loc {
                    source: ast.loc.source.dupe(),
                    ..LOC_NONE
                });
                parse::scope::bind_builtin_module(
                    &mut scopes,
                    &mut tbls,
                    global_scope,
                    file_loc,
                    FlowSmolStr::new_inline(mod_name),
                    exports,
                );
            } else if has_umd_global {
                parse::scope::resolve_module_exports(module_opts, &mut scopes, &tbls, module_scope);
            }
            tbls.set_current_source(None);
        }
        parse::scope::merge_umd_namespaces(&mut scopes, &mut tbls, global_scope, is_builtin_pass);
    }
    if !reexport_edges.is_empty() {
        let reexport_targets = reexport_edges
            .iter()
            .filter_map(|((from_file, spec), to_file)| {
                let (_, exports) = parsed_modules.get(to_file)?;
                Some((
                    (from_file.dupe(), spec.dupe()),
                    (to_file.dupe(), exports.dupe()),
                ))
            })
            .collect();
        scopes.set_reexport_targets(reexport_targets);
    }
    for (aug_opts, strictness_kind, source, module_scope, decl, target) in augmentation_blocks {
        let (target_file_opt, module) = match target {
            ModuleAugmentationTarget::File(file) => (
                Some(file.dupe()),
                parsed_modules
                    .get(file)
                    .map(|(loc, exports)| (loc.dupe(), exports.dupe())),
            ),
            ModuleAugmentationTarget::Library(name) => (
                None,
                parse::scope::library_module(&scopes, global_scope, name),
            ),
        };
        let Some((module_loc, module_exports)) = module else {
            continue;
        };
        tbls.set_strictness_kind(strictness_kind);
        tbls.set_current_source(source);
        tbls.set_source_opts(Some(aug_opts.dupe()));
        parse::module_augmentation(
            &aug_opts,
            module_scope,
            &mut scopes,
            &mut tbls,
            module_loc,
            module_exports,
            decl,
            target_file_opt,
            &mut active_augmented,
        );
        tbls.set_current_source(None);
        tbls.set_source_opts(None);
    }
    parsed_modules.retain(|file, _| active_augmented.contains(file));
    let augmented_modules = parsed_modules;
    // `globalThis` holds the globals of every library file.
    let global_this_strictness_kind = ordered_asts
        .iter()
        .map(|(_, strictness_kind)| *strictness_kind)
        .chain(
            source_modules
                .iter()
                .map(|source_module| source_module.strictness_kind),
        )
        .fold(TypeStrictnessKind::Flow, TypeStrictnessKind::join);
    parse::scope::bind_global_this(
        &mut scopes,
        &mut tbls,
        global_scope,
        LOC_NONE,
        global_this_strictness_kind,
    );
    let builtins = parse::scope::builtins_exn(&scopes, global_scope);
    (scopes, tbls, builtins, augmented_modules)
}

fn create_pack_cx(additional_errors: Vec<BindingValidation<parse::LocNode<'_>>>) -> pack::Cx {
    pack::Cx::new(
        additional_errors
            .into_iter()
            .map(|e| {
                Errno::BindingValidationError(Box::new(
                    e.map(&mut (), |_, node| node.0.index_exn()),
                ))
            })
            .collect(),
    )
}

/// Copies `module_refs`, and maps each one that an augmenting file added to that file, which it
/// resolves from.
fn copy_module_refs(
    module_refs: Indexed<'_, parse::ModuleRefKey>,
) -> (Table<Userland>, BTreeMap<usize, FileKey>) {
    let mut module_ref_sources = BTreeMap::new();
    let mut mref_idx = 0usize;
    let (module_refs, _) = module_refs.copy(|entry| {
        if let Some(src) = &entry.source {
            module_ref_sources.insert(mref_idx, src.dupe());
        }
        mref_idx += 1;
        entry.specifier.dupe()
    });
    (module_refs, module_ref_sources)
}

fn pack_builtins<'arena: 'ast, 'ast>(
    opts: &TypeSigOptions,
    mut scopes: parse::scope::Scopes<'arena, 'ast>,
    mut tbls: parse::Tables<'arena, 'ast>,
    (global_values, global_types, global_modules, global_umd_modules): (
        BTreeMap<FlowSmolStr, parse::BindingNode<'arena, 'ast>>,
        BTreeMap<FlowSmolStr, parse::BindingNode<'arena, 'ast>>,
        BuiltinModules<'arena, 'ast>,
        BuiltinModules<'arena, 'ast>,
    ),
    augmented_modules: AugmentedModules<'arena, 'ast>,
) -> (Vec<Errno<Index<Loc>>>, Table<Loc>, Builtins<Loc>) {
    // mark - forces lazys, which may append to tbls.additional_errors
    let mut marker = mark::Marker::new(&[]);
    for (loc, exports) in augmented_modules.values() {
        mark::mark_builtin_module(opts, &mut scopes, &mut tbls, loc, &exports.borrow());
    }
    for b in global_values.values() {
        mark::mark_binding(opts, &mut scopes, &mut tbls, &mut marker, b);
    }
    for b in global_types.values() {
        mark::mark_binding(opts, &mut scopes, &mut tbls, &mut marker, b);
    }
    for (loc, exports) in global_modules.values().chain(global_umd_modules.values()) {
        mark::mark_builtin_module(opts, &mut scopes, &mut tbls, loc, &exports.borrow());
    }
    mark::mark_errors(&mut marker, &tbls.additional_errors);

    // compact
    // Read additional_errors after mark, since lazy forcing may add errors.
    let parse::Tables {
        locs,
        module_refs,
        local_defs,
        remote_refs,
        pattern_defs,
        patterns,
        additional_errors,
        strictness_kind: _,
        current_source: _,
        source_opts: _,
        lib_merge_order: _,
        jsdoc_types: _,
    } = tbls;
    let locs = locs.compact_without_merge();
    let module_refs = module_refs.compact_without_merge();
    let local_defs = local_defs.compact_without_merge();
    let remote_refs = remote_refs.compact_without_merge();
    let pattern_defs = pattern_defs.compact_without_merge();
    let patterns = patterns.compact_without_merge();

    // copy
    let mut cx = create_pack_cx(additional_errors);
    let (locs, _) = locs.copy(|loc| loc.dupe());
    let (module_refs, module_ref_sources) = copy_module_refs(module_refs);
    let (local_defs, _) = local_defs.copy(|binding| pack::pack_local_binding(&mut cx, binding));
    let (remote_refs, _) = remote_refs.copy(|binding| pack::pack_remote_binding(binding));
    let (pattern_defs, _) = pattern_defs.copy(|parsed| pack::pack_parsed(&mut cx, parsed));
    let (patterns, _) = patterns.copy(|pattern| pack::pack_pattern(pattern));

    let (global_values, global_types, global_modules, global_umd_modules) = {
        let global_values: BTreeMap<FlowSmolStr, Index<_>> = global_values
            .into_iter()
            .map(|(k, v)| (k, pack::pack_builtin(v)))
            .collect();
        let global_types: BTreeMap<FlowSmolStr, Index<_>> = global_types
            .into_iter()
            .map(|(k, v)| (k, pack::pack_builtin(v)))
            .collect();
        let mut pack_modules =
            |modules: BuiltinModules<'arena, 'ast>| -> BTreeMap<FlowSmolStr, ModuleDef<Index<Loc>>> {
                modules
                    .into_iter()
                    .map(|(name, (loc, exports))| {
                        let (loc, module_kind) =
                            pack::pack_builtin_module(&mut cx, &name, (loc, &exports.borrow()));
                        (name, ModuleDef { loc, module_kind })
                    })
                    .collect()
            };
        let global_modules = pack_modules(global_modules);
        let global_umd_modules = pack_modules(global_umd_modules);

        (
            global_values,
            global_types,
            global_modules,
            global_umd_modules,
        )
    };
    let augmented_modules = augmented_modules
        .into_iter()
        .map(|(file, (loc, exports))| {
            let (loc, module_kind) = pack::pack_builtin_module(
                &mut cx,
                &FlowSmolStr::new(file.as_str()),
                (loc, &exports.borrow()),
            );
            (file, ModuleDef { loc, module_kind })
        })
        .collect();
    let builtins = Builtins {
        module_refs,
        module_ref_sources,
        local_defs,
        remote_refs,
        pattern_defs,
        patterns,
        global_values,
        global_types,
        global_modules,
        global_umd_modules,
        augmented_modules,
    };

    (cx.take_errs(), locs, builtins)
}

fn parse_module<'arena: 'ast, 'ast>(
    opts: &TypeSigOptions,
    arenas: &'arena bumpalo::Bump,
    strict: bool,
    platform_availability_set: Option<PlatformSet>,
    source: Option<FileKey>,
    ast: &'ast Program<Loc, Loc>,
) -> (
    parse::ScopeId,
    parse::scope::Scopes<'arena, 'ast>,
    parse::Tables<'arena, 'ast>,
    parse::LocNode<'arena>,
    Rc<RefCell<parse::Exports<'arena, 'ast>>>,
) {
    let mut scopes = parse::scope::Scopes::new();
    let strictness_kind =
        TypeStrictnessKind::from_is_typescript(opts.is_ts_file || opts.is_dts_file);
    let scope = parse::scope::create_module(
        &mut scopes,
        strict,
        platform_availability_set,
        strictness_kind,
    );
    let jsdoc_types =
        if opts.check_jsdoc && !opts.is_lib_file && !opts.is_ts_file && !opts.is_dts_file {
            flow_parser_utils::jsdoc_type::JsdocTypeMap::from_program(ast)
        } else {
            flow_parser_utils::jsdoc_type::JsdocTypeMap::empty()
        };
    let mut tbls = parse::Tables::new(arenas, strictness_kind, jsdoc_types);
    let allow_augmentations = (opts.is_ts_file || opts.is_dts_file)
        && !opts.is_lib_file
        && flow_parser::dts_file_kind::is_external_module(ast);
    let mut parse_opts = opts.clone();
    if !allow_augmentations {
        parse_opts.ts_augmentation_support = false;
    }
    let file_loc = tbls.push_loc(Loc { source, ..LOC_NONE });
    for stmt in ast.statements.iter() {
        parse::statement(&parse_opts, scope, &mut scopes, &mut tbls, stmt);
    }
    parse::scope::resolve_module_exports(&parse_opts, &mut scopes, &tbls, scope);
    let exports = parse::scope::exports_exn(&mut scopes, scope);
    (scope, scopes, tbls, file_loc, exports)
}

fn parse_libdef_file_as_empty_module<'arena: 'ast, 'ast>(
    arenas: &'arena bumpalo::Bump,
    strictness_kind: TypeStrictnessKind,
    strict: bool,
    platform_availability_set: Option<PlatformSet>,
    source: Option<FileKey>,
) -> (
    parse::ScopeId,
    parse::scope::Scopes<'arena, 'ast>,
    parse::Tables<'arena, 'ast>,
    parse::LocNode<'arena>,
    Rc<RefCell<parse::Exports<'arena, 'ast>>>,
) {
    let mut scopes = parse::scope::Scopes::new();
    let scope = parse::scope::create_module(
        &mut scopes,
        strict,
        platform_availability_set,
        strictness_kind,
    );
    let mut tbls = parse::Tables::new(
        arenas,
        strictness_kind,
        flow_parser_utils::jsdoc_type::JsdocTypeMap::empty(),
    );
    let file_loc = tbls.push_loc(Loc { source, ..LOC_NONE });
    let exports = parse::scope::exports_exn(&mut scopes, scope);
    (scope, scopes, tbls, file_loc, exports)
}

fn merge_locs(loc0: &Loc, loc1: &Loc) -> Option<Loc> {
    match packed_locs::compare_locs(loc0, loc1) {
        std::cmp::Ordering::Less => None,
        std::cmp::Ordering::Equal => Some(loc0.dupe()),
        std::cmp::Ordering::Greater => {
            panic!("out of order {:?} > {:?}", loc0, loc1)
        }
    }
}

/// Lenient loc merging for targeted packing only.
///
/// Targeted packing binds annotated lexical roots (parameters,
/// function-local definitions) that live mid-span of lazily-parsed
/// signatures. When those signatures splice in later, their tails sit
/// ahead of the roots in chain order while sorting after them, so
/// source order is unachievable here no matter where the roots are
/// placed. Out-of-order entries survive
/// unmerged; every other push still lands in order, so
/// adjacent-duplicate merging is unaffected where it applies.
///
/// The main pack path uses [`merge_locs`], which panics on out-of-order
/// locations to preserve the ordering invariant.
fn merge_locs_allow_unordered(loc0: &Loc, loc1: &Loc) -> Option<Loc> {
    match packed_locs::compare_locs(loc0, loc1) {
        std::cmp::Ordering::Less => None,
        std::cmp::Ordering::Equal => Some(loc0.dupe()),
        std::cmp::Ordering::Greater => None,
    }
}

fn pack<'arena, 'ast>(
    opts: &TypeSigOptions,
    locs_to_dirtify: &[Loc],
    source: Option<FileKey>,
    (scope, mut scopes, mut tbls, file_loc, exports): (
        parse::ScopeId,
        parse::scope::Scopes<'arena, 'ast>,
        parse::Tables<'arena, 'ast>,
        parse::LocNode<'arena>,
        Rc<RefCell<parse::Exports<'arena, 'ast>>>,
    ),
) -> (Vec<Errno<Index<Loc>>>, Table<Loc>, Module<Loc>) {
    let global_augs = parse::scope::global_augmentations(&scopes, scope);
    let module_augs = parse::scope::module_augmentations(&scopes, scope);

    // mark
    let mut marker = mark::Marker::new(locs_to_dirtify);
    mark::mark_exports(
        opts,
        &mut scopes,
        &mut tbls,
        &mut marker,
        &file_loc,
        &exports.borrow(),
    );
    if let Some((ref values, ref types)) = global_augs {
        mark::mark_augmentation_bindings(
            opts,
            &mut scopes,
            &mut tbls,
            &mut marker,
            None,
            values,
            types,
        );
    }
    for (loc, mref, values, types) in &module_augs {
        mark::mark_augmentation_bindings(
            opts,
            &mut scopes,
            &mut tbls,
            &mut marker,
            Some((loc, mref)),
            values,
            types,
        );
    }
    mark::mark_errors(&mut marker, &tbls.additional_errors);

    // Destructure tbls after marking is complete
    let parse::Tables {
        locs,
        module_refs,
        local_defs,
        remote_refs,
        pattern_defs,
        patterns,
        additional_errors,
        strictness_kind: _,
        current_source: _,
        source_opts: _,
        lib_merge_order: _,
        jsdoc_types: _,
    } = tbls;

    // compact
    let locs = locs.compact_with_merge(merge_locs);
    let module_refs = module_refs.compact_without_merge();
    let local_defs = local_defs.compact_without_merge();
    let remote_refs = remote_refs.compact_without_merge();
    let pattern_defs = pattern_defs.compact_without_merge();
    let patterns = patterns.compact_without_merge();

    // copy
    let mut cx = create_pack_cx(additional_errors);
    let (locs, _) = locs.copy(|loc| loc.dupe());
    let (module_refs, _) = module_refs.copy(|entry| entry.specifier.dupe());
    let (local_defs, dirty_local_defs) =
        local_defs.copy(|binding| pack::pack_local_binding(&mut cx, binding));
    let (remote_refs, _) = remote_refs.copy(|binding| pack::pack_remote_binding(binding));
    let (pattern_defs, dirty_pattern_defs) =
        pattern_defs.copy(|parsed| pack::pack_parsed(&mut cx, parsed));
    let (patterns, _) = patterns.copy(|pattern| pack::pack_pattern(pattern));

    let module_kind = {
        pack::pack_exports(
            &mut cx,
            &file_loc,
            &source
                .as_ref()
                .map(|s| FlowSmolStr::new(s.as_str()))
                .unwrap_or_else(|| FlowSmolStr::new_inline("<unnamed>")),
            &exports.borrow(),
        )
    };

    let global_augmentations = global_augs.map(|(values, types)| {
        Box::new(GlobalAugmentations {
            values: values
                .into_iter()
                .map(|(k, b)| (k, pack::pack_builtin(b)))
                .collect(),
            types: types
                .into_iter()
                .map(|(k, b)| (k, pack::pack_builtin(b)))
                .collect(),
        })
    });
    let module_augmentations = module_augs
        .into_iter()
        .map(|(loc, mref, values, types)| ModuleAugmentation {
            loc: loc.0.index_exn(),
            module_ref: mref.0.index_exn(),
            values: values
                .into_iter()
                .map(|(k, b)| (k, pack::pack_builtin(b)))
                .collect(),
            types: types
                .into_iter()
                .map(|(k, b)| (k, pack::pack_builtin(b)))
                .collect(),
        })
        .collect::<Vec<_>>()
        .into_boxed_slice();

    let module = Module {
        module_kind,
        module_refs,
        local_defs,
        dirty_local_defs,
        remote_refs,
        pattern_defs,
        dirty_pattern_defs,
        patterns,
        global_augmentations,
        module_augmentations,
    };

    (cx.take_errs(), locs, module)
}

pub fn parse_and_pack_builtins<'arena: 'ast, 'ast>(
    opts: &TypeSigOptions,
    arenas: &'arena bumpalo::Bump,
    ordered_asts: &[(&'ast Program<Loc, Loc>, TypeStrictnessKind)],
    source_modules: &[BuiltinSourceModule<'ast>],
    reexport_edges: &ReexportEdges,
) -> (Vec<Errno<Index<Loc>>>, Table<Loc>, Builtins<Loc>) {
    let (scopes, tbls, globals, augmented_modules) =
        parse_libs(opts, arenas, ordered_asts, source_modules, reexport_edges);
    pack_builtins(opts, scopes, tbls, globals, augmented_modules)
}

pub fn parse_and_pack_module<'arena: 'ast, 'ast>(
    opts: &TypeSigOptions,
    arenas: &'arena bumpalo::Bump,
    strict: bool,
    platform_availability_set: Option<PlatformSet>,
    source: Option<FileKey>,
    ast: &'ast Program<Loc, Loc>,
) -> (Vec<Errno<Index<Loc>>>, Table<Loc>, Module<Loc>) {
    let parsed = if opts.is_lib_file {
        // We will generate an empty file_sig for libdef files in parsing_service.
        // Therefore, we should also generate an empty type sig for libdef files, so that
        // both will consistently report that there are no imports and exports in libdef files.
        // If they are inconsistent, we can potentially crash like what's reported in
        // https://github.com/meta/flow/issues/9262
        parse_libdef_file_as_empty_module(
            arenas,
            TypeStrictnessKind::from_is_typescript(opts.is_ts_file || opts.is_dts_file),
            strict,
            platform_availability_set,
            source.dupe(),
        )
    } else {
        parse_module(
            opts,
            arenas,
            strict,
            platform_availability_set,
            source.dupe(),
            ast,
        )
    };
    pack(opts, &opts.locs_to_dirtify, source, parsed)
}

/// Packs only the bindings at `target_locs` and their signature dependencies.
pub fn parse_and_pack_targets<'arena: 'ast, 'ast>(
    opts: &TypeSigOptions,
    arenas: &'arena bumpalo::Bump,
    strict: bool,
    platform_availability_set: Option<PlatformSet>,
    source: Option<FileKey>,
    ast: &'ast Program<Loc, Loc>,
    target_locs: &BTreeSet<Loc>,
    use_defs: BTreeMap<Loc, Vec<Loc>>,
) -> (Vec<Errno<Index<Loc>>>, Table<Loc>, TargetedModule<Loc>) {
    if target_locs.is_empty() {
        return (
            vec![],
            Table::empty(),
            TargetedModule {
                module: Module {
                    module_kind: pack::ModuleKind::CJSModule {
                        type_exports: vec![],
                        exports: None,
                        info: pack::CJSModuleInfo {
                            type_export_keys: vec![],
                            type_stars: vec![],
                            strict,
                            platform_availability_set,
                            strictness_kind: TypeStrictnessKind::from_is_typescript(
                                opts.is_ts_file || opts.is_dts_file,
                            ),
                        },
                    },
                    module_refs: Table::empty(),
                    local_defs: Table::empty(),
                    dirty_local_defs: Box::new([]),
                    remote_refs: Table::empty(),
                    pattern_defs: Table::empty(),
                    dirty_pattern_defs: Box::new([]),
                    patterns: Table::empty(),
                    global_augmentations: None,
                    module_augmentations: Box::new([]),
                },
                roots: BTreeMap::new(),
            },
        );
    }

    let (scope, mut scopes, mut tbls, _file_loc, exports) =
        parse_module(opts, arenas, strict, platform_availability_set, source, ast);
    let mut roots = scopes.value_bindings_at_locs(target_locs);
    // Parameters and function-local bindings never enter scopes, so roots
    // naming them resolve to nothing. Bind the annotated ones from their
    // annotations so targeted analyses can address them.
    if roots.len() < target_locs.len() {
        let missing: BTreeSet<Loc> = target_locs
            .iter()
            .filter(|loc| !roots.contains_key(*loc))
            .map(|loc| loc.dupe())
            .collect();
        roots.extend(parse::bind_lexical_annotation_roots(
            opts,
            scope,
            &mut scopes,
            &mut tbls,
            ast,
            &missing,
        ));
    }

    scopes.set_use_defs(use_defs);
    let mut marker = mark::Marker::new(&opts.locs_to_dirtify);
    for binding in roots.values() {
        mark::mark_binding(opts, &mut scopes, &mut tbls, &mut marker, binding);
    }
    mark::mark_errors(&mut marker, &tbls.additional_errors);

    let parse::Tables {
        locs,
        module_refs,
        local_defs,
        remote_refs,
        pattern_defs,
        patterns,
        additional_errors,
        strictness_kind: _,
        current_source: _,
        source_opts: _,
        lib_merge_order: _,
        jsdoc_types: _,
    } = tbls;

    let locs = locs.compact_with_merge(merge_locs_allow_unordered);
    let module_refs = module_refs.compact_without_merge();
    let local_defs = local_defs.compact_without_merge();
    let remote_refs = remote_refs.compact_without_merge();
    let pattern_defs = pattern_defs.compact_without_merge();
    let patterns = patterns.compact_without_merge();

    let packed_roots = roots
        .into_iter()
        .filter_map(|(loc, binding)| {
            let root = match binding {
                parse::BindingNode::LocalBinding(node) => {
                    TargetedRoot::LocalDef(node.0.index_opt()?)
                }
                parse::BindingNode::RemoteBinding(node) => {
                    TargetedRoot::RemoteRef(node.0.index_opt()?)
                }
            };
            Some((loc, root))
        })
        .collect();

    let mut cx = create_pack_cx(additional_errors);
    let (locs, _) = locs.copy(|loc| loc.dupe());
    let (module_refs, _) = module_refs.copy(|entry| entry.specifier.dupe());
    let (local_defs, dirty_local_defs) =
        local_defs.copy(|binding| pack::pack_local_binding(&mut cx, binding));
    let (remote_refs, _) = remote_refs.copy(pack::pack_remote_binding);
    let (pattern_defs, dirty_pattern_defs) =
        pattern_defs.copy(|parsed| pack::pack_parsed(&mut cx, parsed));
    let (patterns, _) = patterns.copy(pack::pack_pattern);

    let exports = exports.borrow();
    let module_kind = pack::ModuleKind::CJSModule {
        type_exports: vec![],
        exports: None,
        info: pack::CJSModuleInfo {
            type_export_keys: vec![],
            type_stars: vec![],
            strict: exports.strict,
            platform_availability_set: exports.platform_availability_set,
            strictness_kind: exports.strictness_kind,
        },
    };
    let module = Module {
        module_kind,
        module_refs,
        local_defs,
        dirty_local_defs,
        remote_refs,
        pattern_defs,
        dirty_pattern_defs,
        patterns,
        global_augmentations: None,
        module_augmentations: Box::new([]),
    };

    (
        cx.take_errs(),
        locs,
        TargetedModule {
            module,
            roots: packed_roots,
        },
    )
}
