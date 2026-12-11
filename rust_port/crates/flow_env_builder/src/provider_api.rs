/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::collections::BTreeMap;

use dupe::Dupe;
use dupe::IterDupedExt;
use flow_common::reason::VirtualReason;
use flow_common::reason::VirtualReasonDesc;
use flow_common::reason::mk_reason;
use flow_data_structure_wrapper::ord_map::FlowOrdMap;
use flow_data_structure_wrapper::ord_set::FlowOrdSet;
use flow_parser::loc_sig::LocSig;

use crate::find_providers::Entry;
use crate::find_providers::Env;
use crate::find_providers::State;
use crate::find_providers::WriteKind;
use crate::find_providers::all_entries;
use crate::find_providers::compute_provider_env;
use crate::find_providers::empty_env;
use crate::find_providers::get_providers_for_toplevel_var as fp_get_providers_for_toplevel_var;

#[derive(Debug, Clone, Dupe, PartialEq, Eq)]
pub struct Provider<L: LocSig> {
    pub reason: VirtualReason<L>,
    pub empty_array_writes: Option<FlowOrdSet<L>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefProviders<L: LocSig> {
    pub state: State,
    pub providers: Vec<Provider<L>>,
    pub array_providers: FlowOrdSet<L>,
    pub possible_generic_escape_locs: FlowOrdSet<L>,
}

#[derive(Debug, Clone)]
pub struct Info<L: LocSig> {
    pub all_exact_providers: FlowOrdSet<L>,
    pub all_array_providers: FlowOrdSet<L>,
    pub all_annotated_providers: FlowOrdSet<L>,
    pub all_providers_of_writes: BTreeMap<L, DefProviders<L>>,
    pub raw_env: Env<L>,
}

impl<L: LocSig> Default for Info<L> {
    fn default() -> Self {
        Self::empty()
    }
}

impl<L: LocSig> Info<L> {
    pub fn empty() -> Self {
        Info {
            all_exact_providers: FlowOrdSet::new(),
            all_array_providers: FlowOrdSet::new(),
            all_annotated_providers: FlowOrdSet::new(),
            all_providers_of_writes: BTreeMap::new(),
            raw_env: empty_env(),
        }
    }

    pub fn is_provider(&self, loc: &L) -> bool {
        self.all_exact_providers.contains(loc)
    }

    pub fn is_array_provider(&self, loc: &L) -> bool {
        self.all_array_providers.contains(loc)
    }

    pub fn is_provider_of_annotated(&self, loc: &L) -> bool {
        self.all_annotated_providers.contains(loc)
    }

    pub fn providers_of_def(&self, loc: &L) -> Option<&DefProviders<L>> {
        self.all_providers_of_writes.get(loc)
    }

    pub fn get_providers_for_toplevel_var(&self, var: &str) -> Option<FlowOrdMap<L, WriteKind>> {
        fp_get_providers_for_toplevel_var(var, &self.raw_env)
    }
}

pub fn is_provider_state_fully_initialized(state: &State) -> bool {
    match state {
        State::InitializedVar
        | State::AnnotatedVar { .. }
        | State::ArrayInitializedVar
        | State::EmptyArrayInitializedVar => true,
        State::UninitializedVar | State::NullInitializedVar => false,
    }
}

fn all_exact_providers<L: LocSig>(entries: &std::collections::BTreeSet<Entry<L>>) -> FlowOrdSet<L> {
    let mut result = FlowOrdSet::new();
    for entry in entries {
        for loc in entry.provider_locs.writes.keys() {
            result.insert(loc.dupe());
        }
    }
    result
}

fn all_array_providers<L: LocSig>(entries: &std::collections::BTreeSet<Entry<L>>) -> FlowOrdSet<L> {
    let mut result = FlowOrdSet::new();
    for entry in entries {
        result.extend(entry.provider_locs.array_writes.iter().duped());
    }
    result
}

fn all_annotated_providers<L: LocSig>(
    entries: &std::collections::BTreeSet<Entry<L>>,
) -> FlowOrdSet<L> {
    let mut result = FlowOrdSet::new();
    for entry in entries {
        if matches!(entry.state, State::AnnotatedVar { .. }) {
            for loc in entry.provider_locs.writes.keys() {
                result.insert(loc.dupe());
            }
        }
    }
    result
}

fn all_providers_of_writes<L: LocSig>(
    entries: &std::collections::BTreeSet<Entry<L>>,
) -> BTreeMap<L, DefProviders<L>> {
    let mut result = BTreeMap::new();

    for entry in entries {
        let mut providers: Vec<Provider<L>> = entry
            .provider_locs
            .writes
            .iter()
            .map(|(loc, write_kind)| {
                let reason = mk_reason(
                    VirtualReasonDesc::RIdentifier(entry.name.dupe()),
                    loc.dupe(),
                );
                let empty_array_writes = match write_kind {
                    WriteKind::Ordinary => None,
                    WriteKind::EmptyArray => Some(entry.provider_locs.array_writes.dupe()),
                };
                Provider {
                    reason,
                    empty_array_writes,
                }
            })
            .collect();

        providers.sort_by(|a, b| a.reason.loc().cmp(b.reason.loc()));

        let def_providers = DefProviders {
            state: entry.state,
            providers,
            array_providers: entry.provider_locs.array_writes.dupe(),
            possible_generic_escape_locs: entry.possible_generic_escape_locs.dupe(),
        };

        for loc in &entry.declare_locs {
            result.insert(loc.dupe(), def_providers.clone());
        }
        for loc in &entry.def_locs {
            result.insert(loc.dupe(), def_providers.clone());
        }
    }

    result
}

pub fn find_providers<L: LocSig + flow_parser_utils::jsdoc_type::JsdocLoc>(
    program: &flow_parser::ast::Program<L, L>,
    check_jsdoc: bool,
) -> Info<L> {
    let jsdoc_enabled = check_jsdoc && flow_parser_utils::jsdoc_type::enabled_for_loc(&program.loc);
    let jsdoc_annotated_locs = if jsdoc_enabled {
        collect_jsdoc_annotated_locs(program)
    } else {
        std::collections::BTreeSet::new()
    };
    let env = compute_provider_env(&program.statements, &jsdoc_annotated_locs);
    let entries = all_entries(&env);

    Info {
        all_exact_providers: all_exact_providers(&entries),
        all_array_providers: all_array_providers(&entries),
        all_annotated_providers: all_annotated_providers(&entries),
        all_providers_of_writes: all_providers_of_writes(&entries),
        raw_env: env,
    }
}

fn collect_jsdoc_annotated_locs<L: LocSig + flow_parser_utils::jsdoc_type::JsdocLoc>(
    program: &flow_parser::ast::Program<L, L>,
) -> std::collections::BTreeSet<L> {
    use std::ops::Deref;

    use flow_parser::ast;
    use flow_parser::ast_visitor;
    use flow_parser::ast_visitor::AstVisitor;
    use flow_parser_utils::jsdoc_type;

    if !program
        .all_comments
        .iter()
        .any(|c| c.kind == ast::CommentKind::Block)
    {
        return std::collections::BTreeSet::new();
    }

    struct Collector<'a, L: LocSig> {
        locs: std::collections::BTreeSet<L>,
        export_comments: Option<&'a ast::Syntax<L, ()>>,
    }

    impl<L: LocSig + jsdoc_type::JsdocLoc> Collector<'_, L> {
        fn record_func_params(
            &mut self,
            func: &ast::function::Function<L, L>,
            annot: &ast::types::Annotation<L, L>,
        ) {
            if let ast::types::TypeInner::Function { inner: fn_ty, .. } = annot.annotation.deref() {
                for (i, param) in func.params.params.iter().enumerate() {
                    if jsdoc_type::func_param_at(fn_ty, i).0.is_some()
                        && let ast::function::Param::RegularParam { argument, .. } = param
                    {
                        self.locs.insert(argument.loc().dupe());
                    }
                }
                if let Some(rest) = &func.params.rest
                    && jsdoc_type::rest_tail_annotation(fn_ty, func.params.params.len()).is_some()
                {
                    self.locs.insert(rest.argument.loc().dupe());
                }
            }
        }
    }

    impl<'ast, L: LocSig + jsdoc_type::JsdocLoc> AstVisitor<'ast, L> for Collector<'ast, L> {
        fn normalize_loc(loc: &'ast L) -> &'ast L {
            loc
        }

        fn normalize_type(type_: &'ast L) -> &'ast L {
            type_
        }

        fn program(&mut self, program: &'ast ast::Program<L, L>) -> Result<(), !> {
            for (i, stmt) in program.statements.iter().enumerate() {
                if i == 0 {
                    self.export_comments = program.comments.as_ref();
                }
                let Ok(()) = self.statement(stmt);
                self.export_comments = None;
            }
            Ok(())
        }

        fn statement(&mut self, stmt: &'ast ast::statement::Statement<L, L>) -> Result<(), !> {
            use ast::statement::StatementInner as S;
            if !matches!(
                stmt.deref(),
                S::VariableDeclaration { .. }
                    | S::FunctionDeclaration { .. }
                    | S::ExportNamedDeclaration { .. }
                    | S::ExportDefaultDeclaration { .. }
            ) {
                self.export_comments = None;
            }
            ast_visitor::statement_default(self, stmt)
        }

        fn export_named_declaration(
            &mut self,
            loc: &'ast L,
            decl: &'ast ast::statement::ExportNamedDeclaration<L, L>,
        ) -> Result<(), !> {
            let inherited = self.export_comments.take();
            if let Some(inner_decl) = &decl.declaration
                && matches!(
                    inner_decl.deref(),
                    ast::statement::StatementInner::VariableDeclaration { .. }
                        | ast::statement::StatementInner::FunctionDeclaration { .. }
                )
            {
                self.export_comments =
                    jsdoc_type::select_comments(decl.comments.as_ref(), inherited);
            }
            let Ok(()) = ast_visitor::export_named_declaration_default(self, loc, decl);
            self.export_comments = None;
            Ok(())
        }

        fn export_default_declaration(
            &mut self,
            loc: &'ast L,
            decl: &'ast ast::statement::ExportDefaultDeclaration<L, L>,
        ) -> Result<(), !> {
            let inherited = self.export_comments.take();
            if let ast::statement::export_default_declaration::Declaration::Declaration(inner_decl) =
                &decl.declaration
                && matches!(
                    inner_decl.deref(),
                    ast::statement::StatementInner::FunctionDeclaration { .. }
                )
            {
                self.export_comments =
                    jsdoc_type::select_comments(decl.comments.as_ref(), inherited);
            }
            let Ok(()) = ast_visitor::export_default_declaration_default(self, loc, decl);
            self.export_comments = None;
            Ok(())
        }

        fn variable_declaration(
            &mut self,
            loc: &'ast L,
            decl: &'ast ast::statement::VariableDeclaration<L, L>,
        ) -> Result<(), !> {
            let outer = self.export_comments.take();
            for (idx, declarator) in decl.declarations.iter().enumerate() {
                if jsdoc_type::var_declarator(decl, outer, idx).is_some() {
                    self.locs.insert(declarator.id.loc().dupe());
                }
            }
            let Ok(()) = ast_visitor::variable_declaration_default(self, loc, decl);
            Ok(())
        }

        fn function_declaration(
            &mut self,
            loc: &'ast L,
            func: &'ast ast::function::Function<L, L>,
        ) -> Result<(), !> {
            let outer = self.export_comments.take();
            if let Some(annot) = jsdoc_type::function_decl(func, outer) {
                self.record_func_params(func, &annot);
            }
            let Ok(()) = ast_visitor::function_declaration_default(self, loc, func);
            Ok(())
        }

        fn function_param(&mut self, param: &'ast ast::function::Param<L, L>) -> Result<(), !> {
            if jsdoc_type::param(param).is_some()
                && let ast::function::Param::RegularParam { argument, .. } = param
            {
                self.locs.insert(argument.loc().dupe());
            }
            let Ok(()) = ast_visitor::function_param_default(self, param);
            Ok(())
        }

        fn function_rest_param(
            &mut self,
            rest: &'ast ast::function::RestParam<L, L>,
        ) -> Result<(), !> {
            if jsdoc_type::rest_param(&rest.argument, rest.comments.as_ref()).is_some() {
                self.locs.insert(rest.argument.loc().dupe());
            }
            let Ok(()) = ast_visitor::function_rest_param_default(self, rest);
            Ok(())
        }

        fn class_method(&mut self, method: &'ast ast::class::Method<L, L>) -> Result<(), !> {
            if let Some(annot) = jsdoc_type::class_method(method) {
                let (_, func) = &method.value;
                match method.kind {
                    ast::class::MethodKind::Method => self.record_func_params(func, &annot),
                    ast::class::MethodKind::Set => {
                        if let Some(ast::function::Param::RegularParam { argument, .. }) =
                            func.params.params.first()
                        {
                            self.locs.insert(argument.loc().dupe());
                        }
                    }
                    ast::class::MethodKind::Get | ast::class::MethodKind::Constructor => {}
                }
            }
            let Ok(()) = ast_visitor::class_method_default(self, method);
            Ok(())
        }

        fn object_property(
            &mut self,
            prop: &'ast ast::expression::object::NormalProperty<L, L>,
        ) -> Result<(), !> {
            if let Some(annot) = jsdoc_type::object_property(prop) {
                match prop {
                    ast::expression::object::NormalProperty::Method {
                        value: (_, func), ..
                    } => {
                        self.record_func_params(func, &annot);
                    }
                    ast::expression::object::NormalProperty::Set {
                        value: (_, func), ..
                    } => {
                        if let Some(ast::function::Param::RegularParam { argument, .. }) =
                            func.params.params.first()
                        {
                            self.locs.insert(argument.loc().dupe());
                        }
                    }
                    ast::expression::object::NormalProperty::Init { .. }
                    | ast::expression::object::NormalProperty::Get { .. } => {}
                }
            }
            let Ok(()) = ast_visitor::object_property_default(self, prop);
            Ok(())
        }
    }

    let mut collector = Collector {
        locs: std::collections::BTreeSet::new(),
        export_comments: None,
    };
    let Ok(()) = collector.program(program);
    collector.locs
}
