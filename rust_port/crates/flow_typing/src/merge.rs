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
use std::collections::HashSet;
use std::ops::Deref;
use std::rc::Rc;
use std::sync::Arc;

use dupe::Dupe;
use dupe::OptionDupedExt;
use flow_aloc::ALoc;
use flow_aloc::ALocMap;
use flow_aloc::ALocTable;
use flow_analysis::property_assignment;
use flow_common::files;
use flow_common::flow_import_specifier::FlowImportSpecifier;
use flow_common::flow_import_specifier::collect_wildcard_patterns;
use flow_common::platform_set;
use flow_common::platform_set::PlatformSet;
use flow_common::polarity::Polarity;
use flow_common::reason;
use flow_common::reason::Name;
use flow_common::reason::Reason;
use flow_common::reason::VirtualReasonDesc;
use flow_data_structure_wrapper::ord_map::FlowOrdMap;
use flow_data_structure_wrapper::smol_str::FlowSmolStr;
use flow_lint_settings::lint_settings::LintSettings;
use flow_lint_settings::lints::SketchyNullKind;
use flow_lint_settings::severity::Severity;
use flow_lint_settings::strict_mode_settings::StrictModeSettings;
use flow_parser::ast;
use flow_parser::ast_visitor;
use flow_parser::ast_visitor::AstVisitor;
use flow_parser::file_key::FileKey;
use flow_parser::loc::Loc;
use flow_parser::loc_sig::LocSig;
use flow_parser_utils::file_sig::FileSig;
use flow_type_sig::compact_table;
use flow_type_sig::type_sig;
use flow_type_sig::type_sig_options::TypeSigOptions;
use flow_type_sig::type_sig_utils;
use flow_type_sig::type_sig_utils::BuiltinSourceModule;
use flow_type_sig::type_sig_utils::ReexportEdges;
use flow_typing_builtins::Builtins;
use flow_typing_builtins::LazyModule;
use flow_typing_builtins::LazyVal;
use flow_typing_context::BuiltinsGroup;
use flow_typing_context::Context;
use flow_typing_context::ContextArena;
use flow_typing_context::Cx;
use flow_typing_context::MasterContext;
use flow_typing_context::Metadata;
use flow_typing_context::MkBuiltins;
use flow_typing_context::ResolvedRequire;
use flow_typing_errors::error_message::EComparisonData;
use flow_typing_errors::error_message::EConstantConditionData;
use flow_typing_errors::error_message::EDevOnlyInvalidatedRefinementInfoData;
use flow_typing_errors::error_message::EDevOnlyRefinedLocInfoData;
use flow_typing_errors::error_message::EIllegalAssertOperatorData;
use flow_typing_errors::error_message::EKeySpreadPropData;
use flow_typing_errors::error_message::EPlatformSpecificImplementationModuleLookupFailedData;
use flow_typing_errors::error_message::EPropNotFoundInLookupData;
use flow_typing_errors::error_message::ESketchyNullLintData;
use flow_typing_errors::error_message::ErrorMessage;
use flow_typing_errors::error_message::ErrorTypeReferenceWithLocData;
use flow_typing_errors::flow_error;
use flow_typing_errors::flow_error::FlowError;
use flow_typing_errors::intermediate_error_types::ConstantConditionKind;
use flow_typing_errors::intermediate_error_types::ConstantConditionWarning;
use flow_typing_errors::intermediate_error_types::ExpressionReferenceData;
use flow_typing_errors::intermediate_error_types::StrictComparisonInfo;
use flow_typing_exists_check::ExistsCheck;
use flow_typing_flow_common::flow_js_utils;
use flow_typing_flow_common::type_subst;
use flow_typing_flow_js::check_polarity;
use flow_typing_flow_js::flow_js;
use flow_typing_flow_js::flow_js::FlowJs;
use flow_typing_flow_js_env::FlowJsEnv;
use flow_typing_statement::exists_marker;
use flow_typing_statement::module_info_analyzer;
use flow_typing_statement::react_rules;
use flow_typing_type::type_::AnySource;
use flow_typing_type::type_::BigIntLiteral;
use flow_typing_type::type_::ConformToCommonInterfaceData;
use flow_typing_type::type_::DefTInner;
use flow_typing_type::type_::Destructor;
use flow_typing_type::type_::EnumInfo;
use flow_typing_type::type_::EnumInfoInner;
use flow_typing_type::type_::GenericTData;
use flow_typing_type::type_::Literal;
use flow_typing_type::type_::MergedDeclarationConflict;
use flow_typing_type::type_::MixedFlavor;
use flow_typing_type::type_::ModuleType;
use flow_typing_type::type_::NominalType;
use flow_typing_type::type_::NominalTypeInner;
use flow_typing_type::type_::NumberLiteral;
use flow_typing_type::type_::PropertyInner;
use flow_typing_type::type_::RootUseOp;
use flow_typing_type::type_::TvarSeenSet;
use flow_typing_type::type_::Type;
use flow_typing_type::type_::TypeByPtr;
use flow_typing_type::type_::TypeDestructorTInner;
use flow_typing_type::type_::TypeInner;
use flow_typing_type::type_::UseOp;
use flow_typing_type::type_::any_t;
use flow_typing_type::type_::drop_generic;
use flow_typing_type::type_::eval;
use flow_typing_type::type_::nominal;
use flow_typing_type::type_::properties;
use flow_typing_type::type_::property;
use flow_typing_type::type_::type_or_type_desc;
use flow_typing_type::type_::unknown_use;
use flow_typing_type::type_util::reason_of_t;
use flow_typing_utils::exhaustive;
use flow_typing_utils::module_exports_checker;
use flow_typing_utils::strict_es6_import_export;
use flow_typing_utils::type_filter;
use flow_typing_utils::type_operation_utils::type_assertions;
use flow_typing_utils::type_sig_merge;
use flow_utils_concurrency::job_error::JobError;

fn force_lazy_tvars<'cx>(cx: &mut Context<'cx>) -> Result<(), JobError> {
    cx.force_post_component_tvars()
}

fn detect_sketchy_null_checks<'cx>(
    cx: &mut Context<'cx>,
    tast: &ast::Program<ALoc, (ALoc, Type)>,
) -> Result<(), JobError> {
    exists_marker::mark(cx, tast);

    let add_error = |cx: &mut Context<'cx>,
                     loc: &ALoc,
                     null_loc: &ALoc,
                     kind: SketchyNullKind,
                     falsy_loc: &ALoc| {
        flow_js::add_output_non_speculating(
            cx,
            ErrorMessage::ESketchyNullLint(Box::new(ESketchyNullLintData {
                kind,
                loc: loc.dupe(),
                null_loc: null_loc.dupe(),
                falsy_loc: falsy_loc.dupe(),
            })),
        );
    };

    let detect_function = |cx: &mut Context<'cx>,
                           exists_excuses: &ALocMap<ExistsCheck>,
                           loc: &ALoc,
                           exists_check: &ExistsCheck| {
        let exists_excuse = exists_excuses
            .get(loc)
            .cloned()
            .unwrap_or_else(ExistsCheck::empty);

        match &exists_check.null_loc {
            None => {}
            Some(null_loc) => {
                if exists_excuse.bool_loc.is_none() {
                    if let Some(ref falsy_loc) = exists_check.bool_loc {
                        add_error(cx, loc, null_loc, SketchyNullKind::Bool, falsy_loc);
                    }
                }
                if exists_excuse.number_loc.is_none() {
                    if let Some(ref falsy_loc) = exists_check.number_loc {
                        add_error(cx, loc, null_loc, SketchyNullKind::Number, falsy_loc);
                    }
                }
                if exists_excuse.bigint_loc.is_none() {
                    if let Some(ref falsy_loc) = exists_check.bigint_loc {
                        add_error(cx, loc, null_loc, SketchyNullKind::BigInt, falsy_loc);
                    }
                }
                if exists_excuse.string_loc.is_none() {
                    if let Some(ref falsy_loc) = exists_check.string_loc {
                        add_error(cx, loc, null_loc, SketchyNullKind::String, falsy_loc);
                    }
                }
                if exists_excuse.mixed_loc.is_none() {
                    if let Some(ref falsy_loc) = exists_check.mixed_loc {
                        add_error(cx, loc, null_loc, SketchyNullKind::Mixed, falsy_loc);
                    }
                }
                if exists_excuse.enum_bool_loc.is_none() {
                    if let Some(ref falsy_loc) = exists_check.enum_bool_loc {
                        add_error(cx, loc, null_loc, SketchyNullKind::EnumBool, falsy_loc);
                    }
                }
                if exists_excuse.enum_number_loc.is_none() {
                    if let Some(ref falsy_loc) = exists_check.enum_number_loc {
                        add_error(cx, loc, null_loc, SketchyNullKind::EnumNumber, falsy_loc);
                    }
                }
                if exists_excuse.enum_bigint_loc.is_none() {
                    if let Some(ref falsy_loc) = exists_check.enum_bigint_loc {
                        add_error(cx, loc, null_loc, SketchyNullKind::EnumBigInt, falsy_loc);
                    }
                }
                if exists_excuse.enum_string_loc.is_none() {
                    if let Some(ref falsy_loc) = exists_check.enum_string_loc {
                        add_error(cx, loc, null_loc, SketchyNullKind::EnumString, falsy_loc);
                    }
                }
            }
        }
    };

    let exists_checks = {
        let checks = cx.exists_checks().clone();
        if !checks.is_empty() {
            fn make_checks<'cx>(
                cx: &mut Context<'cx>,
                seen_tvars: &mut HashSet<i32>,
                seen_unions: &mut HashSet<TypeByPtr>,
                cur_checks: ALocMap<ExistsCheck>,
                loc: &ALoc,
                t: &Type,
            ) -> Result<ALocMap<ExistsCheck>, JobError> {
                match t.deref() {
                    TypeInner::AnnotT(_, t, _) => {
                        make_checks(cx, seen_tvars, seen_unions, cur_checks, loc, t)
                    }
                    TypeInner::OpenT(tvar) => {
                        let id = tvar.id() as i32;
                        if !seen_tvars.insert(id) {
                            return Ok(cur_checks);
                        }
                        let resolved = cx.find_resolved(t);
                        make_checks(cx, seen_tvars, seen_unions, cur_checks, loc, &resolved)
                    }
                    // Ignore AnyTs for sketchy null checks; otherwise they'd always trigger the lint.
                    TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_) => Ok(cur_checks),
                    TypeInner::GenericT(deref!(GenericTData { bound, .. })) => {
                        make_checks(cx, seen_tvars, seen_unions, cur_checks, loc, bound)
                    }
                    TypeInner::NominalT { nominal_type, .. }
                        if let Some(t) = match &nominal_type.underlying_t {
                            nominal::UnderlyingT::OpaqueWithLocal { t }
                            | nominal::UnderlyingT::CustomError(
                                deref!(nominal::CustomErrorData { t, .. }),
                            ) => Some(t),
                            _ => None,
                        } =>
                    {
                        make_checks(cx, seen_tvars, seen_unions, cur_checks, loc, t)
                    }
                    TypeInner::NominalT { nominal_type, .. }
                        if matches!(
                            &nominal_type.underlying_t,
                            nominal::UnderlyingT::FullyOpaque
                        ) && let Some(upper_t) = nominal_type.upper_t.as_ref() =>
                    {
                        make_checks(cx, seen_tvars, seen_unions, cur_checks, loc, upper_t)
                    }
                    TypeInner::UnionT(_, rep) => {
                        if !seen_unions.insert(TypeByPtr(t.dupe())) {
                            return Ok(cur_checks);
                        }
                        let mut acc = cur_checks;
                        for t in rep.members_iter() {
                            acc = make_checks(cx, seen_tvars, seen_unions, acc, loc, t)?;
                        }
                        Ok(acc)
                    }
                    _ => {
                        let env = &FlowJsEnv::entry();
                        let t_loc = Some(reason_of_t(t).loc().dupe());
                        let mut exists_check = cur_checks
                            .get(loc)
                            .cloned()
                            .unwrap_or_else(ExistsCheck::empty);
                        let filter_result = type_filter::maybe(cx, env, t.dupe())?;
                        match filter_result.type_.deref() {
                            TypeInner::DefT(_, def_t) if matches!(&**def_t, DefTInner::EmptyT) => {}
                            _ => {
                                exists_check.null_loc = t_loc.dupe();
                            }
                        }

                        let filtered = {
                            let r1 = type_filter::not_truthy(cx, env, t.dupe())?;
                            let r2 = type_filter::not_maybe(cx, env, r1.type_)?;
                            r2.type_
                        };

                        fn enum_representation_t(ev: &Rc<EnumInfo>) -> &Type {
                            match &***ev {
                                EnumInfoInner::ConcreteEnum(concrete) => &concrete.representation_t,
                                EnumInfoInner::AbstractEnum { representation_t } => {
                                    representation_t
                                }
                            }
                        }

                        match filtered.deref() {
                            TypeInner::DefT(_, def_t)
                                if matches!(
                                    &**def_t,
                                    DefTInner::BoolGeneralT | DefTInner::SingletonBoolT { .. }
                                ) =>
                            {
                                exists_check.bool_loc = t_loc.dupe();
                            }
                            TypeInner::DefT(_, def_t)
                                if matches!(
                                    &**def_t,
                                    DefTInner::StrGeneralT(_) | DefTInner::SingletonStrT { .. }
                                ) =>
                            {
                                exists_check.string_loc = t_loc.dupe();
                            }
                            TypeInner::DefT(_, def_t)
                                if matches!(
                                    &**def_t,
                                    DefTInner::NumGeneralT(_) | DefTInner::SingletonNumT { .. }
                                ) =>
                            {
                                exists_check.number_loc = t_loc.dupe();
                            }
                            TypeInner::DefT(_, def_t)
                                if matches!(&**def_t, DefTInner::BigIntGeneralT(_)) =>
                            {
                                exists_check.bigint_loc = t_loc.dupe();
                            }
                            TypeInner::DefT(_, def_t)
                                if matches!(&**def_t, DefTInner::MixedT(_, _)) =>
                            {
                                exists_check.mixed_loc = t_loc.dupe();
                            }
                            TypeInner::DefT(_, def_t)
                                if match def_t.deref() {
                                    DefTInner::EnumValueT(ev) => {
                                        match enum_representation_t(ev).deref() {
                                            TypeInner::DefT(_, inner) => {
                                                matches!(
                                                    inner.deref(),
                                                    DefTInner::BoolGeneralT
                                                        | DefTInner::SingletonBoolT { .. }
                                                )
                                            }
                                            _ => false,
                                        }
                                    }
                                    _ => false,
                                } =>
                            {
                                exists_check.enum_bool_loc = t_loc.dupe();
                            }
                            TypeInner::DefT(_, def_t)
                                if match def_t.deref() {
                                    DefTInner::EnumValueT(ev) => {
                                        match enum_representation_t(ev).deref() {
                                            TypeInner::DefT(_, inner) => {
                                                matches!(
                                                    inner.deref(),
                                                    DefTInner::StrGeneralT(_)
                                                        | DefTInner::SingletonStrT { .. }
                                                )
                                            }
                                            _ => false,
                                        }
                                    }
                                    _ => false,
                                } =>
                            {
                                exists_check.enum_string_loc = t_loc.dupe();
                            }
                            TypeInner::DefT(_, def_t)
                                if match def_t.deref() {
                                    DefTInner::EnumValueT(ev) => {
                                        match enum_representation_t(ev).deref() {
                                            TypeInner::DefT(_, inner) => {
                                                matches!(
                                                    inner.deref(),
                                                    DefTInner::NumGeneralT(_)
                                                        | DefTInner::SingletonNumT { .. }
                                                )
                                            }
                                            _ => false,
                                        }
                                    }
                                    _ => false,
                                } =>
                            {
                                exists_check.enum_number_loc = t_loc.dupe();
                            }
                            TypeInner::DefT(_, def_t)
                                if match def_t.deref() {
                                    DefTInner::EnumValueT(ev) => match enum_representation_t(ev)
                                        .deref()
                                    {
                                        TypeInner::DefT(_, inner) => {
                                            matches!(inner.deref(), DefTInner::BigIntGeneralT(_))
                                        }
                                        _ => false,
                                    },
                                    _ => false,
                                } =>
                            {
                                exists_check.enum_bigint_loc = t_loc.dupe();
                            }
                            _ => {}
                        }
                        if exists_check == ExistsCheck::empty() {
                            Ok(cur_checks)
                        } else {
                            let mut result = cur_checks;
                            result.insert(loc.dupe(), exists_check);
                            Ok(result)
                        }
                    }
                }
            }

            let mut result: ALocMap<ExistsCheck> = ALocMap::new();
            for (loc, tset) in checks.iter() {
                for t in tset.iter() {
                    result =
                        make_checks(cx, &mut HashSet::new(), &mut HashSet::new(), result, loc, t)?;
                }
            }
            result
        } else {
            ALocMap::new()
        }
    };

    let exists_excuses = cx.exists_excuses().clone();
    for (loc, exists_check) in exists_checks.iter() {
        detect_function(cx, &exists_excuses, loc, exists_check);
    }
    Ok(())
}

fn detect_test_prop_misses<'cx>(cx: &mut Context<'cx>) {
    let misses = cx.test_prop_get_never_hit();
    for (prop_name, (reason_prop, obj_t), use_op, suggestion) in misses.iter() {
        flow_js::add_output_non_speculating(
            cx,
            ErrorMessage::EPropNotFoundInLookup(Box::new(EPropNotFoundInLookupData {
                prop_name: prop_name.dupe(),
                prop_loc: reason_prop.loc().dupe(),
                object: flow_js_utils::type_reference_with_reason_for_error(
                    obj_t,
                    reason_of_t(obj_t).dupe(),
                ),
                use_op: use_op.dupe(),
                suggestion: suggestion.dupe(),
            })),
        );
    }
}

enum TruthynessResult {
    ConstCondTruthy {
        constant_condition_kind: ConstantConditionKind,
        reason: Option<Reason>,
    },
    ConstCondFalsy {
        constant_condition_kind: ConstantConditionKind,
        reason: Option<Reason>,
    },
    ConstCondUnknown,
    ConstCondUnconcretized,
}

fn try_eval_concrete_type_truthyness<'cx>(cx: &mut Context<'cx>, t: &Type) -> TruthynessResult {
    match t.deref() {
        TypeInner::OpenT(_)
        | TypeInner::EvalT { .. }
        | TypeInner::TypeAppT(..)
        | TypeInner::GenericT(..)
        | TypeInner::AnnotT(_, _, _)
        | TypeInner::UnionT(_, _) => TruthynessResult::ConstCondUnconcretized,
        TypeInner::DefT(reason, def_t) => match def_t.deref() {
            DefTInner::NumGeneralT(literal) => match literal {
                Literal::Truthy => TruthynessResult::ConstCondTruthy {
                    constant_condition_kind: ConstantConditionKind::ConstCondGeneral,
                    reason: Some(reason.dupe()),
                },
                // might be null if it's from member access due to flow soundness hole
                // or internal flow bugs
                Literal::AnyLiteral => TruthynessResult::ConstCondUnknown,
            },
            DefTInner::StrGeneralT(literal) => match literal {
                Literal::Truthy => TruthynessResult::ConstCondTruthy {
                    constant_condition_kind: ConstantConditionKind::ConstCondGeneral,
                    reason: Some(reason.dupe()),
                },
                // we don't know the exact string literal but we might know the truthyness from refinement
                // might be null if it's from member access due to flow soundness hole
                // or internal flow bugs
                Literal::AnyLiteral => TruthynessResult::ConstCondUnknown,
            },
            DefTInner::BoolGeneralT => TruthynessResult::ConstCondUnknown,
            DefTInner::BigIntGeneralT(literal) => match literal {
                Literal::Truthy => TruthynessResult::ConstCondTruthy {
                    constant_condition_kind: ConstantConditionKind::ConstCondGeneral,
                    reason: Some(reason.dupe()),
                },
                // might be null if it's from member access due to flow soundness hole
                // or internal flow bugs
                Literal::AnyLiteral => TruthynessResult::ConstCondUnknown,
            },
            DefTInner::EmptyT => TruthynessResult::ConstCondUnknown,
            DefTInner::MixedT(_, _) => TruthynessResult::ConstCondUnknown,
            DefTInner::NullT(_) | DefTInner::VoidT(_) => TruthynessResult::ConstCondFalsy {
                constant_condition_kind: ConstantConditionKind::ConstCondGeneral,
                reason: Some(reason.dupe()),
            },
            DefTInner::TsVoidT => TruthynessResult::ConstCondFalsy {
                constant_condition_kind: ConstantConditionKind::TsVoid,
                reason: Some(reason.dupe()),
            },
            DefTInner::SymbolT | DefTInner::UniqueSymbolT(_) => TruthynessResult::ConstCondUnknown,
            DefTInner::FunT(..) => TruthynessResult::ConstCondTruthy {
                constant_condition_kind: ConstantConditionKind::UncalledFunction,
                reason: Some(reason.dupe()),
            },
            DefTInner::ObjT(_) => TruthynessResult::ConstCondUnknown,
            DefTInner::ArrT(_) => TruthynessResult::ConstCondUnknown,
            DefTInner::ClassT(_) => TruthynessResult::ConstCondUnknown,
            DefTInner::InstanceT(instance_t) => {
                let class_id = instance_t.inst.class_id.dupe();
                if flow_js_utils::is_builtin_class_id("Promise", class_id, cx) {
                    TruthynessResult::ConstCondTruthy {
                        constant_condition_kind: ConstantConditionKind::UnawaitedPromise,
                        reason: Some(reason.dupe()),
                    }
                } else {
                    TruthynessResult::ConstCondUnknown
                }
            }
            DefTInner::SingletonStrT { value, .. } => {
                if value.is_empty() {
                    TruthynessResult::ConstCondFalsy {
                        constant_condition_kind: ConstantConditionKind::ConstCondGeneral,
                        reason: Some(reason.dupe()),
                    }
                } else {
                    TruthynessResult::ConstCondUnknown
                }
            }
            DefTInner::NumericStrKeyT(_) => TruthynessResult::ConstCondUnknown,
            DefTInner::SingletonNumT { value, .. } => {
                let NumberLiteral(number_value, _) = value;
                if *number_value == 0.0 {
                    TruthynessResult::ConstCondFalsy {
                        constant_condition_kind: ConstantConditionKind::ConstCondGeneral,
                        reason: Some(reason.dupe()),
                    }
                } else {
                    TruthynessResult::ConstCondUnknown
                }
            }
            DefTInner::SingletonBoolT { value, .. } => {
                if *value {
                    TruthynessResult::ConstCondTruthy {
                        constant_condition_kind: ConstantConditionKind::ConstCondGeneral,
                        reason: Some(reason.dupe()),
                    }
                } else {
                    TruthynessResult::ConstCondFalsy {
                        constant_condition_kind: ConstantConditionKind::ConstCondGeneral,
                        reason: Some(reason.dupe()),
                    }
                }
            }
            DefTInner::SingletonBigIntT { value, .. } => {
                let BigIntLiteral(bigint_value, _) = value;
                match bigint_value {
                    Some(0) => TruthynessResult::ConstCondFalsy {
                        constant_condition_kind: ConstantConditionKind::ConstCondGeneral,
                        reason: Some(reason.dupe()),
                    },
                    _ => TruthynessResult::ConstCondUnknown,
                }
            }
            DefTInner::TypeT(..) => TruthynessResult::ConstCondUnknown,
            DefTInner::PolyT(_) => TruthynessResult::ConstCondUnknown,
            DefTInner::ReactAbstractComponentT(_) => TruthynessResult::ConstCondUnknown,
            DefTInner::RendersT(_, _) => TruthynessResult::ConstCondUnknown,
            DefTInner::EnumValueT(_) => TruthynessResult::ConstCondUnknown,
            DefTInner::EnumObjectT { .. } => TruthynessResult::ConstCondUnknown,
        },
        TypeInner::ThisInstanceT(..) => TruthynessResult::ConstCondUnknown,
        TypeInner::ThisTypeAppT(..) => TruthynessResult::ConstCondUnknown,
        TypeInner::ObjProtoT(_) => TruthynessResult::ConstCondUnknown,
        TypeInner::FunProtoT(_) => TruthynessResult::ConstCondUnknown,
        TypeInner::NullProtoT(_) => TruthynessResult::ConstCondUnknown,
        // A value of an intersection has the type of each member, so a member that is always
        // truthy or always falsy decides, unless another one decides the other way. A TypeScript
        // `void` member decides nothing, as `void` is only checked alone.
        TypeInner::IntersectionT(_, rep) => {
            let mut truthy = None;
            let mut falsy = None;
            for member in rep.members_iter() {
                match try_eval_concrete_type_truthyness(cx, member) {
                    result @ TruthynessResult::ConstCondTruthy { .. } => {
                        truthy.get_or_insert(result);
                    }
                    TruthynessResult::ConstCondFalsy {
                        constant_condition_kind: ConstantConditionKind::TsVoid,
                        ..
                    } => {}
                    result @ TruthynessResult::ConstCondFalsy { .. } => {
                        falsy.get_or_insert(result);
                    }
                    TruthynessResult::ConstCondUnknown
                    | TruthynessResult::ConstCondUnconcretized => {}
                }
            }
            match (truthy, falsy) {
                (Some(result), None) | (None, Some(result)) => result,
                _ => TruthynessResult::ConstCondUnknown,
            }
        }
        TypeInner::KeysT(_, _) => TruthynessResult::ConstCondUnknown,
        TypeInner::TemplateLiteralT { .. } => TruthynessResult::ConstCondUnknown,
        TypeInner::StringMappingT { .. } => TruthynessResult::ConstCondUnknown,
        TypeInner::NominalT { .. } => TruthynessResult::ConstCondUnknown,
        TypeInner::NamespaceT(_) => TruthynessResult::ConstCondUnknown,
        TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_) => TruthynessResult::ConstCondUnknown,
    }
}

fn try_eval_type_truthyness<'cx>(
    cx: &mut Context<'cx>,
    t: &Type,
    nullish_test: bool,
) -> Result<TruthynessResult, JobError> {
    let reason = reason_of_t(t);
    let concrete_types = flow_js_utils::flow_js_result_to_job_error(
        FlowJs::all_possible_concrete_types(cx, reason, t),
    )?;
    // A TypeScript `void` value may be anything, so as in TypeScript only a condition of type
    // `void` alone, tested for truthiness, is an error.
    let results: Vec<_> = concrete_types
        .iter()
        .map(|t| match try_eval_concrete_type_truthyness(cx, t) {
            TruthynessResult::ConstCondFalsy {
                constant_condition_kind: ConstantConditionKind::TsVoid,
                ..
            } if nullish_test || concrete_types.len() > 1 => TruthynessResult::ConstCondUnknown,
            result => result,
        })
        .collect();
    Ok(match results.len() {
        0 => TruthynessResult::ConstCondUnknown,
        1 => results.into_iter().next().unwrap(),
        _ => {
            if results
                .iter()
                .all(|r| matches!(r, TruthynessResult::ConstCondTruthy { .. }))
            {
                // we don't pass on the error kind when there's multiple types
                TruthynessResult::ConstCondTruthy {
                    constant_condition_kind: ConstantConditionKind::ConstCondGeneral,
                    reason: None,
                }
            } else if results
                .iter()
                .all(|r| matches!(r, TruthynessResult::ConstCondFalsy { .. }))
            {
                // we don't pass on the error kind when there's multiple types
                TruthynessResult::ConstCondFalsy {
                    constant_condition_kind: ConstantConditionKind::ConstCondGeneral,
                    reason: None,
                }
            } else {
                TruthynessResult::ConstCondUnknown
            }
        }
    })
}

#[derive(Clone, Dupe)]
enum CheckConditionResult {
    ConditionAllowed,
    ConditionBanned {
        is_truthy: bool,
        show_warning: bool,
        constant_condition_kind: ConstantConditionKind,
        reason: Option<Reason>,
    },
}

fn condition_banned_and_truthy() -> CheckConditionResult {
    CheckConditionResult::ConditionBanned {
        is_truthy: true,
        show_warning: false,
        constant_condition_kind: ConstantConditionKind::ConstCondGeneral,
        reason: None,
    }
}

fn condition_banned_and_falsy() -> CheckConditionResult {
    CheckConditionResult::ConditionBanned {
        is_truthy: false,
        show_warning: false,
        constant_condition_kind: ConstantConditionKind::ConstCondGeneral,
        reason: None,
    }
}

fn condition_allowed() -> CheckConditionResult {
    CheckConditionResult::ConditionAllowed
}

fn use_type_to_check_conditional<'cx>(
    cx: &mut Context<'cx>,
    ttype: &Type,
    nullish_test: bool,
) -> Result<CheckConditionResult, JobError> {
    // We always show warning for errors generated from type inferrence
    Ok(match try_eval_type_truthyness(cx, ttype, nullish_test)? {
        TruthynessResult::ConstCondTruthy {
            constant_condition_kind,
            reason,
        } => CheckConditionResult::ConditionBanned {
            is_truthy: true,
            show_warning: true,
            constant_condition_kind,
            reason,
        },
        TruthynessResult::ConstCondFalsy {
            constant_condition_kind,
            reason,
        } => CheckConditionResult::ConditionBanned {
            is_truthy: false,
            show_warning: true,
            constant_condition_kind,
            reason,
        },
        TruthynessResult::ConstCondUnknown => CheckConditionResult::ConditionAllowed,
        // ConstCondUnconcretized shouldn't happen because we call
        // `all_possible_concrete_types` to concretize all possible types
        TruthynessResult::ConstCondUnconcretized => CheckConditionResult::ConditionAllowed,
    })
}

/// `nullish_test` is whether `e` is tested for nullishness, as the left operand of `??`, rather
/// than for truthiness.
fn check_conditional<'cx>(
    should_report_error: bool,
    nullish_test: bool,
    cx: &mut Context<'cx>,
    e: &ast::expression::Expression<ALoc, (ALoc, Type)>,
    cached_results: &mut ALocMap<CheckConditionResult>,
) -> Result<CheckConditionResult, JobError> {
    let mut should_report_error_ref = should_report_error;
    let (loc, ttype) = e.loc();
    let exp = e.deref();
    if let Some(result) = cached_results.get(loc) {
        return Ok(result.dupe());
    }
    let check_condition_result = match exp {
        ast::expression::ExpressionInner::StringLiteral { inner, .. } => {
            if inner.value.as_str() == "" {
                condition_banned_and_falsy()
            } else {
                condition_banned_and_truthy()
            }
        }
        // true/false is allowed because it's likely intentional
        // and could be useful for debugging / iterating
        ast::expression::ExpressionInner::BooleanLiteral { .. } => condition_allowed(),
        ast::expression::ExpressionInner::NullLiteral { .. } => condition_banned_and_falsy(),
        ast::expression::ExpressionInner::NumberLiteral { inner, .. } => {
            if inner.value != 0.0 && inner.value != 1.0 {
                condition_banned_and_truthy()
            } else {
                condition_allowed()
            }
        }
        ast::expression::ExpressionInner::BigIntLiteral { inner, .. } => match inner.value {
            Some(0) | Some(1) => condition_allowed(),
            _ => condition_banned_and_truthy(),
        },
        ast::expression::ExpressionInner::RegExpLiteral { .. } => condition_banned_and_truthy(),
        ast::expression::ExpressionInner::ModuleRefLiteral { .. } => condition_banned_and_truthy(),
        ast::expression::ExpressionInner::Super { .. } => condition_banned_and_truthy(),
        // we don't check `++` and `--` because their value could change
        ast::expression::ExpressionInner::Update { .. } => condition_allowed(),
        ast::expression::ExpressionInner::Logical { inner, .. } => match inner.operator {
            ast::expression::LogicalOperator::Or | ast::expression::LogicalOperator::And => {
                let left_result = check_conditional(false, false, cx, &inner.left, cached_results)?;
                let right_result =
                    check_conditional(false, false, cx, &inner.right, cached_results)?;
                match (&left_result, &right_result) {
                    (
                        CheckConditionResult::ConditionBanned {
                            is_truthy: left_truthy,
                            show_warning: left_show_warning,
                            constant_condition_kind: left_kind,
                            ..
                        },
                        CheckConditionResult::ConditionBanned {
                            is_truthy: right_truthy,
                            show_warning: right_show_warning,
                            constant_condition_kind: right_kind,
                            ..
                        },
                    ) if left_truthy == right_truthy => CheckConditionResult::ConditionBanned {
                        is_truthy: *left_truthy,
                        show_warning: *left_show_warning || *right_show_warning,
                        constant_condition_kind: if left_kind == right_kind {
                            *left_kind
                        } else {
                            ConstantConditionKind::ConstCondGeneral
                        },
                        reason: None,
                    },
                    _ => condition_allowed(),
                }
            }
            // NullishCoalesce is allowed here because the `lhs` is stored in `conditions`
            // and we will check `lhs` in a separate call of check_conditional, so we don't need to
            // recur to the lhs here.
            ast::expression::LogicalOperator::NullishCoalesce => condition_allowed(),
        },
        ast::expression::ExpressionInner::TypeCast { inner, .. } => {
            should_report_error_ref = false;
            check_conditional(
                should_report_error,
                nullish_test,
                cx,
                &inner.expression,
                cached_results,
            )?
        }
        ast::expression::ExpressionInner::AsConstExpression { inner, .. } => {
            should_report_error_ref = false;
            check_conditional(
                should_report_error,
                nullish_test,
                cx,
                &inner.expression,
                cached_results,
            )?
        }
        ast::expression::ExpressionInner::TSSatisfies { inner, .. } => {
            should_report_error_ref = false;
            check_conditional(
                should_report_error,
                nullish_test,
                cx,
                &inner.expression,
                cached_results,
            )?
        }
        ast::expression::ExpressionInner::Member { .. } => condition_allowed(),
        ast::expression::ExpressionInner::OptionalMember { .. } => condition_allowed(),
        ast::expression::ExpressionInner::Object { .. } => condition_banned_and_truthy(),
        ast::expression::ExpressionInner::Array { .. } => condition_banned_and_truthy(),
        ast::expression::ExpressionInner::New { .. } => condition_banned_and_truthy(),
        ast::expression::ExpressionInner::Conditional { inner, .. } => {
            // we don't need to check or unnest `test` here because they are unnested and checked
            // in `expression` function
            let left_result =
                check_conditional(false, nullish_test, cx, &inner.consequent, cached_results)?;
            let right_result =
                check_conditional(false, nullish_test, cx, &inner.alternate, cached_results)?;
            match (&left_result, &right_result) {
                (
                    CheckConditionResult::ConditionBanned {
                        is_truthy: left_truthy,
                        show_warning: left_show_warning,
                        constant_condition_kind: left_kind,
                        ..
                    },
                    CheckConditionResult::ConditionBanned {
                        is_truthy: right_truthy,
                        show_warning: right_show_warning,
                        constant_condition_kind: right_kind,
                        ..
                    },
                ) if left_truthy == right_truthy => CheckConditionResult::ConditionBanned {
                    is_truthy: *left_truthy,
                    show_warning: *left_show_warning || *right_show_warning,
                    constant_condition_kind: if left_kind == right_kind {
                        *left_kind
                    } else {
                        ConstantConditionKind::ConstCondGeneral
                    },
                    reason: None,
                },
                _ => condition_allowed(),
            }
        }
        ast::expression::ExpressionInner::Sequence { inner, .. } => {
            let last = inner.expressions.last().unwrap();
            should_report_error_ref = false;
            check_conditional(should_report_error, nullish_test, cx, last, cached_results)?
        }
        ast::expression::ExpressionInner::Function { .. } => condition_banned_and_truthy(),
        ast::expression::ExpressionInner::ArrowFunction { .. } => condition_banned_and_truthy(),
        ast::expression::ExpressionInner::TaggedTemplate { .. } => condition_banned_and_truthy(),
        ast::expression::ExpressionInner::TemplateLiteral { .. } => condition_banned_and_truthy(),
        ast::expression::ExpressionInner::JSXElement { .. } => condition_banned_and_truthy(),
        ast::expression::ExpressionInner::JSXFragment { .. } => condition_banned_and_truthy(),
        ast::expression::ExpressionInner::Class { .. } => condition_banned_and_truthy(),
        ast::expression::ExpressionInner::Yield { .. } => condition_banned_and_truthy(),
        ast::expression::ExpressionInner::Import { .. } => condition_banned_and_truthy(),
        ast::expression::ExpressionInner::Unary { inner, .. } => match inner.operator {
            ast::expression::UnaryOperator::Not => {
                let arg_eval_result =
                    check_conditional(false, false, cx, &inner.argument, cached_results)?;
                match arg_eval_result {
                    CheckConditionResult::ConditionBanned {
                        is_truthy,
                        show_warning,
                        constant_condition_kind,
                        reason,
                    } => CheckConditionResult::ConditionBanned {
                        is_truthy: !is_truthy,
                        show_warning,
                        constant_condition_kind,
                        reason,
                    },
                    CheckConditionResult::ConditionAllowed => {
                        CheckConditionResult::ConditionAllowed
                    }
                }
            }
            ast::expression::UnaryOperator::Minus
            | ast::expression::UnaryOperator::Plus
            | ast::expression::UnaryOperator::BitNot
            | ast::expression::UnaryOperator::Typeof => {
                check_conditional(false, false, cx, &inner.argument, cached_results)?
            }
            ast::expression::UnaryOperator::Void => condition_banned_and_falsy(),
            ast::expression::UnaryOperator::Delete | ast::expression::UnaryOperator::Nonnull => {
                use_type_to_check_conditional(cx, ttype, nullish_test)?
            }
            ast::expression::UnaryOperator::Await => condition_allowed(),
        },
        ast::expression::ExpressionInner::Assignment { inner, .. } => {
            match inner.operator {
                // vanilla assignment (e.g. `a='test_str'`) is represented by `None`
                None => {
                    should_report_error_ref = false;
                    check_conditional(
                        should_report_error,
                        nullish_test,
                        cx,
                        &inner.right,
                        cached_results,
                    )?
                }
                // we don't check compound assignment (e.g. `++`, `--`, `+=`, ...)
                // because their value could change
                Some(_) => condition_allowed(),
            }
        }
        ast::expression::ExpressionInner::AsExpression { .. }
        | ast::expression::ExpressionInner::MetaProperty { .. }
        | ast::expression::ExpressionInner::Call { .. }
        | ast::expression::ExpressionInner::OptionalCall { .. }
        | ast::expression::ExpressionInner::Match { .. }
        | ast::expression::ExpressionInner::Binary { .. }
        | ast::expression::ExpressionInner::Identifier { .. }
        | ast::expression::ExpressionInner::Record { .. }
        | ast::expression::ExpressionInner::This { .. } => {
            use_type_to_check_conditional(cx, ttype, nullish_test)?
        }
    };
    if should_report_error_ref {
        cached_results.insert(loc.dupe(), check_condition_result.dupe());
    }
    Ok(check_condition_result)
}

fn detect_constant_conditions<'cx>(cx: &mut Context<'cx>) -> Result<(), JobError> {
    let all_conditions = cx.get_all_conditions();
    let mut all_condition_results: ALocMap<CheckConditionResult> = ALocMap::new();
    for (condition, nullish_test) in all_conditions.iter() {
        check_conditional(
            true,
            *nullish_test,
            cx,
            condition,
            &mut all_condition_results,
        )?;
    }
    let mut banned_conditions: Vec<(ALoc, bool, bool, ConstantConditionKind, Option<Reason>)> =
        Vec::new();
    for (loc, check_condition_result) in all_condition_results.iter() {
        match check_condition_result {
            CheckConditionResult::ConditionAllowed => {}
            CheckConditionResult::ConditionBanned {
                is_truthy,
                show_warning,
                constant_condition_kind,
                reason,
            } => {
                banned_conditions.push((
                    loc.dupe(),
                    *is_truthy,
                    *show_warning,
                    *constant_condition_kind,
                    reason.dupe(),
                ));
            }
        }
    }
    for (loc, is_truthy, show_warning, constant_condition_kind, reason) in banned_conditions {
        let warning = if show_warning {
            ConstantConditionWarning::Likely {
                suggested_loc: reason
                    .as_ref()
                    .and_then(|reason| {
                        let def_loc = reason.loc();
                        (*def_loc != loc && *def_loc != ALoc::none()).then_some(def_loc)
                    })
                    .duped(),
            }
        } else {
            ConstantConditionWarning::Definite
        };
        flow_js_utils::add_output_non_speculating(
            cx,
            ErrorMessage::EConstantCondition(Box::new(EConstantConditionData {
                loc,
                is_truthy,
                warning,
                constant_condition_kind,
            })),
        );
    }
    Ok(())
}

struct StrictComparisonResult {
    left: ErrorTypeReferenceWithLocData<ALoc>,
    right: ErrorTypeReferenceWithLocData<ALoc>,
    primary_loc: ALoc,
    info: StrictComparisonInfo<ALoc, ErrorTypeReferenceWithLocData<ALoc>>,
}

fn check_strict_comparison<'cx>(
    cx: &mut Context<'cx>,
    all_strict_comparisons: &[(
        ALoc,
        (
            ast::expression::Expression<ALoc, (ALoc, Type)>,
            ast::expression::Expression<ALoc, (ALoc, Type)>,
        ),
    )],
) -> Result<Vec<StrictComparisonResult>, JobError> {
    Ok(all_strict_comparisons
        .iter()
        .map(|(loc, (left_ast, right_ast))| {
            let (_, left_t) = left_ast.loc();
            let (_, right_t) = right_ast.loc();
            let l_reason = reason_of_t(left_t);
            let r_reason = reason_of_t(right_t);
            let Ok(left_conc_t) =
                FlowJs::singleton_concrete_type_for_inspection(cx, l_reason, left_t)
            else {
                return Ok(None);
            };
            let Ok(right_conc_t) =
                FlowJs::singleton_concrete_type_for_inspection(cx, r_reason, right_t)
            else {
                return Ok(None);
            };
            // the reason after concretization will contain more information.
            let l_singleton_reason = reason_of_t(&left_conc_t);
            let r_singleton_reason = reason_of_t(&right_conc_t);
            let Ok(left_op_t) = FlowJs::singleton_concrete_type_for_operators_checking(
                cx,
                l_singleton_reason,
                &left_conc_t,
            ) else {
                return Ok(None);
            };
            let Ok(right_op_t) = FlowJs::singleton_concrete_type_for_operators_checking(
                cx,
                r_singleton_reason,
                &right_conc_t,
            ) else {
                return Ok(None);
            };

            fn has_any_type(t: &Type) -> bool {
                fn go(t: &Type, memo: &mut HashMap<usize, bool>) -> bool {
                    match t.deref() {
                        TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_) => true,
                        TypeInner::UnionT(_, rep) => {
                            let ptr = std::ptr::from_ref(t.deref()) as usize;
                            if let Some(&res) = memo.get(&ptr) {
                                return res;
                            }
                            let res = rep.members_iter().any(|m| go(m, memo));
                            memo.insert(ptr, res);
                            res
                        }
                        TypeInner::IntersectionT(_, rep) => {
                            let ptr = std::ptr::from_ref(t.deref()) as usize;
                            if let Some(&res) = memo.get(&ptr) {
                                return res;
                            }
                            let res = rep.members_iter().all(|m| go(m, memo));
                            memo.insert(ptr, res);
                            res
                        }
                        _ => false,
                    }
                }
                match t.deref() {
                    TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_) => true,
                    TypeInner::UnionT(_, rep) => {
                        let mut memo = HashMap::new();
                        rep.members_iter().any(|m| go(m, &mut memo))
                    }
                    TypeInner::IntersectionT(_, _) => go(t, &mut HashMap::new()),
                    _ => false,
                }
            }
            fn has_null_type<'cx>(cx: &mut Context<'cx>, t: &Type) -> Result<bool, JobError> {
                fn go<'cx>(
                    cx: &mut Context<'cx>,
                    t: &Type,
                    memo: &mut HashMap<usize, bool>,
                ) -> Result<bool, JobError> {
                    match t.deref() {
                        TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_) => Ok(true),
                        TypeInner::DefT(_, d) => Ok(matches!(
                            d.deref(),
                            DefTInner::NullT(_)
                                | DefTInner::MixedT(
                                    MixedFlavor::MixedEverything | MixedFlavor::MixedNonVoid,
                                    _,
                                )
                        )),
                        TypeInner::UnionT(_, rep) => {
                            let ptr = std::ptr::from_ref(t.deref()) as usize;
                            if let Some(&res) = memo.get(&ptr) {
                                return Ok(res);
                            }
                            let mut res = false;
                            for member in rep.members_iter() {
                                if go(cx, member, memo)? {
                                    res = true;
                                    break;
                                }
                            }
                            memo.insert(ptr, res);
                            Ok(res)
                        }
                        TypeInner::IntersectionT(_, rep) => {
                            let ptr = std::ptr::from_ref(t.deref()) as usize;
                            if let Some(&res) = memo.get(&ptr) {
                                return Ok(res);
                            }
                            let mut res = true;
                            for member in rep.members_iter() {
                                if !go(cx, member, memo)? {
                                    res = false;
                                    break;
                                }
                            }
                            memo.insert(ptr, res);
                            Ok(res)
                        }
                        TypeInner::NominalT { .. } => {
                            match type_filter::not_null(cx, &FlowJsEnv::entry(), t.dupe())? {
                                type_filter::FilterResult { changed: true, .. } => Ok(true),
                                _ => Ok(false),
                            }
                        }
                        _ => Ok(false),
                    }
                }
                match t.deref() {
                    TypeInner::UnionT(_, rep) => {
                        let mut memo = HashMap::new();
                        for member in rep.members_iter() {
                            if go(cx, member, &mut memo)? {
                                return Ok(true);
                            }
                        }
                        Ok(false)
                    }
                    _ => go(cx, t, &mut HashMap::new()),
                }
            }
            // not_maybe will return emptyT if null or undefined is passed in.
            // emptyT is a subtype of any type, so we don't need to check the AST node
            // of `left` or `right`.
            fn filter_maybe_and_check_is_subtyping<'cx>(
                cx: &mut Context<'cx>,
                left: &Type,
                right: &Type,
            ) -> Result<bool, JobError> {
                let env = &FlowJsEnv::entry();
                let left_filtered = type_filter::not_maybe(cx, env, left.dupe())?.type_;
                let right_filtered = type_filter::not_maybe(cx, env, right.dupe())?.type_;
                let left_expanded = drop_generic(left.dupe());
                let right_expanded = drop_generic(right.dupe());
                let succeeds_1 =
                    FlowJs::speculative_subtyping_succeeds(cx, &right_filtered, &left_expanded)?;
                if succeeds_1 {
                    return Ok(true);
                }
                FlowJs::speculative_subtyping_succeeds(cx, &left_filtered, &right_expanded)
            }
            let banned = |info| StrictComparisonResult {
                left: flow_js_utils::type_reference_with_reason_for_error(left_t, l_reason.dupe()),
                right: flow_js_utils::type_reference_with_reason_for_error(
                    right_t,
                    r_reason.dupe(),
                ),
                primary_loc: loc.dupe(),
                info,
            };
            if has_any_type(&left_op_t) || has_any_type(&right_op_t) {
                return Ok(None);
            }
            Ok(match (left_op_t.deref(), right_op_t.deref()) {
                (TypeInner::DefT(_, d), _)
                    if matches!(d.deref(), DefTInner::VoidT(_) | DefTInner::TsVoidT) =>
                {
                    None
                }
                (_, TypeInner::DefT(_, d))
                    if matches!(d.deref(), DefTInner::VoidT(_) | DefTInner::TsVoidT) =>
                {
                    None
                }
                (TypeInner::DefT(_, d1), TypeInner::DefT(_, d2))
                    if matches!(d1.deref(), DefTInner::EmptyT)
                        && matches!(d2.deref(), DefTInner::EmptyT) =>
                {
                    None
                }
                (TypeInner::DefT(_, d), _) if matches!(d.deref(), DefTInner::EmptyT) => {
                    Some(banned(StrictComparisonInfo::Empty {
                        empty: flow_js_utils::type_reference_with_reason_for_error(
                            &left_conc_t,
                            l_singleton_reason.dupe(),
                        ),
                    }))
                }
                (_, TypeInner::DefT(_, d)) if matches!(d.deref(), DefTInner::EmptyT) => {
                    Some(banned(StrictComparisonInfo::Empty {
                        empty: flow_js_utils::type_reference_with_reason_for_error(
                            &right_conc_t,
                            r_singleton_reason.dupe(),
                        ),
                    }))
                }
                (_, TypeInner::DefT(_, d)) if matches!(d.deref(), DefTInner::NullT(_)) => {
                    if has_null_type(cx, &left_op_t)? {
                        None
                    } else {
                        Some(banned(StrictComparisonInfo::Null {
                            null_loc: r_singleton_reason.loc().dupe(),
                            other: flow_js_utils::type_reference_with_reason_for_error(
                                &left_conc_t,
                                l_singleton_reason.dupe(),
                            ),
                        }))
                    }
                }
                (TypeInner::DefT(_, d), _) if matches!(d.deref(), DefTInner::NullT(_)) => {
                    if has_null_type(cx, &right_op_t)? {
                        None
                    } else {
                        Some(banned(StrictComparisonInfo::Null {
                            null_loc: l_singleton_reason.loc().dupe(),
                            other: flow_js_utils::type_reference_with_reason_for_error(
                                &right_conc_t,
                                r_singleton_reason.dupe(),
                            ),
                        }))
                    }
                }
                _ => {
                    if filter_maybe_and_check_is_subtyping(cx, &left_conc_t, &right_conc_t)? {
                        None
                    } else {
                        Some(banned(StrictComparisonInfo::General {
                            left: flow_js_utils::type_reference_with_reason_for_error(
                                &left_conc_t,
                                l_singleton_reason.dupe(),
                            ),
                            right: flow_js_utils::type_reference_with_reason_for_error(
                                &right_conc_t,
                                r_singleton_reason.dupe(),
                            ),
                        }))
                    }
                }
            })
        })
        .collect::<Result<Vec<_>, JobError>>()?
        .into_iter()
        .flatten()
        .collect())
}

fn detect_invalid_strict_comparison<'cx>(cx: &mut Context<'cx>) -> Result<(), JobError> {
    let all_strict_comparisons = cx.get_all_strict_comparisons();
    let all_strict_comparisons: Vec<_> = all_strict_comparisons.iter().cloned().collect();
    for result in check_strict_comparison(cx, &all_strict_comparisons)? {
        flow_js::add_output_non_speculating(
            cx,
            ErrorMessage::EComparison(Box::new(EComparisonData {
                r1: result.left,
                r2: result.right,
                loc_opt: Some(result.primary_loc),
                strict_comparison_opt: Some(result.info),
            })),
        );
    }
    Ok(())
}

fn detect_unnecessary_optional_chains<'cx>(cx: &mut Context<'cx>) {
    for (loc, lhs_expression) in cx.unnecessary_optional_chains().iter() {
        flow_js::add_output_non_speculating(
            cx,
            ErrorMessage::EUnnecessaryOptionalChain(Box::new((loc.dupe(), lhs_expression.dupe()))),
        );
    }
}

fn detect_unused_promises<'cx>(cx: &mut Context<'cx>) -> Result<(), JobError> {
    // A member of an intersection that concretizes to several types, such as a subclass of
    // `Promise` and its supers, comes back as a union of them. The same kept intersection can
    // appear under many such unions; search it only once per discarded value.
    fn is_promise<'cx>(cx: &mut Context<'cx>, t: &Type, seen: &mut HashSet<usize>) -> bool {
        match t.deref() {
            TypeInner::DefT(_, def_t) if let DefTInner::InstanceT(inst_t) = def_t.deref() => {
                flow_js_utils::is_builtin_class_id("Promise", inst_t.inst.class_id.dupe(), cx)
            }
            TypeInner::IntersectionT(_, rep) => {
                seen.insert(rep.ptr_id()) && rep.members_iter().any(|t| is_promise(cx, t, seen))
            }
            TypeInner::UnionT(_, rep) => rep.members_iter().any(|t| is_promise(cx, t, seen)),
            _ => false,
        }
    }

    for (loc, t, async_) in cx.maybe_unused_promises().iter() {
        let reason = flow_common::reason::mk_reason(None, loc.dupe());
        let concrete_types = flow_js_utils::flow_js_result_to_job_error(
            FlowJs::possible_concrete_types_for_unused_promise_check(cx, &reason, t),
        )?;
        let mut seen = HashSet::new();
        if concrete_types.iter().any(|t| is_promise(cx, t, &mut seen)) {
            flow_js::add_output_non_speculating(
                cx,
                ErrorMessage::EUnusedPromise {
                    loc: loc.dupe(),
                    async_: *async_,
                },
            );
        }
    }
    Ok(())
}

fn enforce_optimize<'cx>(cx: &mut Context<'cx>, loc: &ALoc, t: &Type) -> Result<(), JobError> {
    let reason = flow_common::reason::mk_reason(
        VirtualReasonDesc::RType(FlowSmolStr::new_inline("$Flow$EnforceOptimized")),
        loc.dupe(),
    );
    let internal_t = Type::new(TypeInner::NominalT {
        reason: reason.dupe(),
        nominal_type: Rc::new(NominalType::new(NominalTypeInner {
            nominal_id: nominal::Id::InternalEnforceUnionOptimized,
            underlying_t: nominal::UnderlyingT::FullyOpaque,
            lower_t: None,
            upper_t: None,
            nominal_type_args: Rc::from(Vec::<(
                flow_common::subst_name::SubstName,
                Reason,
                Type,
                Option<Polarity>,
            )>::new()),
        })),
    });
    flow_js::flow_t_non_speculating(cx, unknown_use(), (&internal_t, t))
}

fn check_union_opt<'cx>(cx: &mut Context<'cx>) -> Result<(), JobError> {
    let mut result = Ok(());
    cx.iter_union_opt(|cx, loc, t| {
        if result.is_ok() {
            result = enforce_optimize(cx, loc, t);
        }
    });
    result
}

fn detect_import_export_errors<'cx>(
    cx: &mut Context<'cx>,
    #[cfg_attr(
        not(fbcode_build),
        expect(
            unused_variables,
            reason = "only the fbcode-only package boundary check reads the file signature"
        )
    )]
    file_sig: &FileSig,
    program: &ast::Program<ALoc, ALoc>,
    metadata: &Metadata,
) {
    let var_info = cx.environment().var_info.dupe();
    strict_es6_import_export::detect_errors(cx, &var_info.scopes, program, metadata);
    for msg in module_exports_checker::check_program(&var_info.scopes, program) {
        flow_js_utils::add_output_non_speculating(cx, msg);
    }
    #[cfg(fbcode_build)]
    if cx.package_boundary() && !cx.is_lib_context() {
        detect_package_boundary_imports(cx, file_sig);
    }
}

#[cfg(fbcode_build)]
fn detect_package_boundary_imports<'cx>(cx: &mut Context<'cx>, file_sig: &FileSig) {
    for (specifier, locs) in file_sig.require_loc_map() {
        let provider = match cx.find_require(&specifier) {
            ResolvedRequire::TypedModule(_, file) => file,
            ResolvedRequire::UncheckedModule(loc) => loc.source().map(|file| file.dupe()),
            ResolvedRequire::MissingModule | ResolvedRequire::GlobalLibdefModule(_) => None,
        };
        let Some(provider) = provider else {
            continue;
        };
        let Some(boundary) =
            flow_facebook_package_boundary::crossed_boundary(cx.file().as_str(), provider.as_str())
        else {
            continue;
        };
        for loc in locs {
            flow_js_utils::add_output_non_speculating(
                cx,
                ErrorMessage::EPackageBoundaryImport(Box::new((
                    ALoc::of_loc(loc),
                    FlowSmolStr::new(boundary),
                ))),
            );
        }
    }
}

fn detect_non_voidable_properties<'cx>(cx: &mut Context<'cx>) {
    // This function approximately checks whether VoidT can flow to the provided
    // type without actually creating the flow so as not to disturb type inference.
    fn is_voidable<'cx>(cx: &mut Context<'cx>, seen_ids: &mut TvarSeenSet<i32>, t: &Type) -> bool {
        match t.deref() {
            TypeInner::OpenT(tvar) => {
                let id = tvar.id() as i32;
                // tvar is recursive: conservatively assume it is non-voidable
                if seen_ids.contains(&id) {
                    false
                } else {
                    let t = cx.resolve_tvar(id);
                    seen_ids.with_added(id, |seen_ids| is_voidable(cx, seen_ids, &t))
                }
            }
            // a union is voidable if any of its members are voidable
            TypeInner::UnionT(_, rep) => rep.members_iter().any(|t| is_voidable(cx, seen_ids, t)),
            // an intersection is voidable if all of its members are voidable
            TypeInner::IntersectionT(_, rep) => {
                rep.members_iter().all(|t| is_voidable(cx, seen_ids, t))
            }
            TypeInner::EvalT {
                type_, defer_use_t, ..
            } if matches!(
                defer_use_t.2.deref(),
                Destructor::NormalizeIntersection { .. }
            ) =>
            {
                is_voidable(cx, seen_ids, type_)
            }
            // trivially voidable
            TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_) => true,
            TypeInner::DefT(_, def_t) => matches!(
                def_t.deref(),
                DefTInner::VoidT(_)
                    | DefTInner::TsVoidT
                    | DefTInner::MixedT(
                        MixedFlavor::MixedEverything | MixedFlavor::MixedNonNull,
                        _
                    )
            ),
            // conservatively assume all other types are non-voidable
            _ => false,
        }
    }

    fn check_properties<'cx>(
        cx: &mut Context<'cx>,
        property_map_id: properties::Id,
        errors: &BTreeMap<FlowSmolStr, Vec<property_assignment::Error<ALoc>>>,
    ) {
        let pmap = cx.find_props(property_map_id);
        for (name, errs) in errors.iter() {
            let should_error = match pmap.get(&Name::new(name.dupe())) {
                Some(prop) => match &**prop {
                    PropertyInner::Field(fd) => {
                        !fd.optional && !is_voidable(cx, &mut TvarSeenSet::new(), &fd.type_)
                    }
                    _ => true,
                },
                _ => true,
            };
            if should_error {
                for err in errs {
                    flow_js::add_output_non_speculating(
                        cx,
                        ErrorMessage::EUninitializedInstanceProperty(err.loc.dupe(), err.desc),
                    );
                }
            }
        }
    }

    for check in cx.voidable_checks().clone().iter() {
        check_properties(
            cx,
            check.public_property_map.dupe(),
            &check.errors.public_property_errors,
        );
        check_properties(
            cx,
            check.private_property_map.dupe(),
            &check.errors.private_property_errors,
        );
    }
}

fn check_polarity_fn<'cx>(
    cx: &mut Context<'cx>,
    tast: &ast::Program<ALoc, (ALoc, Type)>,
) -> Result<(), JobError> {
    flow_js_utils::flow_js_result_to_job_error(check_polarity::check_program(cx, tast))
}

fn check_general_post_inference_validations<'cx>(cx: &mut Context<'cx>) -> Result<(), JobError> {
    for (t, use_op, u) in cx.take_post_inference_validation_flows().iter() {
        flow_js::flow_t_non_speculating(cx, use_op.dupe(), (t, u))?
    }
    for f in cx.take_post_inference_validation_callbacks().iter() {
        f(cx)?
    }
    Ok(())
}

fn check_interface_merge_conflicts<'cx>(cx: &mut Context<'cx>) -> Result<(), JobError> {
    for (use_op, tparam_subst_map, bad_t, good_t) in cx.interface_merge_unify_tasks().iter() {
        let bad_t = type_subst::subst(
            cx,
            Some(use_op.dupe()),
            true,
            false,
            type_subst::Purpose::Normal,
            tparam_subst_map,
            bad_t.dupe(),
        );
        flow_js::unify_non_speculating(cx, Some(use_op.dupe()), &bad_t, good_t)?;
    }
    fn keys_equiv<'cx>(cx: &mut Context<'cx>, k1: &Type, k2: &Type) -> Result<bool, JobError> {
        use flow_typing_flow_js::flow_js::FlowJs;

        if let (
            TypeInner::StringMappingT {
                kind: kind1,
                arg: arg1,
                ..
            },
            TypeInner::StringMappingT {
                kind: kind2,
                arg: arg2,
                ..
            },
        ) = (k1.deref(), k2.deref())
        {
            return Ok(kind1 == kind2 && keys_equiv(cx, arg1, arg2)?);
        }
        let any1 = flow_js_utils::is_any_indexer_key(k1, |a, b| {
            FlowJs::speculative_subtyping_succeeds(cx, a, b)
        })?;
        let any2 = flow_js_utils::is_any_indexer_key(k2, |a, b| {
            FlowJs::speculative_subtyping_succeeds(cx, a, b)
        })?;
        if any1 || any2 {
            return Ok(any1 && any2);
        }
        Ok(FlowJs::speculative_subtyping_succeeds(cx, k1, k2)?
            && FlowJs::speculative_subtyping_succeeds(cx, k2, k1)?)
    }
    for group in cx.interface_merge_dict_groups() {
        let mut seen: Vec<(
            ALoc,
            flow_typing_type::type_::type_or_type_desc::TypeOrTypeDescT,
            Type,
            Type,
        )> = Vec::new();
        for (decl_loc, decl_type, tparam_subst_map, dicts) in group {
            let mut new_entries = Vec::new();
            for (k, v) in dicts {
                let k = if tparam_subst_map.is_empty() {
                    k
                } else {
                    type_subst::subst(
                        cx,
                        None,
                        true,
                        false,
                        type_subst::Purpose::Normal,
                        &tparam_subst_map,
                        k,
                    )
                };
                // A declaration contributes the index signatures it keeps: a key keeps its members
                // that are not literal, and its index signature is ignored when none is left.
                let Some(k) = flow_typing_flow_common::dict_key::index_key(
                    Some(&mut *cx),
                    &k,
                    |cx, env, trace, t| {
                        let cx = cx.expect("index_key passes the context it is given");
                        flow_typing_flow_js::indexer_key_kit::key_members(cx, env, trace, t)
                    },
                )?
                else {
                    continue;
                };
                let v = if tparam_subst_map.is_empty() {
                    v
                } else {
                    type_subst::subst(
                        cx,
                        None,
                        true,
                        false,
                        type_subst::Purpose::Normal,
                        &tparam_subst_map,
                        v,
                    )
                };
                let mut matched = false;
                for (prev_loc, prev_decl, prev_k, prev_v) in &seen {
                    if keys_equiv(cx, &k, prev_k)? {
                        let use_op = Context::merged_declaration_use_op(
                            MergedDeclarationConflict::Property,
                            prev_loc.dupe(),
                            prev_decl.clone(),
                            decl_loc.dupe(),
                        );
                        flow_js::unify_non_speculating(cx, Some(use_op), &v, prev_v)?;
                        matched = true;
                        break;
                    }
                }
                if !matched {
                    new_entries.push((decl_loc.dupe(), decl_type.clone(), k, v));
                }
            }
            seen.extend(new_entries);
        }
    }
    Ok(())
}

fn check_react_rules_fn<'cx>(
    cx: &mut Context<'cx>,
    tast: &ast::Program<ALoc, (ALoc, Type)>,
) -> Result<(), JobError> {
    react_rules::check_react_rules(cx, tast)
}

fn check_multiplatform_conformance<'cx>(
    cx: &mut Context<'cx>,
    ast: &ast::Program<ALoc, ALoc>,
    tast: &ast::Program<ALoc, (ALoc, Type)>,
) -> Result<(), JobError> {
    let prog_aloc = &ast.loc;
    let filename = cx.file().dupe();
    let file_options = cx.file_options();
    let file_loc = ALoc::of_loc(Loc {
        source: Some(filename.dupe()),
        start: flow_parser::loc::Position { line: 0, column: 0 },
        end: flow_parser::loc::Position { line: 0, column: 0 },
    });
    match files::relative_interface_mref_of_possibly_platform_specific_file(
        &file_options,
        &filename,
    ) {
        Some(imported_interface_module_name) => {
            let specifier =
                FlowImportSpecifier::userland(FlowSmolStr::new(&imported_interface_module_name));
            match cx.find_require(&specifier) {
                // It's ok if a platform speicific implementation file doesn't have an interface.
                // It just makes the module non-importable without platform extension.
                ResolvedRequire::MissingModule
                | ResolvedRequire::GlobalLibdefModule(_)
                | ResolvedRequire::UncheckedModule(_)
                | ResolvedRequire::TypedModule(_, None) => {}
                ResolvedRequire::TypedModule(interface_module_f, Some(_)) => {
                    let m_result = interface_module_f(cx)?;
                    let is_global_libdef = match &m_result {
                        Ok(m) => m
                            .module_reason
                            .loc()
                            .source()
                            .is_some_and(|f| cx.is_libdef(f)),
                        Err(t) => reason_of_t(t)
                            .loc()
                            .source()
                            .is_some_and(|f| cx.is_libdef(f)),
                    };
                    if is_global_libdef {
                        return Ok(());
                    }
                    let get_exports_t = |cx: &mut Context<'cx>,
                                         is_common_interface_module: bool,
                                         reason: Reason,
                                         m_opt: Option<&ModuleType>|
                     -> Type {
                        match m_opt {
                            Some(m) => {
                                if is_common_interface_module {
                                    if let (Some(avail), Some(mod_avail)) =
                                        (cx.available_platforms(), &m.module_available_platforms)
                                    {
                                        if PlatformSet::no_overlap(avail, mod_avail) {
                                            // If the current module's platform has no overlap with the common interface
                                            // file's platforms, then the common interface file is irrelevant. We give it an
                                            // any type to make conformance check always passing.
                                            return any_t::make(AnySource::Untyped, reason);
                                        }
                                    }
                                }
                                // For conformance test, we only care about the value part
                                let strictness_kind = cx.type_strictness_kind();
                                flow_js_utils::import_module_ns_t_kit::on_module_t(
                                    cx,
                                    is_common_interface_module,
                                    reason.dupe(),
                                    false,
                                    strictness_kind,
                                    m,
                                )
                                .unwrap()
                                .values_type
                            }
                            None => any_t::make(AnySource::Untyped, reason),
                        }
                    };
                    let interface_t = {
                        let reason = flow_common::reason::mk_reason(None, prog_aloc.dupe());
                        get_exports_t(cx, true, reason, m_result.ok().as_ref())
                    };
                    let (self_sig_loc, self_module_type) =
                        module_info_analyzer::analyze_program(cx, tast)?;
                    let self_t = get_exports_t(
                        cx,
                        false,
                        self_module_type.module_reason.dupe(),
                        Some(&self_module_type),
                    );
                    let use_op = UseOp::op(RootUseOp::ConformToCommonInterface(Box::new(
                        ConformToCommonInterfaceData {
                            self_sig_loc,
                            self_module_loc: prog_aloc.dupe(),
                            originate_from_import: false,
                        },
                    )));
                    flow_js::flow_t_non_speculating(cx, use_op, (&self_t, &interface_t))?
                }
            }
        }
        None => {
            match platform_set::platform_specific_implementation_mrefs_of_possibly_interface_file(
                &file_options,
                cx.available_platforms(),
                &filename,
            ) {
                None => {}
                Some((
                    unconditional_extensions,
                    grouped_extensions_with_conditional_extensions,
                )) => {
                    let module_exists = |cx: &mut Context<'cx>, mref: &str| -> bool {
                        match cx
                            .find_require(&FlowImportSpecifier::userland(FlowSmolStr::new(mref)))
                        {
                            ResolvedRequire::TypedModule(_, Some(_))
                            | ResolvedRequire::UncheckedModule(_) => true,
                            ResolvedRequire::TypedModule(_, None)
                            | ResolvedRequire::MissingModule
                            | ResolvedRequire::GlobalLibdefModule(_) => false,
                        }
                    };
                    if !cx.has_explicit_supports_platform()
                        && unconditional_extensions
                            .iter()
                            .all(|m| !module_exists(cx, m))
                        && grouped_extensions_with_conditional_extensions.iter().all(
                            |(grouped, conditional)| {
                                !module_exists(cx, grouped)
                                    && conditional.iter().all(|m| !module_exists(cx, m))
                            },
                        )
                    {
                        // We are fine if no implementation file exist.
                        // The .js.flow file might be declaring a builtin module.
                    } else {
                        for name in &unconditional_extensions {
                            if !module_exists(cx, name) {
                                flow_js_utils::add_output_non_speculating(
                                    cx,
                                    ErrorMessage::EPlatformSpecificImplementationModuleLookupFailed(
                                        Box::new(
                                            EPlatformSpecificImplementationModuleLookupFailedData {
                                                loc: file_loc.dupe(),
                                                name: FlowSmolStr::new(name),
                                            },
                                        ),
                                    ),
                                );
                            }
                        }
                        for (grouped, conditional) in
                            &grouped_extensions_with_conditional_extensions
                        {
                            if !module_exists(cx, grouped) {
                                for name in conditional {
                                    if !module_exists(cx, name) {
                                        flow_js_utils::add_output_non_speculating(
                                            cx,
                                            ErrorMessage::EPlatformSpecificImplementationModuleLookupFailed(Box::new(EPlatformSpecificImplementationModuleLookupFailedData {
                                                loc: file_loc.dupe(), name:  FlowSmolStr::new(name),
                                            }))
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

fn check_spread_prop_keys<'cx>(
    cx: &mut Context<'cx>,
    tast: &ast::Program<ALoc, (ALoc, Type)>,
) -> Result<(), JobError> {
    if !cx.ban_spread_key_props() {
        return Ok(());
    }
    fn find_key_prop<'cx>(
        cx: &mut Context<'cx>,
        seen_tvars: &mut HashSet<i32>,
        seen_composites: &mut HashSet<TypeByPtr>,
        seen_eval: &mut HashSet<eval::Id>,
        spread: &ALoc,
        t: &Type,
    ) -> Result<(), JobError> {
        match t.deref() {
            TypeInner::OpenT(tvar) => {
                let id = tvar.id() as i32;
                if !seen_tvars.insert(id) {
                    return Ok(());
                }
                let t = cx.resolve_tvar(id);
                find_key_prop(cx, seen_tvars, seen_composites, seen_eval, spread, &t)?;
            }
            TypeInner::AnnotT(_, t, _) => {
                find_key_prop(cx, seen_tvars, seen_composites, seen_eval, spread, t)?
            }
            TypeInner::EvalT {
                type_,
                defer_use_t,
                id,
            } => {
                if seen_eval.insert(id.dupe()) {
                    let TypeDestructorTInner(use_op, reason, d) = defer_use_t.deref();
                    let evaluated = flow_js_utils::flow_js_result_to_job_error(
                        flow_js::mk_type_destructor(cx, use_op.dupe(), reason, type_, d, id.dupe()),
                    )?;
                    find_key_prop(
                        cx,
                        seen_tvars,
                        seen_composites,
                        seen_eval,
                        spread,
                        &evaluated,
                    )?;
                }
            }
            TypeInner::UnionT(_, rep) => {
                if !seen_composites.insert(TypeByPtr(t.dupe())) {
                    return Ok(());
                }
                for t in rep.members_iter() {
                    find_key_prop(cx, seen_tvars, seen_composites, seen_eval, spread, t)?;
                }
            }
            TypeInner::IntersectionT(_, rep) => {
                if !seen_composites.insert(TypeByPtr(t.dupe())) {
                    return Ok(());
                }
                for t in rep.members_iter() {
                    find_key_prop(cx, seen_tvars, seen_composites, seen_eval, spread, t)?;
                }
            }
            TypeInner::DefT(r, def_t) => {
                if let DefTInner::ObjT(obj_t) = def_t.deref() {
                    let prop = cx.get_prop(
                        obj_t.props_tmap.dupe(),
                        &Name::new(FlowSmolStr::new_inline("key")),
                    );
                    if let Some(prop) = prop {
                        let loc = property::first_loc(&prop).unwrap_or_else(|| r.loc().dupe());
                        flow_js::add_output_non_speculating(
                            cx,
                            ErrorMessage::EKeySpreadProp(Box::new(EKeySpreadPropData {
                                spread: spread.dupe(),
                                loc,
                            })),
                        );
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
    struct SpreadPropKeyChecker<'a, 'cx> {
        cx: &'a mut Context<'cx>,
    }
    impl<'ast> ast_visitor::AstVisitor<'ast, ALoc, (ALoc, Type), &'ast ALoc, JobError>
        for SpreadPropKeyChecker<'_, '_>
    {
        fn normalize_loc(loc: &'ast ALoc) -> &'ast ALoc {
            loc
        }
        fn normalize_type(type_: &'ast (ALoc, Type)) -> &'ast ALoc {
            &type_.0
        }
        fn jsx_spread_attribute(
            &mut self,
            attr: &'ast ast::jsx::SpreadAttribute<ALoc, (ALoc, Type)>,
        ) -> Result<(), JobError> {
            let (spread, ty) = attr.argument.loc();
            find_key_prop(
                self.cx,
                &mut HashSet::new(),
                &mut HashSet::new(),
                &mut HashSet::new(),
                spread,
                ty,
            )?;
            ast_visitor::jsx_spread_attribute_default(self, attr)
        }
    }
    let mut checker = SpreadPropKeyChecker { cx };
    checker.program(tast)
}

fn check_match_exhaustiveness<'cx>(
    cx: &mut Context<'cx>,
    tast: &ast::Program<ALoc, (ALoc, Type)>,
) -> Result<(), JobError> {
    if !cx.enable_pattern_matching() {
        return Ok(());
    }
    struct MatchExhaustivenessChecker<'a, 'cx> {
        cx: &'a mut Context<'cx>,
    }
    impl<'ast> ast_visitor::AstVisitor<'ast, ALoc, (ALoc, Type), &'ast ALoc, JobError>
        for MatchExhaustivenessChecker<'_, '_>
    {
        fn normalize_loc(loc: &'ast ALoc) -> &'ast ALoc {
            loc
        }
        fn normalize_type(type_: &'ast (ALoc, Type)) -> &'ast ALoc {
            &type_.0
        }
        fn match_<B>(
            &mut self,
            loc: &'ast ALoc,
            m: &'ast ast::match_::Match<ALoc, (ALoc, Type), B>,
            on_case_body: impl FnMut(&mut Self, &'ast B) -> Result<(), JobError>,
        ) -> Result<(), JobError> {
            let match_loc = &m.match_keyword_loc;
            let (_, arg_t) = m.arg.loc();
            let patterns: Vec<_> = m
                .cases
                .iter()
                .map(|case| (case.pattern.clone(), case.guard.is_some()))
                .collect();
            exhaustive::analyze(
                self.cx,
                &|cx, loc| flow_typing_utils::type_env::is_global_var(cx, loc),
                match_loc.dupe(),
                &patterns,
                arg_t,
            )?;
            ast_visitor::match_default(self, loc, m, on_case_body)
        }
    }
    let mut checker = MatchExhaustivenessChecker { cx };
    checker.program(tast)
}

fn emit_refinement_information_as_errors<'cx>(cx: &mut Context<'cx>) {
    fn emit_refined_locations_info<'cx>(cx: &mut Context<'cx>) {
        for (refined_loc, refining_locs) in cx.refined_locations().clone().iter() {
            flow_js_utils::add_output_non_speculating(
                cx,
                ErrorMessage::EDevOnlyRefinedLocInfo(Box::new(EDevOnlyRefinedLocInfoData {
                    refined_loc: refined_loc.dupe(),
                    refining_locs: refining_locs.iter().map(|l| l.dupe()).collect(),
                })),
            );
        }
    }
    fn emit_invalidated_locations_info<'cx>(cx: &mut Context<'cx>) {
        for (read_loc, invalidation_info) in cx.aggressively_invalidated_locations().clone().iter()
        {
            flow_js_utils::add_output_non_speculating(
                cx,
                ErrorMessage::EDevOnlyInvalidatedRefinementInfo(Box::new(
                    EDevOnlyInvalidatedRefinementInfoData {
                        read_loc: read_loc.dupe(),
                        invalidation_info: invalidation_info
                            .iter()
                            .map(|(k, v)| (k.dupe(), *v))
                            .collect(),
                    },
                )),
            );
        }
    }
    if cx.dev_only_refinement_info_as_errors() {
        emit_refined_locations_info(cx);
        emit_invalidated_locations_info(cx);
    }
}

fn check_assert_operator<'cx>(
    cx: &mut Context<'cx>,
    tast: &ast::Program<ALoc, (ALoc, Type)>,
) -> Result<(), JobError> {
    if !cx.assert_operator_enabled() || cx.is_ts_file() {
        return Ok(());
    }
    fn check_specialized_assert_operator<'cx>(
        cx: &mut Context<'cx>,
        op_reason: &Reason,
        expr: &ast::expression::Expression<ALoc, (ALoc, Type)>,
    ) {
        let obj_expression = ExpressionReferenceData {
            loc: expr.loc().0.dupe(),
            kind: flow_js_utils::expression_reference_kind_for_error(expr),
        };
        match expr.deref() {
            ast::expression::ExpressionInner::Member { loc: _, inner }
                if let ast::expression::member::Property::PropertyIdentifier(id) =
                    &inner.property =>
            {
                let (_, obj_t) = inner.object.loc();
                let name = &id.name;
                type_assertions::check_specialized_assert_operator_property(
                    cx,
                    op_reason,
                    &obj_expression,
                    obj_t,
                    name,
                );
            }
            ast::expression::ExpressionInner::OptionalMember { loc: _, inner }
                if let ast::expression::member::Property::PropertyIdentifier(id) =
                    &inner.member.property =>
            {
                let (_, obj_t) = inner.member.object.loc();
                let name = &id.name;
                type_assertions::check_specialized_assert_operator_property(
                    cx,
                    op_reason,
                    &obj_expression,
                    obj_t,
                    name,
                );
            }
            ast::expression::ExpressionInner::Member { loc: _, inner }
                if let ast::expression::member::Property::PropertyExpression(prop_expr) =
                    &inner.property =>
            {
                let (_, obj_t) = inner.object.loc();
                let (_, prop_t) = prop_expr.loc();
                type_assertions::check_specialized_assert_operator_lookup(
                    cx,
                    op_reason,
                    &obj_expression,
                    obj_t,
                    prop_t,
                );
            }
            ast::expression::ExpressionInner::OptionalMember { loc: _, inner }
                if let ast::expression::member::Property::PropertyExpression(prop_expr) =
                    &inner.member.property =>
            {
                let (_, obj_t) = inner.member.object.loc();

                let (_, prop_t) = prop_expr.loc();
                type_assertions::check_specialized_assert_operator_lookup(
                    cx,
                    op_reason,
                    &obj_expression,
                    obj_t,
                    prop_t,
                );
            }
            _ => {
                flow_js_utils::add_output_non_speculating(
                    cx,
                    ErrorMessage::EIllegalAssertOperator(Box::new(EIllegalAssertOperatorData {
                        op_loc: op_reason.loc().dupe(),
                        obj: obj_expression,
                        specialized: true,
                    })),
                );
            }
        }
    }
    fn check_assert_operator_useful<'cx>(
        cx: &mut Context<'cx>,
        op_reason: &Reason,
        expr: &ast::expression::Expression<ALoc, (ALoc, Type)>,
    ) -> Result<(), JobError> {
        let obj_expression = ExpressionReferenceData {
            loc: expr.loc().0.dupe(),
            kind: flow_js_utils::expression_reference_kind_for_error(expr),
        };
        let (_, t) = expr.loc();
        let legal = type_assertions::check_assert_operator_nullable(cx, t)?
            || match expr.deref() {
                ast::expression::ExpressionInner::Member { loc: _, inner } => {
                    let (_, obj_t) = inner.object.loc();
                    type_assertions::check_assert_operator_implicitly_nullable(cx, obj_t)?
                }
                ast::expression::ExpressionInner::OptionalMember { loc: _, inner } => {
                    let (_, obj_t) = inner.member.object.loc();
                    type_assertions::check_assert_operator_implicitly_nullable(cx, obj_t)?
                }
                _ => false,
            };
        if !legal {
            flow_js_utils::add_output_non_speculating(
                cx,
                ErrorMessage::EIllegalAssertOperator(Box::new(EIllegalAssertOperatorData {
                    op_loc: op_reason.loc().dupe(),
                    obj: obj_expression,
                    specialized: false,
                })),
            );
        }
        Ok(())
    }
    fn check<'cx>(
        cx: &mut Context<'cx>,
        op_reason: &Reason,
        expr: &ast::expression::Expression<ALoc, (ALoc, Type)>,
    ) -> Result<(), JobError> {
        check_assert_operator_useful(cx, op_reason, expr)?;
        if cx.assert_operator_specialized() {
            check_specialized_assert_operator(cx, op_reason, expr);
        }
        Ok(())
    }

    struct AssertOperatorChecker<'a, 'cx> {
        cx: &'a mut Context<'cx>,
    }
    impl<'ast> ast_visitor::AstVisitor<'ast, ALoc, (ALoc, Type), &'ast ALoc, JobError>
        for AssertOperatorChecker<'_, '_>
    {
        fn normalize_loc(loc: &'ast ALoc) -> &'ast ALoc {
            loc
        }
        fn normalize_type(type_: &'ast (ALoc, Type)) -> &'ast ALoc {
            &type_.0
        }
        fn expression(
            &mut self,
            expr: &'ast ast::expression::Expression<ALoc, (ALoc, Type)>,
        ) -> Result<(), JobError> {
            match expr.deref() {
                ast::expression::ExpressionInner::Unary { loc, inner }
                    if inner.operator == ast::expression::UnaryOperator::Nonnull =>
                {
                    let op_reason = reason::mk_reason(None, loc.0.dupe());
                    check(self.cx, &op_reason, &inner.argument)?;
                }
                ast::expression::ExpressionInner::OptionalCall { loc: _, inner }
                    if let ast::expression::OptionalCallKind::AssertNonnull { assertion_loc } =
                        &inner.optional =>
                {
                    let target = &inner.call.callee;
                    let op_reason = reason::mk_reason(None, assertion_loc.dupe());
                    check(self.cx, &op_reason, target)?;
                }
                ast::expression::ExpressionInner::OptionalMember { loc: _, inner }
                    if let ast::expression::OptionalMemberKind::AssertNonnull { assertion_loc } =
                        &inner.optional =>
                {
                    let target = &inner.member.object;
                    let op_reason = reason::mk_reason(None, assertion_loc.dupe());
                    check(self.cx, &op_reason, target)?;
                }
                _ => {}
            }
            ast_visitor::expression_default(self, expr)
        }
    }

    let mut checker = AssertOperatorChecker { cx };
    checker.program(tast)?;
    Ok(())
}

fn convert_type_to_type_desc_in_errors<'cx>(
    cx: &mut Context<'cx>,
    file_sig: Arc<FileSig>,
    typed_ast: &ast::Program<ALoc, (ALoc, Type)>,
) {
    const ERROR_NORMALIZATION_MAX_SIZE: usize = 250;

    let errors = cx.errors();
    if errors.is_empty() {
        return;
    }
    let genv = crate::ty_normalizer_flow::mk_genv(
        flow_typing_ty_normalizer::env::Options {
            optimize_types: false,
            max_type_size: Some(ERROR_NORMALIZATION_MAX_SIZE),
            ..flow_typing_ty_normalizer::env::Options::default()
        },
        Some(typed_ast),
        file_sig,
    );
    type TypeOrTypeDesc = type_or_type_desc::TypeOrTypeDescT;
    // Errors from the same failed operation (e.g. every branch of a failed union speculation)
    // reference the same types, so each distinct type is normalized once.
    let mut descs: BTreeMap<Type, type_or_type_desc::ErrorTypeDesc> = BTreeMap::new();
    let mut convert = |tod: TypeOrTypeDesc| -> TypeOrTypeDesc {
        match tod {
            TypeOrTypeDesc::Type(t) => {
                let desc = match descs.get(&t) {
                    Some(desc) => desc.clone(),
                    None => {
                        let desc = flow_typing_ty_normalizer::no_flow::type_to_desc_for_errors(
                            cx, &genv, &t,
                        );
                        descs.insert(t, desc.clone());
                        desc
                    }
                };
                TypeOrTypeDesc::TypeDesc(desc)
            }
            TypeOrTypeDesc::TypeDesc(d) => TypeOrTypeDesc::TypeDesc(d),
        }
    };
    let converted = errors.map(|err| FlowError::convert_type_to_type_desc(&mut convert, err));
    cx.reset_errors(converted);
}

pub fn get_lint_severities(
    metadata: &Metadata,
    strict_mode: &StrictModeSettings,
    lint_severities: LintSettings<Severity>,
) -> LintSettings<Severity> {
    if metadata.overridable.strict || metadata.overridable.strict_local {
        strict_mode.fold(lint_severities, |lint_kind, mut settings| {
            settings.set_value(lint_kind, (Severity::Err, None));
            settings
        })
    } else {
        lint_severities
    }
}

// Post-merge errors.
//
// At this point, all dependencies have been merged and the component has been
// linked together. Any constraints should have already been evaluated, which
// means we can complain about things that either haven't happened yet, or
// which require complete knowledge of tvar bounds.

pub fn post_merge_checks<'cx>(
    cx: &mut Context<'cx>,
    file_sig: Arc<FileSig>,
    ast: &ast::Program<ALoc, ALoc>,
    tast: &ast::Program<ALoc, (ALoc, Type)>,
    metadata: &Metadata,
) -> Result<(), JobError> {
    force_lazy_tvars(cx)?;
    check_react_rules_fn(cx, tast)?;
    if !cx.is_lib_context() {
        check_multiplatform_conformance(cx, ast, tast)?;
    }
    check_polarity_fn(cx, tast)?;
    check_general_post_inference_validations(cx)?;
    check_interface_merge_conflicts(cx)?;
    detect_sketchy_null_checks(cx, tast)?;
    detect_non_voidable_properties(cx);
    detect_test_prop_misses(cx);
    detect_unnecessary_optional_chains(cx);
    detect_constant_conditions(cx)?;
    detect_import_export_errors(cx, &file_sig, ast, metadata);
    detect_invalid_strict_comparison(cx)?;
    detect_unused_promises(cx)?;
    check_union_opt(cx)?;
    check_spread_prop_keys(cx, tast)?;
    check_match_exhaustiveness(cx, tast)?;
    check_assert_operator(cx, tast)?;
    emit_refinement_information_as_errors(cx);
    convert_type_to_type_desc_in_errors(cx, file_sig, tast);
    Ok(())
}

fn merge_libs_from_ordered_asts(
    sig_opts: &TypeSigOptions,
    ordered_asts: &[(
        &ast::Program<Loc, Loc>,
        flow_common::type_strictness::TypeStrictnessKind,
    )],
    source_modules: &[BuiltinSourceModule<'_>],
    reexport_edges: &ReexportEdges,
) -> (
    flow_error::ErrorSet,
    compact_table::Table<Loc>,
    flow_type_sig::packed_type_sig::Builtins<Loc>,
) {
    let arenas = bumpalo::Bump::new();
    let (builtin_errors, builtin_locs, builtins) = type_sig_utils::parse_and_pack_builtins(
        sig_opts,
        &arenas,
        ordered_asts,
        source_modules,
        reexport_edges,
    );
    let builtin_errors: Vec<FlowError<ALoc>> = builtin_errors
        .into_iter()
        .filter_map(|err| match err {
            type_sig::Errno::SigError(e) => {
                let e = e.map(&mut (), |_, l| ALoc::of_loc(builtin_locs.get(*l).dupe()));
                let msg = ErrorMessage::ESignatureVerification(e);
                let loc_of_msg = msg.loc_of_msg();
                let source_file = loc_of_msg
                    .as_ref()
                    .and_then(|loc| ALoc::source(loc))
                    .unwrap();
                Some(flow_error::error_of_msg(source_file.dupe(), msg))
            }
            type_sig::Errno::BindingValidationError(e) => {
                let e = e.map(&mut (), |_, l| ALoc::of_loc(builtin_locs.get(*l).dupe()));
                let msg = ErrorMessage::ESignatureBindingValidation(e);
                let loc_of_msg = msg.loc_of_msg();
                let source_file = loc_of_msg
                    .as_ref()
                    .and_then(|loc| ALoc::source(loc))
                    .unwrap();
                Some(flow_error::error_of_msg(source_file.dupe(), msg))
            }
            type_sig::Errno::CheckError => None,
        })
        .collect();
    let builtin_error_set = flow_error::ErrorSet::from_iter(builtin_errors);
    (builtin_error_set, builtin_locs, builtins)
}

pub fn merge_lib_files(
    sig_opts: &TypeSigOptions,
    all_unordered_libs: Arc<BTreeSet<FlowSmolStr>>,
    ordered_asts: &[(
        flow_common::type_strictness::TypeStrictnessKind,
        Arc<ast::Program<Loc, Loc>>,
    )],
    source_modules: &[BuiltinSourceModule<'_>],
    reexport_edges: &ReexportEdges,
) -> (flow_error::ErrorSet, MasterContext) {
    let global_libdefs: Arc<BTreeSet<FileKey>> = Arc::new(
        ordered_asts
            .iter()
            .filter_map(|(_, ast)| ast.loc.source.dupe())
            .collect(),
    );
    let builtin_leader_file_key = ordered_asts
        .first()
        .and_then(|(_, ast)| ast.loc.source.dupe())
        .or_else(|| {
            source_modules
                .first()
                .and_then(|source_module| source_module.ast.loc.source.dupe())
        });
    let ordered_asts: Vec<_> = ordered_asts
        .iter()
        .map(|(strictness_kind, ast)| (ast.as_ref(), *strictness_kind))
        .collect();
    let (builtin_errors, builtin_locs, builtins) =
        merge_libs_from_ordered_asts(sig_opts, &ordered_asts, source_modules, reexport_edges);
    match builtin_leader_file_key {
        None => (builtin_errors, MasterContext::empty()),
        Some(builtin_leader_file_key) => (
            builtin_errors,
            MasterContext::NonEmptyMasterContext {
                builtin_leader_file_key,
                all_unordered_libs,
                global_libdefs,
                builtins: BuiltinsGroup {
                    builtin_locs: Arc::new(builtin_locs),
                    builtins: Arc::new(builtins),
                },
                augmentation_index: Arc::default(),
            },
        ),
    }
}

/// Merges the builtins into a context of `arena`. Contexts made with the returned function read
/// the builtins from that context without copying, so `arena` (or, if shared, its builtins
/// component) must come after the reading context in `ContextStore`.
pub fn mk_builtins(
    metadata: &Metadata,
    master_cx: &MasterContext,
    arena: &mut ContextArena,
    source_resolver: Option<type_sig_merge::BuiltinSourceRequireResolver>,
) -> MkBuiltins {
    match master_cx {
        MasterContext::EmptyMasterContext { .. } => {
            Rc::new(|_cx: &mut Context<'_>| Builtins::empty())
        }
        MasterContext::NonEmptyMasterContext {
            builtin_leader_file_key,
            all_unordered_libs,
            global_libdefs: _,
            builtins,
            augmentation_index,
        } => {
            let has_source_resolver = source_resolver.is_some();
            let (file_id, values, types, modules, umd_values, augmented_modules) =
                type_sig_merge::merge_builtins(
                    arena,
                    builtin_leader_file_key.dupe(),
                    builtins.builtin_locs.dupe(),
                    builtins.builtins.dupe(),
                );
            let values: FlowOrdMap<_, _> = values.into_iter().collect();
            let types: FlowOrdMap<_, _> = types.into_iter().collect();
            let modules: FlowOrdMap<_, _> = modules.into_iter().collect();
            let wildcard_modules = Rc::new(collect_wildcard_patterns(
                modules.iter().map(|(k, v)| (k.dupe(), v.clone())),
            ));
            let umd_values: FlowOrdMap<_, _> = umd_values.into_iter().collect();
            let augmented_modules: FlowOrdMap<_, _> = augmented_modules.into_iter().collect();
            let augmentation_index = augmentation_index.dupe();
            let global_type_names = type_sig_merge::builtin_type_names(&builtins.builtins);
            let (augmented_module_type_names, global_module_type_names) =
                type_sig_merge::builtin_module_type_names(&builtins.builtins);
            let namespace_members = Rc::new(type_sig_merge::builtin_namespace_members(
                &builtins.builtin_locs,
                &builtins.builtins,
            ));
            let source_cx = {
                let values = values.dupe();
                let types = types.dupe();
                let global_type_names = global_type_names.dupe();
                let modules = modules.dupe();
                let wildcard_modules = wildcard_modules.dupe();
                let umd_values = umd_values.dupe();
                let augmented_modules = augmented_modules.dupe();
                let augmented_module_type_names = augmented_module_type_names.dupe();
                let global_module_type_names = global_module_type_names.dupe();
                let augmentation_index = augmentation_index.dupe();
                let ccx = if has_source_resolver {
                    arena.dependency_component()
                } else {
                    arena.add_component()
                };
                arena.add_context(
                    ccx,
                    {
                        let mut m = metadata.clone();
                        m.overridable.checked = false;
                        m
                    },
                    builtin_leader_file_key.dupe(),
                    all_unordered_libs.dupe(),
                    {
                        let builtin_leader_file_key = builtin_leader_file_key.dupe();
                        Rc::new(LazyCell::new(Box::new(move || {
                            Rc::new(ALocTable::empty(builtin_leader_file_key))
                        })
                            as Box<dyn FnOnce() -> Rc<ALocTable>>))
                    },
                    Rc::new(|_cx: &mut Context<'_>, _: &FlowImportSpecifier| {
                        ResolvedRequire::MissingModule
                    }),
                    Rc::new(move |_cx: &mut Context<'_>| {
                        Builtins::of_name_map_with_readers(
                            Rc::new(|cx: &mut Context<'_>, lazy_val: &LazyVal<Cx>| {
                                lazy_val.get_forced(cx).clone()
                            }),
                            Rc::new(|cx: &mut Context<'_>, lazy_module: &LazyModule<Cx>| {
                                type_sig_merge::force_builtin_module(cx, lazy_module)
                            }),
                            values.dupe(),
                            types.dupe(),
                            global_type_names.dupe(),
                            modules.dupe(),
                            wildcard_modules.dupe(),
                            umd_values.dupe(),
                            Rc::default(),
                            augmented_modules.dupe(),
                            augmented_module_type_names.dupe(),
                            global_module_type_names.dupe(),
                            augmentation_index.dupe(),
                        )
                    }),
                    flow_utils_concurrency::check_budget::CheckBudget::new(None),
                )
            };
            let mk_builtins_fn: MkBuiltins = Rc::new(move |_dst_cx: &mut Context<'_>| {
                Builtins::of_name_map_with_readers(
                    Rc::new(move |dst_cx: &mut Context<'_>, lazy_val: &LazyVal<Cx>| {
                        lazy_val
                            .get_forced(&mut dst_cx.switch_to(source_cx))
                            .clone()
                    }),
                    Rc::new(
                        move |dst_cx: &mut Context<'_>, lazy_module: &LazyModule<Cx>| {
                            let mut src_cx = dst_cx.switch_to(source_cx);
                            type_sig_merge::force_builtin_module(&mut src_cx, lazy_module)
                        },
                    ),
                    values.dupe(),
                    types.dupe(),
                    global_type_names.dupe(),
                    modules.dupe(),
                    wildcard_modules.dupe(),
                    umd_values.dupe(),
                    namespace_members.dupe(),
                    augmented_modules.dupe(),
                    augmented_module_type_names.dupe(),
                    global_module_type_names.dupe(),
                    augmentation_index.dupe(),
                )
            });
            if let Some(source_resolver) = source_resolver {
                type_sig_merge::attach_builtin_source_requires(
                    arena,
                    file_id,
                    &builtins.builtins,
                    &mk_builtins_fn,
                    source_resolver,
                );
            }
            mk_builtins_fn
        }
    }
}
