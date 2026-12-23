/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use dupe::Dupe;
use flow_aloc::ALoc;
use flow_common::error_ref::FunctionReferenceKind;
use flow_common::reason;
use flow_common::reason::Reason;
use flow_data_structure_wrapper::smol_str::FlowSmolStr;
use flow_env_builder::env_api::DefLocType;
use flow_parser::ast;
use flow_parser::ast::function::Body as FunctionBody;
use flow_parser::ast::function::Function;
use flow_parser::ast::function::ReturnAnnot;
use flow_parser::ast_visitor;
use flow_parser::ast_visitor::AstVisitor;
use flow_parser::loc_sig::LocSig;
use flow_parser::polymorphic_ast_mapper;
use flow_typing_context::Context;
use flow_typing_errors::error_message;
use flow_typing_flow_common::flow_js_utils;
use flow_typing_flow_common::obj_type;
use flow_typing_flow_js::flow_js;
use flow_typing_flow_js::implicit_instantiation;
use flow_typing_flow_js::tvar_resolver;
use flow_typing_flow_js_env::FlowJsEnv;
use flow_typing_loc_env::func_class_sig_types::ConfigTypes;
use flow_typing_loc_env::func_class_sig_types::func::Func;
use flow_typing_loc_env::func_class_sig_types::func::Kind;
use flow_typing_loc_env::func_class_sig_types::param;
use flow_typing_type::type_;
use flow_typing_type::type_::AnnotatedOrInferred;
use flow_typing_type::type_::PolyTKind;
use flow_typing_type::type_::Type;
use flow_typing_type::type_::UseOp;
use flow_typing_type::type_::type_collector::TypeCollector;
use flow_typing_type::type_util;
use flow_typing_utils::abnormal::CheckExprError;
use flow_typing_utils::type_env;
use flow_typing_utils::type_operation_utils;
use flow_utils_concurrency::job_error::JobError;

use crate::func_params;
use crate::statement;

/// Adds `t` to `collector`, or flows it into `tout` when there is no collector.
fn add_or_flow<'cx>(
    cx: &mut Context<'cx>,
    collector: Option<&TypeCollector>,
    t: Type,
    use_op: UseOp,
    tout: &Type,
) -> Result<(), JobError> {
    match collector {
        Some(collector) => {
            collector.add(t);
            Ok(())
        }
        None => flow_js::flow_t_non_speculating(cx, use_op, (&t, tout)),
    }
}

enum SingleReturnLoc {
    Unset,
    Single(ALoc, type_::InlineArgKind),
    Multiple,
}

impl SingleReturnLoc {
    fn record(&mut self, loc: Option<(ALoc, type_::InlineArgKind)>) {
        *self = match (&*self, loc) {
            (SingleReturnLoc::Unset, Some((loc, kind))) => SingleReturnLoc::Single(loc, kind),
            _ => SingleReturnLoc::Multiple,
        };
    }

    fn into_option(self) -> Option<(ALoc, type_::InlineArgKind)> {
        match self {
            SingleReturnLoc::Single(loc, kind) => Some((loc, kind)),
            SingleReturnLoc::Unset | SingleReturnLoc::Multiple => None,
        }
    }
}

struct FuncScopeVisitor<'a, 'cx, 'b> {
    cx: &'a mut Context<'cx>,
    has_return_annot: bool,
    ret_annot_loc: ALoc,
    return_t: &'b Type,
    yield_t: &'b Type,
    next_t: &'b Type,
    /// What the body returns, when the return type is inferred as the union of it.
    returns: Option<&'b TypeCollector>,
    /// AST location of the sole inferred return expression (non-generator functions only).
    single_return_loc: SingleReturnLoc,
    /// What the body of a generator yields and returns, when its type arguments are inferred as
    /// the unions of them.
    generator_targs: Option<&'b (TypeCollector, TypeCollector)>,
    body_loc: ALoc,
    kind: &'b Kind,
    exhaust: &'b Option<(RefCell<Vec<Type>>, Vec<ALoc>, (Type, UseOp))>,
    returns_ts_void: bool,
    no_return: bool,
    has_throw: bool,
    no_yield: bool,
}

impl<'ast> AstVisitor<'ast, ALoc, (ALoc, Type), &'ast ALoc, JobError>
    for FuncScopeVisitor<'_, '_, '_>
{
    fn normalize_loc(loc: &'ast ALoc) -> &'ast ALoc {
        loc
    }

    fn normalize_type(type_: &'ast (ALoc, Type)) -> &'ast ALoc {
        &type_.0
    }

    fn function_(
        &mut self,
        _loc: &'ast ALoc,
        _expr: &'ast ast::function::Function<ALoc, (ALoc, Type)>,
    ) -> Result<(), JobError> {
        Ok(())
    }

    fn component_declaration(
        &mut self,
        _loc: &'ast ALoc,
        _component: &'ast ast::statement::ComponentDeclaration<ALoc, (ALoc, Type)>,
    ) -> Result<(), JobError> {
        Ok(())
    }

    fn switch(
        &mut self,
        loc: &'ast ALoc,
        switch: &'ast ast::statement::Switch<ALoc, (ALoc, Type)>,
    ) -> Result<(), JobError> {
        let (ref exhaust_loc, ref t) = switch.exhaustive_out;
        if let Some((exhaustive_ts, exhaust_locs, _)) = self.exhaust {
            if exhaust_locs.contains(exhaust_loc) {
                exhaustive_ts.borrow_mut().push(t.dupe());
            }
        }
        ast_visitor::switch_default(self, loc, switch)
    }

    fn yield_(
        &mut self,
        loc: &'ast (ALoc, Type),
        yield_expr: &'ast ast::expression::Yield<ALoc, (ALoc, Type)>,
    ) -> Result<(), JobError> {
        let (_, ref t) = yield_expr.result_out;
        let use_op = UseOp::op(type_::RootUseOp::GeneratorYield {
            value: match &yield_expr.argument {
                Some(expr) => {
                    let mut mapper = flow_typing_utils::typed_ast_utils::UntypedAstMapper;
                    let Ok(untyped_expr) = polymorphic_ast_mapper::expression(&mut mapper, expr);
                    type_::ValueReference::Expression(Box::new(reason::mk_expression_reference(
                        &untyped_expr,
                    )))
                }
                None => type_::ValueReference::Expression(Box::new(
                    flow_common::error_ref::ExpressionReferenceData {
                        loc: loc.0.dupe(),
                        kind: flow_common::error_ref::ExpressionReferenceKind::Undefined,
                    },
                )),
            },
        });
        let yields = self.generator_targs.map(|(yields, _)| yields);
        add_or_flow(self.cx, yields, t.dupe(), use_op, self.yield_t)?;
        self.no_yield = false;
        ast_visitor::yield_default(self, loc, yield_expr)
    }

    // Override statement so that we have the loc for return
    fn statement(
        &mut self,
        stmt: &'ast ast::statement::Statement<ALoc, (ALoc, Type)>,
    ) -> Result<(), JobError> {
        match &**stmt {
            ast::statement::StatementInner::Return {
                inner: return_stmt, ..
            } => {
                let loc = stmt.loc().dupe();
                self.custom_return(loc, return_stmt)?;
            }
            ast::statement::StatementInner::Throw { .. } => {
                self.has_throw = true;
            }
            _ => {}
        }
        ast_visitor::statement_default(self, stmt)
    }
}

impl FuncScopeVisitor<'_, '_, '_> {
    fn visit(
        &mut self,
        statements: &[ast::statement::Statement<ALoc, (ALoc, Type)>],
    ) -> Result<(), JobError> {
        self.statement_list(statements)?;
        if !self.has_return_annot {
            if self.no_return && self.has_throw {
                let reason = reason::mk_reason(None, self.body_loc.dupe());
                let t = type_::empty_t::make(reason);
                add_or_flow(
                    self.cx,
                    self.returns,
                    t,
                    type_::unknown_use(),
                    self.return_t,
                )?;
            }
            if self.no_yield {
                let t = type_::void::make(reason::mk_reason(None, self.body_loc.dupe()));
                let yields = self.generator_targs.map(|(yields, _)| yields);
                add_or_flow(self.cx, yields, t, type_::unknown_use(), self.yield_t)?;
            }
        }
        Ok(())
    }

    fn custom_return(
        &mut self,
        loc: ALoc,
        return_stmt: &ast::statement::Return<ALoc, (ALoc, Type)>,
    ) -> Result<(), JobError> {
        let (_, ref argument_t) = return_stmt.return_out;
        let bare_return_t;
        let t = if self.returns_ts_void && return_stmt.argument.is_none() {
            bare_return_t = type_::ts_void::at(loc.dupe());
            &bare_return_t
        } else {
            argument_t
        };
        if let Some((_, returns)) = self.generator_targs {
            returns.add(t.dupe());
        }
        let t = match self.kind {
            Kind::Async => {
                // Convert the return expression's type T to Promise<T>. If the
                // expression type is itself a Promise<T>, ensure we still return
                // a Promise<T> via Promise.resolve.
                let async_return_reason = reason::mk_reason(None, loc.dupe());
                let awaited =
                    type_operation_utils::promise::await_(self.cx, &async_return_reason, t)?;
                flow_js::FlowJs::get_builtin_typeapp(
                    self.cx,
                    &reason::mk_reason(type_util::desc_of_t(t).cloned(), loc.dupe()),
                    None,
                    "Promise",
                    vec![awaited],
                )
            }
            Kind::Generator { .. } => {
                // Convert the return expression's type R to Generator<Y,R,N>, where
                // Y and R are internals, installed earlier.
                flow_js::FlowJs::get_builtin_typeapp(
                    self.cx,
                    &reason::mk_reason(type_util::desc_of_t(t).cloned(), loc.dupe()),
                    None,
                    "Generator",
                    vec![self.yield_t.dupe(), t.dupe(), self.next_t.dupe()],
                )
            }
            Kind::AsyncGenerator { .. } => flow_js::FlowJs::get_builtin_typeapp(
                self.cx,
                &reason::mk_reason(type_util::desc_of_t(t).cloned(), loc.dupe()),
                None,
                "AsyncGenerator",
                vec![self.yield_t.dupe(), t.dupe(), self.next_t.dupe()],
            ),
            _ => t.dupe(),
        };
        let arg_loc = return_stmt
            .argument
            .as_ref()
            .map_or_else(|| loc.dupe(), |expr| expr.loc().0.dupe());
        let branch_loc = match self.kind {
            Kind::Async => loc.dupe(),
            _ => arg_loc.dupe(),
        };
        if self.returns.is_some()
            && !matches!(
                self.kind,
                Kind::Generator { .. } | Kind::AsyncGenerator { .. }
            )
            && !matches!(
                &*t,
                type_::TypeInner::DefT(_, def_t) if matches!(&**def_t, type_::DefTInner::EmptyT)
            )
        {
            let inline_kind = return_stmt.argument.as_ref().map_or(
                type_::InlineArgKind::None,
                type_util::inline_arg_kind_of_expr,
            );
            let inline_kind = if matches!(self.kind, Kind::Async) {
                inline_kind.as_async()
            } else {
                inline_kind
            };
            self.single_return_loc.record(Some((arg_loc, inline_kind)));
        }
        let use_op = UseOp::op(type_::RootUseOp::FunReturnStatement {
            value: match &return_stmt.argument {
                Some(expr) => {
                    let mut mapper = flow_typing_utils::typed_ast_utils::UntypedAstMapper;
                    let Ok(untyped_expr) = polymorphic_ast_mapper::expression(&mut mapper, expr);
                    type_::ValueReference::Expression(Box::new(reason::mk_expression_reference(
                        &untyped_expr,
                    )))
                }
                None => type_::ValueReference::Expression(Box::new(
                    flow_common::error_ref::ExpressionReferenceData {
                        loc,
                        kind: if self.returns_ts_void {
                            flow_common::error_ref::ExpressionReferenceKind::Void
                        } else {
                            flow_common::error_ref::ExpressionReferenceKind::Undefined
                        },
                    },
                )),
            },
        });
        if !self.has_return_annot {
            self.cx
                .add_missing_local_annot_lower_bound(self.ret_annot_loc.dupe(), t.dupe());
        }
        match self.returns {
            Some(collector)
                if !matches!(
                    self.kind,
                    Kind::Generator { .. } | Kind::AsyncGenerator { .. }
                ) =>
            {
                collector.add_with_branch_loc(t, branch_loc);
            }
            _ => add_or_flow(self.cx, self.returns, t, use_op, self.return_t)?,
        }
        self.no_return = false;
        Ok(())
    }
}

pub fn this_param<C: crate::func_params_intf::Config>(fparams: &param::Param<C>) -> Option<Type> {
    func_params::this::<C>(fparams.this_.as_ref())
}

pub fn default_constructor<C: ConfigTypes>(reason: Reason) -> Func<C> {
    Func {
        reason: reason.dupe(),
        function_reference_kind: FunctionReferenceKind::DefaultConstructor,
        kind: Kind::Ctor,
        tparams: None,
        fparams: func_params::empty(Rc::new(|_, _, _| None)),
        body: None,
        return_t: AnnotatedOrInferred::Annotated(type_::void::why(reason.dupe())),
        returns: None,
        effect_: type_::ReactEffectType::ArbitraryEffect,
        ret_annot_loc: reason.loc().dupe(),
        statics: None,
        literal: false,
        ts_void_end: false,
    }
}

pub fn field_initializer<C: ConfigTypes>(
    reason: Reason,
    name: FlowSmolStr,
    expr: ast::expression::Expression<ALoc, ALoc>,
    annot_loc: ALoc,
    return_annot_or_inferred: AnnotatedOrInferred,
    fills_annotated_symbol: bool,
) -> Func<C> {
    Func {
        reason,
        function_reference_kind: FunctionReferenceKind::FunctionType,
        kind: Kind::FieldInit {
            name,
            expr,
            fills_annotated_symbol,
        },
        tparams: None,
        fparams: func_params::empty(Rc::new(|_, _, _| None)),
        body: None,
        return_t: return_annot_or_inferred,
        returns: None,
        effect_: type_::ReactEffectType::ArbitraryEffect,
        ret_annot_loc: annot_loc,
        statics: None,
        literal: false,
        ts_void_end: false,
    }
}

pub fn functiontype<'a, C: crate::func_params_intf::Config>(
    cx: &mut Context<'a>,
    arrow: bool,
    func_loc: Option<ALoc>,
    this_default: Type,
    this_status: type_::ThisStatus,
    x: &Func<C>,
    inferred_return_loc: Option<(ALoc, type_::InlineArgKind)>,
) -> Type {
    let Func {
        reason,
        kind,
        tparams,
        fparams,
        return_t,
        effect_,
        ..
    } = x;
    let (this_type, this_status) = match func_params::this::<C>(fparams.this_.as_ref()) {
        Some(t) => {
            let status = if this_status == type_::ThisStatus::ThisMethod {
                type_::ThisStatus::ThisMethodWithExplicitThis
            } else {
                this_status
            };
            (t, status)
        }
        None => (this_default.dupe(), this_status),
    };
    let return_t = match return_t {
        AnnotatedOrInferred::Inferred(t)
            if !matches!(
                cx.typing_mode(),
                flow_typing_context::TypingMode::CheckingMode
            ) && !func_params::all_params_annotated::<C>(
                &fparams.params,
                fparams.rest.as_ref(),
            ) =>
        {
            let reason = type_util::reason_of_t(t);
            cx.mk_placeholder(reason.dupe(), type_::mixed_t::why(reason.dupe()), false)
        }
        _ => type_util::type_t_of_annotated_or_inferred(return_t).dupe(),
    };
    let type_guard = match kind {
        Kind::TypeGuard(p) => Some(p.dupe()),
        _ => None,
    };
    let funtype = type_::FunType {
        this_t: (this_type.dupe(), this_status),
        params: func_params::value::<C>(&fparams.params).into(),
        rest_param: func_params::rest::<C>(fparams.rest.as_ref()),
        return_t,
        inferred_return_loc: match inferred_return_loc {
            Some((loc, kind)) => type_::InferredReturnLoc(Some(loc), kind),
            None => type_::InferredReturnLoc::default(),
        },
        effect_: effect_.clone(),
        type_guard,
        def_reason: reason.dupe(),
        function_reference_kind: x.function_reference_kind,
        strictness_kind: cx.type_strictness_kind(),
        literal: x.literal,
    };
    let statics_t = statics_t(cx, x);
    let t = Type::new(type_::TypeInner::DefT(
        reason.dupe(),
        type_::DefT::new(type_::DefTInner::FunT(statics_t, Rc::new(funtype))),
    ));
    if !arrow {
        if let Some(loc) = func_loc {
            type_env::bind_function_this(cx, this_type, loc);
        }
    }
    type_util::poly_type_of_tparams(
        type_::poly::Id::generate_id(),
        tparams.clone(),
        t,
        cx.type_strictness_kind(),
        PolyTKind::Regular,
    )
}

pub fn methodtype<'a, C: crate::func_params_intf::Config>(
    cx: &mut Context<'a>,
    method_this_loc: Option<ALoc>,
    this_default: Type,
    x: &Func<C>,
) -> Type {
    let Func {
        reason,
        kind,
        tparams,
        fparams,
        return_t,
        effect_,
        ..
    } = x;
    let params = func_params::value::<C>(&fparams.params);
    let rest_param = func_params::rest::<C>(fparams.rest.as_ref());
    let this_anno_t = func_params::this::<C>(fparams.this_.as_ref());
    if let (Some(t), Some(loc)) = (&this_anno_t, method_this_loc) {
        type_env::bind_function_this(cx, t.dupe(), loc);
    }
    let param_this_t = this_anno_t.unwrap_or(this_default);
    let type_guard = match kind {
        Kind::TypeGuard(g) => Some(g.dupe()),
        _ => None,
    };
    let mut funtype = type_::mk_boundfunctiontype(
        param_this_t,
        Some(effect_.clone()),
        params,
        rest_param,
        reason.dupe(),
        x.function_reference_kind,
        type_guard,
        type_util::type_t_of_annotated_or_inferred(return_t).dupe(),
    );
    funtype.strictness_kind = cx.type_strictness_kind();
    if fparams.this_.is_some() {
        funtype.this_t.1 = type_::ThisStatus::ThisMethodWithExplicitThis;
    }
    funtype.literal = x.literal;
    let statics_t = statics_t(cx, x);
    let t = Type::new(type_::TypeInner::DefT(
        reason.dupe(),
        type_::DefT::new(type_::DefTInner::FunT(statics_t, Rc::new(funtype))),
    ));
    type_util::poly_type_of_tparams(
        type_::poly::Id::generate_id(),
        tparams.clone(),
        t,
        cx.type_strictness_kind(),
        PolyTKind::Regular,
    )
}

fn statics_t<C: ConfigTypes>(cx: &mut Context<'_>, x: &Func<C>) -> Type {
    match &x.statics {
        Some(t) => t.dupe(),
        None => obj_type::mk_with_proto(
            cx,
            x.reason.dupe(),
            type_::ObjKind::Inexact,
            None,
            None,
            None,
            Type::new(type_::TypeInner::FunProtoT(x.reason.dupe())),
            type_::ObjLiteral::of_literal(x.literal),
        ),
    }
}

pub fn gettertype<C: ConfigTypes>(x: &Func<C>) -> Type {
    type_util::type_t_of_annotated_or_inferred(&x.return_t).dupe()
}

pub fn settertype<C: crate::func_params_intf::Config>(x: &Func<C>) -> Type {
    let params = func_params::value::<C>(&x.fparams.params);
    match params.as_slice() {
        // setters must have exactly one param. more than one is a syntax error,
        // so ignore any extras
        [param, ..] => type_util::slot_value_t(&param.t, param.optional),
        [] => type_::any_t::error(x.reason.dupe()),
    }
}

pub fn toplevels<'a, C: crate::func_params_intf::Config>(
    cx: &mut Context<'a>,
    x: &Func<C>,
) -> Result<
    (
        Option<C::Ast>,
        Option<FunctionBody<ALoc, (ALoc, Type)>>,
        Option<ast::expression::Expression<ALoc, (ALoc, Type)>>,
        Option<(ALoc, type_::InlineArgKind)>,
    ),
    CheckExprError,
> {
    let Func {
        reason: reason_fn,
        kind,
        fparams,
        body,
        ret_annot_loc,
        return_t,
        returns,
        ts_void_end,
        ..
    } = x;
    let ret_annot_loc = ret_annot_loc.dupe();
    let body_loc = match body {
        Some(FunctionBody::BodyBlock((loc, _))) => loc.dupe(),
        Some(FunctionBody::BodyExpression(expr)) => expr.loc().dupe(),
        None => ALoc::none(),
    };
    let reason = reason::mk_reason(None, body_loc.dupe());

    // Set the scope early so default exprs can reference earlier params
    let prev_scope_kind = {
        let var_scope_kind = match kind {
            Kind::Ordinary | Kind::FieldInit { .. } | Kind::TypeGuard(_) => {
                flow_env_builder::name_def_types::ScopeKind::Ordinary
            }
            Kind::Async => flow_env_builder::name_def_types::ScopeKind::Async,
            Kind::Generator { .. } => flow_env_builder::name_def_types::ScopeKind::Generator,
            Kind::AsyncGenerator { .. } => {
                flow_env_builder::name_def_types::ScopeKind::AsyncGenerator
            }
            Kind::Ctor => flow_env_builder::name_def_types::ScopeKind::Ctor,
        };
        type_env::set_scope_kind(cx, var_scope_kind)
    };

    let params_ast = func_params::eval::<C, _>(
        cx,
        &fparams.params,
        fparams.rest.as_ref(),
        fparams.this_.as_ref(),
        &*fparams.reconstruct,
    )?;

    // What the function returns at its end: its generator's return type, or its return type.
    let (yield_t, next_t, end_t, generator_targs) = match kind {
        Kind::Generator { return_loc } | Kind::AsyncGenerator { return_loc } => {
            let async_ = matches!(kind, Kind::AsyncGenerator { .. });
            // A generator without a return annotation takes the `TNext` inferred from its body.
            let inferred_next = |cx: &mut Context| {
                type_env::find_write(
                    cx,
                    DefLocType::OrdinaryNameLoc,
                    reason::mk_reason(None, return_loc.dupe()),
                )
            };
            let (yield_t, next_t, return_targ, generator_targs) = match return_t {
                AnnotatedOrInferred::Annotated(t) => {
                    let (yield_t, next_t, return_targ) =
                        annotated_generator_targs(cx, &reason, async_, t)?;
                    (yield_t, next_t, return_targ, None)
                }
                AnnotatedOrInferred::Hinted(t) => {
                    let (yield_t, _, return_targ) =
                        annotated_generator_targs(cx, &reason, async_, t)?;
                    (yield_t, inferred_next(cx), return_targ, None)
                }
                AnnotatedOrInferred::Inferred(_) => {
                    // The unions of what the body yields and returns, read once the body is
                    // checked.
                    let targs = (TypeCollector::create(), TypeCollector::create());
                    let yield_t = tvar_resolver::mk_lazy_fully_resolved_of_collector(
                        cx,
                        reason.dupe().replace_desc(None),
                        &targs.0,
                    );
                    let return_targ = tvar_resolver::mk_lazy_fully_resolved_of_collector(
                        cx,
                        reason.dupe(),
                        &targs.1,
                    );
                    (yield_t, inferred_next(cx), return_targ, Some(targs))
                }
            };
            let (iterable, generator) = match kind {
                Kind::Generator { .. } => ("Iterable", "Generator"),
                Kind::AsyncGenerator { .. } => ("AsyncIterable", "AsyncGenerator"),
                _ => unreachable!("Bad kind"),
            };
            let return_use_op = if generator_targs.is_none() {
                UseOp::op(type_::RootUseOp::GeneratorReturn(Box::new(
                    ret_annot_loc.dupe(),
                )))
            } else {
                type_::unknown_use()
            };
            // The type arguments of an inferred return type are what the body yields and returns.
            if generator_targs.is_none() {
                let t = flow_js::FlowJs::get_builtin_typeapp(
                    cx,
                    &reason,
                    None,
                    iterable,
                    vec![yield_t.dupe(), return_targ.dupe(), next_t.dupe()],
                );
                let return_t = type_util::type_t_of_annotated_or_inferred(return_t);
                flow_js::flow_t_non_speculating(cx, return_use_op.dupe(), (return_t, &t))?;
            }
            {
                let t = flow_js::FlowJs::get_builtin_typeapp(
                    cx,
                    &reason,
                    None,
                    generator,
                    vec![yield_t.dupe(), return_targ.dupe(), next_t.dupe()],
                );
                let return_t = type_util::type_t_of_annotated_or_inferred(return_t);
                add_or_flow(cx, returns.as_ref(), t, return_use_op, return_t)?;
            }
            (yield_t, next_t, return_targ, generator_targs)
        }
        _ => (
            type_::mixed_t::make(reason.dupe().replace_desc(None)),
            type_::mixed_t::make(reason.dupe().replace_desc(None)),
            type_util::type_t_of_annotated_or_inferred(return_t).dupe(),
            None,
        ),
    };

    enum ReconstructBody {
        None,
        BodyBlock(ALoc, Option<ast::Syntax<ALoc, Arc<[ast::Comment<ALoc>]>>>),
        BodyExpression,
    }
    let (statements, reconstruct_body, maybe_implicit_void_return): (
        Vec<ast::statement::Statement<ALoc, ALoc>>,
        ReconstructBody,
        bool,
    ) = match body {
        None => (vec![], ReconstructBody::None, true),
        Some(FunctionBody::BodyBlock((loc, block))) => (
            block.body.to_vec(),
            ReconstructBody::BodyBlock(loc.dupe(), block.comments.dupe()),
            true,
        ),
        Some(FunctionBody::BodyExpression(expr)) => {
            let return_stmt =
                ast::statement::Statement(Arc::new(ast::statement::StatementInner::Return {
                    loc: expr.loc().dupe(),
                    inner: Arc::new(ast::statement::Return {
                        argument: Some(expr.dupe()),
                        comments: None,
                        return_out: expr.loc().dupe(),
                    }),
                }));
            (vec![return_stmt], ReconstructBody::BodyExpression, false)
        }
    };

    let (has_return_annot, return_t) = match return_t {
        AnnotatedOrInferred::Inferred(t) => (false, t.dupe()),
        AnnotatedOrInferred::Annotated(t) | AnnotatedOrInferred::Hinted(t) => (true, t.dupe()),
    };
    let returns_ts_void = *ts_void_end;

    // statement visit pass
    let statements_ast = statement::statement_list(cx, &statements)?;

    let body_ast = match reconstruct_body {
        ReconstructBody::None => None,
        ReconstructBody::BodyBlock(loc, comments) => Some(FunctionBody::BodyBlock((
            loc,
            ast::statement::Block {
                body: Arc::from(statements_ast.as_slice()),
                comments,
            },
        ))),
        ReconstructBody::BodyExpression => match statements_ast.as_slice() {
            [stmt] => match &**stmt {
                ast::statement::StatementInner::Return { inner: ret, .. }
                    if let Some(argument) = &ret.argument =>
                {
                    Some(FunctionBody::BodyExpression(argument.clone()))
                }
                ast::statement::StatementInner::Expression {
                    inner: expr_stmt, ..
                } => Some(FunctionBody::BodyExpression(expr_stmt.expression.clone())),
                _ => panic!("expected return body"),
            },
            _ => panic!("expected return body"),
        },
    };

    // build return type for void funcs
    let (init_ast, exhaust) = if maybe_implicit_void_return {
        let loc = if has_return_annot {
            ret_annot_loc.dupe()
        } else {
            type_util::loc_of_t(&return_t).dupe()
        };
        let upper_reason = reason::mk_reason(None, loc.dupe());
        let (use_op, void_t, init_ast): (
            UseOp,
            Type,
            Option<ast::expression::Expression<ALoc, (ALoc, Type)>>,
        ) = match kind {
            Kind::Ordinary | Kind::Ctor => {
                let t = if returns_ts_void {
                    type_::ts_void::at(loc.dupe())
                } else {
                    type_::void::at(loc.dupe())
                };
                let use_op = UseOp::op(type_::RootUseOp::FunImplicitReturn(Box::new(
                    type_::FunImplicitReturnData {
                        fn_loc: reason_fn.loc().dupe(),
                        fn_kind: flow_common::error_ref::ExpressionFunctionKind::Normal,
                        upper: upper_reason.dupe(),
                        upper_t: flow_js_utils::type_or_type_desc_for_error(&return_t),
                        type_guard: false,
                    },
                )));
                (use_op, t, None)
            }
            Kind::Async => {
                let reason = reason::mk_reason(
                    reason::VirtualReasonDesc::RType("Promise".into()),
                    loc.dupe(),
                );
                let void_t_val = if returns_ts_void {
                    type_::ts_void::at(loc.dupe())
                } else {
                    type_::void::at(loc.dupe())
                };
                let t = flow_js::FlowJs::get_builtin_typeapp(
                    cx,
                    &reason,
                    None,
                    "Promise",
                    vec![void_t_val],
                );
                let use_op = UseOp::op(type_::RootUseOp::FunImplicitReturn(Box::new(
                    type_::FunImplicitReturnData {
                        fn_loc: reason_fn.loc().dupe(),
                        fn_kind: flow_common::error_ref::ExpressionFunctionKind::Async,
                        upper: upper_reason.dupe(),
                        upper_t: flow_js_utils::type_or_type_desc_for_error(&return_t),
                        type_guard: false,
                    },
                )));
                let use_op = UseOp::frame(
                    type_::FrameUseOp::ImplicitTypeParam(type_::ImplicitTypeParamLoc(None)),
                    use_op,
                );
                (use_op, t, None)
            }
            Kind::Generator { .. } => {
                let reason = reason::mk_reason(
                    reason::VirtualReasonDesc::RType("Generator".into()),
                    loc.dupe(),
                );
                let void_t_val = type_::void::at(loc.dupe());
                let t = flow_js::FlowJs::get_builtin_typeapp(
                    cx,
                    &reason,
                    None,
                    "Generator",
                    vec![yield_t.dupe(), void_t_val, next_t.dupe()],
                );
                let use_op = UseOp::op(type_::RootUseOp::FunImplicitReturn(Box::new(
                    type_::FunImplicitReturnData {
                        fn_loc: reason_fn.loc().dupe(),
                        fn_kind: flow_common::error_ref::ExpressionFunctionKind::Generator,
                        upper: upper_reason.dupe(),
                        upper_t: flow_js_utils::type_or_type_desc_for_error(&return_t),
                        type_guard: false,
                    },
                )));
                let use_op = UseOp::frame(
                    type_::FrameUseOp::ImplicitTypeParam(type_::ImplicitTypeParamLoc(None)),
                    use_op,
                );
                (use_op, t, None)
            }
            Kind::AsyncGenerator { .. } => {
                let reason = reason::mk_reason(
                    reason::VirtualReasonDesc::RType("AsyncGenerator".into()),
                    loc.dupe(),
                );
                let void_t_val = type_::void::at(loc.dupe());
                let t = flow_js::FlowJs::get_builtin_typeapp(
                    cx,
                    &reason,
                    None,
                    "AsyncGenerator",
                    vec![yield_t.dupe(), void_t_val, next_t.dupe()],
                );
                let use_op = UseOp::op(type_::RootUseOp::FunImplicitReturn(Box::new(
                    type_::FunImplicitReturnData {
                        fn_loc: reason_fn.loc().dupe(),
                        fn_kind: flow_common::error_ref::ExpressionFunctionKind::AsyncGenerator,
                        upper: upper_reason.dupe(),
                        upper_t: flow_js_utils::type_or_type_desc_for_error(&return_t),
                        type_guard: false,
                    },
                )));
                let use_op = UseOp::frame(
                    type_::FrameUseOp::ImplicitTypeParam(type_::ImplicitTypeParamLoc(None)),
                    use_op,
                );
                (use_op, t, None)
            }
            Kind::FieldInit {
                name,
                expr: e,
                fills_annotated_symbol,
            } => {
                let ast = statement::expression(
                    Some(flow_common::enclosing_context::EnclosingContext::NoContext),
                    None,
                    None,
                    cx,
                    e,
                )?;
                // The field is annotated with a bare `unique symbol` and this
                // initializer is what produces it, so the call stands for the
                // annotated symbol rather than one of its own. See the same
                // rule on a variable declaration in `statement::variable`.
                let t = if *fills_annotated_symbol && statement::is_symbol_constructor_call(cx, e) {
                    return_t.dupe()
                } else {
                    ast.loc().1.dupe()
                };
                let body = reason::mk_expression_reference(e);
                let use_op = UseOp::op(type_::RootUseOp::InitField(Box::new(
                    type_::InitFieldData {
                        op: reason_fn.dupe(),
                        field: name.dupe(),
                        body,
                    },
                )));
                (use_op, t, Some(ast))
            }
            Kind::TypeGuard(_) => {
                let t = type_::void::at(loc.dupe());
                let use_op = UseOp::op(type_::RootUseOp::FunImplicitReturn(Box::new(
                    type_::FunImplicitReturnData {
                        fn_loc: reason_fn.loc().dupe(),
                        fn_kind: flow_common::error_ref::ExpressionFunctionKind::Normal,
                        upper: upper_reason.dupe(),
                        upper_t: flow_js_utils::type_or_type_desc_for_error(&return_t),
                        type_guard: true,
                    },
                )));
                (use_op, t, None)
            }
        };

        let exhaust = match body {
            None => {
                add_or_flow(
                    cx,
                    returns.as_ref(),
                    void_t.dupe(),
                    use_op.dupe(),
                    &return_t,
                )?;
                None
            }
            Some(_) => {
                let (exhaustive, undeclared) = {
                    match cx.exhaustive_check(&body_loc) {
                        Some((locs, undeclared)) => (locs, undeclared),
                        None => {
                            flow_js_utils::add_output_non_speculating(
                                cx,
                                error_message::ErrorMessage::EInternal(Box::new((
                                    loc.dupe(),
                                    error_message::InternalError::MissingSwitchExhaustiveCheck,
                                ))),
                            );
                            (vec![], false)
                        }
                    }
                };
                Some((
                    RefCell::new(if undeclared {
                        vec![type_::void::at(body_loc.dupe())]
                    } else {
                        vec![]
                    }),
                    exhaustive,
                    (void_t, use_op),
                ))
            }
        };
        (init_ast, exhaust)
    } else {
        (None, None)
    };

    let mut visitor = FuncScopeVisitor {
        cx,
        has_return_annot,
        ret_annot_loc: ret_annot_loc.dupe(),
        return_t: &return_t,
        yield_t: &yield_t,
        next_t: &next_t,
        returns: returns.as_ref(),
        single_return_loc: SingleReturnLoc::Unset,
        generator_targs: generator_targs.as_ref(),
        body_loc: body_loc.dupe(),
        kind,
        exhaust: &exhaust,
        returns_ts_void,
        no_return: true,
        has_throw: false,
        no_yield: true,
    };
    visitor.visit(&statements_ast)?;
    let no_return = visitor.no_return;
    let mut single_return_loc = visitor.single_return_loc;

    if let Some((maybe_exhaustively_checked_ts, _, (void_t, use_op))) = &exhaust {
        // An async function without a `return` statement still returns a `Promise`.
        if no_return && let (Kind::Async, AnnotatedOrInferred::Annotated(_)) = (kind, &x.return_t) {
            let reason = type_util::reason_of_t(void_t);
            let empty_t = type_::empty_t::why(reason.dupe());
            let t =
                flow_js::FlowJs::get_builtin_typeapp(cx, reason, None, "Promise", vec![empty_t]);
            flow_js::flow_t_non_speculating(cx, use_op.dupe(), (&t, &return_t))?;
        }
        let ts = maybe_exhaustively_checked_ts.borrow();
        if type_operation_utils::type_assertions::non_exhaustive(cx, &ts)? {
            if let Some((_, generator_returns)) = &generator_targs {
                generator_returns.add(type_::void::at(type_util::loc_of_t(&return_t).dupe()));
            }
            // As in TypeScript, a function with a return annotation and no `return` statement
            // is checked by what it returns rather than its end's `undefined`.
            if no_return && let AnnotatedOrInferred::Annotated(_) = x.return_t {
                if !may_end_without_return(cx, &reason, kind, &end_t)? {
                    let void_t = type_::ts_void::at(type_util::loc_of_t(&return_t).dupe());
                    flow_js_utils::add_output_non_speculating(
                        cx,
                        flow_js_utils::incompatible_types_error(
                            &void_t,
                            &return_t,
                            use_op.dupe(),
                            None,
                        ),
                    );
                }
            } else {
                single_return_loc.record(None);
                add_or_flow(
                    cx,
                    returns.as_ref(),
                    void_t.dupe(),
                    use_op.dupe(),
                    &return_t,
                )?;
            }
        }
    }

    type_env::set_scope_kind(cx, prev_scope_kind);

    Ok((
        params_ast,
        body_ast,
        init_ast,
        single_return_loc.into_option(),
    ))
}

/// The yield, next and return types of a generator annotated with `annot`, an async generator if
/// `async_`, as the walk finds them. `Yield` is the intersection of its upper bounds (`mixed`
/// without any) and `Next` the union of its lower bounds for `Generator<Yield, Return, Next>` to be
/// a subtype of `annot`. `Return` is the union of its lower bounds for `annot` to be a subtype of
/// `Iterable<Yield, Return, Next>`.
pub fn annotated_generator_targs(
    cx: &mut Context,
    reason: &Reason,
    async_: bool,
    annot: &Type,
) -> Result<(Type, Type, Type), JobError> {
    let (iterable, generator) = if async_ {
        ("AsyncIterable", "AsyncGenerator")
    } else {
        ("Iterable", "Generator")
    };
    let env = &FlowJsEnv::entry();
    let bounds = |cx: &mut Context, name: &str, annot_is_lower: bool| {
        flow_js_utils::flow_js_result_to_job_error(implicit_instantiation::bounds_of_subtyping(
            cx,
            env,
            None,
            reason,
            3,
            |cx, markers| {
                let t =
                    flow_js::FlowJs::get_builtin_typeapp(cx, reason, None, name, markers.to_vec());
                if annot_is_lower {
                    (annot.dupe(), t)
                } else {
                    (t, annot.dupe())
                }
            },
        ))
    };
    let mut of_generator = bounds(cx, generator, false)?.into_iter();
    let mut yield_uppers = (of_generator.next().expect("bounds of `Yield`")).into_uppers();
    let next_lowers = (of_generator.nth(1).expect("bounds of `Next`")).into_lowers();
    let return_lowers = (bounds(cx, iterable, true)?.into_iter().nth(1))
        .expect("bounds of `Return`")
        .into_lowers();
    let yield_t = match (yield_uppers.next(), yield_uppers.next()) {
        (None, _) => type_::mixed_t::why(reason.dupe().replace_desc(None)),
        (Some(t), None) => t,
        (Some(t0), Some(t1)) => Type::new(type_::TypeInner::IntersectionT(
            reason.dupe().replace_desc(None),
            type_::inter_rep::make(t0, t1, yield_uppers.collect()),
        )),
    };
    let next = TypeCollector::create();
    for t in next_lowers {
        next.add(t);
    }
    let next_t =
        tvar_resolver::mk_fully_resolved_of_collector(cx, reason.dupe().replace_desc(None), &next);
    let return_ = TypeCollector::create();
    for t in return_lowers {
        return_.add(t);
    }
    let return_targ = tvar_resolver::mk_fully_resolved_of_collector(cx, reason.dupe(), &return_);
    Ok((yield_t, next_t, return_targ))
}

/// As in TypeScript, a function may end without a `return` statement when what it returns at its
/// end, awaited if it is async, includes `void`, or is `any` or `undefined`.
fn may_end_without_return(
    cx: &mut Context,
    reason: &Reason,
    kind: &Kind,
    end_t: &Type,
) -> Result<bool, JobError> {
    use type_::DefTInner;
    use type_::TypeInner;
    let end_t = match kind {
        Kind::Async | Kind::AsyncGenerator { .. } => {
            type_operation_utils::promise::await_(cx, reason, end_t)?
        }
        _ => end_t.dupe(),
    };
    let ts = flow_js_utils::flow_js_result_to_job_error(
        flow_js::FlowJs::possible_concrete_types_for_inspection(cx, reason, &end_t),
    )?;
    Ok(ts.iter().any(|t| match &**t {
        TypeInner::AnyT(..) => true,
        TypeInner::DefT(_, d) => match &**d {
            DefTInner::TsVoidT => true,
            DefTInner::VoidT(_) => ts.len() == 1,
            _ => false,
        },
        _ => false,
    }))
}

pub fn to_ctor_sig<C: ConfigTypes>(mut f: Func<C>) -> Func<C> {
    f.kind = Kind::Ctor;
    f
}

pub fn return_loc(func: &Function<ALoc, ALoc>) -> ALoc {
    match &func.return_ {
        ReturnAnnot::Available(annot) => annot.annotation.loc().dupe(),
        ReturnAnnot::TypeGuard(tg) => tg.loc.dupe(),
        ReturnAnnot::Missing(_) => match &func.body {
            FunctionBody::BodyExpression(expr) => expr.loc().dupe(),
            FunctionBody::BodyBlock((loc, _)) => ALoc::of_loc(loc.to_loc_exn().char_before()),
        },
    }
}
