/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Port of `insert_type_utils_tests.rs`

use std::sync::Arc;

use flow_aloc::ALoc;
use flow_common_ty::ty::AnyKind;
use flow_common_ty::ty::BotKind;
use flow_common_ty::ty::Ty;
use flow_parser::loc::Loc;
use flow_parser::loc_sig::LocSig;

use crate::insert_type;
use crate::insert_type_utils::StylizeTyMapper;

fn stylize(t: Arc<Ty<ALoc>>) -> Arc<Ty<ALoc>> {
    use flow_common_ty::ty::TyEndoTy;
    let mut mapper = StylizeTyMapper::new();
    mapper.on_t(&Loc::default(), t)
}

#[test]
fn stylize_union_number_with_number_literal() {
    let t_in = Arc::new(Ty::Union(
        false,
        Arc::new(Ty::Num),
        Arc::new(Ty::NumLit("1".into())),
        Arc::from([]),
    ));
    let t_exp = Arc::new(Ty::Num);
    assert_eq!(t_exp, stylize(t_in));
}

#[test]
fn stylize_union_string_with_string_literal() {
    let t_in = Arc::new(Ty::Union(
        false,
        Arc::new(Ty::StrLit("foo".into())),
        Arc::new(Ty::Str),
        Arc::from([]),
    ));
    let t_exp = Arc::new(Ty::Str);
    assert_eq!(t_exp, stylize(t_in));
}

#[test]
fn stylize_union_true_and_false() {
    let t_in = Arc::new(Ty::Union(
        false,
        Arc::new(Ty::BoolLit(true)),
        Arc::new(Ty::BoolLit(false)),
        Arc::from([]),
    ));
    let t_exp = Arc::new(Ty::Bool);
    assert_eq!(t_exp, stylize(t_in));
}

#[test]
fn stylize_union_true_and_bool() {
    let t_in = Arc::new(Ty::Union(
        false,
        Arc::new(Ty::BoolLit(true)),
        Arc::new(Ty::Bool),
        Arc::from([]),
    ));
    let t_exp = Arc::new(Ty::Bool);
    assert_eq!(t_exp, stylize(t_in));
}

#[test]
fn stylize_union_string_number_literals() {
    let t_in = Arc::new(Ty::Union(
        false,
        Arc::new(Ty::Str),
        Arc::new(Ty::NumLit("1".into())),
        Arc::from([Arc::new(Ty::NumLit("2".into()))]),
    ));
    let t_exp = Arc::new(Ty::Union(
        false,
        Arc::new(Ty::NumLit("1".into())),
        Arc::new(Ty::NumLit("2".into())),
        Arc::from([Arc::new(Ty::Str)]),
    ));
    assert_eq!(t_exp, stylize(t_in));
}

#[test]
fn sort_types_numeric_literals() {
    let t_in = Arc::new(Ty::Union(
        false,
        Arc::new(Ty::NumLit("5".into())),
        Arc::new(Ty::NumLit("11".into())),
        Arc::from([
            Arc::new(Ty::NumLit("1".into())),
            Arc::new(Ty::NumLit("2".into())),
        ]),
    ));
    let t_exp = Arc::new(Ty::Union(
        false,
        Arc::new(Ty::NumLit("1".into())),
        Arc::new(Ty::NumLit("2".into())),
        Arc::from([
            Arc::new(Ty::NumLit("5".into())),
            Arc::new(Ty::NumLit("11".into())),
        ]),
    ));
    assert_eq!(t_exp, insert_type::simplify(t_in));
}

#[test]
fn sort_types_top_any() {
    let t_in = Arc::new(Ty::Union(
        false,
        Arc::new(Ty::Top),
        Arc::new(Ty::Any(AnyKind::Annotated(ALoc::none()))),
        Arc::from([]),
    ));
    let t_exp = Arc::new(Ty::Top);
    assert_eq!(t_exp, insert_type::simplify(t_in));
}

#[test]
fn sort_types_bot_any() {
    let t_in = Arc::new(Ty::Union(
        false,
        Arc::new(Ty::Bot(BotKind::EmptyType)),
        Arc::new(Ty::Any(AnyKind::Annotated(ALoc::none()))),
        Arc::from([]),
    ));
    let t_exp = Arc::new(Ty::Any(AnyKind::Annotated(ALoc::none())));
    assert_eq!(t_exp, insert_type::simplify(t_in));
}

#[test]
fn sort_types_any_first() {
    let t_in = Arc::new(Ty::Union(
        false,
        Arc::new(Ty::Void),
        Arc::new(Ty::Any(AnyKind::Annotated(ALoc::none()))),
        Arc::from([
            Arc::new(Ty::Null),
            Arc::new(Ty::Str),
            Arc::new(Ty::NumLit("5".into())),
            Arc::new(Ty::Bool),
        ]),
    ));
    let t_exp = Arc::new(Ty::Union(
        false,
        Arc::new(Ty::Any(AnyKind::Annotated(ALoc::none()))),
        Arc::new(Ty::Void),
        Arc::from([
            Arc::new(Ty::Null),
            Arc::new(Ty::Bool),
            Arc::new(Ty::NumLit("5".into())),
            Arc::new(Ty::Str),
        ]),
    ));
    assert_eq!(t_exp, insert_type::simplify(t_in));
}

#[test]
fn patch_up_type_ast_fills_function_params_and_indexer_key() {
    use flow_parser::ast::types;
    use flow_parser::loc::Loc;
    use flow_parser::loc_sig::LocSig;

    use crate::insert_type_utils::patch_up_type_ast;

    let num_t = types::Type::new(types::TypeInner::Number {
        loc: Loc::none(),
        comments: None,
    });
    let str_t = types::Type::new(types::TypeInner::String {
        loc: Loc::none(),
        comments: None,
    });
    let fn_t = types::Type::new(types::TypeInner::Function {
        loc: Loc::none(),
        inner: Arc::new(types::Function {
            tparams: None,
            params: types::function::Params {
                loc: Loc::none(),
                this: None,
                params: Arc::from([types::function::Param {
                    loc: Loc::none(),
                    param: types::function::ParamKind::Anonymous(num_t.clone()),
                }]),
                rest: None,
                comments: None,
            },
            return_: types::function::ReturnAnnotation::Available(types::Annotation {
                loc: Loc::none(),
                annotation: str_t.clone(),
            }),
            effect: flow_parser::ast::function::Effect::Arbitrary,
            comments: None,
        }),
    });
    let patched_fn = patch_up_type_ast(&fn_t);
    match &*patched_fn {
        types::TypeInner::Function { inner, .. } => match &inner.params.params[0].param {
            types::function::ParamKind::Labeled { name, .. } => {
                assert_eq!(name.name.as_str(), "_0");
            }
            other => panic!("expected labeled param, got {other:?}"),
        },
        other => panic!("expected function type, got {other:?}"),
    }

    let obj_t = types::Type::new(types::TypeInner::Object {
        loc: Loc::none(),
        inner: Arc::new(types::Object {
            exact: false,
            inexact: false,
            properties: Arc::from([types::object::Property::Indexer(types::object::Indexer {
                loc: Loc::none(),
                id: None,
                key: str_t,
                value: num_t,
                static_: false,
                variance: None,
                optional: false,
                comments: None,
            })]),
            separator: None,
            comments: None,
        }),
    });
    let patched_obj = patch_up_type_ast(&obj_t);
    match &*patched_obj {
        types::TypeInner::Object { inner, .. } => match &inner.properties[0] {
            types::object::Property::Indexer(indexer) => {
                assert_eq!(indexer.id.as_ref().map(|id| id.name.as_str()), Some("key"));
            }
            other => panic!("expected indexer property, got {other:?}"),
        },
        other => panic!("expected object type, got {other:?}"),
    }
}
