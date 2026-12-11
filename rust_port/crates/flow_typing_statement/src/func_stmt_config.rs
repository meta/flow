/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use dupe::Dupe;
use dupe::OptionDupedExt;
use flow_aloc::ALoc;
use flow_common::reason;
use flow_common::reason::VirtualReasonDesc;
use flow_common::subst_name::SubstName;
use flow_data_structure_wrapper::ord_map::FlowOrdMap;
use flow_data_structure_wrapper::smol_str::FlowSmolStr;
use flow_env_builder::env_api;
use flow_parser::ast;
use flow_parser::ast::function;
use flow_parser::ast::pattern;
use flow_typing_context::Context;
use flow_typing_flow_common::flow_js_utils;
use flow_typing_flow_js::flow_js;
use flow_typing_loc_env::func_stmt_config_types::Param;
use flow_typing_loc_env::func_stmt_config_types::Pattern;
use flow_typing_loc_env::func_stmt_config_types::Rest;
use flow_typing_loc_env::func_stmt_config_types::RestPattern;
use flow_typing_loc_env::func_stmt_config_types::ThisParam;
use flow_typing_type::type_;
use flow_typing_type::type_::AssignVarTarget;
use flow_typing_type::type_::FunParam;
use flow_typing_type::type_::FunRestParam;
use flow_typing_type::type_::Type;
use flow_typing_type::type_::UseOp;
use flow_typing_type::type_util;
use flow_typing_utils::abnormal::CheckExprError;
use flow_typing_utils::type_env;

use crate::destructuring;
use crate::statement;

pub fn param_type(param: &Param) -> FunParam {
    let (name, optional) = match &param.pattern {
        Pattern::Id(id) => (Some(id.name.name.dupe()), id.optional),
        Pattern::Object { optional, .. } | Pattern::Array { optional, .. } => (None, *optional),
        Pattern::ParamPropertyPattern(_) => (None, false),
        Pattern::Synthetic { name, optional } => (name.dupe(), *optional),
    };
    FunParam {
        name,
        t: param.t.dupe(),
        optional: optional || param.jsdoc_optional || param.default.is_some(),
    }
}

pub fn rest_type(rest: &Rest) -> FunRestParam {
    let name_opt = match &rest.pattern {
        RestPattern::Id { id, .. } => Some(id.name.name.dupe()),
        RestPattern::Synthetic(name) => name.dupe(),
    };
    FunRestParam(name_opt, rest.loc.dupe(), rest.t.dupe())
}

pub fn this_type(this: &ThisParam) -> Type {
    this.t.dupe()
}

pub fn is_param_type_annotated(param: &Param) -> bool {
    param.has_anno
}

pub fn is_rest_type_annotated(rest: &Rest) -> bool {
    rest.has_anno
}

pub fn subst_param<'a>(
    cx: &mut Context<'a>,
    map: &FlowOrdMap<SubstName, Type>,
    param: &Param,
) -> Param {
    let t = flow_js::subst(cx, None, None, None, map, param.t.dupe());
    Param {
        t,
        loc: param.loc.dupe(),
        ploc: param.ploc.dupe(),
        pattern: param.pattern.clone(),
        default: param.default.dupe(),
        has_anno: param.has_anno,
        jsdoc_optional: param.jsdoc_optional,
    }
}

pub fn subst_rest<'a>(
    cx: &mut Context<'a>,
    map: &FlowOrdMap<SubstName, Type>,
    rest: &Rest,
) -> Rest {
    let t = flow_js::subst(cx, None, None, None, map, rest.t.dupe());
    Rest {
        t,
        loc: rest.loc.dupe(),
        ploc: rest.ploc.dupe(),
        pattern: rest.pattern.clone(),
        has_anno: rest.has_anno,
    }
}

pub fn subst_this<'a>(
    cx: &mut Context<'a>,
    map: &FlowOrdMap<SubstName, Type>,
    this: &ThisParam,
) -> ThisParam {
    let t = flow_js::subst(cx, None, None, None, map, this.t.dupe());
    ThisParam {
        t,
        loc: this.loc.dupe(),
        annot: this.annot.clone(),
    }
}

fn destruct<'a>(
    cx: &mut Context<'a>,
    use_op: &UseOp,
    name_loc: ALoc,
    name: &str,
    default: Option<&flow_typing_default::Default<Type>>,
    t: Type,
) -> Result<Type, flow_utils_concurrency::job_error::JobError> {
    if let Some(d) = default {
        let reason = reason::mk_reason(VirtualReasonDesc::RIdentifier(name.into()), name_loc);
        let default_t = flow_js::mk_default_non_speculating(cx, &reason, d)?;
        flow_js::flow_non_speculating(
            cx,
            (
                &default_t,
                &type_::UseT::new(type_::UseTInner::UseT(use_op.dupe(), t.dupe())),
            ),
        )?;
    }
    Ok(t)
}

fn flow_default<'a>(
    cx: &mut Context<'a>,
    target: AssignVarTarget<ALoc>,
    annot_t: &Type,
    default_loc: ALoc,
    default_t: &Type,
) -> Result<(), flow_utils_concurrency::job_error::JobError> {
    let use_op = UseOp::op(type_::RootUseOp::AssignVar {
        var: Some(Box::new(target)),
        init: type_::AssignVarInit::Type(Box::new(type_::ValueTypeReferenceData {
            loc: default_loc,
            type_desc: flow_js_utils::type_or_type_desc_for_error(default_t),
        })),
    });
    flow_js::flow_non_speculating(
        cx,
        (
            default_t,
            &type_::UseT::new(type_::UseTInner::UseT(use_op, annot_t.dupe())),
        ),
    )?;
    Ok(())
}

fn eval_default<'a>(
    cx: &mut Context<'a>,
    always_flow_default: bool,
    target: AssignVarTarget<ALoc>,
    annot_t: &Type,
    has_anno: bool,
    default: Option<ast::expression::Expression<ALoc, ALoc>>,
) -> Result<Option<ast::expression::Expression<ALoc, (ALoc, Type)>>, CheckExprError> {
    default
        .map(|e| {
            let (e, default_t) = statement::default_value(cx, &e)?;
            let loc = e.loc().0.dupe();
            if has_anno {
                flow_default(cx, target, annot_t, loc.dupe(), &default_t)?;
                let mut inner = (*e.0).clone();
                *inner.loc_mut() = (loc, annot_t.dupe());
                Ok(ast::expression::Expression(inner.into()))
            } else {
                if always_flow_default {
                    flow_default(cx, target, annot_t, loc, &default_t)?;
                }
                Ok(e)
            }
        })
        .transpose()
}

fn synthetic_ident_pattern(
    loc: &ALoc,
    name: Option<&FlowSmolStr>,
    t: &Type,
    optional: bool,
) -> pattern::Pattern<ALoc, (ALoc, Type)> {
    pattern::Pattern::Identifier {
        loc: (loc.dupe(), t.dupe()),
        inner: pattern::Identifier {
            name: ast::Identifier::new(ast::IdentifierInner {
                loc: (loc.dupe(), t.dupe()),
                name: name.duped().unwrap_or_else(|| FlowSmolStr::new_inline("")),
                comments: None,
            }),
            annot: ast::types::AnnotationOrHint::Missing((loc.dupe(), t.dupe())),
            optional,
        }
        .into(),
    }
}

pub fn eval_param<'a>(
    cx: &mut Context<'a>,
    param: &Param,
) -> Result<flow_typing_loc_env::func_stmt_config_types::ParamAst<(ALoc, Type)>, CheckExprError> {
    let Param {
        t,
        loc,
        ploc,
        pattern,
        default,
        has_anno,
        jsdoc_optional: _,
    } = param;
    match pattern {
        Pattern::Synthetic { name, optional } => Ok(function::Param::RegularParam {
            loc: loc.dupe(),
            argument: synthetic_ident_pattern(ploc, name.as_ref(), t, *optional),
            default: None,
        }),
        Pattern::Id(id) => {
            let name_loc = id.name.loc.0.dupe();
            let name = &id.name.name;
            let reason = reason::mk_reason(VirtualReasonDesc::RIdentifier(name.dupe()), name_loc);
            let t = type_env::find_write(cx, env_api::DefLocType::OrdinaryNameLoc, reason);
            let target = AssignVarTarget::Variable(type_util::reason_of_t(&t).dupe());
            let default = eval_default(cx, true, target, &t, *has_anno, default.dupe())?;
            Ok(function::Param::RegularParam {
                loc: loc.dupe(),
                argument: pattern::Pattern::Identifier {
                    loc: (ploc.dupe(), t),
                    inner: id.clone().into(),
                },
                default,
            })
        }
        Pattern::Object {
            annot,
            properties,
            optional,
            comments,
        } => {
            let target = AssignVarTarget::Annotation(flow_js_utils::type_or_type_desc_for_error(t));
            let default = eval_default(cx, false, target, t, *has_anno, default.dupe())?;
            let mut init = destructuring::empty(None);
            let properties = destructuring::object_properties(
                cx,
                &|cx, use_op, name_loc, name, default, t| {
                    destruct(cx, use_op, name_loc, name, default, t)
                },
                ploc.dupe(),
                &mut init,
                properties,
            )?;
            Ok(function::Param::RegularParam {
                loc: loc.dupe(),
                argument: pattern::Pattern::Object {
                    loc: (ploc.dupe(), t.dupe()),
                    inner: pattern::Object {
                        properties: properties.into(),
                        annot: annot.clone(),
                        optional: *optional,
                        comments: comments.dupe(),
                    }
                    .into(),
                },
                default,
            })
        }
        Pattern::Array {
            annot,
            elements,
            optional,
            comments,
        } => {
            let target = AssignVarTarget::Annotation(flow_js_utils::type_or_type_desc_for_error(t));
            let default = eval_default(cx, false, target, t, *has_anno, default.dupe())?;
            let mut init = destructuring::empty(None);
            let elements = destructuring::array_elements(
                cx,
                &|cx, use_op, name_loc, name, default, t| {
                    destruct(cx, use_op, name_loc, name, default, t)
                },
                &mut init,
                elements,
            )?;
            Ok(function::Param::RegularParam {
                loc: loc.dupe(),
                argument: pattern::Pattern::Array {
                    loc: (ploc.dupe(), t.dupe()),
                    inner: pattern::Array {
                        elements: elements.into(),
                        annot: annot.clone(),
                        optional: *optional,
                        comments: comments.dupe(),
                    }
                    .into(),
                },
                default,
            })
        }
        Pattern::ParamPropertyPattern(prop) => Ok(function::Param::ParamProperty {
            loc: loc.dupe(),
            property: prop.clone(),
        }),
    }
}

pub fn eval_rest<'a>(
    cx: &mut Context<'a>,
    rest: &Rest,
) -> flow_typing_loc_env::func_stmt_config_types::RestAst<(ALoc, Type)> {
    let Rest {
        t,
        loc,
        ploc,
        pattern,
        has_anno: _,
    } = rest;
    match pattern {
        RestPattern::Synthetic(name) => function::RestParam {
            loc: loc.dupe(),
            argument: synthetic_ident_pattern(ploc, name.as_ref(), t, false),
            comments: None,
        },
        RestPattern::Id { id, comments } => {
            let name_loc = id.name.loc.0.dupe();
            let name = &id.name.name;
            let reason = reason::mk_reason(VirtualReasonDesc::RIdentifier(name.dupe()), name_loc);
            let t = type_env::find_write(cx, env_api::DefLocType::OrdinaryNameLoc, reason);
            function::RestParam {
                loc: loc.dupe(),
                argument: pattern::Pattern::Identifier {
                    loc: (ploc.dupe(), t),
                    inner: id.clone().into(),
                },
                comments: comments.dupe(),
            }
        }
    }
}

pub fn eval_this<'a>(
    _cx: &mut Context<'a>,
    this: &ThisParam,
) -> flow_typing_loc_env::func_stmt_config_types::ThisAst<(ALoc, Type)> {
    ast::function::ThisParam {
        loc: this.loc.dupe(),
        annot: this.annot.clone(),
        comments: None,
    }
}
