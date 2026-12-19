/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Translates Flow's `flow_type_sig::packed_type_sig::{Module, Builtins}` into bound ambient
//! `tsrs_ast::SourceFile` declarations so `tsrs_checker` resolves cross-file dependencies and
//! global libraries strictly from Flow's type signatures (without re-parsing dependency source).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::HashMap;
use std::collections::HashSet;
use std::collections::VecDeque;

use dupe::Dupe;
use dupe::OptionDupedExt;
use flow_common::flow_import_specifier::Userland;
use flow_common::polarity::Polarity;
use flow_data_structure_wrapper::smol_str::FlowSmolStr;
use flow_parser::ast::expression::BinaryOperator;
use flow_parser::ast::expression::UnaryOperator;
use flow_parser::ast::types::TypeGuardKind;
use flow_parser::ast::types::object::MappedTypeOptionalFlag;
use flow_parser::ast::types::object::MappedTypeVarianceOp;
use flow_parser::file_key::FileKey;
use flow_parser::loc::Loc;
use flow_type_sig::compact_table::Index;
use flow_type_sig::compact_table::Table;
use flow_type_sig::packed_type_sig;
use flow_type_sig::type_sig::*;
use flow_type_sig::type_sig_pack as pack;
use rustc_hash::FxHashMap;
use tsrs_ast::Kind;
use tsrs_ast::ModifierList;
use tsrs_ast::Node;
use tsrs_ast::NodeFactory;
use tsrs_ast::NodeFlags;
use tsrs_ast::NodeList;
use tsrs_ast::SourceFile;
use tsrs_ast::SourceFileParseOptions;
use tsrs_ast::TokenFlags;
use tsrs_core::P;
use tsrs_core::ScriptKind;
use tsrs_core::TextRange;
use tsrs_core::alloc_str;

use crate::program::finish_and_bind_source_file;
use crate::program::normalize_tsrs_file_name;
use crate::program::tsrs_path_of;

/// Translates a Flow `PackedTypeSig::Module` into a bound ambient `tsrs_ast::SourceFile`.
pub fn convert_module_sig_to_source_file(
    module: &packed_type_sig::Module<Loc>,
    file_name: &str,
    is_global_script: bool,
) -> P<SourceFile> {
    let mut conv = SigConverter::new(
        &module.module_refs,
        &module.local_defs,
        &module.remote_refs,
        &module.pattern_defs,
        &module.patterns,
        is_global_script,
        false,
        None,
    );
    let stmts = conv.convert_module(module);
    let synth_text = conv.synth_text.into_inner();
    build_ambient_source_file(
        file_name,
        &synth_text,
        stmts,
        conv.has_dynamic_import,
        !is_global_script,
    )
}

/// Converted outputs of Flow's `PackedTypeSig::Builtins`: the global ambient `lib.d.ts` file,
/// pre-merged ambient module `SourceFile`s for every target in `builtins.augmented_modules`,
/// and synthetic module-ref resolution entries preserving each augmenting file's `FileKey`.
pub struct ConvertedBuiltins {
    pub source_file: P<SourceFile>,
    pub augmented_files: FxHashMap<String, P<SourceFile>>,
    pub augmented_file_keys: FxHashMap<String, FileKey>,
    pub builtin_module_refs: FxHashMap<String, (Option<FileKey>, String)>,
}

/// Translates Flow's merged `PackedTypeSig::Builtins` (tslib + `[libs]` + global `.d.ts` +
/// `declare global` + `declare module` augmentations) into bound ambient `tsrs_ast::SourceFile`s.
pub fn convert_builtins_to_source_files(
    builtins: &packed_type_sig::Builtins<Loc>,
    file_name: &str,
) -> ConvertedBuiltins {
    let mut bref_names = Vec::with_capacity(builtins.module_refs.len());
    let mut builtin_module_refs = FxHashMap::default();
    for i in 0..builtins.module_refs.len() {
        let raw_spec = builtins
            .module_refs
            .get(Index::<Userland>::new(i))
            .as_str()
            .to_string();
        let source_fk = builtins.module_ref_sources.get(&i).duped();
        let is_ambient_lib_module = builtins.global_modules.contains_key(raw_spec.as_str())
            || builtins.global_modules.keys().any(|pat| {
                if let Some((prefix, suffix)) = pat.as_str().split_once('*') {
                    raw_spec.len() >= prefix.len() + suffix.len()
                        && raw_spec.starts_with(prefix)
                        && raw_spec.ends_with(suffix)
                } else {
                    false
                }
            });
        // Preserve raw specifiers for `[libs]` cross-module imports (`source_fk.is_none()`) and
        // ambient `declare module` targets so `tsrs_checker::try_find_ambient_module` matches them;
        // rewrite source-originating imports to unique `__flow_bref_<i>__` keys so relative imports
        // from distinct augmenting files resolve against each file's own `FileKey`.
        if source_fk.is_some() && !is_ambient_lib_module {
            let synthetic_spec = format!("__flow_bref_{i}__");
            builtin_module_refs.insert(synthetic_spec.clone(), (source_fk, raw_spec));
            bref_names.push(synthetic_spec);
        } else {
            bref_names.push(raw_spec);
        }
    }

    let mut idx_to_global_names: HashMap<usize, Vec<String>> = HashMap::new();
    for (name, idx) in &builtins.global_values {
        let entry = idx_to_global_names.entry(idx.as_usize()).or_default();
        if !entry.iter().any(|n| n == name.as_str()) {
            entry.push(name.to_string());
        }
    }
    for (name, idx) in &builtins.global_types {
        let entry = idx_to_global_names.entry(idx.as_usize()).or_default();
        if !entry.iter().any(|n| n == name.as_str()) {
            entry.push(name.to_string());
        }
    }

    let mut conv = SigConverter::new(
        &builtins.module_refs,
        &builtins.local_defs,
        &builtins.remote_refs,
        &builtins.pattern_defs,
        &builtins.patterns,
        true,
        true,
        Some(&bref_names),
    );
    let stmts = conv.convert_builtins(builtins, &idx_to_global_names);
    let synth_text = conv.synth_text.into_inner();
    let source_file = build_ambient_source_file(
        file_name,
        &synth_text,
        stmts,
        conv.has_dynamic_import,
        false,
    );

    let mut augmented_files = FxHashMap::default();
    let mut augmented_file_keys = FxHashMap::default();
    for (file_key, mod_def) in &builtins.augmented_modules {
        let norm_name = normalize_tsrs_file_name(&file_key.to_absolute());
        let mut aug_conv = SigConverter::new(
            &builtins.module_refs,
            &builtins.local_defs,
            &builtins.remote_refs,
            &builtins.pattern_defs,
            &builtins.patterns,
            false,
            true,
            Some(&bref_names),
        );
        let aug_stmts = aug_conv.convert_augmented_module(mod_def, &idx_to_global_names);
        let aug_text = aug_conv.synth_text.into_inner();
        let aug_sf = build_ambient_source_file(
            &norm_name,
            &aug_text,
            aug_stmts,
            aug_conv.has_dynamic_import,
            true,
        );
        augmented_files.insert(norm_name.clone(), aug_sf);
        augmented_file_keys.insert(norm_name, file_key.dupe());
    }

    ConvertedBuiltins {
        source_file,
        augmented_files,
        augmented_file_keys,
        builtin_module_refs,
    }
}

fn build_ambient_source_file(
    file_name: &str,
    synth_text: &str,
    stmts: Vec<P<Node>>,
    has_dynamic_import: bool,
    force_external_if_empty_exports: bool,
) -> P<SourceFile> {
    let factory = NodeFactory::default();
    let norm_name = normalize_tsrs_file_name(file_name);
    let path = tsrs_path_of(&norm_name);
    let parse_opts = SourceFileParseOptions {
        file_name: norm_name,
        path,
        ..Default::default()
    };
    let mut final_stmts = stmts;
    // Ensure a module signature with zero exports is still treated as an external module by tsrs_binder.
    if force_external_if_empty_exports && !has_top_level_module_indicator(&final_stmts) {
        let empty_exports = factory.new_named_exports(factory.new_node_list(Vec::new()));
        let export_decl =
            factory.new_export_declaration(None, false, Some(empty_exports), None, None);
        final_stmts.push(export_decl);
    }
    let stmt_list = factory.new_node_list(final_stmts);
    let text_len = synth_text.len() as u32;
    let eof = factory.new_token(Kind::EndOfFile);
    eof.set_loc(TextRange::new(text_len, text_len));
    let sf_node =
        factory.new_source_file(parse_opts.clone(), alloc_str(synth_text), stmt_list, eof);
    let extra_flags = if has_dynamic_import {
        NodeFlags::PossiblyContainsDynamicImport
    } else {
        NodeFlags::None
    };
    finish_and_bind_source_file(
        sf_node,
        ScriptKind::TS,
        true,
        extra_flags,
        &parse_opts,
        Vec::new(),
    )
}

fn has_top_level_module_indicator(stmts: &[P<Node>]) -> bool {
    stmts
        .iter()
        .any(|&s| tsrs_ast::is_external_module_indicator(s))
}

struct SigConverter<'a> {
    f: NodeFactory,
    module_refs: &'a Table<Userland>,
    module_ref_overrides: Option<&'a [String]>,
    local_defs: &'a Table<pack::PackedDef<Index<Loc>>>,
    remote_refs: &'a Table<pack::RemoteRef<Index<Loc>>>,
    pattern_defs: &'a Table<pack::Packed<Index<Loc>>>,
    patterns: &'a Table<pack::Pattern<Index<Loc>>>,
    is_global_scope: bool,
    demand_track: bool,
    pending_local_defs: RefCell<VecDeque<usize>>,
    seen_local_defs: RefCell<HashSet<usize>>,
    /// `local_defs` indices borrowed from global `lib.d.ts` (never emitted or merged locally in
    /// an augmented module `SourceFile`).
    borrowed_global_defs: HashSet<usize>,
    used_remote_refs: RefCell<BTreeSet<usize>>,
    /// Canonical declaration identifier for each `local_defs[i]`.
    local_def_names: Vec<String>,
    /// Canonical identifier for each `remote_refs[i]`.
    remote_ref_names: Vec<String>,
    /// Counter for fresh synthetic helper declarations emitted while translating types.
    temp_counter: usize,
    /// Extra helper statements accumulated while converting types (e.g. `typeof` of anonymous expressions).
    extra_stmts: Vec<P<Node>>,
    /// Active `infer U` type parameters during conditional `extends` type conversion.
    active_infer_params: Vec<(String, Option<P<Node>>, bool)>,
    has_dynamic_import: bool,
    /// Recursion guard for inlining `local_defs` into namespaces/CJS modules.
    /// Top-level `local_def` indices that are canonically hosted inside a `declare namespace`
    /// block (`member_idx -> (root_ns_idx, "ns.member")`), preventing duplicate top-level copies.
    namespace_member_owner: HashMap<usize, (usize, String)>,
    /// Stack of enclosing namespace names while emitting namespace bodies.
    current_ns_path: Vec<String>,
    /// Owned namespace-member `local_def` indices already emitted in their canonical namespace.
    emitted_owned_defs: HashSet<usize>,
    inlining_defs: HashSet<usize>,
    /// Recursion depth guard for `convert_packed` on cyclic type signatures.
    packed_depth: usize,
    /// Backing source text for synthetic identifiers so `tsrs_printer` prints real symbol names.
    synth_text: RefCell<String>,
}

impl<'a> SigConverter<'a> {
    fn new(
        module_refs: &'a Table<Userland>,
        local_defs: &'a Table<pack::PackedDef<Index<Loc>>>,
        remote_refs: &'a Table<pack::RemoteRef<Index<Loc>>>,
        pattern_defs: &'a Table<pack::Packed<Index<Loc>>>,
        patterns: &'a Table<pack::Pattern<Index<Loc>>>,
        is_global_scope: bool,
        demand_track: bool,
        module_ref_overrides: Option<&'a [String]>,
    ) -> Self {
        let local_def_names: Vec<String> = (0..local_defs.len())
            .map(|i| {
                if is_global_scope {
                    let def = local_defs.get(Index::<pack::PackedDef<Index<Loc>>>::new(i));
                    sanitize_or_keep_name(def.name().as_str(), i)
                } else {
                    format!("__sig_d_{i}")
                }
            })
            .collect();
        let remote_ref_names: Vec<String> = (0..remote_refs.len())
            .map(|i| {
                if is_global_scope {
                    format!("__b_r_{i}")
                } else {
                    format!("__sig_r_{i}")
                }
            })
            .collect();
        Self {
            f: NodeFactory::default(),
            module_refs,
            module_ref_overrides,
            local_defs,
            remote_refs,
            pattern_defs,
            patterns,
            is_global_scope,
            demand_track,
            pending_local_defs: RefCell::new(VecDeque::new()),
            seen_local_defs: RefCell::new(HashSet::new()),
            borrowed_global_defs: HashSet::new(),
            used_remote_refs: RefCell::new(BTreeSet::new()),
            local_def_names,
            remote_ref_names,
            temp_counter: 0,
            extra_stmts: Vec::new(),
            active_infer_params: Vec::new(),
            has_dynamic_import: false,
            namespace_member_owner: HashMap::new(),
            current_ns_path: Vec::new(),
            emitted_owned_defs: HashSet::new(),
            inlining_defs: HashSet::new(),
            packed_depth: 0,
            synth_text: RefCell::new(String::from(";")),
        }
    }

    fn local_def_name(&self, idx: usize) -> String {
        if self.demand_track {
            let target = self
                .namespace_member_owner
                .get(&idx)
                .map_or(idx, |(root, _)| *root);
            if self.seen_local_defs.borrow_mut().insert(target) {
                self.pending_local_defs.borrow_mut().push_back(target);
            }
        }
        self.local_def_names[idx].clone()
    }

    fn entity_name(&self, name: &str) -> P<Node> {
        let mut parts = name.split('.');
        let first = parts.next().unwrap_or(name);
        let mut acc = self.ident(first);
        for part in parts {
            acc = self.f.new_qualified_name(acc, self.ident(part));
        }
        acc
    }

    fn value_expr(&self, name: &str) -> P<Node> {
        let mut parts = name.split('.');
        let first = parts.next().unwrap_or(name);
        let mut acc = self.ident(first);
        for part in parts {
            acc =
                self.f
                    .new_property_access_expression(acc, None, self.ident(part), NodeFlags::None);
        }
        acc
    }

    fn is_valid_ts_ident(s: &str) -> bool {
        let mut chars = s.chars();
        let Some(first) = chars.next() else {
            return false;
        };
        if !(first.is_ascii_alphabetic() || first == '_' || first == '$') {
            return false;
        }
        if !chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$') {
            return false;
        }
        !matches!(
            s,
            "break"
                | "case"
                | "catch"
                | "class"
                | "const"
                | "continue"
                | "debugger"
                | "default"
                | "delete"
                | "do"
                | "else"
                | "enum"
                | "export"
                | "extends"
                | "false"
                | "finally"
                | "for"
                | "function"
                | "if"
                | "import"
                | "in"
                | "instanceof"
                | "new"
                | "null"
                | "return"
                | "super"
                | "switch"
                | "this"
                | "throw"
                | "true"
                | "try"
                | "typeof"
                | "var"
                | "void"
                | "while"
                | "with"
                | "implements"
                | "interface"
                | "let"
                | "package"
                | "private"
                | "protected"
                | "public"
                | "static"
                | "yield"
                | "await"
        )
    }

    fn index_namespace_members(&mut self, module_kinds: &[&pack::ModuleKind<Index<Loc>>]) {
        let mut pinned: HashSet<usize> = HashSet::new();
        pinned.extend(self.borrowed_global_defs.iter().copied());
        pinned.extend(self.seen_local_defs.borrow().iter().copied());
        for &mk in module_kinds {
            match mk {
                pack::ModuleKind::ESModule {
                    type_exports,
                    exports,
                    ts_pending,
                    info: _,
                } => {
                    for exp in exports {
                        match exp {
                            pack::Export::ExportBinding(idx) => {
                                pinned.insert(idx.as_usize());
                            }
                            pack::Export::ExportDefault(inner) => {
                                if let pack::Packed::Ref(pack::PackedRef::LocalRef(lr)) = &inner.def
                                {
                                    pinned.insert(lr.index.as_usize());
                                }
                            }
                            pack::Export::ExportDefaultBinding(inner) => {
                                pinned.insert(inner.index.as_usize());
                            }
                            pack::Export::ExportRef(pack::PackedRef::LocalRef(lr)) => {
                                pinned.insert(lr.index.as_usize());
                            }
                            _ => {}
                        }
                    }
                    for te in type_exports {
                        match te {
                            pack::TypeExport::ExportTypeBinding(idx) => {
                                pinned.insert(idx.as_usize());
                            }
                            pack::TypeExport::ExportTypeRef(pack::PackedRef::LocalRef(lr)) => {
                                pinned.insert(lr.index.as_usize());
                            }
                            _ => {}
                        }
                    }
                    for ts_exp in ts_pending {
                        if let pack::TsPendingExport::TsExportRef {
                            ref_: pack::PackedRef::LocalRef(lr),
                            ..
                        } = ts_exp
                        {
                            pinned.insert(lr.index.as_usize());
                        }
                    }
                }
                pack::ModuleKind::CJSModule {
                    type_exports,
                    exports,
                    ..
                } => {
                    if let Some(pack::Packed::Ref(pack::PackedRef::LocalRef(lr))) = exports {
                        pinned.insert(lr.index.as_usize());
                    }
                    if exports.is_none() {
                        for te in type_exports {
                            match te {
                                pack::TypeExport::ExportTypeBinding(idx) => {
                                    pinned.insert(idx.as_usize());
                                }
                                pack::TypeExport::ExportTypeRef(pack::PackedRef::LocalRef(lr)) => {
                                    pinned.insert(lr.index.as_usize());
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }
        }

        // First collect all nested `NamespaceBinding` indices so we start from outermost roots.
        let mut nested_ns: HashSet<usize> = HashSet::new();
        for i in 0..self.local_defs.len() {
            let def = self
                .local_defs
                .get(Index::<pack::PackedDef<Index<Loc>>>::new(i));
            if let Def::NamespaceBinding(ns) = def {
                for (_, packed) in ns.values.values() {
                    if let pack::Packed::Ref(pack::PackedRef::LocalRef(lr)) = packed
                        && matches!(self.local_defs.get(lr.index), Def::NamespaceBinding(_))
                    {
                        nested_ns.insert(lr.index.as_usize());
                    }
                }
                for (_, packed) in ns.types.values() {
                    let lr_idx = match packed {
                        pack::Packed::Ref(pack::PackedRef::LocalRef(lr)) => Some(lr.index),
                        pack::Packed::TyRef(tr) => match tr.as_ref() {
                            pack::TyRef::Unqualified(pack::PackedRef::LocalRef(lr), _) => {
                                Some(lr.index)
                            }
                            _ => None,
                        },
                        _ => None,
                    };
                    if let Some(idx) = lr_idx
                        && matches!(self.local_defs.get(idx), Def::NamespaceBinding(_))
                    {
                        nested_ns.insert(idx.as_usize());
                    }
                }
            }
        }

        let mut visited_ns: HashSet<usize> = HashSet::new();
        for i in 0..self.local_defs.len() {
            if nested_ns.contains(&i) || self.borrowed_global_defs.contains(&i) {
                continue;
            }
            let root_name = self.local_def_names[i].clone();
            if root_name == "globalThis" || root_name.contains('.') {
                continue;
            }
            let def = self
                .local_defs
                .get(Index::<pack::PackedDef<Index<Loc>>>::new(i));
            if matches!(def, Def::NamespaceBinding(_)) {
                self.collect_namespace_owned_members(i, i, &root_name, &pinned, &mut visited_ns);
            }
        }
    }

    fn collect_namespace_owned_members(
        &mut self,
        root_ns_idx: usize,
        ns_idx: usize,
        ns_qname: &str,
        pinned: &HashSet<usize>,
        visited_ns: &mut HashSet<usize>,
    ) {
        if !visited_ns.insert(ns_idx) {
            return;
        }
        let def = self
            .local_defs
            .get(Index::<pack::PackedDef<Index<Loc>>>::new(ns_idx));
        let Def::NamespaceBinding(ns) = def else {
            return;
        };
        let mut child_namespaces: Vec<(usize, String)> = Vec::new();
        for (k, (_, packed)) in &ns.values {
            let member_name = k.as_str();
            if !Self::is_valid_ts_ident(member_name) {
                continue;
            }
            if let pack::Packed::Ref(pack::PackedRef::LocalRef(lr)) = packed {
                let m_idx = lr.index.as_usize();
                let m_def = self.local_defs.get(lr.index);
                let inlined = matches!(
                    m_def,
                    Def::FunBinding(_)
                        | Def::DeclareFun(_)
                        | Def::ClassBinding(_)
                        | Def::DeclareClassBinding(_)
                        | Def::EnumBinding(_)
                        | Def::NamespaceBinding(_)
                );
                if inlined
                    && m_idx != root_ns_idx
                    && !pinned.contains(&m_idx)
                    && !self.namespace_member_owner.contains_key(&m_idx)
                {
                    let qname = format!("{ns_qname}.{member_name}");
                    self.local_def_names[m_idx] = qname.clone();
                    self.namespace_member_owner
                        .insert(m_idx, (root_ns_idx, qname.clone()));
                    if matches!(m_def, Def::NamespaceBinding(_)) {
                        child_namespaces.push((m_idx, qname));
                    }
                }
            }
        }
        for (k, (_, packed)) in &ns.types {
            let member_name = k.as_str();
            if !Self::is_valid_ts_ident(member_name) {
                continue;
            }
            let lr_idx = match packed {
                pack::Packed::Ref(pack::PackedRef::LocalRef(lr)) => Some(lr.index),
                pack::Packed::TyRef(tr) => match tr.as_ref() {
                    pack::TyRef::Unqualified(pack::PackedRef::LocalRef(lr), _) => Some(lr.index),
                    _ => None,
                },
                _ => None,
            };
            if let Some(idx) = lr_idx {
                let m_idx = idx.as_usize();
                let m_def = self.local_defs.get(idx);
                if m_idx != root_ns_idx
                    && !pinned.contains(&m_idx)
                    && !self.namespace_member_owner.contains_key(&m_idx)
                {
                    let qname = format!("{ns_qname}.{member_name}");
                    self.local_def_names[m_idx] = qname.clone();
                    self.namespace_member_owner
                        .insert(m_idx, (root_ns_idx, qname.clone()));
                    if matches!(m_def, Def::NamespaceBinding(_)) {
                        child_namespaces.push((m_idx, qname));
                    }
                }
            }
        }
        for (child_idx, child_qname) in child_namespaces {
            self.collect_namespace_owned_members(
                root_ns_idx,
                child_idx,
                &child_qname,
                pinned,
                visited_ns,
            );
        }
    }

    fn remote_ref_name(&self, idx: usize) -> String {
        if self.demand_track {
            self.used_remote_refs.borrow_mut().insert(idx);
        }
        self.remote_ref_names[idx].clone()
    }

    fn pop_pending_local_def(&self) -> Option<usize> {
        self.pending_local_defs.borrow_mut().pop_front()
    }

    fn fresh_name(&mut self, prefix: &str) -> String {
        let id = self.temp_counter;
        self.temp_counter += 1;
        format!("__sig_{prefix}_{id}")
    }

    fn alloc_synth_text(&self, text: &str) -> TextRange {
        if text.is_empty() {
            return TextRange::synthetic();
        }
        let mut buf = self.synth_text.borrow_mut();
        buf.push(' ');
        let start = buf.len() as u32;
        buf.push_str(text);
        let end = buf.len() as u32;
        TextRange::new(start, end)
    }

    fn ident(&self, name: &str) -> P<Node> {
        let n = self.f.new_identifier(alloc_str(name));
        n.set_loc(self.alloc_synth_text(name));
        n
    }

    fn string_lit(&self, text: &str) -> P<Node> {
        let n = self.f.new_string_literal(alloc_str(text), TokenFlags::None);
        n.set_loc(TextRange::synthetic());
        n
    }

    fn keyword_type(&self, kind: Kind) -> P<Node> {
        let n = self.f.new_keyword_type_node(kind);
        n.set_loc(TextRange::synthetic());
        n
    }

    fn modifiers(&self, kinds: &[Kind]) -> Option<P<ModifierList>> {
        if kinds.is_empty() {
            return None;
        }
        let mods: Vec<P<Node>> = kinds.iter().map(|&k| self.f.new_modifier(k)).collect();
        Some(self.f.new_modifier_list(mods))
    }

    fn node_list(&self, nodes: Vec<P<Node>>) -> P<NodeList> {
        self.f.new_node_list(nodes)
    }

    fn opt_node_list(&self, nodes: Vec<P<Node>>) -> Option<P<NodeList>> {
        if nodes.is_empty() {
            None
        } else {
            Some(self.f.new_node_list(nodes))
        }
    }

    fn module_ref_str(
        &self,
        idx: Index<flow_common::flow_import_specifier::FlowImportSpecifier>,
    ) -> &str {
        if let Some(overrides) = self.module_ref_overrides
            && let Some(spec) = overrides.get(idx.as_usize())
        {
            return spec.as_str();
        }
        self.module_refs
            .get(Index::<Userland>::new(idx.as_usize()))
            .as_str()
    }

    fn userland_ref_str(&self, idx: Index<Userland>) -> &str {
        if let Some(overrides) = self.module_ref_overrides
            && let Some(spec) = overrides.get(idx.as_usize())
        {
            return spec.as_str();
        }
        self.module_refs.get(idx).as_str()
    }

    fn unify_esmodule_value_and_type_names(&mut self, mk: &pack::ModuleKind<Index<Loc>>) {
        if let pack::ModuleKind::ESModule {
            type_exports,
            exports,
            info,
            ..
        } = mk
        {
            let mut val_bindings: HashMap<&str, usize> = HashMap::new();
            for (k, exp) in info.export_keys.iter().zip(exports.iter()) {
                if let pack::Export::ExportBinding(idx) = exp {
                    val_bindings.insert(k.as_str(), idx.as_usize());
                }
            }
            for (k, texp) in info.type_export_keys.iter().zip(type_exports.iter()) {
                if let pack::TypeExport::ExportTypeBinding(t_idx) = texp
                    && let Some(&v_idx) = val_bindings.get(k.as_str())
                    && v_idx != t_idx.as_usize()
                    && !self.borrowed_global_defs.contains(&v_idx)
                    && !self.borrowed_global_defs.contains(&t_idx.as_usize())
                {
                    let shared = self.local_def_names[v_idx].clone();
                    self.local_def_names[t_idx.as_usize()] = shared;
                }
            }
        }
    }

    fn convert_module(&mut self, module: &packed_type_sig::Module<Loc>) -> Vec<P<Node>> {
        // Pre-pass: unify local_def names when an ESModule exports both a value binding and a
        // type binding under the exact same export name (TS declaration merging across value+type).
        if !self.is_global_scope {
            self.unify_esmodule_value_and_type_names(&module.module_kind);
            self.index_namespace_members(&[&module.module_kind]);
        } else {
            self.index_namespace_members(&[]);
        }

        let mut stmts = Vec::new();

        // 1. Remote refs -> import declarations (only in module mode).
        if !self.is_global_scope {
            for i in 0..self.remote_refs.len() {
                let rref = self
                    .remote_refs
                    .get(Index::<pack::RemoteRef<Index<Loc>>>::new(i));
                if let Some(stmt) = self.convert_remote_ref(i, rref) {
                    stmts.push(stmt);
                }
            }
        }

        // 2. Local defs -> ambient declarations (skipping defs canonically hosted inside a
        // `declare namespace` block so interfaces/enums aren't duplicated).
        for i in 0..self.local_defs.len() {
            if self.namespace_member_owner.contains_key(&i) {
                continue;
            }
            let def = self
                .local_defs
                .get(Index::<pack::PackedDef<Index<Loc>>>::new(i));
            let decl_name = self.local_def_names[i].clone();
            let top_level_declare = true;
            let mut def_stmts = self.convert_def(def, &decl_name, top_level_declare, false);
            stmts.append(&mut def_stmts);
        }

        // 3. Exports (only in module mode).
        if !self.is_global_scope {
            let mut export_stmts = self.convert_module_kind(&module.module_kind);
            stmts.append(&mut export_stmts);
        }

        // 4. Global augmentations (`declare global { ... }`).
        if let Some(ga) = &module.global_augmentations {
            let mut ga_body = Vec::new();
            let mut emitted_indices: HashSet<usize> = HashSet::new();
            for (name, idx) in &ga.values {
                let i = idx.as_usize();
                emitted_indices.insert(i);
                let def = self.local_defs.get(*idx);
                ga_body.extend(self.convert_def(def, name.as_str(), false, false));
            }
            for (name, idx) in &ga.types {
                let i = idx.as_usize();
                if emitted_indices.insert(i) {
                    let def = self.local_defs.get(*idx);
                    ga_body.extend(self.convert_def(def, name.as_str(), false, false));
                }
            }
            if !ga_body.is_empty() {
                let block = self.f.new_module_block(self.node_list(ga_body));
                let global_decl = self.f.new_module_declaration(
                    self.modifiers(&[Kind::DeclareKeyword]),
                    Kind::GlobalKeyword,
                    self.ident("global"),
                    None,
                    Some(block),
                );
                stmts.push(global_decl);
            }
        }

        // 5. Module augmentations (`declare module "spec" { ... }`).
        for ma in &module.module_augmentations {
            let spec = self.userland_ref_str(ma.module_ref).to_string();
            let mut ma_body = Vec::new();
            let mut emitted_indices: HashSet<usize> = HashSet::new();
            for (name, idx) in &ma.values {
                let i = idx.as_usize();
                emitted_indices.insert(i);
                let def = self.local_defs.get(*idx);
                ma_body.extend(self.convert_def(def, name.as_str(), false, true));
            }
            for (name, idx) in &ma.types {
                let i = idx.as_usize();
                if emitted_indices.insert(i) {
                    let def = self.local_defs.get(*idx);
                    ma_body.extend(self.convert_def(def, name.as_str(), false, true));
                }
            }
            let block = self.f.new_module_block(self.node_list(ma_body));
            let mod_decl = self.f.new_module_declaration(
                self.modifiers(&[Kind::DeclareKeyword]),
                Kind::ModuleKeyword,
                self.string_lit(&spec),
                None,
                Some(block),
            );
            stmts.push(mod_decl);
        }

        // Prepend any helper statements generated during type conversion.
        if !self.extra_stmts.is_empty() {
            let mut out = std::mem::take(&mut self.extra_stmts);
            out.append(&mut stmts);
            out
        } else {
            stmts
        }
    }

    fn convert_augmented_module(
        &mut self,
        mod_def: &packed_type_sig::ModuleDef<Index<Loc>>,
        idx_to_global_names: &HashMap<usize, Vec<String>>,
    ) -> Vec<P<Node>> {
        // Reuse the real global declaration names from `lib.d.ts` (including `globalThis`, which
        // binds to `tsrs_checker`'s native `globalThis` symbol) for any `local_defs` entry already
        // exposed as a global instead of emitting duplicate module-local shadow copies.
        for (&i, names) in idx_to_global_names {
            if let Some(first) = names.first() {
                self.local_def_names[i] = first.clone();
                self.seen_local_defs.borrow_mut().insert(i);
                self.borrowed_global_defs.insert(i);
            }
        }
        self.unify_esmodule_value_and_type_names(&mod_def.module_kind);
        self.index_namespace_members(&[&mod_def.module_kind]);

        let mut export_stmts = self.convert_module_kind(&mod_def.module_kind);

        let mut def_stmts = Vec::new();
        while let Some(i) = self.pop_pending_local_def() {
            let def = self
                .local_defs
                .get(Index::<pack::PackedDef<Index<Loc>>>::new(i));
            let decl_name = self.local_def_names[i].clone();
            def_stmts.extend(self.convert_def(def, &decl_name, true, false));
        }

        let used_remotes: Vec<usize> = self.used_remote_refs.borrow().iter().copied().collect();
        let mut stmts = Vec::new();
        for i in used_remotes {
            let rref = self
                .remote_refs
                .get(Index::<pack::RemoteRef<Index<Loc>>>::new(i));
            if let Some(stmt) = self.convert_remote_ref(i, rref) {
                stmts.push(stmt);
            }
        }
        if !self.extra_stmts.is_empty() {
            stmts.extend(std::mem::take(&mut self.extra_stmts));
        }
        stmts.append(&mut def_stmts);
        stmts.append(&mut export_stmts);
        stmts
    }

    fn convert_global_remote_ref(&mut self, idx: usize) -> Vec<P<Node>> {
        let local_name = self.remote_ref_names[idx].clone();
        let rref = self
            .remote_refs
            .get(Index::<pack::RemoteRef<Index<Loc>>>::new(idx));
        let mut out = Vec::new();
        match rref {
            pack::RemoteRef::ImportType { index, remote, .. } => {
                self.has_dynamic_import = true;
                let spec = self.module_ref_str(*index).to_string();
                let arg = self.f.new_literal_type_node(self.string_lit(&spec));
                let qual = self.ident(remote.as_str());
                let imp = self
                    .f
                    .new_import_type_node(false, arg, None, Some(qual), None);
                out.push(self.f.new_type_alias_declaration(
                    None,
                    self.ident(&local_name),
                    None,
                    Some(imp),
                ));
            }
            pack::RemoteRef::ImportTypeNs { index, .. } => {
                self.has_dynamic_import = true;
                let spec = self.module_ref_str(*index).to_string();
                let arg = self.f.new_literal_type_node(self.string_lit(&spec));
                let imp = self.f.new_import_type_node(false, arg, None, None, None);
                out.push(self.f.new_type_alias_declaration(
                    None,
                    self.ident(&local_name),
                    None,
                    Some(imp),
                ));
            }
            pack::RemoteRef::Import { index, remote, .. }
            | pack::RemoteRef::ImportTypeof { index, remote, .. } => {
                self.has_dynamic_import = true;
                let spec = self.module_ref_str(*index).to_string();
                let arg_val = self.f.new_literal_type_node(self.string_lit(&spec));
                let qual_val = self.ident(remote.as_str());
                let val_ty = self
                    .f
                    .new_import_type_node(true, arg_val, None, Some(qual_val), None);
                out.push(self.make_var_decl(&local_name, val_ty, true, false));
                let arg_ty = self.f.new_literal_type_node(self.string_lit(&spec));
                let qual_ty = self.ident(remote.as_str());
                let ty = self
                    .f
                    .new_import_type_node(false, arg_ty, None, Some(qual_ty), None);
                out.push(self.f.new_type_alias_declaration(
                    None,
                    self.ident(&local_name),
                    None,
                    Some(ty),
                ));
            }
            pack::RemoteRef::ImportNs { index, .. }
            | pack::RemoteRef::ImportTypeofNs { index, .. } => {
                self.has_dynamic_import = true;
                let spec = self.module_ref_str(*index).to_string();
                let arg_val = self.f.new_literal_type_node(self.string_lit(&spec));
                let val_ty = self.f.new_import_type_node(true, arg_val, None, None, None);
                out.push(self.make_var_decl(&local_name, val_ty, true, false));
                let arg_ty = self.f.new_literal_type_node(self.string_lit(&spec));
                let ty = self.f.new_import_type_node(false, arg_ty, None, None, None);
                out.push(self.f.new_type_alias_declaration(
                    None,
                    self.ident(&local_name),
                    None,
                    Some(ty),
                ));
            }
        }
        out
    }

    fn convert_builtins(
        &mut self,
        builtins: &packed_type_sig::Builtins<Loc>,
        idx_to_global_names: &HashMap<usize, Vec<String>>,
    ) -> Vec<P<Node>> {
        // Set canonical name for LocalRef resolution.
        for i in 0..self.local_defs.len() {
            if let Some(names) = idx_to_global_names.get(&i) {
                self.local_def_names[i] = names[0].clone();
            } else {
                self.local_def_names[i] = format!("__b_d_{i}");
            }
        }

        let mut stmts = Vec::new();

        // Emit exposed global_values/global_types first and mark them seen so the demand queue
        // only pulls in helper defs reachable from globals, global_modules, and UMD globals
        // (leaving augmented-module-private defs inside their own augmented SourceFiles).
        // Skip `globalThis`: Flow synthesizes a self-referential `globalThis` namespace containing all globals,
        // whereas `tsrs_checker` builds the `globalThis` builtin symbol natively (merging a duplicate
        // `declare namespace globalThis` creates a parent cycle in `get_fully_qualified_name`).
        let mut global_indices: Vec<usize> = idx_to_global_names.keys().copied().collect();
        global_indices.sort_unstable();
        // Pre-bind UMD CJS local_def targets (`export as namespace React; export = React;`) to
        // their UMD global name BEFORE `index_namespace_members` so their members are canonically
        // hosted directly inside `declare namespace React` without duplicate `__b_d_*` copies.
        let mut umd_bound_indices: HashSet<usize> = HashSet::new();
        for (umd_name, mod_def) in &builtins.global_umd_modules {
            let umd_str = umd_name.as_str();
            if umd_str == "globalThis" {
                continue;
            }
            if let pack::ModuleKind::CJSModule {
                exports: Some(pack::Packed::Ref(pack::PackedRef::LocalRef(lr))),
                ..
            } = &mod_def.module_kind
            {
                let idx_u = lr.index.as_usize();
                if !idx_to_global_names.contains_key(&idx_u)
                    && !idx_to_global_names
                        .values()
                        .any(|ns| ns.iter().any(|n| n == umd_str))
                    && umd_bound_indices.insert(idx_u)
                {
                    self.local_def_names[idx_u] = umd_str.to_string();
                }
            }
        }
        // Pre-mark every exposed global index (including UMD globals) as seen BEFORE converting
        // any def so a lower-indexed global referencing a higher-indexed global never queues a
        // duplicate emission in the drain.
        {
            let mut seen = self.seen_local_defs.borrow_mut();
            for &i in &global_indices {
                seen.insert(i);
            }
            for &i in &umd_bound_indices {
                seen.insert(i);
            }
        }
        let global_module_kinds: Vec<&pack::ModuleKind<Index<Loc>>> = builtins
            .global_modules
            .values()
            .map(|m| &m.module_kind)
            .collect();
        self.index_namespace_members(&global_module_kinds);
        for i in global_indices {
            let def = self
                .local_defs
                .get(Index::<pack::PackedDef<Index<Loc>>>::new(i));
            if let Some(names) = idx_to_global_names.get(&i) {
                for name in names {
                    if name == "globalThis" {
                        continue;
                    }
                    stmts.extend(self.convert_def(def, name, true, false));
                }
            }
        }

        // Emit `declare module "name" { ... }` from global_modules.
        for (mod_name, mod_def) in &builtins.global_modules {
            let mod_stmts = self.convert_module_kind(&mod_def.module_kind);
            let block = self.f.new_module_block(self.node_list(mod_stmts));
            let decl = self.f.new_module_declaration(
                self.modifiers(&[Kind::DeclareKeyword]),
                Kind::ModuleKeyword,
                self.string_lit(mod_name.as_str()),
                None,
                Some(block),
            );
            stmts.push(decl);
        }

        // Emit UMD globals (`export as namespace Name`) as valid top-level declarations
        // (never putting `export =` / `export { ... }` inside a `declare namespace` block).
        for (umd_name, mod_def) in &builtins.global_umd_modules {
            let umd_str = umd_name.as_str();
            if umd_str == "globalThis" {
                continue;
            }
            match &mod_def.module_kind {
                pack::ModuleKind::CJSModule {
                    exports,
                    type_exports,
                    info,
                } => {
                    if let Some(pack::Packed::Ref(pack::PackedRef::LocalRef(lr))) = exports {
                        let def = self.local_defs.get(lr.index);
                        if self.inlining_defs.insert(lr.index.as_usize()) {
                            stmts.extend(self.convert_def(def, umd_str, true, false));
                            self.inlining_defs.remove(&lr.index.as_usize());
                        }
                    } else if let Some(exp_packed) = exports {
                        let ty = self.convert_packed(exp_packed);
                        stmts.push(self.make_var_decl(umd_str, ty, true, false));
                    }
                    if !type_exports.is_empty() {
                        let mut ns_body = Vec::new();
                        self.current_ns_path.push(umd_str.to_string());
                        for (k, te) in info.type_export_keys.iter().zip(type_exports.iter()) {
                            self.push_type_export_into_namespace(k.as_str(), te, &mut ns_body);
                        }
                        self.current_ns_path.pop();
                        let block = self.f.new_module_block(self.node_list(ns_body));
                        stmts.push(self.f.new_module_declaration(
                            self.modifiers(&[Kind::DeclareKeyword]),
                            Kind::NamespaceKeyword,
                            self.ident(umd_str),
                            None,
                            Some(block),
                        ));
                    }
                }
                pack::ModuleKind::ESModule {
                    exports,
                    type_exports,
                    info,
                    ..
                } => {
                    let mut ns_body = Vec::new();
                    self.current_ns_path.push(umd_str.to_string());
                    for (k, exp) in info.export_keys.iter().zip(exports.iter()) {
                        if !Self::is_valid_ts_ident(k.as_str()) {
                            continue;
                        }
                        match exp {
                            pack::Export::ExportBinding(idx) => {
                                let def = self.local_defs.get(*idx);
                                if self.inlining_defs.insert(idx.as_usize()) {
                                    ns_body.extend(self.convert_def(def, k.as_str(), false, true));
                                    self.inlining_defs.remove(&idx.as_usize());
                                }
                            }
                            pack::Export::ExportRef(r) => {
                                let ty = self.f.new_type_query_node(
                                    self.entity_name(&self.resolve_packed_ref_name(r)),
                                    None,
                                );
                                ns_body.push(self.make_var_decl(k.as_str(), ty, false, true));
                            }
                            pack::Export::ExportFrom(r_idx) => {
                                let ty = self.f.new_type_query_node(
                                    self.entity_name(&self.remote_ref_name(r_idx.as_usize())),
                                    None,
                                );
                                ns_body.push(self.make_var_decl(k.as_str(), ty, false, true));
                            }
                            _ => {}
                        }
                    }
                    for (k, te) in info.type_export_keys.iter().zip(type_exports.iter()) {
                        if Self::is_valid_ts_ident(k.as_str()) {
                            self.push_type_export_into_namespace(k.as_str(), te, &mut ns_body);
                        }
                    }
                    self.current_ns_path.pop();
                    let block = self.f.new_module_block(self.node_list(ns_body));
                    stmts.push(self.f.new_module_declaration(
                        self.modifiers(&[Kind::DeclareKeyword]),
                        Kind::NamespaceKeyword,
                        self.ident(umd_str),
                        None,
                        Some(block),
                    ));
                }
            }
        }

        // Drain transitively referenced internal helper defs.
        while let Some(i) = self.pop_pending_local_def() {
            let def = self
                .local_defs
                .get(Index::<pack::PackedDef<Index<Loc>>>::new(i));
            let name = self.local_def_names[i].clone();
            if name == "globalThis" {
                continue;
            }
            stmts.extend(self.convert_def(def, &name, true, false));
        }

        // Emit global `import(...)` aliases for any remote refs used in globals/global_modules
        // (without top-level `import` statements, keeping `lib.d.ts` a global script).
        let used_remotes: Vec<usize> = self.used_remote_refs.borrow().iter().copied().collect();
        let mut prefix = Vec::new();
        for i in used_remotes {
            prefix.extend(self.convert_global_remote_ref(i));
        }
        if !self.extra_stmts.is_empty() {
            prefix.extend(std::mem::take(&mut self.extra_stmts));
        }
        if !prefix.is_empty() {
            prefix.append(&mut stmts);
            prefix
        } else {
            stmts
        }
    }

    fn convert_remote_ref(
        &self,
        idx: usize,
        rref: &pack::RemoteRef<Index<Loc>>,
    ) -> Option<P<Node>> {
        let local_name = &self.remote_ref_names[idx];
        let local_id = self.ident(local_name);
        match rref {
            pack::RemoteRef::Import { index, remote, .. }
            | pack::RemoteRef::ImportTypeof { index, remote, .. } => {
                let spec = self.module_ref_str(*index);
                let clause = if remote.as_str() == "default" {
                    self.f
                        .new_import_clause(Kind::Unknown, Some(local_id), None)
                } else {
                    let ispec = self.f.new_import_specifier(
                        false,
                        Some(self.ident(remote.as_str())),
                        local_id,
                    );
                    let named = self.f.new_named_imports(self.node_list(vec![ispec]));
                    self.f.new_import_clause(Kind::Unknown, None, Some(named))
                };
                Some(
                    self.f
                        .new_import_declaration(None, Some(clause), self.string_lit(spec), None),
                )
            }
            pack::RemoteRef::ImportType { index, remote, .. } => {
                let spec = self.module_ref_str(*index);
                let clause = if remote.as_str() == "default" {
                    self.f
                        .new_import_clause(Kind::TypeKeyword, Some(local_id), None)
                } else {
                    let ispec = self.f.new_import_specifier(
                        false,
                        Some(self.ident(remote.as_str())),
                        local_id,
                    );
                    let named = self.f.new_named_imports(self.node_list(vec![ispec]));
                    self.f
                        .new_import_clause(Kind::TypeKeyword, None, Some(named))
                };
                Some(
                    self.f
                        .new_import_declaration(None, Some(clause), self.string_lit(spec), None),
                )
            }
            pack::RemoteRef::ImportNs { index, .. }
            | pack::RemoteRef::ImportTypeofNs { index, .. } => {
                let spec = self.module_ref_str(*index);
                let ns = self.f.new_namespace_import(local_id);
                let clause = self.f.new_import_clause(Kind::Unknown, None, Some(ns));
                Some(
                    self.f
                        .new_import_declaration(None, Some(clause), self.string_lit(spec), None),
                )
            }
            pack::RemoteRef::ImportTypeNs { index, .. } => {
                let spec = self.module_ref_str(*index);
                let ns = self.f.new_namespace_import(local_id);
                let clause = self.f.new_import_clause(Kind::TypeKeyword, None, Some(ns));
                Some(
                    self.f
                        .new_import_declaration(None, Some(clause), self.string_lit(spec), None),
                )
            }
        }
    }

    /// Returns a single identifier safe for `export { <ident> as <name> }`: if `local` is a
    /// dotted namespace-qualified path (`Ns.Member`), emits `import __sig_exp_N = Ns.Member;`,
    /// which preserves value, type (including generics), and namespace meanings together.
    fn exportable_local_ident(&mut self, local: String, stmts: &mut Vec<P<Node>>) -> String {
        if !local.contains('.') {
            return local;
        }
        let tmp = self.fresh_name("exp");
        stmts.push(self.f.new_import_equals_declaration(
            None,
            false,
            self.ident(&tmp),
            self.entity_name(&local),
        ));
        tmp
    }

    fn convert_module_kind(&mut self, mk: &pack::ModuleKind<Index<Loc>>) -> Vec<P<Node>> {
        let mut stmts = Vec::new();
        match mk {
            pack::ModuleKind::ESModule {
                type_exports,
                exports,
                ts_pending,
                info,
            } => {
                let mut emitted_export_names: HashSet<String> = HashSet::new();
                let mut export_specs: Vec<P<Node>> = Vec::new();

                // Map type exports by name so value+type pairs can be handled cleanly.
                let mut type_export_map: BTreeMap<&str, &pack::TypeExport<Index<Loc>>> =
                    BTreeMap::new();
                for (k, te) in info.type_export_keys.iter().zip(type_exports.iter()) {
                    type_export_map.insert(k.as_str(), te);
                }

                // 1. Value exports.
                for (name, exp) in info.export_keys.iter().zip(exports.iter()) {
                    if name.as_str() == "default" {
                        match exp {
                            pack::Export::ExportDefaultBinding(inner) => {
                                let local = self.local_def_name(inner.index.as_usize());
                                stmts.push(self.f.new_export_assignment(
                                    None,
                                    false,
                                    None,
                                    self.value_expr(&local),
                                ));
                            }
                            pack::Export::ExportDefault(inner) => {
                                let tmp = self.fresh_name("default");
                                let ty = self.convert_packed(&inner.def);
                                stmts.push(self.make_var_decl(&tmp, ty, true, false));
                                stmts.push(self.f.new_export_assignment(
                                    None,
                                    false,
                                    None,
                                    self.ident(&tmp),
                                ));
                            }
                            pack::Export::ExportBinding(idx) => {
                                let local = self.local_def_name(idx.as_usize());
                                stmts.push(self.f.new_export_assignment(
                                    None,
                                    false,
                                    None,
                                    self.value_expr(&local),
                                ));
                            }
                            pack::Export::ExportRef(r) => {
                                let local = self.resolve_packed_ref_name(r);
                                stmts.push(self.f.new_export_assignment(
                                    None,
                                    false,
                                    None,
                                    self.value_expr(&local),
                                ));
                            }
                            pack::Export::ExportFrom(r_idx) => {
                                let local = self.remote_ref_name(r_idx.as_usize());
                                stmts.push(self.f.new_export_assignment(
                                    None,
                                    false,
                                    None,
                                    self.ident(&local),
                                ));
                            }
                        }
                        // Ensure any paired default type export (e.g. `const Foo = 1; interface Foo {}; export { Foo as default }`)
                        // is also queued under demand-tracking.
                        if let Some(te) = type_export_map.get("default") {
                            let _ = self.resolve_type_export_name(te);
                        }
                        emitted_export_names.insert("default".to_string());
                        continue;
                    }

                    let val_local = match exp {
                        pack::Export::ExportBinding(idx) => self.local_def_name(idx.as_usize()),
                        pack::Export::ExportRef(r) => self.resolve_packed_ref_name(r),
                        pack::Export::ExportFrom(r_idx) => self.remote_ref_name(r_idx.as_usize()),
                        pack::Export::ExportDefaultBinding(inner) => {
                            self.local_def_name(inner.index.as_usize())
                        }
                        pack::Export::ExportDefault(inner) => {
                            let tmp = self.fresh_name("exp");
                            let ty = self.convert_packed(&inner.def);
                            stmts.push(self.make_var_decl(&tmp, ty, true, false));
                            tmp
                        }
                    };

                    // Check if there is also a type export with the same name pointing to a different symbol.
                    if let Some(te) = type_export_map.get(name.as_str()) {
                        let ty_local = self.resolve_type_export_name(te);
                        if ty_local != val_local {
                            // Merge value + type under one synthetic name so TS gets both meanings.
                            let merged = self.fresh_name("merged_exp");
                            let val_tq = self
                                .f
                                .new_type_query_node(self.entity_name(&val_local), None);
                            stmts.push(self.make_var_decl(&merged, val_tq, true, false));
                            let ty_ref = self
                                .f
                                .new_type_reference_node(self.entity_name(&ty_local), None);
                            stmts.push(self.f.new_type_alias_declaration(
                                None,
                                self.ident(&merged),
                                None,
                                Some(ty_ref),
                            ));
                            export_specs.push(self.f.new_export_specifier(
                                false,
                                Some(self.ident(&merged)),
                                self.ident(name.as_str()),
                            ));
                            emitted_export_names.insert(name.to_string());
                            continue;
                        }
                    }

                    let val_ident = self.exportable_local_ident(val_local, &mut stmts);
                    export_specs.push(self.f.new_export_specifier(
                        false,
                        Some(self.ident(&val_ident)),
                        self.ident(name.as_str()),
                    ));
                    emitted_export_names.insert(name.to_string());
                }

                // 2. Remaining type-only exports.
                for (name, te) in info.type_export_keys.iter().zip(type_exports.iter()) {
                    if emitted_export_names.contains(name.as_str()) {
                        continue;
                    }
                    let local = self.resolve_type_export_name(te);
                    let ty_ident = self.exportable_local_ident(local, &mut stmts);
                    export_specs.push(self.f.new_export_specifier(
                        true,
                        Some(self.ident(&ty_ident)),
                        self.ident(name.as_str()),
                    ));
                    emitted_export_names.insert(name.to_string());
                }

                // 3. TS pending exports (`export { x as y }` / `export { x as y } from "m"`).
                for (name, pending) in info.ts_pending_keys.iter().zip(ts_pending.iter()) {
                    if emitted_export_names.contains(name.as_str()) {
                        continue;
                    }
                    match pending {
                        pack::TsPendingExport::TsExportRef { ref_, .. } => {
                            let local = self.resolve_packed_ref_name(ref_);
                            let exp_ident = self.exportable_local_ident(local, &mut stmts);
                            export_specs.push(self.f.new_export_specifier(
                                false,
                                Some(self.ident(&exp_ident)),
                                self.ident(name.as_str()),
                            ));
                        }
                        pack::TsPendingExport::TsExportFrom {
                            mref, remote_name, ..
                        } => {
                            let spec_str = self.module_ref_str(*mref);
                            let prop_name = if remote_name.as_str() == name.as_str() {
                                None
                            } else {
                                Some(self.ident(remote_name.as_str()))
                            };
                            let es = self.f.new_export_specifier(
                                false,
                                prop_name,
                                self.ident(name.as_str()),
                            );
                            let named = self.f.new_named_exports(self.node_list(vec![es]));
                            stmts.push(self.f.new_export_declaration(
                                None,
                                false,
                                Some(named),
                                Some(self.string_lit(spec_str)),
                                None,
                            ));
                        }
                    }
                    emitted_export_names.insert(name.to_string());
                }

                if !export_specs.is_empty() {
                    let named = self.f.new_named_exports(self.node_list(export_specs));
                    stmts.push(
                        self.f
                            .new_export_declaration(None, false, Some(named), None, None),
                    );
                }

                // 4. Star re-exports.
                for (_, mref_idx) in &info.stars {
                    let spec = self.module_ref_str(*mref_idx);
                    stmts.push(self.f.new_export_declaration(
                        None,
                        false,
                        None,
                        Some(self.string_lit(spec)),
                        None,
                    ));
                }
                for (_, mref_idx) in &info.type_stars {
                    let spec = self.module_ref_str(*mref_idx);
                    stmts.push(self.f.new_export_declaration(
                        None,
                        true,
                        None,
                        Some(self.string_lit(spec)),
                        None,
                    ));
                }
            }
            pack::ModuleKind::CJSModule {
                type_exports,
                exports,
                info,
            } => {
                // Flow packs a type-only ES module (e.g. a `.d.ts` with only `export interface`
                // / `export type` and no value exports) as `CJSModule { exports: None, .. }`.
                // Emitting `export = __sig_cjs_0` for it breaks `export * from "..."` consumers
                // with TS2498 (`Module uses 'export =' and cannot be used with 'export *'`); emit
                // standard ES named type exports instead (in both external and ambient modules).
                if exports.is_none() {
                    let mut export_specs = Vec::new();
                    for (name, te) in info.type_export_keys.iter().zip(type_exports.iter()) {
                        let is_external_or_global = match te {
                            pack::TypeExport::ExportTypeRef(pack::PackedRef::BuiltinRef(_)) => true,
                            pack::TypeExport::ExportTypeRef(pack::PackedRef::LocalRef(lr)) => {
                                self.borrowed_global_defs.contains(&lr.index.as_usize())
                            }
                            pack::TypeExport::ExportTypeBinding(idx) => {
                                self.borrowed_global_defs.contains(&idx.as_usize())
                            }
                            _ => false,
                        };
                        if self.is_global_scope || is_external_or_global {
                            self.push_type_export_into_namespace(name.as_str(), te, &mut stmts);
                        } else {
                            let local = self.resolve_type_export_name(te);
                            let ty_ident = self.exportable_local_ident(local, &mut stmts);
                            export_specs.push(self.f.new_export_specifier(
                                true,
                                Some(self.ident(&ty_ident)),
                                self.ident(name.as_str()),
                            ));
                        }
                    }
                    if !export_specs.is_empty() {
                        let named = self.f.new_named_exports(self.node_list(export_specs));
                        stmts.push(self.f.new_export_declaration(
                            None,
                            false,
                            Some(named),
                            None,
                            None,
                        ));
                    } else if stmts.is_empty() && info.type_stars.is_empty() {
                        let named = self.f.new_named_exports(self.node_list(Vec::new()));
                        stmts.push(self.f.new_export_declaration(
                            None,
                            false,
                            Some(named),
                            None,
                            None,
                        ));
                    }
                    for (_, mref_idx) in &info.type_stars {
                        let spec = self.module_ref_str(*mref_idx);
                        stmts.push(self.f.new_export_declaration(
                            None,
                            true,
                            None,
                            Some(self.string_lit(spec)),
                            None,
                        ));
                    }
                    return stmts;
                }
                let mut cjs_target: Option<String> = None;
                let mut cjs_val_name: Option<String> = None;
                if let Some(exp_packed) = exports {
                    // When exporting a LocalRef directly in an external module (or with no
                    // separate type_exports), merge any type_exports directly onto that LocalRef
                    // namespace so internal self-references (e.g. `React.HTMLAttributes` inside
                    // `React.JSX.IntrinsicElements`) see the merged/augmented declarations too.
                    // Avoid merging directly onto a borrowed global def (would shadow the global)
                    // or onto a variable def when type_exports contain instantiated declarations
                    // (`declare var` + instantiated `declare namespace` conflicts in tsrs_binder).
                    let can_merge_directly = |lr_idx: usize| -> bool {
                        if type_exports.is_empty() {
                            return true;
                        }
                        if self.is_global_scope || self.borrowed_global_defs.contains(&lr_idx) {
                            return false;
                        }
                        let def = self
                            .local_defs
                            .get(Index::<pack::PackedDef<Index<Loc>>>::new(lr_idx));
                        let is_var_like = matches!(
                            def,
                            Def::Variable(_)
                                | Def::ComponentBinding(_)
                                | Def::Parameter(_)
                                | Def::DeclareClassBinding(_)
                        );
                        if !is_var_like {
                            return true;
                        }
                        // Uninstantiated type-only namespaces merge cleanly with `declare var`.
                        !type_exports.iter().any(|te| {
                            let idx = match te {
                                pack::TypeExport::ExportTypeBinding(idx) => Some(*idx),
                                pack::TypeExport::ExportTypeRef(pack::PackedRef::LocalRef(lr)) => {
                                    Some(lr.index)
                                }
                                _ => None,
                            };
                            idx.is_some_and(|i| {
                                matches!(
                                    self.local_defs.get(i),
                                    Def::ClassBinding(_)
                                        | Def::DeclareClassBinding(_)
                                        | Def::EnumBinding(_)
                                        | Def::NamespaceBinding(_)
                                )
                            })
                        })
                    };
                    if let pack::Packed::Ref(pack::PackedRef::LocalRef(lr)) = exp_packed
                        && can_merge_directly(lr.index.as_usize())
                    {
                        let target_name = self.local_def_name(lr.index.as_usize());
                        cjs_val_name = Some(target_name.clone());
                        cjs_target = Some(target_name);
                    } else if let pack::Packed::Ref(pack::PackedRef::LocalRef(lr)) = exp_packed {
                        let cjs_name = self.fresh_name("cjs");
                        let def = self.local_defs.get(lr.index);
                        if self.inlining_defs.insert(lr.index.as_usize()) {
                            stmts.extend(self.convert_def(def, &cjs_name, true, false));
                            self.inlining_defs.remove(&lr.index.as_usize());
                        } else {
                            let ty = self.convert_packed(exp_packed);
                            stmts.push(self.make_var_decl(&cjs_name, ty, true, false));
                        }
                        cjs_val_name = Some(cjs_name.clone());
                        cjs_target = Some(cjs_name);
                    } else if let pack::Packed::Ref(pack::PackedRef::RemoteRef(rr)) = exp_packed {
                        let rref = self.remote_refs.get(rr.index);
                        match rref {
                            pack::RemoteRef::ImportNs { index, .. } => {
                                let spec = self.module_ref_str(*index).to_string();
                                let cjs_name = self.fresh_name("cjs");
                                let ext_ref =
                                    self.f.new_external_module_reference(self.string_lit(&spec));
                                stmts.push(self.f.new_import_equals_declaration(
                                    None,
                                    false,
                                    self.ident(&cjs_name),
                                    ext_ref,
                                ));
                                cjs_val_name = Some(cjs_name.clone());
                                cjs_target = Some(cjs_name);
                            }
                            pack::RemoteRef::Import { index, remote, .. }
                            | pack::RemoteRef::ImportTypeof { index, remote, .. } => {
                                if !self.is_global_scope && type_exports.is_empty() {
                                    let target = self.remote_ref_name(rr.index.as_usize());
                                    cjs_val_name = Some(target.clone());
                                    cjs_target = Some(target);
                                } else {
                                    let spec = self.module_ref_str(*index).to_string();
                                    let remote_str = remote.to_string();
                                    let cjs_name = self.fresh_name("cjs");
                                    let clause = if remote_str == "default" {
                                        self.f.new_import_clause(
                                            Kind::Unknown,
                                            Some(self.ident(&cjs_name)),
                                            None,
                                        )
                                    } else {
                                        let ispec = self.f.new_import_specifier(
                                            false,
                                            Some(self.ident(&remote_str)),
                                            self.ident(&cjs_name),
                                        );
                                        let named =
                                            self.f.new_named_imports(self.node_list(vec![ispec]));
                                        self.f.new_import_clause(Kind::Unknown, None, Some(named))
                                    };
                                    stmts.push(self.f.new_import_declaration(
                                        None,
                                        Some(clause),
                                        self.string_lit(&spec),
                                        None,
                                    ));
                                    cjs_val_name = Some(cjs_name.clone());
                                    cjs_target = Some(cjs_name);
                                }
                            }
                            _ => {
                                let cjs_name = self.fresh_name("cjs");
                                let ty = self.convert_packed(exp_packed);
                                stmts.push(self.make_var_decl(&cjs_name, ty, true, false));
                                cjs_val_name = Some(cjs_name.clone());
                                cjs_target = Some(cjs_name);
                            }
                        }
                    } else {
                        let cjs_name = self.fresh_name("cjs");
                        let ty = self.convert_packed(exp_packed);
                        stmts.push(self.make_var_decl(&cjs_name, ty, true, false));
                        cjs_val_name = Some(cjs_name.clone());
                        cjs_target = Some(cjs_name);
                    }
                }
                if !type_exports.is_empty() {
                    let ns_name = cjs_val_name
                        .or(cjs_target.clone())
                        .unwrap_or_else(|| self.fresh_name("cjs"));
                    let mut ns_body = Vec::new();
                    self.current_ns_path.push(ns_name.clone());
                    for (name, te) in info.type_export_keys.iter().zip(type_exports.iter()) {
                        self.push_type_export_into_namespace(name.as_str(), te, &mut ns_body);
                    }
                    self.current_ns_path.pop();
                    let block = self.f.new_module_block(self.node_list(ns_body));
                    stmts.push(self.f.new_module_declaration(
                        self.modifiers(&[Kind::DeclareKeyword]),
                        Kind::NamespaceKeyword,
                        self.ident(&ns_name),
                        None,
                        Some(block),
                    ));
                    cjs_target = Some(ns_name);
                }
                if let Some(target) = cjs_target {
                    stmts.push(
                        self.f
                            .new_export_assignment(None, true, None, self.ident(&target)),
                    );
                }
                for (_, mref_idx) in &info.type_stars {
                    let spec = self.module_ref_str(*mref_idx);
                    stmts.push(self.f.new_export_declaration(
                        None,
                        true,
                        None,
                        Some(self.string_lit(spec)),
                        None,
                    ));
                }
            }
        }
        stmts
    }

    fn resolve_type_export_name(&self, te: &pack::TypeExport<Index<Loc>>) -> String {
        match te {
            pack::TypeExport::ExportTypeBinding(idx) => self.local_def_name(idx.as_usize()),
            pack::TypeExport::ExportTypeRef(r) => self.resolve_packed_ref_name(r),
            pack::TypeExport::ExportTypeFrom(r_idx) => self.remote_ref_name(r_idx.as_usize()),
        }
    }

    fn resolve_packed_ref_name(&self, r: &pack::PackedRef<Index<Loc>>) -> String {
        match r {
            pack::PackedRef::LocalRef(lr) => self.local_def_name(lr.index.as_usize()),
            pack::PackedRef::RemoteRef(rr) => self.remote_ref_name(rr.index.as_usize()),
            pack::PackedRef::BuiltinRef(br) => br.name.to_string(),
        }
    }

    fn make_var_decl(&self, name: &str, ty: P<Node>, declare: bool, export: bool) -> P<Node> {
        let mut mods = Vec::new();
        if export {
            mods.push(Kind::ExportKeyword);
        }
        if declare {
            mods.push(Kind::DeclareKeyword);
        }
        let decl = self
            .f
            .new_variable_declaration(self.ident(name), None, Some(ty), None);
        let list = self
            .f
            .new_variable_declaration_list(self.node_list(vec![decl]), NodeFlags::None);
        self.f.new_variable_statement(self.modifiers(&mods), list)
    }

    fn can_inline_in_current_ns(&self, idx_u: usize, export_name: &str) -> Option<bool> {
        let Some((_, owner_qname)) = self.namespace_member_owner.get(&idx_u) else {
            return Some(true);
        };
        let mut candidate = self.current_ns_path.join(".");
        if !candidate.is_empty() {
            candidate.push('.');
        }
        candidate.push_str(export_name);
        if owner_qname == &candidate {
            // Canonical location: inline once, skip if already emitted under this same path.
            if self.emitted_owned_defs.contains(&idx_u) {
                None
            } else {
                Some(true)
            }
        } else {
            // Alias in another namespace: reference the canonical qualified name instead of duplicating.
            Some(false)
        }
    }

    fn push_type_export_into_namespace(
        &mut self,
        export_name: &str,
        te: &pack::TypeExport<Index<Loc>>,
        out: &mut Vec<P<Node>>,
    ) {
        let local_idx = match te {
            pack::TypeExport::ExportTypeBinding(idx) => Some(*idx),
            pack::TypeExport::ExportTypeRef(pack::PackedRef::LocalRef(lr)) => Some(lr.index),
            _ => None,
        };
        if let Some(idx) = local_idx {
            let idx_u = idx.as_usize();
            match self.can_inline_in_current_ns(idx_u, export_name) {
                None => return,
                Some(true) if self.inlining_defs.insert(idx_u) => {
                    if self.namespace_member_owner.contains_key(&idx_u) {
                        self.emitted_owned_defs.insert(idx_u);
                    }
                    let def = self.local_defs.get(idx);
                    out.extend(self.convert_def(def, export_name, false, true));
                    self.inlining_defs.remove(&idx_u);
                    return;
                }
                _ => {}
            }
        }
        let local = self.resolve_type_export_name(te);
        out.push(
            self.f.new_type_alias_declaration(
                self.modifiers(&[Kind::ExportKeyword]),
                self.ident(export_name),
                None,
                Some(
                    self.f
                        .new_type_reference_node(self.entity_name(&local), None),
                ),
            ),
        );
    }

    fn push_packed_type_into_namespace(
        &mut self,
        export_name: &str,
        packed: &pack::Packed<Index<Loc>>,
        out: &mut Vec<P<Node>>,
    ) {
        let local_idx = match packed {
            pack::Packed::Ref(pack::PackedRef::LocalRef(lr)) => Some(lr.index),
            pack::Packed::TyRef(tr) => match tr.as_ref() {
                pack::TyRef::Unqualified(pack::PackedRef::LocalRef(lr), _) => Some(lr.index),
                _ => None,
            },
            _ => None,
        };
        if let Some(idx) = local_idx {
            let idx_u = idx.as_usize();
            match self.can_inline_in_current_ns(idx_u, export_name) {
                None => return,
                Some(true) if self.inlining_defs.insert(idx_u) => {
                    if self.namespace_member_owner.contains_key(&idx_u) {
                        self.emitted_owned_defs.insert(idx_u);
                    }
                    let def = self.local_defs.get(idx);
                    out.extend(self.convert_def(def, export_name, false, true));
                    self.inlining_defs.remove(&idx_u);
                    return;
                }
                _ => {}
            }
        }
        let ty = self.convert_packed(packed);
        out.push(self.f.new_type_alias_declaration(
            self.modifiers(&[Kind::ExportKeyword]),
            self.ident(export_name),
            None,
            Some(ty),
        ));
    }

    fn push_packed_value_into_namespace(
        &mut self,
        export_name: &str,
        packed: &pack::Packed<Index<Loc>>,
        out: &mut Vec<P<Node>>,
    ) {
        if let pack::Packed::Ref(pack::PackedRef::LocalRef(lr)) = packed {
            let idx_u = lr.index.as_usize();
            let def = self.local_defs.get(lr.index);
            let should_inline = matches!(
                def,
                Def::FunBinding(_)
                    | Def::DeclareFun(_)
                    | Def::ClassBinding(_)
                    | Def::DeclareClassBinding(_)
                    | Def::EnumBinding(_)
                    | Def::NamespaceBinding(_)
            );
            if should_inline {
                match self.can_inline_in_current_ns(idx_u, export_name) {
                    None => return,
                    Some(true) if self.inlining_defs.insert(idx_u) => {
                        if self.namespace_member_owner.contains_key(&idx_u) {
                            self.emitted_owned_defs.insert(idx_u);
                        }
                        out.extend(self.convert_def(def, export_name, false, true));
                        self.inlining_defs.remove(&idx_u);
                        return;
                    }
                    _ => {}
                }
            }
        }
        let ty = self.convert_packed(packed);
        out.push(self.make_var_decl(export_name, ty, false, true));
    }

    fn emit_namespace_types(
        &mut self,
        name: &str,
        ns_types: &BTreeMap<FlowSmolStr, (Index<Loc>, pack::Packed<Index<Loc>>)>,
        declare: bool,
        export: bool,
    ) -> Option<P<Node>> {
        if ns_types.is_empty() {
            return None;
        }
        let mut body = Vec::new();
        self.current_ns_path.push(name.to_string());
        for (k, (_, packed)) in ns_types {
            self.push_packed_type_into_namespace(k.as_str(), packed, &mut body);
        }
        self.current_ns_path.pop();
        let mut mods = Vec::new();
        if export {
            mods.push(Kind::ExportKeyword);
        }
        if declare {
            mods.push(Kind::DeclareKeyword);
        }
        let block = self.f.new_module_block(self.node_list(body));
        Some(self.f.new_module_declaration(
            self.modifiers(&mods),
            Kind::NamespaceKeyword,
            self.ident(name),
            None,
            Some(block),
        ))
    }

    fn static_prop_is_type_bearing_def(
        &self,
        prop: &InterfaceProp<Index<Loc>, pack::Packed<Index<Loc>>>,
    ) -> Option<Index<pack::PackedDef<Index<Loc>>>> {
        let InterfaceProp::InterfaceField(inner) = prop else {
            return None;
        };
        let pack::Packed::Ref(pack::PackedRef::LocalRef(lr)) = &inner.1 else {
            return None;
        };
        if matches!(
            self.local_defs.get(lr.index),
            Def::ClassBinding(_)
                | Def::DeclareClassBinding(_)
                | Def::EnumBinding(_)
                | Def::NamespaceBinding(_)
        ) {
            Some(lr.index)
        } else {
            None
        }
    }

    fn emit_class_namespace_members(
        &mut self,
        name: &str,
        class_tparams: &TParams<Index<Loc>, pack::Packed<Index<Loc>>>,
        static_props: &BTreeMap<FlowSmolStr, InterfaceProp<Index<Loc>, pack::Packed<Index<Loc>>>>,
        ns_types: &BTreeMap<FlowSmolStr, (Index<Loc>, pack::Packed<Index<Loc>>)>,
        hoist_overlapping_statics: bool,
        declare: bool,
        export: bool,
    ) -> Option<P<Node>> {
        let hoisted_type_bearing: Vec<(
            &FlowSmolStr,
            Index<pack::PackedDef<Index<Loc>>>,
            &pack::Packed<Index<Loc>>,
        )> = if hoist_overlapping_statics {
            static_props
                .iter()
                .filter_map(|(k, prop)| {
                    let idx = self.static_prop_is_type_bearing_def(prop)?;
                    let InterfaceProp::InterfaceField(inner) = prop else {
                        return None;
                    };
                    Some((k, idx, &inner.1))
                })
                .collect()
        } else {
            Vec::new()
        };
        if ns_types.is_empty() && hoisted_type_bearing.is_empty() {
            return None;
        }
        let mut body = Vec::new();
        let mut emitted_keys: HashSet<&str> = HashSet::new();
        self.current_ns_path.push(name.to_string());
        // First emit type-bearing declarations from merged `namespace C { class Sub / enum E / export { C } }`
        // that `flow_type_sig` merged into `static_props` (without duplicating them into `ns_types`).
        for (k, v_idx, value_packed) in hoisted_type_bearing {
            emitted_keys.insert(k.as_str());
            if !self.inlining_defs.contains(&v_idx.as_usize()) {
                self.push_packed_value_into_namespace(k.as_str(), value_packed, &mut body);
                // If `ns_types` also has a DIFFERENT type def under the same name, emit it too.
                if let Some((_, t_packed)) = ns_types.get(k) {
                    let same = match t_packed {
                        pack::Packed::Ref(pack::PackedRef::LocalRef(lr)) => lr.index == v_idx,
                        pack::Packed::TyRef(tr) => matches!(
                            tr.as_ref(),
                            pack::TyRef::Unqualified(pack::PackedRef::LocalRef(lr), _) if lr.index == v_idx
                        ),
                        _ => false,
                    };
                    if !same {
                        self.push_packed_type_into_namespace(k.as_str(), t_packed, &mut body);
                    }
                }
            } else {
                // Self-export (`namespace EventEmitter { export { EventEmitter }; }`): emit merged
                // value + generic type alias referencing the outer class so both value & type work.
                let ty = self.convert_packed(value_packed);
                body.push(self.make_var_decl(k.as_str(), ty, false, true));
                let alias_tparams = self.convert_tparams(class_tparams);
                let ref_targs = match class_tparams {
                    TParams::Mono => None,
                    TParams::Poly(poly) => Some(
                        self.node_list(
                            poly.tparams
                                .iter()
                                .map(|tp| {
                                    self.f
                                        .new_type_reference_node(self.ident(tp.name.as_str()), None)
                                })
                                .collect(),
                        ),
                    ),
                };
                let target_ref = self.f.new_type_reference_node(self.ident(name), ref_targs);
                body.push(self.f.new_type_alias_declaration(
                    self.modifiers(&[Kind::ExportKeyword]),
                    self.ident(k.as_str()),
                    alias_tparams,
                    Some(target_ref),
                ));
            }
        }
        for (k, (_, packed)) in ns_types {
            if emitted_keys.contains(k.as_str()) {
                continue;
            }
            if hoist_overlapping_statics
                && let Some(InterfaceProp::InterfaceField(inner)) = static_props.get(k)
            {
                let ty = self.convert_packed(&inner.1);
                body.push(self.make_var_decl(k.as_str(), ty, false, true));
            }
            self.push_packed_type_into_namespace(k.as_str(), packed, &mut body);
        }
        self.current_ns_path.pop();
        let mut mods = Vec::new();
        if export {
            mods.push(Kind::ExportKeyword);
        }
        if declare {
            mods.push(Kind::DeclareKeyword);
        }
        let block = self.f.new_module_block(self.node_list(body));
        Some(self.f.new_module_declaration(
            self.modifiers(&mods),
            Kind::NamespaceKeyword,
            self.ident(name),
            None,
            Some(block),
        ))
    }

    fn convert_def(
        &mut self,
        def: &pack::PackedDef<Index<Loc>>,
        name: &str,
        declare: bool,
        export: bool,
    ) -> Vec<P<Node>> {
        let mut stmts = Vec::new();
        let mut base_mods = Vec::new();
        if export {
            base_mods.push(Kind::ExportKeyword);
        }
        if declare {
            base_mods.push(Kind::DeclareKeyword);
        }

        match def {
            Def::TypeAlias(ta) => {
                let tparams = self.convert_tparams(&ta.tparams);
                let body = self.convert_packed(&ta.body);
                let mods = if export {
                    self.modifiers(&[Kind::ExportKeyword])
                } else {
                    None
                };
                stmts.push(self.f.new_type_alias_declaration(
                    mods,
                    self.ident(name),
                    tparams,
                    Some(body),
                ));
            }
            Def::OpaqueType(op) => {
                // Nominal/opaque Flow type -> unique branded type in TS.
                let brand_sym = self.fresh_name("opaque");
                let unique_sym_ty = self.f.new_type_operator_node(
                    Kind::UniqueKeyword,
                    self.keyword_type(Kind::SymbolKeyword),
                );
                let brand_decl = self.f.new_variable_declaration(
                    self.ident(&brand_sym),
                    None,
                    Some(unique_sym_ty),
                    None,
                );
                let brand_list = self.f.new_variable_declaration_list(
                    self.node_list(vec![brand_decl]),
                    NodeFlags::Const,
                );
                self.extra_stmts.push(
                    self.f.new_variable_statement(
                        self.modifiers(&[Kind::DeclareKeyword]),
                        brand_list,
                    ),
                );

                let tparams = self.convert_tparams(&op.tparams);
                let comp_name = self.f.new_computed_property_name(self.ident(&brand_sym));
                let brand_prop = self.f.new_property_signature_declaration(
                    self.modifiers(&[Kind::ReadonlyKeyword]),
                    comp_name,
                    None,
                    Some(self.keyword_type(Kind::NeverKeyword)),
                    None,
                );
                let brand_obj = self
                    .f
                    .new_type_literal_node(self.node_list(vec![brand_prop]));
                let body = match &op.upper_bound {
                    Some(ub) => {
                        let ub_ty = self.convert_packed(ub);
                        self.f
                            .new_intersection_type_node(self.node_list(vec![ub_ty, brand_obj]))
                    }
                    None => brand_obj,
                };
                let mods = if export {
                    self.modifiers(&[Kind::ExportKeyword])
                } else {
                    None
                };
                stmts.push(self.f.new_type_alias_declaration(
                    mods,
                    self.ident(name),
                    tparams,
                    Some(body),
                ));
            }
            Def::Interface(iface) => {
                let tparams = self.convert_tparams(&iface.tparams);
                let (heritage, members) = self.convert_interface_sig(&iface.def);
                let mods = if export {
                    self.modifiers(&[Kind::ExportKeyword])
                } else {
                    None
                };
                stmts.push(self.f.new_interface_declaration(
                    mods,
                    self.ident(name),
                    tparams,
                    heritage,
                    members,
                ));
            }
            Def::ClassBinding(cls) => {
                let mut cls_mods = base_mods.clone();
                if cls.def.abstract_ {
                    cls_mods.push(Kind::AbstractKeyword);
                }
                let tparams = self.convert_tparams(&cls.def.tparams);
                let heritage =
                    self.convert_class_heritage(&cls.def.extends, &[], &cls.def.implements);
                let members = self.convert_class_sig_members(&cls.def);
                stmts.push(self.f.new_class_declaration(
                    self.modifiers(&cls_mods),
                    Some(self.ident(name)),
                    tparams,
                    heritage,
                    members,
                ));
                if let Some(ns) =
                    self.emit_namespace_types(name, &cls.namespace_types, declare, export)
                {
                    stmts.push(ns);
                }
            }
            Def::DeclareClassBinding(cls) => {
                let d = &cls.def;
                let has_callable_or_constructs = !d.static_calls.is_empty()
                    || !d.calls.is_empty()
                    || !d.constructs.is_empty()
                    || !d.static_dicts.is_empty();
                if has_callable_or_constructs {
                    // Emit merged interface (instance) + declare var (constructor/callable/statics).
                    let tparams = self.convert_tparams(&d.tparams);
                    let mut iface_extends_exprs = Vec::new();
                    self.push_class_extends_as_heritage(&d.extends, &mut iface_extends_exprs);
                    for m in &d.mixins {
                        self.push_class_mixin_as_heritage(m, &mut iface_extends_exprs);
                    }
                    for ext in &d.interface_extends {
                        if let Some(e) = self.packed_to_heritage_expr(ext) {
                            iface_extends_exprs.push(e);
                        }
                    }
                    for imp in &d.implements {
                        if let Some(e) = self.packed_to_heritage_expr(imp) {
                            iface_extends_exprs.push(e);
                        }
                    }
                    let heritage = if iface_extends_exprs.is_empty() {
                        None
                    } else {
                        Some(self.node_list(vec![self.f.new_heritage_clause(
                            Kind::ExtendsKeyword,
                            self.node_list(iface_extends_exprs),
                        )]))
                    };
                    let mut inst_members = Vec::new();
                    self.push_interface_props(&d.own_props, &mut inst_members);
                    self.push_interface_props(&d.proto_props, &mut inst_members);
                    self.push_computed_interface_props(&d.computed_own_props, &mut inst_members);
                    self.push_computed_interface_props(&d.computed_proto_props, &mut inst_members);
                    for call in &d.calls {
                        inst_members.push(self.packed_to_call_signature(call, false));
                    }
                    for c in &d.constructs {
                        inst_members.push(self.packed_to_call_signature(c, true));
                    }
                    for dict in &d.dicts {
                        inst_members.push(self.convert_dict(dict));
                    }
                    for prop in d.private_props.values() {
                        if let InterfaceProp::InterfaceField(inner) = prop {
                            let (_, t, _) = inner.as_ref();
                            let brand_sym = self.fresh_name("priv");
                            let unique_sym_ty = self.f.new_type_operator_node(
                                Kind::UniqueKeyword,
                                self.keyword_type(Kind::SymbolKeyword),
                            );
                            let brand_decl = self.f.new_variable_declaration(
                                self.ident(&brand_sym),
                                None,
                                Some(unique_sym_ty),
                                None,
                            );
                            let brand_list = self.f.new_variable_declaration_list(
                                self.node_list(vec![brand_decl]),
                                NodeFlags::Const,
                            );
                            self.extra_stmts.push(self.f.new_variable_statement(
                                self.modifiers(&[Kind::DeclareKeyword]),
                                brand_list,
                            ));
                            let (opt, ty) = match t {
                                pack::Packed::Annot(a)
                                    if let Annot::Optional(inner_t) = a.as_ref() =>
                                {
                                    (true, self.convert_packed(inner_t))
                                }
                                other => (false, self.convert_packed(other)),
                            };
                            let q = opt.then(|| self.f.new_token(Kind::QuestionToken));
                            let comp_name =
                                self.f.new_computed_property_name(self.ident(&brand_sym));
                            inst_members.push(self.f.new_property_signature_declaration(
                                self.modifiers(&[Kind::ReadonlyKeyword]),
                                comp_name,
                                q,
                                Some(ty),
                                None,
                            ));
                        }
                    }
                    let iface_mods = if export {
                        self.modifiers(&[Kind::ExportKeyword])
                    } else {
                        None
                    };
                    stmts.push(self.f.new_interface_declaration(
                        iface_mods,
                        self.ident(name),
                        tparams,
                        heritage,
                        self.node_list(inst_members),
                    ));

                    // Build static/constructor type literal.
                    let mut static_members = Vec::new();
                    // Constructor from own/proto "constructor" method if present, or fallback `new`.
                    if let Some(ctor_prop) = d
                        .own_props
                        .get("constructor")
                        .or_else(|| d.proto_props.get("constructor"))
                    {
                        self.push_ctor_signatures_from_interface_prop(
                            name,
                            &d.tparams,
                            ctor_prop,
                            &mut static_members,
                        );
                    }
                    for call in &d.static_calls {
                        static_members.push(self.packed_to_call_signature(call, false));
                    }
                    self.push_interface_props(&d.static_props, &mut static_members);
                    self.push_computed_interface_props(
                        &d.computed_static_props,
                        &mut static_members,
                    );
                    for dict in &d.static_dicts {
                        static_members.push(self.convert_dict(dict));
                    }
                    let static_ty = self.f.new_type_literal_node(self.node_list(static_members));
                    stmts.push(self.make_var_decl(name, static_ty, declare, export));
                } else {
                    let mut cls_mods = base_mods.clone();
                    if d.abstract_ {
                        cls_mods.push(Kind::AbstractKeyword);
                    }
                    let tparams = self.convert_tparams(&d.tparams);
                    let heritage =
                        self.convert_class_heritage(&d.extends, &d.mixins, &d.implements);
                    // Static properties that share a name with `cls.namespace_types` must be
                    // emitted as `export var` / `export class` inside the merged `declare namespace`
                    // rather than `static` class properties (`SymbolFlags::Property` on a class
                    // blocks merging with `TypeAlias`/`Interface` in `tsrs_binder`, causing TS2749
                    // on `import { EventEmitter } from "node:events"` and `import { Writable } from "node:stream"`).
                    let members =
                        self.convert_declare_class_sig_members_filtering(d, &cls.namespace_types);
                    stmts.push(self.f.new_class_declaration(
                        self.modifiers(&cls_mods),
                        Some(self.ident(name)),
                        tparams,
                        heritage,
                        members,
                    ));
                    // Emit `d.interface_extends` (from merged `interface C extends Base {}`
                    // declarations such as `interface Duplex extends Writable` or
                    // `interface EventEmitter extends NodeJS.EventEmitter`) as a merged `interface`
                    // declaration — `class ... implements` does not inherit members in TypeScript.
                    if !d.interface_extends.is_empty() {
                        let ext_exprs: Vec<P<Node>> = d
                            .interface_extends
                            .iter()
                            .filter_map(|ext| self.packed_to_heritage_expr(ext))
                            .collect();
                        if !ext_exprs.is_empty() {
                            let iface_tparams = self.convert_tparams(&d.tparams);
                            let iface_heritage =
                                Some(self.node_list(vec![self.f.new_heritage_clause(
                                    Kind::ExtendsKeyword,
                                    self.node_list(ext_exprs),
                                )]));
                            let iface_mods = if export {
                                self.modifiers(&[Kind::ExportKeyword])
                            } else {
                                None
                            };
                            stmts.push(self.f.new_interface_declaration(
                                iface_mods,
                                self.ident(name),
                                iface_tparams,
                                iface_heritage,
                                self.node_list(Vec::new()),
                            ));
                        }
                    }
                }
                if let Some(ns) = self.emit_class_namespace_members(
                    name,
                    &d.tparams,
                    &d.static_props,
                    &cls.namespace_types,
                    !has_callable_or_constructs,
                    declare,
                    export,
                ) {
                    stmts.push(ns);
                }
            }
            Def::RecordBinding(rec) => {
                let tparams = self.convert_tparams(&rec.def.tparams);
                let heritage =
                    self.convert_class_heritage(&rec.def.extends, &[], &rec.def.implements);
                let members = self.convert_class_sig_members(&rec.def);
                stmts.push(self.f.new_class_declaration(
                    self.modifiers(&base_mods),
                    Some(self.ident(name)),
                    tparams,
                    heritage,
                    members,
                ));
            }
            Def::DisabledRecordBinding(_)
            | Def::DisabledComponentBinding(_)
            | Def::DisabledEnumBinding(_) => {
                stmts.push(self.make_var_decl(
                    name,
                    self.keyword_type(Kind::AnyKeyword),
                    declare,
                    export,
                ));
            }
            Def::FunBinding(fun) => {
                let (tparams, params, ret) = self.convert_fun_sig_parts(&fun.def);
                stmts.push(self.f.new_function_declaration(
                    self.modifiers(&base_mods),
                    None,
                    Some(self.ident(name)),
                    tparams,
                    Some(params),
                    Some(ret),
                    None,
                    None,
                ));
                self.emit_fun_statics_and_ns(
                    name,
                    &fun.statics,
                    &fun.namespace_types,
                    declare,
                    export,
                    &mut stmts,
                );
            }
            Def::DeclareFun(fun) => {
                let (tparams, params, ret) = self.convert_fun_sig_parts(&fun.def);
                stmts.push(self.f.new_function_declaration(
                    self.modifiers(&base_mods),
                    None,
                    Some(self.ident(name)),
                    tparams,
                    Some(params),
                    Some(ret),
                    None,
                    None,
                ));
                for (_, _, overload) in &fun.tail {
                    let (otparams, oparams, oret) = self.convert_fun_sig_parts(overload);
                    stmts.push(self.f.new_function_declaration(
                        self.modifiers(&base_mods),
                        None,
                        Some(self.ident(name)),
                        otparams,
                        Some(oparams),
                        Some(oret),
                        None,
                        None,
                    ));
                }
                self.emit_fun_statics_and_ns(
                    name,
                    &fun.statics,
                    &fun.namespace_types,
                    declare,
                    export,
                    &mut stmts,
                );
            }
            Def::ComponentBinding(comp) => {
                let ty = self.convert_component_sig(&comp.def);
                stmts.push(self.make_var_decl(name, ty, declare, export));
            }
            Def::Variable(var) => {
                let ty = self.convert_packed(&var.def);
                stmts.push(self.make_var_decl(name, ty, declare, export));
                if let Some(ns) =
                    self.emit_namespace_types(name, &var.namespace_types, declare, export)
                {
                    stmts.push(ns);
                }
            }
            Def::Parameter(param) => {
                let ty = self.convert_packed(&param.def);
                stmts.push(self.make_var_decl(name, ty, declare, export));
            }
            Def::EnumBinding(en) => {
                let mut members = Vec::new();
                for member_name in en.members.keys() {
                    let mname = self.prop_name(member_name.as_str());
                    let init = en
                        .member_values
                        .as_ref()
                        .and_then(|mv| mv.get(member_name))
                        .and_then(|v| match v {
                            TsEnumMemberValue::TSEnumMemberNumber(num, raw) => {
                                Some(self.make_number_expr(*num, raw.as_str()))
                            }
                            TsEnumMemberValue::TSEnumMemberString(s) => {
                                Some(self.string_lit(s.as_str()))
                            }
                            TsEnumMemberValue::TSEnumMemberComputed => None,
                        });
                    members.push(self.f.new_enum_member(mname, init));
                }
                stmts.push(self.f.new_enum_declaration(
                    self.modifiers(&base_mods),
                    self.ident(name),
                    self.node_list(members),
                ));
            }
            Def::NamespaceBinding(ns) => {
                let mut body = Vec::new();
                self.current_ns_path.push(name.to_string());
                let mut emitted_value_defs: HashSet<(&str, usize)> = HashSet::new();
                for (k, (_, packed)) in &ns.values {
                    if let pack::Packed::Ref(pack::PackedRef::LocalRef(lr)) = packed {
                        let def = self.local_defs.get(lr.index);
                        if matches!(
                            def,
                            Def::ClassBinding(_)
                                | Def::DeclareClassBinding(_)
                                | Def::EnumBinding(_)
                                | Def::NamespaceBinding(_)
                        ) {
                            emitted_value_defs.insert((k.as_str(), lr.index.as_usize()));
                        }
                    }
                    self.push_packed_value_into_namespace(k.as_str(), packed, &mut body);
                }
                for (k, (_, packed)) in &ns.types {
                    let same_idx = match packed {
                        pack::Packed::Ref(pack::PackedRef::LocalRef(lr)) => {
                            Some(lr.index.as_usize())
                        }
                        pack::Packed::TyRef(tr) => match tr.as_ref() {
                            pack::TyRef::Unqualified(pack::PackedRef::LocalRef(lr), _) => {
                                Some(lr.index.as_usize())
                            }
                            _ => None,
                        },
                        _ => None,
                    };
                    if let Some(idx) = same_idx
                        && emitted_value_defs.contains(&(k.as_str(), idx))
                    {
                        continue;
                    }
                    self.push_packed_type_into_namespace(k.as_str(), packed, &mut body);
                }
                self.current_ns_path.pop();
                let block = self.f.new_module_block(self.node_list(body));
                stmts.push(self.f.new_module_declaration(
                    self.modifiers(&base_mods),
                    Kind::NamespaceKeyword,
                    self.ident(name),
                    None,
                    Some(block),
                ));
            }
        }
        stmts
    }

    fn emit_fun_statics_and_ns(
        &mut self,
        name: &str,
        statics: &BTreeMap<FlowSmolStr, (Index<Loc>, pack::Packed<Index<Loc>>, Polarity)>,
        ns_types: &BTreeMap<FlowSmolStr, (Index<Loc>, pack::Packed<Index<Loc>>)>,
        declare: bool,
        export: bool,
        stmts: &mut Vec<P<Node>>,
    ) {
        if statics.is_empty() && ns_types.is_empty() {
            return;
        }
        let mut body = Vec::new();
        for (k, (_, packed, _)) in statics {
            self.push_packed_value_into_namespace(k.as_str(), packed, &mut body);
        }
        for (k, (_, packed)) in ns_types {
            self.push_packed_type_into_namespace(k.as_str(), packed, &mut body);
        }
        let mut mods = Vec::new();
        if export {
            mods.push(Kind::ExportKeyword);
        }
        if declare {
            mods.push(Kind::DeclareKeyword);
        }
        let block = self.f.new_module_block(self.node_list(body));
        stmts.push(self.f.new_module_declaration(
            self.modifiers(&mods),
            Kind::NamespaceKeyword,
            self.ident(name),
            None,
            Some(block),
        ));
    }

    fn convert_tparams(
        &mut self,
        tparams: &TParams<Index<Loc>, pack::Packed<Index<Loc>>>,
    ) -> Option<P<NodeList>> {
        match tparams {
            TParams::Mono => None,
            TParams::Poly(poly) => {
                let params: Vec<P<Node>> = poly
                    .tparams
                    .iter()
                    .map(|tp| self.convert_tparam(tp))
                    .collect();
                Some(self.node_list(params))
            }
        }
    }

    fn convert_tparam(&mut self, tp: &TParam<Index<Loc>, pack::Packed<Index<Loc>>>) -> P<Node> {
        let mut mods = Vec::new();
        if tp.is_const {
            mods.push(Kind::ConstKeyword);
        }
        match tp.polarity {
            Some(Polarity::Positive) => mods.push(Kind::OutKeyword),
            Some(Polarity::Negative) => mods.push(Kind::InKeyword),
            _ => {}
        }
        let bound = tp.bound.as_ref().map(|b| self.convert_packed(b));
        let default = tp.default.as_ref().map(|d| self.convert_packed(d));
        self.f.new_type_parameter_declaration(
            self.modifiers(&mods),
            self.ident(tp.name.as_str()),
            bound,
            None,
            default,
        )
    }

    fn convert_fun_sig_parts(
        &mut self,
        sig: &FunSig<Index<Loc>, pack::Packed<Index<Loc>>>,
    ) -> (Option<P<NodeList>>, P<NodeList>, P<Node>) {
        let tparams = self.convert_tparams(&sig.tparams);
        let mut params = Vec::new();
        if let Some(this_t) = &sig.this_param {
            let ty = self.convert_packed(this_t);
            params.push(self.f.new_parameter_declaration(
                None,
                None,
                self.ident("this"),
                None,
                Some(ty),
                None,
            ));
        }
        for (idx, p) in sig.params.iter().enumerate() {
            let pname = p
                .name
                .as_ref()
                .map(|s| s.as_str().to_string())
                .unwrap_or_else(|| format!("arg{idx}"));
            let (optional, ty) = match &p.t {
                pack::Packed::Annot(a) if let Annot::Optional(inner) = a.as_ref() => {
                    (true, self.convert_packed(inner))
                }
                other => (false, self.convert_packed(other)),
            };
            let q = optional.then(|| self.f.new_token(Kind::QuestionToken));
            params.push(self.f.new_parameter_declaration(
                None,
                None,
                self.ident(&pname),
                q,
                Some(ty),
                None,
            ));
        }
        if let Some(rest) = &sig.rest_param {
            let rname = rest.name.as_ref().map(|s| s.as_str()).unwrap_or("args");
            let ty = self.convert_packed(&rest.t);
            params.push(self.f.new_parameter_declaration(
                None,
                Some(self.f.new_token(Kind::DotDotDotToken)),
                self.ident(rname),
                None,
                Some(ty),
                None,
            ));
        }
        let ret = if let Some(tg) = &sig.type_guard {
            let asserts_mod = match tg.kind {
                TypeGuardKind::Asserts => Some(self.f.new_token(Kind::AssertsKeyword)),
                TypeGuardKind::Default | TypeGuardKind::Implies => None,
            };
            let param_node = if tg.param_name.1.as_str() == "this" {
                self.f.new_this_type_node()
            } else {
                self.ident(tg.param_name.1.as_str())
            };
            let guard_ty = tg.type_guard.as_ref().map(|t| self.convert_packed(t));
            self.f
                .new_type_predicate_node(asserts_mod, param_node, guard_ty)
        } else {
            self.convert_packed(&sig.return_)
        };
        (tparams, self.node_list(params), ret)
    }

    fn convert_component_sig(
        &mut self,
        sig: &ComponentSig<Index<Loc>, pack::Packed<Index<Loc>>>,
    ) -> P<Node> {
        let tparams = self.convert_tparams(&sig.tparams);
        let mut props_members = Vec::new();
        for p in &sig.params {
            let ty = self.convert_packed(&p.t);
            props_members.push(self.f.new_property_signature_declaration(
                None,
                self.prop_name(p.name.as_str()),
                None,
                Some(ty),
                None,
            ));
        }
        let props_ty = if props_members.is_empty() {
            if let Some(rest) = &sig.rest_param {
                self.convert_packed(&rest.t)
            } else {
                self.f.new_type_literal_node(self.node_list(Vec::new()))
            }
        } else {
            let lit = self.f.new_type_literal_node(self.node_list(props_members));
            if let Some(rest) = &sig.rest_param {
                let rt = self.convert_packed(&rest.t);
                self.f
                    .new_intersection_type_node(self.node_list(vec![lit, rt]))
            } else {
                lit
            }
        };
        let param = self.f.new_parameter_declaration(
            None,
            None,
            self.ident("props"),
            None,
            Some(props_ty),
            None,
        );
        let ret = self.convert_packed(&sig.renders);
        self.f
            .new_function_type_node(tparams, Some(self.node_list(vec![param])), Some(ret))
    }

    fn convert_interface_sig(
        &mut self,
        sig: &InterfaceSig<Index<Loc>, pack::Packed<Index<Loc>>>,
    ) -> (Option<P<NodeList>>, P<NodeList>) {
        let mut ext_exprs = Vec::new();
        for ext in &sig.extends {
            if let Some(e) = self.packed_to_heritage_expr(ext) {
                ext_exprs.push(e);
            }
        }
        let heritage = if ext_exprs.is_empty() {
            None
        } else {
            Some(self.node_list(vec![self.f.new_heritage_clause(
                Kind::ExtendsKeyword,
                self.node_list(ext_exprs),
            )]))
        };
        let mut members = Vec::new();
        self.push_interface_props(&sig.props, &mut members);
        self.push_computed_interface_props(&sig.computed_props, &mut members);
        for call in &sig.calls {
            members.push(self.packed_to_call_signature(call, false));
        }
        for c in &sig.constructs {
            members.push(self.packed_to_call_signature(c, true));
        }
        for dict in &sig.dicts {
            members.push(self.convert_dict(dict));
        }
        (heritage, self.node_list(members))
    }

    fn push_interface_props(
        &mut self,
        props: &BTreeMap<FlowSmolStr, InterfaceProp<Index<Loc>, pack::Packed<Index<Loc>>>>,
        out: &mut Vec<P<Node>>,
    ) {
        for (name, prop) in props {
            let pname = self.prop_name(name.as_str());
            self.push_single_interface_prop(pname, prop, false, false, out);
        }
    }

    fn push_computed_interface_props(
        &mut self,
        props: &[(
            pack::Packed<Index<Loc>>,
            InterfaceProp<Index<Loc>, pack::Packed<Index<Loc>>>,
        )],
        out: &mut Vec<P<Node>>,
    ) {
        for (key, prop) in props {
            if let Some(expr) = self.packed_to_computed_key_expr(key) {
                let pname = self.f.new_computed_property_name(expr);
                self.push_single_interface_prop(pname, prop, false, false, out);
            }
        }
    }

    fn push_single_interface_prop(
        &mut self,
        pname: P<Node>,
        prop: &InterfaceProp<Index<Loc>, pack::Packed<Index<Loc>>>,
        is_static: bool,
        is_abstract: bool,
        out: &mut Vec<P<Node>>,
    ) {
        let mut base_mods = Vec::new();
        if is_static {
            base_mods.push(Kind::StaticKeyword);
        }
        if is_abstract {
            base_mods.push(Kind::AbstractKeyword);
        }
        match prop {
            InterfaceProp::InterfaceField(inner) => {
                let (_, t, pol) = inner.as_ref();
                let (opt, inner_t) = match t {
                    pack::Packed::Annot(a) if let Annot::Optional(inner_t) = a.as_ref() => {
                        (true, inner_t.as_ref())
                    }
                    other => (false, other),
                };
                let mut mods = base_mods;
                if *pol == Polarity::Positive {
                    mods.push(Kind::ReadonlyKeyword);
                }
                let ty = self.convert_packed(inner_t);
                let q = opt.then(|| self.f.new_token(Kind::QuestionToken));
                out.push(self.f.new_property_signature_declaration(
                    self.modifiers(&mods),
                    pname,
                    q,
                    Some(ty),
                    None,
                ));
            }
            InterfaceProp::InterfaceAccess(acc) => match acc.as_ref() {
                Accessor::Get(inner) => {
                    let ret = self.convert_packed(&inner.1);
                    out.push(self.f.new_get_accessor_declaration(
                        self.modifiers(&base_mods),
                        pname,
                        None,
                        Some(self.node_list(Vec::new())),
                        Some(ret),
                        None,
                        None,
                    ));
                }
                Accessor::Set(inner) => {
                    let param_ty = self.convert_packed(&inner.1);
                    let param = self.f.new_parameter_declaration(
                        None,
                        None,
                        self.ident("value"),
                        None,
                        Some(param_ty),
                        None,
                    );
                    out.push(self.f.new_set_accessor_declaration(
                        self.modifiers(&base_mods),
                        pname,
                        None,
                        Some(self.node_list(vec![param])),
                        None,
                        None,
                        None,
                    ));
                }
                Accessor::GetSet(inner) => {
                    let ret = self.convert_packed(&inner.1);
                    out.push(self.f.new_get_accessor_declaration(
                        self.modifiers(&base_mods),
                        pname,
                        None,
                        Some(self.node_list(Vec::new())),
                        Some(ret),
                        None,
                        None,
                    ));
                    let param_ty = self.convert_packed(&inner.3);
                    let param = self.f.new_parameter_declaration(
                        None,
                        None,
                        self.ident("value"),
                        None,
                        Some(param_ty),
                        None,
                    );
                    out.push(self.f.new_set_accessor_declaration(
                        self.modifiers(&base_mods),
                        self.clone_prop_name(pname),
                        None,
                        Some(self.node_list(vec![param])),
                        None,
                        None,
                        None,
                    ));
                }
            },
            InterfaceProp::InterfaceMethod(methods) => {
                let any_optional = methods.iter().any(|m| m.optional);
                for (i, m) in methods.iter().enumerate() {
                    let (tparams, params, ret) = self.convert_fun_sig_parts(&m.def);
                    let mname = if i == 0 {
                        pname
                    } else {
                        self.clone_prop_name(pname)
                    };
                    let q = any_optional.then(|| self.f.new_token(Kind::QuestionToken));
                    out.push(self.f.new_method_signature_declaration(
                        self.modifiers(&base_mods),
                        mname,
                        q,
                        tparams,
                        Some(params),
                        Some(ret),
                    ));
                }
            }
        }
    }

    fn push_ctor_signatures_from_interface_prop(
        &mut self,
        class_name: &str,
        class_tparams: &TParams<Index<Loc>, pack::Packed<Index<Loc>>>,
        prop: &InterfaceProp<Index<Loc>, pack::Packed<Index<Loc>>>,
        out: &mut Vec<P<Node>>,
    ) {
        if let InterfaceProp::InterfaceMethod(methods) = prop {
            for m in methods.iter() {
                let sig = &m.def;
                let ret_targs = match class_tparams {
                    TParams::Mono => None,
                    TParams::Poly(poly) => Some(
                        self.node_list(
                            poly.tparams
                                .iter()
                                .map(|tp| {
                                    self.f
                                        .new_type_reference_node(self.ident(tp.name.as_str()), None)
                                })
                                .collect(),
                        ),
                    ),
                };
                let inst_ret = self
                    .f
                    .new_type_reference_node(self.ident(class_name), ret_targs);
                let (mut tparams, params, _) = self.convert_fun_sig_parts(sig);
                if tparams.is_none() {
                    tparams = self.convert_tparams(class_tparams);
                }
                out.push(self.f.new_construct_signature_declaration(
                    tparams,
                    Some(params),
                    Some(inst_ret),
                ));
            }
        }
    }

    fn packed_to_call_signature(
        &mut self,
        packed: &pack::Packed<Index<Loc>>,
        is_construct: bool,
    ) -> P<Node> {
        if let pack::Packed::Annot(a) = packed {
            if let Annot::FunAnnot(inner) = a.as_ref() {
                let (tparams, params, ret) = self.convert_fun_sig_parts(&inner.1);
                return if is_construct {
                    self.f
                        .new_construct_signature_declaration(tparams, Some(params), Some(ret))
                } else {
                    self.f
                        .new_call_signature_declaration(tparams, Some(params), Some(ret))
                };
            }
        }
        let ret = self.convert_packed(packed);
        if is_construct {
            self.f.new_construct_signature_declaration(
                None,
                Some(self.node_list(Vec::new())),
                Some(ret),
            )
        } else {
            self.f
                .new_call_signature_declaration(None, Some(self.node_list(Vec::new())), Some(ret))
        }
    }

    fn convert_dict(&mut self, dict: &ObjAnnotDict<pack::Packed<Index<Loc>>>) -> P<Node> {
        let mods = if dict.polarity == Polarity::Positive {
            self.modifiers(&[Kind::ReadonlyKeyword])
        } else {
            None
        };
        let key_name = dict.name.as_ref().map(|s| s.as_str()).unwrap_or("key");
        let key_ty = self.convert_packed(&dict.key);
        let val_ty = self.convert_packed(&dict.value);
        let param = self.f.new_parameter_declaration(
            None,
            None,
            self.ident(key_name),
            None,
            Some(key_ty),
            None,
        );
        self.f.new_index_signature_declaration(
            mods,
            Some(self.node_list(vec![param])),
            Some(val_ty),
        )
    }

    fn convert_class_heritage(
        &mut self,
        extends: &ClassExtends<Index<Loc>, pack::Packed<Index<Loc>>>,
        mixins: &[ClassMixins<Index<Loc>, pack::Packed<Index<Loc>>>],
        implements: &[pack::Packed<Index<Loc>>],
    ) -> Option<P<NodeList>> {
        let mut clauses = Vec::new();
        let mut ext_exprs = Vec::new();
        self.push_class_extends_as_heritage(extends, &mut ext_exprs);
        for m in mixins {
            self.push_class_mixin_as_heritage(m, &mut ext_exprs);
        }
        if !ext_exprs.is_empty() {
            clauses.push(
                self.f
                    .new_heritage_clause(Kind::ExtendsKeyword, self.node_list(ext_exprs)),
            );
        }
        let mut imp_exprs = Vec::new();
        for imp in implements {
            if let Some(e) = self.packed_to_heritage_expr(imp) {
                imp_exprs.push(e);
            }
        }
        if !imp_exprs.is_empty() {
            clauses.push(
                self.f
                    .new_heritage_clause(Kind::ImplementsKeyword, self.node_list(imp_exprs)),
            );
        }
        self.opt_node_list(clauses)
    }

    fn push_class_extends_as_heritage(
        &mut self,
        extends: &ClassExtends<Index<Loc>, pack::Packed<Index<Loc>>>,
        out: &mut Vec<P<Node>>,
    ) {
        match extends {
            ClassExtends::ClassExplicitExtends(inner) => {
                if let Some(e) = self.packed_to_heritage_expr(&inner.1) {
                    out.push(e);
                }
            }
            ClassExtends::ClassExplicitExtendsApp(inner) => {
                let expr = self.packed_to_value_expr(&inner.1);
                let targs: Vec<P<Node>> = inner.2.iter().map(|t| self.convert_packed(t)).collect();
                out.push(
                    self.f
                        .new_expression_with_type_arguments(expr, self.opt_node_list(targs)),
                );
            }
            ClassExtends::ClassImplicitExtends | ClassExtends::ObjectPrototypeExtendsNull => {}
        }
    }

    fn push_class_mixin_as_heritage(
        &mut self,
        mixin: &ClassMixins<Index<Loc>, pack::Packed<Index<Loc>>>,
        out: &mut Vec<P<Node>>,
    ) {
        match mixin {
            ClassMixins::ClassMixin(inner) => {
                if let Some(e) = self.packed_to_heritage_expr(&inner.1) {
                    out.push(e);
                }
            }
            ClassMixins::ClassMixinApp(inner) => {
                let expr = self.packed_to_value_expr(&inner.1);
                let targs: Vec<P<Node>> = inner.2.iter().map(|t| self.convert_packed(t)).collect();
                out.push(
                    self.f
                        .new_expression_with_type_arguments(expr, self.opt_node_list(targs)),
                );
            }
        }
    }

    fn packed_to_heritage_expr(&mut self, packed: &pack::Packed<Index<Loc>>) -> Option<P<Node>> {
        match packed {
            pack::Packed::TyRef(tr) => {
                // In global scope (`lib.d.ts`), `interface WriteStream extends tty.WriteStream`
                // cannot use `extends __b_r_tty.WriteStream` because `__b_r_tty` is an
                // `import(...)` alias rather than a real `import * as` namespace; route through a
                // `type __b_base = import("node:tty").WriteStream;` alias instead.
                if let Some((is_typeof, spec, qual)) = self.extract_global_remote_ref_chain(tr) {
                    self.has_dynamic_import = true;
                    let tmp = self.fresh_name("base");
                    let arg = self.f.new_literal_type_node(self.string_lit(&spec));
                    let ty = self
                        .f
                        .new_import_type_node(is_typeof, arg, None, qual, None);
                    self.extra_stmts.push(self.f.new_type_alias_declaration(
                        None,
                        self.ident(&tmp),
                        None,
                        Some(ty),
                    ));
                    return Some(
                        self.f
                            .new_expression_with_type_arguments(self.ident(&tmp), None),
                    );
                }
                let expr = self.ty_ref_to_expr(tr)?;
                Some(self.f.new_expression_with_type_arguments(expr, None))
            }
            pack::Packed::TyRefApp(app) => {
                if let Some((is_typeof, spec, qual)) =
                    self.extract_global_remote_ref_chain(&app.name)
                {
                    self.has_dynamic_import = true;
                    let tmp = self.fresh_name("base");
                    let targs: Vec<P<Node>> =
                        app.targs.iter().map(|t| self.convert_packed(t)).collect();
                    let arg = self.f.new_literal_type_node(self.string_lit(&spec));
                    let ty = self.f.new_import_type_node(
                        is_typeof,
                        arg,
                        None,
                        qual,
                        self.opt_node_list(targs),
                    );
                    self.extra_stmts.push(self.f.new_type_alias_declaration(
                        None,
                        self.ident(&tmp),
                        None,
                        Some(ty),
                    ));
                    return Some(
                        self.f
                            .new_expression_with_type_arguments(self.ident(&tmp), None),
                    );
                }
                let expr = self.ty_ref_to_expr(&app.name)?;
                let targs: Vec<P<Node>> =
                    app.targs.iter().map(|t| self.convert_packed(t)).collect();
                Some(
                    self.f
                        .new_expression_with_type_arguments(expr, self.opt_node_list(targs)),
                )
            }
            pack::Packed::Ref(r) => {
                let name = self.resolve_packed_ref_name(r);
                Some(
                    self.f
                        .new_expression_with_type_arguments(self.value_expr(&name), None),
                )
            }
            pack::Packed::Eval(ev)
                if matches!(
                    ev.op,
                    Op::GetProp(_) | Op::TypeofMember(_) | Op::AliasMember(_)
                ) =>
            {
                let expr = self.packed_to_value_expr(packed);
                Some(self.f.new_expression_with_type_arguments(expr, None))
            }
            _ => {
                let tmp = self.fresh_name("base");
                let ty = self.convert_packed(packed);
                self.extra_stmts.push(self.f.new_type_alias_declaration(
                    None,
                    self.ident(&tmp),
                    None,
                    Some(ty),
                ));
                Some(
                    self.f
                        .new_expression_with_type_arguments(self.ident(&tmp), None),
                )
            }
        }
    }

    fn packed_to_value_expr(&mut self, packed: &pack::Packed<Index<Loc>>) -> P<Node> {
        match packed {
            pack::Packed::Ref(r) => self.value_expr(&self.resolve_packed_ref_name(r)),
            pack::Packed::TyRef(tr) => self
                .ty_ref_to_expr(tr)
                .unwrap_or_else(|| self.ident("Object")),
            pack::Packed::Eval(ev) => match &ev.op {
                Op::GetProp(prop) | Op::TypeofMember(prop) | Op::AliasMember(prop) => {
                    let obj = self.packed_to_value_expr(&ev.packed);
                    self.f.new_property_access_expression(
                        obj,
                        None,
                        self.ident(prop.as_str()),
                        NodeFlags::None,
                    )
                }
                _ => self.ident("Object"),
            },
            _ => {
                let tmp = self.fresh_name("ctor");
                let ty = self.convert_packed(packed);
                self.extra_stmts
                    .push(self.make_var_decl(&tmp, ty, true, false));
                self.ident(&tmp)
            }
        }
    }

    fn ty_ref_to_expr(&self, tr: &pack::TyRef<Index<Loc>>) -> Option<P<Node>> {
        match tr {
            pack::TyRef::Unqualified(r, _) => {
                Some(self.value_expr(&self.resolve_packed_ref_name(r)))
            }
            pack::TyRef::Qualified(q) => {
                let left = self.ty_ref_to_expr(&q.qualification)?;
                Some(self.f.new_property_access_expression(
                    left,
                    None,
                    self.ident(q.name.as_str()),
                    NodeFlags::None,
                ))
            }
            pack::TyRef::ImportType(_) => None,
        }
    }

    fn convert_class_sig_members(
        &mut self,
        cls: &ClassSig<Index<Loc>, pack::Packed<Index<Loc>>>,
    ) -> P<NodeList> {
        let mut members = Vec::new();
        for (k, prop) in &cls.static_props {
            let pname = self.prop_name(k.as_str());
            self.push_obj_value_prop_as_class_member(
                pname,
                k.as_str(),
                prop,
                true,
                false,
                &mut members,
            );
        }
        for (k, prop) in &cls.own_props {
            let pname = self.prop_name(k.as_str());
            let is_abs = cls.abstract_props.contains(k);
            self.push_obj_value_prop_as_class_member(
                pname,
                k.as_str(),
                prop,
                false,
                is_abs,
                &mut members,
            );
        }
        for (k, prop) in &cls.proto_props {
            let pname = self.prop_name(k.as_str());
            let is_abs = cls.abstract_props.contains(k);
            self.push_obj_value_prop_as_class_member(
                pname,
                k.as_str(),
                prop,
                false,
                is_abs,
                &mut members,
            );
        }
        for (key, prop) in &cls.computed_static_props {
            if let Some(expr) = self.packed_to_computed_key_expr(key) {
                let pname = self.f.new_computed_property_name(expr);
                self.push_obj_value_prop_as_class_member(
                    pname,
                    "",
                    prop,
                    true,
                    false,
                    &mut members,
                );
            }
        }
        for (key, prop) in &cls.computed_own_props {
            if let Some(expr) = self.packed_to_computed_key_expr(key) {
                let pname = self.f.new_computed_property_name(expr);
                self.push_obj_value_prop_as_class_member(
                    pname,
                    "",
                    prop,
                    false,
                    false,
                    &mut members,
                );
            }
        }
        for (key, prop) in &cls.computed_proto_props {
            if let Some(expr) = self.packed_to_computed_key_expr(key) {
                let pname = self.f.new_computed_property_name(expr);
                self.push_obj_value_prop_as_class_member(
                    pname,
                    "",
                    prop,
                    false,
                    false,
                    &mut members,
                );
            }
        }
        for (k, prop) in &cls.private_props {
            let pname = self.prop_name(k.as_str());
            if let ObjValueProp::ObjValueField(inner) = prop {
                let (_, t, pol) = inner.as_ref();
                let mut mods = vec![Kind::PrivateKeyword];
                if *pol == Polarity::Positive {
                    mods.push(Kind::ReadonlyKeyword);
                }
                let (opt, ty) = match t {
                    pack::Packed::Annot(a) if let Annot::Optional(inner_t) = a.as_ref() => {
                        (true, self.convert_packed(inner_t))
                    }
                    other => (false, self.convert_packed(other)),
                };
                let q = opt.then(|| self.f.new_token(Kind::QuestionToken));
                members.push(self.f.new_property_declaration(
                    self.modifiers(&mods),
                    pname,
                    q,
                    Some(ty),
                    None,
                ));
            }
        }
        for dict in &cls.dicts {
            members.push(self.convert_dict(dict));
        }
        self.node_list(members)
    }

    fn convert_declare_class_sig_members_filtering(
        &mut self,
        cls: &DeclareClassSig<Index<Loc>, pack::Packed<Index<Loc>>>,
        ns_types: &BTreeMap<FlowSmolStr, (Index<Loc>, pack::Packed<Index<Loc>>)>,
    ) -> P<NodeList> {
        let mut members = Vec::new();
        for (k, prop) in &cls.static_props {
            if (ns_types.contains_key(k) && matches!(prop, InterfaceProp::InterfaceField(_)))
                || self.static_prop_is_type_bearing_def(prop).is_some()
            {
                continue;
            }
            let pname = self.prop_name(k.as_str());
            self.push_interface_prop_as_class_member(
                pname,
                k.as_str(),
                prop,
                true,
                false,
                &mut members,
            );
        }
        for (k, prop) in &cls.own_props {
            let pname = self.prop_name(k.as_str());
            let is_abs = cls.abstract_props.contains(k);
            self.push_interface_prop_as_class_member(
                pname,
                k.as_str(),
                prop,
                false,
                is_abs,
                &mut members,
            );
        }
        for (k, prop) in &cls.proto_props {
            let pname = self.prop_name(k.as_str());
            let is_abs = cls.abstract_props.contains(k);
            self.push_interface_prop_as_class_member(
                pname,
                k.as_str(),
                prop,
                false,
                is_abs,
                &mut members,
            );
        }
        for (key, prop) in &cls.computed_static_props {
            if let Some(expr) = self.packed_to_computed_key_expr(key) {
                let pname = self.f.new_computed_property_name(expr);
                self.push_interface_prop_as_class_member(
                    pname,
                    "",
                    prop,
                    true,
                    false,
                    &mut members,
                );
            }
        }
        for (key, prop) in &cls.computed_own_props {
            if let Some(expr) = self.packed_to_computed_key_expr(key) {
                let pname = self.f.new_computed_property_name(expr);
                self.push_interface_prop_as_class_member(
                    pname,
                    "",
                    prop,
                    false,
                    false,
                    &mut members,
                );
            }
        }
        for (key, prop) in &cls.computed_proto_props {
            if let Some(expr) = self.packed_to_computed_key_expr(key) {
                let pname = self.f.new_computed_property_name(expr);
                self.push_interface_prop_as_class_member(
                    pname,
                    "",
                    prop,
                    false,
                    false,
                    &mut members,
                );
            }
        }
        for (k, prop) in &cls.private_props {
            let pname = self.prop_name(k.as_str());
            if let InterfaceProp::InterfaceField(inner) = prop {
                let (_, t, pol) = inner.as_ref();
                let mut mods = vec![Kind::PrivateKeyword];
                if *pol == Polarity::Positive {
                    mods.push(Kind::ReadonlyKeyword);
                }
                let (opt, ty) = match t {
                    pack::Packed::Annot(a) if let Annot::Optional(inner_t) = a.as_ref() => {
                        (true, self.convert_packed(inner_t))
                    }
                    other => (false, self.convert_packed(other)),
                };
                let q = opt.then(|| self.f.new_token(Kind::QuestionToken));
                members.push(self.f.new_property_declaration(
                    self.modifiers(&mods),
                    pname,
                    q,
                    Some(ty),
                    None,
                ));
            }
        }
        for dict in &cls.dicts {
            members.push(self.convert_dict(dict));
        }
        self.node_list(members)
    }

    fn push_obj_value_prop_as_class_member(
        &mut self,
        pname: P<Node>,
        raw_name: &str,
        prop: &ObjValueProp<Index<Loc>, pack::Packed<Index<Loc>>>,
        is_static: bool,
        is_abstract: bool,
        out: &mut Vec<P<Node>>,
    ) {
        let mut base_mods = Vec::new();
        if is_static {
            base_mods.push(Kind::StaticKeyword);
        }
        if is_abstract {
            base_mods.push(Kind::AbstractKeyword);
        }
        match prop {
            ObjValueProp::ObjValueField(inner) => {
                let (_, t, pol) = inner.as_ref();
                let mut mods = base_mods;
                if *pol == Polarity::Positive {
                    mods.push(Kind::ReadonlyKeyword);
                }
                let (opt, ty) = match t {
                    pack::Packed::Annot(a) if let Annot::Optional(inner_t) = a.as_ref() => {
                        (true, self.convert_packed(inner_t))
                    }
                    other => (false, self.convert_packed(other)),
                };
                let q = opt.then(|| self.f.new_token(Kind::QuestionToken));
                out.push(self.f.new_property_declaration(
                    self.modifiers(&mods),
                    pname,
                    q,
                    Some(ty),
                    None,
                ));
            }
            ObjValueProp::ObjValueAccess(acc) => match acc.as_ref() {
                Accessor::Get(inner) => {
                    let ret = self.convert_packed(&inner.1);
                    out.push(self.f.new_get_accessor_declaration(
                        self.modifiers(&base_mods),
                        pname,
                        None,
                        Some(self.node_list(Vec::new())),
                        Some(ret),
                        None,
                        None,
                    ));
                }
                Accessor::Set(inner) => {
                    let pty = self.convert_packed(&inner.1);
                    let param = self.f.new_parameter_declaration(
                        None,
                        None,
                        self.ident("value"),
                        None,
                        Some(pty),
                        None,
                    );
                    out.push(self.f.new_set_accessor_declaration(
                        self.modifiers(&base_mods),
                        pname,
                        None,
                        Some(self.node_list(vec![param])),
                        None,
                        None,
                        None,
                    ));
                }
                Accessor::GetSet(inner) => {
                    let ret = self.convert_packed(&inner.1);
                    out.push(self.f.new_get_accessor_declaration(
                        self.modifiers(&base_mods),
                        pname,
                        None,
                        Some(self.node_list(Vec::new())),
                        Some(ret),
                        None,
                        None,
                    ));
                    let pty = self.convert_packed(&inner.3);
                    let param = self.f.new_parameter_declaration(
                        None,
                        None,
                        self.ident("value"),
                        None,
                        Some(pty),
                        None,
                    );
                    out.push(self.f.new_set_accessor_declaration(
                        self.modifiers(&base_mods),
                        self.clone_prop_name(pname),
                        None,
                        Some(self.node_list(vec![param])),
                        None,
                        None,
                        None,
                    ));
                }
            },
            ObjValueProp::ObjValueMethod(methods) => {
                let any_optional = methods.iter().any(|m| m.optional);
                for (i, m) in methods.iter().enumerate() {
                    if !is_static && raw_name == "constructor" {
                        let (_, params, _) = self.convert_fun_sig_parts(&m.def);
                        out.push(self.f.new_constructor_declaration(
                            None,
                            None,
                            Some(params),
                            None,
                            None,
                            None,
                        ));
                    } else {
                        let (tparams, params, ret) = self.convert_fun_sig_parts(&m.def);
                        let mname = if i == 0 {
                            pname
                        } else {
                            self.clone_prop_name(pname)
                        };
                        let q = any_optional.then(|| self.f.new_token(Kind::QuestionToken));
                        out.push(self.f.new_method_declaration(
                            self.modifiers(&base_mods),
                            None,
                            mname,
                            q,
                            tparams,
                            Some(params),
                            Some(ret),
                            None,
                            None,
                        ));
                    }
                }
            }
        }
    }

    fn push_interface_prop_as_class_member(
        &mut self,
        pname: P<Node>,
        raw_name: &str,
        prop: &InterfaceProp<Index<Loc>, pack::Packed<Index<Loc>>>,
        is_static: bool,
        is_abstract: bool,
        out: &mut Vec<P<Node>>,
    ) {
        let mut base_mods = Vec::new();
        if is_static {
            base_mods.push(Kind::StaticKeyword);
        }
        if is_abstract {
            base_mods.push(Kind::AbstractKeyword);
        }
        match prop {
            InterfaceProp::InterfaceField(inner) => {
                let (_, t, pol) = inner.as_ref();
                let mut mods = base_mods;
                if *pol == Polarity::Positive {
                    mods.push(Kind::ReadonlyKeyword);
                }
                let (opt, ty) = match t {
                    pack::Packed::Annot(a) if let Annot::Optional(inner_t) = a.as_ref() => {
                        (true, self.convert_packed(inner_t))
                    }
                    other => (false, self.convert_packed(other)),
                };
                let q = opt.then(|| self.f.new_token(Kind::QuestionToken));
                out.push(self.f.new_property_declaration(
                    self.modifiers(&mods),
                    pname,
                    q,
                    Some(ty),
                    None,
                ));
            }
            InterfaceProp::InterfaceAccess(acc) => {
                self.push_single_interface_prop(
                    pname,
                    &InterfaceProp::InterfaceAccess(acc.clone()),
                    is_static,
                    is_abstract,
                    out,
                );
            }
            InterfaceProp::InterfaceMethod(methods) => {
                let any_optional = methods.iter().any(|m| m.optional);
                for (i, m) in methods.iter().enumerate() {
                    let sig = &m.def;
                    if !is_static && raw_name == "constructor" {
                        let (_, params, _) = self.convert_fun_sig_parts(sig);
                        out.push(self.f.new_constructor_declaration(
                            None,
                            None,
                            Some(params),
                            None,
                            None,
                            None,
                        ));
                    } else {
                        let (tparams, params, ret) = self.convert_fun_sig_parts(sig);
                        let mname = if i == 0 {
                            pname
                        } else {
                            self.clone_prop_name(pname)
                        };
                        let q = any_optional.then(|| self.f.new_token(Kind::QuestionToken));
                        out.push(self.f.new_method_declaration(
                            self.modifiers(&base_mods),
                            None,
                            mname,
                            q,
                            tparams,
                            Some(params),
                            Some(ret),
                            None,
                            None,
                        ));
                    }
                }
            }
        }
    }

    fn convert_packed(&mut self, packed: &pack::Packed<Index<Loc>>) -> P<Node> {
        if self.packed_depth > 128 {
            return self.keyword_type(Kind::AnyKeyword);
        }
        self.packed_depth += 1;
        let res = self.convert_packed_inner(packed);
        self.packed_depth -= 1;
        res
    }

    fn convert_packed_inner(&mut self, packed: &pack::Packed<Index<Loc>>) -> P<Node> {
        match packed {
            pack::Packed::Annot(annot) => self.convert_annot(annot),
            pack::Packed::Value(val) => self.convert_value(val, false),
            pack::Packed::Ref(r) => {
                let name = self.resolve_packed_ref_name(r);
                self.f.new_type_query_node(self.entity_name(&name), None)
            }
            pack::Packed::TyRef(tr) => self.convert_ty_ref(tr, None),
            pack::Packed::TyRefApp(app) => {
                let targs: Vec<P<Node>> =
                    app.targs.iter().map(|t| self.convert_packed(t)).collect();
                self.convert_ty_ref(&app.name, self.opt_node_list(targs))
            }
            pack::Packed::AsyncVoidReturn(_) => {
                let void_ty = self.keyword_type(Kind::VoidKeyword);
                self.f.new_type_reference_node(
                    self.ident("Promise"),
                    Some(self.node_list(vec![void_ty])),
                )
            }
            pack::Packed::Pattern(pat_idx) => self.convert_pattern(*pat_idx),
            pack::Packed::Err(_) => self.keyword_type(Kind::AnyKeyword),
            pack::Packed::Eval(ev) => self.convert_eval(ev),
            pack::Packed::Require(pli)
            | pack::Packed::ModuleRef(pli)
            | pack::Packed::ImportTypeAnnot(pli) => {
                self.has_dynamic_import = true;
                let spec = self.module_ref_str(pli.index);
                let arg = self.f.new_literal_type_node(self.string_lit(spec));
                self.f.new_import_type_node(true, arg, None, None, None)
            }
            pack::Packed::ImportDynamic(pli) => {
                self.has_dynamic_import = true;
                let spec = self.module_ref_str(pli.index);
                let arg = self.f.new_literal_type_node(self.string_lit(spec));
                let imp = self.f.new_import_type_node(true, arg, None, None, None);
                self.f
                    .new_type_reference_node(self.ident("Promise"), Some(self.node_list(vec![imp])))
            }
        }
    }

    fn extract_global_remote_ref_chain(
        &self,
        tr: &pack::TyRef<Index<Loc>>,
    ) -> Option<(bool, String, Option<P<Node>>)> {
        if !self.is_global_scope {
            return None;
        }
        match tr {
            pack::TyRef::Unqualified(pack::PackedRef::RemoteRef(rr), _) => {
                let rref = self.remote_refs.get(rr.index);
                match rref {
                    pack::RemoteRef::ImportType { index, remote, .. }
                    | pack::RemoteRef::Import { index, remote, .. } => Some((
                        false,
                        self.module_ref_str(*index).to_string(),
                        Some(self.ident(remote.as_str())),
                    )),
                    pack::RemoteRef::ImportTypeof { index, remote, .. } => Some((
                        true,
                        self.module_ref_str(*index).to_string(),
                        Some(self.ident(remote.as_str())),
                    )),
                    pack::RemoteRef::ImportTypeNs { index, .. }
                    | pack::RemoteRef::ImportNs { index, .. } => {
                        Some((false, self.module_ref_str(*index).to_string(), None))
                    }
                    pack::RemoteRef::ImportTypeofNs { index, .. } => {
                        Some((true, self.module_ref_str(*index).to_string(), None))
                    }
                }
            }
            pack::TyRef::Qualified(q) => {
                let (is_typeof, spec, base_qual) =
                    self.extract_global_remote_ref_chain(&q.qualification)?;
                let member = self.ident(q.name.as_str());
                let qual = match base_qual {
                    Some(left) => self.f.new_qualified_name(left, member),
                    None => member,
                };
                Some((is_typeof, spec, Some(qual)))
            }
            _ => None,
        }
    }

    fn convert_ty_ref(
        &mut self,
        tr: &pack::TyRef<Index<Loc>>,
        targs: Option<P<NodeList>>,
    ) -> P<Node> {
        if let Some((is_typeof, spec, qual)) = self.extract_global_remote_ref_chain(tr) {
            self.has_dynamic_import = true;
            let arg = self.f.new_literal_type_node(self.string_lit(&spec));
            return self
                .f
                .new_import_type_node(is_typeof, arg, None, qual, targs);
        }
        match tr {
            pack::TyRef::Unqualified(r, _) => {
                if targs.is_none()
                    && matches!(r, pack::PackedRef::BuiltinRef(br) if br.name.as_str() == "intrinsic")
                {
                    return self.keyword_type(Kind::IntrinsicKeyword);
                }
                let name = self.resolve_packed_ref_name(r);
                self.f
                    .new_type_reference_node(self.entity_name(&name), targs)
            }
            pack::TyRef::Qualified(q) => {
                if let Some((spec, qualifier)) =
                    self.extract_import_type_chain(&q.qualification, q.name.as_str())
                {
                    self.has_dynamic_import = true;
                    let arg = self.f.new_literal_type_node(self.string_lit(&spec));
                    self.f
                        .new_import_type_node(false, arg, None, Some(qualifier), targs)
                } else {
                    let entity = self.ty_ref_to_entity_name(tr);
                    self.f.new_type_reference_node(entity, targs)
                }
            }
            pack::TyRef::ImportType(pli) => {
                self.has_dynamic_import = true;
                let spec = self.module_ref_str(pli.index);
                let arg = self.f.new_literal_type_node(self.string_lit(spec));
                self.f.new_import_type_node(false, arg, None, None, targs)
            }
        }
    }

    fn extract_import_type_chain(
        &self,
        qual: &pack::TyRef<Index<Loc>>,
        member: &str,
    ) -> Option<(String, P<Node>)> {
        match qual {
            pack::TyRef::ImportType(pli) => {
                let spec = self.module_ref_str(pli.index).to_string();
                Some((spec, self.ident(member)))
            }
            pack::TyRef::Qualified(q) => {
                let (spec, left) =
                    self.extract_import_type_chain(&q.qualification, q.name.as_str())?;
                Some((spec, self.f.new_qualified_name(left, self.ident(member))))
            }
            pack::TyRef::Unqualified(_, _) => None,
        }
    }

    fn ty_ref_to_entity_name(&self, tr: &pack::TyRef<Index<Loc>>) -> P<Node> {
        match tr {
            pack::TyRef::Unqualified(r, _) => self.entity_name(&self.resolve_packed_ref_name(r)),
            pack::TyRef::Qualified(q) => {
                let left = self.ty_ref_to_entity_name(&q.qualification);
                self.f.new_qualified_name(left, self.ident(q.name.as_str()))
            }
            pack::TyRef::ImportType(_) => self.ident("any"),
        }
    }

    fn convert_pattern(&mut self, pat_idx: Index<pack::Pattern<Index<Loc>>>) -> P<Node> {
        match self.patterns.get(pat_idx) {
            pack::Pattern::PDef(def_idx) => {
                let packed = self.pattern_defs.get(*def_idx);
                self.convert_packed(packed)
            }
            pack::Pattern::PropP { name, def, .. } => {
                let obj = self.convert_pattern(*def);
                let idx = self.f.new_literal_type_node(self.string_lit(name.as_str()));
                self.f.new_indexed_access_type_node(obj, idx)
            }
            pack::Pattern::ComputedP { elem, def, .. } => {
                let obj = self.convert_pattern(*def);
                let key = self.convert_packed(self.pattern_defs.get(*elem));
                self.f.new_indexed_access_type_node(obj, key)
            }
            pack::Pattern::UnsupportedLiteralP(_) => self.keyword_type(Kind::AnyKeyword),
            pack::Pattern::ObjRestP { xs, def, .. } => {
                let obj = self.convert_pattern(*def);
                if xs.is_empty() {
                    obj
                } else {
                    let keys: Vec<P<Node>> = xs
                        .iter()
                        .map(|k| self.f.new_literal_type_node(self.string_lit(k.as_str())))
                        .collect();
                    let keys_ty = if keys.len() == 1 {
                        keys[0]
                    } else {
                        self.f.new_union_type_node(self.node_list(keys))
                    };
                    self.f.new_type_reference_node(
                        self.ident("Omit"),
                        Some(self.node_list(vec![obj, keys_ty])),
                    )
                }
            }
            pack::Pattern::IndexP { i, def, .. } => {
                let arr = self.convert_pattern(*def);
                let idx = self.f.new_literal_type_node(
                    self.f
                        .new_numeric_literal(alloc_str(&i.to_string()), TokenFlags::None),
                );
                self.f.new_indexed_access_type_node(arr, idx)
            }
            pack::Pattern::ArrRestP { i, def, .. } => {
                let arr = self.convert_pattern(*def);
                // `T extends readonly [any, ..., ...infer R] ? R : any`
                let mut elems: Vec<P<Node>> = (0..*i)
                    .map(|_| self.keyword_type(Kind::AnyKeyword))
                    .collect();
                let infer_r = self
                    .f
                    .new_infer_type_node(self.f.new_type_parameter_declaration(
                        None,
                        self.ident("__R"),
                        None,
                        None,
                        None,
                    ));
                elems.push(self.f.new_rest_type_node(infer_r));
                let tuple = self.f.new_type_operator_node(
                    Kind::ReadonlyKeyword,
                    self.f.new_tuple_type_node(self.node_list(elems)),
                );
                self.f.new_conditional_type_node(
                    arr,
                    tuple,
                    self.f.new_type_reference_node(self.ident("__R"), None),
                    self.keyword_type(Kind::AnyKeyword),
                )
            }
        }
    }

    fn convert_eval(&mut self, ev: &pack::PackedEval<Index<Loc>>) -> P<Node> {
        match &ev.op {
            Op::TypeofMember(_) | Op::AliasMember(_) => {
                if let Some(entity) =
                    self.packed_to_entity_name(&pack::Packed::Eval(Box::new(ev.clone())))
                {
                    return self.f.new_type_query_node(entity, None);
                }
                let base = self.convert_packed(&ev.packed);
                let prop = match &ev.op {
                    Op::TypeofMember(p) | Op::AliasMember(p) => p.as_str(),
                    _ => "",
                };
                let idx = self.f.new_literal_type_node(self.string_lit(prop));
                self.f.new_indexed_access_type_node(base, idx)
            }
            Op::GetProp(prop) => {
                let base = self.convert_packed(&ev.packed);
                let idx = self.f.new_literal_type_node(self.string_lit(prop.as_str()));
                self.f.new_indexed_access_type_node(base, idx)
            }
            Op::GetElem(elem) => {
                let base = self.convert_packed(&ev.packed);
                let idx = self.convert_packed(elem);
                self.f.new_indexed_access_type_node(base, idx)
            }
            Op::Unary(UnaryOperator::Minus) => {
                if let pack::Packed::Value(v) = ev.packed.as_ref() {
                    match v.as_ref() {
                        Value::NumberLit(inner) => {
                            let lit = self.make_number_expr(-inner.1, &format!("-{}", inner.2));
                            return self.f.new_literal_type_node(lit);
                        }
                        Value::BigIntLit(inner) => {
                            let raw = format!("-{}", inner.2);
                            let lit = self.make_bigint_expr(&raw);
                            return self.f.new_literal_type_node(lit);
                        }
                        _ => {}
                    }
                }
                self.keyword_type(Kind::NumberKeyword)
            }
            Op::Unary(UnaryOperator::Plus) => self.keyword_type(Kind::NumberKeyword),
            Op::Unary(UnaryOperator::Not) => self.keyword_type(Kind::BooleanKeyword),
            Op::Unary(UnaryOperator::BitNot) => self.keyword_type(Kind::NumberKeyword),
            Op::Unary(UnaryOperator::Typeof) => self.keyword_type(Kind::StringKeyword),
            Op::Unary(UnaryOperator::Void) => self.keyword_type(Kind::UndefinedKeyword),
            Op::Unary(UnaryOperator::Delete) => self.keyword_type(Kind::BooleanKeyword),
            Op::Unary(UnaryOperator::Await) => {
                let inner = self.convert_packed(&ev.packed);
                self.f.new_type_reference_node(
                    self.ident("Awaited"),
                    Some(self.node_list(vec![inner])),
                )
            }
            Op::Unary(UnaryOperator::Nonnull) => {
                let inner = self.convert_packed(&ev.packed);
                self.f.new_type_reference_node(
                    self.ident("NonNullable"),
                    Some(self.node_list(vec![inner])),
                )
            }
            Op::Update => self.keyword_type(Kind::NumberKeyword),
            Op::Arith(inner) => match inner.0 {
                BinaryOperator::Equal
                | BinaryOperator::NotEqual
                | BinaryOperator::StrictEqual
                | BinaryOperator::StrictNotEqual
                | BinaryOperator::LessThan
                | BinaryOperator::LessThanEqual
                | BinaryOperator::GreaterThan
                | BinaryOperator::GreaterThanEqual
                | BinaryOperator::In
                | BinaryOperator::Instanceof => self.keyword_type(Kind::BooleanKeyword),
                BinaryOperator::Plus => self.keyword_type(Kind::AnyKeyword),
                _ => self.keyword_type(Kind::NumberKeyword),
            },
        }
    }

    fn packed_to_entity_name(&self, packed: &pack::Packed<Index<Loc>>) -> Option<P<Node>> {
        match packed {
            pack::Packed::Ref(r) => Some(self.entity_name(&self.resolve_packed_ref_name(r))),
            pack::Packed::TyRef(tr) => match tr.as_ref() {
                pack::TyRef::ImportType(_) => None,
                _ => Some(self.ty_ref_to_entity_name(tr)),
            },
            pack::Packed::Eval(ev) => match &ev.op {
                Op::GetProp(p) | Op::TypeofMember(p) | Op::AliasMember(p) => {
                    let left = self.packed_to_entity_name(&ev.packed)?;
                    Some(self.f.new_qualified_name(left, self.ident(p.as_str())))
                }
                _ => None,
            },
            _ => None,
        }
    }

    fn packed_to_computed_key_expr(
        &mut self,
        packed: &pack::Packed<Index<Loc>>,
    ) -> Option<P<Node>> {
        match packed {
            pack::Packed::Ref(r) => Some(self.value_expr(&self.resolve_packed_ref_name(r))),
            pack::Packed::Eval(ev) => match &ev.op {
                Op::GetProp(p) | Op::TypeofMember(p) | Op::AliasMember(p) => {
                    let left = self.packed_to_computed_key_expr(&ev.packed)?;
                    Some(self.f.new_property_access_expression(
                        left,
                        None,
                        self.ident(p.as_str()),
                        NodeFlags::None,
                    ))
                }
                _ => None,
            },
            pack::Packed::Value(v) => match v.as_ref() {
                Value::StringLit(inner) => Some(self.string_lit(inner.1.as_str())),
                Value::NumberLit(inner) => Some(self.make_number_expr(inner.1, inner.2.as_str())),
                _ => None,
            },
            pack::Packed::Annot(a) => match a.as_ref() {
                Annot::SingletonString(inner) => Some(self.string_lit(inner.1.as_str())),
                Annot::SingletonNumber(inner) => {
                    Some(self.make_number_expr(inner.1, inner.2.as_str()))
                }
                Annot::Typeof(to) => self.entity_name_or_expr_for_typeof(to),
                _ => None,
            },
            _ => None,
        }
    }

    fn entity_name_or_expr_for_typeof(
        &mut self,
        to: &AnnotTypeof<Index<Loc>, pack::Packed<Index<Loc>>>,
    ) -> Option<P<Node>> {
        if let Some(expr) = self.packed_to_computed_key_expr(&to.t) {
            return Some(expr);
        }
        if !to.qname.is_empty() {
            let mut cur = self.ident(to.qname[0].as_str());
            for seg in &to.qname[1..] {
                cur = self.f.new_property_access_expression(
                    cur,
                    None,
                    self.ident(seg.as_str()),
                    NodeFlags::None,
                );
            }
            return Some(cur);
        }
        None
    }

    fn convert_value(&mut self, val: &pack::PackedValue<Index<Loc>>, as_const: bool) -> P<Node> {
        match val {
            Value::AsConst(inner) => self.convert_value(inner, true),
            Value::StringVal(_) => self.keyword_type(Kind::StringKeyword),
            Value::StringLit(inner) => self
                .f
                .new_literal_type_node(self.string_lit(inner.1.as_str())),
            Value::NumberVal(_) => self.keyword_type(Kind::NumberKeyword),
            Value::NumberLit(inner) => {
                let expr = self.make_number_expr(inner.1, inner.2.as_str());
                self.f.new_literal_type_node(expr)
            }
            Value::BigIntVal(_) => self.keyword_type(Kind::BigIntKeyword),
            Value::BigIntLit(inner) => {
                let expr = self.make_bigint_expr(inner.2.as_str());
                self.f.new_literal_type_node(expr)
            }
            Value::BooleanVal(_) => self.keyword_type(Kind::BooleanKeyword),
            Value::BooleanLit(inner) => {
                self.f.new_literal_type_node(self.f.new_token(if inner.1 {
                    Kind::TrueKeyword
                } else {
                    Kind::FalseKeyword
                }))
            }
            Value::UniqueSymbol(_) => self.f.new_type_operator_node(
                Kind::UniqueKeyword,
                self.keyword_type(Kind::SymbolKeyword),
            ),
            Value::NullLit(_) => self
                .f
                .new_literal_type_node(self.f.new_token(Kind::NullKeyword)),
            Value::TemplateLiteral(tl) => self.convert_template_literal_type(&tl.quasis, &tl.types),
            Value::EmptyConstArrayLit(_) => {
                let tup = self.f.new_tuple_type_node(self.node_list(Vec::new()));
                if as_const {
                    self.f.new_type_operator_node(Kind::ReadonlyKeyword, tup)
                } else {
                    tup
                }
            }
            Value::ArrayLit(arr) => {
                if as_const {
                    let mut elems = Vec::with_capacity(arr.elements.len() + 1);
                    elems.push(self.convert_packed(&arr.elem_t));
                    for e in &arr.elements {
                        elems.push(self.convert_packed(e));
                    }
                    let tup = self.f.new_tuple_type_node(self.node_list(elems));
                    self.f.new_type_operator_node(Kind::ReadonlyKeyword, tup)
                } else {
                    let mut types = Vec::with_capacity(arr.elements.len() + 1);
                    types.push(self.convert_packed(&arr.elem_t));
                    for e in &arr.elements {
                        types.push(self.convert_packed(e));
                    }
                    let elem = if types.len() == 1 {
                        types[0]
                    } else {
                        self.f.new_union_type_node(self.node_list(types))
                    };
                    self.f.new_array_type_node(elem)
                }
            }
            Value::FunExpr(fe) => {
                let (tparams, params, ret) = self.convert_fun_sig_parts(&fe.def);
                let fn_ty = self
                    .f
                    .new_function_type_node(tparams, Some(params), Some(ret));
                if fe.statics.is_empty() {
                    fn_ty
                } else {
                    let (ctparams, cparams, cret) = self.convert_fun_sig_parts(&fe.def);
                    let mut members = vec![self.f.new_call_signature_declaration(
                        ctparams,
                        Some(cparams),
                        Some(cret),
                    )];
                    for (k, (_, t)) in &fe.statics {
                        let ty = self.convert_packed(t);
                        members.push(self.f.new_property_signature_declaration(
                            None,
                            self.prop_name(k.as_str()),
                            None,
                            Some(ty),
                            None,
                        ));
                    }
                    self.f.new_type_literal_node(self.node_list(members))
                }
            }
            Value::ClassExpr(inner) => {
                let cls_name = self.fresh_name("cls_expr");
                let mut cls_mods = vec![Kind::DeclareKeyword];
                if inner.1.abstract_ {
                    cls_mods.push(Kind::AbstractKeyword);
                }
                let tparams = self.convert_tparams(&inner.1.tparams);
                let heritage =
                    self.convert_class_heritage(&inner.1.extends, &[], &inner.1.implements);
                let members = self.convert_class_sig_members(&inner.1);
                self.extra_stmts.push(self.f.new_class_declaration(
                    self.modifiers(&cls_mods),
                    Some(self.ident(&cls_name)),
                    tparams,
                    heritage,
                    members,
                ));
                self.f.new_type_query_node(self.ident(&cls_name), None)
            }
            Value::ObjLit(obj) => {
                let readonly = as_const || obj.frozen;
                self.convert_obj_value_props_to_type_literal(&obj.props, readonly)
            }
            Value::DeclareModuleImplicitlyExportedObject(obj) => {
                self.convert_obj_value_props_to_type_literal(&obj.props, false)
            }
            Value::ObjSpreadLit(obj) => {
                let readonly = as_const || obj.frozen;
                let mut parts = Vec::new();
                for elem in obj.elems.iter() {
                    match elem {
                        ObjValueSpreadElem::ObjValueSpreadElem(t) => {
                            parts.push(self.convert_packed(t));
                        }
                        ObjValueSpreadElem::ObjValueSpreadSlice(props) => {
                            parts.push(
                                self.convert_obj_value_props_to_type_literal(props, readonly),
                            );
                        }
                    }
                }
                if parts.len() == 1 {
                    parts[0]
                } else {
                    self.f.new_intersection_type_node(self.node_list(parts))
                }
            }
        }
    }

    fn convert_obj_value_props_to_type_literal(
        &mut self,
        props: &BTreeMap<FlowSmolStr, ObjValueProp<Index<Loc>, pack::Packed<Index<Loc>>>>,
        force_readonly: bool,
    ) -> P<Node> {
        let mut members = Vec::new();
        for (k, prop) in props {
            let pname = self.prop_name(k.as_str());
            match prop {
                ObjValueProp::ObjValueField(inner) => {
                    let (_, t, pol) = inner.as_ref();
                    let mods = if force_readonly || *pol == Polarity::Positive {
                        self.modifiers(&[Kind::ReadonlyKeyword])
                    } else {
                        None
                    };
                    let (opt, ty) = match t {
                        pack::Packed::Annot(a) if let Annot::Optional(inner_t) = a.as_ref() => {
                            (true, self.convert_packed(inner_t))
                        }
                        other => (false, self.convert_packed(other)),
                    };
                    let q = opt.then(|| self.f.new_token(Kind::QuestionToken));
                    members.push(self.f.new_property_signature_declaration(
                        mods,
                        pname,
                        q,
                        Some(ty),
                        None,
                    ));
                }
                ObjValueProp::ObjValueAccess(acc) => {
                    self.push_single_interface_prop(
                        pname,
                        &InterfaceProp::InterfaceAccess(acc.clone()),
                        false,
                        false,
                        &mut members,
                    );
                }
                ObjValueProp::ObjValueMethod(ms) => {
                    let any_optional = ms.iter().any(|m| m.optional);
                    for (i, m) in ms.iter().enumerate() {
                        let (tparams, params, ret) = self.convert_fun_sig_parts(&m.def);
                        let mname = if i == 0 {
                            pname
                        } else {
                            self.clone_prop_name(pname)
                        };
                        let q = any_optional.then(|| self.f.new_token(Kind::QuestionToken));
                        members.push(self.f.new_method_signature_declaration(
                            None,
                            mname,
                            q,
                            tparams,
                            Some(params),
                            Some(ret),
                        ));
                    }
                }
            }
        }
        self.f.new_type_literal_node(self.node_list(members))
    }

    fn convert_annot(&mut self, annot: &pack::PackedAnnot<Index<Loc>>) -> P<Node> {
        match annot {
            Annot::Any(_)
            | Annot::Exists(_)
            | Annot::InferTypeImpliedBound(_)
            | Annot::ComponentMissingRenders(_) => self.keyword_type(Kind::AnyKeyword),
            Annot::Mixed(_) => self.keyword_type(Kind::UnknownKeyword),
            Annot::Empty(_) => self.keyword_type(Kind::NeverKeyword),
            Annot::Void(_) => self.keyword_type(Kind::VoidKeyword),
            Annot::Undefined(_) => self.keyword_type(Kind::UndefinedKeyword),
            Annot::Null(_) => self
                .f
                .new_literal_type_node(self.f.new_token(Kind::NullKeyword)),
            Annot::Symbol(_) => self.keyword_type(Kind::SymbolKeyword),
            Annot::UniqueSymbol(_) => self.f.new_type_operator_node(
                Kind::UniqueKeyword,
                self.keyword_type(Kind::SymbolKeyword),
            ),
            Annot::Number(_) => self.keyword_type(Kind::NumberKeyword),
            Annot::BigInt(_) => self.keyword_type(Kind::BigIntKeyword),
            Annot::String(_) => self.keyword_type(Kind::StringKeyword),
            Annot::Boolean(_) => self.keyword_type(Kind::BooleanKeyword),
            Annot::ObjectBuiltin(_) => self.keyword_type(Kind::ObjectKeyword),
            Annot::ThisType(inner) => self.intrinsic_type_app("ThisType", &inner.1),
            Annot::ExactObjectType(_) => self.f.new_type_literal_node(self.node_list(Vec::new())),
            Annot::Optional(inner) => {
                let t = self.convert_packed(inner);
                let undef = self.keyword_type(Kind::UndefinedKeyword);
                self.f.new_union_type_node(self.node_list(vec![t, undef]))
            }
            Annot::Maybe(inner) => {
                let t = self.convert_packed(&inner.1);
                let null = self
                    .f
                    .new_literal_type_node(self.f.new_token(Kind::NullKeyword));
                let undef = self.keyword_type(Kind::UndefinedKeyword);
                self.f
                    .new_union_type_node(self.node_list(vec![t, null, undef]))
            }
            Annot::Union(u) => {
                let mut types = Vec::with_capacity(u.ts.len() + 2);
                types.push(self.convert_packed(&u.t0));
                types.push(self.convert_packed(&u.t1));
                for t in &u.ts {
                    types.push(self.convert_packed(t));
                }
                self.f.new_union_type_node(self.node_list(types))
            }
            Annot::Intersection(i) => {
                let mut types = Vec::with_capacity(i.ts.len() + 2);
                types.push(self.convert_packed(&i.t0));
                types.push(self.convert_packed(&i.t1));
                for t in &i.ts {
                    types.push(self.convert_packed(t));
                }
                self.f.new_intersection_type_node(self.node_list(types))
            }
            Annot::Tuple(tup) => {
                let mut all_readonly = !tup.elems.is_empty();
                let mut elems = Vec::with_capacity(tup.elems.len());
                for elem in &tup.elems {
                    match elem {
                        TupleElement::TupleElement(data) => {
                            if data.polarity != Polarity::Positive {
                                all_readonly = false;
                            }
                            let t = self.convert_packed(&data.t);
                            if let Some(name) = &data.name {
                                let q =
                                    data.optional.then(|| self.f.new_token(Kind::QuestionToken));
                                elems.push(self.f.new_named_tuple_member(
                                    None,
                                    self.ident(name.as_str()),
                                    q,
                                    t,
                                ));
                            } else if data.optional {
                                elems.push(self.f.new_optional_type_node(t));
                            } else {
                                elems.push(t);
                            }
                        }
                        TupleElement::TupleSpread(data) => {
                            all_readonly = false;
                            let t = self.convert_packed(&data.t);
                            if let Some(name) = &data.name {
                                elems.push(self.f.new_named_tuple_member(
                                    Some(self.f.new_token(Kind::DotDotDotToken)),
                                    self.ident(name.as_str()),
                                    None,
                                    t,
                                ));
                            } else {
                                elems.push(self.f.new_rest_type_node(t));
                            }
                        }
                    }
                }
                let tup_node = self.f.new_tuple_type_node(self.node_list(elems));
                if all_readonly {
                    self.f
                        .new_type_operator_node(Kind::ReadonlyKeyword, tup_node)
                } else {
                    tup_node
                }
            }
            Annot::Array(inner) => {
                let elem = self.convert_packed(&inner.1);
                self.f.new_array_type_node(elem)
            }
            Annot::ReadOnlyArray(inner) => {
                let elem = self.convert_packed(&inner.1);
                let arr = self.f.new_array_type_node(elem);
                self.f.new_type_operator_node(Kind::ReadonlyKeyword, arr)
            }
            Annot::SingletonString(inner) => self
                .f
                .new_literal_type_node(self.string_lit(inner.1.as_str())),
            Annot::SingletonNumber(inner) => {
                let expr = self.make_number_expr(inner.1, inner.2.as_str());
                self.f.new_literal_type_node(expr)
            }
            Annot::SingletonBigInt(inner) => {
                let expr = self.make_bigint_expr(inner.2.as_str());
                self.f.new_literal_type_node(expr)
            }
            Annot::SingletonBoolean(inner) => {
                self.f.new_literal_type_node(self.f.new_token(if inner.1 {
                    Kind::TrueKeyword
                } else {
                    Kind::FalseKeyword
                }))
            }
            Annot::Uppercase(inner) => self.intrinsic_type_app("Uppercase", &inner.1),
            Annot::Lowercase(inner) => self.intrinsic_type_app("Lowercase", &inner.1),
            Annot::Capitalize(inner) => self.intrinsic_type_app("Capitalize", &inner.1),
            Annot::Uncapitalize(inner) => self.intrinsic_type_app("Uncapitalize", &inner.1),
            Annot::TemplateLiteral(tl) => self.convert_template_literal_type(&tl.quasis, &tl.types),
            Annot::Typeof(to) => {
                let targs = to.targs.as_ref().map(|ts| {
                    let nodes: Vec<P<Node>> = ts.iter().map(|t| self.convert_packed(t)).collect();
                    self.node_list(nodes)
                });
                if let Some(entity) = self.packed_to_entity_name(&to.t) {
                    self.f.new_type_query_node(entity, targs)
                } else {
                    // Fallback: synthesize a local var of that type and emit `typeof __to_k`.
                    let tmp = self.fresh_name("typeof");
                    let ty = self.convert_packed(&to.t);
                    self.extra_stmts
                        .push(self.make_var_decl(&tmp, ty, true, false));
                    self.f.new_type_query_node(self.ident(&tmp), targs)
                }
            }
            Annot::Bound(b) => {
                let name = b.name.as_str();
                if name == "this" {
                    return self.f.new_this_type_node();
                }
                let mut found_constraint: Option<Option<P<Node>>> = None;
                for (infer_name, constraint, used) in self.active_infer_params.iter_mut().rev() {
                    if infer_name == name {
                        let c = if !*used {
                            *used = true;
                            *constraint
                        } else {
                            None
                        };
                        found_constraint = Some(c);
                        break;
                    }
                }
                if let Some(constraint) = found_constraint {
                    let tp = self.f.new_type_parameter_declaration(
                        None,
                        self.ident(name),
                        constraint,
                        None,
                        None,
                    );
                    return self.f.new_infer_type_node(tp);
                }
                self.f.new_type_reference_node(self.ident(name), None)
            }
            Annot::NoInfer(inner) => self.intrinsic_type_app("NoInfer", inner),
            Annot::PropertyType(pt) => {
                let obj = self.convert_packed(&pt.obj);
                let idx = self
                    .f
                    .new_literal_type_node(self.string_lit(pt.prop.as_str()));
                self.f.new_indexed_access_type_node(obj, idx)
            }
            Annot::ElementType(et) => {
                let obj = self.convert_packed(&et.obj);
                let elem = self.convert_packed(&et.elem);
                self.f.new_indexed_access_type_node(obj, elem)
            }
            Annot::EnumValue(inner) | Annot::Enum(inner) => self.convert_packed(&inner.1),
            Annot::OptionalIndexedAccessNonMaybeType(oia) => {
                let obj = self.convert_packed(&oia.obj);
                let non_null = self.f.new_type_reference_node(
                    self.ident("NonNullable"),
                    Some(self.node_list(vec![obj])),
                );
                let idx = self.convert_packed(&oia.index);
                self.f.new_indexed_access_type_node(non_null, idx)
            }
            Annot::OptionalIndexedAccessResultType(oia) => {
                let res = self.convert_packed(&oia.non_maybe_result);
                let undef = self.keyword_type(Kind::UndefinedKeyword);
                self.f.new_union_type_node(self.node_list(vec![res, undef]))
            }
            Annot::NonMaybeType(inner) => self.intrinsic_type_app("NonNullable", &inner.1),
            Annot::Omit(inner) => {
                let obj = self.convert_packed(&inner.1);
                let keys = self.convert_packed(&inner.2);
                self.f.new_type_reference_node(
                    self.ident("Omit"),
                    Some(self.node_list(vec![obj, keys])),
                )
            }
            Annot::ReadOnly(inner) => self.intrinsic_type_app("Readonly", &inner.1),
            Annot::Partial(inner) => self.intrinsic_type_app("Partial", &inner.1),
            Annot::Required(inner) => self.intrinsic_type_app("Required", &inner.1),
            Annot::Keys(inner) => {
                let t = self.convert_packed(&inner.1);
                self.f.new_type_operator_node(Kind::KeyOfKeyword, t)
            }
            Annot::Values(inner) => {
                let t1 = self.convert_packed(&inner.1);
                let t2 = self.convert_packed(&inner.1);
                let k = self.f.new_type_operator_node(Kind::KeyOfKeyword, t2);
                self.f.new_indexed_access_type_node(t1, k)
            }
            Annot::Exact(inner) => self.convert_packed(&inner.1),
            Annot::Renders(r) => self.convert_packed(&r.arg),
            Annot::ExportsT(inner) => {
                self.has_dynamic_import = true;
                let arg = self
                    .f
                    .new_literal_type_node(self.string_lit(inner.1.as_str()));
                self.f.new_import_type_node(true, arg, None, None, None)
            }
            Annot::Conditional(cond) => {
                let check = self.convert_packed(&cond.check_type);
                let saved_len = self.active_infer_params.len();
                // Convert all infer-param bounds BEFORE activating any infer param so
                // `infer V extends U` resolves `U` as a TypeReference instead of a nested `infer U`.
                if let TParams::Poly(poly) = &cond.infer_tparams {
                    let staged: Vec<(String, Option<P<Node>>, bool)> = poly
                        .tparams
                        .iter()
                        .map(|tp| {
                            let constraint = tp.bound.as_ref().map(|b| self.convert_packed(b));
                            (tp.name.to_string(), constraint, false)
                        })
                        .collect();
                    self.active_infer_params.extend(staged);
                }
                let extends = self.convert_packed(&cond.extends_type);
                self.active_infer_params.truncate(saved_len);
                let true_ty = self.convert_packed(&cond.true_type);
                let false_ty = self.convert_packed(&cond.false_type);
                self.f
                    .new_conditional_type_node(check, extends, true_ty, false_ty)
            }
            Annot::ObjKeyMirror(km) => {
                let obj = self.convert_packed(&km.obj);
                let keyof = self.f.new_type_operator_node(Kind::KeyOfKeyword, obj);
                let tp = self.f.new_type_parameter_declaration(
                    None,
                    self.ident("__K"),
                    Some(keyof),
                    None,
                    None,
                );
                self.f.new_mapped_type_node(
                    None,
                    tp,
                    None,
                    None,
                    Some(self.f.new_type_reference_node(self.ident("__K"), None)),
                    Some(self.node_list(Vec::new())),
                )
            }
            Annot::ClassT(inner) => {
                let inst = self.convert_packed(&inner.1);
                let ctor = self.f.new_construct_signature_declaration(
                    None,
                    Some(self.node_list(vec![self.f.new_parameter_declaration(
                        None,
                        Some(self.f.new_token(Kind::DotDotDotToken)),
                        self.ident("args"),
                        None,
                        Some(self.f.new_array_type_node(self.keyword_type(Kind::AnyKeyword))),
                        None,
                    )])),
                    Some(inst),
                );
                self.f.new_type_literal_node(self.node_list(vec![ctor]))
            }
            Annot::FunAnnot(inner) => {
                let (tparams, params, ret) = self.convert_fun_sig_parts(&inner.1);
                self.f
                    .new_function_type_node(tparams, Some(params), Some(ret))
            }
            Annot::ComponentAnnot(inner) => self.convert_component_sig(&inner.1),
            Annot::MappedTypeAnnot(mt) => {
                let src = self.convert_packed(&mt.source_type);
                let constraint = if mt.inline_keyof {
                    self.f.new_type_operator_node(Kind::KeyOfKeyword, src)
                } else {
                    src
                };
                let tp = self.f.new_type_parameter_declaration(
                    None,
                    self.ident(mt.key_tparam.name.as_str()),
                    Some(constraint),
                    None,
                    None,
                );
                let name_type = mt.name_type.as_ref().map(|nt| self.convert_packed(nt));
                let readonly_token = match (&mt.variance_op, mt.variance) {
                    (Some(MappedTypeVarianceOp::Add), _) => Some(self.f.new_token(Kind::PlusToken)),
                    (Some(MappedTypeVarianceOp::Remove), _) => {
                        Some(self.f.new_token(Kind::MinusToken))
                    }
                    (None, Polarity::Positive) => Some(self.f.new_token(Kind::ReadonlyKeyword)),
                    _ => None,
                };
                let question_token = match mt.optional {
                    MappedTypeOptionalFlag::PlusOptional => Some(self.f.new_token(Kind::PlusToken)),
                    MappedTypeOptionalFlag::MinusOptional => {
                        Some(self.f.new_token(Kind::MinusToken))
                    }
                    MappedTypeOptionalFlag::Optional => Some(self.f.new_token(Kind::QuestionToken)),
                    MappedTypeOptionalFlag::NoOptionalFlag => None,
                };
                let prop_ty = self.convert_packed(&mt.property_type);
                self.f.new_mapped_type_node(
                    readonly_token,
                    tp,
                    name_type,
                    question_token,
                    Some(prop_ty),
                    Some(self.node_list(Vec::new())),
                )
            }
            Annot::ObjAnnot(obj) => {
                let mut members = Vec::new();
                if let ObjKind::IndexedObj { dicts, .. } = &obj.obj_kind {
                    for dict in dicts.iter() {
                        members.push(self.convert_dict(dict));
                    }
                }
                self.push_obj_annot_props(&obj.props, &mut members);
                self.push_computed_obj_annot_props(&obj.computed_props, &mut members);
                match &obj.proto {
                    ObjAnnotProto::ObjAnnotCallable(calls) => {
                        for call in calls.iter() {
                            members.push(self.packed_to_call_signature(call, false));
                        }
                    }
                    ObjAnnotProto::ObjAnnotExplicitProto(_)
                    | ObjAnnotProto::ObjAnnotImplicitProto => {}
                }
                self.f.new_type_literal_node(self.node_list(members))
            }
            Annot::ObjSpreadAnnot(spread) => {
                let mut parts = Vec::new();
                for elem in spread.elems.iter() {
                    match elem {
                        ObjSpreadAnnotElem::ObjSpreadAnnotElem(t) => {
                            parts.push(self.convert_packed(t));
                        }
                        ObjSpreadAnnotElem::ObjSpreadAnnotSlice(slice) => {
                            let mut members = Vec::new();
                            for dict in &slice.dicts {
                                members.push(self.convert_dict(dict));
                            }
                            self.push_obj_annot_props(&slice.props, &mut members);
                            self.push_computed_obj_annot_props(&slice.computed_props, &mut members);
                            parts.push(self.f.new_type_literal_node(self.node_list(members)));
                        }
                    }
                }
                if parts.len() == 1 {
                    parts[0]
                } else {
                    self.f.new_intersection_type_node(self.node_list(parts))
                }
            }
            Annot::InlineInterface(inner) => {
                let sig = &inner.1;
                if sig.abstract_
                    && sig.constructs.len() == 1
                    && sig.props.is_empty()
                    && sig.calls.is_empty()
                    && sig.extends.is_empty()
                {
                    if let pack::Packed::Annot(a) = &sig.constructs[0] {
                        if let Annot::FunAnnot(fn_inner) = a.as_ref() {
                            let (tparams, params, ret) = self.convert_fun_sig_parts(&fn_inner.1);
                            return self.f.new_constructor_type_node(
                                self.modifiers(&[Kind::AbstractKeyword]),
                                tparams,
                                Some(params),
                                Some(ret),
                            );
                        }
                    }
                }
                let mut members = Vec::new();
                self.push_interface_props(&sig.props, &mut members);
                self.push_computed_interface_props(&sig.computed_props, &mut members);
                for call in &sig.calls {
                    members.push(self.packed_to_call_signature(call, false));
                }
                for c in &sig.constructs {
                    members.push(self.packed_to_call_signature(c, true));
                }
                for dict in &sig.dicts {
                    members.push(self.convert_dict(dict));
                }
                let lit = self.f.new_type_literal_node(self.node_list(members));
                if sig.extends.is_empty() {
                    lit
                } else {
                    let mut parts: Vec<P<Node>> =
                        sig.extends.iter().map(|e| self.convert_packed(e)).collect();
                    parts.push(lit);
                    self.f.new_intersection_type_node(self.node_list(parts))
                }
            }
        }
    }

    fn push_obj_annot_props(
        &mut self,
        props: &BTreeMap<FlowSmolStr, ObjAnnotProp<Index<Loc>, pack::Packed<Index<Loc>>>>,
        out: &mut Vec<P<Node>>,
    ) {
        for (k, prop) in props {
            let pname = self.prop_name(k.as_str());
            self.push_single_obj_annot_prop(pname, prop, out);
        }
    }

    fn push_computed_obj_annot_props(
        &mut self,
        props: &[(
            pack::Packed<Index<Loc>>,
            ObjAnnotProp<Index<Loc>, pack::Packed<Index<Loc>>>,
        )],
        out: &mut Vec<P<Node>>,
    ) {
        for (key, prop) in props {
            if let Some(expr) = self.packed_to_computed_key_expr(key) {
                let pname = self.f.new_computed_property_name(expr);
                self.push_single_obj_annot_prop(pname, prop, out);
            }
        }
    }

    fn push_single_obj_annot_prop(
        &mut self,
        pname: P<Node>,
        prop: &ObjAnnotProp<Index<Loc>, pack::Packed<Index<Loc>>>,
        out: &mut Vec<P<Node>>,
    ) {
        match prop {
            ObjAnnotProp::ObjAnnotField(inner) => {
                let (_, t, pol) = inner.as_ref();
                let (opt, inner_t) = match t {
                    pack::Packed::Annot(a) if let Annot::Optional(inner_t) = a.as_ref() => {
                        (true, inner_t.as_ref())
                    }
                    other => (false, other),
                };
                let mods = if *pol == Polarity::Positive {
                    self.modifiers(&[Kind::ReadonlyKeyword])
                } else {
                    None
                };
                let ty = self.convert_packed(inner_t);
                let q = opt.then(|| self.f.new_token(Kind::QuestionToken));
                out.push(
                    self.f
                        .new_property_signature_declaration(mods, pname, q, Some(ty), None),
                );
            }
            ObjAnnotProp::ObjAnnotAccess(acc) => {
                self.push_single_interface_prop(
                    pname,
                    &InterfaceProp::InterfaceAccess(acc.clone()),
                    false,
                    false,
                    out,
                );
            }
            ObjAnnotProp::ObjAnnotMethod(methods) => {
                let any_optional = methods.iter().any(|m| m.optional);
                for (i, m) in methods.iter().enumerate() {
                    let (tparams, params, ret) = self.convert_fun_sig_parts(&m.def);
                    let mname = if i == 0 {
                        pname
                    } else {
                        self.clone_prop_name(pname)
                    };
                    let q = any_optional.then(|| self.f.new_token(Kind::QuestionToken));
                    out.push(self.f.new_method_signature_declaration(
                        None,
                        mname,
                        q,
                        tparams,
                        Some(params),
                        Some(ret),
                    ));
                }
            }
        }
    }

    fn intrinsic_type_app(&mut self, name: &str, arg: &pack::Packed<Index<Loc>>) -> P<Node> {
        let a = self.convert_packed(arg);
        self.f
            .new_type_reference_node(self.ident(name), Some(self.node_list(vec![a])))
    }

    fn convert_template_literal_type(
        &mut self,
        quasis: &[FlowSmolStr],
        types: &[pack::Packed<Index<Loc>>],
    ) -> P<Node> {
        if types.is_empty() {
            let text = quasis.first().map(|q| q.as_str()).unwrap_or("");
            let lit = self
                .f
                .new_no_substitution_template_literal(alloc_str(text), TokenFlags::None);
            return self.f.new_literal_type_node(lit);
        }
        let head_text = quasis.first().map(|q| q.as_str()).unwrap_or("");
        let head =
            self.f
                .new_template_head(alloc_str(head_text), alloc_str(head_text), TokenFlags::None);
        let mut spans = Vec::with_capacity(types.len());
        for (i, t) in types.iter().enumerate() {
            let ty = self.convert_packed(t);
            let q_text = quasis.get(i + 1).map(|q| q.as_str()).unwrap_or("");
            let lit = if i + 1 == types.len() {
                self.f
                    .new_template_tail(alloc_str(q_text), alloc_str(q_text), TokenFlags::None)
            } else {
                self.f
                    .new_template_middle(alloc_str(q_text), alloc_str(q_text), TokenFlags::None)
            };
            spans.push(self.f.new_template_literal_type_span(ty, lit));
        }
        self.f
            .new_template_literal_type_node(head, self.node_list(spans))
    }

    fn clone_prop_name(&self, pname: P<Node>) -> P<Node> {
        match pname.kind() {
            Kind::Identifier => self.ident(pname.text()),
            Kind::StringLiteral => self.string_lit(pname.text()),
            Kind::PrivateIdentifier => {
                let n = self.f.new_private_identifier(alloc_str(pname.text()));
                n.set_loc(self.alloc_synth_text(pname.text()));
                n
            }
            _ => pname,
        }
    }

    fn prop_name(&self, name: &str) -> P<Node> {
        if !name.is_empty()
            && tsrs_scanner::is_identifier_text(name, tsrs_core::LanguageVariant::Standard)
        {
            self.ident(name)
        } else {
            self.string_lit(name)
        }
    }

    fn make_number_expr(&self, val: f64, raw: &str) -> P<Node> {
        if val < 0.0 || raw.starts_with('-') {
            let pos_raw = raw.strip_prefix('-').unwrap_or(raw);
            let num = self
                .f
                .new_numeric_literal(alloc_str(pos_raw), TokenFlags::None);
            self.f.new_prefix_unary_expression(Kind::MinusToken, num)
        } else {
            let text = if raw.is_empty() {
                tsrs_core::jsnum::format_ecma_finite(val)
            } else {
                raw.to_string()
            };
            self.f
                .new_numeric_literal(alloc_str(&text), TokenFlags::None)
        }
    }

    fn make_bigint_expr(&self, raw: &str) -> P<Node> {
        let with_n = |s: &str| {
            if s.ends_with('n') {
                s.to_string()
            } else {
                format!("{s}n")
            }
        };
        if let Some(rest) = raw.strip_prefix('-') {
            let lit = self
                .f
                .new_big_int_literal(alloc_str(&with_n(rest)), TokenFlags::None);
            self.f.new_prefix_unary_expression(Kind::MinusToken, lit)
        } else {
            self.f
                .new_big_int_literal(alloc_str(&with_n(raw)), TokenFlags::None)
        }
    }
}

fn sanitize_or_keep_name(name: &str, idx: usize) -> String {
    if name.is_empty() {
        format!("__sig_d_{idx}")
    } else {
        name.to_string()
    }
}
