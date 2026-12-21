/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::HashMap;
use std::collections::HashSet;
use std::ops::Deref;
use std::rc::Rc;

use dupe::Dupe;
use flow_aloc::ALoc;
use flow_common::polarity::Polarity;
use flow_common::reason::Name;
use flow_common::subst_name::OpKind;
use flow_common::subst_name::SubstName;
use flow_common::subst_name::SubstNameInner;
use flow_data_structure_wrapper::ord_map::FlowOrdMap;
use flow_data_structure_wrapper::smol_str::FlowSmolStr;
use flow_parser::ast;
use flow_parser::ast_visitor;
use flow_parser::ast_visitor::AstVisitor;
use flow_parser::loc_sig::LocSig;
use flow_typing_context::Context;
use flow_typing_errors::error_message::EPolarityMismatchData;
use flow_typing_errors::error_message::ErrorMessage;
use flow_typing_flow_common::flow_js_utils;
use flow_typing_flow_common::flow_js_utils::FlowJsException;
use flow_typing_flow_common::type_subst;
use flow_typing_flow_js_env::FlowJsEnv;
use flow_typing_type::type_;
use flow_typing_type::type_::ArrType;
use flow_typing_type::type_::ArrayATData;
use flow_typing_type::type_::DefTInner;
use flow_typing_type::type_::DepthTrace;
use flow_typing_type::type_::Destructor;
use flow_typing_type::type_::DestructorSpreadTupleTypeData;
use flow_typing_type::type_::DictType;
use flow_typing_type::type_::FunType;
use flow_typing_type::type_::GenericTData;
use flow_typing_type::type_::InstTypeInner;
use flow_typing_type::type_::NamespaceType;
use flow_typing_type::type_::ObjKind;
use flow_typing_type::type_::PolyTData;
use flow_typing_type::type_::Property;
use flow_typing_type::type_::PropertyInner;
use flow_typing_type::type_::ROArrayATData;
use flow_typing_type::type_::ReactAbstractComponentTData;
use flow_typing_type::type_::ResolvedArgData;
use flow_typing_type::type_::ResolvedParam;
use flow_typing_type::type_::ThisInstanceTData;
use flow_typing_type::type_::ThisTypeAppTData;
use flow_typing_type::type_::TupleATData;
use flow_typing_type::type_::Type;
use flow_typing_type::type_::TypeAppTData;
use flow_typing_type::type_::TypeInner;
use flow_typing_type::type_::TypeParam;
use flow_typing_type::type_::TypeParamInner;
use flow_typing_type::type_::TypeStrictnessKind;
use flow_typing_type::type_::TypeTKind;
use flow_typing_type::type_::UnresolvedArgData;
use flow_typing_type::type_::UnresolvedParam;
use flow_typing_type::type_::eval;
use flow_typing_type::type_::nominal;
use flow_typing_type::type_util::reason_of_t;

use crate::distribute_union_intersection;
use crate::flow_js::FlowJs;
use crate::speculation_kit;

#[derive(Clone)]
struct TParamInfo {
    loc: ALoc,
    name: FlowSmolStr,
    polarity: Polarity,
    is_this: bool,
}

fn ast_variance(v: Option<&ast::Variance<ALoc>>) -> Polarity {
    match v.map(|v| &v.kind) {
        Some(ast::VarianceKind::Plus | ast::VarianceKind::Readonly | ast::VarianceKind::Out) => {
            Polarity::Positive
        }
        Some(ast::VarianceKind::Minus | ast::VarianceKind::Writeonly | ast::VarianceKind::In) => {
            Polarity::Negative
        }
        Some(ast::VarianceKind::InOut) | None => Polarity::Neutral,
    }
}

fn tparams_of_ast(
    tparams: Option<&ast::types::TypeParams<ALoc, (ALoc, Type)>>,
    include_this: bool,
) -> BTreeMap<SubstName, TParamInfo> {
    let mut map = BTreeMap::new();
    if let Some(tps) = tparams {
        for tp in tps.params.iter() {
            map.insert(
                SubstName::name(tp.name.name.dupe()),
                TParamInfo {
                    loc: tp.name.loc.0.dupe(),
                    name: tp.name.name.dupe(),
                    polarity: ast_variance(tp.variance.as_ref()),
                    is_this: false,
                },
            );
        }
    }
    if include_this {
        map.insert(
            SubstName::name(FlowSmolStr::new_inline("this")),
            TParamInfo {
                loc: ALoc::none(),
                name: FlowSmolStr::new_inline("this"),
                polarity: Polarity::Positive,
                is_this: true,
            },
        );
    }
    map
}

fn generic_id_type(id: &ast::types::generic::Identifier<ALoc, (ALoc, Type)>) -> &Type {
    match id {
        ast::types::generic::Identifier::Unqualified(ident) => &ident.loc.1,
        ast::types::generic::Identifier::Qualified(q) => &q.id.loc.1,
        ast::types::generic::Identifier::ImportTypeAnnot(imp) => &imp.loc.1,
    }
}

fn unwrap_ignore_literal_indexer_keys(mut t: &Type) -> &Type {
    while let TypeInner::EvalT {
        type_: inner,
        defer_use_t,
        ..
    } = t.deref()
        && let type_::TypeDestructorTInner(_, _, d) = defer_use_t.deref()
        && matches!(d.deref(), Destructor::IgnoreLiteralIndexerKeys(_))
    {
        t = inner;
    }
    t
}

pub fn check_program<'cx>(
    cx: &mut Context<'cx>,
    tast: &ast::Program<ALoc, (ALoc, Type)>,
) -> Result<(), FlowJsException> {
    if flow_common::files::has_ts_ext(cx.file()) {
        return Ok(());
    }
    let env = FlowJsEnv::entry();
    let mut checker = PolarityChecker {
        cx,
        env: &env,
        scopes: vec![HashMap::new()],
    };
    checker.program(tast)
}

struct PolarityChecker<'a, 'cx> {
    cx: &'a mut Context<'cx>,
    env: &'a FlowJsEnv,
    /// Per-scope map from merged interface / declare-class name to its first
    /// declaration's explicit per-position variance (`interface_merging_libdefs`).
    scopes: Vec<HashMap<FlowSmolStr, Vec<Option<TParamInfo>>>>,
}

impl<'a, 'cx> PolarityChecker<'a, 'cx> {
    fn merged_tparams(
        &mut self,
        name: &FlowSmolStr,
        tparams: Option<&ast::types::TypeParams<ALoc, (ALoc, Type)>>,
    ) -> BTreeMap<SubstName, TParamInfo> {
        let mut map = tparams_of_ast(tparams, true);
        let Some(tps) = tparams else {
            return map;
        };
        let scope = self.scopes.last_mut().unwrap();
        if let Some(canonical) = scope.get(name) {
            if canonical.len() == tps.params.len() {
                for (tp, canon_opt) in tps.params.iter().zip(canonical.iter()) {
                    if tp.variance.is_none()
                        && let Some(canon) = canon_opt
                    {
                        map.insert(SubstName::name(tp.name.name.dupe()), canon.clone());
                    }
                }
            }
        } else {
            let entry = tps
                .params
                .iter()
                .map(|tp| {
                    tp.variance.as_ref().map(|v| TParamInfo {
                        loc: tp.name.loc.0.dupe(),
                        name: tp.name.name.dupe(),
                        polarity: ast_variance(Some(v)),
                        is_this: false,
                    })
                })
                .collect();
            scope.insert(name.dupe(), entry);
        }
        map
    }

    fn with_new_scope(
        &mut self,
        f: impl FnOnce(&mut Self) -> Result<(), FlowJsException>,
    ) -> Result<(), FlowJsException> {
        self.scopes.push(HashMap::new());
        let res = f(self);
        self.scopes.pop();
        res
    }

    fn check_generic_app(
        &mut self,
        tparams: &BTreeMap<SubstName, TParamInfo>,
        pol: Polarity,
        readonly: bool,
        id: &ast::types::generic::Identifier<ALoc, (ALoc, Type)>,
        targs: Option<&ast::types::TypeArgs<ALoc, (ALoc, Type)>>,
    ) -> Result<(), FlowJsException> {
        if let Some(targs) = targs {
            self.check_app(
                tparams,
                pol,
                readonly,
                generic_id_type(id),
                &targs.arguments,
            )?;
        }
        Ok(())
    }

    fn check_implements(
        &mut self,
        tparams: &BTreeMap<SubstName, TParamInfo>,
        impls: Option<&ast::class::Implements<ALoc, (ALoc, Type)>>,
    ) -> Result<(), FlowJsException> {
        if let Some(impls) = impls {
            for iface in impls.interfaces.iter() {
                self.check_generic_app(
                    tparams,
                    Polarity::Positive,
                    false,
                    &iface.id,
                    iface.targs.as_ref(),
                )?;
            }
        }
        Ok(())
    }

    fn check_class_field(
        &mut self,
        tparams: &BTreeMap<SubstName, TParamInfo>,
        pol: Polarity,
        annot: &ast::types::AnnotationOrHint<ALoc, (ALoc, Type)>,
        value: &ast::class::property::Value<ALoc, (ALoc, Type)>,
    ) -> Result<(), FlowJsException> {
        match annot {
            ast::types::AnnotationOrHint::Available(a) => {
                self.check_type(tparams, pol, false, &a.annotation)
            }
            ast::types::AnnotationOrHint::Missing(_) => {
                if let ast::class::property::Value::Initialized(expr) = value
                    && let ast::expression::ExpressionInner::ArrowFunction { inner, .. }
                    | ast::expression::ExpressionInner::Function { inner, .. } = expr.deref()
                {
                    self.check_fn_value(tparams, pol, inner)?;
                }
                Ok(())
            }
        }
    }

    fn check_nested_tparams(
        &mut self,
        tparams: &BTreeMap<SubstName, TParamInfo>,
        pol: Polarity,
        nested: Option<&ast::types::TypeParams<ALoc, (ALoc, Type)>>,
    ) -> Result<BTreeMap<SubstName, TParamInfo>, FlowJsException> {
        let mut acc = tparams.clone();
        if let Some(tps) = nested {
            for tp in tps.params.iter() {
                let tp_pol = ast_variance(tp.variance.as_ref());
                let mult = Polarity::mult(pol, tp_pol);
                if let ast::types::AnnotationOrHint::Available(bound) = &tp.bound {
                    self.check_type(&acc, mult, false, &bound.annotation)?;
                }
                if let Some(default) = &tp.default {
                    self.check_type(&acc, mult, false, default)?;
                }
                acc.insert(
                    SubstName::name(tp.name.name.dupe()),
                    TParamInfo {
                        loc: tp.name.loc.0.dupe(),
                        name: tp.name.name.dupe(),
                        polarity: tp_pol,
                        is_this: false,
                    },
                );
            }
        }
        Ok(acc)
    }

    fn check_pattern_annot(
        &mut self,
        tparams: &BTreeMap<SubstName, TParamInfo>,
        pol: Polarity,
        pat: &ast::pattern::Pattern<ALoc, (ALoc, Type)>,
    ) -> Result<(), FlowJsException> {
        let annot = match pat {
            ast::pattern::Pattern::Identifier { inner, .. } => Some(&inner.annot),
            ast::pattern::Pattern::Object { inner, .. } => Some(&inner.annot),
            ast::pattern::Pattern::Array { inner, .. } => Some(&inner.annot),
            ast::pattern::Pattern::Expression { .. } => None,
        };
        if let Some(ast::types::AnnotationOrHint::Available(a)) = annot {
            self.check_type(tparams, pol, false, &a.annotation)?;
        }
        Ok(())
    }

    fn check_fn_value(
        &mut self,
        tparams: &BTreeMap<SubstName, TParamInfo>,
        pol: Polarity,
        func: &ast::function::Function<ALoc, (ALoc, Type)>,
    ) -> Result<(), FlowJsException> {
        let scoped = self.check_nested_tparams(tparams, pol, func.tparams.as_ref())?;
        let inv = Polarity::inv(pol);
        for p in func.params.params.iter() {
            if let ast::function::Param::RegularParam { argument, .. } = p {
                self.check_pattern_annot(&scoped, inv, argument)?;
            }
        }
        if let Some(rest) = &func.params.rest {
            self.check_pattern_annot(&scoped, inv, &rest.argument)?;
        }
        match &func.return_ {
            ast::function::ReturnAnnot::Available(a) => {
                self.check_type(&scoped, pol, false, &a.annotation)?;
            }
            ast::function::ReturnAnnot::TypeGuard(tg) => {
                if let Some(t) = &tg.guard.guard.1 {
                    self.check_type(&scoped, pol, false, t)?;
                }
            }
            ast::function::ReturnAnnot::Missing(_) => {}
        }
        Ok(())
    }

    fn check_fn_param_kind(
        &mut self,
        tparams: &BTreeMap<SubstName, TParamInfo>,
        pol: Polarity,
        kind: &ast::types::function::ParamKind<ALoc, (ALoc, Type)>,
    ) -> Result<(), FlowJsException> {
        match kind {
            ast::types::function::ParamKind::Anonymous(t)
            | ast::types::function::ParamKind::Labeled { annot: t, .. } => {
                self.check_type(tparams, pol, false, t)
            }
            ast::types::function::ParamKind::Destructuring(pat) => {
                self.check_pattern_annot(tparams, pol, pat)
            }
        }
    }

    fn check_fn_type(
        &mut self,
        tparams: &BTreeMap<SubstName, TParamInfo>,
        pol: Polarity,
        func: &ast::types::Function<ALoc, (ALoc, Type)>,
    ) -> Result<(), FlowJsException> {
        let scoped = self.check_nested_tparams(tparams, pol, func.tparams.as_ref())?;
        let inv = Polarity::inv(pol);
        for p in func.params.params.iter() {
            self.check_fn_param_kind(&scoped, inv, &p.param)?;
        }
        if let Some(rest) = &func.params.rest {
            self.check_fn_param_kind(&scoped, inv, &rest.argument.param)?;
        }
        match &func.return_ {
            ast::types::function::ReturnAnnotation::Available(a) => {
                self.check_type(&scoped, pol, false, &a.annotation)?;
            }
            ast::types::function::ReturnAnnotation::TypeGuard(tg) => {
                if let Some(t) = &tg.guard.1 {
                    self.check_type(&scoped, pol, false, t)?;
                }
            }
            ast::types::function::ReturnAnnotation::Missing(_) => {}
        }
        Ok(())
    }

    fn check_object(
        &mut self,
        tparams: &BTreeMap<SubstName, TParamInfo>,
        pol: Polarity,
        readonly: bool,
        is_interface: bool,
        obj: &ast::types::Object<ALoc, (ALoc, Type)>,
    ) -> Result<(), FlowJsException> {
        let strictness = self.cx.type_strictness_kind();
        let has_spread = obj
            .properties
            .iter()
            .any(|p| matches!(p, ast::types::object::Property::SpreadProperty(_)));
        if has_spread && !readonly {
            return Ok(());
        }
        for prop in obj.properties.iter() {
            match prop {
                ast::types::object::Property::NormalProperty(np) => {
                    if is_interface
                        && np.method
                        && !np.static_
                        && let ast::expression::object::Key::Identifier(id) = &np.key
                        && id.name.as_str() == "constructor"
                    {
                        continue;
                    }
                    match &np.value {
                        ast::types::object::PropertyValue::Init(Some(v)) => {
                            let variance = ast_variance(np.variance.as_ref());
                            if readonly && !np.method && variance == Polarity::Negative {
                                continue;
                            }
                            let eff = if np.method || readonly {
                                pol
                            } else {
                                Polarity::mult(pol, slot_polarity(variance, strictness))
                            };
                            self.check_type(tparams, eff, false, v)?;
                        }
                        ast::types::object::PropertyValue::Init(None) => {}
                        ast::types::object::PropertyValue::Get(_, f) => {
                            self.check_fn_type(tparams, pol, f)?;
                        }
                        ast::types::object::PropertyValue::Set(_, f) => {
                            if !readonly {
                                self.check_fn_type(tparams, pol, f)?;
                            }
                        }
                    }
                }
                ast::types::object::Property::Indexer(idx) => {
                    self.check_type(tparams, Polarity::Neutral, false, &idx.key)?;
                    let variance = ast_variance(idx.variance.as_ref());
                    if readonly && variance == Polarity::Negative {
                        continue;
                    }
                    let eff = if readonly {
                        pol
                    } else {
                        Polarity::mult(pol, slot_polarity(variance, strictness))
                    };
                    self.check_type(tparams, eff, false, &idx.value)?;
                }
                ast::types::object::Property::CallProperty(call) => {
                    self.check_fn_type(tparams, pol, &call.value.1)?;
                }
                ast::types::object::Property::InternalSlot(slot)
                    if slot.id.name.as_str() == "call" =>
                {
                    self.check_type(tparams, pol, false, &slot.value)?;
                }
                ast::types::object::Property::MappedType(mt) if readonly => {
                    match mt.source_type.deref() {
                        ast::types::TypeInner::Keyof { inner, .. } => {
                            self.check_type(tparams, Polarity::Positive, false, &inner.argument)?;
                        }
                        _ => {
                            self.check_type(tparams, Polarity::Neutral, false, &mt.source_type)?;
                        }
                    }
                    let mut scoped = tparams.clone();
                    scoped.remove(&SubstName::name(mt.key_tparam.name.name.dupe()));
                    if let Some(nt) = &mt.name_type {
                        self.check_type(&scoped, Polarity::Neutral, false, nt)?;
                    }
                    let is_writeonly = ast_variance(mt.variance.as_ref()) == Polarity::Negative
                        && !matches!(
                            mt.variance_op,
                            Some(ast::types::object::MappedTypeVarianceOp::Remove)
                        );
                    if !is_writeonly {
                        self.check_type(&scoped, pol, false, &mt.prop_type)?;
                    }
                }
                ast::types::object::Property::SpreadProperty(_)
                | ast::types::object::Property::MappedType(_)
                | ast::types::object::Property::InternalSlot(_)
                | ast::types::object::Property::PrivateField(_) => {}
            }
        }
        Ok(())
    }

    fn check_app(
        &mut self,
        tparams: &BTreeMap<SubstName, TParamInfo>,
        pol: Polarity,
        readonly: bool,
        callee: &Type,
        targs: &[ast::types::Type<ALoc, (ALoc, Type)>],
    ) -> Result<(), FlowJsException> {
        let env = self.env;
        distribute_union_intersection::distribute(
            self.cx,
            env,
            None,
            &|cx, reason, t| {
                FlowJs::possible_concrete_types_for_inspection_with_env(cx, env, None, reason, t)
            },
            &|_, reason| reason.loc().dupe(),
            &|cx, env, l| {
                let mut sub = PolarityChecker {
                    cx,
                    env,
                    scopes: Vec::new(),
                };
                let check_tps = |sub: &mut PolarityChecker<'_, '_>,
                                 tps: &[TypeParam],
                                 strictness: TypeStrictnessKind| {
                    for (tp, targ) in tps.iter().zip(targs.iter()) {
                        let tp_pol = match tp.polarity {
                            None if strictness.is_typescript_loose() => Polarity::Positive,
                            p => p.unwrap_or(Polarity::Neutral),
                        };
                        sub.check_type(tparams, Polarity::mult(pol, tp_pol), false, targ)?;
                    }
                    Ok(())
                };
                match l.deref() {
                    TypeInner::DefT(_, d) => {
                        if let DefTInner::PolyT(poly) = d.deref() {
                            if readonly
                                && let Some(ro_pols) = poly_readonly_tparam_polarities(
                                    sub.cx,
                                    sub.env,
                                    poly,
                                    targs.len(),
                                )?
                            {
                                for (tp_pol, targ) in ro_pols.into_iter().zip(targs.iter()) {
                                    if let Some((tp_pol, still_ro)) = tp_pol {
                                        sub.check_type(
                                            tparams,
                                            Polarity::mult(pol, tp_pol),
                                            still_ro,
                                            targ,
                                        )?;
                                    }
                                }
                                return Ok(());
                            }
                            return check_tps(&mut sub, &poly.tparams, poly.strictness_kind);
                        }
                        if matches!(d.deref(), DefTInner::InstanceT(_)) {
                            let concretize = |cx: &mut Context<'_>, t: &Type| {
                                FlowJs::possible_concrete_types_for_inspection_with_env(
                                    cx,
                                    env,
                                    None,
                                    reason_of_t(t),
                                    t,
                                )
                            };
                            let construct_ts =
                                flow_js_utils::collect_construct_ts(&concretize, sub.cx, l)?;
                            if let Some(construct_t) =
                                flow_js_utils::construct_ts_for_targs(&construct_ts, targs.len())
                                    .into_iter()
                                    .next()
                                    .or_else(|| flow_js_utils::combine_construct_ts(construct_ts))
                                && let TypeInner::DefT(_, cdef) = construct_t.deref()
                                && let DefTInner::PolyT(
                                    deref!(PolyTData {
                                        tparams: tps,
                                        strictness_kind,
                                        ..
                                    }),
                                ) = cdef.deref()
                            {
                                return check_tps(&mut sub, tps, *strictness_kind);
                            }
                        }
                    }
                    TypeInner::NominalT { nominal_type, .. } => {
                        for ((_, _, _, p), targ) in
                            nominal_type.nominal_type_args.iter().zip(targs.iter())
                        {
                            sub.check_type(
                                tparams,
                                Polarity::mult(pol, p.unwrap_or(Polarity::Neutral)),
                                false,
                                targ,
                            )?;
                        }
                    }
                    _ => {}
                }
                Ok(())
            },
            callee,
        )
    }

    fn check_type(
        &mut self,
        tparams: &BTreeMap<SubstName, TParamInfo>,
        pol: Polarity,
        readonly: bool,
        ty: &ast::types::Type<ALoc, (ALoc, Type)>,
    ) -> Result<(), FlowJsException> {
        let strictness = self.cx.type_strictness_kind();
        match ty.deref() {
            ast::types::TypeInner::Generic {
                loc: (loc, t),
                inner,
            } => {
                let Some(targs) = &inner.targs else {
                    if let TypeInner::GenericT(deref!(GenericTData { name, .. })) = t.deref()
                        && let Some(tp) = tparams.get(name)
                        && !Polarity::compat(tp.polarity, pol)
                    {
                        flow_js_utils::add_output_with_env(
                            self.cx,
                            self.env,
                            ErrorMessage::EPolarityMismatch(Box::new(EPolarityMismatchData {
                                loc: loc.dupe(),
                                type_param_loc: if tp.is_this {
                                    loc.dupe()
                                } else {
                                    tp.loc.dupe()
                                },
                                name: tp.name.dupe(),
                                expected_polarity: tp.polarity,
                                actual_polarity: pol,
                            })),
                        )?;
                    }
                    return Ok(());
                };
                let first_arg = targs.arguments.first();
                if targs.arguments.len() == 1
                    && let Some(arg) = first_arg
                    && t.ptr_eq(&arg.loc().1)
                {
                    return self.check_type(tparams, pol, readonly, arg);
                }
                let t = unwrap_ignore_literal_indexer_keys(t);
                match t.deref() {
                    TypeInner::TypeAppT(deref!(TypeAppTData { type_: callee, .. }))
                    | TypeInner::ThisTypeAppT(deref!(ThisTypeAppTData { type_: callee, .. })) => {
                        self.check_app(tparams, pol, readonly, callee, &targs.arguments)
                    }
                    TypeInner::NominalT { nominal_type, .. } => {
                        for ((_, _, _, p), targ) in nominal_type
                            .nominal_type_args
                            .iter()
                            .zip(targs.arguments.iter())
                        {
                            self.check_type(
                                tparams,
                                Polarity::mult(pol, p.unwrap_or(Polarity::Neutral)),
                                false,
                                targ,
                            )?;
                        }
                        Ok(())
                    }
                    TypeInner::EvalT { defer_use_t, .. }
                        if matches!(
                            defer_use_t.deref(),
                            type_::TypeDestructorTInner(_, _, d) if matches!(d.deref(), Destructor::ReadOnlyType)
                        ) =>
                    {
                        if let Some(arg) = first_arg {
                            self.check_type(tparams, pol, true, arg)?;
                        }
                        Ok(())
                    }
                    TypeInner::EvalT { defer_use_t, .. }
                        if readonly
                            && matches!(
                                defer_use_t.deref(),
                                type_::TypeDestructorTInner(_, _, d)
                                    if matches!(
                                        d.deref(),
                                        Destructor::PartialType
                                            | Destructor::RequiredType
                                            | Destructor::ExactType
                                            | Destructor::NonMaybeType
                                    )
                            ) =>
                    {
                        if let Some(arg) = first_arg {
                            self.check_type(tparams, pol, true, arg)?;
                        }
                        Ok(())
                    }
                    TypeInner::EvalT { .. } => Ok(()),
                    TypeInner::KeysT(_, _) => {
                        if let Some(arg) = first_arg {
                            self.check_type(tparams, Polarity::Positive, false, arg)?;
                        }
                        Ok(())
                    }
                    TypeInner::DefT(_, d) if let DefTInner::ArrT(arr) = d.deref() => {
                        match arr.deref() {
                            ArrType::ArrayAT(_) => {
                                let eff = if readonly {
                                    pol
                                } else {
                                    Polarity::mult(
                                        pol,
                                        slot_polarity(Polarity::Neutral, strictness),
                                    )
                                };
                                if let Some(arg) = first_arg {
                                    self.check_type(tparams, eff, false, arg)?;
                                }
                            }
                            ArrType::ROArrayAT(_) => {
                                if let Some(arg) = first_arg {
                                    self.check_type(tparams, pol, false, arg)?;
                                }
                            }
                            ArrType::TupleAT(_) => {}
                        }
                        Ok(())
                    }
                    TypeInner::DefT(_, d) if matches!(d.deref(), DefTInner::ClassT(_)) => {
                        if let Some(arg) = first_arg {
                            self.check_type(tparams, pol, false, arg)?;
                        }
                        Ok(())
                    }
                    TypeInner::StringMappingT { .. } => {
                        if let Some(arg) = first_arg {
                            self.check_type(tparams, pol, false, arg)?;
                        }
                        Ok(())
                    }
                    _ => Ok(()),
                }
            }
            ast::types::TypeInner::Nullable { inner, .. } => {
                self.check_type(tparams, pol, readonly, &inner.argument)
            }
            ast::types::TypeInner::Union { inner, .. } => {
                self.check_type(tparams, pol, readonly, &inner.types.0)?;
                self.check_type(tparams, pol, readonly, &inner.types.1)?;
                for t in &inner.types.2 {
                    self.check_type(tparams, pol, readonly, t)?;
                }
                Ok(())
            }
            ast::types::TypeInner::Intersection { inner, .. } => {
                self.check_type(tparams, pol, readonly, &inner.types.0)?;
                self.check_type(tparams, pol, readonly, &inner.types.1)?;
                for t in &inner.types.2 {
                    self.check_type(tparams, pol, readonly, t)?;
                }
                Ok(())
            }
            ast::types::TypeInner::Array { inner, .. } => {
                let eff = if readonly {
                    pol
                } else {
                    Polarity::mult(pol, slot_polarity(Polarity::Neutral, strictness))
                };
                self.check_type(tparams, eff, false, &inner.argument)
            }
            ast::types::TypeInner::ReadOnly { inner, .. } => match inner.argument.deref() {
                ast::types::TypeInner::Array { inner: arr, .. } => {
                    self.check_type(tparams, pol, false, &arr.argument)
                }
                _ => self.check_type(tparams, pol, true, &inner.argument),
            },
            ast::types::TypeInner::Tuple { inner, .. } => {
                for elem in inner.elements.iter() {
                    match elem {
                        ast::types::tuple::Element::UnlabeledElement { annot, .. } => {
                            let eff = if readonly {
                                pol
                            } else {
                                Polarity::mult(pol, slot_polarity(Polarity::Neutral, strictness))
                            };
                            self.check_type(tparams, eff, false, annot)?;
                        }
                        ast::types::tuple::Element::LabeledElement { element, .. } => {
                            let variance = ast_variance(element.variance.as_ref());
                            let eff = if readonly {
                                pol
                            } else {
                                Polarity::mult(pol, slot_polarity(variance, strictness))
                            };
                            self.check_type(tparams, eff, false, &element.annot)?;
                        }
                        ast::types::tuple::Element::SpreadElement { element, .. } => {
                            let eff = if readonly { pol } else { Polarity::Neutral };
                            self.check_type(tparams, eff, readonly, &element.annot)?;
                        }
                    }
                }
                Ok(())
            }
            ast::types::TypeInner::Keyof { inner, .. } => {
                self.check_type(tparams, Polarity::Positive, false, &inner.argument)
            }
            ast::types::TypeInner::Renders { inner, .. } => {
                self.check_type(tparams, pol, false, &inner.argument)
            }
            ast::types::TypeInner::TemplateLiteral { inner, .. } => {
                for t in inner.types.iter() {
                    self.check_type(tparams, pol, false, t)?;
                }
                Ok(())
            }
            ast::types::TypeInner::Typeof { loc: (_, t), inner } => {
                if let Some(targs) = &inner.targs
                    && let TypeInner::TypeAppT(deref!(TypeAppTData { type_: callee, .. })) =
                        t.deref()
                {
                    self.check_app(tparams, pol, false, callee, &targs.arguments)?;
                }
                Ok(())
            }
            ast::types::TypeInner::Function { inner, .. }
            | ast::types::TypeInner::ConstructorType { inner, .. } => {
                self.check_fn_type(tparams, pol, inner)
            }
            ast::types::TypeInner::Component { inner, .. } => {
                let scoped = self.check_nested_tparams(tparams, pol, inner.tparams.as_ref())?;
                if let ast::types::ComponentRendersAnnotation::AvailableRenders(_, r) =
                    &inner.renders
                {
                    self.check_type(&scoped, pol, false, &r.argument)?;
                }
                Ok(())
            }
            ast::types::TypeInner::Object { inner, .. } => {
                self.check_object(tparams, pol, readonly, false, inner)
            }
            ast::types::TypeInner::Interface { inner, .. } => {
                let mut scoped = tparams.clone();
                scoped.remove(&SubstName::name(FlowSmolStr::new_inline("this")));
                for (_, ext) in inner.extends.iter() {
                    self.check_generic_app(&scoped, pol, readonly, &ext.id, ext.targs.as_ref())?;
                }
                self.check_object(&scoped, pol, readonly, true, &inner.body.1)
            }
            _ => Ok(()),
        }
    }
}

impl<'ast> AstVisitor<'ast, ALoc, (ALoc, Type), &'ast ALoc, FlowJsException>
    for PolarityChecker<'_, '_>
{
    fn normalize_loc(loc: &'ast ALoc) -> &'ast ALoc {
        loc
    }
    fn normalize_type(type_: &'ast (ALoc, Type)) -> &'ast ALoc {
        &type_.0
    }

    fn block(
        &mut self,
        loc: &'ast ALoc,
        stmt: &'ast ast::statement::Block<ALoc, (ALoc, Type)>,
    ) -> Result<(), FlowJsException> {
        self.with_new_scope(|this| ast_visitor::block_default(this, loc, stmt))
    }

    fn declare_module(
        &mut self,
        loc: &'ast ALoc,
        m: &'ast ast::statement::DeclareModule<ALoc, (ALoc, Type)>,
    ) -> Result<(), FlowJsException> {
        self.with_new_scope(|this| ast_visitor::declare_module_default(this, loc, m))
    }

    fn declare_namespace(
        &mut self,
        loc: &'ast ALoc,
        m: &'ast ast::statement::DeclareNamespace<ALoc, (ALoc, Type)>,
    ) -> Result<(), FlowJsException> {
        self.with_new_scope(|this| ast_visitor::declare_namespace_default(this, loc, m))
    }

    fn type_alias(
        &mut self,
        _loc: &'ast ALoc,
        alias: &'ast ast::statement::TypeAlias<ALoc, (ALoc, Type)>,
    ) -> Result<(), FlowJsException> {
        if alias.tparams.is_some() {
            let tparams = tparams_of_ast(alias.tparams.as_ref(), false);
            self.check_type(&tparams, Polarity::Positive, false, &alias.right)?;
        }
        Ok(())
    }

    fn opaque_type(
        &mut self,
        _loc: &'ast ALoc,
        otype: &'ast ast::statement::OpaqueType<ALoc, (ALoc, Type)>,
    ) -> Result<(), FlowJsException> {
        if otype.tparams.is_some() {
            let tparams = tparams_of_ast(otype.tparams.as_ref(), false);
            for ty in otype
                .impl_type
                .iter()
                .chain(&otype.lower_bound)
                .chain(&otype.upper_bound)
                .chain(&otype.legacy_upper_bound)
            {
                self.check_type(&tparams, Polarity::Positive, false, ty)?;
            }
        }
        Ok(())
    }

    fn interface(
        &mut self,
        _loc: &'ast ALoc,
        iface: &'ast ast::statement::Interface<ALoc, (ALoc, Type)>,
    ) -> Result<(), FlowJsException> {
        let tparams = self.merged_tparams(&iface.id.name, iface.tparams.as_ref());
        for (_, ext) in iface.extends.iter() {
            self.check_generic_app(
                &tparams,
                Polarity::Positive,
                false,
                &ext.id,
                ext.targs.as_ref(),
            )?;
        }
        self.check_object(&tparams, Polarity::Positive, false, true, &iface.body.1)
    }

    fn declare_class(
        &mut self,
        _loc: &'ast ALoc,
        decl: &'ast ast::statement::DeclareClass<ALoc, (ALoc, Type)>,
    ) -> Result<(), FlowJsException> {
        let tparams = self.merged_tparams(&decl.id.name, decl.tparams.as_ref());
        if let Some((_, ast::statement::DeclareClassExtends::ExtendsIdent(ext))) = &decl.extends {
            self.check_generic_app(
                &tparams,
                Polarity::Positive,
                false,
                &ext.id,
                ext.targs.as_ref(),
            )?;
        }
        for (_, mixin) in decl.mixins.iter() {
            self.check_generic_app(
                &tparams,
                Polarity::Positive,
                false,
                &mixin.id,
                mixin.targs.as_ref(),
            )?;
        }
        self.check_implements(&tparams, decl.implements.as_ref())?;
        self.check_object(&tparams, Polarity::Positive, false, true, &decl.body.1)
    }

    fn class_(
        &mut self,
        loc: &'ast ALoc,
        cls: &'ast ast::class::Class<ALoc, (ALoc, Type)>,
    ) -> Result<(), FlowJsException> {
        let tparams = tparams_of_ast(cls.tparams.as_ref(), true);
        if let Some(ext) = &cls.extends
            && let Some(targs) = &ext.targs
        {
            self.check_app(
                &tparams,
                Polarity::Positive,
                false,
                &ext.expr.loc().1,
                &targs.arguments,
            )?;
        }
        self.check_implements(&tparams, cls.implements.as_ref())?;
        let strictness = self.cx.type_strictness_kind();
        for elem in cls.body.body.iter() {
            match elem {
                ast::class::BodyElement::Method(m) => {
                    if matches!(m.kind, ast::class::MethodKind::Constructor)
                        || (m.static_
                            && matches!(m.key, ast::expression::object::Key::PrivateName(_)))
                    {
                        continue;
                    }
                    self.check_fn_value(&tparams, Polarity::Positive, &m.value.1)?;
                }
                ast::class::BodyElement::Property(p) => {
                    let pol = slot_polarity(ast_variance(p.variance.as_ref()), strictness);
                    self.check_class_field(&tparams, pol, &p.annot, &p.value)?;
                }
                ast::class::BodyElement::PrivateField(p) if !p.static_ => {
                    let pol = slot_polarity(ast_variance(p.variance.as_ref()), strictness);
                    self.check_class_field(&tparams, pol, &p.annot, &p.value)?;
                }
                ast::class::BodyElement::DeclareMethod(m) => {
                    if let ast::types::TypeInner::Function { inner, .. } =
                        m.annot.annotation.deref()
                    {
                        self.check_fn_type(&tparams, Polarity::Positive, inner)?;
                    }
                }
                ast::class::BodyElement::AbstractMethod(m) => {
                    self.check_fn_type(&tparams, Polarity::Positive, &m.annot.1)?;
                }
                ast::class::BodyElement::AbstractProperty(p) => {
                    let pol = slot_polarity(ast_variance(p.variance.as_ref()), strictness);
                    if let ast::types::AnnotationOrHint::Available(a) = &p.annot {
                        self.check_type(&tparams, pol, false, &a.annotation)?;
                    }
                }
                ast::class::BodyElement::IndexSignature(idx) => {
                    self.check_type(&tparams, Polarity::Neutral, false, &idx.key)?;
                    let pol = slot_polarity(ast_variance(idx.variance.as_ref()), strictness);
                    self.check_type(&tparams, pol, false, &idx.value)?;
                }
                ast::class::BodyElement::PrivateField(_)
                | ast::class::BodyElement::StaticBlock(_) => {}
            }
        }
        ast_visitor::class_default(self, loc, cls)
    }

    fn record_declaration(
        &mut self,
        loc: &'ast ALoc,
        record: &'ast ast::statement::RecordDeclaration<ALoc, (ALoc, Type)>,
    ) -> Result<(), FlowJsException> {
        let tparams = tparams_of_ast(record.tparams.as_ref(), true);
        self.check_implements(&tparams, record.implements.as_ref())?;
        for elem in record.body.body.iter() {
            match elem {
                ast::statement::record_declaration::BodyElement::Property(p) => {
                    self.check_type(&tparams, Polarity::Positive, false, &p.annot.annotation)?;
                }
                ast::statement::record_declaration::BodyElement::StaticProperty(p) => {
                    self.check_type(&tparams, Polarity::Positive, false, &p.annot.annotation)?;
                }
                ast::statement::record_declaration::BodyElement::Method(m) => {
                    self.check_fn_value(&tparams, Polarity::Positive, &m.value.1)?;
                }
            }
        }
        ast_visitor::record_declaration_default(self, loc, record)
    }
}

fn record_polarity(
    used: &RefCell<BTreeMap<SubstName, (Polarity, bool)>>,
    name: &SubstName,
    polarity: Polarity,
    still_readonly: bool,
) {
    let mut map = used.borrow_mut();
    map.entry(name.dupe())
        .and_modify(|(prev_pol, prev_ro)| {
            if *prev_pol != polarity {
                *prev_pol = Polarity::Neutral;
            }
            *prev_ro = *prev_ro && still_readonly;
        })
        .or_insert((polarity, still_readonly));
}

fn merge_polarities(
    dst: &RefCell<BTreeMap<SubstName, (Polarity, bool)>>,
    src: BTreeMap<SubstName, (Polarity, bool)>,
) {
    for (name, (pol, ro)) in src {
        record_polarity(dst, &name, pol, ro);
    }
}

struct CollectedPolarities(BTreeMap<SubstName, (Polarity, bool)>);

impl distribute_union_intersection::Distributed for CollectedPolarities {
    type Results = RefCell<BTreeMap<SubstName, (Polarity, bool)>>;
    fn start() -> Self::Results {
        RefCell::new(BTreeMap::new())
    }
    fn add(self, results: &Self::Results) {
        merge_polarities(results, self.0);
    }
    fn commit(results: &Self::Results, branch: Self::Results) {
        merge_polarities(results, branch.into_inner());
    }
}

fn poly_readonly_tparam_polarities<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    poly: &PolyTData,
    num_targs: usize,
) -> Result<Option<Vec<Option<(Polarity, bool)>>>, FlowJsException> {
    let mut inner = match poly.t_out.deref() {
        TypeInner::DefT(_, d) => match d.deref() {
            DefTInner::TypeT(_, body) => body.dupe(),
            DefTInner::ClassT(inst) => inst.dupe(),
            _ => return Ok(None),
        },
        _ => return Ok(None),
    };
    if num_targs < poly.tparams.len() {
        let mut subst_map = FlowOrdMap::new();
        for tp in &poly.tparams[num_targs..] {
            if let Some(default) = &tp.default {
                let resolved = type_subst::subst(
                    cx,
                    None,
                    false,
                    false,
                    type_subst::Purpose::Normal,
                    &subst_map,
                    default.dupe(),
                );
                subst_map.insert(tp.name.dupe(), resolved);
            }
        }
        inner = type_subst::subst(
            cx,
            None,
            false,
            false,
            type_subst::Purpose::Normal,
            &subst_map,
            inner,
        );
    }
    while let TypeInner::EvalT {
        type_: wrapped,
        defer_use_t,
        ..
    } = inner.deref()
        && let type_::TypeDestructorTInner(_, _, d) = defer_use_t.deref()
        && matches!(
            d.deref(),
            Destructor::PartialType
                | Destructor::RequiredType
                | Destructor::ExactType
                | Destructor::NonMaybeType
        )
    {
        inner = wrapped.dupe();
    }
    let tracked: BTreeSet<SubstName> = poly
        .tparams
        .iter()
        .take(num_targs)
        .map(|tp| tp.name.dupe())
        .collect();
    if let TypeInner::GenericT(deref!(GenericTData { name, .. })) = inner.deref()
        && tracked.contains(name)
    {
        return Ok(Some(
            poly.tparams
                .iter()
                .take(num_targs)
                .map(|tp| (&tp.name == name).then_some((Polarity::Positive, true)))
                .collect(),
        ));
    }
    let ro_reason = reason_of_t(&inner).dupe();
    let ro_t = Type::new(TypeInner::EvalT {
        type_: inner.dupe(),
        defer_use_t: type_::TypeDestructorT::new(type_::TypeDestructorTInner(
            type_::unknown_use(),
            ro_reason.dupe(),
            Rc::new(Destructor::ReadOnlyType),
        )),
        id: eval::Id::generate_id(),
    });
    let used = Rc::new(RefCell::new(BTreeMap::new()));
    let used_probe = used.dupe();
    let err = speculation_kit::try_singleton_custom_with_error(
        cx,
        env,
        Box::new(move |cx, env| {
            let concrete_types = FlowJs::possible_concrete_types_for_inspection_with_env(
                cx, env, None, &ro_reason, &ro_t,
            )?;
            let mut seen = HashSet::new();
            for ct in &concrete_types {
                if ct.ptr_eq(&ro_t)
                    && let TypeInner::GenericT(deref!(GenericTData { name, .. })) = inner.deref()
                    && tracked.contains(name)
                {
                    record_polarity(&used_probe, name, Polarity::Positive, true);
                } else {
                    let next = if ct.ptr_eq(&ro_t) { &inner } else { ct };
                    collect_polarity_impl(
                        cx,
                        env,
                        None,
                        &mut seen,
                        &tracked,
                        &used_probe,
                        Polarity::Positive,
                        next,
                    )?;
                }
            }
            Ok(())
        }),
    )?;
    if err.is_some() {
        return Ok(None);
    }
    let used = used.borrow();
    Ok(Some(
        poly.tparams
            .iter()
            .take(num_targs)
            .map(|tp| used.get(&tp.name).copied())
            .collect(),
    ))
}

/// The type parameters of a TypeScript type alias that declare no variance and occur other than
/// covariantly in it. `type_app_variance_check` takes such a parameter to be covariant when it
/// compares two applications of the alias by their type arguments, while TypeScript measures its
/// variance from where it occurs in the alias. Other polymorphic types applied in the alias are
/// taken at their declared variance. An alias reached again while it is measured is taken to be
/// covariant.
pub fn ts_alias_noncovariant_type_params<'cx>(
    cx: &mut Context<'cx>,
    trace: Option<DepthTrace>,
    poly: &PolyTData,
) -> Result<Rc<BTreeSet<SubstName>>, FlowJsException> {
    let PolyTData {
        id,
        tparams,
        t_out,
        strictness_kind,
        ..
    } = poly;
    if !strictness_kind.is_typescript_loose() {
        return Ok(Rc::new(BTreeSet::new()));
    }
    let TypeInner::DefT(_, d) = t_out.deref() else {
        return Ok(Rc::new(BTreeSet::new()));
    };
    let DefTInner::TypeT(TypeTKind::TypeAliasKind, body) = d.deref() else {
        return Ok(Rc::new(BTreeSet::new()));
    };
    if let Some(names) = cx.ts_alias_noncovariant_type_params_mut().get(id) {
        return Ok(names.dupe());
    }
    cx.ts_alias_noncovariant_type_params_mut()
        .insert(id.dupe(), Rc::new(BTreeSet::new()));
    let tracked: BTreeSet<SubstName> = tparams
        .iter()
        .filter(|tp| tp.polarity.is_none())
        .map(|tp| tp.name.dupe())
        .collect();
    if tracked.is_empty() {
        return Ok(Rc::new(BTreeSet::new()));
    }
    let used = Rc::new(RefCell::new(BTreeMap::new()));
    let used_walk = used.dupe();
    let tracked_walk = tracked.clone();
    let body = body.dupe();
    let walk = speculation_kit::try_singleton_custom_with_error(
        cx,
        &FlowJsEnv::entry(),
        Box::new(move |cx, env| {
            let mut seen = HashSet::new();
            collect_polarity_impl(
                cx,
                env,
                trace,
                &mut seen,
                &tracked_walk,
                &used_walk,
                Polarity::Positive,
                &body,
            )
        }),
    );
    let names = match walk {
        Ok(None) => {
            let used = used.borrow();
            Rc::new(
                tracked
                    .into_iter()
                    .filter(|name| {
                        used.get(name)
                            .is_some_and(|(pol, _)| !Polarity::compat(Polarity::Positive, *pol))
                    })
                    .collect(),
            )
        }
        Ok(Some(_)) => Rc::new(tracked),
        Err(e) => {
            cx.ts_alias_noncovariant_type_params_mut().remove(id);
            return Err(e);
        }
    };
    cx.ts_alias_noncovariant_type_params_mut()
        .insert(id.dupe(), names.dupe());
    Ok(names)
}

// [seen] records evaluated types at each polarity, including across type arguments.
fn collect_polarity_impl<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    seen: &mut HashSet<(eval::Id, Polarity)>,
    tracked: &BTreeSet<SubstName>,
    used: &RefCell<BTreeMap<SubstName, (Polarity, bool)>>,
    polarity: Polarity,
    t: &Type,
) -> Result<(), FlowJsException> {
    match t.deref() {
        // base case
        TypeInner::GenericT(deref!(GenericTData { name, bound, .. })) => {
            if tracked.contains(name) {
                record_polarity(used, name, polarity, false);
            } else {
                let mut matched_synthetic = false;
                if let SubstNameInner::Synthetic { op_kind, ts, .. } = name.deref() {
                    if *op_kind == Some(OpKind::ReadOnly) {
                        if let Some(s) = ts.last()
                            && tracked.contains(s)
                        {
                            record_polarity(used, s, polarity, true);
                            matched_synthetic = true;
                        }
                    } else {
                        for s in ts {
                            if tracked.contains(s) {
                                record_polarity(used, s, polarity, false);
                                matched_synthetic = true;
                            }
                        }
                    }
                }
                if !matched_synthetic {
                    collect_polarity_impl(cx, env, trace, seen, tracked, used, polarity, bound)?;
                }
            }
        }
        // No need to walk into tvars
        TypeInner::OpenT(..) | TypeInner::PlaceholderT(..) => {}
        // The annot will resolve to some type, but it doesn't matter because that
        // type will certainly not contain a GenericT.
        TypeInner::AnnotT(..) => {}
        TypeInner::AnyT(..) => {}
        TypeInner::FunProtoT(_) | TypeInner::NullProtoT(_) | TypeInner::ObjProtoT(_) => {}
        TypeInner::TemplateLiteralT { types, .. } => {
            for t in types {
                collect_polarity_impl(cx, env, trace, seen, tracked, used, polarity, t)?;
            }
        }
        TypeInner::StringMappingT { arg, .. } => {
            collect_polarity_impl(cx, env, trace, seen, tracked, used, polarity, arg)?;
        }
        TypeInner::NamespaceT(ns) => {
            let NamespaceType {
                namespace_symbol: _,
                values_type,
                types_tmap,
                type_only_values_tmap,
            } = ns.deref();
            collect_polarity_impl(cx, env, trace, seen, tracked, used, polarity, values_type)?;
            collect_polarity_propmap(
                cx,
                env,
                trace,
                false,
                seen,
                tracked,
                used,
                polarity,
                TypeStrictnessKind::Flow,
                types_tmap.dupe(),
            )?;
            collect_polarity_propmap(
                cx,
                env,
                trace,
                false,
                seen,
                tracked,
                used,
                polarity,
                TypeStrictnessKind::Flow,
                type_only_values_tmap.dupe(),
            )?;
        }
        TypeInner::UnionT(_, rep) => {
            for member in rep.members_iter() {
                collect_polarity_impl(cx, env, trace, seen, tracked, used, polarity, member)?;
            }
        }
        TypeInner::IntersectionT(_, rep) => {
            for member in rep.members_iter() {
                collect_polarity_impl(cx, env, trace, seen, tracked, used, polarity, member)?;
            }
        }
        TypeInner::ThisTypeAppT(deref!(ThisTypeAppTData { targs: None, .. })) => {
            // Perhaps surprisingly, there is nothing to do here. This type is used
            // specifically for the extends clause of a class declaration. The root
            // type of the extended class is looked up from the environment, and will
            // not contain any type parameters in scope -- only concrete types.
        }
        TypeInner::ThisTypeAppT(
            deref!(ThisTypeAppTData {
                type_,
                targs: Some(targs),
                ..
            }),
        )
        | TypeInner::TypeAppT(deref!(TypeAppTData { type_, targs, .. })) => {
            let dist = distribute_union_intersection::distribute(
                cx,
                env,
                None,
                &|cx, reason, t| {
                    FlowJs::possible_concrete_types_for_inspection_with_env(
                        cx, env, trace, reason, t,
                    )
                },
                &|_, reason| reason.loc().dupe(),
                &|cx, env, l| {
                    let branch_used = RefCell::new(BTreeMap::new());
                    if let TypeInner::DefT(_, d) = l.deref() {
                        if let DefTInner::PolyT(
                            deref!(PolyTData {
                                tparams: tps,
                                strictness_kind,
                                ..
                            }),
                        ) = d.deref()
                        {
                            collect_polarity_targs(
                                cx,
                                env,
                                trace,
                                seen,
                                tracked,
                                &branch_used,
                                polarity,
                                tps,
                                targs,
                                *strictness_kind,
                            )?;
                        } else if matches!(d.deref(), DefTInner::InstanceT(_)) {
                            let concretize = |cx: &mut Context<'_>, t: &Type| {
                                FlowJs::possible_concrete_types_for_inspection_with_env(
                                    cx,
                                    env,
                                    trace,
                                    reason_of_t(t),
                                    t,
                                )
                            };
                            let construct_ts =
                                flow_js_utils::collect_construct_ts(&concretize, cx, l)?;
                            if let Some(construct_t) =
                                flow_js_utils::construct_ts_for_targs(&construct_ts, targs.len())
                                    .into_iter()
                                    .next()
                                    .or_else(|| flow_js_utils::combine_construct_ts(construct_ts))
                                && let TypeInner::DefT(_, construct_def) = construct_t.deref()
                                && let DefTInner::PolyT(
                                    deref!(PolyTData {
                                        tparams: tps,
                                        strictness_kind,
                                        ..
                                    }),
                                ) = construct_def.deref()
                            {
                                collect_polarity_targs(
                                    cx,
                                    env,
                                    trace,
                                    seen,
                                    tracked,
                                    &branch_used,
                                    polarity,
                                    tps,
                                    targs,
                                    *strictness_kind,
                                )?;
                            }
                        }
                    }
                    Ok(CollectedPolarities(branch_used.into_inner()))
                },
                type_,
            )?;
            merge_polarities(used, dist.into_inner());
        }
        TypeInner::KeysT(_, inner_t) => {
            collect_polarity_impl(
                cx,
                env,
                trace,
                seen,
                tracked,
                used,
                Polarity::Positive,
                inner_t,
            )?;
        }
        TypeInner::EvalT {
            type_: inner_t,
            defer_use_t,
            id,
        } if matches!(
            defer_use_t.deref(),
            type_::TypeDestructorTInner(_, _, d) if matches!(d.deref(), Destructor::ReadOnlyType)
        ) =>
        {
            if seen.insert((id.dupe(), polarity)) {
                if let TypeInner::EvalT {
                    type_: first_spread,
                    defer_use_t: inner_defer_use_t,
                    ..
                } = inner_t.deref()
                    && let type_::TypeDestructorTInner(_, _, inner_d) = inner_defer_use_t.deref()
                    && let Destructor::SpreadTupleType(spread) = inner_d.deref()
                {
                    collect_tuple_spread_polarity(
                        cx,
                        env,
                        trace,
                        seen,
                        tracked,
                        used,
                        polarity,
                        Polarity::Positive,
                        first_spread,
                        spread,
                    )?;
                } else {
                    let type_::TypeDestructorTInner(_, reason, _) = defer_use_t.deref();
                    let concrete_types = FlowJs::possible_concrete_types_for_inspection_with_env(
                        cx, env, trace, reason, t,
                    )?;
                    for ct in &concrete_types {
                        if ct.ptr_eq(t)
                            && let TypeInner::GenericT(deref!(GenericTData { name, .. })) =
                                inner_t.deref()
                            && tracked.contains(name)
                        {
                            record_polarity(used, name, polarity, true);
                        } else {
                            let next = if ct.ptr_eq(t) { inner_t } else { ct };
                            collect_polarity_impl(
                                cx, env, trace, seen, tracked, used, polarity, next,
                            )?;
                        }
                    }
                }
            }
        }
        TypeInner::EvalT {
            type_: first_spread,
            defer_use_t,
            id,
        } if let type_::TypeDestructorTInner(_, _, d) = defer_use_t.deref()
            && let Destructor::SpreadTupleType(spread) = d.deref() =>
        {
            if seen.insert((id.dupe(), polarity)) {
                collect_tuple_spread_polarity(
                    cx,
                    env,
                    trace,
                    seen,
                    tracked,
                    used,
                    polarity,
                    Polarity::Neutral,
                    first_spread,
                    spread,
                )?;
            }
        }
        TypeInner::NominalT { nominal_type, .. } => {
            if matches!(
                nominal_type.nominal_id,
                nominal::Id::StuckEval(nominal::StuckEvalKind::StuckEvalForReadOnlyType)
            ) && let [(_, _, arg_t, _)] = nominal_type.nominal_type_args.deref()
            {
                if let TypeInner::GenericT(deref!(GenericTData { name, .. })) = arg_t.deref()
                    && tracked.contains(name)
                {
                    record_polarity(used, name, polarity, true);
                } else {
                    collect_polarity_impl(cx, env, trace, seen, tracked, used, polarity, arg_t)?;
                }
            } else if let nominal::Id::StuckEval(
                nominal::StuckEvalKind::StuckEvalForSpreadTupleType(data),
            ) = &nominal_type.nominal_id
            {
                for (item, (_, _, arg_t, pol)) in data
                    .elements
                    .iter()
                    .zip(nominal_type.nominal_type_args.iter())
                {
                    let eff = Polarity::mult(polarity, pol.unwrap_or(Polarity::Neutral));
                    if matches!(
                        item,
                        nominal::GenericTupleElement::Variadic {
                            polarity: Polarity::Positive
                        }
                    ) && let TypeInner::GenericT(deref!(GenericTData { name, .. })) =
                        arg_t.deref()
                        && tracked.contains(name)
                    {
                        record_polarity(used, name, eff, true);
                    } else {
                        collect_polarity_impl(
                            cx,
                            env,
                            trace,
                            &mut seen.clone(),
                            tracked,
                            used,
                            eff,
                            arg_t,
                        )?;
                    }
                }
            } else {
                for (_, _, arg_t, pol) in nominal_type.nominal_type_args.iter() {
                    collect_polarity_impl(
                        cx,
                        env,
                        trace,
                        &mut seen.clone(),
                        tracked,
                        used,
                        Polarity::mult(polarity, pol.unwrap_or(Polarity::Neutral)),
                        arg_t,
                    )?;
                }
            }
        }
        TypeInner::EvalT {
            type_: inner_t,
            defer_use_t,
            ..
        } if matches!(
            defer_use_t.deref(),
            type_::TypeDestructorTInner(_, _, d)
                if matches!(
                    d.deref(),
                    Destructor::IgnoreLiteralIndexerKeys(_)
                        | Destructor::PartialType
                        | Destructor::RequiredType
                        | Destructor::ExactType
                        | Destructor::NonMaybeType
                )
        ) =>
        {
            collect_polarity_impl(cx, env, trace, seen, tracked, used, polarity, inner_t)?;
        }
        TypeInner::EvalT {
            type_: source_t,
            defer_use_t,
            ..
        } if let type_::TypeDestructorTInner(_, _, d) = defer_use_t.deref()
            && let Destructor::MappedType(mt) = d.deref() =>
        {
            let src_pol = match mt.homomorphic {
                type_::MappedTypeHomomorphicFlag::Homomorphic => Polarity::Positive,
                _ => Polarity::Neutral,
            };
            collect_polarity_impl(cx, env, trace, seen, tracked, used, src_pol, source_t)?;
            if let Some(name_t) = &mt.name_type {
                collect_polarity_impl(
                    cx,
                    env,
                    trace,
                    seen,
                    tracked,
                    used,
                    Polarity::Neutral,
                    name_t,
                )?;
            }
            let prop_pol = match mt.mapped_type_flags.variance {
                type_::MappedTypeVariance::OverrideVariance(p) => {
                    Polarity::mult(polarity, slot_polarity(p, mt.strictness_kind))
                }
                type_::MappedTypeVariance::RemoveVariance(_)
                | type_::MappedTypeVariance::KeepVariance => Polarity::mult(
                    polarity,
                    slot_polarity(Polarity::Neutral, mt.strictness_kind),
                ),
            };
            collect_polarity_impl(
                cx,
                env,
                trace,
                seen,
                tracked,
                used,
                prop_pol,
                &mt.property_type,
            )?;
        }
        TypeInner::EvalT { .. } => {}
        TypeInner::DefT(_, d) => match d.deref() {
            DefTInner::BoolGeneralT
            | DefTInner::BigIntGeneralT(_)
            | DefTInner::EmptyT
            | DefTInner::EnumObjectT { .. }
            | DefTInner::EnumValueT(_)
            | DefTInner::MixedT(_, _)
            | DefTInner::NullT(_)
            | DefTInner::NumGeneralT(_)
            | DefTInner::NumericStrKeyT(_)
            | DefTInner::SingletonBoolT { .. }
            | DefTInner::SingletonNumT { .. }
            | DefTInner::SingletonStrT { .. }
            | DefTInner::SingletonBigIntT { .. }
            | DefTInner::StrGeneralT(_)
            | DefTInner::VoidT(_)
            | DefTInner::TsVoidT
            | DefTInner::SymbolT
            | DefTInner::UniqueSymbolT(_) => {}
            DefTInner::ClassT(inner_t) => {
                collect_polarity_impl(cx, env, trace, seen, tracked, used, polarity, inner_t)?;
            }
            DefTInner::InstanceT(instance_t) => {
                let InstTypeInner {
                    inst_react_dro: _,
                    class_id: _,
                    class_name: _,
                    type_args: _,
                    own_props,
                    proto_props,
                    inst_call_t: call_t,
                    inst_construct_t: construct_t,
                    initialized_fields: _,
                    initialized_static_fields: _,
                    inst_kind: _,
                    inst_dicts,
                    class_private_fields,
                    class_private_static_fields: _,
                    class_private_methods,
                    class_private_static_methods: _,
                    inst_abstract: _,
                    inst_abstract_props: _,
                    strictness_kind,
                    sliced_origin: _,
                } = instance_t.inst.deref();
                collect_polarity_impl(
                    cx,
                    env,
                    trace,
                    seen,
                    tracked,
                    used,
                    polarity,
                    &instance_t.static_,
                )?;
                collect_polarity_impl(
                    cx,
                    env,
                    trace,
                    seen,
                    tracked,
                    used,
                    polarity,
                    &instance_t.super_,
                )?;
                for impl_t in instance_t.implements.iter() {
                    collect_polarity_impl(cx, env, trace, seen, tracked, used, polarity, impl_t)?;
                }
                collect_polarity_propmap(
                    cx,
                    env,
                    trace,
                    false,
                    seen,
                    tracked,
                    used,
                    polarity,
                    *strictness_kind,
                    own_props.dupe(),
                )?;
                collect_polarity_propmap(
                    cx,
                    env,
                    trace,
                    true,
                    seen,
                    tracked,
                    used,
                    polarity,
                    *strictness_kind,
                    proto_props.dupe(),
                )?;
                collect_polarity_propmap(
                    cx,
                    env,
                    trace,
                    false,
                    seen,
                    tracked,
                    used,
                    polarity,
                    *strictness_kind,
                    class_private_fields.dupe(),
                )?;
                collect_polarity_propmap(
                    cx,
                    env,
                    trace,
                    false,
                    seen,
                    tracked,
                    used,
                    polarity,
                    *strictness_kind,
                    class_private_methods.dupe(),
                )?;
                if let Some(call_t) = call_t {
                    collect_polarity_call(cx, env, trace, seen, tracked, used, polarity, *call_t)?;
                }
                if let Some(construct_t) = construct_t {
                    collect_polarity_call(
                        cx,
                        env,
                        trace,
                        seen,
                        tracked,
                        used,
                        polarity,
                        *construct_t,
                    )?;
                }
                for inst_dict in inst_dicts.iter() {
                    collect_polarity_dict(
                        cx,
                        env,
                        trace,
                        seen,
                        tracked,
                        used,
                        polarity,
                        *strictness_kind,
                        inst_dict,
                    )?;
                }
            }
            DefTInner::FunT(_static, f) => {
                let FunType {
                    this_t: _,
                    params,
                    rest_param,
                    return_t,
                    inferred_return_loc: _,
                    type_guard,
                    def_reason: _,
                    function_reference_kind: _,
                    effect_: _,
                    strictness_kind: _,
                    literal: _,
                } = f.deref();
                let inv_polarity = Polarity::inv(polarity);
                for param in params.iter() {
                    collect_polarity_impl(
                        cx,
                        env,
                        trace,
                        seen,
                        tracked,
                        used,
                        inv_polarity,
                        &param.t,
                    )?;
                }
                if let Some(rest_param) = rest_param {
                    collect_polarity_impl(
                        cx,
                        env,
                        trace,
                        seen,
                        tracked,
                        used,
                        inv_polarity,
                        &rest_param.2,
                    )?;
                }
                collect_polarity_impl(cx, env, trace, seen, tracked, used, polarity, return_t)?;
                if let Some(tg) = type_guard
                    && let Some(type_guard) = &tg.type_guard
                {
                    collect_polarity_impl(
                        cx, env, trace, seen, tracked, used, polarity, type_guard,
                    )?;
                }
            }
            DefTInner::ArrT(arr) => match arr.deref() {
                ArrType::ArrayAT(
                    deref!(ArrayATData {
                        tuple_view: Some(_),
                        ..
                    }),
                ) => {
                    panic!("UnexpectedType: ArrayAT with tuple_view in check_polarity");
                }
                ArrType::ArrayAT(
                    deref!(ArrayATData {
                        elem_t,
                        tuple_view: None,
                        strictness_kind,
                        ..
                    }),
                ) => {
                    collect_polarity_impl(
                        cx,
                        env,
                        trace,
                        seen,
                        tracked,
                        used,
                        Polarity::mult(
                            polarity,
                            slot_polarity(Polarity::Neutral, *strictness_kind),
                        ),
                        elem_t,
                    )?;
                }
                ArrType::TupleAT(
                    deref!(TupleATData {
                        elements,
                        rest,
                        strictness_kind,
                        ..
                    }),
                ) => {
                    for elem in elements.iter().chain(rest) {
                        collect_polarity_impl(
                            cx,
                            env,
                            trace,
                            seen,
                            tracked,
                            used,
                            Polarity::mult(
                                polarity,
                                slot_polarity(elem.polarity, *strictness_kind),
                            ),
                            &elem.t,
                        )?;
                    }
                }
                ArrType::ROArrayAT(
                    deref!(ROArrayATData {
                        elem_t: inner_t,
                        ..
                    }),
                ) => {
                    collect_polarity_impl(cx, env, trace, seen, tracked, used, polarity, inner_t)?;
                }
            },
            DefTInner::ObjT(obj) => {
                let type_::ObjType {
                    flags,
                    props_tmap,
                    proto_t,
                    call_t,
                    strictness_kind,
                    literal: _,
                } = obj.deref();
                collect_polarity_propmap(
                    cx,
                    env,
                    trace,
                    false,
                    seen,
                    tracked,
                    used,
                    polarity,
                    *strictness_kind,
                    props_tmap.dupe(),
                )?;
                if let ObjKind::Indexed(ref dicts) = flags.obj_kind {
                    for dict in dicts.iter() {
                        collect_polarity_dict(
                            cx,
                            env,
                            trace,
                            seen,
                            tracked,
                            used,
                            polarity,
                            *strictness_kind,
                            dict,
                        )?;
                    }
                }
                collect_polarity_impl(cx, env, trace, seen, tracked, used, polarity, proto_t)?;
                if let Some(call_t) = call_t {
                    collect_polarity_call(cx, env, trace, seen, tracked, used, polarity, *call_t)?;
                }
            }
            DefTInner::PolyT(
                deref!(PolyTData {
                    tparams: tps,
                    t_out,
                    ..
                }),
            ) => {
                let mut scoped = tracked.clone();
                for tp in tps.iter() {
                    collect_polarity_typeparam(cx, env, trace, seen, &scoped, used, polarity, tp)?;
                    scoped.remove(&tp.name);
                }
                collect_polarity_impl(cx, env, trace, seen, &scoped, used, polarity, t_out)?;
            }
            DefTInner::ReactAbstractComponentT(
                deref!(ReactAbstractComponentTData {
                    config,
                    renders,
                    ..
                }),
            ) => {
                collect_polarity_impl(
                    cx,
                    env,
                    trace,
                    seen,
                    tracked,
                    used,
                    Polarity::inv(polarity),
                    config,
                )?;
                collect_polarity_impl(cx, env, trace, seen, tracked, used, polarity, renders)?;
            }
            DefTInner::RendersT(renders, _) => {
                use flow_typing_type::type_::CanonicalRendersForm;
                match renders.deref() {
                    CanonicalRendersForm::NominalRenders { renders_super, .. } => {
                        collect_polarity_impl(
                            cx,
                            env,
                            trace,
                            seen,
                            tracked,
                            used,
                            polarity,
                            renders_super,
                        )?;
                    }
                    CanonicalRendersForm::StructuralRenders {
                        renders_structural_type,
                        ..
                    } => {
                        collect_polarity_impl(
                            cx,
                            env,
                            trace,
                            seen,
                            tracked,
                            used,
                            polarity,
                            renders_structural_type,
                        )?;
                    }
                    CanonicalRendersForm::IntrinsicRenders(_)
                    | CanonicalRendersForm::DefaultRenders => {}
                }
            }
            DefTInner::TypeT(..) => {
                panic!("UnexpectedType: TypeT in check_polarity");
            }
        },
        TypeInner::ThisInstanceT(
            deref!(ThisInstanceTData {
                reason,
                instance,
                ..
            }),
        ) => {
            let instance_t = Type::new(TypeInner::DefT(
                reason.dupe(),
                type_::DefT::new(DefTInner::InstanceT(Rc::new(instance.dupe()))),
            ));
            collect_polarity_impl(cx, env, trace, seen, tracked, used, polarity, &instance_t)?;
        }
    }
    Ok(())
}

fn collect_polarity_propmap<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    skip_ctor: bool,
    seen: &mut HashSet<(eval::Id, Polarity)>,
    tracked: &BTreeSet<SubstName>,
    used: &RefCell<BTreeMap<SubstName, (Polarity, bool)>>,
    polarity: Polarity,
    strictness_kind: TypeStrictnessKind,
    id: type_::properties::Id,
) -> Result<(), FlowJsException> {
    let pmap = cx.find_props(id);
    for (x, p) in pmap.iter() {
        if !(skip_ctor && *x == Name::new("constructor")) {
            collect_polarity_prop(
                cx,
                env,
                trace,
                seen,
                tracked,
                used,
                polarity,
                strictness_kind,
                p,
            )?;
        }
    }
    Ok(())
}

// As in subtyping, the read-write fields, index values and array elements of a TypeScript type
// are covariant.
fn slot_polarity(polarity: Polarity, strictness_kind: TypeStrictnessKind) -> Polarity {
    match polarity {
        Polarity::Neutral if strictness_kind.is_typescript_loose() => Polarity::Positive,
        polarity => polarity,
    }
}

fn collect_polarity_prop<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    seen: &mut HashSet<(eval::Id, Polarity)>,
    tracked: &BTreeSet<SubstName>,
    used: &RefCell<BTreeMap<SubstName, (Polarity, bool)>>,
    polarity: Polarity,
    strictness_kind: TypeStrictnessKind,
    prop: &Property,
) -> Result<(), FlowJsException> {
    match prop.deref() {
        PropertyInner::Field(fd) => collect_polarity_impl(
            cx,
            env,
            trace,
            seen,
            tracked,
            used,
            Polarity::mult(polarity, slot_polarity(fd.polarity, strictness_kind)),
            &fd.type_,
        ),
        PropertyInner::Get { type_, .. } => {
            collect_polarity_impl(cx, env, trace, seen, tracked, used, polarity, type_)
        }
        PropertyInner::Set { type_, .. } => collect_polarity_impl(
            cx,
            env,
            trace,
            seen,
            tracked,
            used,
            Polarity::inv(polarity),
            type_,
        ),
        PropertyInner::GetSet(gs) => {
            collect_polarity_impl(cx, env, trace, seen, tracked, used, polarity, &gs.get_type)?;
            collect_polarity_impl(
                cx,
                env,
                trace,
                seen,
                tracked,
                used,
                Polarity::inv(polarity),
                &gs.set_type,
            )
        }
        PropertyInner::Method { type_, .. } => {
            collect_polarity_impl(cx, env, trace, seen, tracked, used, polarity, type_)
        }
    }
}

fn collect_polarity_dict<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    seen: &mut HashSet<(eval::Id, Polarity)>,
    tracked: &BTreeSet<SubstName>,
    used: &RefCell<BTreeMap<SubstName, (Polarity, bool)>>,
    polarity: Polarity,
    strictness_kind: TypeStrictnessKind,
    d: &DictType,
) -> Result<(), FlowJsException> {
    let DictType {
        dict_name: _,
        key,
        value,
        dict_polarity,
        entry_loc: _,
    } = d;
    collect_polarity_impl(cx, env, trace, seen, tracked, used, Polarity::Neutral, key)?;
    collect_polarity_impl(
        cx,
        env,
        trace,
        seen,
        tracked,
        used,
        Polarity::mult(polarity, slot_polarity(*dict_polarity, strictness_kind)),
        value,
    )?;
    Ok(())
}

fn collect_polarity_call<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    seen: &mut HashSet<(eval::Id, Polarity)>,
    tracked: &BTreeSet<SubstName>,
    used: &RefCell<BTreeMap<SubstName, (Polarity, bool)>>,
    polarity: Polarity,
    id: i32,
) -> Result<(), FlowJsException> {
    let t = cx.find_call(id);
    collect_polarity_impl(cx, env, trace, seen, tracked, used, polarity, &t)
}

fn collect_polarity_typeparam<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    seen: &mut HashSet<(eval::Id, Polarity)>,
    tracked: &BTreeSet<SubstName>,
    used: &RefCell<BTreeMap<SubstName, (Polarity, bool)>>,
    polarity: Polarity,
    tp: &TypeParam,
) -> Result<(), FlowJsException> {
    let TypeParamInner {
        reason: _,
        name: _,
        bound,
        polarity: tp_polarity,
        default,
        is_this: _,
        is_const: _,
        recursive: _,
    } = tp.deref();
    let mult_polarity = Polarity::mult(polarity, tp_polarity.unwrap_or(Polarity::Neutral));
    collect_polarity_impl(cx, env, trace, seen, tracked, used, mult_polarity, bound)?;
    if let Some(default) = default {
        collect_polarity_impl(cx, env, trace, seen, tracked, used, mult_polarity, default)?;
    }
    Ok(())
}

fn collect_tuple_spread_polarity<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    seen: &mut HashSet<(eval::Id, Polarity)>,
    tracked: &BTreeSet<SubstName>,
    used: &RefCell<BTreeMap<SubstName, (Polarity, bool)>>,
    polarity: Polarity,
    elem_polarity: Polarity,
    first_spread: &Type,
    spread: &DestructorSpreadTupleTypeData,
) -> Result<(), FlowJsException> {
    let DestructorSpreadTupleTypeData {
        resolved,
        unresolved,
        ..
    } = spread;
    let own_polarity = |own: Polarity| match elem_polarity {
        Polarity::Positive => polarity,
        Polarity::Neutral | Polarity::Negative => Polarity::mult(polarity, own),
    };
    let spread_polarity = Polarity::mult(polarity, elem_polarity);
    let readonly_spread = elem_polarity == Polarity::Positive;
    collect_spread_argument_polarity(
        cx,
        env,
        trace,
        seen,
        tracked,
        used,
        spread_polarity,
        readonly_spread,
        first_spread,
    )?;
    for param in resolved.iter() {
        if let ResolvedParam::ResolvedArg(deref!(ResolvedArgData(elem, _))) = param {
            let polarity = own_polarity(elem.polarity);
            collect_polarity_impl(cx, env, trace, seen, tracked, used, polarity, &elem.t)?;
        }
    }
    for param in unresolved.iter() {
        match param {
            UnresolvedParam::UnresolvedArg(deref!(UnresolvedArgData(elem, _))) => {
                let polarity = own_polarity(elem.polarity);
                collect_polarity_impl(cx, env, trace, seen, tracked, used, polarity, &elem.t)?;
            }
            UnresolvedParam::UnresolvedSpreadArg(spread) => {
                collect_spread_argument_polarity(
                    cx,
                    env,
                    trace,
                    seen,
                    tracked,
                    used,
                    spread_polarity,
                    readonly_spread,
                    &spread.0,
                )?;
            }
        }
    }
    Ok(())
}

fn collect_spread_argument_polarity<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    seen: &mut HashSet<(eval::Id, Polarity)>,
    tracked: &BTreeSet<SubstName>,
    used: &RefCell<BTreeMap<SubstName, (Polarity, bool)>>,
    elem_polarity: Polarity,
    readonly_spread: bool,
    t: &Type,
) -> Result<(), FlowJsException> {
    if let TypeInner::GenericT(deref!(GenericTData { name, .. })) = t.deref() {
        if readonly_spread && tracked.contains(name) {
            record_polarity(used, name, elem_polarity, true);
            return Ok(());
        }
        return collect_polarity_impl(cx, env, trace, seen, tracked, used, elem_polarity, t);
    }
    let concrete_types =
        FlowJs::possible_concrete_types_for_inspection_with_env(cx, env, trace, reason_of_t(t), t)?;
    for ct in &concrete_types {
        match ct.deref() {
            TypeInner::DefT(_, d) if let DefTInner::ArrT(arr) = d.deref() => match arr.deref() {
                ArrType::TupleAT(deref!(TupleATData { elements, rest, .. })) => {
                    for elem in elements.iter().chain(rest) {
                        collect_polarity_impl(
                            cx,
                            env,
                            trace,
                            seen,
                            tracked,
                            used,
                            elem_polarity,
                            &elem.t,
                        )?;
                    }
                }
                ArrType::ArrayAT(deref!(ArrayATData { elem_t, .. }))
                | ArrType::ROArrayAT(deref!(ROArrayATData { elem_t, .. })) => {
                    collect_polarity_impl(
                        cx,
                        env,
                        trace,
                        seen,
                        tracked,
                        used,
                        elem_polarity,
                        elem_t,
                    )?;
                }
            },
            _ => collect_polarity_impl(cx, env, trace, seen, tracked, used, elem_polarity, ct)?,
        }
    }
    Ok(())
}

fn collect_polarity_targs<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    seen: &HashSet<(eval::Id, Polarity)>,
    tracked: &BTreeSet<SubstName>,
    used: &RefCell<BTreeMap<SubstName, (Polarity, bool)>>,
    polarity: Polarity,
    tps: &[TypeParam],
    targs: &[Type],
    strictness_kind: TypeStrictnessKind,
) -> Result<(), FlowJsException> {
    // ignore typeapp arity mismatch, since it's handled elsewhere
    for (tp, targ) in tps.iter().zip(targs.iter()) {
        // As in `type_app_variance_check`, TS treats unannotated tparam slots as covariant.
        let tp_polarity = match tp.polarity {
            None if strictness_kind.is_typescript_loose() => Polarity::Positive,
            tp_polarity => tp_polarity.unwrap_or(Polarity::Neutral),
        };
        collect_polarity_impl(
            cx,
            env,
            trace,
            &mut seen.clone(),
            tracked,
            used,
            Polarity::mult(polarity, tp_polarity),
            targ,
        )?;
    }
    Ok(())
}
