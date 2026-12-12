/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::ops::Deref;
use std::sync::Arc;

use dupe::Dupe;
use flow_aloc::ALoc;
use flow_analysis::bindings;
use flow_analysis::scope_api;
use flow_common::for_tool_options::ForToolLayout;
use flow_common::reason::Name;
use flow_common::reason::VirtualReasonDesc;
use flow_common_ty::ty::ALocElt;
use flow_common_ty::ty::Alias;
use flow_common_ty::ty::AliasKind;
use flow_common_ty::ty::Binder;
use flow_common_ty::ty::BinderKind;
use flow_common_ty::ty::Decl;
use flow_common_ty::ty::DeclModuleDeclData;
use flow_common_ty::ty::Elt;
use flow_common_ty::ty::FunT;
use flow_common_ty::ty::ImportProvenance;
use flow_common_ty::ty::ImportSpecifier;
use flow_common_ty::ty::Instantiation;
use flow_common_ty::ty::NamedProp;
use flow_common_ty::ty::ObjKind;
use flow_common_ty::ty::Prop;
use flow_common_ty::ty::Ty;
use flow_common_ty::ty::TypeAtPosResult;
use flow_common_ty::ty::TypeParameterContext;
use flow_common_ty::ty::head_symbol_of_decl;
use flow_common_ty::ty::symbols_of_elt;
use flow_common_ty::ty::symbols_of_elt_without_decl_head;
use flow_common_ty::ty_symbol::ImportMode;
use flow_common_ty::ty_symbol::Provenance;
use flow_common_ty::ty_symbol::Symbol;
use flow_data_structure_wrapper::smol_str::FlowSmolStr;
use flow_parser::ast;
use flow_parser::loc::Loc;
use flow_parser_utils::file_sig::FileSig;
use flow_parser_utils::file_sig::Require;
use flow_typing_context::Context;
use flow_typing_debug;
use flow_typing_flow_common::flow_js_utils::FlowJsException;
use flow_typing_flow_js::flow_js;
use flow_typing_flow_js::flow_js::FlowJs;
use flow_typing_ty_normalizer::env::EvaluateTypeDestructorsMode;
use flow_typing_ty_normalizer::env::Options;
use flow_typing_ty_normalizer::normalizer::Error;
use flow_typing_type::type_::AnySource;
use flow_typing_type::type_::DefT;
use flow_typing_type::type_::DefTInner;
use flow_typing_type::type_::Destructor;
use flow_typing_type::type_::PolyTData;
use flow_typing_type::type_::PropertyInner;
use flow_typing_type::type_::Type;
use flow_typing_type::type_::TypeDestructorTInner;
use flow_typing_type::type_::TypeInner;
use flow_typing_type::type_::constraint::Constraints;
use flow_typing_type::type_::eval;
use flow_typing_type::type_::poly;
use flow_typing_type::type_util;
use flow_typing_utils::convert_types;
use flow_typing_utils::type_env;
use flow_typing_utils::typed_ast_utils;
use flow_utils_concurrency::job_error::JobError;
use serde_json::Value as Json;
use serde_json::json;

use crate::ty_normalizer_flow;
use crate::typed_ast_finder;
use crate::typed_ast_finder::type_at_pos::Framing;
use crate::typed_ast_finder::type_at_pos::TargetKind;
use crate::typed_ast_finder::type_at_pos::TypeAtPosResult as FinderResult;

pub enum QueryResult<A> {
    FailureNoMatch,
    FailureUnparseable(Loc, Type, String),
    Success(Loc, A),
}
fn concretize_loc_pairs<T>(pair_list: Vec<(ALoc, T)>) -> Vec<(Loc, T)> {
    pair_list
        .into_iter()
        .map(|(loc, x)| (loc.to_loc_exn().dupe(), x))
        .collect()
}

fn sort_loc_pairs<T>(mut pair_list: Vec<(Loc, T)>) -> Vec<(Loc, T)> {
    pair_list.sort_by(|(a, _), (b, _)| a.cmp(b));
    pair_list
}

fn result_of_normalizer_error<A>(loc: Loc, t: Type, err: Error) -> QueryResult<A> {
    let msg = err.to_string();
    QueryResult::FailureUnparseable(loc, t, msg)
}

/// Matches the depth member extraction uses elsewhere (autocomplete).
const MAX_DEPTH_OF_MEMBER_LOOKUP: u32 = 40;

/// The declaration form of a binding, for the kinds whose hover reads better as a
/// declaration than as a bare type. Kinds that already print a head of their own
/// (`class A`, `type X = …`) and kinds that need more than a name and a type
/// (imports, which name a declaration in another module) are left unframed.
pub fn binder_kind_of_binding_kind(kind: bindings::Kind) -> Option<BinderKind> {
    match kind {
        bindings::Kind::Var | bindings::Kind::DeclaredVar => Some(BinderKind::Var),
        bindings::Kind::Let | bindings::Kind::DeclaredLet => Some(BinderKind::Let),
        bindings::Kind::Const | bindings::Kind::DeclaredConst => Some(BinderKind::Const),
        bindings::Kind::Function | bindings::Kind::DeclaredFunction => Some(BinderKind::Function),
        bindings::Kind::Parameter
        | bindings::Kind::FunctionTypeParameter
        | bindings::Kind::CatchParameter
        | bindings::Kind::ComponentParameter => Some(BinderKind::Parameter),
        bindings::Kind::TypeParam => Some(BinderKind::TypeParameter),
        bindings::Kind::ThisAnnot
        | bindings::Kind::Type { .. }
        | bindings::Kind::Interface { .. }
        | bindings::Kind::Enum
        | bindings::Kind::Class
        | bindings::Kind::DeclaredClass
        | bindings::Kind::DeclaredNamespace
        | bindings::Kind::Import { .. }
        | bindings::Kind::TsImport
        | bindings::Kind::Internal
        | bindings::Kind::Component
        | bindings::Kind::Record => None,
    }
}

/// True for the binding kinds that name something declared in another module, so
/// that a use of an imported name is framed as an alias for it.
fn is_imported_binding_kind(kind: bindings::Kind) -> bool {
    match kind {
        bindings::Kind::Import { .. } | bindings::Kind::TsImport => true,
        bindings::Kind::Type { imported, .. } | bindings::Kind::Interface { imported, .. } => {
            imported
        }
        bindings::Kind::Var
        | bindings::Kind::DeclaredVar
        | bindings::Kind::Let
        | bindings::Kind::DeclaredLet
        | bindings::Kind::Const
        | bindings::Kind::DeclaredConst
        | bindings::Kind::Function
        | bindings::Kind::DeclaredFunction
        | bindings::Kind::Parameter
        | bindings::Kind::FunctionTypeParameter
        | bindings::Kind::CatchParameter
        | bindings::Kind::ComponentParameter
        | bindings::Kind::ThisAnnot
        | bindings::Kind::TypeParam
        | bindings::Kind::Enum
        | bindings::Kind::Class
        | bindings::Kind::DeclaredClass
        | bindings::Kind::DeclaredNamespace
        | bindings::Kind::Internal
        | bindings::Kind::Component
        | bindings::Kind::Record => false,
    }
}

/// What a hover prints ahead of the type: a declaration head, and the `(alias)`
/// marker with the statement that introduced the alias. The two are independent —
/// an imported class has an alias but no binder of its own, an exported local
/// `const` has both.
#[derive(Default)]
struct Framed {
    binder: Option<Binder>,
    alias: Option<Alias>,
}

/// How many signatures a binding has beyond the one hover is about to print.
///
/// Flow spells an overload as a name declared more than once, so the extra
/// declaration sites the binding records are the extra signatures. Only
/// functions overload; any other kind with repeated declarations is a redeclared
/// name, which is a different thing and gets no count.
fn overloads_of_def<L>(kind: BinderKind, def: &scope_api::Def<L>) -> u32 {
    match kind {
        BinderKind::Function => (def.locs.len() - 1) as u32,
        _ => 0,
    }
}

fn import_provenance(file_sig: &FileSig, local_name: &FlowSmolStr) -> Option<ImportProvenance> {
    file_sig.requires().iter().find_map(|require| {
        let Require::Import {
            source,
            named,
            ns,
            types,
            typesof,
            typesof_ns,
            type_ns,
            ..
        } = require
        else {
            return None;
        };
        let named = [
            (ImportMode::ValueMode, named),
            (ImportMode::TypeMode, types),
            (ImportMode::TypeofMode, typesof),
        ]
        .into_iter()
        .find_map(|(mode, imports)| {
            imports.iter().find_map(|(remote_name, locals)| {
                locals.contains_key(local_name).then(|| {
                    let specifier = if remote_name.as_str() == "default" {
                        ImportSpecifier::Default
                    } else {
                        ImportSpecifier::Named {
                            remote_name: remote_name.dupe(),
                        }
                    };
                    (mode, specifier)
                })
            })
        });
        let namespace = [
            (ImportMode::ValueMode, ns),
            (ImportMode::TypeMode, type_ns),
            (ImportMode::TypeofMode, typesof_ns),
        ]
        .into_iter()
        .find_map(|(mode, namespace)| {
            namespace
                .as_ref()
                .is_some_and(|namespace| &namespace.1 == local_name)
                .then_some((mode, ImportSpecifier::Namespace))
        });
        named
            .or(namespace)
            .map(|(mode, specifier)| ImportProvenance {
                mode,
                specifier,
                source: source.name().dupe(),
            })
    })
}

fn framed_of_identifier_reference(cx: &mut Context<'_>, file_sig: &FileSig, loc: &ALoc) -> Framed {
    let env = cx.environment();
    let Some(def) = env.var_info.scopes.def_of_use_opt(loc) else {
        return Framed::default();
    };
    let binder = binder_kind_of_binding_kind(def.kind).map(|kind| Binder {
        kind,
        name: def.actual_name.dupe(),
        owner: None,
        type_parameter_context: None,
        overloads: overloads_of_def(kind, def),
        instantiation: None,
    });
    let alias = is_imported_binding_kind(def.kind).then(|| Alias {
        kind: AliasKind::Import,
        name: def.actual_name.dupe(),
        import: import_provenance(file_sig, &def.actual_name),
    });
    Framed { binder, alias }
}

fn is_local_definition_site<F>(
    cx: &mut Context<'_>,
    loc_of_aloc: &F,
    loc: &Loc,
    head_name: Option<&FlowSmolStr>,
) -> bool
where
    F: Fn(&ALoc) -> Loc + ?Sized,
{
    let Some(head_name) = head_name else {
        return false;
    };
    let aloc = ALoc::of_loc(loc.dupe());
    cx.environment()
        .var_info
        .scopes
        .def_of_use_opt(&aloc)
        .is_some_and(|def| {
            !is_imported_binding_kind(def.kind)
                && &def.actual_name == head_name
                && def.locs.iter().any(|def_loc| &loc_of_aloc(def_loc) == loc)
        })
}

/// The `(index)` head name for the first constituent carrying a string-keyed
/// index signature, traversing the same shapes as `named_prop_of_ty`. Only
/// string keys: every caller is a named access, which a number-keyed indexer
/// does not serve. The label is the user-written one (`[k: string]`), falling
/// back to `[string]` when the signature is anonymous.
fn index_head_name_of_ty(ty: &Ty<ALoc>) -> Option<FlowSmolStr> {
    match ty {
        Ty::Obj(obj) => {
            if let ObjKind::IndexedObj(dicts) = &obj.obj_kind
                && let Some(dict) = dicts.iter().find(|d| matches!(&*d.dict_key, Ty::Str))
            {
                let head = match &dict.dict_name {
                    Some(name) => FlowSmolStr::new(format!("[{name}: string]")),
                    None => FlowSmolStr::new("[string]"),
                };
                return Some(head);
            }
            obj.obj_props.iter().find_map(|p| match p {
                Prop::SpreadProp(t) => index_head_name_of_ty(t),
                _ => None,
            })
        }
        Ty::Fun(fun) => index_head_name_of_ty(&fun.fun_static),
        Ty::Union(_, t1, t2, ts) | Ty::Inter(t1, t2, ts) => [t1, t2]
            .into_iter()
            .chain(ts.iter())
            .find_map(|t| index_head_name_of_ty(t)),
        _ => None,
    }
}

/// The first constituent of a union or intersection that has the property is
/// enough, since only the property's kind is read off the result, not its type.
fn named_prop_of_ty<'a>(ty: &'a Ty<ALoc>, name: &Name) -> Option<&'a NamedProp<ALoc>> {
    match ty {
        Ty::Obj(obj) => obj.obj_props.iter().find_map(|p| match p {
            Prop::NamedProp {
                name: prop_name,
                prop,
                ..
            } if prop_name == name => Some(prop),
            Prop::SpreadProp(t) => named_prop_of_ty(t, name),
            _ => None,
        }),
        Ty::Fun(fun) => named_prop_of_ty(&fun.fun_static, name),
        Ty::Union(_, t1, t2, ts) | Ty::Inter(t1, t2, ts) => [t1, t2]
            .into_iter()
            .chain(ts.iter())
            .find_map(|t| named_prop_of_ty(t, name)),
        _ => None,
    }
}

fn name_of_symbol(symbol: &Symbol<ALoc>) -> Option<FlowSmolStr> {
    if symbol.sym_anonymous {
        None
    } else {
        Some(FlowSmolStr::new(symbol.sym_name.as_str()))
    }
}

/// The name to qualify a member binder with: the `A` in `(property) A.p`.
fn owner_of_receiver_ty(ty: &Ty<ALoc>) -> Option<FlowSmolStr> {
    match ty {
        Ty::Generic(generic) => {
            let (symbol, _, _) = generic.as_ref();
            name_of_symbol(symbol)
        }
        Ty::Union(_, t1, t2, ts) => [t1, t2]
            .into_iter()
            .chain(ts.iter())
            .filter(|t| !matches!(t.as_ref(), Ty::Null | Ty::Void | Ty::Undefined | Ty::TsVoid))
            .map(|t| owner_of_receiver_ty(t))
            .reduce(|a, b| if a == b { a } else { None })
            .flatten(),
        _ => None,
    }
}

/// The receiver's qualifying name, and whether the receiver is an enum.
fn owner_of_receiver_elt(elt: &Elt<ALoc>) -> (Option<FlowSmolStr>, bool) {
    match elt {
        Elt::Type(ty) => (owner_of_receiver_ty(ty), false),
        Elt::Decl(decl) => match decl {
            Decl::ClassDecl(data) => (name_of_symbol(&data.0), false),
            Decl::InterfaceDecl(data) => (name_of_symbol(&data.0), false),
            Decl::RecordDecl(data) => (name_of_symbol(&data.0), false),
            Decl::EnumDecl(data) => (name_of_symbol(&data.name), true),
            Decl::NamespaceDecl(data) => (data.name.as_ref().and_then(name_of_symbol), false),
            Decl::VariableDecl(_)
            | Decl::TypeAliasDecl(_)
            | Decl::NominalComponentDecl(_)
            | Decl::ModuleDecl(_) => (None, false),
        },
    }
}

/// The declaration a `o.p` access refers to, so that hovering it prints
/// `(property) A.p: T` or `(method) A.m(): T`. The object's type has to be expanded
/// to tell which, since the property's own type looks the same either way.
fn binder_of_member_reference(
    cx: &mut Context<'_>,
    file_sig: Arc<FileSig>,
    typed_ast_opt: Option<&ast::Program<ALoc, (ALoc, Type)>>,
    object_type: &Type,
    name: &FlowSmolStr,
) -> Option<Binder> {
    let prop_name = Name::new(name.dupe());
    // A receiver like `super` can still be an open type variable after
    // checking, which member expansion sees opaquely. Resolve settled
    // constraints first, falling back to the type as found.
    let resolved = cx.find_resolved(object_type);
    let object_type = &resolved;
    // A `super` (or `this`) receiver resolves to a type application over its
    // class, which member expansion otherwise reads as the class object.
    // Force the instance view so instance members resolve.
    let force_instance = matches!(&**object_type, TypeInner::ThisTypeAppT(_));
    // Expanding members flows types, which can raise errors. Server state persists
    // across IDE requests, so they are rolled back rather than left behind.
    let (expanded, object_ty) = cx.run_and_rolled_back_cache(|cx| {
        let errors = cx.errors();
        let options = Options {
            expand_internal_types: true,
            expand_enum_members: false,
            evaluate_type_destructors: EvaluateTypeDestructorsMode::EvaluateNone,
            optimize_types: false,
            omit_targ_defaults_option: false,
            merge_bot_and_any_kinds: true,
            verbose_normalizer: false,
            max_depth: Some(MAX_DEPTH_OF_MEMBER_LOOKUP),
            max_type_size: None,
            toplevel_is_type_identifier_reference: false,
        };
        let genv = ty_normalizer_flow::mk_genv(options.clone(), typed_ast_opt, file_sig.dupe());
        let expanded = ty_normalizer_flow::expand_members(
            force_instance,
            Some(vec![prop_name.dupe()]),
            cx,
            &genv,
            object_type,
        );
        let owner_genv = ty_normalizer_flow::mk_genv(
            Options {
                evaluate_type_destructors: EvaluateTypeDestructorsMode::EvaluateForHover,
                ..options
            },
            typed_ast_opt,
            file_sig,
        );
        let object_ty = ty_normalizer_flow::from_type(cx, &owner_genv, object_type);
        cx.reset_errors(errors);
        (expanded, object_ty)
    });
    let expanded = expanded.ok()?;
    let named_prop = named_prop_of_ty(&expanded, &prop_name);
    if named_prop.is_none()
        && let Some(name) = index_head_name_of_ty(&expanded)
    {
        // A named access that hits an index signature has no declared
        // member; frame the index signature itself.
        return Some(Binder {
            kind: BinderKind::Index,
            name,
            owner: None,
            type_parameter_context: None,
            overloads: 0,
            instantiation: None,
        });
    }
    let named_prop = named_prop?;
    let (owner, receiver_is_enum) = match &object_ty {
        Ok(elt) => owner_of_receiver_elt(elt),
        Err(_) => (None, false),
    };
    let kind = match named_prop {
        // An enum's own methods (`cast`, `members`, …) share the object its members
        // are expanded into, so being a field is what separates the two.
        NamedProp::Field { .. } if receiver_is_enum => BinderKind::EnumMember,
        NamedProp::Field { .. } => BinderKind::Property,
        NamedProp::Method { .. } => BinderKind::Method,
        NamedProp::Get(_) => BinderKind::Getter,
        NamedProp::Set(_) => BinderKind::Setter,
    };
    Some(Binder {
        kind,
        name: name.dupe(),
        owner,
        type_parameter_context: None,
        // `NamedProp::Method` holds one signature, so by the time a member has
        // been looked up an overloaded method is indistinguishable from a plain
        // one and there is nothing left to count.
        overloads: 0,
        instantiation: None,
    })
}

/// The constructor of a polymorphic class as declared, generalized over the
/// class's type parameters: `constructor Box<T>(x: T): void`. None for a class
/// that inherits its constructor, and for a polymorphic type that is not a class.
fn generic_constructor(cx: &mut Context<'_>, poly: &Type) -> Option<Type> {
    let TypeInner::DefT(_, def) = &**poly else {
        return None;
    };
    let DefTInner::PolyT(deref!(poly_data)) = &**def else {
        return None;
    };
    let TypeInner::DefT(_, class) = &*poly_data.t_out else {
        return None;
    };
    let DefTInner::ClassT(this) = &**class else {
        return None;
    };
    let inst = match &**this {
        TypeInner::DefT(_, def) => match &**def {
            DefTInner::InstanceT(instance) => &instance.inst,
            _ => return None,
        },
        TypeInner::ThisInstanceT(this_instance) => &this_instance.instance.inst,
        _ => return None,
    };
    let constructor = cx.get_prop(inst.proto_props.dupe(), &Name::new("constructor"))?;
    let PropertyInner::Method { type_, .. } = &*constructor else {
        return None;
    };
    Some(Type::new(TypeInner::DefT(
        type_util::reason_of_t(type_).dupe(),
        DefT::new(DefTInner::PolyT(Box::new(PolyTData {
            t_out: type_.dupe(),
            id: poly::Id::generate_id(),
            ..poly_data.clone()
        }))),
    )))
}

pub fn dump_type_at_pos(
    cx: &mut Context<'_>,
    typed_ast: &ast::Program<ALoc, (ALoc, Type)>,
    loc: Loc,
) -> Result<Option<(Loc, String)>, flow_utils_concurrency::job_error::JobError> {
    Ok(
        match typed_ast_finder::find_type_at_pos_annotation(cx, typed_ast, loc)? {
            FinderResult::NoResult => None,
            FinderResult::HardcodedModuleResult(loc, _) => Some((loc, "ModuleT".to_string())),
            FinderResult::TypeResult { loc, type_, .. } => {
                Some((loc, flow_typing_debug::dump_t(Some(10), cx, &type_)))
            }
        },
    )
}

fn try_resolve_tvar<'cx>(cx: &mut Context<'cx>, id: i32) -> Result<Type, JobError> {
    match cx.find_constraints(id) {
        Constraints::Resolved(t) => Ok(t.dupe()),
        Constraints::FullyResolved(s) => {
            let s = s.clone();
            cx.try_force_fully_resolved_tvar(&s)
        }
    }
}

fn peek_open_t<'cx>(
    cx: &mut Context<'cx>,
    t: &Type,
    seen_tvars: &[i32],
) -> Result<Option<(Type, Vec<i32>)>, JobError> {
    let mut current = t.dupe();
    let mut visited = Vec::new();
    while let TypeInner::OpenT(tvar) = current.deref() {
        let id = tvar.id() as i32;
        if seen_tvars.contains(&id) || visited.contains(&id) {
            return Ok(None);
        }
        visited.push(id);
        current = try_resolve_tvar(cx, id)?;
    }
    Ok(Some((current, visited)))
}

fn operand_is_instance<'cx>(cx: &mut Context<'cx>, t: &Type) -> Result<bool, JobError> {
    let mut current = t.dupe();
    let mut seen_tvars = Vec::new();
    let mut seen_evals = Vec::new();
    loop {
        match current.deref() {
            TypeInner::OpenT(tvar) => {
                let id = tvar.id() as i32;
                if seen_tvars.contains(&id) {
                    return Ok(false);
                }
                seen_tvars.push(id);
                current = try_resolve_tvar(cx, id)?;
            }
            TypeInner::AnnotT(_, inner_t, _) => current = inner_t.dupe(),
            TypeInner::EvalT {
                type_: inner_t,
                defer_use_t,
                id: eval_id,
            } if matches!(
                defer_use_t.2.deref(),
                Destructor::ReadOnlyType | Destructor::PartialType | Destructor::RequiredType
            ) =>
            {
                if seen_evals.contains(eval_id) {
                    return Ok(false);
                }
                seen_evals.push(eval_id.dupe());
                current = inner_t.dupe();
            }
            TypeInner::DefT(_, def_t) => {
                return Ok(matches!(def_t.deref(), DefTInner::InstanceT(_)));
            }
            TypeInner::ThisInstanceT(_) => return Ok(true),
            _ => return Ok(false),
        }
    }
}

/// Evaluate unaliased top-level object-resolution `EvalT` destructors on a value
/// expression's type before normalizing for hover.
///
/// Value expressions in the typed AST can retain unevaluated `EvalT` wrappers
/// (e.g. `Readonly<O>`, `{...O2, ...}`, `Readonly<{...A, ...C}>`), while
/// `EvaluateForHover` preserves written utility spellings for declarations and
/// type annotations. Evaluating unaliased top-level `ReadOnlyType`, `PartialType`,
/// `RequiredType`, `ExactType`, and `SpreadType` chains here (inside
/// `run_and_rolled_back_cache`) resolves expression-level destructors without
/// eagerly forcing them during checking, overriding `EvaluateForHover` on generic
/// indexed-access / conditional / mapped destructors, or expanding named aliases.
fn evaluate_toplevel_eval_t<'cx>(
    cx: &mut Context<'cx>,
    t: &Type,
    max_depth: u32,
) -> Result<Type, JobError> {
    let mut last_result = t.dupe();
    let mut seen_tvars: Vec<i32> = Vec::new();
    let mut seen_evals: Vec<eval::Id> = Vec::new();
    let mut eval_steps: u32 = 0;
    let Some((mut current, visited)) = peek_open_t(cx, t, &seen_tvars)? else {
        return Ok(last_result);
    };
    seen_tvars.extend(visited);
    loop {
        let TypeInner::EvalT {
            type_: root,
            defer_use_t,
            id: eval_id,
        } = current.deref()
        else {
            return Ok(last_result);
        };
        let TypeDestructorTInner(use_op, reason, d) = defer_use_t.deref();
        if matches!(
            reason.desc(false),
            Some(VirtualReasonDesc::RTypeAlias(data)) if data.1.is_some()
        ) || seen_evals.contains(eval_id)
        {
            return Ok(last_result);
        }
        seen_evals.push(eval_id.dupe());
        if matches!(d.deref(), Destructor::ReactDRO(_)) {
            let Some((next, visited)) = peek_open_t(cx, root, &seen_tvars)? else {
                return Ok(last_result);
            };
            seen_tvars.extend(visited);
            current = next;
            continue;
        }
        let should_eval = match d.deref() {
            Destructor::ReadOnlyType | Destructor::PartialType | Destructor::RequiredType => {
                !operand_is_instance(cx, root)?
            }
            Destructor::ExactType | Destructor::SpreadType(..) => true,
            _ => false,
        };
        if !should_eval || eval_steps >= max_depth {
            return Ok(last_result);
        }
        eval_steps += 1;
        let errors_before = cx.errors().len();
        let evaluated =
            match flow_js::mk_type_destructor(cx, use_op.dupe(), reason, root, d, eval_id.dupe()) {
                Ok(evaluated) => evaluated,
                Err(FlowJsException::WorkerCanceled(c)) => return Err(JobError::Canceled(c)),
                Err(FlowJsException::TimedOut(t)) => return Err(JobError::TimedOut(t)),
                Err(FlowJsException::DebugThrow { loc }) => {
                    return Err(JobError::DebugThrow { loc });
                }
                Err(_) => return Ok(last_result),
            };
        let Some((resolved, visited)) = peek_open_t(cx, &evaluated, &seen_tvars)? else {
            return Ok(last_result);
        };
        let is_failed = matches!(resolved.deref(), TypeInner::AnyT(_, AnySource::AnyError(_)))
            || (cx.errors().len() > errors_before
                && matches!(
                    resolved.deref(),
                    TypeInner::DefT(_, def_t) if matches!(def_t.deref(), DefTInner::EmptyT)
                ))
            || matches!(
                resolved.deref(),
                TypeInner::EvalT { id, .. } if seen_evals.contains(id)
            );
        if is_failed {
            return Ok(last_result);
        }
        last_result = evaluated;
        seen_tvars.extend(visited);
        current = resolved;
    }
}

pub fn type_at_pos_type<'a>(
    cx: &mut Context<'a>,
    file_sig: Arc<FileSig>,
    omit_targ_defaults: bool,
    verbose_normalizer: bool,
    max_depth: u32,
    typed_ast: &ast::Program<ALoc, (ALoc, Type)>,
    no_typed_ast_for_imports: bool,
    include_refs: Option<&dyn Fn(&ALoc) -> Loc>,
    remote_binding_kind: Option<&dyn Fn(&ALoc) -> Option<BinderKind>>,
    loc: Loc,
) -> Result<QueryResult<TypeAtPosResult>, flow_utils_concurrency::job_error::JobError> {
    Ok(
        match typed_ast_finder::find_type_at_pos_annotation(cx, typed_ast, loc)? {
            FinderResult::NoResult => QueryResult::FailureNoMatch,
            FinderResult::HardcodedModuleResult(loc, name) => {
                let module_symbol = Symbol {
                    sym_provenance: Provenance::Local,
                    sym_name: FlowSmolStr::new(name),
                    sym_anonymous: false,
                    sym_def_loc: ALoc::of_loc(loc.dupe()),
                };
                let ty = Elt::Decl(Decl::ModuleDecl(Box::new(DeclModuleDeclData {
                    name: Some(module_symbol),
                    exports: Arc::from([]),
                    default: None,
                })));
                QueryResult::Success(
                    loc,
                    TypeAtPosResult {
                        ty,
                        refs: None,
                        binder: None,
                        alias: None,
                    },
                )
            }
            FinderResult::TypeResult {
                loc,
                target_kind,
                type_: t,
                framing,
                alias: found_alias,
            } => {
                let toplevel_is_type_identifier_reference =
                    target_kind == TargetKind::TypeIdentifierReference;
                let is_value_expression = target_kind == TargetKind::ValueExpression;
                let typed_ast_opt = if no_typed_ast_for_imports {
                    None
                } else {
                    Some(typed_ast)
                };
                let type_parameter_context = match &framing {
                    Some(Framing::Binder {
                        type_parameter_context,
                        ..
                    })
                    | Some(Framing::TypeIdentifierRef {
                        type_parameter_context,
                    }) => type_parameter_context.dupe(),
                    _ => None,
                };
                let Framed { mut binder, alias } = match framing {
                    None => Framed::default(),
                    Some(Framing::Binder { binder, .. }) => Framed {
                        binder: Some(binder),
                        alias: None,
                    },
                    Some(Framing::IdentifierRef) => {
                        framed_of_identifier_reference(cx, &file_sig, &ALoc::of_loc(loc.dupe()))
                    }
                    Some(Framing::RemoteIdentifierRef { def_loc, name }) => Framed {
                        binder: def_loc
                            .as_ref()
                            .and_then(|loc| remote_binding_kind.and_then(|resolve| resolve(loc)))
                            .map(|kind| Binder {
                                kind,
                                name,
                                owner: None,
                                type_parameter_context: None,
                                overloads: 0,
                                instantiation: None,
                            }),
                        alias: None,
                    },
                    Some(Framing::RenamedExportRef { local, name }) => {
                        let mut framed = framed_of_identifier_reference(cx, &file_sig, &local);
                        if let Some(binder) = framed.binder.as_mut() {
                            binder.name = name;
                        }
                        framed
                    }
                    Some(Framing::TypeIdentifierRef { .. }) => {
                        let framed = framed_of_identifier_reference(
                            cx,
                            &file_sig,
                            &ALoc::of_loc(loc.dupe()),
                        );
                        Framed {
                            // Every other kind of type name prints a declaration of
                            // its own, so framing it again would double the head.
                            binder: framed
                                .binder
                                .filter(|b| b.kind == BinderKind::TypeParameter),
                            alias: framed.alias,
                        }
                    }
                    Some(Framing::MemberRef { name, object_type }) => Framed {
                        binder: binder_of_member_reference(
                            cx,
                            file_sig.dupe(),
                            typed_ast_opt,
                            &object_type,
                            &name,
                        ),
                        alias: None,
                    },
                };
                // The finder saw the statement itself, so it knows whether the
                // alias is an import or an export and what name it writes; the
                // binding lookup can only ever report an import.
                let found_alias = found_alias.map(|mut found| {
                    if found.kind == AliasKind::Import {
                        found.import = import_provenance(&file_sig, &found.name);
                    }
                    found
                });
                let alias = match (found_alias, alias) {
                    (Some(mut found), Some(resolved)) => {
                        if found.kind == AliasKind::Import {
                            found.import = resolved.import;
                        }
                        Some(found)
                    }
                    (Some(found), None) => Some(found),
                    (None, resolved) => resolved,
                };
                let options = |evaluate_type_destructors: EvaluateTypeDestructorsMode| Options {
                    expand_internal_types: false,
                    expand_enum_members: false,
                    evaluate_type_destructors,
                    optimize_types: true,
                    omit_targ_defaults_option: omit_targ_defaults,
                    merge_bot_and_any_kinds: true,
                    verbose_normalizer,
                    max_depth: Some(max_depth),
                    max_type_size: None,
                    toplevel_is_type_identifier_reference,
                };

                let from_type = |cx: &mut Context<'_>, t: &Type, evaluate_type_destructors| {
                    let options = options(evaluate_type_destructors);
                    let genv = ty_normalizer_flow::mk_genv(options, typed_ast_opt, file_sig.dupe());
                    ty_normalizer_flow::from_type_with_found_computed_type(cx, &genv, t)
                };
                let callee_instantiation = cx.get_callee_instantiation(&ALoc::of_loc(loc.dupe()));
                // This pass evaluates the destructors it judges worth evaluating, so
                // it has to leave the server's caches and error set as it found them:
                // that state outlives the request, and a hover must not change how the
                // next one behaves. Its result is kept whatever the errors say -- there
                // is no second form to fall back on.
                let (ty, type_parameter_context, inst) = cx.run_and_rolled_back_cache(|cx| {
                    let errors = cx.errors();
                    let hover_t = if is_value_expression {
                        match evaluate_toplevel_eval_t(cx, &t, max_depth) {
                            Ok(evaluated) => evaluated,
                            Err(err) => {
                                cx.reset_errors(errors);
                                return Err(err);
                            }
                        }
                    } else {
                        t.dupe()
                    };
                    let (ty, _) =
                        from_type(cx, &hover_t, EvaluateTypeDestructorsMode::EvaluateForHover);
                    let type_parameter_context = match type_parameter_context.as_ref() {
                        None => Ok(None),
                        Some(context) => {
                            let (declaration, _) = from_type(
                                cx,
                                &context.declaration,
                                EvaluateTypeDestructorsMode::EvaluateForHover,
                            );
                            declaration.map(|declaration| {
                                Some(Arc::new(TypeParameterContext {
                                    name: context.name.dupe(),
                                    declaration,
                                }))
                            })
                        }
                    };
                    // An instantiation is shown whole or not at all: a type
                    // argument that does not normalize to a type drops it.
                    let inst = callee_instantiation.and_then(|callee| {
                        let constructor = generic_constructor(cx, &callee.poly);
                        let generic = constructor.as_ref().unwrap_or(&callee.poly).dupe();
                        let TypeInner::DefT(_, def) = &*generic else {
                            return None;
                        };
                        let DefTInner::PolyT(deref!(PolyTData { id: poly, .. })) = &**def else {
                            return None;
                        };
                        let mut normalize = |t: &Type, instantiation| {
                            let mut genv = ty_normalizer_flow::mk_genv(
                                options(EvaluateTypeDestructorsMode::EvaluateForHover),
                                typed_ast_opt,
                                file_sig.dupe(),
                            );
                            genv.instantiation = instantiation;
                            match ty_normalizer_flow::from_type(cx, &genv, t) {
                                Ok(Elt::Type(t)) => Some(t),
                                Ok(Elt::Decl(_)) | Err(_) => None,
                            }
                        };
                        let targs = callee
                            .targs
                            .iter()
                            .map(|(t, name)| {
                                Some((name.string_of_subst_name().dupe(), normalize(t, None)?))
                            })
                            .collect::<Option<Vec<_>>>()?;
                        let targs = targs
                            .into_iter()
                            // A type parameter instantiated with itself, as in
                            // a recursive call, says nothing and is left out.
                            .filter(|(name, t)| match &**t {
                                Ty::Bound(deref!((_, bound))) => bound != name.as_str(),
                                _ => true,
                            })
                            .collect();
                        let signature = normalize(
                            &generic,
                            Some((
                                poly.dupe(),
                                callee
                                    .targs
                                    .iter()
                                    .map(|(t, name)| (name.dupe(), t.dupe()))
                                    .collect(),
                            )),
                        );
                        let signature = match signature.as_deref() {
                            // A constructor's receiver is the instance it
                            // builds, which the call supplies.
                            Some(Ty::Fun(fun)) if constructor.is_some() => {
                                Some(Arc::new(Ty::Fun(Box::new(FunT {
                                    fun_this_param: None,
                                    ..(**fun).clone()
                                }))))
                            }
                            Some(Ty::Fun(_)) => signature,
                            _ => None,
                        };
                        // When the generic signature does not print as a function,
                        // the instantiated one stands in for it.
                        let signature = match signature {
                            Some(signature) => signature,
                            None => match &ty {
                                Ok(Elt::Type(t)) => t.dupe(),
                                Ok(Elt::Decl(_)) | Err(_) => return None,
                            },
                        };
                        Some(Arc::new(Instantiation { signature, targs }))
                    });
                    cx.reset_errors(errors);
                    Ok((ty, type_parameter_context, inst))
                })?;
                match ty.and_then(|ty| {
                    type_parameter_context
                        .map(|type_parameter_context| (ty, type_parameter_context))
                }) {
                    Ok((ty, type_parameter_context)) => {
                        if let Some(binder) = binder.as_mut()
                            && binder.kind == BinderKind::TypeParameter
                        {
                            binder.type_parameter_context = type_parameter_context;
                        }
                        let refs = include_refs.map(|loc_of_aloc| {
                            if let Some(inst) = &inst {
                                return std::iter::once(&inst.signature)
                                    .chain(inst.targs.iter().map(|(_, t)| t))
                                    .flat_map(|t| symbols_of_elt(loc_of_aloc, &Elt::Type(t.dupe())))
                                    .collect();
                            }
                            let head_name = match &ty {
                                Elt::Decl(d) => head_symbol_of_decl(d).and_then(name_of_symbol),
                                Elt::Type(_) => None,
                            };
                            if is_local_definition_site(cx, loc_of_aloc, &loc, head_name.as_ref()) {
                                symbols_of_elt_without_decl_head(loc_of_aloc, &ty)
                            } else {
                                symbols_of_elt(loc_of_aloc, &ty)
                            }
                        });
                        // An aliased callable is headed `function f(…)`. A
                        // non-callable value import is headed `const x: T`, since
                        // the local import binding cannot be reassigned. Declarations
                        // such as classes and type aliases already print their own
                        // heads.
                        let binder = binder.or_else(|| {
                            let alias = alias.as_ref()?;
                            let kind = match &ty {
                                Elt::Type(t) if matches!(&**t, Ty::Fun(_)) => BinderKind::Function,
                                Elt::Type(_) if alias.kind == AliasKind::Import => {
                                    BinderKind::Const
                                }
                                Elt::Type(_) | Elt::Decl(_) => return None,
                            };
                            Some(Binder {
                                kind,
                                name: alias.name.dupe(),
                                owner: None,
                                type_parameter_context: None,
                                // The declaration sites are in the exporting
                                // module, so there is nothing here to count. An
                                // overloaded import is an intersection anyway, and
                                // `Ty::Fun` only matches a lone signature.
                                overloads: 0,
                                instantiation: None,
                            })
                        });
                        let binder = binder.map(|binder| Binder {
                            instantiation: inst,
                            ..binder
                        });
                        QueryResult::Success(
                            loc,
                            TypeAtPosResult {
                                ty,
                                refs,
                                binder,
                                alias,
                            },
                        )
                    }
                    Err(err) => result_of_normalizer_error(loc, t, err),
                }
            }
        },
    )
}

pub fn dump_types<'a>(
    printer: &dyn Fn(&ALocElt) -> String,
    evaluate_type_destructors: EvaluateTypeDestructorsMode,
    cx: &mut Context<'a>,
    file_sig: Arc<FileSig>,
    typed_ast: &ast::Program<ALoc, (ALoc, Type)>,
) -> Vec<(Loc, String)> {
    let options = Options {
        evaluate_type_destructors,
        ..Options::default()
    };
    let genv = ty_normalizer_flow::mk_genv(options, Some(typed_ast), file_sig);
    let result = ty_normalizer_flow::from_types(
        None,
        cx,
        &genv,
        typed_ast_utils::typed_ast_to_list(typed_ast),
    );
    let print_ok = |(l, r): (ALoc, Result<ALocElt, Error>)| -> Option<(ALoc, String)> {
        match r {
            Ok(t) => Some((l, printer(&t))),
            _ => None,
        }
    };
    let filtered: Vec<_> = result.into_iter().filter_map(print_ok).collect();
    sort_loc_pairs(concretize_loc_pairs(filtered))
}

/// What [`dump_types_for_tool`] printed.
pub struct TypeDump {
    /// Each location's type JSON.
    pub types: Vec<(Loc, String)>,
    /// The `$defs` table the types refer to by `{"$ref": id}`, with `--dedup` or the graph layout.
    pub defs: Option<String>,
    /// The graph layout reached its node cap, and printed `"<cap>"` in place of the rest.
    pub capped: bool,
}

/// Returns the per-location types and, for `--dedup` or the graph layout, the
/// shared `$defs` table those locations refer to via `{"$ref": id}`.
pub fn dump_types_for_tool(
    cx: &mut Context<'_>,
    typed_ast: &ast::Program<ALoc, (ALoc, Type)>,
    layout: ForToolLayout,
) -> TypeDump {
    let types = typed_ast_utils::typed_ast_to_list(typed_ast);
    let var_info = cx.environment().var_info.dupe();
    let env_values = &var_info.env_values;
    // That is also why `$defs` has to be a file-level table rather than being
    // folded into each location's string — cross-location sharing is where
    // almost all of the size win is.
    let (depth, mut json_cx) = match layout {
        ForToolLayout::Tree {
            depth,
            dedup_threshold,
        } => (
            depth,
            convert_types::TypeJsonCx::with_dedup(cx, dedup_threshold),
        ),
        ForToolLayout::Graph { node_cap } => (0, convert_types::TypeJsonCx::graph(cx, node_cap)),
    };
    let type_to_json = |json_cx: &mut convert_types::TypeJsonCx<'_, '_>, t: &Type| -> Json {
        let concrete =
            FlowJs::singleton_concrete_type_for_inspection(json_cx, type_util::reason_of_t(t), t)
                .unwrap_or_else(|_| t.dupe());
        convert_types::type_to_json(json_cx, depth, &concrete)
    };
    let print_type_json = |(loc, t): (ALoc, Type)| -> (ALoc, Json) {
        let expression_type = type_to_json(&mut json_cx, &t);
        let mut fields: Vec<(String, Json)> =
            vec![("expression_type".to_string(), expression_type)];
        match env_values.get_ordinary(&loc) {
            Some(read) if let Some(dl) = &read.def_loc => {
                let dl = dl.dupe();
                let provider_t = type_env::provider_type_for_def_loc(false, &mut json_cx, dl);
                let provider_json = type_to_json(&mut json_cx, &provider_t);
                fields.push(("provider_type".to_string(), provider_json));
            }
            _ => {}
        }
        (loc, Json::Object(fields.into_iter().collect()))
    };
    let mut mapped: Vec<_> = types.into_iter().map(print_type_json).collect();
    let (defs, capped) = match layout {
        ForToolLayout::Tree {
            dedup_threshold: Some(_),
            ..
        } => (Some(json_cx.take_defs().to_string()), false),
        ForToolLayout::Tree {
            dedup_threshold: None,
            ..
        } => (None, false),
        ForToolLayout::Graph { .. } => {
            let roots: Vec<u32> = mapped
                .iter()
                .flat_map(|(_, entry)| entry.as_object().into_iter().flat_map(|o| o.values()))
                .filter_map(|r| r.get("$ref").and_then(Json::as_u64).map(|id| id as u32))
                .collect();
            let (defs, renumbered, capped) = json_cx.take_graph(&roots);
            for (_, entry) in &mut mapped {
                for value in entry
                    .as_object_mut()
                    .into_iter()
                    .flat_map(|o| o.values_mut())
                {
                    if let Some(id) = value.get("$ref").and_then(Json::as_u64) {
                        *value = json!({ "$ref": renumbered[id as usize] });
                    }
                }
            }
            (Some(defs), capped)
        }
    };
    let mapped = mapped
        .into_iter()
        .map(|(loc, entry)| (loc, entry.to_string()))
        .collect();
    TypeDump {
        types: sort_loc_pairs(concretize_loc_pairs(mapped)),
        defs,
        capped,
    }
}

pub fn insert_type_normalize<'cx>(
    cx: &mut Context<'cx>,
    file_sig: Arc<FileSig>,
    omit_targ_defaults: bool,
    typed_ast: &ast::Program<ALoc, (ALoc, Type)>,
    loc: Loc,
    t: &Type,
) -> QueryResult<ALocElt> {
    let options = Options {
        expand_internal_types: false,
        expand_enum_members: false,
        evaluate_type_destructors: EvaluateTypeDestructorsMode::EvaluateNone,
        optimize_types: false,
        omit_targ_defaults_option: omit_targ_defaults,
        merge_bot_and_any_kinds: true,
        verbose_normalizer: false,
        max_depth: None,
        max_type_size: None,
        toplevel_is_type_identifier_reference: false,
    };
    let genv = ty_normalizer_flow::mk_genv(options, Some(typed_ast), file_sig);
    match ty_normalizer_flow::from_type(cx, &genv, t) {
        Ok(elt) => QueryResult::Success(loc, elt),
        Err(err) => result_of_normalizer_error(loc, t.dupe(), err),
    }
}
