/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Implicit instantiation by a walk.
//!
//! Instead of running the operation's flows against fresh tvars and pinning what reaches them,
//! the solve walks the argument types against the parameter types, and the return type against
//! the return hint, in the shape of subtyping. Each type parameter is replaced by a marker, a
//! `GenericT` with a fresh name, and the walk records the types each marker must be a supertype
//! of (lower bounds) or a subtype of (upper bounds). The walk adds no flows and reports no errors.
//! A placeholder gives no lower or upper bound, but a marker that only a type variable holding
//! one meets in an invariant position is pinned to it. Pinning then reads the recorded bounds as
//! before, and the operation is checked with the solution by the usual flows, which report the
//! errors.
//!
//! A generic value is instantiated where the walk meets it, against the type it flows to with
//! the solution so far in place of the markers. Generic values that are arguments, or props of an
//! object literal argument, are visited after the other arguments and the return hint.
//!
//! A type destructor whose parts don't mention a marker is evaluated as usual. One that does is
//! walked through: utilities that keep the shape of their argument (`$ReadOnly`, `Partial`, ...)
//! as their argument, and a conditional type as the union of its branches.
//!
//! A destructor whose result the flow-based solve's pinning reverses (a spread, a rest, the config
//! of a component) gives the marker under it the reversal of the other side, computed directly. A
//! pair that the walk has no rule for, such as a destructor stuck on a marker (`T[K]` with `T` a
//! marker), says nothing about the markers: the walk makes no type variables for it. The walk
//! solves every implicit instantiation. Only whether the operation fails anyway, which keeps a type
//! parameter without evidence from being underconstrained, is found by flowing its arguments
//! (`check_instantiation`).

use std::collections::HashMap;

use flow_aloc::ALoc;
use flow_aloc::ALocId;
use flow_aloc::ALocSet;
use flow_common::reason::Name;
use flow_common::subst_name::SubstNameInner;
use flow_data_structure_wrapper::smol_str::FlowSmolStr;
use flow_typing_errors::intermediate_error_types::ExpectedModulePurpose;
use flow_typing_generics::GenericSatResult;
use flow_typing_type::type_::CanonicalRendersForm;
use flow_typing_type::type_::DestructorMappedTypeData;
use flow_typing_type::type_::DestructorSpreadTupleTypeData;
use flow_typing_type::type_::DictType;
use flow_typing_type::type_::EnumInfoInner;
use flow_typing_type::type_::InlineArgKind;
use flow_typing_type::type_::InstanceKind;
use flow_typing_type::type_::InstanceT;
use flow_typing_type::type_::MappedTypeHomomorphicFlag;
use flow_typing_type::type_::MixedFlavor;
use flow_typing_type::type_::ObjKind;
use flow_typing_type::type_::ObjType;
use flow_typing_type::type_::OptionalIndexedAccessIndex;
use flow_typing_type::type_::PropRef;
use flow_typing_type::type_::PropertyType;
use flow_typing_type::type_::RendersVariant;
use flow_typing_type::type_::ResolvedArgData;
use flow_typing_type::type_::ResolvedParam;
use flow_typing_type::type_::ResolvedSpreadArgData;
use flow_typing_type::type_::ThisInstanceTData;
use flow_typing_type::type_::ThisTypeAppKind;
use flow_typing_type::type_::TupleATData;
use flow_typing_type::type_::TupleElement;
use flow_typing_type::type_::TupleViewKind;
use flow_typing_type::type_::TypeStrictnessKind;
use flow_typing_type::type_::TypeTKind;
use flow_typing_type::type_::UnionEnum;
use flow_typing_type::type_::UnresolvedArgData;
use flow_typing_type::type_::UnresolvedParam;
use flow_typing_type::type_::UnsoundnessKind;
use flow_typing_type::type_::dummy_prototype;
use flow_typing_type::type_::empty_tuple_view;
use flow_typing_type::type_::inter_rep;
use flow_typing_type::type_::mixed_t;
use flow_typing_type::type_::nominal::GenericTupleElement;
use flow_typing_type::type_::null;
use flow_typing_type::type_::object::ObjectToolReactConfigData;
use flow_typing_type::type_::placeholder_t;
use flow_typing_type::type_::poly;
use flow_typing_type::type_::property;
use flow_typing_type::type_::type_collector::TypeCollector;

use super::*;
use crate::check_polarity;
use crate::flow_js;
use crate::flow_js::multi_arg_helpers::is_generic_tuple_type;
use crate::flow_js::multi_arg_helpers::pack_spread_tuple_from_items;
use crate::subtyping_kit::arr_tuple_elements;
use crate::subtyping_kit::collapse_generic_tuple_rests;
use crate::subtyping_kit::generic_tuple_elements;

const MAX_DEPTH: u32 = 32;

/// How many times the walk may be inside the same pair of classes or aliases: recursive library
/// types (an `Array` method returning an `Array`) would otherwise unfold without end.
const MAX_NESTING: usize = 1;

/// How deep the nesting of type arguments that the nesting limit tells apart goes.
const MAX_TARG_DEPTH: usize = 8;

/// The most pairs a solve walks.
const MAX_STEPS: usize = 100_000;

/// The most members a union with nested unions is flattened to.
const MAX_FLAT_MEMBERS: usize = 128;

/// How much a bound says about its marker. The solution so far, which a generic value or a
/// conditional type met during the walk is instantiated with, reads only the bounds of the highest
/// priority a marker has, but `Soft` ones. Pinning reads all of them, and merges the upper bounds
/// in this order, each replacing the one taken so far if it is a subtype of it.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Priority {
    /// An upper bound from the bound of a type parameter pinned before: the bound check of that
    /// type parameter fails unless the solution is below it.
    Bound,
    /// What the arguments and the hint give the marker.
    Direct,
    /// A reversal met while walking the solution of a type parameter pinned before against its
    /// bound (what flows to `Partial<T>`). As a reversal, it says only which properties the marker
    /// may have, so it ranks after direct evidence, but it comes from a solution, so before the
    /// reversals met in the arguments and the hint, which have the solution so far.
    BoundReversal,
    /// The reversal of a destructor of the marker (a spread, a rest, the config of a component),
    /// or what flows to `Partial` or `Required`. The flow-based solve reads it after the others.
    Reversal,
    /// The hint through `NonNullable`, and an invariant position of an instance of a generic
    /// value whose type parameters had no evidence. The solution so far does not read them.
    Soft,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum VacuousImprovement {
    Concrete,
    UnknownFallback,
}

/// AST location of the sole constraining call argument for an inferred type parameter.
#[derive(Default, Clone)]
enum SingleLoc {
    #[default]
    Unset,
    Single(ALoc),
    Multiple,
}

impl SingleLoc {
    fn record(&mut self, loc: Option<&ALoc>) {
        match (&*self, loc) {
            (SingleLoc::Unset, Some(loc)) => *self = SingleLoc::Single(loc.dupe()),
            (SingleLoc::Single(existing), Some(loc)) if existing == loc => {}
            _ => *self = SingleLoc::Multiple,
        }
    }

    fn as_option(&self) -> Option<ALoc> {
        match self {
            SingleLoc::Single(loc) => Some(loc.dupe()),
            SingleLoc::Unset | SingleLoc::Multiple => None,
        }
    }
}

/// The bounds recorded for one marker.
#[derive(Default, Clone)]
struct Bounds {
    lower: Vec<(Type, Priority)>,
    upper: Vec<(Type, Priority)>,
    /// Types met in invariant positions. The flow-based solve unifies there, so the first one is
    /// the solution.
    exact: Vec<Type>,
    /// The first type with placeholders met in an invariant position, such as a type variable
    /// that holds one.
    placeholder: Option<Type>,
    /// AST location of the sole direct constraining call argument for lower/exact bounds.
    lower_targ_loc: SingleLoc,
    /// AST location of the sole direct constraining call argument for upper/exact bounds.
    upper_targ_loc: SingleLoc,
}

impl Bounds {
    /// What the marker stands for while the hint of an argument is computed, when a type with
    /// placeholders is all the evidence it has besides its upper bounds: that type, so that the
    /// hint says nothing at the marker.
    fn placeholder(&self) -> Option<&Type> {
        (self.lower.is_empty() && self.exact.is_empty())
            .then_some(self.placeholder.as_ref())
            .flatten()
    }
}

fn types(bounds: &[(Type, Priority)]) -> impl Iterator<Item = &Type> {
    bounds.iter().map(|(t, _)| t)
}

/// The bounds among `bounds` that flows into the type variable of a marker would meet: not the
/// reversals, which stand for a destructor that the flow-based solve evaluates on the solution,
/// nor the soft ones, which the solution so far does not read either.
fn direct(bounds: &[(Type, Priority)]) -> impl Iterator<Item = &Type> {
    (bounds.iter())
        .filter(|(_, p)| *p <= Priority::Direct)
        .map(|(t, _)| t)
}

/// The `direct` bounds among `now` that were not `direct` among `old`, the same bounds earlier:
/// `add_bound` appends a bound or raises the priority of one in place, so a bound may become
/// `direct` without being appended.
fn newly_direct<'a>(
    old: &'a [(Type, Priority)],
    now: &'a [(Type, Priority)],
) -> impl Iterator<Item = &'a Type> {
    (now.iter().enumerate())
        .filter(|(i, (_, p))| {
            *p <= Priority::Direct && old.get(*i).is_none_or(|(_, q)| *q > Priority::Direct)
        })
        .map(|(_, (t, _))| t)
}

/// The type that `t` stands for through the tvars it is resolved to, or `None` if it is a tvar not
/// resolved yet, or resolved only to itself, which says nothing about a marker.
fn through_tvars<'cx>(cx: &mut Context<'cx>, t: &Type) -> Option<Type> {
    match cx.find_resolved_open_t(t) {
        flow_typing_context::FindResolved::Type(resolved) => Some(resolved),
        flow_typing_context::FindResolved::Cycle(_)
        | flow_typing_context::FindResolved::Stopped(_) => None,
    }
}

/// Whether `t` is already resolved to `any` or a placeholder without forcing lazy tvars.
/// Such bounds cannot fail a type-parameter bound or computed-property check and therefore
/// should not clobber the sole constraining argument location.
fn is_unconstraining_targ_loc_bound(cx: &Context<'_>, t: &Type) -> bool {
    matches!(
        cx.find_resolved_without_forcing(t),
        flow_typing_context::FindResolved::Type(t)
            if matches!(t.deref(), TypeInner::AnyT(..) | TypeInner::PlaceholderT(_))
    )
}

type ArgLoc = (ALoc, InlineArgKind);

fn inline_field_loc(prop: &Property) -> Option<ArgLoc> {
    match prop.deref() {
        PropertyInner::Field(f) => f.inline_value_loc().map(|(loc, kind)| (loc.dupe(), kind)),
        _ => None,
    }
}

#[derive(Clone, Copy)]
struct LowerPropsMeta<'a> {
    is_object: bool,
    is_literal: bool,
    inline_literal: bool,
    inherited: &'a [Name],
}

impl LowerPropsMeta<'static> {
    fn non_object() -> Self {
        Self {
            is_object: false,
            is_literal: false,
            inline_literal: false,
            inherited: &[],
        }
    }
}

/// Adds `t` to `bounds` with `priority`, or raises the priority of `t` if it is there.
fn add_bound(bounds: &mut Vec<(Type, Priority)>, t: &Type, priority: Priority) {
    match bounds.iter_mut().find(|(b, _)| b.ptr_eq(t)) {
        Some((_, p)) => *p = (*p).min(priority),
        None => bounds.push((t.dupe(), priority)),
    }
}

/// The bounds of the highest priority among `bounds`, but `Soft`.
fn best(bounds: &[(Type, Priority)]) -> Vec<Type> {
    let top = (bounds.iter())
        .map(|(_, p)| *p)
        .filter(|p| *p != Priority::Soft)
        .min();
    (bounds.iter())
        .filter(|(_, p)| Some(*p) == top)
        .map(|(t, _)| t.dupe())
        .collect()
}

/// The parts of a function type that a call walks its arguments against.
struct Signature<'a> {
    params: &'a [FunParam],
    rest_param: Option<&'a FunRestParam>,
    /// `None` for a constructor, whose receiver is the new instance.
    this_param: Option<&'a Type>,
    return_t: &'a Type,
}

fn log(cx: &Context<'_>, line: impl FnOnce() -> String) {
    flow_typing_debug::verbose::print_if_verbose_lazy(cx, None, None, None, || vec![line()]);
}

/// Runs flows whose errors are not the walk's to report: they belong to the check of the
/// operation, if it makes them. `None` if they fail under speculation.
fn sandbox<'cx, T>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    preserve: usize,
    f: impl FnOnce(&mut Context<'cx>) -> Result<T, FlowJsException>,
) -> Result<Option<T>, FlowJsException> {
    let errors = cx.errors();
    let result = run_keeping_clean_flows(cx, env, preserve, f);
    cx.reset_errors(errors);
    instantiation_solver::sandboxed(result)
}

/// Runs flows that the walk sandboxes. As in the flow-based solve, the caches the solve fills are
/// shared by its flows and restored after it, but for the constraint cache entries of flows without
/// errors, which are kept, at the level `preserve` of the solve: a later flow of the same types is
/// known to succeed. The entries of a flow with errors go at once, so that a later flow of the
/// same types fails too. The errors the flows defer to an enclosing speculation branch are
/// dropped, as the caller drops their others.
fn run_keeping_clean_flows<'cx, T>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    preserve: usize,
    f: impl FnOnce(&mut Context<'cx>) -> Result<T, FlowJsException>,
) -> Result<T, FlowJsException> {
    let error_version = cx.error_version();
    let deferred = env.deferred_error_count();
    let level = cx.constraint_cache().level_count();
    cx.constraint_cache_mut().push_level();
    let result = f(cx);
    if result.is_ok()
        && cx.error_version() == error_version
        && env.deferred_error_count() == deferred
    {
        cx.constraint_cache_mut()
            .move_top_entries_to_level(preserve);
    }
    cx.constraint_cache_mut().truncate_to(level);
    env.truncate_deferred_errors(deferred);
    result
}

/// The result of an operation that `f` adds to the collector it is given, resolved as
/// `resolve_result` resolves a tvar. `None` if the operation gives nothing.
fn flowed<'cx>(
    cx: &mut Context<'cx>,
    reason: &Reason,
    f: impl FnOnce(&mut Context<'cx>, &TypeCollector) -> Result<(), FlowJsException>,
) -> Result<Option<Type>, FlowJsException> {
    let collector = TypeCollector::create();
    f(cx, &collector)?;
    let lowers = collector.collect_to_vec();
    if lowers.is_empty() {
        return Ok(None);
    }
    Ok(Some(tvar_resolver::mk_fully_resolved_of_collector(
        cx,
        reason.dupe(),
        &collector,
    )))
}

/// `reverse_obj_spread` of `l`, with the result of each step resolved.
fn reverse_spread<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    reason: &Reason,
    todo_rev: &flow_data_structure_wrapper::list::FlowOcamlList<object::spread::Operand>,
    acc: &flow_data_structure_wrapper::list::FlowOcamlList<object::spread::AccElement>,
    l: &Type,
    literal: ObjLiteral,
) -> Result<Option<Type>, FlowJsException> {
    let mut t = l.dupe();
    for rest in spread_reversal_rests(cx, reason, todo_rev, acc, literal) {
        match flowed(cx, reason, |cx, tout| {
            flow_spread_reversal_rest(cx, env, reason, &t, rest, tout)
        })? {
            Some(next) => t = next,
            None => return Ok(None),
        }
    }
    Ok(Some(t))
}

/// `reverse_obj_kit_rest` of `l`, resolved.
fn reverse_rest<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    reason: &Reason,
    t_rest: &Type,
    l: &Type,
) -> Result<Option<Type>, FlowJsException> {
    flowed(cx, reason, |cx, tout| {
        flow_rest_reversal(cx, env, reason, t_rest, l, false, tout)
    })
}

/// `reverse_component_check_config` of `l`, resolved.
fn reverse_config<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    reason: &Reason,
    pmap: &properties::PropertiesMap,
    l: &Type,
) -> Result<Option<Type>, FlowJsException> {
    if pmap.is_empty() {
        return Ok(Some(l.dupe()));
    }
    let rest = component_config_rest(cx, reason, pmap, false);
    flowed(cx, reason, |cx, tout| {
        flow_spread_reversal_rest(cx, env, reason, l, rest, tout)
    })
}

fn is_mixed_or_any(t: &Type) -> bool {
    match t.deref() {
        TypeInner::AnyT(..) => true,
        TypeInner::DefT(_, d) => matches!(d.deref(), DefTInner::MixedT(_, _)),
        _ => false,
    }
}

/// Whether the destructor `d` gives its operand back, up to read-only-ness and optionality.
fn passes_through(d: &Destructor) -> bool {
    match d {
        Destructor::ReadOnlyType
        | Destructor::PartialType
        | Destructor::RequiredType
        | Destructor::ExactType
        | Destructor::ReactDRO(_) => true,
        Destructor::ReactCheckComponentConfig { props } => props.is_empty(),
        _ => false,
    }
}

/// Creates a marker for `tparam`: a `GenericT` with a fresh name, a renaming that no type
/// parameter in the source can have.
/// A marker is rigid and has no bound: a conditional type over it is decided only when the branch
/// holds whatever the type argument.
fn mk_marker<'cx>(cx: &mut Context<'cx>, tparam: &TypeParam) -> (SubstName, Type) {
    let name = SubstName::id(mk_id() as i32, tparam.name.string_of_subst_name().dupe());
    let id = cx.make_generic_id(name.dupe(), tparam.reason.loc(), false);
    let t = Type::new(TypeInner::GenericT(Box::new(GenericTData {
        reason: tparam.reason.dupe(),
        name: name.dupe(),
        bound: mixed_t::make(tparam.reason.dupe()),
        no_infer: false,
        id,
    })));
    (name, t)
}

fn subst<'cx>(cx: &mut Context<'cx>, map: &FlowOrdMap<SubstName, Type>, t: &Type) -> Type {
    type_subst::subst(
        cx,
        None,
        true,
        false,
        type_subst::Purpose::Normal,
        map,
        t.dupe(),
    )
}

/// The instance of a class whose `this` is `this`, as a subclass inherits it.
fn this_specialize<'cx>(cx: &mut Context<'cx>, d: &ThisInstanceTData, this: &Type) -> Type {
    let mut map = FlowOrdMap::new();
    map.insert(d.subst_name.dupe(), this.dupe());
    let instance = type_subst::subst_instance_type(
        cx,
        None,
        true,
        false,
        type_subst::Purpose::Normal,
        &map,
        &d.instance,
    );
    Type::new(TypeInner::DefT(
        d.reason.dupe(),
        DefT::new(DefTInner::InstanceT(Rc::new(instance))),
    ))
}

/// Substitutes the markers into a signature. `NoInfer<T>` becomes a placeholder, so it gives no
/// evidence.
fn subst_markers<'cx>(cx: &mut Context<'cx>, map: &FlowOrdMap<SubstName, Type>, t: &Type) -> Type {
    subst_markers_with_use_op(cx, None, map, t)
}

/// `subst_markers` that also gives the type applications and evaluations of `t` the use of the
/// operation, as instantiating the signature for the flow-based solve does.
fn subst_markers_with_use_op<'cx>(
    cx: &mut Context<'cx>,
    use_op: Option<UseOp>,
    map: &FlowOrdMap<SubstName, Type>,
    t: &Type,
) -> Type {
    type_subst::subst(
        cx,
        use_op,
        true,
        true,
        type_subst::Purpose::Normal,
        map,
        t.dupe(),
    )
}

/// Whether `t` is `void`, or `null` too for a maybe type.
fn is_nullish(t: &Type, maybe: bool) -> bool {
    matches!(t.deref(), TypeInner::DefT(_, d)
        if matches!(d.deref(), DefTInner::VoidT(_)) || (maybe && matches!(d.deref(), DefTInner::NullT(_))))
}

/// Whether some members of a union are absorbed by a maybe type (or an optional slot), when
/// subtyping knows it from the optimized representation of the union (`quick_mem_enum`); otherwise
/// it compares the members one by one.
fn nullish_members<'cx>(
    cx: &mut Context<'cx>,
    reason: &Reason,
    rep: &union_rep::UnionRep,
    maybe: bool,
) -> Option<bool> {
    use union_rep::QuickMemResult;
    let mut mem = |t: Type| {
        union_rep::quick_mem_enum(
            cx,
            |_, t1, t2| type_util::quick_subtype(None::<&mut fn(&Type)>, t1, t2),
            &t,
            rep,
        )
    };
    let void = mem(void::why(reason.dupe()));
    let null = if maybe {
        mem(null::make(reason.dupe()))
    } else {
        QuickMemResult::No
    };
    match (void, null) {
        (QuickMemResult::No, QuickMemResult::No) => Some(false),
        (QuickMemResult::Yes | QuickMemResult::No, QuickMemResult::Yes | QuickMemResult::No) => {
            Some(true)
        }
        _ => None,
    }
}

/// Whether `t` is a literal of a value, which `update_lit_type_from_annot` keeps precise.
pub(super) fn is_value_literal(t: &Type) -> bool {
    match t.deref() {
        TypeInner::DefT(_, d) => matches!(
            d.deref(),
            DefTInner::SingletonStrT {
                from_annot: false,
                ..
            } | DefTInner::SingletonNumT {
                from_annot: false,
                ..
            } | DefTInner::SingletonBoolT {
                from_annot: false,
                ..
            } | DefTInner::SingletonBigIntT {
                from_annot: false,
                ..
            }
        ),
        TypeInner::TemplateLiteralT {
            from_annot: false, ..
        } => true,
        _ => false,
    }
}

fn is_placeholder(t: &Type) -> bool {
    matches!(t.deref(), TypeInner::PlaceholderT(_))
}

/// Whether `l` and `u` are the same opaque type, which subtyping compares by its type arguments.
fn same_nominal(l: &Type, u: &Type) -> bool {
    matches!(
        (l.deref(), u.deref()),
        (TypeInner::NominalT { nominal_type: a, .. }, TypeInner::NominalT { nominal_type: b, .. })
            if a.nominal_id == b.nominal_id
    )
}

/// The underlying type of an opaque type `t` in the file that defines it, where subtyping sees it.
fn local_underlying(cx: &Context<'_>, t: &Type) -> Option<Type> {
    match t.deref() {
        TypeInner::NominalT { nominal_type, .. }
            if let nominal::Id::UserDefinedOpaqueTypeId(
                deref!(nominal::UserDefinedOpaqueTypeIdData(id, _)),
            ) = &nominal_type.nominal_id
                && id.0.source() == Some(cx.file())
                && let nominal::UnderlyingT::OpaqueWithLocal { t } = &nominal_type.underlying_t =>
        {
            Some(t.dupe())
        }
        _ => None,
    }
}

/// A property as subtyping compares it with an indexer: an optional property with its declared type.
fn field_for_indexer(p: &Property) -> PropertyType {
    property::strip_optional(property::property_type(p))
}

/// The variance subtyping compares a type argument at: an unannotated type parameter is invariant,
/// but covariant in TypeScript (`type_app_variance_check`).
fn unannotated_variance(polarity: Option<Polarity>, strictness: TypeStrictnessKind) -> Polarity {
    match polarity {
        Some(p) => p,
        None if strictness.is_typescript_loose() => Polarity::Positive,
        None => Polarity::Neutral,
    }
}

/// The coarse shape of a type, used to pick the members of a union that an argument can match.
#[derive(PartialEq, Eq)]
enum Head {
    Num,
    Str,
    Bool,
    BigInt,
    Null,
    Void,
    TsVoid,
    Symbol,
    Fun,
    Obj,
    Arr,
    Inst(ALocId),
    Class,
    Other,
}

impl Head {
    /// Whether a type of this head may be a subtype of one of head `other`: a primitive only of
    /// the same primitive (and `undefined` of TypeScript's `void`), a structure only of a
    /// structure.
    fn may_match(&self, other: &Head) -> bool {
        let structure = |h: &Head| {
            matches!(
                h,
                Head::Fun | Head::Obj | Head::Arr | Head::Inst(_) | Head::Class
            )
        };
        match (self, other) {
            (Head::Other, _) | (_, Head::Other) => true,
            (a, b) if structure(a) => structure(b),
            (Head::Void, Head::TsVoid) => true,
            (a, b) => a == b,
        }
    }
}

/// A pair that the walk compares structurally, for the nesting limit.
#[derive(Clone, PartialEq)]
enum Nesting {
    /// A pair of classes, `None` for an object.
    Classes(Option<ALocId>, Option<ALocId>),
    /// A pair of type aliases, compared by their expansions.
    Aliases(poly::Id, poly::Id),
}

struct Walker<'e> {
    env: &'e FlowJsEnv,
    /// The depth trace of the flow the walk is part of, under which it concretizes.
    trace: Option<DepthTrace>,
    /// The level of the constraint cache that keeps the entries of the solve's flows without
    /// errors.
    preserve: usize,
    /// The location of the call being solved, which decides how a solution is generalized.
    call_loc: ALoc,
    vars: BTreeMap<SubstName, Bounds>,
    depth: u32,
    seen: BTreeMap<(usize, usize), (Type, Type)>,
    /// The changes to `seen` in order, so that a snapshot is restored by undoing those made since.
    seen_log: Vec<SeenChange>,
    markers_cache: std::cell::RefCell<BTreeMap<usize, (Type, BTreeSet<SubstName>)>>,
    /// The pairs walked so far, including those of walks that were undone.
    steps: usize,
    /// Whether an invariant position records a lower and an upper bound rather than an exact one.
    soft_exact: bool,
    /// The expansions of the type applications met so far, so that an application met again is
    /// expanded to the same type, which the walk has seen.
    expand_cache: std::cell::RefCell<BTreeMap<usize, (Type, Type)>>,
    /// The type applications expanded above, by the address of their expansion.
    expanded_from: std::cell::RefCell<BTreeMap<usize, Type>>,
    /// The ancestors of instances walked so far, keyed by the address of `InstanceTInner`.
    ancestors_cache: std::cell::RefCell<BTreeMap<usize, Rc<[Ancestor]>>>,
    /// Pairs whose evidence depends on the solution of other markers (a conditional type whose
    /// check type mentions an unsolved marker), walked again after the other arguments, each with
    /// `contravariant` as it was.
    deferred: Vec<(Type, Type, bool)>,
    second_pass: bool,
    /// Spreads of a marker against an object whose other operands have markers inside, walked
    /// again at the end of the walk: if the marker has evidence by then, the spread is evaluated
    /// with it and walked against the object.
    pending_spreads: Vec<(Type, Type, bool)>,
    spreads_pass: bool,
    /// The pairs that the walk is comparing structurally, with how deeply their type arguments
    /// nest on each side.
    nesting: Vec<(Nesting, usize, usize)>,
    /// The defaults of the markers' type parameters, for fixing a marker without evidence.
    defaults: BTreeMap<SubstName, Type>,
    /// The bounds of the markers' type parameters, with the markers in place of the type
    /// parameters, for the ones that bound anything.
    bounds: BTreeMap<SubstName, Type>,
    /// Signature body and substituted tparam bounds for lazily computing `key_markers`.
    key_marker_sources: Vec<Type>,
    /// Markers that appear as computed keys in the signature or bounds (e.g. `Map[K]`),
    /// populated lazily on first literal-bearing query.
    key_markers: Option<BTreeSet<SubstName>>,
    /// Memoized bound literal checks for `solution_so_far`, keyed by `(addr(l), addr(bound))`.
    solution_bound_checks: HashMap<(usize, usize), (Type, Type, ALocSet)>,
    /// Set while the return type is walked against the hint.
    in_hint: bool,
    /// Set while the solution of a type parameter is walked against its bound.
    in_bound: bool,
    /// Set while the arguments other than generic values are walked.
    in_args: bool,
    /// Set where tsc infers from the upper bound of a pair rather than the lower one: where the walk
    /// swaps the sides of a pair, as a parameter type, as `inferFromContravariantTypes` flips
    /// `contravariant` (tsgo `internal/checker/inference.go`), and in the result against the
    /// hint, which tsc infers from to the return type.
    contravariant: bool,
    /// AST location and syntactic inline kind of the currently walked direct call argument.
    current_loc: Option<ArgLoc>,
    /// The props of object literal arguments that are generic values, with the props they flow
    /// to and their inline field AST loc (if any), walked with the arguments that are generic
    /// values.
    generic_props: Vec<(Property, Property, Option<ArgLoc>)>,
    /// The type parameters the markers stand for.
    tparams: BTreeMap<SubstName, TypeParam>,
    /// The pairs `l <: [...prefix, ...T]` met, for the literals they need precise.
    spread_tuple_pairs: Vec<(Type, Type)>,
    /// The markers that a part of the arguments or of the hint reaches: those given a bound, even
    /// one that is dropped, the bare members of a union met, and those of a pair that the walk gives
    /// up on or that neither the pairs met inside it nor the parts of it that `l` lacks, such as an
    /// absent optional property, account for (see `walk`), and those that a placeholder for a
    /// reached type parameter meets. Undoing a walk keeps them.
    reached: BTreeSet<SubstName>,
    /// For each pair being walked, innermost last, the markers that the pairs met inside it and the
    /// parts of it that `l` lacks account for.
    accounted: Vec<BTreeSet<SubstName>>,
    /// Whether the solve reads `reached`: for a polymorphic type that TypeScript declares, and
    /// outside checking mode.
    track_reached: bool,
    /// Set while an argument that isn't typed yet is walked (see `walk_arg`).
    untyped_arg: bool,
    /// Whether the pair being walked records what it reaches (see `walk`).
    own_reach: bool,
    /// Whether each marker collects all the lower bounds that the flows of the pair would give it,
    /// as in `bounds_of_subtyping`, rather than standing for a type parameter, whose bounds pin one
    /// solution that the call is checked with after. These bounds go unchecked, so the walk records
    /// what those flows would: a type with placeholders is a lower bound like any other, a
    /// placeholder flows in as `any` does, every member of a union that matches gives evidence, and
    /// a rest parameter receives what the spread of the arguments makes.
    collect_all_bounds: bool,
    /// Set while `walk_matching_union_member` is speculatively testing later union members after
    /// an uninformative `unknown` or `empty` upper bound, to bound lookahead depth to one level.
    in_vacuous_lookahead: bool,
}

/// The arguments of a call from its first spread of unknown length on.
struct Tail {
    /// The types of the elements, each of which may be at any position.
    elems: Vec<Type>,
    /// The spread array, when it is all there is.
    array: Option<Type>,
}

/// The type of the arguments a rest parameter receives when a spread of unknown length is among
/// them: an array of their elements.
fn mk_array(reason: &Reason, ts: Vec<Type>) -> Type {
    let elem_t = type_util::union_of_ts(reason.dupe(), ts, None);
    Type::new(TypeInner::DefT(
        reason.dupe(),
        DefT::new(DefTInner::ArrT(Rc::new(ArrType::ArrayAT(Box::new(
            ArrayATData {
                react_dro: None,
                elem_t,
                tuple_view: None,
                strictness_kind: TypeStrictnessKind::Flow,
                literal: ArrLiteral::Literal,
                fresh: true,
            },
        ))))),
    ))
}

/// The type of the arguments a rest parameter receives: an array with a tuple view, as the call
/// gives it. The elements of an array of unknown length spread at their end are the view's rest
/// element, and without other arguments there is no view.
fn mk_tuple(reason: &Reason, ts: Vec<Type>, rest: Option<Type>, literal: bool) -> Type {
    if ts.is_empty()
        && let Some(rest) = rest
    {
        return mk_array(reason, vec![rest]);
    }
    let n = ts.len() as i32;
    let elements: Vec<TupleElement> = ts
        .iter()
        .map(|t| {
            type_util::mk_tuple_element(
                type_util::reason_of_t(t).dupe(),
                t.dupe(),
                None,
                false,
                Polarity::Neutral,
            )
        })
        .collect();
    let rest = rest.map(|t| {
        type_util::mk_tuple_element(
            type_util::reason_of_t(&t).dupe(),
            t,
            None,
            false,
            Polarity::Neutral,
        )
    });
    let ts = ts
        .into_iter()
        .chain(rest.iter().map(|e| e.t.dupe()))
        .collect();
    let elem_t = type_util::union_of_ts(reason.dupe(), ts, None);
    Type::new(TypeInner::DefT(
        reason.dupe(),
        DefT::new(DefTInner::ArrT(Rc::new(ArrType::ArrayAT(Box::new(
            ArrayATData {
                react_dro: None,
                elem_t,
                tuple_view: Some(TupleView {
                    kind: TupleViewKind::RestArguments,
                    elements: elements.into(),
                    arity: (n, n),
                    inexact: false,
                    rest,
                }),
                strictness_kind: TypeStrictnessKind::Flow,
                literal: ArrLiteral::of_literal(literal),
                fresh: true,
            },
        ))))),
    ))
}

/// A change to `seen`, which `restore` undoes.
enum SeenChange {
    Added((usize, usize)),
    Removed((usize, usize), (Type, Type)),
}

/// The state of a walk, to try a member of a union and undo it.
struct Snapshot {
    vars: BTreeMap<SubstName, Bounds>,
    seen_len: usize,
    deferred: Vec<(Type, Type, bool)>,
    pending_spreads: Vec<(Type, Type, bool)>,
    spread_tuple_pairs: Vec<(Type, Type)>,
    generic_props_len: usize,
}

/// Finds the markers in a type. An instance has them only through its type arguments, so its
/// members (often a large library class) are not visited.
struct MarkerVisitor<'a> {
    names: &'a BTreeMap<SubstName, Bounds>,
    /// The markers of each type visited.
    cache: &'a mut BTreeMap<usize, (Type, BTreeSet<SubstName>)>,
    found: BTreeSet<SubstName>,
}

impl MarkerVisitor<'_> {
    /// Whether the type variable `id` may have been made after some marker. The comparison wraps,
    /// as the ids do.
    fn made_after_markers(&self, id: i32) -> bool {
        self.names.keys().any(|name| match name.deref() {
            SubstNameInner::Id(marker, _) => id.wrapping_sub(*marker) > 0,
            _ => true,
        })
    }
}

impl TypeVisitor<()> for MarkerVisitor<'_> {
    fn type_<'cx>(&mut self, cx: &mut Context<'cx>, pole: Polarity, _acc: (), t: &Type) {
        if type_util::is_atomic_leaf_type(t) {
            return;
        }
        // A marker of an undone walk is no longer one.
        if let Some((_, markers)) = self.cache.get(&addr(t)) {
            if !markers.is_empty() {
                let names = self.names;
                self.found.extend(
                    markers
                        .iter()
                        .filter(|name| names.contains_key(*name))
                        .duped(),
                );
            }
            return;
        }
        let outer = std::mem::take(&mut self.found);
        match t.deref() {
            TypeInner::GenericT(deref!(GenericTData { name, .. }))
                if self.names.contains_key(name) =>
            {
                self.found.insert(name.dupe());
            }
            TypeInner::DefT(_, d)
                if let DefTInner::InstanceT(i) = d.deref()
                    && i.inst.class_name.is_some()
                    && !matches!(
                        i.inst.inst_kind,
                        InstanceKind::InterfaceKind { inline: true, .. }
                    ) =>
            {
                for (_, _, t, _) in i.inst.type_args.iter() {
                    self.type_(cx, pole, (), t);
                }
            }
            TypeInner::ThisInstanceT(d)
                if !matches!(
                    d.instance.inst.inst_kind,
                    InstanceKind::InterfaceKind { inline: true, .. }
                ) =>
            {
                for (_, _, t, _) in d.instance.inst.type_args.iter() {
                    self.type_(cx, pole, (), t);
                }
            }
            // A type variable resolved to an instance, such as the `this` of a fixed instance, has
            // the markers of the instance's type arguments. One made before the markers, whose ids
            // come from the same counter, can't have them.
            TypeInner::OpenT(tvar) if self.made_after_markers(tvar.id() as i32) => {
                if let constraint::Constraints::FullyResolved(s) =
                    cx.find_constraints(tvar.id() as i32)
                    && let s = s.clone()
                    && let resolved = cx.force_fully_resolved_tvar(&s)
                    && let TypeInner::DefT(_, d) = resolved.deref()
                    && let DefTInner::InstanceT(i) = d.deref()
                    && i.inst.class_name.is_some()
                {
                    for (_, _, t, _) in i.inst.type_args.iter() {
                        self.type_(cx, pole, (), t);
                    }
                }
            }
            _ => type_visitor::type_default(self, cx, pole, (), t),
        }
        let markers = std::mem::replace(&mut self.found, outer);
        if !markers.is_empty() {
            self.found.extend(markers.iter().duped());
        }
        self.cache.insert(addr(t), (t.dupe(), markers));
    }
}

/// Why `method_type_of` finds no method.
enum NoMethod {
    NotAnObject,
    Static,
    OfFunction,
    OfGenericValue,
    NotReadable,
}

enum Ancestor {
    Instance(InstanceT),
    Obj(Rc<ObjType>),
    Any(Type),
}

impl Ancestor {
    fn as_instance(&self) -> Option<&InstanceT> {
        match self {
            Ancestor::Instance(i) => Some(i),
            Ancestor::Obj(_) | Ancestor::Any(_) => None,
        }
    }

    fn call_t(&self) -> Option<i32> {
        match self {
            Ancestor::Instance(i) => i.inst.inst_call_t,
            Ancestor::Obj(o) => o.call_t,
            Ancestor::Any(_) => None,
        }
    }

    fn construct_t(&self) -> Option<i32> {
        match self {
            Ancestor::Instance(i) => i.inst.inst_construct_t,
            Ancestor::Obj(_) | Ancestor::Any(_) => None,
        }
    }
}

impl NoMethod {
    fn why(&self) -> &'static str {
        match self {
            NoMethod::NotAnObject => "receiver is not an object",
            NoMethod::Static => "static method",
            NoMethod::OfFunction => "method of a function",
            NoMethod::OfGenericValue => "method of a generic value",
            NoMethod::NotReadable => "method is not readable",
        }
    }
}

/// What the reversal of a destructor bounds.
enum ReversalTarget {
    Marker(SubstName),
    /// An operand of a spread that is a spread with markers inside.
    Spread(Type),
}

/// The address of a type, to key caches on: types are compared by identity, and the cache keeps
/// each type it keys on alive.
fn addr(t: &Type) -> usize {
    std::ptr::from_ref::<TypeInner>(t) as usize
}

impl<'cx> flow_js::Concretizer<'cx> for Walker<'_> {
    fn should_evaluate(&self, head: &Type) -> bool {
        // Follow indirections one step at a time so each destructor is checked before
        // evaluation can replace a marker with its bound.
        !matches!(head.deref(), TypeInner::OpenT(_) | TypeInner::AnnotT(..))
            && !self.reaches_marker(head)
    }
}

impl<'e> Walker<'e> {
    fn new(
        env: &'e FlowJsEnv,
        trace: Option<DepthTrace>,
        preserve: usize,
        call_loc: ALoc,
        names: impl IntoIterator<Item = SubstName>,
    ) -> Self {
        Walker {
            env,
            trace,
            preserve,
            call_loc,
            vars: names.into_iter().map(|n| (n, Bounds::default())).collect(),
            depth: 0,
            seen: BTreeMap::new(),
            seen_log: Vec::new(),
            markers_cache: std::cell::RefCell::new(BTreeMap::new()),
            steps: 0,
            soft_exact: false,
            expand_cache: std::cell::RefCell::new(BTreeMap::new()),
            expanded_from: std::cell::RefCell::new(BTreeMap::new()),
            ancestors_cache: std::cell::RefCell::new(BTreeMap::new()),
            deferred: Vec::new(),
            second_pass: false,
            pending_spreads: Vec::new(),
            spreads_pass: false,
            nesting: Vec::new(),
            defaults: BTreeMap::new(),
            bounds: BTreeMap::new(),
            key_marker_sources: Vec::new(),
            key_markers: None,
            solution_bound_checks: HashMap::new(),
            tparams: BTreeMap::new(),
            spread_tuple_pairs: Vec::new(),
            reached: BTreeSet::new(),
            accounted: Vec::new(),
            track_reached: false,
            untyped_arg: false,
            own_reach: true,
            in_hint: false,
            in_bound: false,
            in_args: false,
            contravariant: false,
            current_loc: None,
            generic_props: Vec::new(),
            collect_all_bounds: false,
            in_vacuous_lookahead: false,
        }
    }

    /// A pair the walk can't read evidence from but that mentions markers: the solve keeps the
    /// evidence it has, and the walk goes on. The pair reaches the markers it mentions.
    fn give_up<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        what: &str,
        l: &Type,
        u: &Type,
    ) -> Result<(), FlowJsException> {
        log(cx, || {
            format!(
                "Implicit instantiation walk gives up ({}): {} <: {}",
                what,
                flow_typing_debug::dump_t(Some(1), cx, l),
                flow_typing_debug::dump_t(Some(1), cx, u)
            )
        });
        self.reach(cx, l, u);
        Ok(())
    }

    /// Records that the pair `l <: u` reaches the markers it mentions.
    fn reach<'cx>(&mut self, cx: &mut Context<'cx>, l: &Type, u: &Type) {
        if !self.tracks_reach() || !self.own_reach {
            return;
        }
        let markers = self.markers_in(cx, l);
        self.reached.extend(markers);
        let markers = self.markers_in(cx, u);
        self.reached.extend(markers);
    }

    /// Records that the pair being walked reaches the marker `name`.
    fn reach_marker(&mut self, name: &SubstName) {
        if self.own_reach {
            self.reached.insert(name.dupe());
        }
    }

    /// Whether the solve reads `reached` and some marker is not reached yet. Once all are, they
    /// stay reached.
    fn tracks_reach(&self) -> bool {
        self.track_reached && self.reached.len() < self.vars.len()
    }

    /// Records that a type met these members of a union. TypeScript infers to a bare type
    /// parameter among them whatever the other members match, so the bare markers are reached.
    fn reach_bare_members<'a>(&mut self, members: impl Iterator<Item = &'a Type>) {
        if !self.own_reach {
            return;
        }
        let names: Vec<SubstName> = members.filter_map(|m| self.marker_of(m)).collect();
        self.reached.extend(names);
    }

    /// Records that the pair being walked accounts for the markers of `t`: a pair met inside it
    /// mentions them, or `l` lacks the part of it they are in, such as an absent optional property,
    /// which reaches nothing.
    fn account<'cx>(&mut self, cx: &mut Context<'cx>, t: &Type) {
        if self.accounted.is_empty() || !self.tracks_reach() {
            return;
        }
        let markers = self.markers_in(cx, t);
        if let Some(accounted) = self.accounted.last_mut() {
            accounted.extend(markers);
        }
    }

    /// Records that a tuple of `n` elements lacks the elements of the tuple `elements` past them.
    fn lacks_elements<'cx>(&mut self, cx: &mut Context<'cx>, n: usize, elements: &[TupleElement]) {
        for e in elements.iter().skip(n) {
            self.account(cx, &e.t);
        }
    }

    /// The deferred pairs, at the end of a walk, and then the pending spreads.
    fn walk_deferred<'cx>(&mut self, cx: &mut Context<'cx>) -> Result<(), FlowJsException> {
        self.walk_deferred_pairs(cx)?;
        let spreads = std::mem::take(&mut self.pending_spreads);
        self.spreads_pass = true;
        let result = self.walk_again(cx, spreads);
        self.spreads_pass = false;
        result
    }

    /// The deferred pairs, also before the generic values among the props of an object.
    fn walk_deferred_pairs<'cx>(&mut self, cx: &mut Context<'cx>) -> Result<(), FlowJsException> {
        self.second_pass = true;
        let deferred = std::mem::take(&mut self.deferred);
        self.walk_again(cx, deferred)
    }

    fn walk_again<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        pairs: Vec<(Type, Type, bool)>,
    ) -> Result<(), FlowJsException> {
        for (l, u, contravariant) in pairs {
            let key = (addr(&l), addr(&u));
            if let Some(pair) = self.seen.remove(&key) {
                self.seen_log.push(SeenChange::Removed(key, pair));
            }
            let prev = std::mem::replace(&mut self.contravariant, contravariant);
            let walked = self.walk(cx, &l, &u);
            self.contravariant = prev;
            walked?;
        }
        Ok(())
    }

    fn marker_of(&self, t: &Type) -> Option<SubstName> {
        match t.deref() {
            TypeInner::GenericT(deref!(GenericTData { name, .. }))
                if self.vars.contains_key(name) =>
            {
                Some(name.dupe())
            }
            _ => None,
        }
    }

    /// The markers that occur in `t`. Each type visited is remembered with its markers, so that
    /// the walk, which asks again at every level, visits each type once.
    fn markers_in<'cx>(&self, cx: &mut Context<'cx>, t: &Type) -> BTreeSet<SubstName> {
        let mut cache = self.markers_cache.borrow_mut();
        let mut visitor = MarkerVisitor {
            names: &self.vars,
            cache: &mut cache,
            found: BTreeSet::new(),
        };
        visitor.type_(cx, Polarity::Positive, (), t);
        visitor.found
    }

    /// Whether `t` mentions a marker.
    fn mentions<'cx>(&self, cx: &mut Context<'cx>, t: &Type) -> bool {
        !self.markers_in(cx, t).is_empty()
    }

    /// A bound as subtyping would see it: a `this`-abstracted instance is fixed first.
    fn normalize<'cx>(&self, cx: &mut Context<'cx>, t: &Type) -> Type {
        match t.deref() {
            TypeInner::ThisInstanceT(d) => flow_js_utils::fix_this_instance(
                cx,
                d.reason.dupe(),
                d.reason.dupe(),
                &d.instance,
                d.is_this,
                d.subst_name.dupe(),
            ),
            _ => t.dupe(),
        }
    }

    fn with_current_loc<T>(&mut self, loc: Option<ArgLoc>, f: impl FnOnce(&mut Self) -> T) -> T {
        let prev = std::mem::replace(&mut self.current_loc, loc);
        let result = f(self);
        self.current_loc = prev;
        result
    }

    fn current_inline_kind(&self) -> InlineArgKind {
        self.current_loc
            .as_ref()
            .map_or(InlineArgKind::None, |(_, kind)| *kind)
    }

    fn current_aloc(&self) -> Option<ALoc> {
        self.current_loc.as_ref().map(|(loc, _)| loc.dupe())
    }

    /// Runs `f`, which walks a pair with its sides swapped.
    fn flipped<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        self.contravariant = !self.contravariant;
        let result = f(self);
        self.contravariant = !self.contravariant;
        result
    }

    fn add_lower<'cx>(&mut self, cx: &mut Context<'cx>, name: &SubstName, t: &Type) {
        self.add_lower_at(cx, name, t, Priority::Direct);
    }

    fn add_lower_at<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        name: &SubstName,
        t: &Type,
        priority: Priority,
    ) {
        self.reach_marker(name);
        let Some(t) = &through_tvars(cx, t) else {
            return;
        };
        // A type with placeholders, such as the parameter of a call whose type arguments aren't
        // solved yet, is no evidence for a type parameter. When collecting all bounds, it is a
        // bound like any other, so that a hint made of it stays partial rather than failing.
        if !self.collect_all_bounds && flow_js_utils::tvar_visitors::has_placeholders(cx, t) {
            // As in the flow-based solve, the members of a union are bounds one by one, so the
            // members that are placeholders drop out. A maybe type (a union with `null` and
            // `void` members, as `?T` is) whose other members all drop out drops out whole, as
            // they would.
            let resolved = self.resolve(cx, t);
            if let TypeInner::UnionT(r, rep) = resolved.deref() {
                let members: Vec<Type> = rep
                    .members_iter()
                    .filter(|m| !flow_js_utils::tvar_visitors::has_placeholders(cx, m))
                    .duped()
                    .collect();
                let maybe_placeholder = type_util::is_maybe_union(&resolved)
                    && members.iter().all(|m| is_nullish(m, true));
                if !members.is_empty()
                    && members.len() < rep.members_iter().count()
                    && !maybe_placeholder
                {
                    let t = type_util::union_of_ts(r.dupe(), members, None);
                    self.add_lower_at(cx, name, &t, priority);
                }
            }
            return;
        }
        // An expansion that reaches a marker is recorded as the type application it expanded, which
        // later checks compare by its type arguments rather than by expanding it again.
        let t = self.unexpanded(cx, t);
        let t = &self.normalize(cx, &t);
        log(cx, || {
            format!(
                "Implicit instantiation walk: {} :> {}",
                name.string_of_subst_name(),
                flow_typing_debug::dump_t(Some(2), cx, t)
            )
        });
        let record_targ_loc = priority == Priority::Direct
            && !self.in_bound
            && !is_unconstraining_targ_loc_bound(cx, t);
        let bounds = self.vars.get_mut(name).expect("marker should have bounds");
        add_bound(&mut bounds.lower, t, priority);
        if record_targ_loc {
            let loc = self.current_aloc();
            self.vars
                .get_mut(name)
                .expect("marker should have bounds")
                .lower_targ_loc
                .record(loc.as_ref());
        }
    }

    /// The type application that `t` is the expansion of, through expansions of expansions, or `t`
    /// itself.
    fn unexpanded<'cx>(&self, cx: &mut Context<'cx>, t: &Type) -> Type {
        let mut t = t.dupe();
        while let Some(app) = (self.expanded_from.borrow().get(&addr(&t)).map(Dupe::dupe))
            .or_else(|| (cx.type_app_expansions_mut().expanded_from.get(&addr(&t))).map(Dupe::dupe))
        {
            t = app;
        }
        t
    }

    fn add_exact<'cx>(&mut self, cx: &mut Context<'cx>, name: &SubstName, t: &Type) {
        self.reach_marker(name);
        // A placeholder itself unifies with nothing, unlike a type variable that holds one.
        let unifies = !is_placeholder(t);
        if through_tvars(cx, t).is_none() {
            return;
        }
        if !self.collect_all_bounds && flow_js_utils::tvar_visitors::has_placeholders(cx, t) {
            if !self.soft_exact && unifies {
                let bounds = self.vars.get_mut(name).expect("marker should have bounds");
                bounds.placeholder.get_or_insert_with(|| t.dupe());
            }
            return;
        }
        if self.soft_exact {
            self.add_lower_at(cx, name, t, Priority::Soft);
            self.add_upper_at(cx, name, t, Priority::Soft);
            return;
        }
        log(cx, || {
            format!(
                "Implicit instantiation walk: {} == {}",
                name.string_of_subst_name(),
                flow_typing_debug::dump_t(Some(2), cx, t)
            )
        });
        let bounds = self.vars.get_mut(name).expect("marker should have bounds");
        if !bounds.exact.iter().any(|b| b.ptr_eq(t)) {
            bounds.exact.push(t.dupe());
        }
        if !self.in_bound {
            let loc = self.current_aloc();
            let bounds = self.vars.get_mut(name).expect("marker should have bounds");
            bounds.lower_targ_loc.record(loc.as_ref());
            bounds.upper_targ_loc.record(loc.as_ref());
        }
    }

    /// An invariant position: unify a bare marker with a type that mentions no marker, as the
    /// flow-based solve does, and otherwise walk both ways.
    fn walk_invariant<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        l: &Type,
        u: &Type,
    ) -> Result<(), FlowJsException> {
        if let Some(name) = self.marker_of(u)
            && !self.mentions(cx, l)
            && !is_placeholder(l)
        {
            self.add_exact(cx, &name, l);
            return Ok(());
        }
        if let Some(name) = self.marker_of(l)
            && !self.mentions(cx, u)
            && !is_placeholder(u)
        {
            self.add_exact(cx, &name, u);
            return Ok(());
        }
        // As unification unifies two function types with as many parameters receiver by receiver
        // and parameter by parameter, so that a marker met there is exact.
        let (lr, ur) = (self.resolve(cx, l), self.resolve(cx, u));
        if let (TypeInner::DefT(_, ld), TypeInner::DefT(_, ud)) = (lr.deref(), ur.deref())
            && let (DefTInner::FunT(_, lf), DefTInner::FunT(_, uf)) = (ld.deref(), ud.deref())
            && lf.type_guard.is_none()
            && uf.type_guard.is_none()
            && lf.params.len() == uf.params.len()
        {
            return self.with_current_loc(None, |this| {
                let lthis = type_util::this_for_unification(lf);
                let uthis = type_util::this_for_unification(uf);
                this.walk_invariant(cx, &lthis, &uthis)?;
                for (lp, up) in lf.params.iter().zip(uf.params.iter()) {
                    this.walk_invariant_slots(cx, (&lp.t, lp.optional), (&up.t, up.optional))?;
                }
                this.walk_invariant(cx, &lf.return_t, &uf.return_t)
            });
        }
        // As unification unifies two tuples element by element, each element with its own
        // optionality.
        if let (TypeInner::DefT(_, ld), TypeInner::DefT(_, ud)) = (lr.deref(), ur.deref())
            && let (DefTInner::ArrT(la), DefTInner::ArrT(ua)) = (ld.deref(), ud.deref())
            && let (ArrType::TupleAT(lt), ArrType::TupleAT(ut)) = (la.deref(), ua.deref())
        {
            return self.with_current_loc(None, |this| {
                let pairs: Vec<(TupleElement, TupleElement)> = lt
                    .elements
                    .iter()
                    .chain(&lt.rest)
                    .zip(ut.elements.iter().chain(&ut.rest))
                    .map(|(l, u)| (l.clone(), u.clone()))
                    .collect();
                for (l, u) in pairs {
                    this.walk_invariant_slots(cx, (&l.t, l.optional), (&u.t, u.optional))?;
                }
                Ok(())
            });
        }
        self.walk(cx, l, u)?;
        self.flipped(|this| this.walk(cx, u, l))
    }

    /// Two slots, as unification compares them (`unify_slots`): two required slots are invariant,
    /// and otherwise each slot's values go into the other slot.
    fn walk_invariant_slots<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        (l, lopt): (&Type, bool),
        (u, uopt): (&Type, bool),
    ) -> Result<(), FlowJsException> {
        if !lopt && !uopt {
            return self.walk_invariant(cx, l, u);
        }
        if lopt == uopt && l == u {
            return Ok(());
        }
        self.walk_slot(cx, (l, lopt), (u, uopt))?;
        self.flipped(|this| this.walk_slot(cx, (u, uopt), (l, lopt)))
    }

    /// The values of one slot flowing into another, as `flow_slot` does: only the declared type
    /// meets an optional slot, which holds `undefined` anyway, and a slot of the same type fits.
    fn walk_slot<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        (l, lopt): (&Type, bool),
        (u, uopt): (&Type, bool),
    ) -> Result<(), FlowJsException> {
        if !uopt {
            return self.walk(cx, &type_util::slot_value_t(l, lopt), u);
        }
        if l.ptr_eq(u) {
            return Ok(());
        }
        self.walk_to_optional(cx, l, u)
    }

    fn add_upper<'cx>(&mut self, cx: &mut Context<'cx>, name: &SubstName, t: &Type) {
        self.add_upper_at(cx, name, t, Priority::Direct);
    }

    fn add_upper_at<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        name: &SubstName,
        t: &Type,
        priority: Priority,
    ) {
        self.reach_marker(name);
        let Some(t) = &through_tvars(cx, t) else {
            return;
        };
        if flow_js_utils::tvar_visitors::has_placeholders(cx, t) {
            return;
        }
        log(cx, || {
            format!(
                "Implicit instantiation walk: {} <: {}",
                name.string_of_subst_name(),
                flow_typing_debug::dump_t(Some(2), cx, t)
            )
        });
        let priority = match priority {
            Priority::Direct if self.in_bound => Priority::Bound,
            Priority::Reversal if self.in_bound => Priority::BoundReversal,
            priority => priority,
        };
        let record_targ_loc = priority == Priority::Direct
            && !self.in_bound
            && !is_unconstraining_targ_loc_bound(cx, t);
        let bounds = self.vars.get_mut(name).expect("marker should have bounds");
        add_bound(&mut bounds.upper, t, priority);
        if record_targ_loc {
            let loc = self.current_aloc();
            self.vars
                .get_mut(name)
                .expect("marker should have bounds")
                .upper_targ_loc
                .record(loc.as_ref());
        }
    }

    /// Follows tvars and annotations to the type they stand for.
    fn resolve<'cx>(&self, cx: &mut Context<'cx>, t: &Type) -> Type {
        cx.find_resolved(t)
    }

    /// `t` resolved as a lower bound: as in subtyping, an annotation repositions the object,
    /// function, class or other definition it stands for, which flows out of the annotated site.
    fn resolve_lower<'cx>(&self, cx: &mut Context<'cx>, t: &Type) -> Type {
        let first = cx.find_resolved_open_t(t).into_type();
        let TypeInner::AnnotT(_r, inner, _use_desc) = first.deref() else {
            return first;
        };
        cx.find_resolved(inner)
    }

    /// Walks a position of the given variance. An invariant one is unified, as subtyping does.
    fn walk_by_polarity<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        l: &Type,
        u: &Type,
        polarity: Polarity,
    ) -> Result<(), FlowJsException> {
        match polarity {
            Polarity::Positive => self.walk(cx, l, u),
            Polarity::Negative => self.flipped(|this| this.walk(cx, u, l)),
            Polarity::Neutral => self.walk_invariant(cx, l, u),
        }
    }

    /// Records what `l <: u` says about the markers.
    ///
    /// The markers of the pair that neither the pairs met inside it nor the parts of it that `l`
    /// lacks account for are reached: the walk read them some other way, by evaluating a
    /// destructor, choosing among the members of a union, or not at all.
    ///
    /// In an argument that isn't typed yet (see `walk_arg`), a pair with a side that has
    /// placeholders, none for a reached type parameter, reaches nothing itself: tsc instantiates
    /// the contextual type of an argument before it infers from what is not typed yet. The pairs
    /// met inside it reach what they reach.
    fn walk<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        l: &Type,
        u: &Type,
    ) -> Result<(), FlowJsException> {
        let untyped = |cx: &mut Context<'cx>, t: &Type| {
            flow_js_utils::tvar_visitors::has_placeholders(cx, t)
                && !flow_js_utils::tvar_visitors::has_reached_placeholders(cx, t)
        };
        let own_reach = !self.untyped_arg || !(untyped(cx, l) || untyped(cx, u));
        let own_reach = std::mem::replace(&mut self.own_reach, own_reach);
        let result = self.walk_pair(cx, l, u);
        self.own_reach = own_reach;
        result
    }

    fn walk_pair<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        l: &Type,
        u: &Type,
    ) -> Result<(), FlowJsException> {
        if self.depth > MAX_DEPTH {
            return self.give_up(cx, "depth limit", l, u);
        }
        // A placeholder, or a type variable that holds one, gives no evidence. One that stands for
        // a type parameter of an enclosing call that something reaches reaches what it meets, as
        // TypeScript infers from that type parameter's inferences. Any other reaches nothing, as
        // TypeScript infers nothing from `NoInfer<T>` or from an outer type parameter without
        // inferences.
        let placeholders = [l, u].map(|t| match through_tvars(cx, t)?.deref() {
            TypeInner::PlaceholderT(data) => Some(data.reached),
            _ => None,
        });
        if placeholders.iter().any(Option::is_some) {
            if placeholders.contains(&Some(true)) {
                self.reach(cx, l, u);
            } else {
                self.account(cx, l);
                self.account(cx, u);
            }
            if self.collect_all_bounds {
                if placeholders[0].is_some() {
                    self.propagate_any(cx, l, u, true);
                } else {
                    self.propagate_any(cx, u, l, false);
                }
            }
            return Ok(());
        }
        if let Some(name) = self.marker_of(u) {
            match self.marker_of(l) {
                // When collecting all bounds, a destructor flows in as what it evaluates to, as its
                // evaluation flows the result. An annotation flows in as it is.
                None if self.collect_all_bounds
                    && let Some(t) = through_tvars(cx, l)
                    && let TypeInner::EvalT { .. } = t.deref() =>
                {
                    let l = self.evaluated(cx, &t)?;
                    self.add_lower(cx, &name, &l);
                }
                None => self.add_lower(cx, &name, l),
                Some(lname) => {
                    self.reach_marker(&name);
                    self.reach_marker(&lname);
                }
            }
            return Ok(());
        }
        if let Some(name) = self.marker_of(l) {
            self.add_upper(cx, &name, u);
            return Ok(());
        }
        // `empty` is a subtype of anything, which subtyping finds at once (`empty_success`) for
        // anything but a type variable: it gives evidence only to a bare marker, and reaches
        // nothing else.
        if matches!(l.deref(), TypeInner::DefT(_, d) if matches!(d.deref(), DefTInner::EmptyT)) {
            self.account(cx, u);
            return Ok(());
        }
        if !self.mentions(cx, u) && !self.mentions(cx, l) {
            return Ok(());
        }
        let key = (addr(l), addr(u));
        if self.seen.contains_key(&key) {
            self.account(cx, l);
            self.account(cx, u);
            return Ok(());
        }
        self.seen.insert(key, (l.dupe(), u.dupe()));
        self.seen_log.push(SeenChange::Added(key));
        // A walk that keeps finding new pairs, as speculation over recursive generic interfaces
        // can, stops with the evidence it has, as the flow-based solve stops at its own limits.
        self.steps += 1;
        if self.steps > MAX_STEPS {
            return self.give_up(cx, "step limit", l, u);
        }
        self.depth += 1;
        let tracking = self.tracks_reach();
        if tracking {
            self.accounted.push(BTreeSet::new());
        }
        let result = self.walk_structural(cx, l, u);
        self.depth -= 1;
        if tracking {
            let accounted = self.accounted.pop().unwrap_or_default();
            let mut markers = self.markers_in(cx, l);
            markers.extend(self.markers_in(cx, u));
            if self.own_reach {
                self.reached.extend(markers.difference(&accounted).duped());
            }
            if let Some(outer) = self.accounted.last_mut() {
                outer.extend(markers);
            }
        }
        result
    }

    /// Records what `l` flowing into an optional slot of type `ui` says about the markers, as
    /// subtyping does for the union of the slot's values: `undefined` fits the slot, and the rest
    /// must fit `ui`.
    fn walk_to_optional<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        l: &Type,
        ui: &Type,
    ) -> Result<(), FlowJsException> {
        if self.depth > MAX_DEPTH {
            return self.give_up(cx, "depth limit", l, ui);
        }
        // A marker is bounded by `ui` or `undefined`.
        if self.marker_of(l).is_some() {
            return self.walk(cx, l, &type_util::slot_value_t(ui, true));
        }
        let l = self.resolve(cx, l);
        self.depth += 1;
        let result = self.walk_resolved_to_optional(cx, &l, ui);
        self.depth -= 1;
        result
    }

    fn walk_resolved_to_optional<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        l: &Type,
        ui: &Type,
    ) -> Result<(), FlowJsException> {
        match l.deref() {
            // A destructor is evaluated first, and its result meets the slot whole, as in subtyping.
            TypeInner::EvalT { .. } => {
                self.walk_from_eval(cx, l, &type_util::slot_value_t(ui, true))
            }
            // As in subtyping, an opaque type stands for its underlying type in the file that
            // defines it.
            TypeInner::NominalT { .. } if let Some(t) = local_underlying(cx, l) => {
                self.walk_to_optional(cx, &t, ui)
            }
            // A value read from an optional slot meets the slot as its declared type, as in
            // subtyping.
            TypeInner::UnionT(..) if let Some(lt) = type_util::optional_slot_type(l) => {
                self.walk_to_optional(cx, &lt, ui)
            }
            // As in subtyping: a union meets the slot whole, without its `undefined` members, when
            // the optimized union tells them apart; otherwise member by member.
            TypeInner::UnionT(reason, rep) => match nullish_members(cx, reason, rep, false) {
                Some(true) => {
                    let (filtered, _) = flow_js_utils::remove_predicate_from_union(
                        reason.dupe(),
                        cx,
                        |t| is_nullish(t, false),
                        rep,
                    );
                    self.walk(cx, &filtered, ui)
                }
                Some(false) => self.walk(cx, l, ui),
                None => {
                    let members: Vec<Type> = rep.members_iter().duped().collect();
                    for m in members {
                        self.walk_to_optional(cx, &m, ui)?;
                    }
                    Ok(())
                }
            },
            // An alias is expanded first, absorbing the `void` it stands for.
            TypeInner::TypeAppT(_) | TypeInner::ThisTypeAppT(_)
                if let Some(expanded) = self.expand_typeapp(cx, l)
                    && !matches!(expanded.deref(), TypeInner::DefT(_, d) if matches!(d.deref(), DefTInner::InstanceT(_))) =>
            {
                self.walk_to_optional(cx, &expanded, ui)
            }
            // `undefined` fits the slot: `ui` gets `empty`, as in subtyping.
            _ if matches!(self.head(cx, l), Head::Void) => {
                let empty = empty_t::why(type_util::reason_of_t(l).dupe());
                self.walk(cx, &empty, ui)
            }
            // The members of the bound of a generic or opaque type, which subtyping narrows: the
            // slot sees the type with the rest of its bound.
            _ if let Some(narrowed) = self.narrowed_bounded(cx, l, false) => {
                self.walk(cx, &narrowed, ui)
            }
            _ => self.walk(cx, l, ui),
        }
    }

    /// Records what `l` flowing into a slot of type `t`, optional or not, says about the markers.
    fn walk_to_slot<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        l: &Type,
        t: &Type,
        optional: bool,
    ) -> Result<(), FlowJsException> {
        if optional {
            self.walk_to_optional(cx, l, t)
        } else {
            self.walk(cx, l, t)
        }
    }

    fn walk_structural<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        l: &Type,
        u: &Type,
    ) -> Result<(), FlowJsException> {
        let l = self.resolve_lower(cx, l);
        let l = self.normalize(cx, &l);
        // A this-abstracted instance above is walked unfixed: `this` within it, a type parameter
        // no marker stands for, gives no evidence where fixing would make it the instance again.
        let u = self.resolve(cx, u);
        let u = match u.deref() {
            TypeInner::ThisInstanceT(d) => Type::new(TypeInner::DefT(
                d.reason.dupe(),
                DefT::new(DefTInner::InstanceT(Rc::new(d.instance.dupe()))),
            )),
            _ => u,
        };
        log(cx, || {
            format!(
                "Implicit instantiation walk: {}{} ~> {}",
                "  ".repeat(self.depth as usize),
                flow_typing_debug::dump_t(Some(2), cx, &l),
                flow_typing_debug::dump_t(Some(2), cx, &u),
            )
        });
        if self.marker_of(&u).is_some() || self.marker_of(&l).is_some() {
            return self.walk(cx, &l, &u);
        }
        // A type variable that nothing has flowed into yet, such as the result of a hint being
        // computed, only records what flows into it, which says nothing about the markers.
        if matches!(u.deref(), TypeInner::OpenT(_)) {
            return Ok(());
        }
        if self.current_loc.is_none() {
            return self.walk_structural_inner(cx, l, u);
        }
        let inline_kind = self.current_inline_kind();
        let keep_loc = matches!(
            (l.deref(), u.deref()),
            (TypeInner::UnionT(..) | TypeInner::IntersectionT(..), _)
                | (_, TypeInner::UnionT(..) | TypeInner::IntersectionT(..))
        ) || matches!(
            (l.deref(), u.deref()),
            (TypeInner::DefT(_, ld), TypeInner::DefT(_, ud))
                if inline_kind == InlineArgKind::Function
                    && matches!((ld.deref(), ud.deref()), (DefTInner::FunT(..), DefTInner::FunT(..)))
        ) || matches!(
            (l.deref(), u.deref()),
            (
                TypeInner::DefT(_, ld),
                TypeInner::TypeAppT(_) | TypeInner::ThisTypeAppT(_)
            ) if inline_kind == InlineArgKind::Function && matches!(ld.deref(), DefTInner::FunT(..))
        ) || matches!(
            (l.deref(), u.deref()),
            (
                TypeInner::DefT(_, ld),
                TypeInner::DefT(_, _)
                    | TypeInner::TypeAppT(_)
                    | TypeInner::ThisTypeAppT(_)
                    | TypeInner::EvalT { .. }
            ) if inline_kind == InlineArgKind::Object
                && matches!(ld.deref(), DefTInner::ObjT(lo) if lo.literal.is_literal())
                && match u.deref() {
                    TypeInner::DefT(_, ud) => match ud.deref() {
                        DefTInner::ObjT(_) => true,
                        DefTInner::InstanceT(ui) => {
                            matches!(ui.inst.inst_kind, InstanceKind::InterfaceKind { .. })
                        }
                        _ => false,
                    },
                    TypeInner::EvalT { defer_use_t, .. } => matches!(
                        defer_use_t.2.deref(),
                        Destructor::ReadOnlyType
                            | Destructor::PartialType
                            | Destructor::RequiredType
                            | Destructor::ExactType
                            | Destructor::NonMaybeType
                            | Destructor::ReactDRO(_)
                    ),
                    _ => true,
                }
        ) || matches!(
            (l.deref(), u.deref()),
            (TypeInner::TypeAppT(_), TypeInner::TypeAppT(_))
                if inline_kind == InlineArgKind::TypeApp
        );
        if matches!(
            (l.deref(), u.deref()),
            (TypeInner::TypeAppT(_), TypeInner::TypeAppT(_))
        ) && let Some(unwrapped) = inline_kind.unwrap_async()
            && let Some(loc) = self.current_aloc()
        {
            return self.with_current_loc(Some((loc, unwrapped)), |this| {
                this.walk_structural_inner(cx, l, u)
            });
        }
        if keep_loc {
            self.walk_structural_inner(cx, l, u)
        } else {
            self.with_current_loc(None, |this| this.walk_structural_inner(cx, l, u))
        }
    }

    fn walk_structural_inner<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        l: Type,
        u: Type,
    ) -> Result<(), FlowJsException> {
        match (l.deref(), u.deref()) {
            // As subtyping: a value flows into the union built for an optional slot as into the
            // slot.
            (_, TypeInner::UnionT(..)) if let Some(ui) = type_util::optional_slot_type(&u) => {
                self.walk_to_optional(cx, &l, &ui)
            }
            // A module namespace is the object of its values.
            (TypeInner::NamespaceT(ns), _) => {
                let values = ns.values_type.dupe();
                self.walk(cx, &values, &u)
            }
            // An element of an `any` component renders `any`, which flows on as `any`.
            (TypeInner::DefT(_, d), _)
                if let DefTInner::RendersT(form, _) = d.deref()
                    && let CanonicalRendersForm::StructuralRenders {
                        renders_variant: RendersVariant::RendersNormal,
                        renders_structural_type: any,
                    } = form.deref()
                    && matches!(any.deref(), TypeInner::AnyT(..)) =>
            {
                let any = any.dupe();
                self.propagate_any(cx, &any, &u, true);
                Ok(())
            }
            // A primitive renders itself: against `renders T`, it goes to `T`.
            (TypeInner::DefT(_, ld), TypeInner::DefT(_, ud))
                if is_atomic(ld)
                    && let DefTInner::RendersT(form, _) = ud.deref()
                    && let CanonicalRendersForm::StructuralRenders {
                        renders_variant: RendersVariant::RendersNormal,
                        renders_structural_type: t,
                    } = form.deref()
                    && self.marker_of(t).is_some() =>
            {
                let t = t.dupe();
                self.walk(cx, &l, &t)
            }
            // A rigid type parameter is matched by itself among the members of a union, before its
            // bound is compared.
            (TypeInner::GenericT(deref!(GenericTData { id, .. })), TypeInner::UnionT(_, rep))
                if rep.members_iter().any(|m| {
                    matches!(
                        self.resolve(cx, m).deref(),
                        TypeInner::GenericT(deref!(GenericTData { id: other, .. })) if other.equal(id)
                    )
                }) =>
            {
                Ok(())
            }
            // `any` reaches the markers inside a destructor, as it flows into its operands.
            (TypeInner::AnyT(..), TypeInner::EvalT { .. }) => {
                self.propagate_any(cx, &l, &u, true);
                Ok(())
            }
            (TypeInner::EvalT { .. }, TypeInner::AnyT(..)) => {
                self.propagate_any(cx, &u, &l, false);
                Ok(())
            }
            // A destructor that its operand passes through (`Readonly<T>`, the config of a component
            // with only a rest parameter), with markers, against another destructor: its operand
            // meets the other destructor.
            (TypeInner::EvalT { defer_use_t, .. }, TypeInner::EvalT { .. })
                if passes_through(&defer_use_t.2) && self.mentions(cx, &l) =>
            {
                self.walk_from_eval(cx, &l, &u)
            }
            (_, TypeInner::EvalT { .. }) => self.walk_to_eval(cx, &l, &u),
            (TypeInner::EvalT { .. }, _) => self.walk_from_eval(cx, &l, &u),
            // As in subtyping, an opaque type stands for its underlying type in the file that
            // defines it, unless the other side is the same opaque type.
            (TypeInner::NominalT { .. }, _)
                if !same_nominal(&l, &u)
                    && let Some(t) = local_underlying(cx, &l) =>
            {
                self.walk(cx, &t, &u)
            }
            (_, TypeInner::NominalT { .. })
                if !same_nominal(&l, &u)
                    && let Some(t) = local_underlying(cx, &u) =>
            {
                self.walk(cx, &l, &t)
            }
            // The opaque type of an alias with a custom error is transparent, as in subtyping.
            (
                TypeInner::NominalT {
                    nominal_type: a, ..
                },
                _,
            ) if let nominal::UnderlyingT::CustomError(deref!(nominal::CustomErrorData {
                t, ..
            })) = &a.underlying_t =>
            {
                let t = t.dupe();
                self.walk(cx, &t, &u)
            }
            (
                _,
                TypeInner::NominalT {
                    nominal_type: b, ..
                },
            ) if let nominal::UnderlyingT::CustomError(deref!(nominal::CustomErrorData {
                t, ..
            })) = &b.underlying_t =>
            {
                let t = t.dupe();
                self.walk(cx, &l, &t)
            }
            // As in subtyping, an application above a union is expanded before the union is split,
            // so that its members meet the expanded type, not the application itself.
            (TypeInner::UnionT(..), TypeInner::TypeAppT(_) | TypeInner::ThisTypeAppT(_))
                if let Some(expanded) = self.expand_typeapp(cx, &u) =>
            {
                self.walk(cx, &l, &expanded)
            }
            // As subtyping compares a union with a maybe type (a union with `null` and `void`
            // members, as `?T` is) as a subset: a maybe type meets another without its `null` and
            // `void`, which the other absorbs, and a union of types that are not null or void
            // meets the rest of the maybe type whole, and one with null or void members meets it
            // without them. The union is then one bound of a marker there, as in the flow-based
            // solve, rather than one bound per member.
            (TypeInner::UnionT(..), TypeInner::UnionT(..))
                if type_util::is_maybe_union(&u)
                    && let Some(li) = type_util::non_maybe_members(&l) =>
            {
                self.walk(cx, &li, &u)
            }
            (TypeInner::UnionT(reason, rep), TypeInner::UnionT(..))
                if let Some(inner) = type_util::non_maybe_members(&u)
                    && let Some(nullish) =
                        nullish_members(cx, type_util::reason_of_t(&u), rep, true) =>
            {
                if nullish {
                    let (filtered, _) = flow_js_utils::remove_predicate_from_union(
                        reason.dupe(),
                        cx,
                        |t| is_nullish(t, true),
                        rep,
                    );
                    self.walk(cx, &filtered, &inner)
                } else {
                    self.walk(cx, &l, &inner)
                }
            }
            // As in subtyping, a union meets each member of an intersection whole, before it is
            // split.
            (TypeInner::UnionT(_, rep), _)
                if !matches!(u.deref(), TypeInner::IntersectionT(..)) =>
            {
                let members: Vec<Type> = rep.members_iter().duped().collect();
                for m in members {
                    self.walk(cx, &m, &u)?;
                }
                Ok(())
            }
            // An alias below a maybe type is expanded first, absorbing the `null` and `void` it
            // stands for.
            (TypeInner::TypeAppT(_) | TypeInner::ThisTypeAppT(_), TypeInner::UnionT(..))
                if type_util::is_maybe_union(&u)
                    && let Some(expanded) = self.expand_typeapp(cx, &l)
                    && !matches!(
                        expanded.deref(),
                        TypeInner::DefT(_, d) if matches!(d.deref(), DefTInner::InstanceT(_))
                    ) =>
            {
                self.walk(cx, &expanded, &u)
            }
            (_, TypeInner::UnionT(..)) if let Some(ui) = type_util::non_maybe_members(&u) => {
                match l.deref() {
                    // A tvar without lower bounds yet: what it will hold, minus null and void.
                    TypeInner::OpenT(_) => {
                        let non_maybe = flow_cache::eval::id(
                            cx,
                            l.dupe(),
                            TypeDestructorT::new(TypeDestructorTInner(
                                unknown_use(),
                                type_util::reason_of_t(&u).dupe(),
                                Rc::new(Destructor::NonMaybeType),
                            )),
                        );
                        self.walk(cx, &non_maybe, &ui)
                    }
                    // Null and void are absorbed, and the rest sees `empty`, as in subtyping.
                    _ if matches!(self.head(cx, &l), Head::Null | Head::Void) => {
                        let empty = empty_t::why(type_util::reason_of_t(&l).dupe());
                        self.walk(cx, &empty, &ui)
                    }
                    // `mixed` loses null and void, as in subtyping.
                    TypeInner::DefT(reason, d)
                        if let DefTInner::MixedT(MixedFlavor::MixedEverything, source) =
                            d.deref() =>
                    {
                        let mixed = Type::new(TypeInner::DefT(
                            reason.dupe(),
                            DefT::new(DefTInner::MixedT(MixedFlavor::MixedNonMaybe, *source)),
                        ));
                        self.walk(cx, &mixed, &ui)
                    }
                    // So are the members of the bound of a generic or opaque type, which subtyping
                    // narrows: the rest sees the type with the rest of its bound.
                    _ if let Some(narrowed) = self.narrowed_bounded(cx, &l, true) => {
                        self.walk(cx, &narrowed, &ui)
                    }
                    _ => self.walk(cx, &l, &ui),
                }
            }
            // `any` fits each member of a union: see `propagate_any`.
            (TypeInner::AnyT(..), TypeInner::UnionT(..)) => {
                self.propagate_any(cx, &l, &u, true);
                Ok(())
            }
            // A union with `unknown` among its members: the speculative match of the flow-based
            // solve takes that member, which needs nothing of the markers. A marker that collects
            // all bounds gets the evidence of the other members all the same, as the flow of a hint
            // goes to each member alone.
            (_, TypeInner::UnionT(_, rep))
                if !self.collect_all_bounds
                    && rep.members_iter().any(|m| {
                    matches!(
                        self.resolve(cx, m).deref(),
                        TypeInner::DefT(_, d)
                            if matches!(d.deref(), DefTInner::MixedT(MixedFlavor::MixedEverything, _))
                    )
                }) =>
            {
                Ok(())
            }
            // An application meets the applications of the same alias or class among the members
            // of a union, which it closely matches, before the others: the first that it fits
            // with the markers open and whose evidence agrees with the evidence so far, and the
            // other members if no such member does, as in the speculative match of the flow-based
            // solve.
            // The flow-based solve expands an alias first, so its body meets the members.
            (TypeInner::TypeAppT(a), TypeInner::UnionT(_, rep))
                if !self.is_alias(cx, &a.type_)
                    && let Some(members) = self.same_typeapp_members(cx, &a.type_, rep) =>
            {
                self.reach_bare_members(rep.members_iter());
                // A member before them that `l` fits with the markers open is matched first, as
                // in the speculative match of the flow-based solve.
                for m in rep.members_iter() {
                    if members.iter().any(|s| s.ptr_eq(m)) {
                        break;
                    }
                    if self.fits_open(cx, &l, m)? {
                        return self.walk_to_union(cx, &l, rep.members_iter().duped().collect());
                    }
                }
                if self.walk_matching_union_member(cx, &l, &members, false)? {
                    return Ok(());
                }
                let others: Vec<Type> = rep
                    .members_iter()
                    .filter(|m| !members.iter().any(|s| s.ptr_eq(m)))
                    .duped()
                    .collect();
                if others.is_empty() {
                    return Ok(());
                }
                self.walk_to_union(cx, &l, others)
            }
            // An alias or class below a union is expanded first, so that its members or its
            // shape pick the members of the union it matches.
            (TypeInner::TypeAppT(_) | TypeInner::ThisTypeAppT(_), TypeInner::UnionT(..))
                if let Some(expanded) = self.expand_typeapp(cx, &l) =>
            {
                self.walk(cx, &expanded, &u)
            }
            (_, TypeInner::UnionT(_, rep)) => {
                let members: Vec<Type> = rep.members_iter().duped().collect();
                self.walk_to_union(cx, &l, members)
            }
            // Overloads, as tsc infers from them (`inferFromSignatures`): each signature of the
            // target meets the signature of the source as far from the last, or the first, a
            // generic one as its base signature. The source is the lower bound, or the upper bound
            // where the walk swaps sides.
            (TypeInner::IntersectionT(..), _) | (_, TypeInner::IntersectionT(..))
                if let Some(ls) = self.signatures(cx, &l)
                    && let Some(us) = self.signatures(cx, &u) =>
            {
                let (sources, targets) = if self.contravariant {
                    (&us, &ls)
                } else {
                    (&ls, &us)
                };
                for (i, target) in targets.iter().enumerate() {
                    let source = &sources[(sources.len() + i).saturating_sub(targets.len())];
                    // Two generic signatures are compared with their type parameters in common.
                    let source = if self.is_generic_fun(cx, target) {
                        source.dupe()
                    } else {
                        self.base_signature(cx, source)
                    };
                    let (l, u) = if self.contravariant {
                        (target, &source)
                    } else {
                        (&source, target)
                    };
                    self.walk(cx, l, u)?;
                }
                Ok(())
            }
            // An intersection of several bare markers says nothing about each.
            (_, TypeInner::IntersectionT(_, rep)) => {
                let members: Vec<Type> = rep.members_iter().duped().collect();
                let bare = members
                    .iter()
                    .filter(|m| self.marker_of(m).is_some())
                    .count();
                for m in members {
                    if bare > 1 && self.marker_of(&m).is_some() {
                        continue;
                    }
                    self.walk(cx, &l, &m)?;
                }
                Ok(())
            }
            // An application below an intersection is expanded first, so that an object type meets
            // the intersection as a whole.
            (TypeInner::IntersectionT(..), TypeInner::TypeAppT(_) | TypeInner::ThisTypeAppT(_))
                if let Some(e) = self.expand_typeapp(cx, &u) =>
            {
                self.walk(cx, &l, &e)
            }
            // An inexact object type of several properties meets an intersection one property at a
            // time, as in subtyping: a member may have some of its properties, and another member
            // the others.
            (TypeInner::IntersectionT(..), TypeInner::DefT(r, d))
                if let DefTInner::ObjT(uo) = d.deref()
                    && uo.flags.obj_kind != ObjKind::Exact
                    && cx.find_props(uo.props_tmap.dupe()).len() > 1 =>
            {
                let props: Vec<_> = (cx.find_props(uo.props_tmap.dupe()).iter())
                    .map(|(name, p)| (name.dupe(), p.dupe()))
                    .collect();
                for (name, p) in props {
                    let pmap =
                        properties::PropertiesMap::from_btree_map(BTreeMap::from([(name, p)]));
                    let single = ObjType {
                        flags: uo.flags.clone(),
                        props_tmap: cx.generate_property_map(pmap),
                        proto_t: dummy_prototype(),
                        call_t: uo.call_t,
                        strictness_kind: uo.strictness_kind,
                        literal: uo.literal,
                    };
                    let single = Type::new(TypeInner::DefT(
                        r.dupe(),
                        DefT::new(DefTInner::ObjT(Rc::new(single))),
                    ));
                    self.walk(cx, &l, &single)?;
                }
                Ok(())
            }
            // An intersection of objects meets an object type through the first member that has
            // its required properties, fits it with the markers open, and whose evidence agrees,
            // as in speculation; otherwise
            // property by property, each from the first member that has it, as a property lookup
            // on an intersection does.
            (TypeInner::IntersectionT(_, rep), TypeInner::DefT(_, d))
                if let DefTInner::ObjT(uo) = d.deref()
                    && let Some(lp) = self.intersection_props(cx, rep)? =>
            {
                let up = cx.find_props(uo.props_tmap.dupe());
                let required: Vec<Name> = up
                    .iter()
                    .filter(|(_, p)| property::read_t(p).is_some() && !property::is_optional(p))
                    .map(|(name, _)| name.dupe())
                    .collect();
                let members: Vec<Type> = rep.members_iter().duped().collect();
                for m in &members {
                    let Some((mp, _)) = self.object_shape(cx, m) else {
                        continue;
                    };
                    if !required.iter().all(|name| mp.get(name).is_some())
                        || !self.fits_open(cx, m, &u)?
                    {
                        continue;
                    }
                    let snapshot = self.snapshot();
                    self.walk(cx, m, &u)?;
                    if self.agrees_with(cx, &snapshot.vars)? {
                        return Ok(());
                    }
                    self.restore(snapshot);
                }
                let ud = obj_type::get_dicts(&uo.flags.obj_kind).to_vec();
                self.with_current_loc(None, |this| {
                    this.walk_props(cx, &lp, &[], &up, &ud, LowerPropsMeta::non_object())
                })
            }
            // Any other intersection meets the other type through its first member that fits it
            // with the markers open and whose evidence agrees, as in speculation. A bare marker
            // among the members (here, in a contravariant position, as a parameter type) is a
            // candidate only if it is the only one.
            (TypeInner::IntersectionT(r, rep), _) => {
                let members: Vec<Type> = rep.members_iter().duped().collect();
                let bare = (members.iter())
                    .filter(|m| self.marker_through_identity(cx, m).is_some())
                    .count();
                let is_structural_target = matches!(
                    u.deref(),
                    TypeInner::DefT(_, d)
                        if matches!(d.deref(), DefTInner::ObjT(_))
                            || matches!(
                                d.deref(),
                                DefTInner::InstanceT(ui)
                                    if matches!(
                                        ui.inst.inst_kind,
                                        InstanceKind::InterfaceKind { .. }
                                    )
                            )
                );
                for m in members {
                    if bare > 1 && self.marker_through_identity(cx, &m).is_some() {
                        continue;
                    }
                    if !self.fits_open(cx, &m, &u)? {
                        continue;
                    }
                    let snapshot = self.snapshot();
                    self.walk(cx, &m, &u)?;
                    if self.agrees_with(cx, &snapshot.vars)? {
                        return Ok(());
                    }
                    self.restore(snapshot);
                }
                if is_structural_target
                    && !self.mentions(cx, &l)
                    && let Some(Some(merged)) = sandbox(cx, self.env, self.preserve, |cx| {
                        crate::intersection_kit::Normalizer::new(self.env, r)
                            .normalize_apparent_for_subtyping(cx, self.trace, &l, &u)
                    })?
                    && !matches!(merged.deref(), TypeInner::IntersectionT(..))
                {
                    self.walk(cx, &merged, &u)?;
                }
                Ok(())
            }
            (TypeInner::AnyT(..), _) => {
                self.propagate_any(cx, &l, &u, true);
                Ok(())
            }
            (_, TypeInner::AnyT(..)) => {
                self.propagate_any(cx, &u, &l, false);
                Ok(())
            }
            // As in subtyping, an application above a rigid type parameter is expanded before the
            // parameter is replaced by its bound, so that the parameter can match a marker in the
            // expansion. A bound that applies the same alias or class is compared argument by
            // argument instead.
            (TypeInner::GenericT(deref!(GenericTData { bound, .. })), TypeInner::TypeAppT(b))
                if !self.bound_applies(cx, bound, &b.type_, 0)
                    && let Some(e) = self.expand_typeapp(cx, &u) =>
            {
                self.walk(cx, &l, &e)
            }
            // As in subtyping, a type that is not a render type meets a render type before a rigid
            // type parameter is replaced by its bound: against `renders T`, the parameter itself
            // goes to `T`.
            (TypeInner::GenericT(_), TypeInner::DefT(_, ud))
                if matches!(ud.deref(), DefTInner::RendersT(_, _)) =>
            {
                self.walk_renders(cx, &l, &u)
            }
            // As in subtyping, a class commutes with a rigid type parameter: a parameter bounded
            // by a class is the class of the parameter bounded by its instance.
            (TypeInner::GenericT(g), _)
                if let TypeInner::DefT(r, d) = g.bound.deref()
                    && let DefTInner::ClassT(instance) = d.deref() =>
            {
                let generic = Type::new(TypeInner::GenericT(Box::new(GenericTData {
                    reason: type_util::reason_of_t(instance).dupe(),
                    bound: instance.dupe(),
                    ..(**g).clone()
                })));
                let class_t = Type::new(TypeInner::DefT(r.dupe(), DefT::new(DefTInner::ClassT(generic))));
                self.walk(cx, &class_t, &u)
            }
            // As in subtyping, a rigid type parameter against itself compares their bounds.
            (TypeInner::GenericT(g1), TypeInner::GenericT(g2))
                if matches!(g1.id.satisfies(&|_| {}, &g2.id), GenericSatResult::Satisfied) =>
            {
                self.walk(cx, &g1.bound, &g2.bound)
            }
            (TypeInner::GenericT(deref!(GenericTData { bound, .. })), _) => self.walk(cx, bound, &u),
            (TypeInner::TypeAppT(a), TypeInner::TypeAppT(b)) => {
                // Applications of the same alias or class are compared argument by argument
                // when they write as many arguments, as subtyping does (`compare_type_apps`);
                // otherwise by their expansions, where a default stands in for an argument left
                // out. TypeScript infers from the arguments of two applications of the same alias
                // at the variance it measures, even when subtyping relates them by their
                // expansions.
                if a.targs.len() == b.targs.len()
                    && let Some(polarities) = self.same_typeapp(cx, &a.type_, &b.type_)
                {
                    let polarities = self.measured_polarities(cx, &a.type_, polarities)?;
                    let ltargs = self.full_targs(cx, &a.type_, &a.targs);
                    let utargs = self.full_targs(cx, &b.type_, &b.targs);
                    let pairs: Vec<(Type, Type, Polarity)> = ltargs
                        .iter()
                        .zip(utargs.iter())
                        .zip(polarities)
                        .map(|((l, u), p)| (l.dupe(), u.dupe(), p))
                        .collect();
                    for (l, u, p) in pairs {
                        self.walk_by_polarity(cx, &l, &u, p)?;
                    }
                    Ok(())
                } else {
                    // An alias whose body applies the alias of the other side, such as
                    // `type MySpec<A> = Spec<?A, Props<A>>` against `Spec<R, P>`, stands for that
                    // application, which meets the other argument by argument. Their expansions
                    // come to the same, but the walk can't always take them apart: a spread of a
                    // union makes a union.
                    if let Some(e) = self.expand_typeapp(cx, &u)
                        && let e = self.resolve(cx, &e)
                        && matches!(e.deref(), TypeInner::TypeAppT(eb) if self.same_typeapp(cx, &a.type_, &eb.type_).is_some())
                    {
                        return self.walk(cx, &l, &e);
                    }
                    self.with_current_loc(None, |this| {
                        if let Some(e) = this.expand_typeapp(cx, &l)
                            && let e = this.resolve(cx, &e)
                            && matches!(e.deref(), TypeInner::TypeAppT(ea) if this.same_typeapp(cx, &ea.type_, &b.type_).is_some())
                        {
                            return this.walk(cx, &e, &u);
                        }
                        // Applications of aliases that are compared by their expansions are nested
                        // like classes: a recursive alias would otherwise unfold without end.
                        let la = this.resolve(cx, &a.type_);
                        let ua = this.resolve(cx, &b.type_);
                        match (la.deref(), ua.deref()) {
                            (TypeInner::DefT(_, ld), TypeInner::DefT(_, ud))
                                if let (DefTInner::PolyT(lp), DefTInner::PolyT(up)) =
                                    (ld.deref(), ud.deref()) =>
                            {
                                let key = Nesting::Aliases(lp.id.dupe(), up.id.dupe());
                                let depths = (this.depth_of(cx, &l, 0), this.depth_of(cx, &u, 0));
                                let (l, u) = (l.dupe(), u.dupe());
                                this.nested(cx, key, depths, move |this, cx| {
                                    this.walk_expansions(cx, &l, &u)
                                })
                            }
                            _ => this.walk_expansions(cx, &l, &u),
                        }
                    })
                }
            }
            (TypeInner::TypeAppT(_) | TypeInner::ThisTypeAppT(_), _) => {
                match self.expand_typeapp(cx, &l) {
                    Some(expanded) => {
                        let expanded = self.instantiated_at(cx, &expanded)?;
                        self.walk(cx, &expanded, &u)
                    }
                    None => self.give_up(cx, "type application", &l, &u),
                }
            }
            (_, TypeInner::TypeAppT(_) | TypeInner::ThisTypeAppT(_)) => {
                match self.expand_typeapp(cx, &u) {
                    Some(u) => self.walk(cx, &l, &u),
                    None => self.give_up(cx, "type application", &l, &u),
                }
            }
            // A generalized tuple type against an array type, as in subtyping (`generic_tuple_subtype`).
            (TypeInner::NominalT { .. }, TypeInner::DefT(_, ud))
                if let Some((lower, lower_strictness, lower_literal)) = generic_tuple_elements(&l)
                    && let DefTInner::ArrT(ua) = ud.deref()
                    && let Some((elem_t, readonly)) = match ua.deref() {
                        ArrType::ROArrayAT(a) => Some((a.elem_t.dupe(), true)),
                        ArrType::ArrayAT(a)
                            if lower_strictness
                                .join(a.strictness_kind)
                                .is_typescript_loose() =>
                        {
                            Some((a.elem_t.dupe(), false))
                        }
                        _ => None,
                    } =>
            {
                if readonly
                    || lower_literal
                    || lower
                        .iter()
                        .all(|(item, _)| Polarity::compat(item.polarity(), Polarity::Neutral))
                {
                    let elems_t = Type::new(TypeInner::DefT(
                        type_util::reason_of_t(&u).dupe(),
                        DefT::new(DefTInner::ArrT(Rc::new(ArrType::ROArrayAT(Box::new(
                            ROArrayATData {
                                elem_t: elem_t.dupe(),
                                react_dro: None,
                                literal: ArrLiteral::NonLiteral,
                            },
                        ))))),
                    ));
                    for (item, t) in lower {
                        match item {
                            GenericTupleElement::Element { optional, .. } => {
                                self.walk_slot(cx, (&t, optional), (&elem_t, false))?;
                            }
                            GenericTupleElement::Rest { .. } => {
                                self.walk(cx, &t, &elem_t)?;
                            }
                            GenericTupleElement::Variadic { .. } => {
                                self.walk(cx, &t, &elems_t)?;
                            }
                        }
                    }
                }
                Ok(())
            }
            // A tuple or array literal against a generalized tuple type, element by element,
            // counted from the end after its rest element, as in `generic_tuple_subtype`.
            (_, TypeInner::NominalT { .. })
                if let Some((upper, upper_strictness, _)) = generic_tuple_elements(&u)
                    && let Some((lower, lower_strictness, lower_literal)) =
                        generic_tuple_elements(&l)
                            .map(|(elems, s, lit)| (elems, Some(s), lit))
                            .or_else(|| arr_tuple_elements(&l)) =>
            {
                let strictness =
                    lower_strictness.map_or(upper_strictness, |s| s.join(upper_strictness));
                self.walk_generic_tuple_items(cx, &lower, lower_literal, &upper, strictness)
            }
            (
                TypeInner::NominalT {
                    nominal_type: a, ..
                },
                TypeInner::NominalT {
                    nominal_type: b, ..
                },
            ) if a.nominal_id == b.nominal_id => {
                let pairs: Vec<(Type, Type, Polarity)> = a
                    .nominal_type_args
                    .iter()
                    .zip(b.nominal_type_args.iter())
                    .map(|((_, _, l, _), (_, _, u, p))| {
                        (l.dupe(), u.dupe(), p.unwrap_or(Polarity::Neutral))
                    })
                    .collect();
                for (l, u, p) in pairs {
                    self.walk_by_polarity(cx, &l, &u, p)?;
                }
                match (
                    flow_js_utils::as_bounded(cx, &l),
                    flow_js_utils::as_bounded(cx, &u),
                ) {
                    // As in subtyping, a nominal type identified by its type arguments is
                    // identified by them alone, unless the one walked into is narrowed.
                    _ if a.identified_by_type_args() && b.narrowed_upper_t().is_none() => Ok(()),
                    (Some((_, lupper, _)), Some((_, uupper, _))) => self.walk(cx, &lupper, &uupper),
                    _ => Ok(()),
                }
            }
            // An opaque type, such as a React element, against a renders type, and back.
            (TypeInner::NominalT { .. }, TypeInner::DefT(_, ud))
                if matches!(ud.deref(), DefTInner::RendersT(_, _)) =>
            {
                self.walk_renders(cx, &l, &u)
            }
            (TypeInner::DefT(_, ld), TypeInner::NominalT { .. })
                if matches!(ld.deref(), DefTInner::RendersT(_, _)) =>
            {
                self.walk_renders(cx, &l, &u)
            }
            (
                TypeInner::NominalT {
                    nominal_type: a, ..
                },
                _,
            ) => match &a.upper_t {
                Some(sup) => {
                    let sup = sup.dupe();
                    self.walk(cx, &sup, &u)
                }
                None => Ok(()),
            },
            // Elsewhere, a type flows to a bounded type through its lower bound, and into the bound
            // of a narrowed type, whose lower bound is the type it narrows.
            (_, _)
                if let Some((_, _, uid)) = flow_js_utils::as_bounded(cx, &u)
                    && let Some(lower) = uid.lower_t() =>
            {
                let (lower, upper) = (lower.dupe(), uid.narrowed_upper_t().map(|t| t.dupe()));
                self.walk(cx, &l, &lower)?;
                match upper {
                    Some(upper) => self.walk(cx, &l, &upper),
                    None => Ok(()),
                }
            }
            (_, TypeInner::NominalT { .. }) => Ok(()),
            (TypeInner::DefT(_, ld), TypeInner::DefT(_, ud)) => self.walk_def(cx, &l, ld, &u, ud),
            // A string literal against a template literal type: the parts of the string that the
            // placeholders match go to them, as what they give the type arguments in subtyping.
            (TypeInner::DefT(lr, ld), TypeInner::TemplateLiteralT { quasis, types, .. })
                if let DefTInner::SingletonStrT { value, .. } = ld.deref() =>
            {
                let env = self.env;
                let trace = self.trace.unwrap_or_else(DepthTrace::dummy_trace);
                let types = crate::template_literal_type::concretize_placeholders(
                    Some(&mut |cx, env, trace, _, t| self.concretize_reached(cx, env, trace, t)),
                    cx,
                    env,
                    trace,
                    &u,
                    types,
                )?;
                let (quasis, types) =
                    crate::template_literal_type::fold_concrete_placeholders(quasis, &types);
                let crate::template_literal_type::MatchResult::Match(pairs) =
                    crate::template_literal_type::match_string_against_template(
                        value.as_str(),
                        &quasis,
                        &types,
                    )
                else {
                    return Ok(());
                };
                for (part, t) in pairs {
                    if !self.mentions(cx, &t) {
                        continue;
                    }
                    let bound = (self.marker_of(&t))
                        .and_then(|name| self.tparams.get(&name))
                        .map(|tparam| tparam.bound.dupe())
                        .filter(|bound| !is_mixed_or_any(bound));
                    let part: FlowSmolStr = part.as_str().into();
                    let env = self.env;
                    let part_t = match sandbox(cx, env, self.preserve, |cx| {
                        crate::template_literal_type::matched_string_part(cx, env, lr, part.dupe(), bound.as_ref())
                    })? {
                        Some(part_t) => part_t,
                        None => crate::template_literal_type::matched_string_part(cx, env, lr, part, None)?,
                    };
                    self.walk(cx, &part_t, &t)?;
                }
                Ok(())
            }
            // Two template literal types, as subtyping relates them: a lower type whose placeholders
            // are all single strings is the string they spell, and otherwise each placeholder of the
            // lower type goes to the one it is matched with when the texts around them are the same.
            (
                TypeInner::TemplateLiteralT {
                    reason,
                    quasis: lq,
                    types: lt,
                    ..
                },
                TypeInner::TemplateLiteralT {
                    quasis: uq,
                    types: ut,
                    ..
                },
            ) => {
                let env = self.env;
                let lt = crate::template_literal_type::concretize_single_string_or_template(
                    &mut |cx, _, _, t| self.concretize(cx, t),
                    cx,
                    env,
                    lt,
                )?;
                let (lq, lt) = crate::template_literal_type::fold_concrete_placeholders(lq, &lt);
                if lt.is_empty() {
                    let value: FlowSmolStr =
                        lq.iter().map(|q| q.as_str()).collect::<String>().into();
                    let r = reason.dupe().replace_desc(None);
                    let lit = Type::new(TypeInner::DefT(
                        r,
                        DefT::new(DefTInner::SingletonStrT {
                            from_annot: true,
                            value,
                        }),
                    ));
                    return self.walk(cx, &lit, &u);
                }
                let ut = crate::template_literal_type::concretize_single_string_or_template(
                    &mut |cx, _, _, t| self.concretize(cx, t),
                    cx,
                    env,
                    ut,
                )?;
                let (uq, ut) = crate::template_literal_type::fold_concrete_placeholders(uq, &ut);
                if lq != uq {
                    return self.give_up(cx, "unhandled pair", &l, &u);
                }
                for (lp, up) in lt.iter().zip(ut.iter()) {
                    let skip = !self.mentions(cx, up)
                        && crate::template_literal_type::is_str_general_concretized(
                            &mut |cx, _, _, t| self.concretize(cx, t),
                            cx,
                            env,
                            up,
                        )?
                        && crate::template_literal_type::placeholder_coerces_to_string_concretized(
                            &mut |cx, _, _, t| self.concretize(cx, t),
                            cx,
                            env,
                            lp,
                        )?;
                    if skip {
                        continue;
                    }
                    match (self.marker_of(lp), self.marker_of(up)) {
                        (None, Some(name)) => {
                            let lp = self.matched_placeholder(cx, lp, &name)?;
                            self.walk(cx, &lp, up)?;
                        }
                        (Some(name), None) => {
                            let up = self.matched_placeholder(cx, up, &name)?;
                            self.walk(cx, lp, &up)?;
                        }
                        _ => self.walk(cx, lp, up)?,
                    }
                }
                Ok(())
            }
            (TypeInner::TemplateLiteralT { .. }, _)
            | (_, TypeInner::TemplateLiteralT { .. })
            | (_, TypeInner::KeysT(..))
            | (TypeInner::KeysT(..), _) => self.give_up(cx, "unhandled pair", &l, &u),
            // Two string mappings of the same kind, as subtyping relates them: by their arguments.
            (
                TypeInner::StringMappingT {
                    kind: lower_kind,
                    arg: lower_arg,
                    ..
                },
                TypeInner::StringMappingT {
                    kind: upper_kind,
                    arg: upper_arg,
                    ..
                },
            ) if lower_kind == upper_kind => self.walk(cx, lower_arg, upper_arg),
            (TypeInner::DefT(_, ld), _) => match ld.deref() {
                DefTInner::PolyT(p) => self.walk_generic_value(cx, &l, p, &u),
                _ => self.give_up(cx, "unhandled pair", &l, &u),
            },
            _ => self.give_up(cx, "unhandled pair", &l, &u),
        }
    }

    fn walk_def<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        l: &Type,
        ld: &DefT,
        u: &Type,
        ud: &DefT,
    ) -> Result<(), FlowJsException> {
        match (ld.deref(), ud.deref()) {
            // Against a generic upper bound with as many type parameters, as in subtyping, the
            // bounds and then the bodies, with the type parameters of the lower bound in place of
            // those of both.
            (DefTInner::PolyT(lp), DefTInner::PolyT(up))
                if lp.tparams.len() == up.tparams.len() =>
            {
                let (lmap, generics) = flow_js_utils::mk_tparams(cx, &lp.tparams);
                let umap: FlowOrdMap<SubstName, Type> = (up.tparams.iter())
                    .zip(generics)
                    .map(|(tp, generic)| (tp.name.dupe(), generic))
                    .collect();
                for (ltp, utp) in lp.tparams.iter().zip(up.tparams.iter()) {
                    let lbound = subst(cx, &lmap, &ltp.bound);
                    let ubound = subst(cx, &umap, &utp.bound);
                    self.flipped(|this| this.walk(cx, &ubound, &lbound))?;
                }
                let lbody = subst(cx, &lmap, &lp.t_out);
                let ubody = subst(cx, &umap, &up.t_out);
                self.walk(cx, &lbody, &ubody)
            }
            // A generic upper bound is compared through its body, its type parameters rigid.
            (_, DefTInner::PolyT(up)) => {
                let body = up.t_out.dupe();
                self.walk(cx, l, &body)
            }
            (DefTInner::PolyT(p), _) => self.walk_generic_value(cx, l, p, u),
            // Preserve the application's location so distinct instantiations of the same alias
            // (e.g. `Emit<'a'> | Emit<'b'>`) keep distinct reasons for rest-arg spread guards.
            (DefTInner::FunT(_, lf), DefTInner::FunT(_, uf)) => {
                let app = type_util::reason_of_t(&self.unexpanded(cx, u)).dupe();
                let ureason = Reason::new(
                    type_util::reason_of_t(u).desc(false).cloned(),
                    app.loc().dupe(),
                );
                let inline_return_loc = (self.current_inline_kind() == InlineArgKind::Function)
                    .then(|| match &lf.inferred_return_loc.0 {
                        Some(ret_loc) => (ret_loc.dupe(), lf.inferred_return_loc.1),
                        None => (type_util::reason_of_t(l).loc().dupe(), InlineArgKind::None),
                    });
                self.with_current_loc(None, |this| {
                    this.walk_fun(cx, lf, uf, &ureason, inline_return_loc)
                })
            }
            (DefTInner::ObjT(lo), DefTInner::ObjT(uo)) => {
                self.walk_obj(cx, type_util::reason_of_t(l), lo, uo)
            }
            (DefTInner::FunT(statics, lf), DefTInner::ObjT(_) | DefTInner::InstanceT(_)) => {
                self.walk_fun_to_obj_or_inst(cx, l, statics, lf, ud, false)
            }
            (DefTInner::ObjT(lo), DefTInner::FunT(..)) => match lo.call_t {
                Some(id) => {
                    let call = cx.find_call(id);
                    self.walk(cx, &call, u)
                }
                None => Ok(()),
            },
            (DefTInner::InstanceT(li), DefTInner::InstanceT(ui)) => self.walk_inst(cx, li, u, ui),
            (DefTInner::InstanceT(li), DefTInner::ObjT(uo)) => {
                let key = Nesting::Classes(Some(li.inst.class_id.dupe()), None);
                let depths = (self.inst_depth(cx, li, 0), 0);
                let (li, uo) = (li.dupe(), uo.dupe());
                self.nested(cx, key, depths, move |this, cx| {
                    let ancestors = this.ancestors(cx, &li)?;
                    let lp = this.props_of_ancestors(cx, &ancestors);
                    let ld = this.dicts_of_ancestors(cx, &ancestors);
                    let up = cx.find_props(uo.props_tmap.dupe());
                    let ud = obj_type::get_dicts(&uo.flags.obj_kind).to_vec();
                    this.walk_props(cx, &lp, &ld, &up, &ud, LowerPropsMeta::non_object())
                })
            }
            // As subtyping compares an object with an interface as with the object type of the
            // interface, the call property meets the interface's call signature too.
            (DefTInner::ObjT(lo), DefTInner::InstanceT(ui))
                if matches!(ui.inst.inst_kind, InstanceKind::InterfaceKind { .. }) =>
            {
                let inline_literal =
                    lo.literal.is_literal() && self.current_inline_kind() == InlineArgKind::Object;
                self.with_current_loc(None, |this| {
                    let key = Nesting::Classes(None, Some(ui.inst.class_id.dupe()));
                    let depths = (0, this.inst_depth(cx, ui, 0));
                    let (lo, ui) = (lo.dupe(), ui.dupe());
                    this.nested(cx, key, depths, move |this, cx| {
                        let mut lp = cx.find_props(lo.props_tmap.dupe());
                        let ld = obj_type::get_dicts(&lo.flags.obj_kind).to_vec();
                        let ancestors = this.ancestors(cx, &ui)?;
                        let up = this.props_of_ancestors(cx, &ancestors);
                        let ud = this.dicts_of_ancestors(cx, &ancestors);
                        let inherited = if ld.is_empty() {
                            this.fill_proto_props(cx, &lo.proto_t, &up, &mut lp, inline_literal)?
                        } else {
                            Vec::new()
                        };
                        this.walk_props(
                            cx,
                            &lp,
                            &ld,
                            &up,
                            &ud,
                            LowerPropsMeta {
                                is_object: true,
                                is_literal: lo.literal.is_literal(),
                                inline_literal,
                                inherited: &inherited,
                            },
                        )?;
                        let ucall = ancestors.iter().find_map(Ancestor::call_t);
                        if let (Some(lc), Some(uc)) = (lo.call_t, ucall) {
                            let lc = cx.find_call(lc);
                            let uc = cx.find_call(uc);
                            this.walk(cx, &lc, &uc)?;
                        }
                        Ok(())
                    })
                })
            }
            (DefTInner::ArrT(la), DefTInner::ArrT(ua)) => self.walk_arr(cx, la, ua),
            // An array flows to an instance through its builtin class, as in subtyping.
            (DefTInner::ArrT(la), DefTInner::InstanceT(ui)) => {
                let structural = matches!(ui.inst.inst_kind, InstanceKind::InterfaceKind { .. });
                let instance = self.array_instance(cx, l, la, structural);
                self.walk(cx, &instance, u)
            }
            // An instance flows to an array type if its class extends the builtin one, and never
            // to a tuple type, as in subtyping.
            (DefTInner::InstanceT(_), DefTInner::ArrT(ua)) => match ua.deref() {
                ArrType::TupleAT(_) => Ok(()),
                _ => {
                    let instance = self.array_instance(cx, u, ua, false);
                    self.walk(cx, l, &instance)
                }
            },
            (
                DefTInner::StrGeneralT(_) | DefTInner::SingletonStrT { .. },
                DefTInner::InstanceT(ui),
            ) if matches!(ui.inst.inst_kind, InstanceKind::InterfaceKind { .. }) => {
                let reason = type_util::reason_of_t(l).dupe();
                let string =
                    FlowJs::get_builtin_type_with_env(cx, self.env, None, &reason, None, "String")?;
                self.walk(cx, &string, u)
            }
            // A class flows to a construct signature as its constructor, as in subtyping, or else as
            // its instance, which is what the signature returns.
            (DefTInner::ClassT(inst), DefTInner::InstanceT(ui))
                if let Some(ctor) = ui.inst.inst_construct_t =>
            {
                // The constructor that `find_ctor` reads from the instance.
                let class_ctor = match self.instance_of(cx, inst)? {
                    Some(i) => self
                        .ancestors(cx, &i)?
                        .iter()
                        .filter_map(Ancestor::as_instance)
                        .find_map(|a| flow_js_utils::instance_constructor(cx, &a.inst))
                        .and_then(|p| property::read_t(&p)),
                    None => None,
                };
                if let Some(class_ctor) = class_ctor {
                    let class_ctor =
                        type_util::normalize_construct_sig(Some(inst.dupe()), class_ctor);
                    let ut = flow_js_utils::read_construct_t(cx, ctor);
                    return self.walk(cx, &class_ctor, &ut);
                }
                let ctor = cx.find_call(ctor);
                let ctor = self.resolve(cx, &ctor);
                let inst = inst.dupe();
                match ctor.deref() {
                    TypeInner::DefT(_, d) => match d.deref() {
                        DefTInner::FunT(_, uf) => {
                            let ret = uf.return_t.dupe();
                            self.walk(cx, &inst, &ret)
                        }
                        _ => self.give_up(cx, "construct signature", l, u),
                    },
                    _ => self.give_up(cx, "construct signature", l, u),
                }
            }
            // A value with a construct signature (`declare var HTMLElement: {new(): HTMLElement}`)
            // against `Class<T>`: what the signature constructs, as in subtyping. An interface
            // that extends a class value constructs the class's instance.
            (DefTInner::InstanceT(li), DefTInner::ClassT(b))
                if let Some(ctor) = (self.ancestors(cx, li)?.iter())
                    .filter_map(Ancestor::as_instance)
                    .find_map(|i| match i.inst.inst_construct_t {
                        Some(id) => Some(cx.find_call(id)),
                        None => self.construct_signatures(cx, i).into_iter().next(),
                    }) =>
            {
                let b = b.dupe();
                let ctor = self.resolve(cx, &ctor);
                match ctor.deref() {
                    TypeInner::DefT(_, d) => match d.deref() {
                        DefTInner::FunT(_, lf) => {
                            let ret = lf.return_t.dupe();
                            self.walk(cx, &ret, &b)
                        }
                        DefTInner::ClassT(instance) => {
                            let instance = instance.dupe();
                            self.walk(cx, &instance, &b)
                        }
                        _ => Ok(()),
                    },
                    _ => Ok(()),
                }
            }
            (DefTInner::ClassT(a), DefTInner::ClassT(b)) => {
                let (a, b) = (a.dupe(), b.dupe());
                self.walk(cx, &a, &b)
            }
            (DefTInner::TypeT(_, a), DefTInner::TypeT(_, b)) => {
                let (a, b) = (a.dupe(), b.dupe());
                self.walk(cx, &a, &b)
            }
            (DefTInner::ReactAbstractComponentT(lc), DefTInner::ReactAbstractComponentT(uc)) => {
                let (lconfig, uconfig) = (lc.config.dupe(), uc.config.dupe());
                let urenders = uc.renders.dupe();
                // A component of component syntax against a structural one renders itself.
                let lrenders = match (&lc.component_kind, &uc.component_kind) {
                    (
                        ComponentKind::Nominal(renders_id, renders_name, _),
                        ComponentKind::Structural,
                    ) => {
                        let reason = type_util::reason_of_t(l).dupe().replace_desc(None);
                        Type::new(TypeInner::DefT(
                            reason,
                            DefT::new(DefTInner::RendersT(
                                Rc::new(CanonicalRendersForm::NominalRenders {
                                    renders_id: renders_id.dupe(),
                                    renders_name: renders_name.dupe(),
                                    renders_super: lc.renders.dupe(),
                                }),
                                Some(flow_typing_type::type_::ReactElementOrigin(Some(
                                    renders_name.dupe(),
                                ))),
                            )),
                        ))
                    }
                    _ => lc.renders.dupe(),
                };
                self.flipped(|this| this.walk(cx, &uconfig, &lconfig))?;
                self.walk(cx, &lrenders, &urenders)
            }
            // An array flows to an object type through its builtin class.
            (DefTInner::ArrT(la), DefTInner::ObjT(_)) => {
                let instance = self.array_instance(cx, l, la, true);
                self.walk(cx, &instance, u)
            }
            (DefTInner::RendersT(_, _), _) | (_, DefTInner::RendersT(_, _)) => {
                self.walk_renders(cx, l, u)
            }
            // Enums, as in subtyping: an enum object's values against an abstract enum's, and an
            // enum value's representation type against an abstract one's.
            (
                DefTInner::EnumObjectT {
                    enum_value_t: lv, ..
                },
                DefTInner::EnumObjectT {
                    enum_value_t: uv, ..
                },
            ) => {
                let (lv, uv) = (lv.dupe(), uv.dupe());
                self.walk(cx, &lv, &uv)
            }
            (DefTInner::EnumValueT(li), DefTInner::EnumValueT(ui))
                if let EnumInfoInner::AbstractEnum {
                    representation_t: ur,
                } = ui.deref().deref() =>
            {
                let lr = match li.deref().deref() {
                    EnumInfoInner::ConcreteEnum(c) => c.representation_t.dupe(),
                    EnumInfoInner::AbstractEnum { representation_t } => representation_t.dupe(),
                };
                let ur = ur.dupe();
                self.walk(cx, &lr, &ur)
            }
            // A function, or an object with a call property, as a component: the config goes to
            // its props, and what it returns to what the component renders, as subtyping checks
            // them.
            (DefTInner::FunT(_, lf), DefTInner::ReactAbstractComponentT(uc))
                if matches!(uc.component_kind, ComponentKind::Structural) =>
            {
                let (lf, uc) = (lf.dupe(), uc.dupe());
                self.walk_function_component(cx, &lf, uc)
            }
            // A callable object or interface uses the same inference as its call signature.
            (lower_def, DefTInner::ReactAbstractComponentT(uc))
                if matches!(uc.component_kind, ComponentKind::Structural)
                    && let Some(id) = lower_def.callable_object_signature() =>
            {
                let call = cx.find_call(id);
                self.walk(cx, &call, u)
            }
            // A class as a component: the config goes to the config of the class (its props, with
            // the default props optional), and what `render` returns to what the component
            // renders.
            (DefTInner::ClassT(instance), DefTInner::ReactAbstractComponentT(uc))
                if matches!(uc.component_kind, ComponentKind::Structural) =>
            {
                let (instance, uc) = (instance.dupe(), uc.dupe());
                let reason = type_util::reason_of_t(l).dupe();
                let d = TypeDestructorT::new(TypeDestructorTInner(
                    unknown_use(),
                    reason,
                    Rc::new(Destructor::ReactElementConfigType),
                ));
                let instance = self.normalize(cx, &instance);
                // `Class<C<T>>`: the instance is an application of the class.
                let instance = match instance.deref() {
                    TypeInner::TypeAppT(_) => {
                        self.expand_typeapp(cx, &instance).unwrap_or(instance)
                    }
                    _ => instance,
                };
                // The config of a class with markers is `React.ReactManagedAttributes` of a spread
                // of its props, which the walk can't take apart.
                let config = if self.mentions(cx, l) {
                    None
                } else {
                    self.evaluate(cx, l, &d)?
                };
                match config {
                    Some(config) => self.flipped(|this| this.walk(cx, &uc.config, &config))?,
                    // With markers in the class, its config is stuck on them: the props it
                    // declares, through the `React.Component` it extends.
                    None => {
                        // The props stand for the config, which the flow-based solve checks only
                        // once they are known, through `React.ReactManagedAttributes`: their
                        // evidence counts where it agrees with the evidence so far, as where that
                        // check succeeds.
                        if let Some(props) = self.class_component_props(cx, &instance)? {
                            let config = self.evaluated(cx, &uc.config)?;
                            let snapshot = self.snapshot();
                            self.flipped(|this| this.walk(cx, &config, &props))?;
                            if !self.agrees_with(cx, &snapshot.vars)? {
                                self.restore(snapshot);
                            }
                        }
                    }
                }
                if let Ok(Some(render)) = self.method_type_of(cx, &instance, "render")? {
                    let render = self.resolve(cx, &render);
                    if let TypeInner::DefT(_, d) = render.deref()
                        && let DefTInner::FunT(_, rf) = d.deref()
                    {
                        let ret = rf.return_t.dupe();
                        self.walk(cx, &ret, &uc.renders)?;
                    }
                }
                Ok(())
            }
            // A callable instance, or a class with a static call signature, as a function: its
            // call signature, as in subtyping.
            (DefTInner::InstanceT(li), DefTInner::FunT(..)) => {
                let call = self.ancestors(cx, li)?.iter().find_map(Ancestor::call_t);
                match call {
                    Some(id) => {
                        let call = cx.find_call(id);
                        self.walk(cx, &call, u)
                    }
                    None => Ok(()),
                }
            }
            (DefTInner::ClassT(instance), DefTInner::FunT(..) | DefTInner::InstanceT(_)) => {
                let Some(i) = self.instance_of(cx, instance)? else {
                    return Ok(());
                };
                let statics = self.resolve(cx, &i.static_);
                let TypeInner::DefT(_, sd) = statics.deref() else {
                    return Ok(());
                };
                match (sd.deref(), ud.deref()) {
                    // The statics against an interface, which subtyping compares structurally.
                    (DefTInner::ObjT(_), DefTInner::InstanceT(ui))
                        if matches!(ui.inst.inst_kind, InstanceKind::InterfaceKind { .. }) =>
                    {
                        self.walk(cx, &statics, u)
                    }
                    (DefTInner::ObjT(so), DefTInner::FunT(..)) if let Some(id) = so.call_t => {
                        let call = cx.find_call(id);
                        self.walk(cx, &call, u)
                    }
                    _ => Ok(()),
                }
            }
            // Class statics against an object type: subtyping checks the statics that `get_statics`
            // gives.
            (DefTInner::ClassT(instance), DefTInner::ObjT(_)) => {
                let Some(i) = self.instance_of(cx, instance)? else {
                    return Ok(());
                };
                let statics = self.resolve(cx, &i.static_);
                self.walk(cx, &statics, u)
            }
            // A pair that fails regardless of the markers (a primitive against a structure, or the
            // reverse) says nothing about them; the check of the operation reports it.
            (l_def, u_def) if is_atomic(l_def) || is_atomic(u_def) => Ok(()),
            // Anything else, such as a component against anything but a component: no evidence.
            _ => self.give_up(cx, "unhandled def pair", l, u),
        }
    }

    /// Walks the arguments of a call (or of `new`, or of a method call) against the signature it
    /// calls, and its result against the return hint, in this order: the receiver and the ordinary
    /// arguments, then the return hint, then the conditional types that waited for those, then the
    /// generic values, those among the props of object literal arguments first. `Err` names what the
    /// walk does not handle.
    fn walk_call<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        reason_op: &Reason,
        this_t: &Type,
        args: &[CallArg],
        signature: &Signature<'_>,
        return_hint: &Option<(Type, flow_common::hint::HintKind)>,
    ) -> Result<(), FlowJsException> {
        // As in the call, a rest parameter of a tuple type of fixed length stands for a parameter
        // per element.
        let (params, rest_param) = crate::subtyping_kit::subtyping_params(
            cx,
            signature.params,
            signature.rest_param,
            |cx, t| self.concretize(cx, t),
        )?;
        let raw_args = args;
        let Some((args, tail)) = self.flatten_args(cx, raw_args)? else {
            // A spread of something else: the arguments before it, and the rest gets no evidence.
            let before: Vec<CallArg> = raw_args
                .iter()
                .take_while(|a| matches!(&***a, CallArgInner::Arg(..)))
                .cloned()
                .collect();
            let n = before.len();
            let params: Vec<FunParam> = params.into_iter().take(n).collect();
            let truncated = Signature {
                params: &params,
                rest_param: None,
                this_param: signature.this_param,
                return_t: signature.return_t,
            };
            return self.walk_call(cx, reason_op, this_t, &before, &truncated, return_hint);
        };
        // An argument and the parameter it is passed to, which is optional or not.
        let mut pairs: Vec<(Type, Type, bool, Option<ArgLoc>)> = Vec::new();
        let mut rest_args: Vec<(Type, Option<ArgLoc>)> = Vec::new();
        for (index, (t, arg_loc)) in args.iter().enumerate() {
            match params.get(index) {
                Some(param) => {
                    pairs.push((t.dupe(), param.t.dupe(), param.optional, arg_loc.dupe()))
                }
                None => rest_args.push((t.dupe(), arg_loc.dupe())),
            }
        }
        if let Some(tail) = &tail {
            // The elements after a spread of unknown length may be passed to any of the remaining
            // parameters.
            for param in params.iter().skip(args.len()) {
                for elem in &tail.elems {
                    pairs.push((elem.dupe(), param.t.dupe(), param.optional, None));
                }
            }
        }
        if let Some(FunRestParam(_, _, rest)) = &rest_param {
            if self.rest_is_array(cx, rest) {
                let n = rest_args.len();
                for (i, (arg, arg_loc)) in rest_args.into_iter().enumerate() {
                    if let Some((elem, optional)) = self.rest_elem(cx, rest, i) {
                        pairs.push((arg, elem, optional, arg_loc));
                    }
                }
                if let Some(tail) = &tail
                    && let Some((rest_elem, optional)) = self.rest_elem(cx, rest, n)
                {
                    for elem in &tail.elems {
                        pairs.push((elem.dupe(), rest_elem.dupe(), optional, None));
                    }
                }
            } else {
                let rest_args: Vec<Type> = rest_args.into_iter().map(|(t, _)| t).collect();
                // When a call with spreads targets a generalized tuple or spread tuple rest
                // parameter (including `EvalT(SpreadTupleType)` and `ReadOnlyType`), keep the
                // rest arguments structural (mirroring `finish_multiflow_full`) instead of
                // collapsing spreads into a flat array.
                let mut structured_rest = None;
                if tail.is_some()
                    && self.is_spread_or_generic_tuple(cx, rest)
                    && let Some(rest_call_args) =
                        self.slice_call_args_after_fixed(cx, raw_args, params.len())
                    && let Some(lower_items) =
                        self.call_args_as_generic_tuple(cx, &rest_call_args)?
                {
                    structured_rest = Some(pack_spread_tuple_from_items(
                        cx,
                        &unknown_use(),
                        reason_op,
                        lower_items
                            .into_iter()
                            .map(|(item, t)| (item, t, None))
                            .collect(),
                        None,
                        TypeStrictnessKind::TypeScriptLoose,
                        ArrLiteral::Literal,
                    ));
                }
                if let Some(rest_tuple) = structured_rest {
                    pairs.push((rest_tuple, rest.dupe(), false, None));
                } else {
                    // A rest parameter whose type is inferred receives the tuple of the arguments,
                    // the spread array when nothing else gets its elements, or an array of all the
                    // elements.
                    match &tail {
                        None => pairs.push((
                            mk_tuple(reason_op, rest_args, None, true),
                            rest.dupe(),
                            false,
                            None,
                        )),
                        Some(Tail {
                            array: Some(arr), ..
                        }) if rest_args.is_empty() && args.len() == params.len() => {
                            pairs.push((arr.dupe(), rest.dupe(), false, None))
                        }
                        Some(Tail { elems, .. }) => {
                            let ts = rest_args.into_iter().chain(elems.iter().duped()).collect();
                            pairs.push((mk_array(reason_op, ts), rest.dupe(), false, None))
                        }
                    }
                }
            }
        }
        // An omitted argument passes `void`, as the call does.
        if tail.is_none() {
            for param in params.iter().skip(args.len()) {
                pairs.push((
                    void::why(reason_op.dupe()),
                    param.t.dupe(),
                    param.optional,
                    None,
                ));
            }
        }
        if let Some(this_param) = signature.this_param {
            pairs.insert(0, (this_t.dupe(), this_param.dupe(), false, None));
        }

        let mut generic_values = Vec::new();
        let mut others = Vec::new();
        for item in pairs {
            if self.is_generic_value(cx, &item.0)? {
                generic_values.push(item);
            } else {
                others.push(item);
            }
        }
        self.in_args = true;
        let walked = others
            .iter()
            .try_for_each(|(arg, param, optional, arg_loc)| {
                self.walk_arg(cx, arg, param, *optional, arg_loc.dupe())
            });
        self.in_args = false;
        walked?;
        // Pairs that wait for the evidence of other arguments, such as a spread tuple
        // `[...A, ...B]` that waits for `A` from a rest argument, are walked again before the
        // hint, so that the hint meets their evidence. Those still waiting wait again.
        if return_hint.is_some() {
            let deferred = std::mem::take(&mut self.deferred);
            self.walk_again(cx, deferred)?;
        }
        if let Some((hint, kind)) = return_hint {
            self.walk_return_hint(cx, signature.return_t, hint, kind)?;
        }
        self.walk_deferred(cx)?;
        let generic_props = std::mem::take(&mut self.generic_props);
        generic_props
            .iter()
            .try_for_each(|(lprop, uprop, prop_loc)| {
                self.with_current_loc(prop_loc.dupe(), |this| {
                    this.walk_prop(cx, lprop, uprop, true)
                })
            })?;
        for (arg, param, optional, arg_loc) in &generic_values {
            self.walk_arg(cx, arg, param, *optional, arg_loc.dupe())?;
        }
        Ok(())
    }

    /// An argument and the parameter it is passed to. An argument with placeholders isn't typed
    /// yet: it is the one whose hint is being computed, or one after it. Its parts that aren't
    /// typed yet give the evidence they have but reach nothing (see `walk`).
    fn walk_arg<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        arg: &Type,
        param: &Type,
        optional: bool,
        arg_loc: Option<ArgLoc>,
    ) -> Result<(), FlowJsException> {
        let untyped =
            self.tracks_reach() && flow_js_utils::tvar_visitors::has_placeholders(cx, arg);
        let own_reach = !untyped || flow_js_utils::tvar_visitors::has_reached_placeholders(cx, arg);
        let untyped = std::mem::replace(&mut self.untyped_arg, untyped);
        let own_reach = std::mem::replace(&mut self.own_reach, own_reach);
        let result =
            self.with_current_loc(arg_loc, |this| this.walk_to_slot(cx, arg, param, optional));
        self.untyped_arg = untyped;
        self.own_reach = own_reach;
        result
    }

    /// The result of an operation against its hint.
    fn walk_return_hint<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        result: &Type,
        hint: &Type,
        kind: &flow_common::hint::HintKind,
    ) -> Result<(), FlowJsException> {
        // The flow-based solve drops a best-effort hint whose flow fails: keep its evidence
        // only if it agrees with the evidence of the arguments, if the return type fits the
        // hint with the solution so far, and if it leaves no marker standing for a type with
        // placeholders, which it counts as placeholders leaked into the bounds. The solve of a
        // hint keeps no evidence of a partial hint, with placeholders, only what it reaches.
        // A full best-effort hint is the type of another operand, which the result does not flow
        // to: keep its evidence also only if it does not take the solution of a marker outside
        // the bound of its type parameter.
        let snapshot =
            (*kind == flow_common::hint::HintKind::BestEffortHint).then(|| self.snapshot());
        self.in_hint = true;
        self.flipped(|this| this.walk(cx, result, hint))?;
        self.in_hint = false;
        if let Some(snapshot) = snapshot {
            let partial = flow_js_utils::tvar_visitors::has_placeholders(cx, hint);
            if partial && matches!(*cx.typing_mode(), TypingMode::HintEvaluationMode)
                || !(self.agrees_with(cx, &snapshot.vars)?
                    && self.fits_solution_so_far(cx, result, hint)?
                    && (partial || self.within_bounds(cx, &snapshot.vars)?)
                    && !(partial
                        && self
                            .vars
                            .values()
                            .any(|bounds| bounds.placeholder().is_some())))
            {
                self.restore(snapshot);
            }
        }
        Ok(())
    }

    /// The arguments of a call, with spreads of tuples flattened, and from the first spread of
    /// unknown length on, the types of the elements that may be at any position. `None` if the
    /// elements of a spread are not known.
    fn flatten_args<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        args: &[CallArg],
    ) -> Result<Option<(Vec<(Type, Option<ArgLoc>)>, Option<Tail>)>, FlowJsException> {
        let mut out: Vec<(Type, Option<ArgLoc>)> = Vec::new();
        let mut tail: Option<Tail> = None;
        for arg in args.iter() {
            let ts: Vec<(Type, Option<ArgLoc>)> = match arg.deref() {
                CallArgInner::Arg(t, loc, inline_kind) => {
                    vec![(t.dupe(), loc.as_ref().map(|l| (l.dupe(), *inline_kind)))]
                }
                CallArgInner::SpreadArg(spread) => {
                    let t = &spread.0;
                    let t = self.evaluated(cx, t)?;
                    if let Some(elements) = tuple_elements(&t) {
                        elements.into_iter().map(|e| (e, None)).collect()
                    } else {
                        let (elem, array) = match t.deref() {
                            TypeInner::DefT(_, d) if let DefTInner::ArrT(a) = d.deref() => {
                                match a.deref() {
                                    ArrType::ArrayAT(a) => (Some(a.elem_t.dupe()), Some(t.dupe())),
                                    ArrType::ROArrayAT(a) => {
                                        (Some(a.elem_t.dupe()), Some(t.dupe()))
                                    }
                                    ArrType::TupleAT(_) => (None, None),
                                }
                            }
                            // A spread of a type parameter, such as a generic rest parameter, is
                            // also that type parameter as the array.
                            TypeInner::GenericT(_) => (self.iterable_elem(cx, &t)?, Some(t.dupe())),
                            // A spread of a union of tuples is also that union as the array, as the
                            // call spreads each member, whose elements may be at any position.
                            TypeInner::UnionT(_, rep) => {
                                let mut all_tuples = true;
                                let mut elems = Vec::new();
                                for m in rep.members_iter() {
                                    let m = self.evaluated(cx, m)?;
                                    if let Some(member_elems) = tuple_elements(&m) {
                                        elems.extend(member_elems);
                                    } else {
                                        all_tuples = false;
                                        break;
                                    }
                                }
                                if all_tuples {
                                    let reason = type_util::reason_of_t(&t).dupe();
                                    (
                                        Some(type_util::union_of_ts(reason, elems, None)),
                                        Some(t.dupe()),
                                    )
                                } else {
                                    (self.iterable_elem(cx, &t)?, None)
                                }
                            }
                            _ => (self.iterable_elem(cx, &t)?, None),
                        };
                        let Some(elem) = elem else {
                            return Ok(None);
                        };
                        let tail = tail.get_or_insert_with(|| Tail {
                            elems: Vec::new(),
                            array,
                        });
                        if !tail.elems.is_empty() {
                            tail.array = None;
                        }
                        tail.elems.push(elem);
                        continue;
                    }
                }
            };
            match &mut tail {
                None => out.extend(ts),
                Some(tail) => {
                    tail.array = None;
                    tail.elems.extend(ts.into_iter().map(|(t, _)| t));
                }
            }
        }
        Ok(Some((out, tail)))
    }

    /// The type of the elements of an iterable, as a spread of it reads them: the solution of `E`
    /// in `t <: Iterable<E>`, walked with a marker for `E`.
    fn iterable_elem<'cx>(
        &self,
        cx: &mut Context<'cx>,
        t: &Type,
    ) -> Result<Option<Type>, FlowJsException> {
        let reason = type_util::reason_of_t(t).dupe();
        let name = SubstName::id(mk_id() as i32, FlowSmolStr::new("E"));
        let id = cx.make_generic_id(name.dupe(), reason.loc(), false);
        let elem = Type::new(TypeInner::GenericT(Box::new(GenericTData {
            reason: reason.dupe(),
            name: name.dupe(),
            bound: mixed_t::make(reason.dupe()),
            no_infer: false,
            id,
        })));
        let any = || unsoundness::why(UnsoundnessKind::ResolveSpread, reason.dupe());
        let iterable = FlowJs::get_builtin_typeapp_with_env(
            cx,
            self.env,
            &reason.dupe().replace_desc(None),
            None,
            "Iterable",
            vec![elem, any(), any()],
        );
        let mut walker = Walker::new(
            self.env,
            self.trace,
            self.preserve,
            self.call_loc.dupe(),
            [name.dupe()],
        );
        walker.walk(cx, t, &iterable)?;
        let bounds = &walker.vars[&name];
        let elem = match bounds.exact.first() {
            Some(t) => Some(t.dupe()),
            None => {
                type_util::union_of_ts_opt(reason, types(&bounds.lower).duped().collect(), None)
            }
        };
        Ok(elem.filter(|t| !flow_js_utils::tvar_visitors::has_placeholders(cx, t)))
    }

    /// The type read from the property `name` of `receiver`, an instance, an object, or a
    /// function's statics.
    fn prop_of<'cx>(
        &self,
        cx: &mut Context<'cx>,
        receiver: &Type,
        name: &str,
    ) -> Result<Option<Type>, FlowJsException> {
        self.prop_of_at(cx, receiver, &Name::new(FlowSmolStr::new(name)), 0)
    }

    fn prop_of_at<'cx>(
        &self,
        cx: &mut Context<'cx>,
        receiver: &Type,
        name: &Name,
        depth: u32,
    ) -> Result<Option<Type>, FlowJsException> {
        if depth > MAX_DEPTH {
            return Ok(None);
        }
        let receiver = self.resolve(cx, receiver);
        match receiver.deref() {
            TypeInner::NamespaceT(ns) => self.prop_of_at(cx, &ns.values_type, name, depth + 1),
            TypeInner::IntersectionT(_, rep) => {
                for m in rep.members_iter() {
                    if let Some(t) = self.prop_of_at(cx, m, name, depth + 1)? {
                        return Ok(Some(t));
                    }
                }
                Ok(None)
            }
            TypeInner::DefT(_, d) => {
                let prop = match d.deref() {
                    DefTInner::InstanceT(i) => self.inst_prop(cx, i, name)?,
                    DefTInner::ObjT(o) => cx
                        .find_props(o.props_tmap.dupe())
                        .get(name)
                        .map(|p| p.dupe()),
                    DefTInner::FunT(statics, _) => {
                        let statics = self.resolve(cx, statics);
                        let TypeInner::DefT(_, sd) = statics.deref() else {
                            return Ok(None);
                        };
                        let DefTInner::ObjT(o) = sd.deref() else {
                            return Ok(None);
                        };
                        cx.find_props(o.props_tmap.dupe())
                            .get(name)
                            .map(|p| p.dupe())
                    }
                    DefTInner::PolyT(p) => {
                        let body = self.resolve(cx, &p.t_out);
                        let TypeInner::DefT(_, bd) = body.deref() else {
                            return Ok(None);
                        };
                        let DefTInner::FunT(statics, _) = bd.deref() else {
                            return Ok(None);
                        };
                        return self.prop_of_at(cx, statics, name, depth + 1);
                    }
                    _ => return Ok(None),
                };
                Ok(prop.and_then(|prop| property::read_t(&prop)))
            }
            _ => Ok(None),
        }
    }

    /// The type of the property that the indexed access `d` of the object type `object` reads, as
    /// declared. Where it is a destructor with markers inside, such as `Readonly<{...T}>` in
    /// `{a: Readonly<{...T}>}['a']`, the walk takes it apart, but evaluating the access does not
    /// give it: it evaluates the destructor too, which makes a type from the markers.
    fn declared_property<'cx>(
        &self,
        cx: &mut Context<'cx>,
        object: &Type,
        d: &Destructor,
    ) -> Result<Option<Type>, FlowJsException> {
        let Destructor::PropertyType { name } = d else {
            return Ok(None);
        };
        let Some(name) = name.as_str_opt() else {
            return Ok(None);
        };
        self.prop_of(cx, object, name)
    }

    /// The props of a class component, as the flow-based solve reads them when it checks the class
    /// against `React.Component<Props, Instance>`: the type argument of the `React.Component` it
    /// extends, rather than a `props` field it may redeclare.
    fn class_component_props<'cx>(
        &self,
        cx: &mut Context<'cx>,
        instance: &Type,
    ) -> Result<Option<Type>, FlowJsException> {
        let reason = type_util::reason_of_t(instance).dupe();
        let placeholder = placeholder_t::why(reason.dupe(), mixed_t::why(reason.dupe()));
        let component = sandbox(cx, self.env, self.preserve, |cx| {
            FlowJs::get_builtin_react_typeapp_with_env(
                cx,
                self.env,
                self.trace,
                &reason,
                None,
                ExpectedModulePurpose::ReactModuleForReactClassComponent,
                vec![placeholder.dupe(), placeholder],
            )
        })?;
        let component = component.and_then(|c| self.expand_typeapp(cx, &c));
        let resolved = self.resolve(cx, instance);
        if let Some(component) = component
            && let TypeInner::DefT(_, cd) = component.deref()
            && let DefTInner::InstanceT(ci) = cd.deref()
            && let TypeInner::DefT(_, d) = resolved.deref()
            && let DefTInner::InstanceT(i) = d.deref()
            && let Some(ancestor) = (self.ancestors(cx, i)?.iter())
                .filter_map(Ancestor::as_instance)
                .find(|a| a.inst.class_id == ci.inst.class_id)
                .map(Dupe::dupe)
            && let Some((_, _, props, _)) = ancestor.inst.type_args.first()
        {
            return Ok(Some(props.dupe()));
        }
        self.prop_of(cx, instance, "props")
    }

    /// The config of a class component is its props with `ref?: React.RefSetter<I>` for its
    /// instance `I`, so the `ref` of an element meets the instance.
    fn walk_jsx_ref<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        jsx_props: &Type,
        instance: &Type,
    ) -> Result<(), FlowJsException> {
        let Some(ref_t) = self.prop_of(cx, jsx_props, "ref")? else {
            return Ok(());
        };
        let reason = type_util::reason_of_t(instance).dupe();
        let ref_setter = sandbox(cx, self.env, self.preserve, |cx| {
            FlowJs::get_builtin_react_typeapp_with_env(
                cx,
                self.env,
                self.trace,
                &reason,
                None,
                ExpectedModulePurpose::ReactModuleForReactRefSetterType,
                vec![instance.dupe()],
            )
        })?;
        match ref_setter {
            Some(ref_setter) => self.walk(cx, &ref_t, &ref_setter),
            None => Ok(()),
        }
    }

    /// The props that the config check of a class component makes of the props of a JSX element:
    /// the element's props, with the component's default props for those it leaves out. `None`
    /// if the component has no default props.
    fn props_with_defaults<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        component: &Type,
        jsx_props: &Type,
    ) -> Result<Option<Type>, FlowJsException> {
        let Ok(Some(defaults)) = self.method_type_of(cx, component, "defaultProps")? else {
            return Ok(None);
        };
        self.react_config(cx, jsx_props, Some(defaults))
    }

    /// The props that the config check of a component makes of the props of a JSX element, with
    /// the component's default props, if any, for those it leaves out. `None` if they mention
    /// markers.
    fn react_config<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        jsx_props: &Type,
        defaults: Option<Type>,
    ) -> Result<Option<Type>, FlowJsException> {
        if self.mentions(cx, jsx_props) || defaults.as_ref().is_some_and(|d| self.mentions(cx, d)) {
            return Ok(None);
        }
        let env = self.env;
        let reason = type_util::reason_of_t(jsx_props).dupe().replace_desc(None);
        let props = sandbox(cx, env, self.preserve, |cx| {
            flowed(cx, &reason, |cx, tout| {
                let tool = object::Tool::ReactConfig(Box::new(ObjectToolReactConfigData {
                    state: object::react_config::State::Config {
                        component_default_props: defaults.clone(),
                    },
                    ref_manipulation: object::react_config::RefManipulation::KeepRef,
                    literal: true,
                }));
                FlowJs::object_kit_with_env(
                    cx,
                    env,
                    None,
                    &unknown_use(),
                    &reason,
                    &object::ResolveTool::Resolve(object::Resolve::Next),
                    &tool,
                    jsx_props,
                    tout,
                )
            })
        })?
        .flatten();
        Ok(props.map(|props| self.resolve(cx, &props)))
    }

    /// The type of the method `name` of `receiver`, resolved.
    fn method_type_of<'cx>(
        &self,
        cx: &mut Context<'cx>,
        receiver: &Type,
        name: &str,
    ) -> Result<Result<Option<Type>, NoMethod>, FlowJsException> {
        let name = Name::new(FlowSmolStr::new(name));
        let receiver = self.resolve(cx, receiver);
        let TypeInner::DefT(_, d) = receiver.deref() else {
            return Ok(Err(NoMethod::NotAnObject));
        };
        let prop = match d.deref() {
            DefTInner::InstanceT(i) => self.inst_prop(cx, i, &name)?,
            DefTInner::ObjT(o) => cx
                .find_props(o.props_tmap.dupe())
                .get(&name)
                .map(|p| p.dupe()),
            // A static method of a generic class: the statics of its instance, its own or
            // inherited.
            DefTInner::ClassT(inner) => {
                let instance = self.normalize(cx, inner);
                let TypeInner::DefT(_, d) = instance.deref() else {
                    return Ok(Err(NoMethod::Static));
                };
                let DefTInner::InstanceT(i) = d.deref() else {
                    return Ok(Err(NoMethod::Static));
                };
                self.ancestors(cx, i)?
                    .iter()
                    .filter_map(Ancestor::as_instance)
                    .find_map(
                        |ancestor| match self.resolve(cx, &ancestor.static_).deref() {
                            TypeInner::DefT(_, d) if let DefTInner::ObjT(o) = d.deref() => cx
                                .find_props(o.props_tmap.dupe())
                                .get(&name)
                                .map(|p| p.dupe()),
                            _ => None,
                        },
                    )
            }
            DefTInner::FunT(..) => return Ok(Err(NoMethod::OfFunction)),
            DefTInner::PolyT(_) => return Ok(Err(NoMethod::OfGenericValue)),
            _ => return Ok(Err(NoMethod::NotAnObject)),
        };
        let Some(prop) = prop else {
            return Ok(Ok(None));
        };
        let Some(t) = property::read_t(&prop) else {
            return Ok(Err(NoMethod::NotReadable));
        };
        Ok(Ok(Some(self.resolve(cx, &t))))
    }

    /// The signature that a call with `args` takes from `t`, a function or an overloaded one,
    /// generic ones with fresh markers: of overloads, the first whose arity admits the arguments
    /// and whose parameters the arguments fit with the markers open, as in the speculative match
    /// of the flow-based solve. `None` if there is none.
    fn signature_for_call<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        t: &Type,
        args: &[CallArg],
    ) -> Result<Option<Rc<FunType>>, FlowJsException> {
        let t = self.instantiate_generic(cx, t);
        match t.deref() {
            TypeInner::DefT(_, d) => match d.deref() {
                DefTInner::FunT(_, f) => Ok(Some(f.dupe())),
                _ => Ok(None),
            },
            TypeInner::IntersectionT(_, rep) => {
                let n = args.len();
                let spread = args
                    .iter()
                    .any(|a| matches!(a.deref(), CallArgInner::SpreadArg(_)));
                let admits = |f: &FunType| {
                    let required = f.params.iter().filter(|param| !param.optional).count();
                    spread || (required <= n && (n <= f.params.len() || f.rest_param.is_some()))
                };
                for member in rep.members_iter() {
                    let member = self.resolve(cx, member);
                    let member = self.instantiate_generic(cx, &member);
                    if let TypeInner::DefT(_, d) = member.deref()
                        && let DefTInner::FunT(_, f) = d.deref()
                        && admits(f)
                        && self.args_fit(cx, f, args)?
                    {
                        return Ok(Some(f.dupe()));
                    }
                }
                Ok(None)
            }
            _ => Ok(None),
        }
    }

    /// Whether the arguments before any spread fit the parameters of `f` they are passed to, with
    /// the markers open.
    fn args_fit<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        f: &FunType,
        args: &[CallArg],
    ) -> Result<bool, FlowJsException> {
        for (i, arg) in args.iter().enumerate() {
            let CallArgInner::Arg(arg, _, _) = arg.deref() else {
                break;
            };
            let param = match f.params.get(i) {
                Some(param) => Some(type_util::slot_value_t(&param.t, param.optional)),
                None => (f.rest_param.as_ref()).and_then(|FunRestParam(_, _, rest)| {
                    self.rest_elem(cx, rest, i - f.params.len())
                        .map(|(t, optional)| type_util::slot_value_t(&t, optional))
                }),
            };
            if let Some(param) = param
                && !self.fits_open(cx, arg, &param)?
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The body of `t` with fresh markers for its type parameters, if it is generic: they get
    /// bounds like the others, which are not part of the solution.
    fn instantiate_generic<'cx>(&mut self, cx: &mut Context<'cx>, t: &Type) -> Type {
        let TypeInner::DefT(_, d) = t.deref() else {
            return t.dupe();
        };
        let DefTInner::PolyT(p) = d.deref() else {
            return t.dupe();
        };
        let mut map = FlowOrdMap::new();
        for tparam in p.tparams.iter() {
            let (name, marker) = mk_marker(cx, tparam);
            self.vars.insert(name.dupe(), Bounds::default());
            self.tparams.insert(name, tparam.dupe());
            map.insert(tparam.name.dupe(), marker);
        }
        let body = subst_markers(cx, &map, &p.t_out);
        self.resolve(cx, &body)
    }

    /// The props of a JSX element against the props its component takes. The config of a
    /// component declared with component syntax keeps its declared props in the destructor and
    /// applies it to its rest props: the element's props go to the declared props of the same
    /// name, and the others to the rest props, as the flow-based solve's reversal computes them.
    fn walk_jsx_props<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        jsx_props: &Type,
        config: &Type,
    ) -> Result<(), FlowJsException> {
        let config = self.resolve(cx, config);
        let TypeInner::EvalT { defer_use_t, .. } = config.deref() else {
            return self.walk(cx, jsx_props, &config);
        };
        if !matches!(
            defer_use_t.2.deref(),
            Destructor::ReactCheckComponentConfig { .. }
        ) || self.mentions(cx, jsx_props)
        {
            return self.walk(cx, jsx_props, &config);
        }
        // The concrete types of the props: each object goes to the config on its own, as a union
        // of them, such as from a spread of a union of objects, flows into it. An element without
        // attributes gives its component no props.
        let concrete = self.concretize(cx, jsx_props)?;
        let mut objects = Vec::new();
        for t in &concrete {
            match t.deref() {
                TypeInner::DefT(_, d) if matches!(d.deref(), DefTInner::ObjT(_)) => {
                    objects.push(t.dupe())
                }
                TypeInner::DefT(_, d)
                    if matches!(d.deref(), DefTInner::NullT(_) | DefTInner::VoidT(_)) => {}
                _ => return self.walk(cx, jsx_props, &config),
            }
        }
        if concrete.is_empty() {
            return self.walk(cx, jsx_props, &config);
        }
        for object in &objects {
            self.walk_object_to_config(cx, object, &config)?;
        }
        Ok(())
    }

    /// An object of props against the config of a component of component syntax, `config`: its
    /// props go to the declared props by name, generic values last, and the rest to the rest
    /// parameter.
    fn walk_object_to_config<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        object: &Type,
        config: &Type,
    ) -> Result<(), FlowJsException> {
        let TypeInner::EvalT {
            type_: rest,
            defer_use_t,
            ..
        } = config.deref()
        else {
            return Ok(());
        };
        let TypeDestructorTInner(_, reason, d) = defer_use_t.deref();
        let Destructor::ReactCheckComponentConfig { props } = d.deref() else {
            return Ok(());
        };
        let object = &self.without_key(cx, object);
        let TypeInner::DefT(_, ld) = object.deref() else {
            return Ok(());
        };
        let DefTInner::ObjT(lo) = ld.deref() else {
            return Ok(());
        };
        let lp = cx.find_props(lo.props_tmap.dupe());
        let dicts = obj_type::get_dicts(&lo.flags.obj_kind).to_vec();
        // As with arguments, generic values go after the other props.
        let mut generic_values = BTreeMap::new();
        let mut others = BTreeMap::new();
        for (n, p) in lp.iter() {
            let is_generic = match property::read_t(p) {
                Some(t) => self.is_generic_value(cx, &t)?,
                None => false,
            };
            if is_generic {
                generic_values.insert(n.dupe(), p.dupe());
            } else {
                others.insert(n.dupe(), p.dupe());
            }
        }
        let others = properties::PropertiesMap::from_btree_map(others);
        let generic_values = properties::PropertiesMap::from_btree_map(generic_values);
        let meta = LowerPropsMeta {
            is_object: true,
            is_literal: lo.literal.is_literal(),
            inline_literal: false,
            inherited: &[],
        };
        self.walk_props(cx, &others, &dicts, props, &[], meta)?;
        self.walk_deferred_pairs(cx)?;
        self.walk_props(cx, &generic_values, &[], props, &[], meta)?;
        let env = self.env;
        match sandbox(cx, env, self.preserve, |cx| {
            reverse_config(cx, env, reason, props, object)
        })?
        .flatten()
        {
            Some(rest_props) => self.walk(cx, &rest_props, rest),
            None => Ok(()),
        }
    }

    /// The props of a JSX element without `key`, which the config check removes.
    fn without_key<'cx>(&self, cx: &mut Context<'cx>, t: &Type) -> Type {
        let resolved = self.resolve(cx, t);
        let TypeInner::DefT(reason, d) = resolved.deref() else {
            return t.dupe();
        };
        let DefTInner::ObjT(o) = d.deref() else {
            return t.dupe();
        };
        let key = Name::new("key");
        let props = cx.find_props(o.props_tmap.dupe());
        if props.get(&key).is_none() {
            return t.dupe();
        }
        let kept: BTreeMap<Name, Property> = props
            .iter()
            .filter(|(name, _)| **name != key)
            .map(|(name, p)| (name.dupe(), p.dupe()))
            .collect();
        obj_type::mk_with_proto(
            cx,
            reason.dupe(),
            o.flags.obj_kind.clone(),
            None,
            Some(properties::PropertiesMap::from_btree_map(kept)),
            None,
            o.proto_t.dupe(),
            o.literal,
        )
    }

    /// A spread whose operands are not markers.
    fn is_spread_of_types(&self, t: &Type) -> bool {
        let TypeInner::EvalT {
            type_, defer_use_t, ..
        } = t.deref()
        else {
            return false;
        };
        let Destructor::SpreadType(deref!(DestructorSpreadTypeData(_, todo_rev, _, _))) =
            defer_use_t.2.deref()
        else {
            return false;
        };
        self.marker_of(type_).is_none()
            && todo_rev.iter().all(|operand| match operand {
                object::spread::Operand::Type(t, _) => self.marker_of(t).is_none(),
                object::spread::Operand::Slice(_) => true,
            })
    }

    /// Whether `t` is an object, instance or array type, whose parts are known.
    fn is_structure<'cx>(&self, cx: &mut Context<'cx>, t: &Type) -> bool {
        let t = self.resolve(cx, t);
        matches!(t.deref(), TypeInner::DefT(_, d) if matches!(
            d.deref(),
            DefTInner::ObjT(_) | DefTInner::InstanceT(_) | DefTInner::ArrT(_)
        ))
    }

    /// Whether `t` is an object, instance or array type, or a union of them, which may nest.
    fn is_structure_or_union_of<'cx>(&self, cx: &mut Context<'cx>, t: &Type) -> bool {
        match self.resolve(cx, t).deref() {
            TypeInner::UnionT(_, rep) => rep
                .members_iter()
                .all(|m| self.is_structure_or_union_of(cx, m)),
            _ => self.is_structure(cx, t),
        }
    }

    /// The body of the application `t` of an alias of an object, array or tuple type.
    fn object_alias_body<'cx>(&self, cx: &mut Context<'cx>, t: &Type) -> Option<Type> {
        let resolved = self.resolve(cx, t);
        if !matches!(resolved.deref(), TypeInner::TypeAppT(a) if self.is_alias(cx, &a.type_)) {
            return None;
        }
        let body = self.expand_typeapp(cx, &resolved)?;
        let body = self.resolve(cx, &body);
        matches!(
            body.deref(),
            TypeInner::DefT(_, d) if matches!(d.deref(), DefTInner::ObjT(_) | DefTInner::ArrT(_))
        )
        .then_some(body)
    }

    /// The body of the application `t` of an alias of a union.
    fn union_alias_body<'cx>(&self, cx: &mut Context<'cx>, t: &Type) -> Option<Type> {
        let resolved = self.resolve(cx, t);
        if !matches!(resolved.deref(), TypeInner::TypeAppT(a) if self.is_alias(cx, &a.type_)) {
            return None;
        }
        let body = self.expand_typeapp(cx, &resolved)?;
        let body = self.resolve(cx, &body);
        matches!(body.deref(), TypeInner::UnionT(..)).then_some(body)
    }

    /// `t`, or the one type it concretizes to, if it is an object, instance or array type: an
    /// application of an alias of one, or a destructor that makes one, such as a spread of types or
    /// a read-only object, as the flow-based solve evaluates it before it indexes it.
    fn structure_of<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        t: &Type,
    ) -> Result<Option<Type>, FlowJsException> {
        if self.is_structure(cx, t) {
            return Ok(Some(t.dupe()));
        }
        // An application stands for its expansion, as `head_at` follows it.
        let resolved = self.resolve(cx, t);
        if let TypeInner::TypeAppT(_) = resolved.deref()
            && let Some(expanded) = self.expand_typeapp(cx, &resolved)
            && self.is_structure(cx, &expanded)
        {
            return Ok(Some(expanded));
        }
        // A conditional type on a marker stays as it is when concretized.
        if self.undecided_check_marker(cx, t).is_some() {
            return Ok(None);
        }
        Ok(match self.concretize(cx, t)?.as_slice() {
            [only] if self.is_structure(cx, only) => Some(only.dupe()),
            _ => None,
        })
    }

    /// Whether a destructor acts on a marker through its input or a spread operand.
    fn reaches_marker(&self, t: &Type) -> bool {
        match t.deref() {
            TypeInner::GenericT(data) => self.vars.contains_key(&data.name),
            TypeInner::UnionT(_, rep) => rep.members_iter().any(|t| self.reaches_marker(t)),
            TypeInner::IntersectionT(_, rep) => rep.members_iter().any(|t| self.reaches_marker(t)),
            TypeInner::EvalT {
                type_, defer_use_t, ..
            } => {
                self.reaches_marker(type_)
                    || matches!(
                        defer_use_t.2.deref(),
                        Destructor::SpreadType(deref!(DestructorSpreadTypeData(_, todo_rev, _, _)))
                            if todo_rev.iter().any(|operand| matches!(
                                operand,
                                object::spread::Operand::Type(t, _) if self.reaches_marker(t)
                            ))
                    )
            }
            _ => false,
        }
    }

    /// The concrete types `t` stands for, as the flow-based solve concretizes it for inspection,
    /// without errors or flows that outlive it. A destructor that would act on a marker stays.
    fn concretize<'cx>(
        &self,
        cx: &mut Context<'cx>,
        t: &Type,
    ) -> Result<Vec<Type>, FlowJsException> {
        Ok(sandbox(cx, self.env, self.preserve, |cx| {
            flow_js::inspect(cx, self.env, self.trace, type_util::reason_of_t(t), t, self)
        })?
        .unwrap_or_default())
    }

    fn concretize_reached<'cx>(
        &self,
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        t: &Type,
    ) -> Result<Vec<flow_typing_flow_js_env::Reached>, FlowJsException> {
        Ok(sandbox(cx, env, self.preserve, |cx| {
            flow_js::inspect_reached(cx, env, Some(trace), type_util::reason_of_t(t), t, self)
        })?
        .unwrap_or_default())
    }

    /// Whether `t` is a generic value: a polymorphic type, or an object or an instance whose call
    /// signature is one, which the walk instantiates where it takes it to a function type.
    fn is_generic_value<'cx>(
        &self,
        cx: &mut Context<'cx>,
        t: &Type,
    ) -> Result<bool, FlowJsException> {
        let t = self.resolve(cx, t);
        let TypeInner::DefT(_, d) = t.deref() else {
            return Ok(false);
        };
        let call = match d.deref() {
            DefTInner::PolyT(_) => return Ok(true),
            DefTInner::ObjT(o) => o.call_t,
            DefTInner::InstanceT(i) if self.declares_call(cx, i) => {
                self.ancestors(cx, i)?.iter().find_map(Ancestor::call_t)
            }
            _ => None,
        };
        Ok(call.is_some_and(|id| {
            let call = cx.find_call(id);
            matches!(self.resolve(cx, &call).deref(), TypeInner::DefT(_, d)
                if matches!(d.deref(), DefTInner::PolyT(_)))
        }))
    }

    /// Whether `t` is an object or an instance with a call signature, or a class with a static one,
    /// which the walk takes to a function type through that signature.
    fn has_call_signature<'cx>(
        &self,
        cx: &mut Context<'cx>,
        t: &Type,
    ) -> Result<bool, FlowJsException> {
        let t = self.resolve(cx, t);
        let TypeInner::DefT(_, d) = t.deref() else {
            return Ok(false);
        };
        Ok(match d.deref() {
            DefTInner::ObjT(o) => o.call_t.is_some(),
            DefTInner::InstanceT(i) => self.ancestors(cx, i)?.iter().any(|a| a.call_t().is_some()),
            DefTInner::ClassT(instance) => {
                let instance = self.normalize(cx, instance);
                match instance.deref() {
                    TypeInner::DefT(_, d) if let DefTInner::InstanceT(i) = d.deref() => {
                        matches!(self.resolve(cx, &i.static_).deref(), TypeInner::DefT(_, sd)
                            if matches!(sd.deref(), DefTInner::ObjT(so) if so.call_t.is_some()))
                    }
                    _ => false,
                }
            }
            _ => false,
        })
    }

    /// The builtin class an array type stands for in structural and nominal checks. A structural
    /// check reads the members of a deeply read-only array from `ReadonlyArray` with deeply
    /// read-only elements, as a lookup on the array does.
    fn array_instance<'cx>(
        &self,
        cx: &mut Context<'cx>,
        t: &Type,
        a: &ArrType,
        structural: bool,
    ) -> Type {
        let (name, elem, react_dro) = match a {
            ArrType::ArrayAT(a) => ("Array", a.elem_t.dupe(), &a.react_dro),
            ArrType::TupleAT(a) => ("ReadonlyArray", a.elem_t.dupe(), &a.react_dro),
            ArrType::ROArrayAT(a) => ("ReadonlyArray", a.elem_t.dupe(), &a.react_dro),
        };
        let (name, elem) = match react_dro {
            Some(dro) if structural => (
                "ReadonlyArray",
                crate::flow_js::mk_react_dro(cx, unknown_use(), dro.clone(), elem),
            ),
            _ => (name, elem),
        };
        let reason = type_util::reason_of_t(t).dupe();
        FlowJs::get_builtin_typeapp_with_env(cx, self.env, &reason, None, name, vec![elem])
    }

    /// `lf` against `uf`, a function type of reason `ureason`, which is that of the arrays that
    /// `lf`'s rest parameter receives, as in `multiflow_args`.
    fn walk_fun<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        lf: &FunType,
        uf: &FunType,
        ureason: &Reason,
        inline_return_loc: Option<ArgLoc>,
    ) -> Result<(), FlowJsException> {
        let (lparams, lrest_param) = crate::subtyping_kit::subtyping_params(
            cx,
            &lf.params,
            lf.rest_param.as_ref(),
            |cx, t| self.concretize(cx, t),
        )?;
        let (ln, un) = (lparams.len(), uf.params.len());
        let lrest = lrest_param.as_ref().map(|FunRestParam(_, _, t)| t.dupe());
        // When collecting all bounds, a rest parameter that is a destructor, an application or a
        // union stands for the structures it concretizes to, as for the spread of the arguments it
        // receives, and each of them feeds `l`'s parameters, as the spread of each does.
        // The spread of a generic keeps the generic, and that of a type that is not an array makes
        // an array of what it iterates.
        let urest = uf.rest_param.as_ref().map(|FunRestParam(_, _, t)| t.dupe());
        let urests: Vec<Type> = match &urest {
            Some(t) if self.collect_all_bounds => {
                let ts = if let TypeInner::GenericT(_) = self.resolve(cx, t).deref() {
                    vec![t.dupe()]
                } else {
                    match self.structure_of(cx, t)? {
                        Some(structure) => vec![structure],
                        None => match self.concretize(cx, t)? {
                            ts if ts.is_empty() => vec![t.dupe()],
                            ts => ts,
                        },
                    }
                };
                (ts.into_iter())
                    .map(|t| self.spread_array(cx, t))
                    .collect::<Result<_, _>>()?
            }
            _ => urest.iter().duped().collect(),
        };
        let urest = match urests.as_slice() {
            [only] => Some(only.dupe()),
            _ => urest,
        };
        // `u`'s parameters that only `l`'s rest parameter receives, when it is not an array.
        let mut into_lrest = Vec::new();
        for (i, up) in uf.params.iter().enumerate() {
            let ut = type_util::slot_value_t(&up.t, up.optional);
            if let Some(lp) = lparams.get(i) {
                self.flipped(|this| this.walk_to_slot(cx, &ut, &lp.t, lp.optional))?;
            } else if let Some(lrest) = &lrest {
                match self.rest_elem(cx, lrest, i - ln) {
                    Some((elem, optional)) => {
                        self.flipped(|this| this.walk_to_slot(cx, &ut, &elem, optional))?
                    }
                    None => into_lrest.push(ut.dupe()),
                }
            } else {
                // `l` lacks the parameter.
                self.account(cx, &ut);
            }
        }
        // `l`'s parameters that `u`'s rest parameter feeds.
        for urest in &urests {
            let finite = self.rest_is_array(cx, urest);
            for (i, lp) in lparams.iter().enumerate().skip(un) {
                match self.rest_elem(cx, urest, i - un) {
                    Some((elem, optional)) => {
                        let elem = type_util::slot_value_t(&elem, optional);
                        self.flipped(|this| this.walk_to_slot(cx, &elem, &lp.t, lp.optional))?
                    }
                    // Past the end of a tuple, the caller passes nothing.
                    None if finite => {
                        let reason = type_util::reason_of_t(urest).dupe();
                        let void = void::why(reason);
                        self.flipped(|this| this.walk_to_slot(cx, &void, &lp.t, lp.optional))?;
                    }
                    // When it is not an array, the reversal below covers them.
                    None => {}
                }
            }
        }
        let reason = type_util::reason_of_t(&lf.return_t).dupe();
        // A caller of `u` passes nothing for `l`'s extra parameters.
        if urest.is_none() {
            for lp in lparams.iter().skip(un) {
                let void = void::why(reason.dupe());
                self.flipped(|this| this.walk_to_slot(cx, &void, &lp.t, lp.optional))?;
            }
        }
        match (&urest, &lrest) {
            // `l`'s rest parameter receives `u`'s parameters past `l`'s and `u`'s rest parameter.
            (Some(urest), Some(lrest)) if un > ln && !self.rest_is_array(cx, urest) => {
                let tuple = reverse_resolve_spread_multiflow_subtype_full_no_resolution(
                    cx,
                    &reason,
                    uf.params.get(ln..).unwrap_or(&[]),
                    &uf.rest_param,
                    uf.strictness_kind,
                )?;
                self.flipped(|this| this.walk(cx, &tuple, lrest))?;
            }
            // `u`'s rest parameter feeds `l`'s remaining parameters: it is a subtype of their tuple,
            // as the flow-based solve's reversal builds it.
            (Some(urest), _) if !self.rest_is_array(cx, urest) => {
                let tuple = reverse_resolve_spread_multiflow_subtype_full_no_resolution(
                    cx,
                    &reason,
                    lparams.get(un..).unwrap_or(&[]),
                    &lrest_param,
                    lf.strictness_kind,
                )?;
                self.flipped(|this| this.walk(cx, urest, &tuple))?;
            }
            // `u`'s remaining parameters are the arguments `l`'s rest parameter receives.
            (_, Some(lrest)) if !self.rest_is_array(cx, lrest) && uf.rest_param.is_none() => {
                let args = std::mem::take(&mut into_lrest);
                let args = self.rest_args(cx, ureason, args, None);
                self.flipped(|this| this.walk(cx, &args, lrest))?;
            }
            // When `l`'s parameters also took elements of an array `u`'s rest parameter spreads,
            // `l`'s rest parameter receives a new array of the remaining elements. So does a marker
            // that collects all bounds in its place, also of `u`'s parameters past `l`'s, as the
            // spread of an array of unknown length makes it.
            (Some(urest), Some(lrest))
                if !self.rest_is_array(cx, lrest)
                    && (ln > un || self.collect_all_bounds)
                    && let Some(elem) = self.array_elem(cx, urest) =>
            {
                let params = uf.params.get(ln..).unwrap_or(&[]);
                let args = (params.iter())
                    .map(|param| type_util::slot_value_t(&param.t, param.optional))
                    .collect();
                let args = self.rest_args(cx, ureason, args, Some(elem));
                self.flipped(|this| this.walk(cx, &args, lrest))?;
            }
            // `u`'s rest parameter is a tuple: `l`'s rest parameter receives `u`'s parameters past
            // `l`'s and the elements of that tuple, as the call builds them (`multiflow_args`): an
            // array with a tuple view, which fits an `Array` as well as a tuple.
            (Some(urest), Some(lrest))
                if !self.rest_is_array(cx, lrest)
                    && let Some(elems) = tuple_elements(&self.resolve(cx, urest)) =>
            {
                let params = uf.params.get(ln..).unwrap_or(&[]);
                // `l`'s parameters past `u`'s took the first elements.
                let args: Vec<Type> = (params
                    .iter()
                    .map(|param| type_util::slot_value_t(&param.t, param.optional)))
                .chain(elems.into_iter().skip(ln.saturating_sub(un)))
                .collect();
                // A rest element of the tuple is the arguments' rest element, as the spread of the
                // tuple makes it.
                let rest = tuple_rest(&self.resolve(cx, urest));
                let args = self.rest_args(cx, ureason, args, rest);
                self.flipped(|this| this.walk(cx, &args, lrest))?;
            }
            (_, Some(lrest)) if !self.rest_is_array(cx, lrest) => {
                let tuple = reverse_resolve_spread_multiflow_subtype_full_no_resolution(
                    cx,
                    &reason,
                    uf.params.get(ln..).unwrap_or(&[]),
                    &uf.rest_param,
                    uf.strictness_kind,
                )?;
                self.flipped(|this| this.walk(cx, &tuple, lrest))?;
            }
            (Some(urest), Some(lrest)) => self.flipped(|this| this.walk(cx, urest, lrest))?,
            _ => {}
        }
        // As in subtyping, the types of two type guards are unified unless the upper one is
        // one-sided.
        if let (Some(lg), Some(ug)) = (&lf.type_guard, &uf.type_guard)
            && let (Some(lt), Some(ut)) = (&lg.type_guard, &ug.type_guard)
        {
            if ug.one_sided() {
                self.walk(cx, lt, ut)?;
            } else {
                self.walk_invariant(cx, lt, ut)?;
            }
        }
        // As in subtyping, receivers are compared unless both are methods.
        if !(lf.this_t.1.is_method() && uf.this_t.1.is_method()) {
            self.flipped(|this| this.walk(cx, &uf.this_t.0, &lf.this_t.0))?;
        }
        if crate::subtyping_kit::ignores_return(cx, uf, |cx, t| self.concretize(cx, t))? {
            return Ok(());
        }
        if let Some(ret_loc) = inline_return_loc {
            self.with_current_loc(Some(ret_loc), |this| {
                this.walk(cx, &lf.return_t, &uf.return_t)
            })
        } else {
            self.walk(cx, &lf.return_t, &uf.return_t)
        }
    }

    fn walk_prop<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        lp: &Property,
        up: &Property,
        lower_is_literal: bool,
    ) -> Result<(), FlowJsException> {
        let (lp, up) = (property::property_type(lp), property::property_type(up));
        self.walk_property_type(cx, &lp, &up, lower_is_literal)
    }

    /// Two properties, as subtyping compares them (`rec_flow_p`).
    fn walk_property_type<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        lp: &PropertyType,
        up: &PropertyType,
        lower_is_literal: bool,
    ) -> Result<(), FlowJsException> {
        // Read-write fields are unified, as subtyping does.
        if !lower_is_literal
            && let (
                PropertyType::OrdinaryField {
                    type_: lt,
                    polarity: Polarity::Neutral,
                    optional: lopt,
                },
                PropertyType::OrdinaryField {
                    type_: ut,
                    polarity: Polarity::Neutral,
                    optional: uopt,
                },
            ) = (lp, up)
        {
            return self.walk_invariant_slots(cx, (lt, *lopt), (ut, *uopt));
        }
        if let (Some(lr), Some(ur)) = (
            property::read_slot_of_property_type(lp),
            property::read_slot_of_property_type(up),
        ) {
            self.walk_slot(cx, (&lr.0, lr.1), (&ur.0, ur.1))?;
        }
        // The properties of an object literal are checked covariantly.
        if !lower_is_literal
            && let (Some(lw), Some(uw)) = (
                property::write_slot_of_property_type(lp, None),
                property::write_slot_of_property_type(up, None),
            )
        {
            self.flipped(|this| this.walk_slot(cx, (&uw.0, uw.1), (&lw.0, lw.1)))?;
        }
        Ok(())
    }

    /// A field of type `lt` with polarity `lpole` against one of type `ut` with polarity `upole`:
    /// read-write fields are unified, and the properties of an object literal are covariant.
    fn walk_field<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        lt: &Type,
        lpole: Polarity,
        ut: &Type,
        upole: Polarity,
        lower_is_literal: bool,
    ) -> Result<(), FlowJsException> {
        if lower_is_literal {
            return self.walk(cx, lt, ut);
        }
        match (lpole, upole) {
            (Polarity::Neutral, Polarity::Neutral) => self.walk_invariant(cx, lt, ut),
            (_, Polarity::Positive) => self.walk(cx, lt, ut),
            (_, Polarity::Negative) => self.flipped(|this| this.walk(cx, ut, lt)),
            (_, Polarity::Neutral) => {
                self.walk(cx, lt, ut)?;
                self.flipped(|this| this.walk(cx, ut, lt))
            }
        }
    }

    fn dict_key_subtype<'cx>(
        &self,
        cx: &mut Context<'cx>,
        a: &Type,
        b: &Type,
    ) -> Result<bool, FlowJsException> {
        if self.mentions(cx, a) || self.mentions(cx, b) {
            return Ok(false);
        }
        let env = self.env;
        let preserve = self.preserve;
        flow_js_utils::indexer_key_subtype(a, b, |x, y| {
            Ok(sandbox(cx, env, preserve, |cx| {
                FlowJs::speculative_subtyping_succeeds_with_flow_errors(cx, env, x, y)
            })? == Some(true))
        })
    }

    fn select_dicts_for_prop<'cx, 'd>(
        &mut self,
        cx: &mut Context<'cx>,
        name: &Name,
        dicts: &'d [DictType],
    ) -> Result<(Vec<&'d DictType>, bool), FlowJsException> {
        let mut matching = Vec::new();
        let mut unresolved = Vec::new();
        for d in dicts {
            if self.mentions(cx, &d.key) {
                unresolved.push(d);
            } else if self.key_fits(cx, name, d, true)? {
                matching.push(d);
            }
        }
        if matching.is_empty() {
            Ok((unresolved, true))
        } else if matching.len() > 1 {
            Ok((
                flow_js_utils::most_specific_dicts(matching, |a, b| {
                    self.dict_key_subtype(cx, a, b)
                })?,
                false,
            ))
        } else {
            Ok((matching, false))
        }
    }

    fn walk_props<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        lp: &properties::PropertiesMap,
        ld: &[DictType],
        up: &properties::PropertiesMap,
        ud: &[DictType],
        meta: LowerPropsMeta<'_>,
    ) -> Result<(), FlowJsException> {
        let LowerPropsMeta {
            is_object: lower_is_object,
            is_literal: lower_is_literal,
            inline_literal,
            inherited,
        } = meta;
        let prop_loc_of = |name: &Name, lprop: &Property| -> Option<ArgLoc> {
            (inline_literal && !inherited.contains(name))
                .then(|| inline_field_loc(lprop))
                .flatten()
        };
        // As with arguments, generic values go after the other props, which they are
        // instantiated against the evidence of: those of an object literal argument after the other
        // arguments and the hint.
        let mut generic_values = Vec::new();
        let mut others = Vec::new();
        for (name, uprop) in up.iter() {
            let is_generic = !property::read_slot_of_property_type(&property::property_type(uprop))
                .is_some_and(|(t, _)| self.marker_of(&self.resolve(cx, &t)).is_some())
                && match lp.get(name).and_then(property::read_t) {
                    Some(t) => self.is_generic_value(cx, &t)?,
                    None => false,
                };
            if is_generic {
                generic_values.push((name, uprop));
            } else {
                others.push((name, uprop));
            }
        }
        let generic_values = if self.in_args && lower_is_literal {
            for (name, uprop) in generic_values {
                if let Some(lprop) = lp.get(name) {
                    let prop_loc = prop_loc_of(name, lprop);
                    self.generic_props
                        .push((lprop.dupe(), uprop.dupe(), prop_loc));
                }
            }
            Vec::new()
        } else {
            generic_values
        };
        // The key and the value of indexers are compared as fields, before the properties, as
        // subtyping does.
        match (ld, ud) {
            ([l], [u]) => {
                let (lpole, upole) = (l.dict_polarity, u.dict_polarity);
                self.walk_field(cx, &l.key, lpole, &u.key, upole, lower_is_literal)?;
                self.walk_field(cx, &l.value, lpole, &u.value, upole, lower_is_literal)?;
            }
            (ld, ud) if !ld.is_empty() && !ud.is_empty() => {
                for (u_idx, u) in ud.iter().enumerate() {
                    if self.mentions(cx, &u.key) {
                        for l in ld {
                            // Skip lower dicts already exact-matched by another concrete upper
                            // dict so a marker-bearing `[k: K]: V` does not absorb unrelated
                            // concrete indexers like `[k: symbol]: boolean`.
                            let mut claimed = false;
                            if !self.mentions(cx, &l.key) {
                                for (other_idx, other_u) in ud.iter().enumerate() {
                                    if other_idx == u_idx || self.mentions(cx, &other_u.key) {
                                        continue;
                                    }
                                    if self.dict_key_subtype(cx, &l.key, &other_u.key)?
                                        && self.dict_key_subtype(cx, &other_u.key, &l.key)?
                                    {
                                        claimed = true;
                                        break;
                                    }
                                }
                            }
                            if claimed {
                                continue;
                            }
                            let (lpole, upole) = (l.dict_polarity, u.dict_polarity);
                            self.walk_field(cx, &l.key, lpole, &u.key, upole, lower_is_literal)?;
                            self.walk_field(
                                cx,
                                &l.value,
                                lpole,
                                &u.value,
                                upole,
                                lower_is_literal,
                            )?;
                        }
                        continue;
                    }
                    let mut covering = Vec::new();
                    let mut strictly_more_specific = Vec::new();
                    let mut with_markers = Vec::new();
                    for l in ld {
                        if self.mentions(cx, &l.key) {
                            with_markers.push(l);
                        } else if self.dict_key_subtype(cx, &u.key, &l.key)? {
                            covering.push(l);
                        } else if self.dict_key_subtype(cx, &l.key, &u.key)? {
                            strictly_more_specific.push(l);
                        }
                    }
                    let mut exact_concrete_match = false;
                    if !covering.is_empty() {
                        let specific = flow_js_utils::most_specific_dicts(covering, |a, b| {
                            self.dict_key_subtype(cx, a, b)
                        })?;
                        for l in &specific {
                            if self.dict_key_subtype(cx, &l.key, &u.key)? {
                                exact_concrete_match = true;
                            }
                            self.walk_field(
                                cx,
                                &l.value,
                                l.dict_polarity,
                                &u.value,
                                u.dict_polarity,
                                lower_is_literal,
                            )?;
                        }
                    }
                    for l in strictly_more_specific {
                        let mut shadowed = false;
                        for (other_idx, other_u) in ud.iter().enumerate() {
                            if other_idx == u_idx {
                                continue;
                            }
                            if self.dict_key_subtype(cx, &other_u.key, &u.key)?
                                && !self.dict_key_subtype(cx, &u.key, &other_u.key)?
                                && self.dict_key_subtype(cx, &l.key, &other_u.key)?
                            {
                                shadowed = true;
                                break;
                            }
                        }
                        if !shadowed {
                            self.walk_field(
                                cx,
                                &l.value,
                                l.dict_polarity,
                                &u.value,
                                u.dict_polarity,
                                lower_is_literal,
                            )?;
                        }
                    }
                    // Walk marker-bearing lower dicts unless `u` already has an exact concrete
                    // key match (otherwise e.g. `[k: string]` covering `[k: number]` would hide
                    // `[k: K]: V` from `[k: number]: number`).
                    if !exact_concrete_match {
                        for l in with_markers {
                            let (lpole, upole) = (l.dict_polarity, u.dict_polarity);
                            self.walk_field(cx, &l.key, lpole, &u.key, upole, lower_is_literal)?;
                            self.walk_field(
                                cx,
                                &l.value,
                                lpole,
                                &u.value,
                                upole,
                                lower_is_literal,
                            )?;
                        }
                    }
                }
            }
            _ => {}
        }
        for (name, uprop) in others.into_iter().chain(generic_values) {
            match lp.get(name) {
                Some(lprop) => {
                    let prop_loc = prop_loc_of(name, lprop);
                    self.with_current_loc(prop_loc, |this| {
                        this.walk_prop(cx, lprop, uprop, lower_is_literal)
                    })?;
                }
                // The indexer of `l` against the property, as two fields, as in subtyping, if the
                // name of the property fits its key: otherwise the key check of subtyping fails.
                None => {
                    let (specific, _) = if let [l] = ld {
                        if self.key_fits(cx, name, l, false)? {
                            (vec![l], false)
                        } else {
                            (vec![], false)
                        }
                    } else {
                        self.select_dicts_for_prop(cx, name, ld)?
                    };
                    if !specific.is_empty() {
                        let ufield = field_for_indexer(uprop);
                        for l in specific {
                            let lfield = PropertyType::OrdinaryField {
                                type_: l.value.dupe(),
                                polarity: l.dict_polarity,
                                optional: false,
                            };
                            self.walk_property_type(cx, &lfield, &ufield, lower_is_literal)?;
                        }
                    } else {
                        // `l` lacks the property.
                        for t in [property::read_t(uprop), property::write_t(uprop)]
                            .into_iter()
                            .flatten()
                        {
                            self.account(cx, &t);
                        }
                    }
                }
            }
        }
        if !ud.is_empty() && lower_is_object {
            for (name, lprop) in lp.iter() {
                if !up.contains_key(name) {
                    let prop_loc = prop_loc_of(name, lprop);
                    let lfield = field_for_indexer(lprop);
                    let (targets, walk_key) = if let [u] = ud {
                        (vec![u], true)
                    } else {
                        self.select_dicts_for_prop(cx, name, ud)?
                    };
                    for u in targets {
                        // The property against the indexer of `u`, as two fields, as in subtyping.
                        let ufield = PropertyType::OrdinaryField {
                            type_: u.value.dupe(),
                            polarity: u.dict_polarity,
                            optional: false,
                        };
                        self.with_current_loc(prop_loc.dupe(), |this| {
                            this.walk_property_type(cx, &lfield, &ufield, lower_is_literal)
                        })?;
                        if walk_key {
                            let reason = type_util::reason_of_t(&u.key).dupe();
                            let key_t = flow_js_utils::type_of_key_name_with_env(
                                self.env,
                                name.dupe(),
                                &reason,
                            );
                            self.walk(cx, &key_t, &u.key)?;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn walk_obj<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        lreason: &Reason,
        lo: &ObjType,
        uo: &ObjType,
    ) -> Result<(), FlowJsException> {
        if lo.props_tmap == uo.props_tmap
            && lo.call_t == uo.call_t
            && lo.flags.obj_kind == uo.flags.obj_kind
        {
            return Ok(());
        }
        let inline_literal =
            lo.literal.is_literal() && self.current_inline_kind() == InlineArgKind::Object;
        self.with_current_loc(None, |this| {
            let mut lp = cx.find_props(lo.props_tmap.dupe());
            let up = cx.find_props(uo.props_tmap.dupe());
            let ld = obj_type::get_dicts(&lo.flags.obj_kind).to_vec();
            let ud = obj_type::get_dicts(&uo.flags.obj_kind).to_vec();
            // What `l` does not have, subtyping looks up in its prototype: the statics of a class
            // inherit those of its superclass, and function statics inherit from `CallableFunction`.
            let inherited = if ld.is_empty() {
                this.fill_proto_props(cx, &lo.proto_t, &up, &mut lp, inline_literal)?
            } else {
                Vec::new()
            };
            this.walk_props(
                cx,
                &lp,
                &ld,
                &up,
                &ud,
                LowerPropsMeta {
                    is_object: true,
                    is_literal: lo.literal.is_literal(),
                    inline_literal,
                    inherited: &inherited,
                },
            )?;
            // As subtyping flows `mixed`, the unknown properties of an inexact object, to the indexer of
            // the other.
            if matches!(lo.flags.obj_kind, ObjKind::Inexact) && !ud.is_empty() {
                let r = flow_common::reason::mk_reason(None, lreason.loc().dupe());
                let mixed = flow_typing_type::type_::mixed_t::make_with_source(
                    r,
                    flow_typing_type::type_::MixedSource::UnknownUnspecifiedProperty,
                );
                for u in &ud {
                    this.walk(cx, &mixed, &u.value)?;
                }
            }
            // The keys of an object without an indexer go to the indexer of the other, as their union:
            // `empty` when it has none besides the other's props.
            if ld.is_empty() && !ud.is_empty() && lp.iter().all(|(name, _)| up.contains_key(name)) {
                let keys = type_util::union_of_ts(lreason.dupe(), Vec::new(), None);
                for u in &ud {
                    this.walk(cx, &keys, &u.key)?;
                }
            }
            if let (Some(lc), Some(uc)) = (lo.call_t, uo.call_t) {
                let lc = cx.find_call(lc);
                let uc = cx.find_call(uc);
                this.walk(cx, &lc, &uc)?;
            }
            Ok(())
        })
    }

    fn fill_proto_props<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        proto: &Type,
        up: &properties::PropertiesMap,
        lp: &mut properties::PropertiesMap,
        record_inherited: bool,
    ) -> Result<Vec<Name>, FlowJsException> {
        let proto_mentions = self.mentions(cx, proto);
        let missing: Vec<Name> = (up.iter())
            .filter(|(name, uprop)| {
                !lp.contains_key(name)
                    && (proto_mentions
                        || property::read_t(uprop).is_some_and(|t| self.mentions(cx, &t))
                        || property::write_t(uprop).is_some_and(|t| self.mentions(cx, &t)))
            })
            .map(|(name, _)| name.dupe())
            .collect();
        let mut added = Vec::new();
        for name in missing {
            if let Some(prop) = self.proto_prop(cx, proto, &name)? {
                if record_inherited {
                    added.push(name.dupe());
                }
                lp.insert(name, prop);
            }
        }
        Ok(added)
    }

    /// The property `name` of the prototype `proto`, own or inherited. The prototype of the statics
    /// of a class is its superclass, whose statics have the superclass of that as theirs.
    fn proto_prop<'cx>(
        &self,
        cx: &mut Context<'cx>,
        proto: &Type,
        name: &Name,
    ) -> Result<Option<Property>, FlowJsException> {
        let mut seen = Vec::new();
        let mut proto = proto.dupe();
        loop {
            let mut obj = self.resolve(cx, &proto);
            if let TypeInner::FunProtoT(reason) = obj.deref() {
                if let Some(fun_proto) = sandbox(cx, self.env, self.preserve, |cx| {
                    FlowJs::get_builtin_type_with_env(
                        cx,
                        self.env,
                        self.trace,
                        reason,
                        Some(true),
                        "CallableFunction",
                    )
                })? && let Some(i) = self.instance_of(cx, &fun_proto)?
                {
                    return self.inst_prop(cx, &i, name);
                }
                return Ok(None);
            }
            if let TypeInner::DefT(_, d) = obj.deref()
                && let DefTInner::ClassT(instance) = d.deref()
            {
                let Some(i) = self.instance_of(cx, instance)? else {
                    return Ok(None);
                };
                obj = self.resolve(cx, &i.static_);
            }
            let TypeInner::DefT(_, d) = obj.deref() else {
                return Ok(None);
            };
            let DefTInner::ObjT(o) = d.deref() else {
                return Ok(None);
            };
            if seen.contains(&addr(&obj)) {
                return Ok(None);
            }
            if let Some(prop) = cx.find_props(o.props_tmap.dupe()).get(name) {
                return Ok(Some(prop.dupe()));
            }
            seen.push(addr(&obj));
            proto = o.proto_t.dupe();
        }
    }

    /// The instances and object supertypes an instance inherits from, itself first: its `super_`
    /// chain and, for an interface, every supertype it extends (including intersections and
    /// utility-type destructors such as `Omit`/`Pick`/`Partial`/`Readonly`).
    fn ancestors<'cx>(
        &self,
        cx: &mut Context<'cx>,
        inst: &InstanceT,
    ) -> Result<Rc<[Ancestor]>, FlowJsException> {
        let key = std::ptr::from_ref(inst.deref()) as usize;
        if let Some(cached) = self.ancestors_cache.borrow().get(&key) {
            return Ok(cached.dupe());
        }
        let mut result: Vec<Ancestor> = Vec::new();
        let mut work = VecDeque::from([Ancestor::Instance(inst.dupe())]);
        // TODO: remove the cap on the number of ancestors.
        while let Some(ancestor) = work.pop_front()
            && result.len() < 32
        {
            let seen = match &ancestor {
                Ancestor::Instance(i) => result
                    .iter()
                    .any(|r| matches!(r, Ancestor::Instance(ri) if ri.ptr_eq(i))),
                Ancestor::Obj(o) => result
                    .iter()
                    .any(|r| matches!(r, Ancestor::Obj(ro) if Rc::ptr_eq(ro, o))),
                Ancestor::Any(_) => result.iter().any(|r| matches!(r, Ancestor::Any(_))),
            };
            if seen {
                continue;
            }
            // The interfaces a class implements (or an interface extends) are nominal ancestors,
            // after its superclass, which the class's members are looked up in first.
            let mut supers = match &ancestor {
                Ancestor::Instance(i) => {
                    let mut s = VecDeque::from([i.super_.dupe()]);
                    s.extend(i.implements.iter().duped());
                    s
                }
                Ancestor::Obj(o) => VecDeque::from([o.proto_t.dupe()]),
                Ancestor::Any(_) => VecDeque::new(),
            };
            let inst_for_loop = ancestor.as_instance().map(Dupe::dupe);
            let mut eval_env: Option<Option<FlowJsEnv>> = None;
            result.push(ancestor);
            let mut seen_supers = BTreeSet::new();
            let mut super_steps = 0;
            while let Some(sup) = supers.pop_front() {
                if super_steps >= 256 {
                    break;
                }
                super_steps += 1;
                let sup = self.resolve(cx, &sup);
                if !seen_supers.insert(addr(&sup)) {
                    continue;
                }
                match sup.deref() {
                    TypeInner::IntersectionT(_, rep) => {
                        let members: Vec<Type> = rep.members_iter().duped().collect();
                        for m in members.into_iter().rev() {
                            supers.push_front(m);
                        }
                    }
                    TypeInner::ThisInstanceT(d) => {
                        work.push_back(Ancestor::Instance(d.instance.dupe()));
                    }
                    TypeInner::DefT(_, d) => match d.deref() {
                        DefTInner::InstanceT(s) => {
                            work.push_back(Ancestor::Instance((**s).dupe()));
                        }
                        DefTInner::ObjT(o) => {
                            work.push_back(Ancestor::Obj(o.dupe()));
                        }
                        _ => {}
                    },
                    TypeInner::AnyT(..) => {
                        work.push_back(Ancestor::Any(sup.dupe()));
                    }
                    TypeInner::GenericT(g) if !self.vars.contains_key(&g.name) => {
                        supers.push_front(g.bound.dupe());
                    }
                    TypeInner::TypeAppT(_) | TypeInner::ThisTypeAppT(_) => {
                        if let Some(t) = self.expand_typeapp(cx, &sup) {
                            supers.push_front(t);
                        } else if let Some(t) = self.constructed(cx, &sup) {
                            supers.push_front(t);
                        }
                    }
                    TypeInner::EvalT { .. } => {
                        let next_env = eval_env.get_or_insert_with(|| match &inst_for_loop {
                            Some(i) => {
                                let targs: Vec<Type> =
                                    i.inst.type_args.iter().map(|(_, _, t, _)| t.dupe()).collect();
                                flow_typing_flow_common::instantiation_utils::type_app_expansion::push_instance_unless_loop(
                                    cx,
                                    self.env,
                                    &i.inst.class_id,
                                    &targs,
                                )
                            }
                            None => Some(self.env.dupe()),
                        });
                        if let Some(env) = next_env
                            && let Some(t) = self.evaluate_super_eval_t(cx, env, &sup)?
                        {
                            supers.push_front(t);
                        }
                    }
                    _ => {}
                }
            }
        }
        let result: Rc<[Ancestor]> = result.into();
        self.ancestors_cache.borrow_mut().insert(key, result.dupe());
        Ok(result)
    }

    /// Whether `inst` or one of its ancestors may declare a call signature. A class or interface
    /// declares one whatever its type arguments, so the ancestors are read without them, unlike in
    /// `ancestors`, which substitutes them into each member.
    fn declares_call<'cx>(&self, cx: &mut Context<'cx>, inst: &InstanceT) -> bool {
        let mut seen: Vec<InstanceT> = Vec::new();
        let mut classes: Vec<usize> = Vec::new();
        let mut work = vec![inst.dupe()];
        while let Some(i) = work.pop() {
            if i.inst.inst_call_t.is_some() {
                return true;
            }
            if seen.iter().any(|s| s.ptr_eq(&i)) {
                continue;
            }
            let mut supers = vec![i.super_.dupe()];
            supers.extend(i.implements.iter().duped());
            seen.push(i);
            while let Some(sup) = supers.pop() {
                let sup = self.resolve(cx, &sup);
                match sup.deref() {
                    TypeInner::IntersectionT(_, rep) => supers.extend(rep.members_iter().duped()),
                    TypeInner::ThisInstanceT(d) => work.push(d.instance.dupe()),
                    TypeInner::DefT(_, d) => match d.deref() {
                        DefTInner::InstanceT(s) => work.push((**s).dupe()),
                        DefTInner::ObjT(o) => {
                            if o.call_t.is_some() {
                                return true;
                            }
                            supers.push(o.proto_t.dupe());
                        }
                        _ => {}
                    },
                    TypeInner::EvalT { .. } => return true,
                    TypeInner::TypeAppT(_) | TypeInner::ThisTypeAppT(_) => {
                        match self.class_of_app(cx, &sup) {
                            Some((class, _)) if classes.contains(&addr(&class)) => {}
                            Some((class, instance)) => {
                                classes.push(addr(&class));
                                supers.push(instance);
                            }
                            // A superclass that is a value with a construct signature, or another
                            // type that the expansion gets.
                            None => return true,
                        }
                    }
                    _ => {}
                }
            }
        }
        false
    }

    /// The class or interface that the application `t` applies, if it applies one, and what it
    /// stands for without the type arguments.
    fn class_of_app<'cx>(&self, cx: &mut Context<'cx>, t: &Type) -> Option<(Type, Type)> {
        let (type_, is_bare_type_heritage) = match t.deref() {
            TypeInner::TypeAppT(a) => (a.type_.dupe(), false),
            TypeInner::ThisTypeAppT(a) => (
                a.type_.dupe(),
                matches!(a.kind, ThisTypeAppKind::Type(_)) && a.targs.is_none(),
            ),
            _ => return None,
        };
        let mut class = self.resolve(cx, &type_);
        if let TypeInner::NamespaceT(ns) = class.deref()
            && !flow_js_utils::is_ts_enum_symbol(&ns.namespace_symbol)
        {
            class = self.resolve(cx, &ns.values_type);
        }
        if is_bare_type_heritage
            && matches!(class.deref(), TypeInner::DefT(_, d) if matches!(d.deref(), DefTInner::TypeT(_, _)))
        {
            return None;
        }
        // A class imported as a type.
        let class = match class.deref() {
            TypeInner::DefT(_, d) if let DefTInner::TypeT(_, inner) = d.deref() => {
                self.resolve(cx, inner)
            }
            _ => class,
        };
        let class = match class.deref() {
            TypeInner::DefT(_, d) if let DefTInner::PolyT(p) = d.deref() => {
                self.resolve(cx, &p.t_out)
            }
            _ => class,
        };
        let TypeInner::DefT(_, d) = class.deref() else {
            return None;
        };
        match d.deref() {
            // The instance type of a class, or the application of an imported class.
            DefTInner::ClassT(instance) => {
                let instance = instance.dupe();
                Some((class, instance))
            }
            // An interface.
            DefTInner::TypeT(_, instance) => {
                let instance = self.resolve(cx, instance);
                matches!(instance.deref(), TypeInner::DefT(_, d)
                    if matches!(d.deref(), DefTInner::InstanceT(_)))
                .then(|| (class.dupe(), instance))
            }
            _ => None,
        }
    }

    /// The construct signatures of an interface value, as `collect_construct_ts` gets them: its
    /// own, then the class value it extends (`interface I extends typeof C`), which constructs the
    /// class's instance.
    fn construct_signatures<'cx>(&self, cx: &mut Context<'cx>, i: &InstanceT) -> Vec<Type> {
        let mut signatures = match i.inst.inst_construct_t {
            Some(id) => {
                let ctor = cx.find_call(id);
                let ctor = self.resolve(cx, &ctor);
                match ctor.deref() {
                    TypeInner::IntersectionT(_, rep) => rep.members_iter().duped().collect(),
                    _ => vec![ctor],
                }
            }
            None => Vec::new(),
        };
        if matches!(i.inst.inst_kind, InstanceKind::InterfaceKind { .. }) {
            let mut supers = vec![i.super_.dupe()];
            while let Some(sup) = supers.pop() {
                let sup = self.resolve(cx, &sup);
                match sup.deref() {
                    TypeInner::IntersectionT(_, rep) => supers.extend(rep.members_iter().duped()),
                    TypeInner::TypeAppT(_) | TypeInner::ThisTypeAppT(_) => {
                        if let Some(t) = self.expand_typeapp(cx, &sup) {
                            supers.push(t);
                        }
                    }
                    _ if flow_js_utils::is_class_value(&sup) => signatures.push(sup),
                    _ => {}
                }
            }
        }
        signatures
    }

    /// What a class extends when its superclass is a value with a construct signature (`class B
    /// extends Promise<T>`, with `declare var Promise: PromiseConstructor`), as subtyping gets it:
    /// what the first construct signature that takes the type arguments returns.
    fn constructed<'cx>(&self, cx: &mut Context<'cx>, t: &Type) -> Option<Type> {
        let (type_, targs) = match t.deref() {
            TypeInner::TypeAppT(a) => (a.type_.dupe(), a.targs.dupe()),
            TypeInner::ThisTypeAppT(a) if matches!(a.kind, ThisTypeAppKind::Value) => (
                a.type_.dupe(),
                a.targs.clone().unwrap_or_else(|| Rc::from([])),
            ),
            _ => return None,
        };
        let c = self.resolve(cx, &type_);
        let TypeInner::DefT(_, d) = c.deref() else {
            return None;
        };
        let DefTInner::InstanceT(i) = d.deref() else {
            return None;
        };
        let signatures = self.construct_signatures(cx, i);
        signatures.iter().find_map(|signature| {
            let signature = self.resolve(cx, signature);
            let TypeInner::DefT(_, d) = signature.deref() else {
                return None;
            };
            match d.deref() {
                DefTInner::FunT(_, f) if targs.is_empty() => Some(f.return_t.dupe()),
                DefTInner::ClassT(instance) if targs.is_empty() => Some(instance.dupe()),
                DefTInner::PolyT(p)
                    if targs.len() <= p.tparams.len()
                        && p.tparams
                            .iter()
                            .skip(targs.len())
                            .all(|tp| tp.default.is_some()) =>
                {
                    let mut map = FlowOrdMap::new();
                    for (i, tparam) in p.tparams.iter().enumerate() {
                        let targ = match (targs.get(i), &tparam.default) {
                            (Some(t), _) => t.dupe(),
                            (None, Some(default)) => subst(cx, &map, default),
                            (None, None) => return None,
                        };
                        map.insert(tparam.name.dupe(), targ);
                    }
                    let f = subst(cx, &map, &p.t_out);
                    match self.resolve(cx, &f).deref() {
                        TypeInner::DefT(_, d) => match d.deref() {
                            DefTInner::FunT(_, f) => Some(f.return_t.dupe()),
                            DefTInner::ClassT(instance) => Some(instance.dupe()),
                            _ => None,
                        },
                        _ => None,
                    }
                }
                _ => None,
            }
        })
    }

    /// The `any` that an instance extends, itself or through an ancestor, if it does.
    fn any_super<'cx>(
        &self,
        cx: &mut Context<'cx>,
        inst: &InstanceT,
    ) -> Result<Option<Type>, FlowJsException> {
        Ok(self.ancestors(cx, inst)?.iter().find_map(|a| match a {
            Ancestor::Any(t) => Some(t.dupe()),
            Ancestor::Obj(_) => None,
            Ancestor::Instance(i) => {
                let sup = self.resolve(cx, &i.super_);
                let class = match sup.deref() {
                    TypeInner::TypeAppT(a) => self.resolve(cx, &a.type_),
                    TypeInner::ThisTypeAppT(a) => self.resolve(cx, &a.type_),
                    _ => return matches!(sup.deref(), TypeInner::AnyT(..)).then_some(sup),
                };
                // An application of `Class<any>` or a type alias of `any` makes an instance that is `any`.
                let sup = match class.deref() {
                    TypeInner::DefT(_, d)
                        if let DefTInner::ClassT(instance) | DefTInner::TypeT(_, instance) =
                            d.deref() =>
                    {
                        self.resolve(cx, instance)
                    }
                    _ => class,
                };
                matches!(sup.deref(), TypeInner::AnyT(..)).then_some(sup)
            }
        }))
    }

    fn props_of_ancestors<'cx>(
        &self,
        cx: &mut Context<'cx>,
        ancestors: &[Ancestor],
    ) -> properties::PropertiesMap {
        let mut map = BTreeMap::new();
        for a in ancestors {
            match a {
                Ancestor::Instance(i) => {
                    for id in [i.inst.own_props.dupe(), i.inst.proto_props.dupe()] {
                        for (name, prop) in cx.find_props(id).iter() {
                            map.entry(name.dupe()).or_insert_with(|| prop.dupe());
                        }
                    }
                }
                Ancestor::Obj(o) => {
                    for (name, prop) in cx.find_props(o.props_tmap.dupe()).iter() {
                        map.entry(name.dupe()).or_insert_with(|| prop.dupe());
                    }
                }
                Ancestor::Any(_) => {}
            }
        }
        properties::PropertiesMap::from_btree_map(map)
    }

    /// The fields and methods of an instance, including inherited ones.
    fn inst_props<'cx>(
        &self,
        cx: &mut Context<'cx>,
        inst: &InstanceT,
    ) -> Result<properties::PropertiesMap, FlowJsException> {
        let ancestors = self.ancestors(cx, inst)?;
        Ok(self.props_of_ancestors(cx, &ancestors))
    }

    /// The field or method `name` of an instance, its own or an inherited one.
    fn inst_prop<'cx>(
        &self,
        cx: &mut Context<'cx>,
        inst: &InstanceT,
        name: &Name,
    ) -> Result<Option<Property>, FlowJsException> {
        Ok(self.ancestors(cx, inst)?.iter().find_map(|a| match a {
            Ancestor::Instance(i) => [i.inst.own_props.dupe(), i.inst.proto_props.dupe()]
                .into_iter()
                .find_map(|id| cx.find_props(id).get(name).map(|p| p.dupe())),
            Ancestor::Obj(o) => cx
                .find_props(o.props_tmap.dupe())
                .get(name)
                .map(|p| p.dupe()),
            Ancestor::Any(_) => None,
        }))
    }

    fn dicts_of_ancestors<'cx>(
        &self,
        cx: &mut Context<'cx>,
        ancestors: &[Ancestor],
    ) -> Vec<DictType> {
        let mut result: Vec<DictType> = Vec::new();
        for a in ancestors {
            let prev_len = result.len();
            let dicts: &[DictType] = match a {
                Ancestor::Instance(i) => &i.inst.inst_dicts,
                Ancestor::Obj(o) => obj_type::get_dicts(&o.flags.obj_kind),
                Ancestor::Any(_) => &[],
            };
            for d in dicts.iter() {
                if !result[..prev_len].iter().any(|existing| {
                    flow_typing_flow_common::concrete_type_eq::eq_with_env(
                        cx,
                        self.env,
                        &existing.key,
                        &d.key,
                    )
                }) {
                    result.push(d.dupe());
                }
            }
        }
        result
    }

    /// Two type applications, by their expansions.
    fn walk_expansions<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        l: &Type,
        u: &Type,
    ) -> Result<(), FlowJsException> {
        match (self.expand_typeapp(cx, l), self.expand_typeapp(cx, u)) {
            (Some(l), Some(u)) => self.walk(cx, &l, &u),
            (Some(l), None) => self.walk(cx, &l, u),
            (None, Some(u)) => self.walk(cx, l, &u),
            (None, None) => self.give_up(cx, "type application", l, u),
        }
    }

    /// Runs `f` inside the structural comparison of `l` and `u`, unless the walk is already
    /// nested too deeply in the same pair on both sides. As in TypeScript's `isDeeplyNestedType`,
    /// a side counts an enclosing comparison of the same pair only if its type arguments nest no
    /// deeper there: a type argument of the enclosing type (`Iterable<T>` in `Iterable<Iterable<T>>`)
    /// is not a recursive expansion of it.
    fn nested<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        key: Nesting,
        (ldepth, udepth): (usize, usize),
        f: impl FnOnce(&mut Self, &mut Context<'cx>) -> Result<(), FlowJsException>,
    ) -> Result<(), FlowJsException> {
        let enclosing = self.nesting.iter().filter(|(k, _, _)| *k == key);
        let lower = enclosing.clone().filter(|(_, l, _)| ldepth >= *l).count();
        let upper = enclosing.filter(|(_, _, u)| udepth >= *u).count();
        if lower >= MAX_NESTING && upper >= MAX_NESTING {
            return Ok(());
        }
        self.nesting.push((key, ldepth, udepth));
        let result = f(self, cx);
        self.nesting.pop();
        result
    }

    /// How deeply the type arguments of `t` nest, up to a small limit.
    fn depth_of<'cx>(&self, cx: &mut Context<'cx>, t: &Type, level: usize) -> usize {
        if level > MAX_TARG_DEPTH {
            return level;
        }
        let t = self.resolve(cx, t);
        let targs: Vec<Type> = match t.deref() {
            TypeInner::TypeAppT(a) => a.targs.iter().duped().collect(),
            TypeInner::ThisTypeAppT(a) => a.targs.iter().flat_map(|ts| ts.iter().duped()).collect(),
            TypeInner::DefT(_, d) => match d.deref() {
                DefTInner::InstanceT(i) => return self.inst_depth(cx, i, level),
                DefTInner::ArrT(a) => match a.deref() {
                    ArrType::ArrayAT(a) => vec![a.elem_t.dupe()],
                    ArrType::TupleAT(a) => vec![a.elem_t.dupe()],
                    ArrType::ROArrayAT(a) => vec![a.elem_t.dupe()],
                },
                _ => return level,
            },
            _ => return level,
        };
        targs
            .iter()
            .map(|t| self.depth_of(cx, t, level + 1))
            .max()
            .unwrap_or(level)
    }

    fn inst_depth<'cx>(&self, cx: &mut Context<'cx>, i: &InstanceT, level: usize) -> usize {
        i.inst
            .type_args
            .iter()
            .map(|(_, _, t, _)| self.depth_of(cx, t, level + 1))
            .max()
            .unwrap_or(level)
    }

    fn walk_inst<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        li: &InstanceT,
        u: &Type,
        ui: &InstanceT,
    ) -> Result<(), FlowJsException> {
        let key = Nesting::Classes(Some(li.inst.class_id.dupe()), Some(ui.inst.class_id.dupe()));
        let depths = (self.inst_depth(cx, li, 0), self.inst_depth(cx, ui, 0));
        let (li, u, ui) = (li.dupe(), u.dupe(), ui.dupe());
        self.nested(cx, key, depths, move |this, cx| {
            this.walk_inst_(cx, &li, &u, &ui)
        })
    }

    fn walk_inst_<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        li: &InstanceT,
        u: &Type,
        ui: &InstanceT,
    ) -> Result<(), FlowJsException> {
        // As in subtyping, an inline interface, such as `Readonly` of an instance, is the same
        // class as no other instance.
        let li_ancestors = self.ancestors(cx, li)?;
        let ancestor = li_ancestors
            .iter()
            .filter_map(Ancestor::as_instance)
            .find(|a| flow_js_utils::is_same_instance_type(a, ui));
        if let Some(a) = ancestor {
            let loose = a.inst.strictness_kind.join(ui.inst.strictness_kind);
            let pairs: Vec<(Type, Type, Polarity)> = a
                .inst
                .type_args
                .iter()
                .zip(ui.inst.type_args.iter())
                .map(|((_, _, l, _), (_, _, u, p))| {
                    (l.dupe(), u.dupe(), unannotated_variance(*p, loose))
                })
                .collect();
            for (l, u, p) in pairs {
                self.walk_by_polarity(cx, &l, &u, p)?;
            }
            return Ok(());
        }
        // A class that extends `any` meets the other instance through that `any`, as in subtyping.
        if let Some(any) = self.any_super(cx, li)? {
            return self.walk(cx, &any, u);
        }
        if matches!(ui.inst.inst_kind, InstanceKind::InterfaceKind { .. }) {
            let ui_ancestors = self.ancestors(cx, ui)?;
            // The call and construct signatures, as in structural subtyping.
            let mut signatures = false;
            let slots: [fn(&Ancestor) -> Option<i32>; 2] =
                [Ancestor::call_t, Ancestor::construct_t];
            for slot in slots {
                let Some(usig) = ui_ancestors.iter().find_map(slot) else {
                    continue;
                };
                signatures = true;
                if let Some(lsig) = li_ancestors.iter().find_map(slot) {
                    let (lsig, usig) = (cx.find_call(lsig), cx.find_call(usig));
                    self.walk(cx, &lsig, &usig)?;
                }
            }
            let lp = self.props_of_ancestors(cx, &li_ancestors);
            let up = self.props_of_ancestors(cx, &ui_ancestors);
            let ld = self.dicts_of_ancestors(cx, &li_ancestors);
            let ud = self.dicts_of_ancestors(cx, &ui_ancestors);
            if up.is_empty() && ud.is_empty() {
                if signatures {
                    return Ok(());
                }
                let l = Type::new(TypeInner::DefT(
                    type_util::reason_of_t(u).dupe(),
                    DefT::new(DefTInner::InstanceT(Rc::new(li.dupe()))),
                ));
                return self.give_up(cx, "interface without members", &l, u);
            }
            return self.walk_props(cx, &lp, &ld, &up, &ud, LowerPropsMeta::non_object());
        }
        Ok(())
    }

    fn walk_arr<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        la: &ArrType,
        ua: &ArrType,
    ) -> Result<(), FlowJsException> {
        match (la, ua) {
            // As in subtyping, the elements of a literal are compared covariantly, and read-write
            // elements of other tuples are unified, unless either tuple is from TypeScript.
            (ArrType::TupleAT(lt), ArrType::TupleAT(ut)) => {
                let literal = lt.literal.is_literal();
                let strictness = lt.strictness_kind.join(ut.strictness_kind);
                let pairs: Vec<(TupleElement, TupleElement)> = lt
                    .elements
                    .iter()
                    .zip(ut.elements.iter())
                    .map(|(l, u)| (l.clone(), u.clone()))
                    .collect();
                for (l, u) in pairs {
                    self.walk_tuple_element(cx, &l, &u, literal, strictness)?;
                }
                if let Some(lrest) = &lt.rest {
                    let lrest = lrest.clone();
                    let extra_u: Vec<TupleElement> = ut
                        .elements
                        .iter()
                        .skip(lt.elements.len())
                        .cloned()
                        .collect();
                    for u in extra_u {
                        self.walk_tuple_element(cx, &lrest, &u, literal, strictness)?;
                    }
                } else {
                    self.lacks_elements(cx, lt.elements.len(), &ut.elements);
                }
                if let Some(urest) = &ut.rest {
                    let urest = urest.clone();
                    let extra_l: Vec<TupleElement> = lt
                        .elements
                        .iter()
                        .skip(ut.elements.len())
                        .cloned()
                        .collect();
                    for l in extra_l {
                        self.walk_tuple_element(cx, &l, &urest, literal, strictness)?;
                    }
                }
                if let (Some(lrest), Some(urest)) = (&lt.rest, &ut.rest) {
                    self.walk_tuple_element(cx, lrest, urest, literal, strictness)?;
                }
                Ok(())
            }
            (_, ArrType::ROArrayAT(u)) => {
                let l = arr_elem(la);
                self.walk(cx, &l, &u.elem_t)
            }
            // A fresh array literal is checked covariantly, and so is an array when either array
            // is from TypeScript, as in subtyping.
            (ArrType::ArrayAT(l), ArrType::ArrayAT(u))
                if l.fresh
                    || l.strictness_kind
                        .join(u.strictness_kind)
                        .is_typescript_loose() =>
            {
                self.walk(cx, &l.elem_t, &u.elem_t)
            }
            (ArrType::ArrayAT(l), ArrType::ArrayAT(u)) => {
                self.walk_invariant(cx, &l.elem_t, &u.elem_t)
            }
            (ArrType::TupleAT(l), ArrType::ArrayAT(u))
                if l.strictness_kind
                    .join(u.strictness_kind)
                    .is_typescript_loose() =>
            {
                self.walk(cx, &l.elem_t, &u.elem_t)
            }
            (ArrType::TupleAT(l), ArrType::ArrayAT(u)) => {
                self.walk(cx, &l.elem_t, &u.elem_t)?;
                self.flipped(|this| this.walk(cx, &u.elem_t, &l.elem_t))
            }
            (ArrType::ArrayAT(l), ArrType::TupleAT(u)) => match &l.tuple_view {
                Some(view) => {
                    let literal = l.literal.is_literal();
                    let strictness = u.strictness_kind;
                    let pairs: Vec<(TupleElement, TupleElement)> = view
                        .elements
                        .iter()
                        .zip(u.elements.iter())
                        .map(|(l, u)| (l.clone(), u.clone()))
                        .collect();
                    for (l, u) in pairs {
                        self.walk_tuple_element(cx, &l, &u, literal, strictness)?;
                    }
                    if let Some(lrest) = &view.rest {
                        let lrest = lrest.clone();
                        let extra_u: Vec<TupleElement> = u
                            .elements
                            .iter()
                            .skip(view.elements.len())
                            .cloned()
                            .collect();
                        for u in extra_u {
                            self.walk_tuple_element(cx, &lrest, &u, literal, strictness)?;
                        }
                    } else {
                        self.lacks_elements(cx, view.elements.len(), &u.elements);
                    }
                    if let Some(urest) = &u.rest {
                        let urest = urest.clone();
                        let extra_l: Vec<TupleElement> = view
                            .elements
                            .iter()
                            .skip(u.elements.len())
                            .cloned()
                            .collect();
                        for l in extra_l {
                            self.walk_tuple_element(cx, &l, &urest, literal, strictness)?;
                        }
                    }
                    if let (Some(lrest), Some(urest)) = (&view.rest, &u.rest) {
                        self.walk_tuple_element(cx, lrest, urest, literal, strictness)?;
                    }
                    Ok(())
                }
                None if self.collect_all_bounds => {
                    let elem_t = l.elem_t.dupe();
                    for ue in u.elements.iter() {
                        self.walk_slot(cx, (&elem_t, false), (&ue.t, ue.optional))?;
                    }
                    if let Some(urest) = &u.rest {
                        self.walk(cx, &elem_t, &urest.t)?;
                    }
                    Ok(())
                }
                None => Ok(()),
            },
            (ArrType::ROArrayAT(l), ArrType::TupleAT(u)) if self.collect_all_bounds => {
                let elem_t = l.elem_t.dupe();
                for ue in u.elements.iter() {
                    self.walk_slot(cx, (&elem_t, false), (&ue.t, ue.optional))?;
                }
                if let Some(urest) = &u.rest {
                    self.walk(cx, &elem_t, &urest.t)?;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// Walks two generalized tuple item lists element by element, mirroring
    /// `subtyping_kit::generic_tuple_subtype`.
    fn walk_generic_tuple_items<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        lower: &[(GenericTupleElement, Type)],
        lower_literal: bool,
        upper: &[(GenericTupleElement, Type)],
        strictness: TypeStrictnessKind,
    ) -> Result<(), FlowJsException> {
        use GenericTupleElement as G;
        let is_rest = |item: &G| matches!(item, G::Rest { .. });
        let is_required = |item: &G| {
            matches!(
                item,
                G::Element {
                    optional: false,
                    ..
                }
            )
        };
        let slot = |item: &G| match item {
            G::Element {
                polarity, optional, ..
            } => Some((*polarity, *optional)),
            G::Rest { polarity } => Some((*polarity, false)),
            G::Variadic { .. } => None,
        };
        let expanded_lower;
        let lower = if lower.iter().any(|(item, _)| slot(item).is_none())
            && !upper.iter().any(|(item, _)| slot(item).is_none())
        {
            expanded_lower = self.expand_variadics_for_concrete_target(cx, lower)?;
            expanded_lower.as_slice()
        } else {
            lower
        };
        let lower_rest = lower.iter().any(|(item, _)| is_rest(item));
        let upper_variable = upper
            .iter()
            .any(|(item, _)| slot(item).is_none() || is_rest(item));
        let upper_min_length = upper
            .iter()
            .filter(|(item, _)| slot(item).is_none() || is_required(item))
            .count();
        if !((lower_rest || lower.len() >= upper_min_length)
            && (upper_variable || (!lower_rest && lower.len() <= upper.len())))
        {
            return Ok(());
        }
        let num_start = upper
            .iter()
            .position(|(item, _)| is_rest(item))
            .unwrap_or(upper.len());
        let num_end = upper.len()
            - upper
                .iter()
                .rposition(|(item, _)| is_rest(item))
                .map_or(0, |i| i + 1);
        for (n, (lower_item, t1)) in lower.iter().enumerate() {
            let position = if upper_variable && n >= num_start {
                (upper.len() - 1).checked_sub((lower.len() - 1 - n).min(num_end))
            } else {
                Some(n)
            };
            let Some((upper_item, t2)) = position.and_then(|i| upper.get(i)) else {
                return Ok(());
            };
            match (slot(lower_item), slot(upper_item)) {
                _ if is_required(upper_item) && !is_required(lower_item) => return Ok(()),
                (Some((_, opt1)), Some((p2, opt2))) => {
                    let uopt = opt2 && opt1;
                    match (lower_literal, p2) {
                        (true, _) | (_, Polarity::Positive) => {
                            self.walk_slot(cx, (t1, opt1), (t2, uopt))?;
                        }
                        (_, Polarity::Neutral) if strictness.is_typescript_loose() => {
                            self.walk_slot(cx, (t1, opt1), (t2, uopt))?;
                        }
                        (_, Polarity::Negative) => {
                            self.flipped(|this| this.walk_slot(cx, (t2, uopt), (t1, opt1)))?;
                        }
                        (_, Polarity::Neutral) => {
                            self.walk_invariant_slots(cx, (t1, opt1), (t2, uopt))?;
                        }
                    }
                }
                (None, None) => {
                    self.walk(cx, t1, t2)?;
                }
                (None, Some(_)) if is_rest(upper_item) => {
                    let arr = Type::new(TypeInner::DefT(
                        type_util::reason_of_t(t2).dupe(),
                        DefT::new(DefTInner::ArrT(Rc::new(ArrType::ArrayAT(Box::new(
                            ArrayATData {
                                elem_t: t2.dupe(),
                                tuple_view: None,
                                react_dro: None,
                                strictness_kind: strictness,
                                literal: ArrLiteral::NonLiteral,
                                fresh: false,
                            },
                        ))))),
                    ));
                    self.walk(cx, t1, &arr)?;
                }
                (None, Some(_)) | (Some(_), None) => return Ok(()),
            }
        }
        Ok(())
    }

    /// Whether `t` is a generalized tuple type or an unevaluated spread-tuple destructor
    /// (possibly wrapped in `ReadOnlyType` / `PartialType` / `RequiredType`).
    fn is_spread_or_generic_tuple<'cx>(&self, cx: &mut Context<'cx>, t: &Type) -> bool {
        let mut cur = self.resolve(cx, t);
        let mut env: Option<FlowJsEnv> = None;
        loop {
            if is_generic_tuple_type(&cur) {
                return true;
            }
            match cur.deref() {
                TypeInner::EvalT {
                    type_,
                    defer_use_t,
                    id,
                } => match defer_use_t.2.deref() {
                    Destructor::SpreadTupleType(_) => return true,
                    Destructor::ReadOnlyType
                    | Destructor::PartialType
                    | Destructor::RequiredType => {
                        let Some(next_env) =
                            env.as_ref().unwrap_or(self.env).push_eval_unless_loop(id)
                        else {
                            return false;
                        };
                        env = Some(next_env);
                        cur = self.resolve(cx, type_);
                    }
                    _ => return false,
                },
                _ => return false,
            }
        }
    }

    /// Expands leading fixed-length tuple spreads up to `fixed_count` and returns the remaining
    /// `CallArg`s for the rest parameter, or `None` if an unknown-length spread precedes
    /// `fixed_count`.
    fn slice_call_args_after_fixed<'cx>(
        &self,
        cx: &mut Context<'cx>,
        args: &[CallArg],
        fixed_count: usize,
    ) -> Option<Vec<CallArg>> {
        let mut out = Vec::with_capacity(args.len());
        for arg in args {
            if out.len() >= fixed_count {
                out.push(arg.dupe());
                continue;
            }
            match arg.deref() {
                CallArgInner::Arg(..) => out.push(arg.dupe()),
                CallArgInner::SpreadArg(spread) => {
                    let resolved = self.resolve(cx, &spread.0);
                    let TypeInner::DefT(_, d) = resolved.deref() else {
                        return None;
                    };
                    let DefTInner::ArrT(a) = d.deref() else {
                        return None;
                    };
                    let elems = match a.deref() {
                        ArrType::TupleAT(tup) if !tup.inexact && tup.rest.is_none() => {
                            &tup.elements
                        }
                        ArrType::ArrayAT(arr)
                            if let Some(view) = &arr.tuple_view
                                && !view.inexact
                                && view.rest.is_none() =>
                        {
                            &view.elements
                        }
                        _ => return None,
                    };
                    for elem in elems.iter() {
                        out.push(CallArg::arg(
                            type_util::slot_value_t(&elem.t, elem.optional),
                            None,
                            InlineArgKind::None,
                        ));
                    }
                }
            }
        }
        Some(out.into_iter().skip(fixed_count).collect())
    }

    /// Mirrors `subtyping_kit::expand_variadics_for_concrete_target` recursively for non-marker
    /// variadics.
    fn expand_variadics_for_concrete_target<'cx>(
        &self,
        cx: &mut Context<'cx>,
        lower: &[(GenericTupleElement, Type)],
    ) -> Result<Vec<(GenericTupleElement, Type)>, FlowJsException> {
        use GenericTupleElement as G;
        fn expand_one<'cx>(
            walker: &Walker<'_>,
            cx: &mut Context<'cx>,
            t: &Type,
            polarity: Polarity,
            seen: &mut Vec<flow_typing_generics::GenericId>,
            out: &mut Vec<(G, Type)>,
        ) {
            if walker.mentions(cx, t) {
                out.push((G::Variadic { polarity }, t.dupe()));
                return;
            }
            let resolved = walker.resolve(cx, t);
            let mut cur = match resolved.deref() {
                TypeInner::GenericT(deref!(GenericTData { id, bound, .. })) => {
                    if seen.contains(id) {
                        out.push((G::Variadic { polarity }, t.dupe()));
                        return;
                    }
                    seen.push(id.clone());
                    Some((bound.dupe(), true))
                }
                TypeInner::NominalT { nominal_type, .. } => {
                    nominal_type.upper_t.as_ref().map(|b| (b.dupe(), false))
                }
                _ => None,
            };
            let mut pushed = if matches!(&cur, Some((_, true))) {
                1
            } else {
                0
            };
            while let Some((b, _)) = &cur {
                let b = walker.resolve(cx, b);
                if let TypeInner::GenericT(deref!(GenericTData { id, bound, .. })) = b.deref() {
                    if seen.contains(id) {
                        cur = None;
                        break;
                    }
                    seen.push(id.clone());
                    pushed += 1;
                    cur = Some((bound.dupe(), true));
                } else {
                    cur = Some((b, false));
                    break;
                }
            }
            let did_expand = if let Some((bound, _)) = cur {
                if let Some((inner, _, _)) = generic_tuple_elements(&bound) {
                    for (inner_item, inner_t) in inner {
                        match inner_item {
                            G::Element { name, optional, .. } => out.push((
                                G::Element {
                                    name,
                                    optional,
                                    polarity,
                                },
                                inner_t,
                            )),
                            G::Rest { .. } => out.push((G::Rest { polarity }, inner_t)),
                            G::Variadic { .. } => {
                                expand_one(walker, cx, &inner_t, polarity, seen, out);
                            }
                        }
                    }
                    true
                } else if let Some((inner, _, _)) = arr_tuple_elements(&bound) {
                    for (inner_item, inner_t) in inner {
                        let mapped = match inner_item {
                            G::Element { name, optional, .. } => G::Element {
                                name,
                                optional,
                                polarity,
                            },
                            G::Rest { .. } => G::Rest { polarity },
                            G::Variadic { .. } => G::Variadic { polarity },
                        };
                        out.push((mapped, inner_t));
                    }
                    true
                } else if let Some(elem_t) = walker.array_elem(cx, &bound) {
                    out.push((G::Rest { polarity }, elem_t));
                    true
                } else {
                    false
                }
            } else {
                false
            };
            seen.truncate(seen.len() - pushed);
            if !did_expand {
                out.push((G::Variadic { polarity }, t.dupe()));
            }
        }
        let mut expanded: Vec<(G, Type)> = Vec::with_capacity(lower.len());
        let mut seen = Vec::new();
        for (item, t) in lower {
            match *item {
                G::Variadic { polarity } => {
                    expand_one(self, cx, t, polarity, &mut seen, &mut expanded);
                }
                _ => expanded.push((item.clone(), t.dupe())),
            }
        }
        collapse_generic_tuple_rests(&mut expanded);
        Ok(expanded)
    }

    /// Converts call arguments for a generalized tuple rest parameter into generalized tuple
    /// elements, keeping spreads structural rather than flattening them into an array.
    fn call_args_as_generic_tuple<'cx>(
        &self,
        cx: &mut Context<'cx>,
        args: &[CallArg],
    ) -> Result<Option<Vec<(GenericTupleElement, Type)>>, FlowJsException> {
        use GenericTupleElement as G;
        let mut items = Vec::new();
        for arg in args {
            match arg.deref() {
                CallArgInner::Arg(t, _, _) => {
                    items.push((
                        G::Element {
                            name: None,
                            optional: false,
                            polarity: Polarity::Neutral,
                        },
                        t.dupe(),
                    ));
                }
                CallArgInner::SpreadArg(spread) => {
                    let resolved = self.resolve(cx, &spread.0);
                    if let Some((elems, _, _)) = generic_tuple_elements(&resolved) {
                        for (item, elem_t) in elems {
                            let item = match item {
                                G::Element { name, optional, .. } => G::Element {
                                    name,
                                    optional,
                                    polarity: Polarity::Neutral,
                                },
                                G::Rest { .. } => G::Rest {
                                    polarity: Polarity::Neutral,
                                },
                                G::Variadic { .. } => G::Variadic {
                                    polarity: Polarity::Neutral,
                                },
                            };
                            items.push((item, elem_t));
                        }
                    } else if let Some((elems, _, _)) = arr_tuple_elements(&resolved) {
                        items.extend(elems);
                    } else if let Some(elem_t) = self.array_elem(cx, &resolved) {
                        items.push((
                            G::Rest {
                                polarity: Polarity::Neutral,
                            },
                            elem_t,
                        ));
                    } else if matches!(resolved.deref(), TypeInner::GenericT(_)) {
                        items.push((
                            G::Variadic {
                                polarity: Polarity::Neutral,
                            },
                            resolved,
                        ));
                    } else if let Some(elem_t) = self.iterable_elem(cx, &resolved)? {
                        items.push((
                            G::Rest {
                                polarity: Polarity::Neutral,
                            },
                            elem_t,
                        ));
                    } else {
                        return Ok(None);
                    }
                }
            }
        }
        Ok(Some(items))
    }

    /// Two tuple elements, as subtyping compares them (`tuple_element_compat`): the lower slot's
    /// values go into the upper slot, which takes `undefined` only when the lower element is
    /// optional too, reversed for a write-only element and unified for a read-write one, unless
    /// the tuples are from TypeScript.
    fn walk_tuple_element<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        l: &TupleElement,
        u: &TupleElement,
        literal: bool,
        strictness: TypeStrictnessKind,
    ) -> Result<(), FlowJsException> {
        let uopt = u.optional && l.optional;
        match (literal, u.polarity) {
            (true, _) | (_, Polarity::Positive) => {
                self.walk_slot(cx, (&l.t, l.optional), (&u.t, uopt))
            }
            (_, Polarity::Neutral) if strictness.is_typescript_loose() => {
                self.walk_slot(cx, (&l.t, l.optional), (&u.t, uopt))
            }
            (_, Polarity::Negative) => {
                self.flipped(|this| this.walk_slot(cx, (&u.t, uopt), (&l.t, l.optional)))
            }
            (_, Polarity::Neutral) => {
                self.walk_invariant_slots(cx, (&l.t, l.optional), (&u.t, uopt))
            }
        }
    }

    /// The array that the spread of `t` makes: `t` itself when it is an array, a generic with an
    /// array bound, `any` or a marker, and else an array of what it iterates, which a generic keeps
    /// as its bound.
    fn spread_array<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        t: Type,
    ) -> Result<Type, FlowJsException> {
        let resolved = self.resolve(cx, &t);
        let bound = match resolved.deref() {
            TypeInner::GenericT(generic) => generic.bound.dupe(),
            // A generic tuple type is an array through its upper bound, and its spread keeps it, as
            // the call's spread does.
            TypeInner::NominalT { nominal_type, .. }
                if is_generic_tuple_type(&resolved)
                    && let Some(upper) = &nominal_type.upper_t =>
            {
                upper.dupe()
            }
            _ => resolved.dupe(),
        };
        if self.rest_is_array(cx, &bound)
            || matches!(bound.deref(), TypeInner::AnyT(..))
            || !self.markers_in(cx, &t).is_empty()
        {
            return Ok(t);
        }
        let reason = type_util::reason_of_t(&t).dupe();
        let env = self.env;
        let Some(elem) = solve_marker(cx, env, self.trace, &reason, |cx, elem| {
            let any = any_t::untyped(reason.dupe());
            let targs = vec![elem, any.dupe(), any];
            let iterable =
                FlowJs::get_builtin_typeapp_with_env(cx, env, &reason, None, "Iterable", targs);
            (t.dupe(), iterable)
        })?
        else {
            return Ok(t);
        };
        let array = mk_array(&reason, vec![elem]);
        Ok(match resolved.deref() {
            TypeInner::GenericT(generic) => {
                Type::new(TypeInner::GenericT(Box::new(GenericTData {
                    bound: array,
                    ..(**generic).clone()
                })))
            }
            _ => array,
        })
    }

    /// The array of the arguments a rest parameter receives, `mk_tuple` of `ts` and `rest`. For a
    /// tvar, its element type is a tvar of its reason that collects each argument, as
    /// `multiflow_args` makes it, by which the spread of the array tells it apart from the other
    /// arrays it spreads, such as those of the members of a union hint.
    fn rest_args<'cx>(
        &self,
        cx: &mut Context<'cx>,
        reason: &Reason,
        ts: Vec<Type>,
        rest: Option<Type>,
    ) -> Type {
        let collector = TypeCollector::create();
        (ts.iter().chain(&rest)).for_each(|t| collector.add(t.dupe()));
        let args = mk_tuple(reason, ts, rest, false);
        if self.collect_all_bounds
            && let TypeInner::DefT(_, d) = args.deref()
            && let DefTInner::ArrT(a) = d.deref()
            && let ArrType::ArrayAT(arr) = a.deref()
        {
            let elem_reason = reason.dupe().replace_desc(None);
            let elem_t = tvar_resolver::mk_fully_resolved_of_collector(cx, elem_reason, &collector);
            let arr = ArrType::ArrayAT(Box::new(ArrayATData {
                elem_t,
                ..(**arr).clone()
            }));
            return Type::new(TypeInner::DefT(
                reason.dupe(),
                DefT::new(DefTInner::ArrT(Rc::new(arr))),
            ));
        }
        args
    }

    /// Whether a rest parameter's type is an array or tuple, so that `rest_elem` answers for it.
    fn rest_is_array<'cx>(&self, cx: &mut Context<'cx>, rest: &Type) -> bool {
        let rest = self.resolve(cx, rest);
        matches!(rest.deref(), TypeInner::DefT(_, d) if matches!(d.deref(), DefTInner::ArrT(_)))
    }

    /// The element type of an array of unknown length.
    fn array_elem<'cx>(&self, cx: &mut Context<'cx>, t: &Type) -> Option<Type> {
        let t = self.resolve(cx, t);
        let TypeInner::DefT(_, d) = t.deref() else {
            return None;
        };
        let DefTInner::ArrT(a) = d.deref() else {
            return None;
        };
        match a.deref() {
            ArrType::ArrayAT(a) if a.tuple_view.is_none() => Some(a.elem_t.dupe()),
            ArrType::ROArrayAT(a) => Some(a.elem_t.dupe()),
            _ => None,
        }
    }

    /// The type of the `index`th argument that a rest parameter of type `rest` receives, and whether
    /// it may be omitted.
    fn rest_elem<'cx>(
        &self,
        cx: &mut Context<'cx>,
        rest: &Type,
        index: usize,
    ) -> Option<(Type, bool)> {
        let rest = self.resolve(cx, rest);
        match rest.deref() {
            TypeInner::DefT(_, d) => match d.deref() {
                DefTInner::ArrT(a) => match a.deref() {
                    ArrType::ArrayAT(a) => match &a.tuple_view {
                        Some(view) => view.elements.get(index).map(|e| (e.t.dupe(), e.optional)),
                        None => Some((a.elem_t.dupe(), false)),
                    },
                    ArrType::ROArrayAT(a) => Some((a.elem_t.dupe(), false)),
                    ArrType::TupleAT(t) => (t.elements.get(index))
                        .map(|e| (e.t.dupe(), e.optional))
                        .or_else(|| t.rest.as_ref().map(|e| (e.t.dupe(), false))),
                },
                _ => None,
            },
            _ => None,
        }
    }

    /// `l` against a union: the members of the same shape as `l`, and only when there are none, the
    /// member that is a bare marker, if there is exactly one.
    fn walk_to_union<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        l: &Type,
        members: Vec<Type>,
    ) -> Result<(), FlowJsException> {
        self.reach_bare_members(members.iter());
        if members.iter().any(|m| m.ptr_eq(l)) {
            return Ok(());
        }
        // As in subtyping, a member that `l` is a quick subtype of, such as `mixed`, takes it
        // without a speculation over the members, which bounds nothing. A marker that collects all
        // bounds gets the evidence of the other members all the same, as the flow of a hint goes to
        // each member alone.
        let flattened = type_mapper::union_flatten(cx, members.iter().duped());
        if !self.collect_all_bounds
            && (flattened.iter()).any(|m| type_util::quick_subtype(None::<&mut fn(&Type)>, l, m))
        {
            return Ok(());
        }
        // A type flows to a bounded type through its lower bound: a member whose lower bound is a
        // union, such as `React.Node`, stands for the members of that union, also in a nested
        // union.
        let resolved_l = self.resolve(cx, l);
        let members = self
            .flatten_aliases(cx, members)
            .into_iter()
            .map(|m| {
                let resolved = self.resolve(cx, &m);
                match flow_js_utils::as_bounded(cx, &resolved) {
                    Some((_, _, id))
                        if let Some(lower) = id.lower_t()
                            && !same_nominal(&resolved_l, &resolved)
                            && let lower = self.resolve(cx, lower)
                            && matches!(lower.deref(), TypeInner::UnionT(..)) =>
                    {
                        lower
                    }
                    _ => m,
                }
            })
            .collect();
        let members = self.flatten_aliases(cx, members);
        // A member that is the same type as an earlier one, or applies the same alias to the same
        // type arguments, is that member.
        let members = members
            .into_iter()
            .fold(Vec::new(), |mut kept: Vec<Type>, m| {
                if !kept.iter().any(|k| self.same_type(cx, k, &m)) {
                    kept.push(m);
                }
                kept
            });
        let n_members = members.len();
        let (naked, others): (Vec<Type>, Vec<Type>) = members
            .into_iter()
            .partition(|m| self.marker_of(m).is_some());
        self.reach_bare_members(naked.iter());
        let lhead = self.head(cx, l);
        // An instance also has the shape of its nominal ancestors.
        let inst_ancestors = match self.instance_of(cx, l)? {
            Some(i) if matches!(lhead, Head::Inst(_)) => Some(self.ancestors(cx, &i)?),
            _ => None,
        };
        let ancestors: Vec<ALocId> = match &inst_ancestors {
            Some(inst_ancestors) => inst_ancestors
                .iter()
                .filter_map(Ancestor::as_instance)
                .filter(|a| {
                    a.inst.class_id != ALocId::none()
                        && !matches!(
                            a.inst.inst_kind,
                            InstanceKind::InterfaceKind { inline: true, .. }
                        )
                })
                .map(|a| a.inst.class_id.dupe())
                .collect(),
            None => Vec::new(),
        };
        // A callable object, instance or class also matches a function type, through its call
        // signature, as in subtyping.
        let callable = match &inst_ancestors {
            Some(inst_ancestors) => inst_ancestors.iter().any(|a| a.call_t().is_some()),
            None => {
                matches!(lhead, Head::Obj | Head::Inst(_) | Head::Class)
                    && self.has_call_signature(cx, l)?
            }
        };
        let mut matching = Vec::new();
        for m in &others {
            let m = self.resolve(cx, m);
            let mhead = self.head(cx, &m);
            // An array type also matches an interface that it fits, such as `Iterable`, which
            // subtyping compares structurally.
            let fitting_interface = lhead == Head::Arr
                && matches!(mhead, Head::Inst(_))
                && matches!(
                    self.instance_of(cx, &m)?,
                    Some(i) if matches!(i.inst.inst_kind, InstanceKind::InterfaceKind { .. })
                )
                && self.fits_open(cx, l, &m)?;
            // An array type stands for its builtin class against an instance, as subtyping
            // relates an instance to the array type the member concretizes to: an `Array` to an
            // array, a `ReadonlyArray` to a read-only array, and nothing to a tuple.
            let array_class = match (&lhead, &mhead) {
                (Head::Inst(_), Head::Arr) => match self.structure_of(cx, &m)?.as_deref() {
                    Some(TypeInner::DefT(_, d)) if let DefTInner::ArrT(a) = d.deref() => {
                        match a.deref() {
                            ArrType::ArrayAT(_) => Some("Array"),
                            ArrType::ROArrayAT(_) => Some("ReadonlyArray"),
                            ArrType::TupleAT(_) => None,
                        }
                    }
                    _ => None,
                },
                _ => None,
            };
            if lhead != Head::Other
                && (mhead == lhead
                    || (lhead == Head::Void && mhead == Head::TsVoid)
                    || matches!(&mhead, Head::Inst(c) if ancestors.contains(c))
                    || array_class.is_some_and(|name| {
                        (ancestors.iter())
                            .any(|c| flow_js_utils::is_builtin_class_id(name, c.dupe(), cx))
                    })
                    || (callable && mhead == Head::Fun)
                    || fitting_interface)
            {
                matching.push(m);
            }
        }
        // Of objects, drop the members whose literal property, a discriminant, differs from that of
        // `l`. A member that only the exactness of the others leaves is not one that the flow-based
        // solve tries alone: it tries it speculatively with them, and if `l` does not fit it even with
        // the markers open, and there is no bare marker to go on to, the match fails.
        if matching.len() > 1 && lhead == Head::Obj {
            let narrowed = self.discriminated(cx, l, &matching, true);
            if naked.is_empty()
                && let [only] = narrowed.as_slice()
                && self.discriminated(cx, l, &matching, false).len() > 1
                && !self.fits_open(cx, l, only)?
            {
                return Ok(());
            }
            if !narrowed.is_empty() {
                matching = narrowed;
            }
        }
        // When collecting all bounds, a member that is `any` gives evidence too, as `l` flowing to
        // it does.
        if self.collect_all_bounds {
            matching.extend(
                (others.iter())
                    .map(|m| self.resolve(cx, m))
                    .filter(|m| matches!(m.deref(), TypeInner::AnyT(..))),
            );
            if !matching.is_empty() {
                for m in &matching {
                    self.walk(cx, l, m)?;
                }
                return Ok(());
            }
        }
        // With a bare marker among the members, a member that `l` does not fit even with the markers
        // open fails in the speculative match of the flow-based solve, which goes on to the marker.
        if matching.len() == 1 && !naked.is_empty() && !self.fits_open(cx, l, &matching[0])? {
            matching.clear();
        }
        // A member of a union that the flow-based solve would try alone: its evidence is kept
        // unless it contradicts itself, as when the flows of that member fail.
        if matching.len() == 1 && n_members > 1 {
            let snapshot = self.snapshot();
            self.walk(cx, l, &matching[0])?;
            if !self.self_consistent(cx, &snapshot.vars)? {
                self.restore(snapshot);
            }
            return Ok(());
        }
        // Like the speculative match of the flow-based solve, the first of several members that
        // has the properties of `l` and whose evidence agrees with the evidence so far. A member
        // without markers matches when `l` is a subtype of it, and is skipped otherwise. If no
        // member matches, the speculative match goes on to the bare marker, if there is one.
        if matching.len() > 1 {
            if self.walk_matching_union_member(cx, l, &matching, true)? {
                return Ok(());
            }
            if naked.is_empty() {
                return Ok(());
            }
            matching.clear();
        }
        for m in &matching {
            self.walk(cx, l, m)?;
        }
        if matching.is_empty() {
            match naked.as_slice() {
                // Nothing is inferred to the bare marker from a type that is already one of the other
                // members.
                [_] if self.within_members(cx, l, &others)? => {}
                // A primitive or a literal gives no evidence through an object or interface type.
                [only]
                    if matches!(
                        self.resolve(cx, l).deref(),
                        TypeInner::DefT(_, d) if is_atomic(d)
                    ) =>
                {
                    self.walk(cx, l, only)?;
                }
                // A type that fits another member, an object or interface type, is not inferred
                // to the bare marker. A member that `l` does not fit even with the markers open
                // gives none, as its speculative match in the flow-based solve fails.
                [only] => {
                    let mut fits = false;
                    for m in &others {
                        if self.mentions(cx, m)
                            && self.is_object_or_interface(cx, m)
                            && self.fits_open(cx, l, m)?
                        {
                            fits = true;
                            self.walk(cx, l, m)?;
                        }
                    }
                    if !fits {
                        self.walk(cx, l, only)?;
                    }
                }
                // Of several members that may match, as the speculative match of the flow-based
                // solve, the first that gives evidence that agrees with the evidence so far, and
                // none if no member does. A class or interface that `l` does not fit even with the
                // markers open does not match, as subtyping compares `l` with it directly.
                [] => {
                    let l_mentions = self.mentions(cx, l);
                    let candidates: Vec<Type> = others
                        .iter()
                        .filter(|m| {
                            (l_mentions || self.mentions(cx, m))
                                && lhead.may_match(&self.head(cx, m))
                        })
                        .duped()
                        .collect();
                    if candidates.len() < 2 {
                        // As the speculative match of the flow-based solve, the one member that
                        // may match gives no evidence if `l`, with the solution so far in place of
                        // the markers, does not fit it.
                        let snapshot = self.snapshot();
                        for m in &others {
                            self.walk(cx, l, m)?;
                        }
                        if let [only] = candidates.as_slice()
                            && !self.fits_solution_so_far(cx, l, only)?
                        {
                            self.restore(snapshot);
                        }
                        return Ok(());
                    }
                    for m in &candidates {
                        if matches!(self.head(cx, m), Head::Inst(_) | Head::Obj)
                            && !self.fits_open(cx, l, m)?
                        {
                            continue;
                        }
                        let snapshot = self.snapshot();
                        let before = self.evidence_count();
                        self.walk(cx, l, m)?;
                        if self.evidence_count() > before && self.agrees_with(cx, &snapshot.vars)? {
                            return Ok(());
                        }
                        self.restore(snapshot);
                    }
                }
                // Of several bare markers, the first, which the speculative match of the
                // flow-based solve tries first, unless `l` is already one of the other members.
                [first, ..] => {
                    if !self.within_members(cx, l, &others)? {
                        self.walk(cx, l, first)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// The members of a union, with a member that stands for a union, such as an alias of one or
    /// an application of a generic alias of one, replaced by its members.
    fn flatten_aliases<'cx>(&self, cx: &mut Context<'cx>, members: Vec<Type>) -> Vec<Type> {
        let mut flat = Vec::with_capacity(members.len());
        let mut work: Vec<Type> = members.into_iter().rev().collect();
        let mut budget = 64;
        while let Some(m) = work.pop() {
            let resolved = self.resolve(cx, &m);
            let union = match resolved.deref() {
                // A large union, such as one of many literals, is kept whole: matching its
                // members one by one costs more than it tells.
                TypeInner::UnionT(_, rep)
                    if flat.len() + work.len() + rep.members_iter().count() <= MAX_FLAT_MEMBERS =>
                {
                    Some(resolved.dupe())
                }
                TypeInner::TypeAppT(a) if self.is_alias(cx, &a.type_) => self
                    .expand_typeapp(cx, &resolved)
                    .map(|expanded| self.resolve(cx, &expanded))
                    .filter(|expanded| matches!(expanded.deref(), TypeInner::UnionT(..))),
                _ => None,
            };
            if budget > 0
                && let Some(union) = union
                && let TypeInner::UnionT(_, rep) = union.deref()
            {
                budget -= 1;
                let inner: Vec<Type> = rep.members_iter().duped().collect();
                work.extend(inner.into_iter().rev());
                continue;
            }
            flat.push(m);
        }
        flat
    }

    /// Whether the name of a property fits the key of an indexer, as subtyping checks before it
    /// compares the property with the indexer. A key with markers is taken to fit.
    fn key_fits<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        name: &Name,
        dict: &DictType,
        preserve_numeric: bool,
    ) -> Result<bool, FlowJsException> {
        if self.mentions(cx, &dict.key) {
            return Ok(true);
        }
        let env = self.env;
        let reason = type_util::reason_of_t(&dict.key).dupe();
        // When routing among multiple indexers, keep `NumericStrKeyT` so numeric property names
        // like `0` match `[index: number]`; preserve `type_of_key_name_with_env` for a single dict
        // so the walk mirrors single-dict subtyping.
        let key_t = if preserve_numeric {
            flow_js_utils::type_of_key_name(name.dupe(), &reason)
        } else {
            flow_js_utils::type_of_key_name_with_env(env, name.dupe(), &reason)
        };
        let ok = sandbox(cx, env, self.preserve, |cx| {
            FlowJs::speculative_subtyping_succeeds_with_flow_errors(cx, env, &key_t, &dict.key)
        })?;
        Ok(ok != Some(false))
    }

    /// What the placeholder `t` of a template literal type gives the placeholder of the type
    /// argument `name` that it is matched with, as in `flow_matched_placeholder`: `t` itself if it
    /// fits the bound of the type parameter, and otherwise the template literal type `${t}`.
    fn matched_placeholder<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        t: &Type,
        name: &SubstName,
    ) -> Result<Type, FlowJsException> {
        let env = self.env;
        let fits = match self.tparams.get(name) {
            Some(tparam) if !is_mixed_or_any(&tparam.bound) => {
                let bound = tparam.bound.dupe();
                sandbox(cx, env, self.preserve, |cx| {
                    FlowJs::speculative_subtyping_succeeds_with_flow_errors(cx, env, t, &bound)
                })? == Some(true)
            }
            _ => false,
        };
        if fits {
            return Ok(t.dupe());
        }
        crate::template_literal_type::template_of_placeholder(
            cx,
            env,
            self.trace,
            type_util::reason_of_t(t),
            true,
            t,
        )
    }

    /// Whether `t` is an uninformative upper bound (`unknown`, a union containing `unknown`, or a
    /// type alias expanding to one).
    fn is_uninformative_upper<'cx>(&self, cx: &mut Context<'cx>, t: &Type, depth: usize) -> bool {
        if depth >= 4 {
            return false;
        }
        let resolved = self.resolve(cx, t);
        match resolved.deref() {
            TypeInner::DefT(_, d) => matches!(
                d.deref(),
                DefTInner::MixedT(MixedFlavor::MixedEverything, _)
            ),
            TypeInner::UnionT(_, rep) => rep
                .members_iter()
                .any(|m| self.is_uninformative_upper(cx, m, depth + 1)),
            TypeInner::TypeAppT(a) if self.is_alias(cx, &a.type_) => self
                .expand_typeapp(cx, &resolved)
                .is_some_and(|e| self.is_uninformative_upper(cx, &e, depth + 1)),
            _ => false,
        }
    }

    /// Whether `t` is empty (`empty`, a union whose members are all empty, or a type alias
    /// expanding to empty).
    fn is_empty_bound<'cx>(&self, cx: &mut Context<'cx>, t: &Type, depth: usize) -> bool {
        if depth >= 4 {
            return false;
        }
        let resolved = self.resolve(cx, t);
        match resolved.deref() {
            TypeInner::DefT(_, d) => matches!(d.deref(), DefTInner::EmptyT),
            TypeInner::UnionT(_, rep) => rep
                .members_iter()
                .all(|m| self.is_empty_bound(cx, m, depth + 1)),
            TypeInner::TypeAppT(a) if self.is_alias(cx, &a.type_) => self
                .expand_typeapp(cx, &resolved)
                .is_some_and(|e| self.is_empty_bound(cx, &e, depth + 1)),
            _ => false,
        }
    }

    /// Whether `t` is `any`, a placeholder, a union containing one, or a type alias expanding to
    /// one.
    fn has_any_or_placeholder<'cx>(&self, cx: &mut Context<'cx>, t: &Type, depth: usize) -> bool {
        if depth == 0 && flow_js_utils::tvar_visitors::has_placeholders(cx, t) {
            return true;
        }
        if depth >= 4 {
            return false;
        }
        let resolved = self.resolve(cx, t);
        match resolved.deref() {
            TypeInner::AnyT(..) | TypeInner::PlaceholderT(_) => true,
            TypeInner::UnionT(_, rep) => rep
                .members_iter()
                .any(|m| self.has_any_or_placeholder(cx, m, depth + 1)),
            TypeInner::TypeAppT(a) if self.is_alias(cx, &a.type_) => self
                .expand_typeapp(cx, &resolved)
                .is_some_and(|e| self.has_any_or_placeholder(cx, &e, depth + 1)),
            _ => false,
        }
    }

    /// Whether `t` is a degenerate bound (`any`, `empty`, or a placeholder) that must not replace
    /// an `unknown` upper bound.
    fn is_degenerate_bound<'cx>(&self, cx: &mut Context<'cx>, t: &Type) -> bool {
        self.has_any_or_placeholder(cx, t, 0) || self.is_empty_bound(cx, t, 0)
    }

    /// If walking a union member since `snapshot` gave at least one unconstrained marker only
    /// uninformative (`unknown` or `empty`) upper bound(s), and added no other evidence to any
    /// marker or deferred queue, returns each vacuous marker paired with whether it received
    /// `empty`.
    fn vacuous_upper_markers<'cx>(
        &self,
        cx: &mut Context<'cx>,
        snapshot: &Snapshot,
    ) -> Option<Vec<(SubstName, bool)>> {
        if self.deferred.len() != snapshot.deferred.len()
            || self.pending_spreads.len() != snapshot.pending_spreads.len()
            || self.spread_tuple_pairs.len() != snapshot.spread_tuple_pairs.len()
            || self.generic_props.len() != snapshot.generic_props_len
        {
            return None;
        }
        let mut vacuous = Vec::new();
        for (name, now) in &self.vars {
            let Some(old) = snapshot.vars.get(name) else {
                continue;
            };
            let added_lower = newly_direct(&old.lower, &now.lower).next().is_some()
                || now.lower.len() > old.lower.len();
            let added_exact = now.exact.len() > old.exact.len();
            let added_placeholder = old.placeholder.is_none() && now.placeholder.is_some();
            let added_upper = newly_direct(&old.upper, &now.upper).next().is_some()
                || now.upper.len() > old.upper.len();
            if !added_lower && !added_exact && !added_placeholder && !added_upper {
                continue;
            }
            if added_lower
                || added_exact
                || added_placeholder
                || !now.lower.is_empty()
                || !now.exact.is_empty()
                || now.placeholder.is_some()
                || !old
                    .upper
                    .iter()
                    .all(|(t, _)| self.is_uninformative_upper(cx, t, 0))
            {
                return None;
            }
            let mut marker_has_empty = false;
            for (t, _) in &now.upper[old.upper.len()..] {
                if self.is_empty_bound(cx, t, 0) {
                    marker_has_empty = true;
                } else if !self.is_uninformative_upper(cx, t, 0) {
                    return None;
                }
            }
            vacuous.push((name.dupe(), marker_has_empty));
        }
        (!vacuous.is_empty()).then_some(vacuous)
    }

    /// Whether walking a candidate member since `before` improves `vacuous` without touching any
    /// non-vacuous marker or deferred queue, without adding lower/exact bounds on `vacuous`, and
    /// without adding degenerate bounds on any marker.
    fn improves_vacuous_markers<'cx>(
        &self,
        cx: &mut Context<'cx>,
        before: &Snapshot,
        vacuous: &[(SubstName, bool)],
        allow_unknown_fallback: bool,
    ) -> Option<VacuousImprovement> {
        if self.deferred.len() != before.deferred.len()
            || self.pending_spreads.len() != before.pending_spreads.len()
            || self.spread_tuple_pairs.len() != before.spread_tuple_pairs.len()
            || self.generic_props.len() != before.generic_props_len
        {
            return None;
        }
        for (name, now) in &self.vars {
            let Some(old) = before.vars.get(name) else {
                continue;
            };
            if old.placeholder.is_none() && now.placeholder.is_some() {
                return None;
            }
            let is_vacuous = vacuous.iter().any(|(v, _)| v == name);
            if !is_vacuous {
                if now.lower.len() > old.lower.len()
                    || newly_direct(&old.lower, &now.lower).next().is_some()
                    || now.upper.len() > old.upper.len()
                    || newly_direct(&old.upper, &now.upper).next().is_some()
                    || now.exact.len() > old.exact.len()
                {
                    return None;
                }
                continue;
            }
            let any_bad_lower = now.lower[old.lower.len()..]
                .iter()
                .map(|(t, _)| t)
                .chain(newly_direct(&old.lower, &now.lower))
                .any(|t| self.is_degenerate_bound(cx, t));
            let any_bad_upper = now.upper[old.upper.len()..]
                .iter()
                .map(|(t, _)| t)
                .chain(newly_direct(&old.upper, &now.upper))
                .any(|t| self.is_degenerate_bound(cx, t));
            let any_bad_exact = now.exact[old.exact.len()..]
                .iter()
                .any(|t| self.is_degenerate_bound(cx, t));
            if any_bad_lower || any_bad_upper || any_bad_exact {
                return None;
            }
        }
        let mut concrete = false;
        for (name, _) in vacuous {
            let (Some(old), Some(now)) = (before.vars.get(name), self.vars.get(name)) else {
                return None;
            };
            if now.lower.len() > old.lower.len()
                || newly_direct(&old.lower, &now.lower).next().is_some()
                || now.exact.len() > old.exact.len()
            {
                return None;
            }
            let mut new_uppers = newly_direct(&old.upper, &now.upper).peekable();
            if new_uppers.peek().is_none() && direct(&old.upper).next().is_none() {
                return None;
            }
            if new_uppers.any(|t| !self.is_uninformative_upper(cx, t, 0)) {
                concrete = true;
            }
        }
        if concrete {
            Some(VacuousImprovement::Concrete)
        } else if allow_unknown_fallback {
            Some(VacuousImprovement::UnknownFallback)
        } else {
            None
        }
    }

    /// Whether every marker in `vacuous` that had an `empty` upper bound from the first member
    /// still pins within its type-parameter bound after walking a candidate member. Unlike
    /// `within_bounds` against the pre-union snapshot, `empty` always satisfies the bound, so a
    /// candidate must not escape through `was_outside` when the pre-union snapshot pinned to
    /// `unknown`.
    fn empty_markers_within_bounds<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        vacuous: &[(SubstName, bool)],
    ) -> Result<bool, FlowJsException> {
        let env = self.env;
        let checks: Vec<(Bounds, TypeParam, Type)> = vacuous
            .iter()
            .filter_map(|(name, had_empty)| {
                if !*had_empty {
                    return None;
                }
                let bound = self.bounds.get(name)?.dupe();
                let now = self.vars.get(name)?;
                if now.placeholder().is_some() {
                    return None;
                }
                let tparam = self.tparams.get(name)?.dupe();
                Some((now.clone(), tparam, bound))
            })
            .collect();
        let solved = FlowOrdMap::new();
        for (now, tparam, bound) in checks {
            let Some((t, _)) = pin_bounds(cx, env, &now, &tparam, None, &tparam.reason, &solved)?
            else {
                continue;
            };
            if !self.fits_solution_so_far(cx, &t, &bound)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Demotes upper bounds on `vacuous` that became `Priority::Direct` since `before` (appended
    /// bounds to `Priority::Reversal`, in-place promoted bounds back to their prior priority) so
    /// later direct constraints still take precedence.
    fn demote_lookahead_uppers(
        &mut self,
        before: &BTreeMap<SubstName, Bounds>,
        vacuous: &[(SubstName, bool)],
    ) {
        for (name, _) in vacuous {
            if let (Some(old), Some(now)) = (before.get(name), self.vars.get_mut(name)) {
                for (i, (_, p)) in now.upper.iter_mut().enumerate() {
                    if *p == Priority::Direct {
                        match old.upper.get(i) {
                            None => *p = Priority::Reversal,
                            Some((_, old_p)) if *old_p > Priority::Direct => *p = *old_p,
                            _ => {}
                        }
                    }
                }
            }
        }
    }

    /// Walks `l` against the first member of `members` that fits it and agrees with the evidence so
    /// far. When walking a return hint and the first matching concrete member only gives
    /// unconstrained marker(s) uninformative `unknown` or `empty` upper bound(s), looks ahead for
    /// a later fitting member that gives a concrete upper bound (or, when replacing `empty`, a
    /// non-degenerate `unknown` fallback if no concrete member matches) without introducing
    /// degenerate bounds or constraining other markers, recording lookahead upper bounds at
    /// `Priority::Reversal` so later direct constraints still take precedence.
    fn walk_matching_union_member<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        l: &Type,
        members: &[Type],
        check_props: bool,
    ) -> Result<bool, FlowJsException> {
        let l_mentions = self.mentions(cx, l);
        for (idx, m) in members.iter().enumerate() {
            if check_props && !self.has_props_of(cx, l, m) {
                continue;
            }
            if check_props && !l_mentions && !self.mentions(cx, m) {
                if self.within_members(cx, l, std::slice::from_ref(m))? {
                    return Ok(true);
                }
                continue;
            }
            if !self.fits_open(cx, l, m)? {
                continue;
            }
            let can_lookahead = !self.in_vacuous_lookahead
                && self.in_hint
                && !self.collect_all_bounds
                && l_mentions
                && !self.mentions(cx, m)
                && idx + 1 < members.len();
            let saved_reached =
                (can_lookahead && self.tracks_reach()).then(|| self.reached.clone());
            let snapshot = self.snapshot();
            self.walk(cx, l, m)?;
            if !self.agrees_with(cx, &snapshot.vars)? {
                self.restore(snapshot);
                continue;
            }
            if can_lookahead && let Some(vacuous) = self.vacuous_upper_markers(cx, &snapshot) {
                let has_empty = vacuous.iter().any(|(_, e)| *e);
                let mut snapshot = Some(snapshot);
                self.in_vacuous_lookahead = true;
                let lookahead = (|| -> Result<(), FlowJsException> {
                    let mut improved = false;
                    let mut unknown_fallback: Option<&Type> = None;
                    for m2 in &members[idx + 1..] {
                        if self.mentions(cx, m2)
                            || (check_props && !self.has_props_of(cx, l, m2))
                            || !self.fits_open(cx, l, m2)?
                        {
                            continue;
                        }
                        if let Some(snap) = snapshot.take() {
                            self.restore(snap);
                            if let Some(ref reached) = saved_reached {
                                self.reached = reached.clone();
                            }
                        }
                        let cand_snap = self.snapshot();
                        self.walk(cx, l, m2)?;
                        if let Some(kind) =
                            self.improves_vacuous_markers(cx, &cand_snap, &vacuous, has_empty)
                            && self.agrees_with(cx, &cand_snap.vars)?
                            && self.within_bounds(cx, &cand_snap.vars)?
                            && self.empty_markers_within_bounds(cx, &vacuous)?
                            && self.fits_solution_so_far(cx, l, m2)?
                        {
                            match kind {
                                VacuousImprovement::Concrete => {
                                    self.demote_lookahead_uppers(&cand_snap.vars, &vacuous);
                                    improved = true;
                                    break;
                                }
                                VacuousImprovement::UnknownFallback => {
                                    if unknown_fallback.is_none() {
                                        unknown_fallback = Some(m2);
                                    }
                                }
                            }
                        }
                        self.restore(cand_snap);
                        if let Some(ref reached) = saved_reached {
                            self.reached = reached.clone();
                        }
                    }
                    if !improved {
                        if let Some(fb) = unknown_fallback {
                            let fb_snap = self.snapshot();
                            self.walk(cx, l, fb)?;
                            self.demote_lookahead_uppers(&fb_snap.vars, &vacuous);
                        } else if snapshot.is_none() {
                            self.walk(cx, l, m)?;
                        }
                    }
                    Ok(())
                })();
                self.in_vacuous_lookahead = false;
                lookahead?;
            }
            return Ok(true);
        }
        Ok(false)
    }

    /// Whether `l` is a subtype of the union of `members` that mention no marker.
    fn within_members<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        l: &Type,
        members: &[Type],
    ) -> Result<bool, FlowJsException> {
        if self.mentions(cx, l) {
            return Ok(false);
        }
        let mut closed = Vec::new();
        for m in members {
            if !self.mentions(cx, m) {
                closed.push(m.dupe());
            }
        }
        if closed.is_empty() {
            return Ok(false);
        }
        let env = self.env;
        let u = type_util::union_of_ts(type_util::reason_of_t(l).dupe(), closed, None);
        let ok = sandbox(cx, env, self.preserve, |cx| {
            FlowJs::speculative_subtyping_succeeds_with_flow_errors(cx, env, l, &u)
        })?;
        Ok(ok == Some(true))
    }

    /// Whether the object `l` has the properties that the object type `u` requires, and, if `u` is
    /// exact, no others.
    fn has_props_of<'cx>(&self, cx: &mut Context<'cx>, l: &Type, u: &Type) -> bool {
        let (Some((lp, _)), Some((up, exact))) =
            (self.object_shape(cx, l), self.object_shape(cx, u))
        else {
            return true;
        };
        let required = up.iter().all(|(name, p)| {
            lp.get(name).is_some() || property::read_t(p).is_none() || property::is_optional(p)
        });
        required && (!exact || lp.iter().all(|(name, _)| up.get(name).is_some()))
    }

    /// Whether `l` is a subtype of `u` with the markers in either taking any type, as the
    /// speculative match of the flow-based solve would find it with its type variables.
    fn fits_open<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        l: &Type,
        u: &Type,
    ) -> Result<bool, FlowJsException> {
        let reason = type_util::reason_of_t(u).dupe();
        let placeholders = |cx: &mut Context<'cx>, t: &Type| {
            let map: FlowOrdMap<SubstName, Type> = (self.markers_in(cx, t).into_iter())
                .map(|name| {
                    let placeholder =
                        placeholder_t::why(reason.dupe(), mixed_t::why(reason.dupe()));
                    (name, placeholder)
                })
                .collect();
            // A side without markers, as a member of a union of nested tuples, is not rebuilt.
            if map.is_empty() {
                t.dupe()
            } else {
                subst(cx, &map, t)
            }
        };
        let (l, u) = (placeholders(cx, l), placeholders(cx, u));
        let env = self.env;
        // The types here are made for this question alone: the cache entries of its flows would
        // never be read again.
        let errors = cx.errors();
        let deferred = env.deferred_error_count();
        let level = cx.constraint_cache().level_count();
        cx.constraint_cache_mut().push_level();
        let ok = FlowJs::speculative_subtyping_succeeds_with_flow_errors(cx, env, &l, &u);
        cx.constraint_cache_mut().truncate_to(level);
        cx.reset_errors(errors);
        env.truncate_deferred_errors(deferred);
        Ok(instantiation_solver::sandboxed(ok)? == Some(true))
    }

    /// Whether `l` is a subtype of `u` with the solution so far in place of the markers in either,
    /// as the speculative match of the flow-based solve would find it with its type variables.
    fn fits_solution_so_far<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        l: &Type,
        u: &Type,
    ) -> Result<bool, FlowJsException> {
        let mut names = self.markers_in(cx, l);
        names.extend(self.markers_in(cx, u));
        let reason = type_util::reason_of_t(u).dupe();
        let map: FlowOrdMap<SubstName, Type> = names
            .into_iter()
            .map(|name| {
                let t = self.current_solution(cx, &name, &reason)?;
                Ok((name, t))
            })
            .collect::<Result<_, FlowJsException>>()?;
        let (l, u) = (subst(cx, &map, l), subst(cx, &map, u));
        let env = self.env;
        let ok = sandbox(cx, env, self.preserve, |cx| {
            FlowJs::speculative_subtyping_succeeds_with_flow_errors(cx, env, &l, &u)
        })?;
        Ok(ok == Some(true))
    }

    /// Whether the evidence since `before` leaves each marker it changed with a solution, the one
    /// `pin_bounds` would pin, within the bound of its type parameter, unless that solution was
    /// outside the bound before too. The flow-based solve flows each tvar to its bound.
    fn within_bounds<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        before: &BTreeMap<SubstName, Bounds>,
    ) -> Result<bool, FlowJsException> {
        let env = self.env;
        let changed: Vec<(Bounds, Bounds, TypeParam, Type)> = (self.bounds.iter())
            .filter_map(|(name, bound)| {
                let (old, now) = (before.get(name)?, self.vars.get(name)?);
                let changed = old.lower.len() != now.lower.len()
                    || old.upper.len() != now.upper.len()
                    || old.exact.len() != now.exact.len();
                if !changed || now.placeholder().is_some() {
                    return None;
                }
                let tparam = self.tparams.get(name)?.dupe();
                Some((old.clone(), now.clone(), tparam, bound.dupe()))
            })
            .collect();
        let solved = FlowOrdMap::new();
        for (old, now, tparam, bound) in changed {
            let reason = &tparam.reason;
            let Some((t, _)) = pin_bounds(cx, env, &now, &tparam, None, reason, &solved)? else {
                continue;
            };
            if self.fits_solution_so_far(cx, &t, &bound)? {
                continue;
            }
            // A placeholder, before the hint, is no solution.
            let was_outside = old.placeholder().is_none()
                && match pin_bounds(cx, env, &old, &tparam, None, reason, &solved)? {
                    Some((t, _)) => !self.fits_solution_so_far(cx, &t, &bound)?,
                    None => false,
                };
            if !was_outside {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Whether every member of an intersection is a function: a list of overloads.
    fn all_funs<'cx>(&self, cx: &mut Context<'cx>, rep: &inter_rep::InterRep) -> bool {
        rep.members_iter()
            .all(|m| matches!(self.head(cx, m), Head::Fun))
    }

    /// The signatures of `t`: the overloads of an intersection of functions, or a function alone.
    fn signatures<'cx>(&self, cx: &mut Context<'cx>, t: &Type) -> Option<Vec<Type>> {
        match t.deref() {
            TypeInner::IntersectionT(_, rep) => self
                .all_funs(cx, rep)
                .then(|| rep.members_iter().duped().collect()),
            _ => matches!(self.head(cx, t), Head::Fun).then(|| vec![t.dupe()]),
        }
    }

    /// A generic signature with its type parameters replaced by their bounds, as tsc's
    /// `getBaseSignature` gives an overload it infers from: the bounds are substituted into each
    /// other once per type parameter but one, and what still mentions a type parameter, a circular
    /// bound, takes `any` in its place.
    fn base_signature<'cx>(&self, cx: &mut Context<'cx>, t: &Type) -> Type {
        let resolved = self.resolve(cx, t);
        let TypeInner::DefT(_, d) = resolved.deref() else {
            return t.dupe();
        };
        let DefTInner::PolyT(p) = d.deref() else {
            return t.dupe();
        };
        let mapper: FlowOrdMap<SubstName, Type> = (p.tparams.iter())
            .map(|tparam| (tparam.name.dupe(), tparam.bound.dupe()))
            .collect();
        let mut bounds = mapper.dupe();
        for _ in 1..p.tparams.len() {
            bounds = (bounds.iter())
                .map(|(name, bound)| (name.dupe(), subst(cx, &mapper, bound)))
                .collect();
        }
        let eraser: FlowOrdMap<SubstName, Type> = (p.tparams.iter())
            .map(|tparam| (tparam.name.dupe(), any_t::untyped(tparam.reason.dupe())))
            .collect();
        let bounds: FlowOrdMap<SubstName, Type> = (bounds.iter())
            .map(|(name, bound)| (name.dupe(), subst(cx, &eraser, bound)))
            .collect();
        subst(cx, &bounds, &p.t_out)
    }

    fn is_generic_fun<'cx>(&self, cx: &mut Context<'cx>, t: &Type) -> bool {
        matches!(
            self.resolve(cx, t).deref(),
            TypeInner::DefT(_, d) if matches!(d.deref(), DefTInner::PolyT(_))
        )
    }

    fn evidence_count(&self) -> usize {
        self.vars
            .values()
            .map(|b| b.lower.len() + b.upper.len() + b.exact.len())
            .sum()
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            vars: self.vars.clone(),
            seen_len: self.seen_log.len(),
            deferred: self.deferred.clone(),
            pending_spreads: self.pending_spreads.clone(),
            spread_tuple_pairs: self.spread_tuple_pairs.clone(),
            generic_props_len: self.generic_props.len(),
        }
    }

    fn restore(&mut self, snapshot: Snapshot) {
        self.vars = snapshot.vars;
        while self.seen_log.len() > snapshot.seen_len {
            match self.seen_log.pop() {
                Some(SeenChange::Added(key)) => {
                    self.seen.remove(&key);
                }
                Some(SeenChange::Removed(key, pair)) => {
                    self.seen.insert(key, pair);
                }
                None => break,
            }
        }
        self.deferred = snapshot.deferred;
        self.pending_spreads = snapshot.pending_spreads;
        self.spread_tuple_pairs = snapshot.spread_tuple_pairs;
        self.generic_props.truncate(snapshot.generic_props_len);
    }

    /// Whether the evidence added since `before` agrees with the evidence there and with itself, as
    /// flows into a type variable meet its bounds: each lower bound of a marker, or its first exact
    /// one, is a subtype of each exact or upper bound the marker got since, and each lower or exact
    /// bound it got since is a subtype of its earlier upper bounds and first exact one. Only the
    /// bounds that such flows would meet count (`direct`), and one that became such a bound since
    /// is one the marker got since (`newly_direct`).
    fn agrees_with<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        before: &BTreeMap<SubstName, Bounds>,
    ) -> Result<bool, FlowJsException> {
        let env = self.env;
        let pairs: Vec<(Type, Type)> = self
            .vars
            .iter()
            .filter_map(|(name, now)| Some((before.get(name)?, now)))
            .flat_map(|(old, now)| {
                let lowers: Vec<Type> = direct(&old.lower)
                    .chain(old.exact.first())
                    .duped()
                    .collect();
                let uppers: Vec<Type> = now.exact[old.exact.len()..]
                    .iter()
                    .chain(newly_direct(&old.upper, &now.upper))
                    .duped()
                    .collect();
                let new_lowers: Vec<Type> = newly_direct(&old.lower, &now.lower)
                    .chain(now.exact[old.exact.len()..].iter())
                    .duped()
                    .collect();
                let old_uppers: Vec<Type> = direct(&old.upper)
                    .chain(old.exact.first())
                    .duped()
                    .collect();
                let forward: Vec<(Type, Type)> = lowers
                    .iter()
                    .chain(new_lowers.iter())
                    .flat_map(|l| uppers.iter().map(move |u| (l.dupe(), u.dupe())))
                    .filter(|(l, u)| !l.ptr_eq(u))
                    .collect();
                let backward: Vec<(Type, Type)> = new_lowers
                    .iter()
                    .flat_map(|l| old_uppers.iter().map(move |u| (l.dupe(), u.dupe())))
                    .collect();
                forward.into_iter().chain(backward)
            })
            .collect();
        for (l, u) in pairs {
            if self.mentions(cx, &l) || self.mentions(cx, &u) {
                continue;
            }
            let ok = sandbox(cx, env, self.preserve, |cx| {
                FlowJs::speculative_subtyping_succeeds_with_flow_errors(cx, env, &l, &u)
            })?;
            if ok != Some(true) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Whether the evidence added since `before` agrees with itself: each new lower or exact
    /// bound of a marker is a subtype of each of its new upper or exact bounds (`direct` ones).
    fn self_consistent<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        before: &BTreeMap<SubstName, Bounds>,
    ) -> Result<bool, FlowJsException> {
        let env = self.env;
        let pairs: Vec<(Type, Type)> = self
            .vars
            .iter()
            .filter_map(|(name, now)| Some((before.get(name)?, now)))
            .flat_map(|(old, now)| {
                let new_exact = &now.exact[old.exact.len()..];
                let lowers: Vec<Type> = newly_direct(&old.lower, &now.lower)
                    .chain(new_exact)
                    .duped()
                    .collect();
                let uppers: Vec<Type> = new_exact
                    .iter()
                    .chain(newly_direct(&old.upper, &now.upper))
                    .duped()
                    .collect();
                lowers
                    .iter()
                    .flat_map(|l| uppers.iter().map(move |u| (l.dupe(), u.dupe())))
                    .filter(|(l, u)| !l.ptr_eq(u))
                    .collect::<Vec<_>>()
            })
            .collect();
        for (l, u) in pairs {
            if self.mentions(cx, &l) || self.mentions(cx, &u) {
                continue;
            }
            let ok = sandbox(cx, env, self.preserve, |cx| {
                FlowJs::speculative_subtyping_succeeds_with_flow_errors(cx, env, &l, &u)
            })?;
            if ok != Some(true) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn head<'cx>(&self, cx: &mut Context<'cx>, t: &Type) -> Head {
        self.head_at(cx, t, 0)
    }

    /// Whether `t` is an object or interface type, or an intersection of them and bare markers,
    /// such as `A & S`.
    fn is_object_or_interface<'cx>(&self, cx: &mut Context<'cx>, t: &Type) -> bool {
        match self.resolve(cx, t).deref() {
            TypeInner::IntersectionT(_, rep) => {
                let mut members = (rep.members_iter()).filter(|m| self.marker_of(m).is_none());
                members
                    .next()
                    .is_some_and(|m| self.is_object_or_interface(cx, m))
                    && members.all(|m| self.is_object_or_interface(cx, m))
            }
            _ => matches!(self.head(cx, t), Head::Inst(_) | Head::Obj),
        }
    }

    /// The instance that `t` is, or that the bound of a generic, an application or the first
    /// member of an intersection in `t` stands for, as the speculation over its members finds it.
    fn instance_of<'cx>(
        &self,
        cx: &mut Context<'cx>,
        t: &Type,
    ) -> Result<Option<InstanceT>, FlowJsException> {
        let mut todo = vec![self.resolve(cx, t)];
        for _ in 0..MAX_DEPTH {
            let Some(t) = todo.pop() else {
                return Ok(None);
            };
            match t.deref() {
                TypeInner::DefT(_, d) if let DefTInner::InstanceT(i) = d.deref() => {
                    return Ok(Some((**i).dupe()));
                }
                TypeInner::ThisInstanceT(d) => return Ok(Some(d.instance.dupe())),
                // A destructor without markers, such as the normalization of an intersection,
                // stands for what it evaluates to, as `get_statics` evaluates it.
                TypeInner::EvalT { .. } if !self.mentions(cx, &t) => {
                    if let Some(result) = self.eval_sandboxed_chain(cx, &t, false)? {
                        todo.push(self.resolve(cx, &result));
                    }
                }
                TypeInner::GenericT(g) => todo.push(self.resolve(cx, &g.bound)),
                TypeInner::TypeAppT(_) | TypeInner::ThisTypeAppT(_) => {
                    if let Some(expanded) = self.expand_typeapp(cx, &t) {
                        todo.push(self.resolve(cx, &expanded));
                    }
                }
                TypeInner::IntersectionT(_, rep) => {
                    let members: Vec<Type> = rep.members_iter().duped().collect();
                    todo.extend(members.iter().rev().map(|m| self.resolve(cx, m)));
                }
                _ => {}
            }
        }
        Ok(None)
    }

    /// The head of `t`, through at most `MAX_DEPTH` aliases, as `structure_of` follows them.
    fn head_at<'cx>(&self, cx: &mut Context<'cx>, t: &Type, depth: u32) -> Head {
        if depth > MAX_DEPTH {
            return Head::Other;
        }
        let t = self.resolve(cx, t);
        match t.deref() {
            TypeInner::DefT(_, d) => match d.deref() {
                DefTInner::NumGeneralT(_)
                | DefTInner::SingletonNumT { .. }
                | DefTInner::NumericStrKeyT(_) => Head::Num,
                DefTInner::StrGeneralT(_) | DefTInner::SingletonStrT { .. } => Head::Str,
                DefTInner::BoolGeneralT | DefTInner::SingletonBoolT { .. } => Head::Bool,
                DefTInner::BigIntGeneralT(_) | DefTInner::SingletonBigIntT { .. } => Head::BigInt,
                DefTInner::NullT(_) => Head::Null,
                DefTInner::VoidT(_) => Head::Void,
                DefTInner::TsVoidT => Head::TsVoid,
                DefTInner::SymbolT | DefTInner::UniqueSymbolT(_) => Head::Symbol,
                DefTInner::FunT(..) | DefTInner::PolyT(_) => Head::Fun,
                DefTInner::ObjT(_) => Head::Obj,
                DefTInner::ArrT(_) => Head::Arr,
                DefTInner::InstanceT(i) => Head::Inst(i.inst.class_id.dupe()),
                DefTInner::ClassT(_) => Head::Class,
                _ => Head::Other,
            },
            TypeInner::TypeAppT(_) | TypeInner::ThisTypeAppT(_) => {
                // A structure or a primitive as the body of an alias or a class is the head of
                // each application of it.
                if let Some(body) = self.unsubstituted_body(cx, &t)
                    && matches!(
                        body.deref(),
                        TypeInner::DefT(..) | TypeInner::ThisInstanceT(_)
                    )
                    && let head = self.head_at(cx, &body, depth + 1)
                    && head != Head::Other
                {
                    return head;
                }
                match self.expand_typeapp(cx, &t) {
                    Some(e) => self.head_at(cx, &e, depth + 1),
                    None => Head::Other,
                }
            }
            TypeInner::ThisInstanceT(d) => Head::Inst(d.instance.inst.class_id.dupe()),
            TypeInner::NominalT { .. } if is_generic_tuple_type(&t) => Head::Arr,
            TypeInner::EvalT {
                type_, defer_use_t, ..
            } => match defer_use_t.2.deref() {
                Destructor::ReadOnlyType => self.head_at(cx, type_, depth + 1),
                Destructor::SpreadType(..) => Head::Obj,
                Destructor::SpreadTupleType(..) => Head::Arr,
                _ => Head::Other,
            },
            _ => Head::Other,
        }
    }

    /// The body of the alias or class that `t` applies, without its type arguments.
    fn unsubstituted_body<'cx>(&self, cx: &mut Context<'cx>, t: &Type) -> Option<Type> {
        let type_ = match t.deref() {
            TypeInner::TypeAppT(a) => &a.type_,
            TypeInner::ThisTypeAppT(a) => &a.type_,
            _ => return None,
        };
        let c = self.resolve(cx, type_);
        let TypeInner::DefT(_, d) = c.deref() else {
            return None;
        };
        let DefTInner::PolyT(p) = d.deref() else {
            return None;
        };
        let TypeInner::DefT(_, d) = p.t_out.deref() else {
            return None;
        };
        match d.deref() {
            DefTInner::TypeT(_, body) | DefTInner::ClassT(body) => Some(body.dupe()),
            _ => None,
        }
    }

    /// The type arguments of an application of `c`, with the defaults of the omitted ones.
    fn full_targs<'cx>(&self, cx: &mut Context<'cx>, c: &Type, targs: &[Type]) -> Vec<Type> {
        let c = self.resolve(cx, c);
        let TypeInner::DefT(_, d) = c.deref() else {
            return targs.to_vec();
        };
        let DefTInner::PolyT(p) = d.deref() else {
            return targs.to_vec();
        };
        let mut map = FlowOrdMap::new();
        let mut result = Vec::with_capacity(p.tparams.len());
        for (i, tparam) in p.tparams.iter().enumerate() {
            let targ = match targs.get(i) {
                Some(t) => t.dupe(),
                None => match &tparam.default {
                    Some(default) => subst(cx, &map, default),
                    None => break,
                },
            };
            map.insert(tparam.name.dupe(), targ.dupe());
            result.push(targ);
        }
        result
    }

    /// Whether a bound applies `c`, through other type parameters and aliases of an application.
    fn bound_applies<'cx>(
        &self,
        cx: &mut Context<'cx>,
        bound: &Type,
        c: &Type,
        depth: u32,
    ) -> bool {
        if depth > MAX_DEPTH {
            return false;
        }
        let bound = self.resolve(cx, bound);
        match bound.deref() {
            TypeInner::GenericT(deref!(GenericTData { bound, .. })) => {
                self.bound_applies(cx, bound, c, depth + 1)
            }
            TypeInner::TypeAppT(a) if self.same_typeapp(cx, &a.type_, c).is_some() => true,
            TypeInner::TypeAppT(_) => self
                .expand_typeapp(cx, &bound)
                .is_some_and(|t| self.bound_applies(cx, &t, c, depth + 1)),
            _ => false,
        }
    }

    /// Whether `a` and `b` are the same type: the same object, or applications of the same alias or
    /// class to the same type arguments with the same strictness.
    fn same_type<'cx>(&self, cx: &mut Context<'cx>, a: &Type, b: &Type) -> bool {
        if a.ptr_eq(b) {
            return true;
        }
        let (a, b) = (self.resolve(cx, a), self.resolve(cx, b));
        match (a.deref(), b.deref()) {
            (TypeInner::TypeAppT(x), TypeInner::TypeAppT(y))
                if x.from_value == y.from_value
                    && x.strictness_kind == y.strictness_kind
                    && x.targs.len() == y.targs.len()
                    && (x.targs.iter().zip(y.targs.iter())).all(|(s, t)| {
                        s == t
                            || self
                                .marker_of(s)
                                .is_some_and(|m| self.marker_of(t) == Some(m))
                    }) =>
            {
                let (ca, cb) = (self.resolve(cx, &x.type_), self.resolve(cx, &y.type_));
                match (ca.deref(), cb.deref()) {
                    (TypeInner::DefT(_, dx), TypeInner::DefT(_, dy)) => {
                        match (dx.deref(), dy.deref()) {
                            (DefTInner::PolyT(px), DefTInner::PolyT(py)) => px.id == py.id,
                            _ => false,
                        }
                    }
                    _ => false,
                }
            }
            _ => false,
        }
    }

    /// The polarities of the type parameters if `a` and `b` are the same polymorphic type.
    fn same_typeapp<'cx>(
        &self,
        cx: &mut Context<'cx>,
        a: &Type,
        b: &Type,
    ) -> Option<Vec<Polarity>> {
        let a = self.resolve(cx, a);
        let b = self.resolve(cx, b);
        match (a.deref(), b.deref()) {
            (TypeInner::DefT(_, da), TypeInner::DefT(_, db)) => match (da.deref(), db.deref()) {
                // As in subtyping, an alias of a utility type is compared by its expansion, and a
                // type parameter without a variance is invariant, but covariant in TypeScript.
                (DefTInner::PolyT(pa), DefTInner::PolyT(pb))
                    if pa.id == pb.id && !flow_js_utils::wraps_utility_type(cx, &pa.t_out) =>
                {
                    let loose = pa.strictness_kind.join(pb.strictness_kind);
                    Some(
                        pa.tparams
                            .iter()
                            .map(|tp| unannotated_variance(tp.polarity, loose))
                            .collect(),
                    )
                }
                _ => None,
            },
            _ => None,
        }
    }

    /// `polarities`, the variances of the type parameters of `c`, except that a type parameter of
    /// a TypeScript alias that declares no variance and occurs other than covariantly in it is
    /// invariant.
    fn measured_polarities<'cx>(
        &self,
        cx: &mut Context<'cx>,
        c: &Type,
        polarities: Vec<Polarity>,
    ) -> Result<Vec<Polarity>, FlowJsException> {
        let c = self.resolve(cx, c);
        let TypeInner::DefT(_, d) = c.deref() else {
            return Ok(polarities);
        };
        let DefTInner::PolyT(poly) = d.deref() else {
            return Ok(polarities);
        };
        let noncovariant = check_polarity::ts_alias_noncovariant_type_params(cx, self.trace, poly)?;
        Ok(poly
            .tparams
            .iter()
            .zip(polarities)
            .map(|(tp, p)| {
                if noncovariant.contains(&tp.name) {
                    Polarity::Neutral
                } else {
                    p
                }
            })
            .collect())
    }

    /// The properties of an intersection of objects and instances, each from the first member that
    /// has it; `None` if a member is something else.
    fn intersection_props<'cx>(
        &self,
        cx: &mut Context<'cx>,
        rep: &inter_rep::InterRep,
    ) -> Result<Option<properties::PropertiesMap>, FlowJsException> {
        let mut map = BTreeMap::new();
        let mut work: Vec<Type> = rep.members_iter().duped().collect();
        work.reverse();
        let mut steps = 0;
        while let Some(t) = work.pop() {
            steps += 1;
            if steps > 64 {
                return Ok(None);
            }
            let t = self.resolve(cx, &t);
            let props = match t.deref() {
                TypeInner::IntersectionT(_, r) => {
                    let mut members: Vec<Type> = r.members_iter().duped().collect();
                    members.reverse();
                    work.extend(members);
                    continue;
                }
                TypeInner::TypeAppT(_) => {
                    let Some(expanded) = self.expand_typeapp(cx, &t) else {
                        return Ok(None);
                    };
                    work.push(expanded);
                    continue;
                }
                TypeInner::DefT(_, d) => match d.deref() {
                    DefTInner::ObjT(o) => cx.find_props(o.props_tmap.dupe()),
                    DefTInner::InstanceT(i) => self.inst_props(cx, i)?,
                    _ => return Ok(None),
                },
                _ => return Ok(None),
            };
            for (name, prop) in props.iter() {
                map.entry(name.dupe()).or_insert_with(|| prop.dupe());
            }
        }
        Ok(Some(properties::PropertiesMap::from_btree_map(map)))
    }

    /// The properties of an object type and whether it is exact, through aliases and `Readonly`.
    fn object_shape<'cx>(
        &self,
        cx: &mut Context<'cx>,
        t: &Type,
    ) -> Option<(properties::PropertiesMap, bool)> {
        self.object_shape_at(cx, t, 0)
    }

    fn object_shape_at<'cx>(
        &self,
        cx: &mut Context<'cx>,
        t: &Type,
        depth: u32,
    ) -> Option<(properties::PropertiesMap, bool)> {
        if depth > MAX_DEPTH {
            return None;
        }
        let t = self.resolve(cx, t);
        match t.deref() {
            TypeInner::TypeAppT(_) => {
                let e = self.expand_typeapp(cx, &t)?;
                self.object_shape_at(cx, &e, depth + 1)
            }
            TypeInner::EvalT {
                type_, defer_use_t, ..
            } if matches!(defer_use_t.2.deref(), Destructor::ReadOnlyType) => {
                self.object_shape_at(cx, type_, depth + 1)
            }
            TypeInner::DefT(_, d) if let DefTInner::ObjT(o) = d.deref() => Some((
                cx.find_props(o.props_tmap.dupe()),
                matches!(o.flags.obj_kind, ObjKind::Exact),
            )),
            _ => None,
        }
    }

    /// The literal type of a readable property, if it has one.
    fn literal_prop<'cx>(&self, cx: &mut Context<'cx>, prop: &Property) -> Option<UnionEnum> {
        let t = property::read_t(prop)?;
        union_rep::canon(&self.resolve(cx, &t))
    }

    /// The members whose literal properties agree with those of `l`, and, with `exact`, that have
    /// every property of `l` if they are exact.
    fn discriminated<'cx>(
        &self,
        cx: &mut Context<'cx>,
        l: &Type,
        members: &[Type],
        exact: bool,
    ) -> Vec<Type> {
        let Some((lp, _)) = self.object_shape(cx, l) else {
            return members.to_vec();
        };
        let literals: Vec<(Name, UnionEnum)> = lp
            .iter()
            .filter_map(|(name, prop)| Some((name.dupe(), self.literal_prop(cx, prop)?)))
            .collect();
        members
            .iter()
            .filter(|m| {
                let Some((mp, mexact)) = self.object_shape(cx, m) else {
                    return true;
                };
                (!exact || !mexact || lp.iter().all(|(name, _)| mp.get(name).is_some()))
                    && literals.iter().all(|(name, lit)| match mp.get(name) {
                        Some(prop) => self.literal_prop(cx, prop).is_none_or(|ml| &ml == lit),
                        None => true,
                    })
            })
            .duped()
            .collect()
    }

    /// Whether `c` is a polymorphic type alias.
    fn is_alias<'cx>(&self, cx: &mut Context<'cx>, c: &Type) -> bool {
        let c = self.resolve(cx, c);
        let TypeInner::DefT(_, d) = c.deref() else {
            return false;
        };
        let DefTInner::PolyT(p) = d.deref() else {
            return false;
        };
        matches!(
            p.t_out.deref(),
            TypeInner::DefT(_, d) if matches!(d.deref(), DefTInner::TypeT(TypeTKind::TypeAliasKind, _))
        )
    }

    /// The members of a union that apply the alias or class `c`, if any.
    fn same_typeapp_members<'cx>(
        &self,
        cx: &mut Context<'cx>,
        c: &Type,
        rep: &union_rep::UnionRep,
    ) -> Option<Vec<Type>> {
        let members: Vec<Type> = rep
            .members_iter()
            .filter(|m| {
                matches!(
                    self.resolve(cx, m).deref(),
                    TypeInner::TypeAppT(b) if self.same_typeapp(cx, c, &b.type_).is_some()
                )
            })
            .duped()
            .collect();
        if members.is_empty() {
            None
        } else {
            Some(members)
        }
    }

    /// Walks the config of a component with only a rest parameter (`rest`) against `other` as if
    /// it were the expansion of `rest`, if that gives every marker of `rest` evidence; otherwise
    /// undoes the walk. As the evaluation of the config expands `rest`, it never meets another
    /// application of its alias argument by argument.
    fn walk_config_as_rest<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        a: &Type,
        b: &Type,
        rest_is_upper: bool,
    ) -> Result<bool, FlowJsException> {
        let rest = if rest_is_upper { b } else { a };
        let Some(expanded) = self.expand_typeapp(cx, rest) else {
            return Ok(false);
        };
        let markers = self.markers_in(cx, rest);
        let snapshot = self.snapshot();
        if rest_is_upper {
            self.walk(cx, a, &expanded)?;
        } else {
            self.walk(cx, &expanded, b)?;
        }
        let all = markers.iter().all(|m| {
            let bounds = &self.vars[m];
            !(bounds.lower.is_empty() && bounds.upper.is_empty() && bounds.exact.is_empty())
        });
        if !all {
            self.restore(snapshot);
        }
        Ok(all)
    }

    /// An application of an alias of an object type, or of a read-only one.
    fn is_object_alias<'cx>(&self, cx: &mut Context<'cx>, t: &Type) -> bool {
        if !matches!(t.deref(), TypeInner::TypeAppT(_)) {
            return false;
        }
        let Some(expanded) = self.expand_typeapp(cx, t) else {
            return false;
        };
        match self.resolve(cx, &expanded).deref() {
            TypeInner::DefT(_, d) => matches!(d.deref(), DefTInner::ObjT(_)),
            TypeInner::EvalT { defer_use_t, .. } => {
                matches!(defer_use_t.2.deref(), Destructor::ReadOnlyType)
            }
            _ => false,
        }
    }

    /// What a type application stands for, `expanded`, evaluated when it reduces to a definition or
    /// union.
    fn instantiated_at<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        expanded: &Type,
    ) -> Result<Type, FlowJsException> {
        let t = self.evaluated(cx, expanded)?;
        if !matches!(t.deref(), TypeInner::DefT(..) | TypeInner::UnionT(..)) {
            return Ok(expanded.dupe());
        }
        Ok(t)
    }

    /// The instance or alias body that a type application stands for, by substitution only.
    fn expand_typeapp<'cx>(&self, cx: &mut Context<'cx>, t: &Type) -> Option<Type> {
        if let Some((_, expanded)) = self.expand_cache.borrow().get(&addr(t)) {
            return Some(expanded.dupe());
        }
        if let Some((_, expanded)) = cx.type_app_expansions_mut().expansions.get(&addr(t)) {
            return Some(expanded.dupe());
        }
        // `expanded_from` maps an expansion back to its application, so each application expands
        // to an object of its own, also when other applications expand to the same type: the `any`
        // of an application of `any`, or a body that substitution leaves as it is.
        let expanded = self.expand_typeapp_uncached(cx, t)?;
        let expanded = Type::new(expanded.deref().clone());
        // An application without markers expands to the same type in each walk of the file.
        if !self.mentions(cx, t) {
            let expansions = cx.type_app_expansions_mut();
            (expansions.expansions).insert(addr(t), (t.dupe(), expanded.dupe()));
            (expansions.expanded_from).insert(addr(&expanded), t.dupe());
            return Some(expanded);
        }
        self.expand_cache
            .borrow_mut()
            .insert(addr(t), (t.dupe(), expanded.dupe()));
        self.expanded_from
            .borrow_mut()
            .insert(addr(&expanded), t.dupe());
        Some(expanded)
    }

    fn expand_typeapp_uncached<'cx>(&self, cx: &mut Context<'cx>, t: &Type) -> Option<Type> {
        let (type_, targs, from_value, this_t, use_op, strictness_kind, is_type_heritage) =
            match t.deref() {
                TypeInner::TypeAppT(a) => (
                    a.type_.dupe(),
                    Some(a.targs.dupe()),
                    a.from_value,
                    None,
                    Some(a.use_op.dupe()),
                    Some(a.strictness_kind),
                    false,
                ),
                TypeInner::ThisTypeAppT(a) => {
                    let (strictness_kind, is_type_heritage) = match a.kind {
                        ThisTypeAppKind::Value => (None, false),
                        ThisTypeAppKind::Type(s) => (Some(s), true),
                    };
                    (
                        a.type_.dupe(),
                        a.targs.clone(),
                        false,
                        Some(a.this_t.dupe()),
                        None,
                        strictness_kind,
                        is_type_heritage,
                    )
                }
                _ => return None,
            };
        let mut c = self.resolve(cx, &type_);
        if let TypeInner::NamespaceT(ns) = c.deref() {
            if is_type_heritage
                && targs.is_none()
                && flow_js_utils::is_ts_enum_symbol(&ns.namespace_symbol)
            {
                return Some(flow_js_utils::ts_enum_member_union(
                    cx,
                    type_util::reason_of_t(t).dupe(),
                    ns.types_tmap.dupe(),
                ));
            }
            if !flow_js_utils::is_ts_enum_symbol(&ns.namespace_symbol) {
                c = self.resolve(cx, &ns.values_type);
            }
        }
        // A type-heritage reference without type arguments (`interface Sub extends Alias`)
        // unwraps `TypeT` directly to the aliased type (e.g. `typeof Base` -> `PolyT`/`ClassT`,
        // or an object type alias -> `ObjT`) without re-applying `ClassT`/`PolyT` unwrapping.
        if is_type_heritage && targs.is_none() {
            if let TypeInner::DefT(_, d) = c.deref()
                && let DefTInner::TypeT(_, inner) = d.deref()
            {
                return Some(inner.dupe());
            }
            if let TypeInner::ThisInstanceT(d) = c.deref()
                && let Some(this) = &this_t
            {
                return Some(this_specialize(cx, d, this));
            }
        }
        // A class imported as a type.
        let c = match c.deref() {
            TypeInner::DefT(_, d) if let DefTInner::TypeT(_, inner) = d.deref() => {
                self.resolve(cx, inner)
            }
            _ => c,
        };
        // An application of `any` is `any`, as specializing `any` gives `any`.
        if let TypeInner::AnyT(..) = c.deref() {
            return Some(c);
        }
        let TypeInner::DefT(_, d) = c.deref() else {
            return None;
        };
        let p = match d.deref() {
            DefTInner::PolyT(p) => p,
            // A class without type parameters, as the `extends` of an interface.
            DefTInner::ClassT(inner) => {
                return match inner.deref() {
                    TypeInner::ThisInstanceT(d) if let Some(this) = &this_t => {
                        Some(this_specialize(cx, d, this))
                    }
                    TypeInner::ThisInstanceT(_) => Some(self.normalize(cx, inner)),
                    TypeInner::DefT(_, d2) if matches!(d2.deref(), DefTInner::InstanceT(_)) => {
                        Some(inner.dupe())
                    }
                    _ => None,
                };
            }
            _ => return None,
        };
        let targs = targs.unwrap_or_else(|| Rc::from([]));
        let mut map = FlowOrdMap::new();
        for (i, tparam) in p.tparams.iter().enumerate() {
            let targ = match (targs.get(i), &tparam.default) {
                (Some(t), _) => t.dupe(),
                // A default may mention the type parameters before it.
                (None, Some(default)) => subst(cx, &map, default),
                // Too few type arguments, an error of the annotation.
                (None, None) => any_t::error(type_util::reason_of_t(t).dupe()),
            };
            map.insert(tparam.name.dupe(), targ);
        }
        // `NoInfer<T>` in the body gives no evidence, as in a signature. The expansion takes the
        // use of the application, as in subtyping, and its strictness, as in
        // `instantiation_kit::mk_typeapp_of_poly_with_env`. A class is nominal.
        let body = match strictness_kind {
            Some(strictness_kind) => type_subst::subst_type_app(
                cx,
                use_op,
                true,
                map.iter(),
                &p.id,
                p.t_out.dupe(),
                strictness_kind,
            ),
            None => subst_markers_with_use_op(cx, use_op, &map, &p.t_out),
        };
        let body = self.resolve(cx, &body);
        match body.deref() {
            TypeInner::DefT(_, d) => match d.deref() {
                DefTInner::ClassT(inner) => match inner.deref() {
                    TypeInner::ThisInstanceT(d) if let Some(this) = &this_t => {
                        Some(this_specialize(cx, d, this))
                    }
                    TypeInner::ThisInstanceT(_) => Some(self.normalize(cx, inner)),
                    TypeInner::DefT(_, d2) if matches!(d2.deref(), DefTInner::InstanceT(_)) => {
                        Some(inner.dupe())
                    }
                    // The class of an imported class: an application of the class.
                    TypeInner::TypeAppT(_) => self.expand_typeapp(cx, inner),
                    _ => None,
                },
                DefTInner::TypeT(_, body) => Some(body.dupe()),
                // `typeof f<T>`: the instantiated value.
                _ if from_value => Some(body.dupe()),
                _ => None,
            },
            // The instantiated value, such as the type of a property of a mapped type for a key.
            _ if from_value => Some(body.dupe()),
            _ => None,
        }
    }

    /// A destructor without markers, evaluated in a sandbox: its errors belong to the check of
    /// the operation, if it evaluates it. `None` if it fails under speculation.
    fn eval_sandboxed<'cx>(
        &self,
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        use_op: &UseOp,
        reason: &Reason,
        type_: &Type,
        d: &Destructor,
        id: &eval::Id,
    ) -> Result<Option<Type>, FlowJsException> {
        let errors = cx.errors();
        let result = run_keeping_clean_flows(cx, env, self.preserve, |cx| {
            FlowJs::mk_type_destructor_with_env(
                cx,
                env,
                trace,
                use_op.dupe(),
                reason,
                type_,
                d,
                id.dupe(),
            )
        });
        cx.reset_errors(errors);
        instantiation_solver::sandboxed(result)
    }

    /// Follows chained marker-free `EvalT` destructors in a sandbox, guarding against cycles and
    /// the recursion limit. Returns `None` if any step fails under speculation, hits a cycle, or
    /// exceeds the recursion limit.
    ///
    /// When `unwrap_rest_config` is true (upper position), a `ReactCheckComponentConfig` with no
    /// declared props is unwrapped to its rest parameter rather than evaluated: evaluating an
    /// intersection with a type parameter in it would produce a generic that says nothing about
    /// the markers.
    fn eval_sandboxed_chain<'cx>(
        &self,
        cx: &mut Context<'cx>,
        t: &Type,
        unwrap_rest_config: bool,
    ) -> Result<Option<Type>, FlowJsException> {
        self.eval_sandboxed_chain_with_env(cx, self.env, t, unwrap_rest_config)
    }

    fn eval_sandboxed_chain_with_env<'cx>(
        &self,
        cx: &mut Context<'cx>,
        base_env: &FlowJsEnv,
        t: &Type,
        unwrap_rest_config: bool,
    ) -> Result<Option<Type>, FlowJsException> {
        let mut raw = t.dupe();
        let mut resolved = self.resolve(cx, &raw);
        let mut env: Option<FlowJsEnv> = None;
        let mut trace = self.trace.unwrap_or_else(DepthTrace::dummy_trace);
        while let TypeInner::EvalT {
            type_,
            defer_use_t,
            id,
        } = resolved.deref()
            && !self.mentions(cx, &resolved)
        {
            trace = DepthTrace::rec_trace(trace);
            let Some(next_env) = env.as_ref().unwrap_or(base_env).push_eval_unless_loop(id) else {
                return Ok(None);
            };
            let TypeDestructorTInner(use_op, reason, d) = defer_use_t.deref();
            if unwrap_rest_config
                && let Destructor::ReactCheckComponentConfig { props } = d.deref()
                && props.is_empty()
            {
                env = Some(next_env);
                raw = type_.dupe();
                resolved = self.resolve(cx, &raw);
                continue;
            }
            let Some(result) =
                self.eval_sandboxed(cx, &next_env, trace, use_op, reason, type_, d, id)?
            else {
                return Ok(None);
            };
            env = Some(next_env);
            raw = result;
            resolved = self.resolve(cx, &raw);
        }
        Ok(Some(raw))
    }

    fn walk_to_eval<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        l: &Type,
        u: &Type,
    ) -> Result<(), FlowJsException> {
        let TypeInner::EvalT {
            type_,
            defer_use_t,
            id,
        } = u.deref()
        else {
            return Ok(());
        };
        let TypeDestructorTInner(use_op, reason, d) = defer_use_t.deref();
        if !self.mentions(cx, u) {
            let Some(result) = self.eval_sandboxed_chain(cx, u, true)? else {
                return self.give_up(cx, "destructor", l, u);
            };
            return self.walk(cx, l, &result);
        }
        // The hint says nothing through a `NonNullable` of a marker, as in the flow-based solve.
        if self.in_hint && matches!(d.deref(), Destructor::NonMaybeType) {
            return Ok(());
        }
        match d.deref() {
            // The read-only object, array or tuple, whose fields or elements are compared
            // covariantly, or the partial object or tuple, whose fields or elements are optional.
            Destructor::ReadOnlyType | Destructor::PartialType
                if matches!(
                    self.resolve(cx, type_).deref(),
                    TypeInner::DefT(_, d)
                        if matches!(d.deref(), DefTInner::ObjT(_) | DefTInner::ArrT(_))
                ) && let Some(result) = self.eval_sandboxed(
                    cx,
                    self.env,
                    DepthTrace::dummy_trace(),
                    use_op,
                    reason,
                    type_,
                    d,
                    id,
                )? =>
            {
                let result = self.resolve(cx, &result);
                self.walk(cx, l, &result)
            }
            // `Readonly<A<T>>` (or `Partial<A<T>>`) of an alias of an object, array or tuple type:
            // the read-only (or partial) object, array or tuple of its body.
            Destructor::ReadOnlyType | Destructor::PartialType
                if let Some(body) = self.object_alias_body(cx, type_)
                    && let Some(result) = self.evaluate(cx, &body, defer_use_t)? =>
            {
                let result = self.resolve(cx, &result);
                self.walk(cx, l, &result)
            }
            // `Readonly<A<T>>` (or `Partial<A<T>>`) of an alias of a union: the union of the read-only
            // (or partial) members, so that their fields are compared covariantly (or as optional).
            Destructor::ReadOnlyType | Destructor::PartialType
                if let Some(body) = self.union_alias_body(cx, type_)
                    && let Some(result) = self.evaluate(cx, &body, defer_use_t)?
                    && self.is_structure_or_union_of(cx, &result) =>
            {
                self.walk(cx, l, &result)
            }
            // `Readonly<{...A, ...B}>` (or `Partial<{...A, ...B}>`) where no operand is a marker:
            // made in full, so that the fields of the spread are compared covariantly (or as
            // optional). (A spread of a union makes a union.)
            Destructor::ReadOnlyType | Destructor::PartialType
                if !self.mentions(cx, l)
                    && self.is_spread_of_types(type_)
                    && let Some(result) = self.evaluate(cx, type_, defer_use_t)?
                    && self.is_structure_or_union_of(cx, &result) =>
            {
                self.walk(cx, l, &result)
            }
            // What flows to `Partial<T>` says only which properties `T` may have: an upper bound
            // of `T`, as the flow-based solve reads it, of lower priority than direct evidence.
            Destructor::PartialType | Destructor::RequiredType
                if let Some(name) = self.marker_of(&self.resolve(cx, type_)) =>
            {
                self.add_upper_at(cx, &name, l, Priority::Reversal);
                Ok(())
            }
            // `Readonly<C<T>>` of a class or interface: an inline interface with the read-only
            // props of the instance, as the flow-based solve evaluates it, which what flows to it
            // meets structurally.
            Destructor::ReadOnlyType
                if matches!(self.head(cx, type_), Head::Inst(_))
                    && let Some(result) = self.evaluate(cx, type_, defer_use_t)? =>
            {
                self.walk(cx, l, &result)
            }
            Destructor::ReadOnlyType
            | Destructor::PartialType
            | Destructor::RequiredType
            | Destructor::ExactType
            | Destructor::NonMaybeType
            | Destructor::ReactDRO(_)
            | Destructor::Substitution { .. } => self.walk(cx, l, type_),
            // The config of a component of component syntax with only a rest parameter of an
            // alias type is that type.
            Destructor::ReactCheckComponentConfig { props }
                if props.is_empty()
                    && self.is_object_alias(cx, type_)
                    && self.walk_config_as_rest(cx, l, type_, true)? =>
            {
                Ok(())
            }
            Destructor::ConditionalType(c) => match self.eval_conditional(cx, u, true)? {
                Some(branch) => self.walk(cx, l, &branch),
                None if !self.second_pass => {
                    self.deferred.push((l.dupe(), u.dupe(), self.contravariant));
                    Ok(())
                }
                // An undecided conditional type is bounded by the union of its branches, as one
                // that evaluation keeps abstract (`run_conditional`): they meet `l` as the members
                // of a union, so a branch that is a bare marker gets evidence only when the other
                // one does not.
                None => {
                    let c = &type_subst::rename_infer_tparams_apart(cx, type_, c);
                    let (t, f) = branches(cx, type_, c);
                    self.walk_to_union(cx, l, vec![t, f])
                }
            },
            // An indexed access of an object type with markers inside is indexed first:
            // `{a: T}['a']` is `T`. So is one of an alias of an object type, as the flow-based
            // solve evaluates it. (`T[K]` itself, like a mapped type, still falls back.)
            Destructor::PropertyType { .. }
            | Destructor::ElementType { .. }
            | Destructor::OptionalIndexedAccessNonMaybeType { .. }
            | Destructor::OptionalIndexedAccessResultType { .. }
                if let Some(object) = self.structure_of(cx, type_)? =>
            {
                match self.evaluate(cx, &object, defer_use_t)? {
                    Some(result) => self.walk(cx, l, &result),
                    None => match self.declared_property(cx, &object, d)? {
                        Some(t) => self.walk(cx, l, &t),
                        None => self.give_up(cx, "destructor", l, u),
                    },
                }
            }
            // `l <: [...prefix, ...T]`: the elements of `l` go to the prefix, and `T` gets the rest,
            // as the flow-based solve's reversal (`arr_rest`) computes it.
            Destructor::SpreadTupleType(st) if let Some(items) = spread_tuple_items(st, type_) => {
                self.walk_spread_tuple(cx, items, l, u, false)
            }
            // `l <: Rest<T, R>`: `T` gets `l` with the props of `R` it lacks, as the flow-based
            // solve's reversal computes it, as an upper bound of lower priority than direct
            // evidence (a return hint).
            Destructor::RestType(_, t_rest)
                if let Some(name) = self.marker_of(type_)
                    && !self.mentions(cx, l) =>
            {
                if self.rest_waits(cx, d) {
                    self.deferred.push((l.dupe(), u.dupe(), self.contravariant));
                    return Ok(());
                }
                // The props to remove may depend on other markers (`Omit<T, keyof U>`): those
                // with evidence take their solution so far, as in the flow-based solve.
                let t_rest = &self.with_evidence(cx, t_rest, reason)?;
                let env = self.env;
                let Some(reversed) = sandbox(cx, env, self.preserve, |cx| {
                    reverse_rest(cx, env, reason, t_rest, l)
                })?
                .flatten() else {
                    return self.give_up(cx, "destructor", l, u);
                };
                let reversed = self.resolve(cx, &reversed);
                self.add_upper_at(cx, &name, &reversed, Priority::Reversal);
                Ok(())
            }
            // `l <: {...T, ...rest}`: what `l` has besides the props of the other operands, as
            // the flow-based solve's reversal computes it, bounds `T` from above, as the
            // flow-based solve reads it when it merges the upper bounds of `T`, with the priority of
            // a reversal.
            Destructor::SpreadType(deref!(DestructorSpreadTypeData(target, ..)))
                if !self.mentions(cx, l)
                    && let Some((bounded, d)) = self.reversal_target(cx, type_, d)?
                    && let Destructor::SpreadType(
                        deref!(DestructorSpreadTypeData(_, todo_rev, head_slice, _)),
                    ) = &d =>
            {
                // Subtyping checks the props of `l` against those of the other operands in the
                // spread made with the solution, after the other evidence, such as the hint: the
                // pair waits for the second pass.
                let slice_pairs = self.spread_slice_pairs(cx, l, head_slice.as_ref(), todo_rev)?;
                if !slice_pairs.is_empty() && !self.second_pass {
                    self.deferred.push((l.dupe(), u.dupe(), self.contravariant));
                    return Ok(());
                }
                let acc = match head_slice {
                    Some(slice) => flow_data_structure_wrapper::list::FlowOcamlList::unit(
                        object::spread::AccElement::InlineSlice(slice.clone()),
                    ),
                    None => flow_data_structure_wrapper::list::FlowOcamlList::new(),
                };
                let env = self.env;
                let Some(reversed) = sandbox(cx, env, self.preserve, |cx| {
                    reverse_spread(cx, env, reason, todo_rev, &acc, l, target.literal())
                })?
                .flatten() else {
                    return self.give_up(cx, "destructor", l, u);
                };
                let reversed = self.resolve(cx, &reversed);
                self.add_reversal(cx, &bounded, &reversed)?;
                for (lt, ut, polarity) in slice_pairs {
                    self.walk_by_polarity(cx, &lt, &ut, polarity)?;
                }
                Ok(())
            }
            // `l <: {...A, ...B}` where no operand is a marker: `l` is walked against the spread
            // made in full, with the markers inside its props, as the flow-based solve flows `l`
            // into the evaluated spread. (A spread of a union makes a union, which the flow-based
            // solve matches by speculation.)
            Destructor::SpreadType(deref!(DestructorSpreadTypeData(_, todo_rev, _, _)))
                if self.marker_of(type_).is_none()
                    && todo_rev.iter().all(|operand| match operand {
                        object::spread::Operand::Type(t, _) => self.marker_of(t).is_none(),
                        object::spread::Operand::Slice(_) => true,
                    })
                    && !self.mentions(cx, l)
                    && let Some(result) = self.evaluate(cx, type_, defer_use_t)?
                    && self.is_structure_or_union_of(cx, &result) =>
            {
                self.walk(cx, l, &result)
            }
            // `l <: config(T)`, the config of a component of component syntax: `T` gets the
            // flow-based solve's reversal of `l` as an upper bound, with the priority of a reversal.
            Destructor::ReactCheckComponentConfig { .. } | Destructor::EnumType
                if let Some(name) = self.marker_through_identity(cx, type_)
                    && !self.mentions(cx, l) =>
            {
                let l = self.evaluated(cx, l)?;
                match self.reverse_destructor(cx, reason, d, &l)? {
                    Some(reversed) => self.add_upper_at(cx, &name, &reversed, Priority::Reversal),
                    None => self.give_up(cx, "destructor", &l, u)?,
                }
                Ok(())
            }
            // Operands with markers inside: the destructor evaluated with the markers rigid, if
            // it makes a structure, or a union of them (from a union among the operands), which
            // the flow-based solve matches by speculation. Otherwise, no evidence.
            Destructor::SpreadType(_)
            | Destructor::RestType(..)
            | Destructor::ReactCheckComponentConfig { .. }
                if !self.mentions(cx, l) =>
            {
                if self.spread_waits(cx, type_, d) {
                    self.deferred.push((l.dupe(), u.dupe(), self.contravariant));
                    return Ok(());
                }
                if let Destructor::ReactCheckComponentConfig { props } = d.deref()
                    && props.is_empty()
                {
                    return self.walk(cx, l, type_);
                }
                match self.evaluate(cx, type_, defer_use_t)? {
                    Some(result) if self.is_structure_or_union_of(cx, &result) => {
                        self.walk(cx, l, &result)
                    }
                    _ => self.give_up(cx, "destructor", l, u),
                }
            }
            Destructor::ReactCheckComponentConfig { props } if props.is_empty() => {
                self.walk(cx, l, type_)
            }
            // Another destructor of a bare marker, such as a mapped type over the keys `K`, or of a
            // conditional type over one that takes no branch for every solution, such as
            // `ComponentProps<T>['props']`, waits in the flow-based solve for the lower bounds of
            // the tvar of the marker and is evaluated on them: what flows to it says nothing about
            // the marker. So does a mapped type for the bare marker of the keys it selects, such
            // as `Pick<O, K>`. It is evaluated with the solution so far in place of the markers,
            // once the other arguments have given them evidence.
            _ if let Some(names) = self.waited_markers(cx, type_, d) => {
                let reason = type_util::reason_of_t(type_).dupe();
                let mut fixed = FlowOrdMap::new();
                for name in names {
                    let solution = match self.solution_so_far(cx, &name, &reason)? {
                        Some(solution) if !is_placeholder(&solution) => solution,
                        Some(_) => return self.give_up(cx, "destructor", l, u),
                        None if !self.second_pass => {
                            self.deferred.push((l.dupe(), u.dupe(), self.contravariant));
                            return Ok(());
                        }
                        None => return self.give_up(cx, "destructor", l, u),
                    };
                    fixed.insert(name, solution);
                }
                let solved = subst(cx, &fixed, u);
                let TypeInner::EvalT {
                    type_, defer_use_t, ..
                } = solved.deref()
                else {
                    return self.give_up(cx, "destructor", l, u);
                };
                match self.evaluate(cx, type_, defer_use_t)? {
                    Some(result) => self.walk(cx, l, &result),
                    None => self.give_up(cx, "destructor", l, u),
                }
            }
            // Other destructors of markers, such as `T[K]` or a mapped type: the destructor
            // evaluated with the markers rigid, if that decides it (`ComponentProps<X<T>>['a']`).
            // Otherwise it is stuck on a marker, and says nothing about it.
            _ => match self.evaluate(cx, type_, defer_use_t)? {
                Some(result) => self.walk(cx, l, &result),
                None => self.give_up(cx, "destructor", l, u),
            },
        }
    }

    /// Renders types, as subtyping relates them (`renders_kit`). `renders A` sends `A` to the
    /// other render type; the render type of a component or an intrinsic, or `React.Node`, goes to
    /// `T` in `renders T` (a component's, to its super render type if it does not fit `T`); an array
    /// sends its elements to `renders* T`, and other types go to `T` (an element, if it fits `T`).
    fn walk_renders<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        l: &Type,
        u: &Type,
    ) -> Result<(), FlowJsException> {
        fn form(t: &Type) -> Option<Rc<CanonicalRendersForm>> {
            match t.deref() {
                TypeInner::DefT(_, d) => match d.deref() {
                    DefTInner::RendersT(f, _) => Some(f.dupe()),
                    _ => None,
                },
                _ => None,
            }
        }
        match (form(l), form(u)) {
            (Some(lf), Some(uf)) => match (lf.deref(), uf.deref()) {
                (
                    CanonicalRendersForm::StructuralRenders {
                        renders_variant: RendersVariant::RendersNormal,
                        renders_structural_type: a,
                    },
                    _,
                ) => self.walk(cx, a, u),
                // `renders* A` sends `ReadonlyArray<renders* A>` to `renders T` and `renders? T`,
                // and `renders? A` and `renders* A` send what renders nothing (`null`, `void` and
                // `false`) to `renders T`, before `A` goes to the other render type.
                (
                    CanonicalRendersForm::StructuralRenders {
                        renders_variant:
                            lvariant @ (RendersVariant::RendersMaybe | RendersVariant::RendersStar),
                        renders_structural_type: a,
                    },
                    CanonicalRendersForm::StructuralRenders {
                        renders_variant: uvariant,
                        ..
                    },
                ) => {
                    let reason = type_util::reason_of_t(l).dupe();
                    if matches!(lvariant, RendersVariant::RendersStar)
                        && !matches!(uvariant, RendersVariant::RendersStar)
                    {
                        let array = FlowJs::get_builtin_typeapp_with_env(
                            cx,
                            self.env,
                            &reason,
                            None,
                            "ReadonlyArray",
                            vec![l.dupe()],
                        );
                        self.walk(cx, &array, u)?;
                    }
                    if matches!(uvariant, RendersVariant::RendersNormal) {
                        let reason = reason.replace_desc(None);
                        for nothing in [
                            DefTInner::NullT(flow_typing_type::type_::NullSource::Normal),
                            DefTInner::VoidT(flow_typing_type::type_::VoidSource::Normal),
                            DefTInner::SingletonBoolT {
                                value: false,
                                from_annot: false,
                            },
                        ] {
                            let nothing =
                                Type::new(TypeInner::DefT(reason.dupe(), DefT::new(nothing)));
                            self.walk(cx, &nothing, u)?;
                        }
                    }
                    self.walk(cx, a, u)
                }
                (
                    CanonicalRendersForm::NominalRenders { renders_super, .. },
                    CanonicalRendersForm::StructuralRenders {
                        renders_structural_type: t,
                        ..
                    },
                ) => {
                    if self.marker_of(t).is_some() || self.fits_open(cx, l, t)? {
                        self.walk(cx, l, t)
                    } else {
                        self.walk(cx, renders_super, u)
                    }
                }
                (
                    CanonicalRendersForm::IntrinsicRenders(_)
                    | CanonicalRendersForm::DefaultRenders,
                    CanonicalRendersForm::StructuralRenders {
                        renders_structural_type: t,
                        ..
                    },
                ) => self.walk(cx, l, t),
                _ => Ok(()),
            },
            (None, Some(uf)) => match uf.deref() {
                CanonicalRendersForm::StructuralRenders {
                    renders_variant,
                    renders_structural_type: t,
                } => {
                    if matches!(renders_variant, RendersVariant::RendersStar)
                        && let Some(elem) = self.elem_of_array(cx, l)
                    {
                        return self.walk(cx, &elem, u);
                    }
                    if matches!(l.deref(), TypeInner::NominalT { .. })
                        && self.marker_of(t).is_none()
                        && !self.fits_open(cx, l, t)?
                    {
                        return Ok(());
                    }
                    self.walk(cx, l, t)
                }
                CanonicalRendersForm::DefaultRenders => match self.elem_of_array(cx, l) {
                    Some(elem) => self.walk(cx, &elem, u),
                    None => Ok(()),
                },
                _ => Ok(()),
            },
            // Out of the renders world, as subtyping leaves it: what `renders A` renders, `A`; the
            // render type of a component or an intrinsic is a `React.MixedElement`.
            (Some(lf), None) => match lf.deref() {
                CanonicalRendersForm::StructuralRenders {
                    renders_structural_type: a,
                    ..
                } => self.walk(cx, a, u),
                CanonicalRendersForm::NominalRenders { .. }
                | CanonicalRendersForm::IntrinsicRenders(_) => {
                    let reason = type_util::reason_of_t(l).dupe();
                    let mixed_element = FlowJs::get_builtin_react_type_with_env(
                        cx,
                        self.env,
                        None,
                        &reason,
                        None,
                        ExpectedModulePurpose::ReactModuleForReactMixedElementType,
                    )?;
                    self.walk(cx, &mixed_element, u)
                }
                CanonicalRendersForm::DefaultRenders => Ok(()),
            },
            (None, None) => Ok(()),
        }
    }

    /// The element type of an array or tuple type.
    fn elem_of_array<'cx>(&self, cx: &mut Context<'cx>, t: &Type) -> Option<Type> {
        let t = self.resolve(cx, t);
        match t.deref() {
            TypeInner::DefT(_, d) => match d.deref() {
                DefTInner::ArrT(a) => match a.deref() {
                    ArrType::ArrayAT(deref!(ArrayATData { elem_t, .. }))
                    | ArrType::TupleAT(deref!(TupleATData { elem_t, .. }))
                    | ArrType::ROArrayAT(deref!(ROArrayATData { elem_t, .. })) => {
                        Some(elem_t.dupe())
                    }
                },
                _ => None,
            },
            _ => None,
        }
    }

    /// A function as a component: the config goes to its props, the first argument it receives,
    /// and what it returns to what the component renders.
    fn walk_function_component<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        lf: &FunType,
        uc: &ReactAbstractComponentTData,
    ) -> Result<(), FlowJsException> {
        if let Some((props, optional)) = self.function_component_props(cx, &uc.config, lf)? {
            // The config check flows the config to the props as the `ReactConfig` tool makes it.
            let config =
                (self.react_config(cx, &uc.config, None)?).unwrap_or_else(|| uc.config.dupe());
            self.flipped(|this| this.walk_to_slot(cx, &config, &props, optional))?;
        }
        self.walk(cx, &lf.return_t, &uc.renders)
    }

    /// The props of a function component `f`, the first argument it receives, and whether they
    /// may be omitted, as the config check reads them: its first parameter, also one that a tuple
    /// rest parameter stands for (`subtyping_params`), or the element at 0 of its rest parameter.
    /// Without parameters, the props are an exact empty object. `None` when the walk gives up on
    /// `props` against a rest parameter whose element it can't evaluate.
    fn function_component_props<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        props: &Type,
        f: &FunType,
    ) -> Result<Option<(Type, bool)>, FlowJsException> {
        let (params, rest) = crate::subtyping_kit::subtyping_params(
            cx,
            &f.params,
            f.rest_param.as_ref(),
            |cx, t| self.concretize(cx, t),
        )?;
        match (params.first(), rest) {
            (Some(param), _) => Ok(Some((param.t.dupe(), param.optional))),
            (None, Some(FunRestParam(_, _, rest))) => {
                let element = TypeDestructorT::new(TypeDestructorTInner(
                    unknown_use(),
                    type_util::reason_of_t(&rest).dupe(),
                    Rc::new(crate::subtyping_kit::rest_element_at(&rest, 0)),
                ));
                match self.evaluate(cx, &rest, &element)? {
                    Some(t) => Ok(Some((t, false))),
                    None => {
                        self.give_up(cx, "rest parameter", props, &rest)?;
                        Ok(None)
                    }
                }
            }
            (None, None) => {
                let reason = type_util::reason_of_t(&f.return_t).dupe();
                let props = obj_type::mk(ObjKind::Exact, cx, reason, ObjLiteral::NonLiteral);
                Ok(Some((props, false)))
            }
        }
    }

    /// A tuple with spreads (`items`, the side `lower` of the pair `l <: u`) against an array type
    /// on the other side: each element against the element at its position, and each spread
    /// against the elements it covers. A spread before the end covers as many elements as its
    /// tuple has, or the tuple its marker has as a solution so far; without one, the pair is
    /// walked again after the other arguments.
    fn walk_spread_tuple<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        items: Vec<TupleItem>,
        l: &Type,
        u: &Type,
        lower: bool,
    ) -> Result<(), FlowJsException> {
        let other = self.resolve(cx, if lower { u } else { l });
        let other_upper = match other.deref() {
            TypeInner::NominalT { nominal_type, .. }
                if !lower
                    && let nominal::Id::StuckEval(
                        nominal::StuckEvalKind::StuckEvalForSpreadTupleType(_),
                    ) = &nominal_type.nominal_id
                    && let Some(upper) = &nominal_type.upper_t =>
            {
                Some(self.resolve(cx, upper))
            }
            _ => None,
        };
        if !lower {
            self.spread_tuple_pairs.push((l.dupe(), u.dupe()));
        }
        let mut offset = 0;
        let n = items.len();
        let mut iter = items.into_iter().enumerate();
        while let Some((k, item)) = iter.next() {
            let (t, part) = match item {
                TupleItem::Elem(t) => {
                    let target = other_upper.as_ref().unwrap_or(&other);
                    let part = arr_elem_at(target, offset);
                    offset += 1;
                    (t, part)
                }
                TupleItem::Spread(t) if k + 1 == n => {
                    let part = if is_generic_tuple_type(&other)
                        && let Some((middle, _)) = arr_tail_split(cx, &other, offset, 0)
                    {
                        Some(middle)
                    } else {
                        let target = other_upper.as_ref().unwrap_or(&other);
                        arr_slice(target, offset, None)
                    };
                    (t, part)
                }
                TupleItem::Spread(t) => match self.known_length(cx, &t) {
                    Some(len) => {
                        let target = other_upper.as_ref().unwrap_or(&other);
                        let part = arr_slice(target, offset, Some(len));
                        offset += len;
                        (t, part)
                    }
                    None => {
                        let rest_items: Vec<TupleItem> = iter.map(|(_, it)| it).collect();
                        let tail_elems: Option<Vec<Type>> = rest_items
                            .iter()
                            .map(|it| match it {
                                TupleItem::Elem(et) => Some(et.dupe()),
                                TupleItem::Spread(_) => None,
                            })
                            .collect();
                        if let Some(tail_elems) = tail_elems
                            && let Some((middle, suffix)) =
                                arr_tail_split(cx, &other, offset, tail_elems.len())
                        {
                            if lower {
                                self.walk(cx, &t, &middle)?;
                                for (te, se) in tail_elems.iter().zip(suffix.iter()) {
                                    self.walk(cx, te, se)?;
                                }
                            } else {
                                self.walk(cx, &middle, &t)?;
                                for (te, se) in tail_elems.iter().zip(suffix.iter()) {
                                    self.walk(cx, se, te)?;
                                }
                            }
                            return Ok(());
                        }
                        if !self.second_pass {
                            self.deferred.push((l.dupe(), u.dupe(), self.contravariant));
                            return Ok(());
                        }
                        return self.give_up(cx, "spread of unknown length", l, u);
                    }
                },
            };
            let Some(part) = part else {
                return self.give_up(cx, "destructor", l, u);
            };
            if lower {
                self.walk(cx, &t, &part)?;
            } else {
                self.walk(cx, &part, &t)?;
            }
        }
        Ok(())
    }

    /// The number of elements of `t`, a tuple or a marker whose solution so far is one.
    fn known_length<'cx>(&self, cx: &mut Context<'cx>, t: &Type) -> Option<usize> {
        let t = match self.marker_of(t) {
            Some(name) => {
                let bounds = &self.vars[&name];
                match (bounds.exact.as_slice(), bounds.lower.as_slice()) {
                    ([t], _) | ([], [(t, _)]) => t.dupe(),
                    _ => return None,
                }
            }
            None => t.dupe(),
        };
        let t = self.resolve(cx, &t);
        tuple_elements(&t).map(|elements| elements.len())
    }

    /// The marker `t` is, possibly under destructors that the flow-based solve's pinning reads
    /// through (`$Exact<T>`, `Readonly<T>`, `Partial<T>`, `Required<T>`).
    fn marker_through_identity<'cx>(&self, cx: &mut Context<'cx>, t: &Type) -> Option<SubstName> {
        let t = self.resolve(cx, t);
        if let Some(name) = self.marker_of(&t) {
            return Some(name);
        }
        match t.deref() {
            TypeInner::EvalT {
                type_, defer_use_t, ..
            } if matches!(
                defer_use_t.2.deref(),
                Destructor::ExactType
                    | Destructor::ReadOnlyType
                    | Destructor::PartialType
                    | Destructor::RequiredType
                    | Destructor::ReactDRO(_)
            ) =>
            {
                self.marker_through_identity(cx, type_)
            }
            _ => None,
        }
    }

    /// The marker whose bound the flow-based solve's pinning reverses from the destructor `d` of
    /// `type_`, and the destructor to reverse. For a spread, the marker may be any operand when the
    /// others have no markers: the reversal takes the props of all the others away, whatever their
    /// order. Without a marker among them, the target may be an operand that is a spread with
    /// markers inside, which the reversal bounds in turn.
    fn reversal_target<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        type_: &Type,
        d: &Destructor,
    ) -> Result<Option<(ReversalTarget, Destructor)>, FlowJsException> {
        let Destructor::SpreadType(
            deref!(DestructorSpreadTypeData(
                target,
                todo_rev,
                head_slice,
                first_operand_loc
            )),
        ) = d
        else {
            return Ok(self
                .marker_through_identity(cx, type_)
                .map(|name| (ReversalTarget::Marker(name), d.clone())));
        };
        // The other operands may have markers inside, but not be one, unless it has evidence: then
        // it stands for its solution so far. The reversal takes their props away by name.
        let reason = type_util::reason_of_t(type_).dupe();
        let mut found = None;
        let mut nested = Vec::new();
        let mut others = Vec::new();
        let operands = std::iter::once(object::spread::Operand::Type(
            type_.dupe(),
            first_operand_loc.dupe(),
        ))
        .chain(todo_rev.iter().cloned())
        .collect::<Vec<_>>();
        for operand in operands {
            match &operand {
                object::spread::Operand::Type(t, loc) => {
                    match self.marker_through_identity(cx, t) {
                        Some(name) if !self.has_evidence(&name) => {
                            if found.is_some() {
                                return Ok(None);
                            }
                            found = Some((name, loc.dupe()));
                        }
                        Some(_) => {
                            let t = self.with_evidence(cx, t, &reason)?;
                            others.push(object::spread::Operand::Type(t, loc.dupe()));
                        }
                        None if self.is_spread_with_markers(cx, t) => nested.push(operand.clone()),
                        None => others.push(operand.clone()),
                    }
                }
                object::spread::Operand::Slice(_) => others.push(operand.clone()),
            }
        }
        let (name, target_loc) = match (found, nested.as_slice()) {
            (Some((name, loc)), _) => {
                others.extend(nested);
                (ReversalTarget::Marker(name), loc)
            }
            (None, [object::spread::Operand::Type(t, loc)]) => {
                (ReversalTarget::Spread(t.dupe()), loc.dupe())
            }
            (None, _) => return Ok(None),
        };
        let mut list = flow_data_structure_wrapper::list::FlowOcamlList::new();
        for operand in others.into_iter().rev() {
            list.push_front(operand);
        }
        Ok(Some((
            name,
            Destructor::SpreadType(Box::new(DestructorSpreadTypeData(
                target.clone(),
                list,
                head_slice.clone(),
                target_loc,
            ))),
        )))
    }

    /// The reversal of a destructor bounds its target: a marker, with the priority of a reversal,
    /// or a spread with markers inside, which is walked against it.
    fn add_reversal<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        target: &ReversalTarget,
        reversed: &Type,
    ) -> Result<(), FlowJsException> {
        match target {
            ReversalTarget::Marker(name) => {
                self.add_upper_at(cx, name, reversed, Priority::Reversal);
                Ok(())
            }
            ReversalTarget::Spread(t) => self.walk(cx, t, reversed),
        }
    }

    /// The props of the slices of a spread whose reversal bounds a marker, which the spread keeps,
    /// with markers inside, paired with the props of `l` that subtyping checks against them.
    fn spread_slice_pairs<'cx>(
        &self,
        cx: &mut Context<'cx>,
        l: &Type,
        head_slice: Option<&object::spread::OperandSlice>,
        todo_rev: &flow_data_structure_wrapper::list::FlowOcamlList<object::spread::Operand>,
    ) -> Result<Vec<(Type, Type, Polarity)>, FlowJsException> {
        // The slices from the last one: `head_slice` follows the marker and `todo_rev` holds the
        // operands before it, the nearest first. A prop that a later slice has too is overridden,
        // and so can be one before another operand.
        let mut seen = BTreeSet::new();
        let mut result = Vec::new();
        for slice in
            head_slice
                .into_iter()
                .chain(todo_rev.iter().map_while(|operand| match operand {
                    object::spread::Operand::Slice(slice) => Some(slice),
                    object::spread::Operand::Type(..) => None,
                }))
        {
            for (name, prop) in slice.prop_map.iter() {
                if !seen.insert(name) {
                    continue;
                }
                let Some(ut) = property::read_t(prop) else {
                    continue;
                };
                if !self.mentions(cx, &ut) {
                    continue;
                }
                let Some(name_str) = name.as_str_opt() else {
                    continue;
                };
                if let Some(lt) = self.prop_of(cx, l, name_str)? {
                    result.push((lt, ut, property::polarity(prop)));
                }
            }
        }
        Ok(result)
    }

    /// Whether `t` is a spread with markers inside.
    fn is_spread_with_markers<'cx>(&mut self, cx: &mut Context<'cx>, t: &Type) -> bool {
        let t = self.resolve(cx, t);
        matches!(t.deref(), TypeInner::EvalT { defer_use_t, .. }
            if matches!(defer_use_t.2.deref(), Destructor::SpreadType(_)))
            && self.mentions(cx, &t)
    }

    /// Whether the props of a slice of a spread mention a marker.
    fn slice_mentions<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        slice: &object::spread::OperandSlice,
    ) -> bool {
        (slice.prop_map.values())
            .any(|p| property::read_t(p).is_some_and(|t| self.mentions(cx, &t)))
    }

    /// The members of the bound of a generic or opaque type that narrowing by a maybe or optional
    /// type sees: the members of a union, at any depth, as subtyping distributes them. Narrowing
    /// by a maybe type (`maybe`) also sees `mixed` as null, void and the rest of `mixed`, as
    /// subtyping narrows it.
    fn bound_members<'cx>(
        &self,
        cx: &mut Context<'cx>,
        t: &Type,
        maybe: bool,
        members: &mut Vec<Type>,
    ) {
        let resolved = self.resolve(cx, t);
        match resolved.deref() {
            TypeInner::UnionT(_, rep) => {
                for m in rep.members_iter() {
                    self.bound_members(cx, m, maybe, members);
                }
            }
            TypeInner::DefT(r, d)
                if maybe
                    && let DefTInner::MixedT(MixedFlavor::MixedEverything, source) = d.deref() =>
            {
                members.push(null::make(r.dupe()));
                members.push(void::why(r.dupe()));
                members.push(Type::new(TypeInner::DefT(
                    r.dupe(),
                    DefT::new(DefTInner::MixedT(MixedFlavor::MixedNonMaybe, *source)),
                )));
            }
            _ => members.push(resolved.dupe()),
        }
    }

    /// A generic or opaque type narrowed by a maybe type (`maybe`) or an optional type, as
    /// subtyping narrows it: the members of its bound that the type absorbs are dropped, if there
    /// are any.
    fn narrowed_bounded<'cx>(&self, cx: &mut Context<'cx>, t: &Type, maybe: bool) -> Option<Type> {
        let (reason, bound, bounded_id) = flow_js_utils::as_bounded(cx, t)?;
        let mut members = vec![];
        self.bound_members(cx, &bound, maybe, &mut members);
        let (absorbed, kept): (Vec<Type>, Vec<Type>) = (members.into_iter()).partition(|t| {
            matches!(
                (self.head(cx, t), maybe),
                (Head::Void, _) | (Head::Null, true)
            )
        });
        if absorbed.is_empty() {
            return None;
        }
        let bound_reason = type_util::reason_of_t(&bound).dupe();
        let bound = match kept.len() {
            0 => empty_t::why(bound_reason),
            _ => type_util::union_of_ts(bound_reason, kept, None),
        };
        Some(bounded_id.with_bound(reason.dupe(), bound))
    }

    fn has_evidence(&self, name: &SubstName) -> bool {
        let bounds = &self.vars[name];
        !(bounds.lower.is_empty() && bounds.exact.is_empty())
    }

    /// Whether a spread has several operands that are markers without evidence yet: its reversal
    /// waits for the other arguments, which may give all but one of them a solution.
    fn spread_waits<'cx>(&self, cx: &mut Context<'cx>, type_: &Type, d: &Destructor) -> bool {
        let Destructor::SpreadType(deref!(DestructorSpreadTypeData(_, todo_rev, _, _))) = d else {
            return false;
        };
        let operands: Vec<Type> = std::iter::once(type_.dupe())
            .chain(todo_rev.iter().filter_map(|o| match o {
                object::spread::Operand::Type(t, _) => Some(t.dupe()),
                object::spread::Operand::Slice(_) => None,
            }))
            .collect();
        !self.second_pass
            && operands
                .iter()
                .filter(|t| {
                    self.marker_through_identity(cx, t)
                        .is_some_and(|name| !self.has_evidence(&name))
                })
                .count()
                > 1
    }

    /// Whether a rest removes props that depend on a marker without evidence yet
    /// (`Omit<T, keyof U>`): its reversal waits for the other arguments, which may give that marker
    /// evidence, as the flow-based solve reverses it once the tvar of `U` has its lower bounds.
    fn rest_waits<'cx>(&self, cx: &mut Context<'cx>, d: &Destructor) -> bool {
        let Destructor::RestType(_, t_rest) = d else {
            return false;
        };
        !self.second_pass
            && (self.markers_in(cx, t_rest).iter()).any(|name| !self.has_evidence(name))
    }

    /// `t` evaluated if it is a destructor without markers, following chained destructors.
    fn evaluated<'cx>(&self, cx: &mut Context<'cx>, t: &Type) -> Result<Type, FlowJsException> {
        let mut t = self.resolve(cx, t);
        let mut env: Option<FlowJsEnv> = None;
        let mut trace = DepthTrace::dummy_trace();
        while let TypeInner::EvalT {
            type_,
            defer_use_t,
            id,
        } = t.deref()
            && !self.mentions(cx, &t)
        {
            trace = DepthTrace::rec_trace(trace);
            let Some(next_env) = env.as_ref().unwrap_or(self.env).push_eval_unless_loop(id) else {
                break;
            };
            let TypeDestructorTInner(use_op, reason, d) = defer_use_t.deref();
            match self.eval_sandboxed(cx, &next_env, trace, use_op, reason, type_, d, id)? {
                Some(result) => {
                    env = Some(next_env);
                    t = self.resolve(cx, &result);
                }
                None => break,
            }
        }
        Ok(t)
    }

    /// The flow-based solve's reversal of the destructor `d` of a marker: the upper bound that
    /// its pinning reads for the marker from `t`, a bound of the destructor's result.
    fn reverse_destructor<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        reason: &Reason,
        d: &Destructor,
        t: &Type,
    ) -> Result<Option<Type>, FlowJsException> {
        let env = self.env;
        let reversed = match d {
            Destructor::RestType(_, t_rest) => {
                let t_rest = self.with_evidence(cx, t_rest, reason)?;
                sandbox(cx, env, self.preserve, |cx| {
                    reverse_rest(cx, env, reason, &t_rest, t)
                })?
                .flatten()
            }
            Destructor::ReactCheckComponentConfig { props } => {
                sandbox(cx, env, self.preserve, |cx| {
                    reverse_config(cx, env, reason, props, t)
                })?
                .flatten()
            }
            Destructor::SpreadType(
                deref!(DestructorSpreadTypeData(_, todo_rev, head_slice, _)),
            ) => {
                let acc = match head_slice {
                    Some(slice) => flow_data_structure_wrapper::list::FlowOcamlList::unit(
                        object::spread::AccElement::InlineSlice(slice.clone()),
                    ),
                    None => flow_data_structure_wrapper::list::FlowOcamlList::new(),
                };
                sandbox(cx, env, self.preserve, |cx| {
                    reverse_spread(cx, env, reason, todo_rev, &acc, t, ObjLiteral::NonLiteral)
                })?
                .flatten()
            }
            // `$Enum<T>`: the values of the enum.
            Destructor::EnumType => match self.resolve(cx, t).deref() {
                TypeInner::DefT(_, d) => match d.deref() {
                    DefTInner::EnumObjectT { enum_value_t, .. } => Some(enum_value_t.dupe()),
                    _ => None,
                },
                _ => None,
            },
            _ => None,
        };
        Ok(reversed.map(|r| self.resolve(cx, &r)))
    }

    fn walk_from_eval<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        l: &Type,
        u: &Type,
    ) -> Result<(), FlowJsException> {
        let TypeInner::EvalT {
            type_, defer_use_t, ..
        } = l.deref()
        else {
            return Ok(());
        };
        let TypeDestructorTInner(_, reason, d) = defer_use_t.deref();
        if !self.mentions(cx, l) {
            let Some(result) = self.eval_sandboxed_chain(cx, l, false)? else {
                return self.give_up(cx, "destructor", l, u);
            };
            return self.walk(cx, &result, u);
        }
        // `NonNullable<T>` against the hint `u`: the flow-based solve's pinning reads `?u` as an upper
        // bound of `T`. It is soft, so that the arguments decide without it. A hint of `mixed` or
        // `any` says nothing (it stands in for evidence the walk may not see, such as a nested
        // generic call's result).
        if self.in_hint
            && matches!(d.deref(), Destructor::NonMaybeType)
            && let Some(name) = self.marker_of(type_)
        {
            let says_nothing = match self.resolve(cx, u).deref() {
                TypeInner::AnyT(..) => true,
                TypeInner::DefT(_, d) => matches!(d.deref(), DefTInner::MixedT(_, _)),
                _ => false,
            };
            if !says_nothing {
                let maybe = type_util::maybe_t(None, reason.dupe(), u.dupe());
                self.add_upper_at(cx, &name, &maybe, Priority::Soft);
            }
            return Ok(());
        }
        match d.deref() {
            Destructor::ReadOnlyType
            | Destructor::PartialType
            | Destructor::RequiredType
            | Destructor::ExactType
            | Destructor::NonMaybeType
            | Destructor::ReactDRO(_)
            | Destructor::Substitution { .. } => self.walk(cx, type_, u),
            // A conditional type below (as in a return type checked against its hint) gives
            // evidence only through the branch it takes for every solution. Its branches, or the
            // branch for the solution so far, would give the hint the weight of an argument.
            Destructor::ConditionalType(_) => match self.eval_conditional(cx, l, false)? {
                Some(branch) => self.walk(cx, &branch, u),
                None if !self.second_pass => {
                    self.deferred.push((l.dupe(), u.dupe(), self.contravariant));
                    Ok(())
                }
                None => Ok(()),
            },
            // The config of a component of component syntax with only a rest parameter of an
            // alias type is that type. (The config of other props is read-only: for those, the
            // flow-based solve's reversal.)
            Destructor::ReactCheckComponentConfig { props }
                if props.is_empty()
                    && self.is_object_alias(cx, type_)
                    && self.walk_config_as_rest(cx, type_, u, false)? =>
            {
                Ok(())
            }
            // `{...T, ...rest} <: u`, `Rest<T, R> <: u`, and the config of a component of
            // component syntax: the flow-based solve's reversals.
            Destructor::SpreadType(_)
            | Destructor::RestType(..)
            | Destructor::ReactCheckComponentConfig { .. }
            | Destructor::EnumType
                if !self.mentions(cx, u) =>
            {
                if self.rest_waits(cx, d) {
                    self.deferred.push((l.dupe(), u.dupe(), self.contravariant));
                    return Ok(());
                }
                if let Some((target, d)) = self.reversal_target(cx, type_, d)? {
                    // A pending spread whose marker still has no evidence at the end gives nothing
                    // more.
                    if self.spreads_pass {
                        return Ok(());
                    }
                    // The config of a component with only a rest parameter, against the config of
                    // a component: the parameter stands for that config, evaluated or not.
                    if let Destructor::ReactCheckComponentConfig { props } = &d
                        && props.is_empty()
                        && type_util::is_component_config(u)
                    {
                        return self.add_reversal(cx, &target, u);
                    }
                    let u = self.evaluated(cx, u)?;
                    let Some(reversed) = self.reverse_destructor(cx, reason, &d, &u)? else {
                        return self.give_up(cx, "destructor", l, &u);
                    };
                    self.add_reversal(cx, &target, &reversed)?;
                    // Once the marker has a lower bound from the other arguments, the spread is
                    // also walked against `u`, so that the props of the other operands, such as
                    // `onClose: C` in `{...T, ...{onClose: C}}` or in `{...T, onClose: C}`, meet
                    // those of `u`. That waits for the end of the walk.
                    if matches!(target, ReversalTarget::Marker(_))
                        && let Destructor::SpreadType(
                            deref!(DestructorSpreadTypeData(_, others, head_slice, _)),
                        ) = &d
                        && (head_slice.iter().any(|s| self.slice_mentions(cx, s))
                            || others.iter().any(|operand| match operand {
                                object::spread::Operand::Type(t, _) => self.mentions(cx, t),
                                object::spread::Operand::Slice(s) => self.slice_mentions(cx, s),
                            }))
                    {
                        self.pending_spreads
                            .push((l.dupe(), u.dupe(), self.contravariant));
                    }
                    return Ok(());
                }
                if self.spread_waits(cx, type_, d) {
                    self.deferred.push((l.dupe(), u.dupe(), self.contravariant));
                    return Ok(());
                }
                // The config of a component with only a rest parameter is that parameter's type.
                if let Destructor::ReactCheckComponentConfig { props } = d.deref()
                    && props.is_empty()
                {
                    return self.walk(cx, type_, u);
                }
                // The config of a component whose rest parameter has markers inside: the rest
                // parameter against `u` without the declared props, the flow-based solve's
                // reversal. (The declared props go on with the config below.)
                if matches!(d.deref(), Destructor::ReactCheckComponentConfig { .. })
                    && self.mentions(cx, type_)
                {
                    let u = self.evaluated(cx, u)?;
                    if let Some(rest) = self.reverse_destructor(cx, reason, d, &u)? {
                        self.walk(cx, type_, &rest)?;
                    }
                }
                // A pending spread whose marker has evidence at the end: the spread with the
                // solutions so far, against `u`.
                if self.spreads_pass && matches!(d.deref(), Destructor::SpreadType(_)) {
                    let spread = self.with_evidence(cx, l, reason)?;
                    if let TypeInner::EvalT {
                        type_, defer_use_t, ..
                    } = spread.deref()
                        && let Some(result) = self.evaluate(cx, type_, defer_use_t)?
                        && self.is_structure(cx, &result)
                    {
                        return self.walk(cx, &result, u);
                    }
                }
                match self.evaluate(cx, type_, defer_use_t)? {
                    Some(result) if self.is_structure(cx, &result) => self.walk(cx, &result, u),
                    _ => self.give_up(cx, "destructor", l, u),
                }
            }
            // `[...prefix, ...T] <: u`: the prefix goes to the elements of `u`, and `T` to the rest.
            Destructor::SpreadTupleType(st) if let Some(items) = spread_tuple_items(st, type_) => {
                self.walk_spread_tuple(cx, items, l, u, true)
            }
            // An indexed access of an object type with markers inside, such as an element of an
            // alias of an array type, is indexed first: `Array<T>[number]` is `T`. So are the values
            // of one: `Values<{a: T}>` is `T`.
            Destructor::PropertyType { .. }
            | Destructor::ElementType { .. }
            | Destructor::OptionalIndexedAccessNonMaybeType { .. }
            | Destructor::OptionalIndexedAccessResultType { .. }
            | Destructor::ValuesType
                if let Some(object) = self.structure_of(cx, type_)?
                    && let Some(result) = match self.evaluate(cx, &object, defer_use_t)? {
                        Some(result) => Some(result),
                        None => self.declared_property(cx, &object, d)?,
                    } =>
            {
                self.walk(cx, &result, u)
            }
            // Against a type without markers, only a reversal could say something about the
            // markers in an indexed access or a `Values`. The flow-based solve has none.
            Destructor::PropertyType { .. }
            | Destructor::ElementType { .. }
            | Destructor::OptionalIndexedAccessNonMaybeType { .. }
            | Destructor::OptionalIndexedAccessResultType { .. }
            | Destructor::ValuesType
                if !self.mentions(cx, u) =>
            {
                Ok(())
            }
            // The config of a component with only a rest parameter is that parameter's type, also
            // against a type with markers (the config of another component).
            Destructor::ReactCheckComponentConfig { props } if props.is_empty() => {
                self.walk(cx, type_, u)
            }
            // A destructor of a conditional type over a bare marker that takes no branch for every
            // solution, such as `ComponentProps<T>['props']`, says nothing, as that conditional
            // type below.
            _ if self.undecided_check_marker(cx, type_).is_some() => Ok(()),
            // Other destructors of markers, such as a mapped type: the destructor evaluated with
            // the markers rigid, if that decides it. Otherwise it is stuck on a marker, and says
            // nothing about it.
            _ => match self.evaluate(cx, type_, defer_use_t)? {
                Some(result) => self.walk(cx, &result, u),
                None => self.give_up(cx, "destructor", l, u),
            },
        }
    }

    /// The bare marker that is the check type of the conditional type `t`, or of the one that `t`
    /// applies through at most `MAX_DEPTH` aliases, when its extends type is not `mixed` or `any`.
    /// A bare marker is rigid with the bound `mixed`, so such a conditional type takes no branch
    /// for every solution.
    /// The bare markers whose lower bounds a destructor of `type_` waits for in the flow-based
    /// solve: `type_` itself, or the marker of a conditional type it stands for, and the keys a
    /// mapped type selects, which are concretized when it is evaluated.
    fn waited_markers<'cx>(
        &self,
        cx: &mut Context<'cx>,
        type_: &Type,
        d: &Destructor,
    ) -> Option<Vec<SubstName>> {
        let keys = match d {
            Destructor::MappedType(
                deref!(DestructorMappedTypeData {
                    homomorphic: MappedTypeHomomorphicFlag::SemiHomomorphic(keys),
                    ..
                }),
            ) => self.marker_of(keys),
            _ => None,
        };
        let names: Vec<SubstName> = self
            .marker_of(type_)
            .or_else(|| self.undecided_check_marker(cx, type_))
            .into_iter()
            .chain(keys)
            .collect();
        if names.is_empty() { None } else { Some(names) }
    }

    fn undecided_check_marker<'cx>(&self, cx: &mut Context<'cx>, t: &Type) -> Option<SubstName> {
        let mut t = self.resolve(cx, t);
        for _ in 0..=MAX_DEPTH {
            if !matches!(t.deref(), TypeInner::TypeAppT(_)) {
                break;
            }
            let body = self.expand_typeapp(cx, &t)?;
            t = self.resolve(cx, &body);
        }
        let TypeInner::EvalT {
            type_: check,
            defer_use_t,
            ..
        } = t.deref()
        else {
            return None;
        };
        let Destructor::ConditionalType(c) = defer_use_t.2.deref() else {
            return None;
        };
        if is_mixed_or_any(&self.resolve(cx, &c.extends_t)) {
            return None;
        }
        self.marker_of(&self.resolve(cx, check))
    }

    /// The branch a conditional type takes, if it is known. First with the markers rigid, as for
    /// a type parameter in a signature: a branch taken for every solution. Then with the solution
    /// so far (or, on the second pass, the default) in place of the markers of the check type.
    /// `None` if neither decides, or a marker of the check type has no solution yet.
    fn eval_conditional<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        t: &Type,
        with_solution: bool,
    ) -> Result<Option<Type>, FlowJsException> {
        let TypeInner::EvalT {
            type_: check,
            defer_use_t,
            ..
        } = t.deref()
        else {
            return Ok(None);
        };
        let rigid_undecided = self.undecided_check_marker(cx, t).is_some();
        if !rigid_undecided && let Some(branch) = self.evaluate(cx, check, defer_use_t)? {
            return Ok(Some(branch));
        }
        if let Destructor::ConditionalType(c) = defer_use_t.2.deref()
            && let Some(branch) = self.infer_conditional(cx, check, c)?
        {
            return Ok(Some(branch));
        }
        if !with_solution {
            return Ok(None);
        }
        let names: Vec<SubstName> = type_subst::free_var_finder(cx, None, check)
            .iter()
            .filter(|n| self.vars.contains_key(*n))
            .duped()
            .collect();
        if names.is_empty() {
            return Ok(None);
        }
        let reason = type_util::reason_of_t(check).dupe();
        let mut fixed = FlowOrdMap::new();
        for name in names {
            // A default stands in for a marker without evidence only on the second pass, once the
            // later arguments have given theirs.
            let solution = match self.solution_so_far(cx, &name, &reason)? {
                Some(solution) => solution,
                None if !self.second_pass => return Ok(None),
                None => self.current_solution(cx, &name, &reason)?,
            };
            if is_placeholder(&solution) {
                return Ok(None);
            }
            fixed.insert(name, solution);
        }
        let check = subst(cx, &fixed, check);
        self.evaluate(cx, &check, defer_use_t)
    }

    /// The `infer` types of a conditional type whose check type has markers inside, as
    /// `ComponentProps<Dialog<T>>`: the check type walked against the extends
    /// type, with fresh markers for the `infer` types, gives each of them a type (its exact bound,
    /// else the union of its lower bounds, else its first upper bound). If each has one, and the
    /// check type fits the extends type with the markers taking any type, the result is the true
    /// branch with those types. What the walk records about the other markers on the way is
    /// dropped.
    fn infer_conditional<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        check: &Type,
        c: &DestructorConditionalTypeData,
    ) -> Result<Option<Type>, FlowJsException> {
        if c.infer_tparams.is_empty()
            || self.marker_through_identity(cx, check).is_some()
            || !self.mentions(cx, check)
        {
            return Ok(None);
        }
        let c = &type_subst::rename_infer_tparams_apart(cx, check, c);
        let snapshot = self.snapshot();
        let mut map = FlowOrdMap::new();
        let mut names = Vec::new();
        for tparam in c.infer_tparams.iter() {
            let (name, marker) = mk_marker(cx, tparam);
            self.vars.insert(name.dupe(), Bounds::default());
            map.insert(tparam.name.dupe(), marker);
            names.push((tparam.name.dupe(), name));
        }
        let extends = subst(cx, &map, &c.extends_t);
        let walked = self.walk(cx, check, &extends);
        let reason = type_util::reason_of_t(check).dupe();
        let solutions: Option<FlowOrdMap<SubstName, Type>> = names
            .iter()
            .map(|(tparam, name)| {
                let bounds = &self.vars[name];
                let t = (bounds.exact.first().map(Dupe::dupe))
                    .or_else(|| {
                        (!bounds.lower.is_empty()).then(|| {
                            let lower = types(&bounds.lower).duped().collect();
                            type_util::union_of_ts(reason.dupe(), lower, None)
                        })
                    })
                    .or_else(|| types(&bounds.upper).next().map(Dupe::dupe));
                t.map(|t| (tparam.dupe(), t))
            })
            .collect();
        let fits = match (&walked, &solutions) {
            (Ok(()), Some(_)) => self.fits_open(cx, check, &extends),
            _ => Ok(false),
        };
        self.restore(snapshot);
        walked?;
        let (Some(solutions), true) = (solutions, fits?) else {
            return Ok(None);
        };
        let (t, _) = branches(cx, check, c);
        Ok(Some(subst(cx, &solutions, &t)))
    }

    /// A single destructor step evaluated inside a singleton speculation, without errors or flows
    /// that outlive it. `None` if evaluation fails or hits a limit.
    fn eval_speculated<'cx>(
        &self,
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        use_op: &UseOp,
        reason: &Reason,
        type_: &Type,
        d: &Destructor,
        id: &eval::Id,
    ) -> Result<Option<Type>, FlowJsException> {
        let errors = cx.errors();
        let mut evaluated = None;
        let result = run_keeping_clean_flows(cx, env, self.preserve, |cx| {
            speculation_kit::try_singleton_custom_throw_on_failure(
                cx,
                env,
                Box::new(|cx, env| {
                    evaluated = Some(FlowJs::mk_type_destructor_with_env(
                        cx,
                        env,
                        trace,
                        use_op.dupe(),
                        reason,
                        type_,
                        d,
                        id.dupe(),
                    )?);
                    Ok(())
                }),
            )
        });
        cx.reset_errors(errors);
        match (instantiation_solver::sandboxed(result)?, evaluated) {
            (Some(()), Some(result)) => Ok(Some(result)),
            _ => Ok(None),
        }
    }

    /// `t` resolved, following chained `EvalT`s and descending into `UnionT` members (which may
    /// nest). `None` if any destructor step fails under speculation, hits a cycle, or exceeds the
    /// recursion limit.
    fn resolve_and_eval_members<'cx>(
        &self,
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        t: &Type,
        mut trace: DepthTrace,
        union_depth: u32,
        steps: &mut u32,
    ) -> Result<Option<Type>, FlowJsException> {
        let mut t = self.resolve(cx, t);
        let mut cur_env: Option<FlowJsEnv> = None;
        let mut stepped = false;
        while let TypeInner::EvalT {
            type_,
            defer_use_t,
            id,
        } = t.deref()
        {
            if union_depth > 0 || stepped {
                trace = DepthTrace::rec_trace(trace);
            }
            if *steps >= cx.recursion_limit() as u32 {
                return Ok(None);
            }
            let Some(next_env) = cur_env.as_ref().unwrap_or(env).push_eval_unless_loop(id) else {
                return Ok(None);
            };
            *steps += 1;
            stepped = true;
            let TypeDestructorTInner(use_op, reason, d) = defer_use_t.deref();
            let Some(evaluated) =
                self.eval_speculated(cx, &next_env, trace, use_op, reason, type_, d, id)?
            else {
                return Ok(None);
            };
            cur_env = Some(next_env);
            t = self.resolve(cx, &evaluated);
        }
        let TypeInner::UnionT(reason, rep) = t.deref() else {
            return Ok(Some(t));
        };
        if union_depth >= MAX_DEPTH || *steps >= cx.recursion_limit() as u32 {
            return Ok(Some(t));
        }
        *steps += 1;
        let active_env = cur_env.as_ref().unwrap_or(env);
        let members: Vec<Type> = rep.members_iter().duped().collect();
        let mut resolved = Vec::with_capacity(members.len());
        for m in &members {
            let member =
                self.resolve_and_eval_members(cx, active_env, m, trace, union_depth + 1, steps)?;
            let Some(member) = member else {
                return Ok(None);
            };
            resolved.push(member);
        }
        if members
            .iter()
            .zip(&resolved)
            .all(|(m, r)| addr(m) == addr(r))
        {
            return Ok(Some(t));
        }
        Ok(Some(type_util::union_of_ts(reason.dupe(), resolved, None)))
    }

    fn is_stuck_eval_result(&self, result: &Type) -> bool {
        match result.deref() {
            TypeInner::OpenT(_) | TypeInner::EvalT { .. } => true,
            TypeInner::NominalT { nominal_type, .. } => {
                matches!(nominal_type.nominal_id, nominal::Id::StuckEval(_))
            }
            // A generic standing for a type built from markers, like the config of
            // `component(...P)`, which the walk can't take apart.
            TypeInner::GenericT(deref!(GenericTData { name, .. })) => match name.deref() {
                flow_common::subst_name::SubstNameInner::Synthetic { ts, .. } => {
                    ts.iter().any(|t| self.vars.contains_key(t))
                }
                _ => false,
            },
            _ => is_placeholder(result),
        }
    }

    /// Whether a mapped-type result synthesized an indexer over an unsolved marker or a stuck
    /// conditional key (e.g. `Pick<Base<T>, K>` or `Omit<Base<T>, K>` when `K` is an unsolved
    /// marker). Walking into such a synthetic indexer would add bogus bounds to `K`.
    fn has_stuck_indexer_key<'cx>(&self, cx: &mut Context<'cx>, t: &Type) -> bool {
        fn is_stuck_key<'cx>(walker: &Walker<'_>, cx: &mut Context<'cx>, k: &Type) -> bool {
            let k = walker.resolve(cx, k);
            if walker.marker_of(&k).is_some() {
                return true;
            }
            match k.deref() {
                TypeInner::NominalT { nominal_type, .. } => {
                    matches!(nominal_type.nominal_id, nominal::Id::StuckEval(_))
                }
                TypeInner::UnionT(_, rep) => {
                    rep.members_iter().any(|m| is_stuck_key(walker, cx, m))
                }
                _ => false,
            }
        }
        let dicts: &[DictType] = match t.deref() {
            TypeInner::DefT(_, d) => match d.deref() {
                DefTInner::InstanceT(i) => &i.inst.inst_dicts,
                DefTInner::ObjT(o) => obj_type::get_dicts(&o.flags.obj_kind),
                _ => return false,
            },
            _ => return false,
        };
        dicts.iter().any(|d| is_stuck_key(self, cx, &d.key))
    }

    /// Evaluates an `EvalT` supertype inside `ancestors`, preserving its existing `eval::Id` and
    /// threading `self.trace`. Marker-free destructors check `cx.get_evaluated` and fall back to
    /// `eval_sandboxed_chain` (so unrelated errors don't discard valid inherited members); destructors
    /// with markers defer when `waited_markers` or a synthetic stuck indexer key is present.
    fn evaluate_super_eval_t<'cx>(
        &self,
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        evalt: &Type,
    ) -> Result<Option<Type>, FlowJsException> {
        let TypeInner::EvalT {
            type_,
            defer_use_t,
            id,
        } = evalt.deref()
        else {
            return Ok(None);
        };
        if !self.mentions(cx, evalt) {
            if env.push_eval_unless_loop(id).is_some()
                && let Some(cached) = cx.get_evaluated(id)
            {
                let resolved = self.resolve(cx, &cached);
                if !self.is_stuck_eval_result(&resolved) {
                    return Ok(Some(resolved));
                }
            }
            let Some(result) = self.eval_sandboxed_chain_with_env(cx, env, evalt, false)? else {
                return Ok(None);
            };
            let result = self.resolve(cx, &result);
            return Ok((!self.is_stuck_eval_result(&result)).then_some(result));
        }
        if self.waited_markers(cx, type_, &defer_use_t.2).is_some() {
            return Ok(None);
        }
        let mut steps = 0;
        let trace = DepthTrace::rec_trace(self.trace.unwrap_or_else(DepthTrace::dummy_trace));
        let Some(result) = self.resolve_and_eval_members(cx, env, evalt, trace, 0, &mut steps)?
        else {
            return Ok(None);
        };
        if self.is_stuck_eval_result(&result) || self.has_stuck_indexer_key(cx, &result) {
            return Ok(None);
        }
        Ok(Some(result))
    }

    /// Evaluates the destructor `d` on `check`, without errors or flows that outlive it, following
    /// chained destructors returned by evaluation (including inside unions). `None` if the result
    /// is not known: a tvar or a destructor, a placeholder, or a conditional type kept abstract.
    /// The evaluation runs in a speculation, so one that fails, such as `T['k']` with the marker
    /// `T` rigid, has no result either.
    fn evaluate<'cx>(
        &self,
        cx: &mut Context<'cx>,
        check: &Type,
        d: &TypeDestructorT,
    ) -> Result<Option<Type>, FlowJsException> {
        let evalt = flow_cache::eval::id(cx, check.dupe(), d.dupe());
        if !matches!(evalt.deref(), TypeInner::EvalT { .. }) {
            return Ok(None);
        }
        let mut steps = 0;
        let trace = DepthTrace::rec_trace(self.trace.unwrap_or_else(DepthTrace::dummy_trace));
        // A spread of a union makes a union of type variables, which stand for its members.
        let Some(result) =
            self.resolve_and_eval_members(cx, self.env, &evalt, trace, 0, &mut steps)?
        else {
            return Ok(None);
        };
        Ok((!self.is_stuck_eval_result(&result)).then_some(result))
    }

    /// `any` flowing to (or from) a type that mentions markers gives each of them `any` as a bound
    /// on the side its position says. As in the flow-based solve, `any` flowing into a union goes
    /// to its first member only, which the speculative match takes, as `any` fits it; and it goes
    /// through the body of an alias, but not again into an application of the same alias to the
    /// same type arguments in it, where that flow meets itself and stops.
    fn propagate_any<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        any: &Type,
        other: &Type,
        any_is_lower: bool,
    ) {
        struct Collector<'a, 'e> {
            walker: &'a mut Walker<'e>,
            any_is_lower: bool,
            /// The aliases whose bodies are being visited, and how many more bodies may be.
            expanding: Vec<usize>,
            budget: usize,
            found: BTreeSet<(SubstName, Polarity)>,
        }
        impl TypeVisitor<()> for Collector<'_, '_> {
            fn type_<'cx>(&mut self, cx: &mut Context<'cx>, pole: Polarity, _acc: (), t: &Type) {
                // A part without markers has none to give `any` to.
                if !self.walker.mentions(cx, t) {
                    return;
                }
                match t.deref() {
                    TypeInner::GenericT(deref!(GenericTData { name, .. }))
                        if self.walker.vars.contains_key(name) =>
                    {
                        self.found.insert((name.dupe(), pole));
                    }
                    TypeInner::UnionT(_, rep) => {
                        // The polarity at which `any` flows into the union, and the one at which
                        // a member flows to `any`.
                        let (into, out) = if self.any_is_lower {
                            (pole, Polarity::Negative)
                        } else {
                            (Polarity::inv(pole), Polarity::Positive)
                        };
                        for (i, m) in rep.members_iter().enumerate() {
                            match (into, i) {
                                (Polarity::Negative, _) | (_, 0) => self.type_(cx, pole, (), m),
                                (Polarity::Neutral, _) => self.type_(cx, out, (), m),
                                (Polarity::Positive, _) => {}
                            }
                        }
                    }
                    TypeInner::TypeAppT(a) if self.walker.is_alias(cx, &a.type_) => {
                        // A recursive alias is visited once on each path, and only so many alias
                        // bodies are in all, as their applications can grow without end.
                        let key = addr(&self.walker.resolve(cx, &a.type_));
                        if self.expanding.contains(&key) || self.budget == 0 {
                            return;
                        }
                        match self.walker.expand_typeapp(cx, t) {
                            Some(body) => {
                                self.budget -= 1;
                                self.expanding.push(key);
                                self.type_(cx, pole, (), &body);
                                self.expanding.pop();
                            }
                            None => type_visitor::type_default(self, cx, pole, (), t),
                        }
                    }
                    // The type arguments of a class or interface, at the variance of its type
                    // parameters, as subtyping relates `any` to them.
                    TypeInner::TypeAppT(a)
                        if let Some(polarities) =
                            self.walker.same_typeapp(cx, &a.type_, &a.type_) =>
                    {
                        for (targ, p) in a.targs.iter().zip(polarities) {
                            self.type_(cx, Polarity::mult(pole, p), (), targ);
                        }
                    }
                    _ => type_visitor::type_default(self, cx, pole, (), t),
                }
            }
        }
        let mut collector = Collector {
            walker: self,
            any_is_lower,
            expanding: Vec::new(),
            budget: 64,
            found: BTreeSet::new(),
        };
        collector.type_(cx, Polarity::Positive, (), other);
        let found = collector.found;
        for (name, pole) in found {
            let pole = if any_is_lower {
                pole
            } else {
                Polarity::inv(pole)
            };
            match pole {
                Polarity::Positive => self.add_lower(cx, &name, any),
                Polarity::Negative => self.add_upper(cx, &name, any),
                Polarity::Neutral => {
                    self.add_lower(cx, &name, any);
                    self.add_upper(cx, &name, any);
                }
            }
        }
    }

    /// `t` with the markers that have evidence replaced by their solution so far.
    fn with_evidence<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        t: &Type,
        reason: &Reason,
    ) -> Result<Type, FlowJsException> {
        let names: Vec<SubstName> = self
            .markers_in(cx, t)
            .into_iter()
            .filter(|name| {
                let bounds = &self.vars[name];
                !(bounds.lower.is_empty() && bounds.exact.is_empty())
            })
            .collect();
        if names.is_empty() {
            return Ok(t.dupe());
        }
        let mut map = FlowOrdMap::new();
        for name in names {
            let solution = self.current_solution(cx, &name, reason)?;
            map.insert(name, solution);
        }
        Ok(subst(cx, &map, t))
    }

    /// What a marker stands for so far, for instantiating a generic value against it: the union
    /// of its lower bounds, otherwise its first upper bound (of the highest priority, but `Soft`),
    /// otherwise its default or a placeholder.
    fn current_solution<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        name: &SubstName,
        reason: &Reason,
    ) -> Result<Type, FlowJsException> {
        Ok(match self.solution_so_far(cx, name, reason)? {
            Some(t) => t,
            None => match self.defaults.get(name) {
                Some(default) => default.dupe(),
                None => placeholder_t::why(reason.dupe(), mixed_t::why(reason.dupe())),
            },
        })
    }

    fn ensure_key_markers<'cx>(&mut self, cx: &mut Context<'cx>) -> &BTreeSet<SubstName> {
        if self.key_markers.is_none() {
            let mut keys = BTreeSet::new();
            for t in &self.key_marker_sources {
                key_markers(cx, t, &mut keys);
            }
            self.key_markers = Some(keys);
        }
        self.key_markers
            .as_ref()
            .expect("key_markers initialized above")
    }

    /// What the evidence of a marker says it stands for so far, if anything.
    fn solution_so_far<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        name: &SubstName,
        reason: &Reason,
    ) -> Result<Option<Type>, FlowJsException> {
        let bounds = &self.vars[name];
        let lower = best(&bounds.lower);
        let upper = best(&bounds.upper);
        if let Some(t) = bounds.exact.first() {
            Ok(Some(t.dupe()))
        } else if !lower.is_empty() {
            let t = type_util::union_of_ts(reason.dupe(), lower, None);
            if !has_inferred_literal(cx, &t) {
                return Ok(Some(
                    generalize_singletons(cx, self.env, &self.call_loc, false, t).0,
                ));
            }
            if self.ensure_key_markers(cx).contains(name) {
                let (t, _) = natural_inference::convert_implicit_instantiation_literal_type(
                    cx,
                    |_, _| natural_inference::SingletonAction::KeepAsChecked,
                    true,
                    t,
                );
                return Ok(Some(t));
            }
            if let Some(bound) = self.bounds.get(name).map(Dupe::dupe)
                && !self.mentions(cx, &bound)
                && keeps_literals(cx, &bound)
            {
                let members = match self.concretize(cx, &t)? {
                    members if members.len() > 1 => members,
                    _ => vec![t.dupe()],
                };
                let mut local_checks = ALocSet::new();
                for l in members {
                    let key = (addr(&l), addr(&bound));
                    if let Some((_, _, cached)) = self.solution_bound_checks.get(&key) {
                        local_checks.extend(cached.iter().duped());
                    } else {
                        let local_env = self.env.with_fresh_primitive_literal_checks();
                        let errors = cx.errors();
                        let deferred = local_env.deferred_error_count();
                        let level = cx.constraint_cache().level_count();
                        cx.constraint_cache_mut().push_level();
                        let flowed =
                            FlowJs::flow_t_with_env(cx, &local_env, unknown_use(), &l, &bound);
                        cx.constraint_cache_mut().truncate_to(level);
                        cx.reset_errors(errors);
                        local_env.truncate_deferred_errors(deferred);
                        instantiation_solver::sandboxed(flowed)?;
                        let checked = local_env.take_primitive_literal_checks();
                        local_checks.extend(checked.iter().duped());
                        self.solution_bound_checks
                            .insert(key, (l, bound.dupe(), checked));
                    }
                }
                if !local_checks.is_empty() {
                    let local_env = self.env.fork_primitive_literal_checks();
                    local_env.record_primitive_literal_checks(&local_checks);
                    return Ok(Some(
                        generalize_singletons(cx, &local_env, &self.call_loc, false, t).0,
                    ));
                }
            }
            Ok(Some(
                generalize_singletons(cx, self.env, &self.call_loc, false, t).0,
            ))
        } else {
            Ok(upper.into_iter().next())
        }
    }

    /// A generic value `l` flowing to `u`: instantiate it against `u` with the solution so far in
    /// place of the markers, then walk its instance against `u`.
    fn walk_generic_value<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        l: &Type,
        p: &PolyTData,
        u: &Type,
    ) -> Result<(), FlowJsException> {
        let reason = type_util::reason_of_t(u).dupe();
        let names: Vec<SubstName> = self.vars.keys().duped().collect();
        let mut fixed = FlowOrdMap::new();
        for name in names {
            let t = self.current_solution(cx, &name, &reason)?;
            fixed.insert(name, t);
        }
        let u_fixed = subst(cx, &fixed, u);
        // When collecting all bounds, the flows check the generic value against `u` as subtyping
        // does.
        if self.collect_all_bounds {
            let targs = super::kit::polymorphic_lower_targs(
                cx, self.env, self.trace, l, &p.tparams, &u_fixed,
            )?;
            let theta = (p.tparams.iter())
                .map(|tparam| tparam.name.dupe())
                .zip(targs)
                .collect();
            let instance = subst(cx, &theta, &p.t_out);
            return self.walk(cx, &instance, u);
        }

        let mut markers = FlowOrdMap::new();
        let mut inner_names = Vec::new();
        for tparam in p.tparams.iter() {
            let (name, marker) = mk_marker(cx, tparam);
            markers.insert(tparam.name.dupe(), marker);
            inner_names.push(name);
        }
        let body = subst_markers(cx, &markers, &p.t_out);
        let mut inner = Walker::new(
            self.env,
            self.trace,
            self.preserve,
            self.call_loc.dupe(),
            inner_names.iter().duped(),
        );
        // The inner walk is part of this one: it shares its depth and nesting limits.
        inner.depth = self.depth;
        inner.nesting = self.nesting.clone();
        inner.steps = self.steps;
        inner.walk(cx, &body, &u_fixed)?;
        inner.walk_deferred(cx)?;
        self.steps = inner.steps;

        let mut theta = FlowOrdMap::new();
        let mut fallback = false;
        for (tparam, name) in p.tparams.iter().zip(inner_names.iter()) {
            let bounds = &inner.vars[name];
            let t = if let Some(t) = bounds.exact.first() {
                t.dupe()
            } else if !bounds.lower.is_empty() {
                let lower = types(&bounds.lower).duped().collect();
                let t = type_util::union_of_ts(tparam.reason.dupe(), lower, None);
                generalize_singletons(cx, inner.env, &self.call_loc, false, t).0
            } else if let Some(u) = types(&bounds.upper).next() {
                u.dupe()
            } else {
                fallback = true;
                // A default or bound may mention the type parameters before it.
                subst(cx, &theta, tparam.default.as_ref().unwrap_or(&tparam.bound))
            };
            theta.insert(tparam.name.dupe(), t);
        }
        let instance = subst(cx, &theta, &p.t_out);
        // A type parameter without evidence stands for the fresh type variable the flow-based
        // solve instantiates it with, which the markers are unified with, so it decides none.
        // Function statics do not depend on the function's own type parameters, so when `statics`
        // is untouched by the substitution, walk them without softening exact bounds.
        if fallback {
            let orig = self.resolve(cx, &p.t_out);
            let inst = self.resolve(cx, &instance);
            if let TypeInner::DefT(_, orig_d) = orig.deref()
                && let DefTInner::FunT(orig_statics, _) = orig_d.deref()
                && let TypeInner::DefT(_, inst_d) = inst.deref()
                && let DefTInner::FunT(inst_statics, inst_lf) = inst_d.deref()
                && orig_statics.ptr_eq(inst_statics)
                && let TypeInner::DefT(_, ud) = u.deref()
                && matches!(ud.deref(), DefTInner::ObjT(_) | DefTInner::InstanceT(_))
            {
                return self.walk_fun_to_obj_or_inst(cx, &inst, inst_statics, inst_lf, ud, true);
            }
        }
        let soft = self.soft_exact;
        self.soft_exact = soft || fallback;
        let result = self.walk(cx, &instance, u);
        self.soft_exact = soft;
        result
    }

    /// Walks a function against an object or interface type: its call signature (if any), and
    /// its static properties directly in the enclosing `walk_pair` frame (mirroring
    /// `subtyping_kit`'s `FunT ~> ObjT` / `FunT ~> InstanceT` without opening a nested frame that
    /// would re-reach call-signature markers or reset `own_reach`).
    fn walk_fun_to_obj_or_inst<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        l: &Type,
        statics: &Type,
        lf: &FunType,
        ud: &DefTInner,
        soft_call: bool,
    ) -> Result<(), FlowJsException> {
        let call = match ud {
            DefTInner::ObjT(uo) => uo.call_t,
            DefTInner::InstanceT(ui) => self.ancestors(cx, ui)?.iter().find_map(Ancestor::call_t),
            _ => None,
        };
        if let Some(id) = call {
            let call = cx.find_call(id);
            let soft = self.soft_exact;
            self.soft_exact = soft || soft_call;
            let res = self.walk(cx, l, &call);
            self.soft_exact = soft;
            res?;
        }
        let allowed = match ud {
            DefTInner::ObjT(uo) => {
                !matches!(uo.flags.obj_kind, ObjKind::Indexed(_))
                    && (!matches!(uo.flags.obj_kind, ObjKind::Exact)
                        || lf
                            .strictness_kind
                            .join(uo.strictness_kind)
                            .is_typescript_loose())
            }
            DefTInner::InstanceT(ui) => {
                matches!(ui.inst.inst_kind, InstanceKind::InterfaceKind { .. })
            }
            _ => false,
        };
        if !allowed {
            return Ok(());
        }
        let statics = self.resolve(cx, statics);
        let (mut lp, ld, proto_t, is_literal) = match statics.deref() {
            TypeInner::DefT(_, d) => match d.deref() {
                DefTInner::ObjT(lo) => (
                    cx.find_props(lo.props_tmap.dupe()),
                    obj_type::get_dicts(&lo.flags.obj_kind).to_vec(),
                    lo.proto_t.dupe(),
                    lo.literal.is_literal(),
                ),
                DefTInner::MixedT(_, _) => (
                    properties::PropertiesMap::new(),
                    Vec::new(),
                    Type::new(TypeInner::FunProtoT(type_util::reason_of_t(l).dupe())),
                    false,
                ),
                _ => return Ok(()),
            },
            // `any` statics (`dummy_static`); `quick_error_fun_as_obj` treats them as having
            // no own properties, so walk an empty property map with `FunProtoT` rather than
            // propagating `any` or skipping property accounting.
            TypeInner::AnyT(..) | TypeInner::PlaceholderT(_) => (
                properties::PropertiesMap::new(),
                Vec::new(),
                Type::new(TypeInner::FunProtoT(type_util::reason_of_t(l).dupe())),
                false,
            ),
            _ => return Ok(()),
        };
        match ud {
            DefTInner::ObjT(uo) => {
                let up = cx.find_props(uo.props_tmap.dupe());
                let ud = obj_type::get_dicts(&uo.flags.obj_kind).to_vec();
                let inherited = if ld.is_empty() {
                    self.fill_proto_props(cx, &proto_t, &up, &mut lp, false)?
                } else {
                    Vec::new()
                };
                self.walk_props(
                    cx,
                    &lp,
                    &ld,
                    &up,
                    &ud,
                    LowerPropsMeta {
                        is_object: true,
                        is_literal,
                        inline_literal: false,
                        inherited: &inherited,
                    },
                )
            }
            DefTInner::InstanceT(ui) => {
                let key = Nesting::Classes(None, Some(ui.inst.class_id.dupe()));
                let depths = (0, self.inst_depth(cx, ui, 0));
                let ui = ui.dupe();
                self.nested(cx, key, depths, move |this, cx| {
                    let ancestors = this.ancestors(cx, &ui)?;
                    let up = this.props_of_ancestors(cx, &ancestors);
                    let ud = this.dicts_of_ancestors(cx, &ancestors);
                    let inherited = if ld.is_empty() {
                        this.fill_proto_props(cx, &proto_t, &up, &mut lp, false)?
                    } else {
                        Vec::new()
                    };
                    this.walk_props(
                        cx,
                        &lp,
                        &ld,
                        &up,
                        &ud,
                        LowerPropsMeta {
                            is_object: true,
                            is_literal,
                            inline_literal: false,
                            inherited: &inherited,
                        },
                    )
                })
            }
            _ => Ok(()),
        }
    }
}

/// The branches of a conditional type over `check`. In a distributive one, the branches name
/// each member of the check type by the type parameter it distributes over; for inference, that
/// is the check type itself.
fn branches<'cx>(
    cx: &mut Context<'cx>,
    check: &Type,
    c: &DestructorConditionalTypeData,
) -> (Type, Type) {
    match &c.distributive_tparam_name {
        Some(name) => {
            let map: FlowOrdMap<SubstName, Type> =
                [(name.dupe(), check.dupe())].into_iter().collect();
            (subst(cx, &map, &c.true_t), subst(cx, &map, &c.false_t))
        }
        None => (c.true_t.dupe(), c.false_t.dupe()),
    }
}

/// The markers that `t` uses as the index of an indexed access, including through the type
/// arguments of an alias that uses its parameter so.
fn key_markers<'cx>(cx: &mut Context<'cx>, t: &Type, out: &mut BTreeSet<SubstName>) {
    key_markers_seen(cx, t, out, &mut BTreeSet::new());
}

fn key_markers_seen<'cx>(
    cx: &mut Context<'cx>,
    t: &Type,
    out: &mut BTreeSet<SubstName>,
    seen: &mut BTreeSet<poly::Id>,
) {
    struct Visitor<'o> {
        out: &'o mut BTreeSet<SubstName>,
        seen: &'o mut BTreeSet<poly::Id>,
    }
    fn marker(t: &Type) -> Option<SubstName> {
        match t.deref() {
            TypeInner::GenericT(deref!(GenericTData { name, .. })) => Some(name.dupe()),
            _ => None,
        }
    }
    impl TypeVisitor<()> for Visitor<'_> {
        fn type_<'cx>(&mut self, cx: &mut Context<'cx>, pole: Polarity, _acc: (), t: &Type) {
            match t.deref() {
                // The type parameters of a generic value hide those of the same name outside it.
                TypeInner::DefT(_, d) if let DefTInner::PolyT(p) = d.deref() => {
                    let mut inner = BTreeSet::new();
                    Visitor {
                        out: &mut inner,
                        seen: self.seen,
                    }
                    .type_(cx, pole, (), &p.t_out);
                    for tparam in p.tparams.iter() {
                        inner.remove(&tparam.name);
                    }
                    self.out.extend(inner);
                    return;
                }
                TypeInner::EvalT { defer_use_t, .. } => match defer_use_t.2.deref() {
                    Destructor::ElementType { index_type } => self.out.extend(marker(index_type)),
                    Destructor::OptionalIndexedAccessNonMaybeType {
                        index: OptionalIndexedAccessIndex::OptionalIndexedAccessTypeIndex(index),
                    } => self.out.extend(marker(index)),
                    _ => {}
                },
                TypeInner::TypeAppT(a) => {
                    let resolved = cx.find_resolved(&a.type_);
                    if let TypeInner::DefT(_, d) = resolved.deref()
                        && let DefTInner::PolyT(p) = d.deref()
                        && self.seen.insert(p.id.dupe())
                    {
                        let mut inner = BTreeSet::new();
                        key_markers_seen(cx, &p.t_out, &mut inner, self.seen);
                        for (tparam, targ) in p.tparams.iter().zip(a.targs.iter()) {
                            if inner.contains(&tparam.name) {
                                self.out.extend(marker(targ));
                            }
                        }
                    }
                }
                _ => {}
            }
            type_visitor::type_default(self, cx, pole, (), t)
        }
    }
    Visitor { out, seen }.type_(cx, Polarity::Positive, (), t);
}

/// The element type of the rest element of a tuple, or of an array literal with a tuple view, as
/// `T` in `[string, ...Array<T>]`.
fn tuple_rest(t: &Type) -> Option<Type> {
    let TypeInner::DefT(_, d) = t.deref() else {
        return None;
    };
    let DefTInner::ArrT(a) = d.deref() else {
        return None;
    };
    let rest = match a.deref() {
        ArrType::TupleAT(t) => t.rest.as_ref(),
        ArrType::ArrayAT(a) => a.tuple_view.as_ref().and_then(|view| view.rest.as_ref()),
        ArrType::ROArrayAT(_) => None,
    };
    rest.map(|e| e.t.dupe())
}

/// Splits `t` at a middle or trailing spread followed by `tail_len` trailing elements: returns
/// the mutable middle slice (starting at `offset` and ending `tail_len` elements before the end)
/// and those trailing element types, as TypeScript's `sliceTupleType` does.
fn arr_tail_split<'cx>(
    cx: &mut Context<'cx>,
    t: &Type,
    offset: usize,
    tail_len: usize,
) -> Option<(Type, Vec<Type>)> {
    use GenericTupleElement as G;
    if let TypeInner::NominalT { reason, .. } = t.deref()
        && let Some((items, strictness_kind, _)) = generic_tuple_elements(t)
    {
        let start_len = items
            .iter()
            .take_while(|(item, _)| matches!(item, G::Element { .. }))
            .count();
        let end_len = items
            .iter()
            .rev()
            .take_while(|(item, _)| matches!(item, G::Element { .. }))
            .count();
        if offset > start_len || tail_len > end_len {
            return None;
        }
        let split_at = items.len() - tail_len;
        let suffix: Vec<Type> = items[split_at..]
            .iter()
            .map(|(item, et)| match item {
                G::Element { optional, .. } => type_util::slot_value_t(et, *optional),
                _ => et.dupe(),
            })
            .collect();
        // Slicing a tuple produces a mutable tuple, as in TypeScript's `sliceTupleType`.
        let middle_items: Vec<(G, Type, Option<Reason>)> = items[offset..split_at]
            .iter()
            .map(|(item, et)| {
                let mutable_item = match item {
                    G::Element { name, optional, .. } => G::Element {
                        name: name.dupe(),
                        optional: *optional,
                        polarity: Polarity::Neutral,
                    },
                    G::Rest { .. } => G::Rest {
                        polarity: Polarity::Neutral,
                    },
                    G::Variadic { .. } => G::Variadic {
                        polarity: Polarity::Neutral,
                    },
                };
                (mutable_item, et.dupe(), None)
            })
            .collect();
        let middle = pack_spread_tuple_from_items(
            cx,
            &unknown_use(),
            reason,
            middle_items,
            None,
            strictness_kind,
            ArrLiteral::NonLiteral,
        );
        return Some((middle, suffix));
    }
    let TypeInner::DefT(_, d) = t.deref() else {
        return None;
    };
    let DefTInner::ArrT(a) = d.deref() else {
        return None;
    };
    let elements = match a.deref() {
        ArrType::TupleAT(tuple) if !tuple.inexact && tuple.rest.is_none() => &tuple.elements,
        ArrType::ArrayAT(arr)
            if let Some(view) = &arr.tuple_view
                && !view.inexact
                && view.rest.is_none() =>
        {
            &view.elements
        }
        _ => return None,
    };
    if offset + tail_len > elements.len() {
        return None;
    }
    let mid_len = elements.len() - offset - tail_len;
    let middle = arr_slice(t, offset, Some(mid_len))?;
    let suffix = elements[offset + mid_len..]
        .iter()
        .map(|e| type_util::slot_value_t(&e.t, e.optional))
        .collect();
    Some((middle, suffix))
}

fn tuple_elements(t: &Type) -> Option<Vec<Type>> {
    let TypeInner::DefT(_, d) = t.deref() else {
        return None;
    };
    let DefTInner::ArrT(a) = d.deref() else {
        return None;
    };
    let value = |e: &TupleElement| type_util::slot_value_t(&e.t, e.optional);
    match a.deref() {
        ArrType::TupleAT(t) => Some(t.elements.iter().map(value).collect()),
        ArrType::ArrayAT(a) => a
            .tuple_view
            .as_ref()
            .map(|view| view.elements.iter().map(value).collect()),
        ArrType::ROArrayAT(_) => None,
    }
}

/// An item of a tuple type with spreads.
enum TupleItem {
    Elem(Type),
    Spread(Type),
}

/// The items of the tuple that a spread tuple destructor makes of `spread`, in order, if the
/// tuple is exact.
fn spread_tuple_items(d: &DestructorSpreadTupleTypeData, spread: &Type) -> Option<Vec<TupleItem>> {
    if d.inexact {
        return None;
    }
    let mut items = d
        .resolved
        .iter()
        .map(|p| match p {
            ResolvedParam::ResolvedArg(deref!(ResolvedArgData(elem, _))) => Some(TupleItem::Elem(
                type_util::slot_value_t(&elem.t, elem.optional),
            )),
            ResolvedParam::ResolvedSpreadArg(deref!(ResolvedSpreadArgData(r, arr, _))) => {
                Some(TupleItem::Spread(Type::new(TypeInner::DefT(
                    r.dupe(),
                    DefT::new(DefTInner::ArrT(Rc::new(arr.clone()))),
                ))))
            }
            ResolvedParam::ResolvedAnySpreadArg(..)
            | ResolvedParam::ResolvedVariadicSpreadArg(..) => None,
        })
        .collect::<Option<Vec<_>>>()?;
    items.reverse();
    items.push(TupleItem::Spread(spread.dupe()));
    items.extend(d.unresolved.iter().map(|p| match p {
        UnresolvedParam::UnresolvedArg(deref!(UnresolvedArgData(elem, _))) => {
            TupleItem::Elem(type_util::slot_value_t(&elem.t, elem.optional))
        }
        UnresolvedParam::UnresolvedSpreadArg(spread) => TupleItem::Spread(spread.0.dupe()),
    }));
    Some(items)
}

/// The type of the `i`th element of an array type: an element of a tuple, or the element type.
fn arr_elem_at(t: &Type, i: usize) -> Option<Type> {
    if let Some(elements) = tuple_elements(t) {
        return elements.get(i).map(|t| t.dupe());
    }
    let TypeInner::DefT(_, d) = t.deref() else {
        return None;
    };
    let DefTInner::ArrT(a) = d.deref() else {
        return None;
    };
    match a.deref() {
        ArrType::ArrayAT(a) => Some(a.elem_t.dupe()),
        ArrType::ROArrayAT(a) => Some(a.elem_t.dupe()),
        ArrType::TupleAT(_) => None,
    }
}

/// The elements of an array type from `n` on (`len` of them, if given): a part of a tuple, or the
/// array itself. Not a literal, as `arr_rest` makes it, so pinning keeps its literal types.
fn arr_slice(t: &Type, n: usize, len: Option<usize>) -> Option<Type> {
    let TypeInner::DefT(r, d) = t.deref() else {
        return None;
    };
    let DefTInner::ArrT(a) = d.deref() else {
        return None;
    };
    let sliced = match a.deref() {
        ArrType::TupleAT(tuple) => {
            let elements: Vec<TupleElement> = tuple
                .elements
                .iter()
                .skip(n)
                .take(len.unwrap_or(usize::MAX))
                .cloned()
                .collect();
            let rest = if len.is_some() {
                None
            } else {
                tuple.rest.clone()
            };
            let required = elements.iter().filter(|e| !e.optional).count() as i32;
            let total = elements.len() as i32;
            let ts = elements
                .iter()
                .chain(rest.iter())
                .map(|e| type_util::slot_value_t(&e.t, e.optional))
                .collect();
            let elem_t = type_util::union_of_ts(r.dupe(), ts, None);
            match rest {
                // A tuple with only a rest element is an array, as `arr_rest` makes it.
                Some(_) if elements.is_empty() => ArrType::ArrayAT(Box::new(ArrayATData {
                    elem_t,
                    tuple_view: None,
                    react_dro: tuple.react_dro.clone(),
                    strictness_kind: tuple.strictness_kind,
                    literal: tuple.literal,
                    fresh: false,
                })),
                _ => ArrType::TupleAT(Box::new(TupleATData {
                    elem_t,
                    elements: elements.into(),
                    arity: (required, total),
                    rest,
                    ..(**tuple).clone()
                })),
            }
        }
        ArrType::ArrayAT(arr) => match &arr.tuple_view {
            Some(view) => {
                let ts = view
                    .elements
                    .iter()
                    .skip(n)
                    .take(len.unwrap_or(usize::MAX))
                    .map(|e| type_util::slot_value_t(&e.t, e.optional))
                    .collect();
                return Some(mk_tuple(r, ts, None, false));
            }
            None => a.deref().clone(),
        },
        ArrType::ROArrayAT(_) => a.deref().clone(),
    };
    Some(Type::new(TypeInner::DefT(
        r.dupe(),
        DefT::new(DefTInner::ArrT(Rc::new(
            sliced.with_literal(ArrLiteral::NonLiteral, false),
        ))),
    )))
}

/// Whether `t` contains a literal type that comes from a value rather than an annotation.
fn has_value_literal<'cx>(cx: &mut Context<'cx>, t: &Type) -> bool {
    find_value_literal(cx, t, false)
}

/// Whether `t` contains a literal type or a template literal type that comes from a value: a
/// literal that implicit instantiation may need to keep precise.
pub(super) fn has_inferred_literal<'cx>(cx: &mut Context<'cx>, t: &Type) -> bool {
    find_value_literal(cx, t, true)
}

/// Whether a flow to `t` can keep a literal of a lower bound precise, so that the solve searches
/// the lower bounds for literals only when an upper bound or the bound can use them. It errs toward
/// yes and forces no type: forcing one to tell would cost what skipping the search saves.
fn keeps_literals<'cx>(cx: &mut Context<'cx>, t: &Type) -> bool {
    #[derive(Default)]
    struct Visitor {
        found: bool,
        tvars: BTreeSet<u32>,
        seen: BTreeSet<usize>,
        incomplete: usize,
    }
    impl TypeVisitor<()> for Visitor {
        fn tvar<'cx>(&mut self, cx: &mut Context<'cx>, pole: Polarity, _: (), _: &Reason, id: u32) {
            if let Some(found) = cx.literal_cache_mut().keeping_tvars.get(&id).copied() {
                self.found |= found;
                return;
            }
            if !self.tvars.insert(id) {
                self.incomplete += 1;
                return;
            }
            let t = match cx.find_constraints(id as i32) {
                constraint::Constraints::Resolved(t) => t.dupe(),
                constraint::Constraints::FullyResolved(s) if let Some(t) = s.forced() => t,
                constraint::Constraints::FullyResolved(_) => {
                    self.found = true;
                    return;
                }
            };
            let before = self.incomplete;
            self.type_(cx, pole, (), &t);
            if self.found || self.incomplete == before {
                cx.literal_cache_mut().keeping_tvars.insert(id, self.found);
            }
        }

        fn type_<'cx>(&mut self, cx: &mut Context<'cx>, pole: Polarity, _: (), t: &Type) {
            if self.found {
                return;
            }
            if let Some((_, found)) = cx.literal_cache_mut().keeping_types.get(&addr(t)) {
                self.found |= *found;
                return;
            }
            if !self.seen.insert(addr(t)) {
                self.incomplete += 1;
                return;
            }
            let before = self.incomplete;
            match t.deref() {
                TypeInner::TemplateLiteralT { .. }
                | TypeInner::KeysT(..)
                | TypeInner::StringMappingT { .. } => self.found = true,
                TypeInner::DefT(_, d) if is_atomic(d) => {
                    self.found = matches!(
                        d.deref(),
                        DefTInner::SingletonStrT { .. }
                            | DefTInner::SingletonNumT { .. }
                            | DefTInner::SingletonBoolT { .. }
                            | DefTInner::SingletonBigIntT { .. }
                            | DefTInner::NumericStrKeyT(_)
                    )
                }
                TypeInner::DefT(_, d)
                    if let DefTInner::InstanceT(i) = d.deref()
                        && !matches!(i.inst.inst_kind, InstanceKind::InterfaceKind { .. }) =>
                {
                    for (_, _, targ, _) in i.inst.type_args.iter() {
                        self.type_(cx, pole, (), targ);
                    }
                }
                TypeInner::DefT(_, d)
                    if cx.no_array_tuple_view()
                        && let DefTInner::ArrT(arr) = d.deref()
                        && matches!(arr.deref(), ArrType::TupleAT(_)) =>
                {
                    self.found = true
                }
                TypeInner::NominalT { .. }
                    if cx.no_array_tuple_view() && generic_tuple_elements(t).is_some() =>
                {
                    self.found = true
                }
                TypeInner::EvalT { defer_use_t, .. }
                    if matches!(defer_use_t.2.deref(), Destructor::PropertyType { .. }) =>
                {
                    self.found = true
                }
                _ => type_visitor::type_default(self, cx, pole, (), t),
            }
            if self.found || self.incomplete == before {
                (cx.literal_cache_mut().keeping_types).insert(addr(t), (t.dupe(), self.found));
            }
        }
    }
    let mut visitor = Visitor::default();
    visitor.type_(cx, Polarity::Positive, (), t);
    visitor.found
}

/// The search for a literal of a value skips what only annotations define: the body of a type
/// alias or class, and the parts of a type destructor other than its argument. Of a function type
/// it searches only the return, which a flow of the function to another one flows to the other's
/// return: the literals that flow can need precise. The answer for a resolved type
/// variable, and for a type whose visit met no cycle, does not change: it is kept for the
/// check of the file, whose solves meet the same types again and again.
fn find_value_literal<'cx>(cx: &mut Context<'cx>, t: &Type, templates: bool) -> bool {
    struct Visitor {
        found: bool,
        templates: bool,
        tvars: BTreeSet<u32>,
        seen: BTreeSet<usize>,
        /// Counts cycles met so far: a type variable or type met again while still being visited.
        /// Its answer was not kept, so any type whose visit adds to the count is not kept either.
        incomplete: usize,
    }
    impl TypeVisitor<()> for Visitor {
        // A resolved type variable, as a solution of an earlier pass in a hint.
        fn tvar<'cx>(
            &mut self,
            cx: &mut Context<'cx>,
            pole: Polarity,
            _acc: (),
            _r: &Reason,
            id: u32,
        ) {
            let key = (id, self.templates);
            if let Some(found) = cx.literal_cache_mut().tvars.get(&key).copied() {
                self.found |= found;
                return;
            }
            if !self.tvars.insert(id) {
                self.incomplete += 1;
                return;
            }
            let t = cx.resolve_tvar(id as i32);
            let before = self.incomplete;
            self.type_(cx, pole, (), &t);
            if self.found || self.incomplete == before {
                cx.literal_cache_mut().tvars.insert(key, self.found);
            }
        }

        fn type_<'cx>(&mut self, cx: &mut Context<'cx>, pole: Polarity, _acc: (), t: &Type) {
            if self.found {
                return;
            }
            let key = (addr(t), self.templates);
            if let Some((_, found)) = cx.literal_cache_mut().types.get(&key) {
                self.found |= *found;
                return;
            }
            if !self.seen.insert(addr(t)) {
                self.incomplete += 1;
                return;
            }
            let before = self.incomplete;
            self.visit(cx, pole, t);
            if self.found || self.incomplete == before {
                cx.literal_cache_mut()
                    .types
                    .insert(key, (t.dupe(), self.found));
            }
        }
    }
    impl Visitor {
        fn visit<'cx>(&mut self, cx: &mut Context<'cx>, pole: Polarity, t: &Type) {
            match t.deref() {
                TypeInner::DefT(_, d)
                    if matches!(
                        d.deref(),
                        DefTInner::SingletonStrT {
                            from_annot: false,
                            ..
                        } | DefTInner::SingletonNumT {
                            from_annot: false,
                            ..
                        } | DefTInner::SingletonBoolT {
                            from_annot: false,
                            ..
                        } | DefTInner::SingletonBigIntT {
                            from_annot: false,
                            ..
                        }
                    ) =>
                {
                    self.found = true;
                }
                TypeInner::TemplateLiteralT {
                    from_annot: false, ..
                } if self.templates => {
                    self.found = true;
                }
                TypeInner::DefT(_, d)
                    if self.templates
                        && cx.no_array_tuple_view()
                        && let DefTInner::ArrT(arr) = d.deref()
                        && let ArrType::ArrayAT(data) = arr.deref()
                        && data.tuple_view.is_some()
                        && data.literal.is_literal() =>
                {
                    self.found = true;
                }
                // The members of a class are annotated, and they can reach much of the program: of
                // an instance, only its type arguments.
                TypeInner::DefT(_, d) if let DefTInner::InstanceT(i) = d.deref() => {
                    for (_, _, targ, _) in i.inst.type_args.iter() {
                        self.type_(cx, pole, (), targ);
                    }
                }
                TypeInner::DefT(_, d) if let DefTInner::FunT(_, f) = d.deref() => {
                    self.type_(cx, pole, (), &f.return_t);
                }
                TypeInner::DefT(_, d)
                    if matches!(
                        d.deref(),
                        DefTInner::ClassT(_) | DefTInner::PolyT(_) | DefTInner::TypeT(..)
                    ) => {}
                TypeInner::TypeAppT(a) => {
                    for targ in a.targs.iter() {
                        self.type_(cx, pole, (), targ);
                    }
                }
                TypeInner::EvalT { type_, .. } => self.type_(cx, pole, (), type_),
                _ => type_visitor::type_default(self, cx, pole, (), t),
            }
        }
    }
    let mut visitor = Visitor {
        found: false,
        templates,
        tvars: BTreeSet::new(),
        seen: BTreeSet::new(),
        incomplete: 0,
    };
    visitor.type_(cx, Polarity::Positive, (), t);
    visitor.found
}

/// A def type without types inside: a primitive, a literal, `empty` or `mixed`.
fn is_atomic(d: &DefTInner) -> bool {
    matches!(
        d,
        DefTInner::NumGeneralT(_)
            | DefTInner::StrGeneralT(_)
            | DefTInner::BoolGeneralT
            | DefTInner::BigIntGeneralT(_)
            | DefTInner::EmptyT
            | DefTInner::MixedT(_, _)
            | DefTInner::NullT(_)
            | DefTInner::VoidT(_)
            | DefTInner::TsVoidT
            | DefTInner::SymbolT
            | DefTInner::UniqueSymbolT(_)
            | DefTInner::SingletonStrT { .. }
            | DefTInner::NumericStrKeyT(_)
            | DefTInner::SingletonNumT { .. }
            | DefTInner::SingletonBoolT { .. }
            | DefTInner::SingletonBigIntT { .. }
            | DefTInner::EnumValueT(_)
    )
}

fn arr_elem(a: &ArrType) -> Type {
    match a {
        ArrType::ArrayAT(a) => a.elem_t.dupe(),
        ArrType::TupleAT(a) => a.elem_t.dupe(),
        ArrType::ROArrayAT(a) => a.elem_t.dupe(),
    }
}

type Solution = (BTreeMap<SubstName, GeneralizedTarg>, Vec<(Type, SubstName)>);

/// Solves `check` by walking. As the flow-based solve, it restores the caches after, but for
/// the constraint cache entries of flows without errors.
pub(super) fn solve_targs<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    use_op: &UseOp,
    allow_underconstrained: bool,
    has_syntactic_hint: bool,
    return_hint: &Option<(Type, flow_common::hint::HintKind)>,
    check: &ImplicitInstantiationCheck,
) -> Result<Solution, FlowJsException> {
    // The level sits below the ones the snapshot rolls back.
    let preserve_level = cx.constraint_cache().level_count();
    cx.constraint_cache_mut().push_level();
    let result = cx.run_and_rolled_back_cache(|cx| {
        solve_targs_in_snapshot(
            cx,
            env,
            trace,
            preserve_level,
            use_op,
            allow_underconstrained,
            has_syntactic_hint,
            return_hint,
            check,
        )
    });
    // Its entries join the enclosing level, which an enclosing speculation rolls back.
    let cache = cx.constraint_cache_mut();
    cache.move_top_entries_to_level(preserve_level - 1);
    cache.pop_level();
    result
}

/// Whether the check type `l` of a conditional type fails to match its extends type `u` whatever
/// the `infer` types stand for, as their heads tell: a member of `l` that no member of `u` may
/// match. A numeric key is a string too, and an object without a call signature is no function.
pub(super) fn conditional_fails_by_heads<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    l: &Type,
    u: &Type,
) -> bool {
    let loc = type_util::reason_of_t(u).loc().dupe();
    let walker = Walker::new(env, Some(trace), 0, loc, std::iter::empty());
    let members = |cx: &mut Context<'cx>, t: &Type| match walker.resolve(cx, t).deref() {
        TypeInner::UnionT(_, rep) => rep.members_iter().map(|m| walker.resolve(cx, m)).collect(),
        _ => vec![walker.resolve(cx, t)],
    };
    let (ls, us) = (members(cx, l), members(cx, u));
    let us: Vec<Head> = us.iter().map(|u| walker.head_at(cx, u, 0)).collect();
    ls.iter().any(|l| {
        let (is_key, plain_object) = match l.deref() {
            TypeInner::DefT(_, d) => match d.deref() {
                DefTInner::NumericStrKeyT(_) => (true, false),
                DefTInner::ObjT(o) => (false, o.call_t.is_none()),
                _ => (false, false),
            },
            _ => (false, false),
        };
        let head = walker.head_at(cx, l, 0);
        !is_key
            && us
                .iter()
                .all(|u| !head.may_match(u) || (plain_object && *u == Head::Fun))
    })
}

/// Solves the type parameters of a conditional type, `check`, by walking. As its flow-based solve,
/// it keeps the caches, but for the constraint cache entries of flows with errors.
pub(super) fn solve_conditional_targs<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: &UseOp,
    check: &ImplicitInstantiationCheck,
) -> Result<Solution, FlowJsException> {
    let preserve_level = cx.constraint_cache().level_count();
    let cache = cx.constraint_cache_mut();
    cache.push_level();
    // Scratch level above `preserve_level` so only flows explicitly verified by
    // `run_keeping_clean_flows` survive into `preserve_level`.
    cache.push_level();
    // The type arguments are the inferred types, which need no generalization, as with a syntactic
    // hint.
    let result = solve_targs_in_snapshot(
        cx,
        env,
        Some(trace),
        preserve_level,
        use_op,
        true,
        true,
        &None,
        check,
    );
    let cache = cx.constraint_cache_mut();
    cache.truncate_to(preserve_level + 1);
    if result.is_ok() {
        cache.move_top_entries_to_level(preserve_level - 1);
    }
    cache.truncate_to(preserve_level);
    result
}

/// The element type of an empty array literal from its hint: what walking `Array<T>` against the
/// hint says about `T`, pinned as a type parameter is. `None` if it says nothing.
pub(super) fn solve_empty_array_element<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    hint: &Type,
) -> Result<Option<Type>, FlowJsException> {
    solve_marker(cx, env, trace, reason, |cx, elem_t| {
        let arr_t = Type::new(TypeInner::DefT(
            reason.dupe(),
            DefT::new(DefTInner::ArrT(Rc::new(ArrType::ArrayAT(Box::new(
                ArrayATData {
                    elem_t,
                    tuple_view: Some(empty_tuple_view()),
                    react_dro: None,
                    strictness_kind: cx.type_strictness_kind(),
                    literal: ArrLiteral::NonLiteral,
                    fresh: false,
                },
            ))))),
        ));
        (arr_t, hint.dupe())
    })
}

/// What walking `l` against `u`, which `mk` builds with a marker for a type parameter bounded by
/// `mixed`, says about the marker, pinned as a type parameter is. `None` if it says nothing.
pub(super) fn solve_marker<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    mk: impl FnOnce(&mut Context<'cx>, Type) -> (Type, Type),
) -> Result<Option<Type>, FlowJsException> {
    let mk = |cx: &mut Context<'cx>, markers: &[Type]| mk(cx, markers[0].dupe());
    let pinned = walk_subtyping(
        cx,
        env,
        trace,
        reason,
        1,
        false,
        false,
        mk,
        |cx, bounds, tparam| {
            let pinned = pin_bounds(cx, env, bounds, tparam, None, reason, &FlowOrdMap::new())?;
            // A tvar that the marker unifies with stands for what it is resolved to, as in pinning.
            Ok(pinned.map(|(t, _)| through_tvars(cx, &t).unwrap_or(t)))
        },
    )?;
    Ok(pinned.into_iter().next().flatten())
}

/// The bounds that walking `l` against `u` records for each of `n` markers, where `mk` builds `l`
/// and `u` with the markers, each standing for a type variable that the flows of the pair would
/// fill. With `speculative`, those flows are speculative, as those of a hint are.
pub(super) fn bounds_of_subtyping<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    n: usize,
    speculative: bool,
    mk: impl FnOnce(&mut Context<'cx>, &[Type]) -> (Type, Type),
) -> Result<Vec<MarkerBounds>, FlowJsException> {
    walk_subtyping(
        cx,
        env,
        trace,
        reason,
        n,
        true,
        speculative,
        mk,
        |_, bounds, _| {
            Ok(MarkerBounds {
                lower: types(&bounds.lower).duped().collect(),
                upper: types(&bounds.upper).duped().collect(),
                exact: bounds.exact.clone(),
            })
        },
    )
}

/// Walks `l` against `u`, built by `mk` with `n` markers, each for a type parameter bounded by
/// `mixed`, and reads the bounds recorded for each marker with `read`. As in `solve_targs`, the
/// caches are restored after. Without `collect_all_bounds`, a `u` that `l` does not fit gives
/// nothing at all, as the speculative flow for the element of an empty array literal did.
fn walk_subtyping<'cx, R>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    n: usize,
    collect_all_bounds: bool,
    speculative: bool,
    mk: impl FnOnce(&mut Context<'cx>, &[Type]) -> (Type, Type),
    mut read: impl FnMut(&mut Context<'cx>, &Bounds, &TypeParam) -> Result<R, FlowJsException>,
) -> Result<Vec<R>, FlowJsException> {
    let tparam = TypeParam::new(TypeParamInner {
        reason: reason.dupe(),
        name: SubstName::name("T".into()),
        bound: mixed_t::make(reason.dupe()),
        polarity: None,
        default: None,
        is_this: false,
        is_const: false,
        recursive: false,
    });
    let tparams = vec![tparam; n];
    let preserve_level = cx.constraint_cache().level_count();
    cx.constraint_cache_mut().push_level();
    let result = cx.run_and_rolled_back_cache(|cx| {
        let (names, markers): (Vec<SubstName>, Vec<Type>) =
            tparams.iter().map(|tparam| mk_marker(cx, tparam)).unzip();
        let (l, u) = mk(cx, &markers);
        let mut walker = Walker::new(
            env,
            trace,
            preserve_level,
            reason.loc().dupe(),
            names.iter().duped(),
        );
        walker.collect_all_bounds = collect_all_bounds;
        for (name, tparam) in names.iter().zip(&tparams) {
            walker.tparams.insert(name.dupe(), tparam.dupe());
        }
        if !collect_all_bounds && !walker.fits_open(cx, &l, &u)? {
            return Ok(Vec::new());
        }
        // A speculative flow from a type without markers goes from each member alone, as in
        // `resolved_lower_flow_unsafe`: a member that does not fit `u` even with the markers open
        // gives nothing.
        if speculative && walker.markers_in(cx, &l).is_empty() {
            for m in walker.concretize(cx, &l)? {
                if walker.fits_open(cx, &m, &u)? {
                    walker.walk(cx, &m, &u)?;
                }
            }
        } else {
            walker.walk(cx, &l, &u)?;
        }
        walker.walk_deferred(cx)?;
        (names.iter().zip(&tparams))
            .map(|(name, tparam)| read(cx, &walker.vars[name], tparam))
            .collect()
    });
    // Its entries join the enclosing level, as those of `solve_targs` do.
    let cache = cx.constraint_cache_mut();
    cache.move_top_entries_to_level(preserve_level - 1);
    cache.pop_level();
    result
}

fn solve_targs_in_snapshot<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    preserve: usize,
    use_op: &UseOp,
    allow_underconstrained: bool,
    has_syntactic_hint: bool,
    return_hint: &Option<(Type, flow_common::hint::HintKind)>,
    check: &ImplicitInstantiationCheck,
) -> Result<Solution, FlowJsException> {
    let (_, ref reason_op, ref op) = check.operation;
    let (ref tparams_loc, ref tparams, ref poly_body, _) = check.poly_t;
    let reason_tapp = type_util::reason_of_t(&check.lhs).dupe();

    let explicit = match op {
        Operation::Call(call) => call.call_targs.as_deref(),
        Operation::Constructor(targs, _) | Operation::ReactJSX { targs, .. } => targs.as_deref(),
        Operation::SubtypeLowerPoly(_) | Operation::Method { .. } => None,
    };
    if let Some(targs) = explicit {
        force_type_arguments(cx, targs);
    }
    // The type arguments of a method call are the method's, forced as in the flow-based solve.
    if let Operation::Method { call, .. } = op
        && let Some(targs) = call.meth_targs.as_deref()
    {
        force_type_arguments(cx, targs);
    }
    // An operation that implicit instantiation ignores has nothing to infer, as in the flow-based
    // solve.
    let Some(mut marked) = marks_of_check(cx, check, allow_underconstrained) else {
        return Ok((BTreeMap::new(), Vec::new()));
    };
    // In the flow-based solve, too many explicit type arguments are an error of instantiating the
    // operation: under speculation it rejects the candidate (an overload), and otherwise it is
    // dropped with the other errors of the solve, but the operation has failed.
    let too_many_targs = explicit.is_some_and(|targs| targs.len() > tparams.len());
    if too_many_targs {
        let errors = cx.errors();
        flow_js_utils::add_output_with_env(
            cx,
            env,
            ErrorMessage::ETooManyTypeArgs(Box::new(ETooManyTypeArgsData {
                reason_tapp: flow_js_utils::instantiation_kit::type_arg_arity_target(
                    reason_tapp.loc().dupe(),
                    &reason_tapp,
                    Some(poly_body),
                ),
                arity_loc: tparams_loc.dupe(),
                maximum_arity: tparams.len() as i32,
            })),
        )?;
        cx.reset_errors(errors);
    }

    let mut subst_map = FlowOrdMap::new();
    let mut markers: Vec<Option<SubstName>> = Vec::with_capacity(tparams.len());
    // As in the flow-based solve, `_` or a missing explicit type argument is inferred, and extra
    // ones are ignored.
    for (i, tparam) in tparams.iter().enumerate() {
        match explicit.and_then(|targs| targs.get(i)) {
            Some(Targ::ExplicitArg(t, _)) => {
                subst_map.insert(tparam.name.dupe(), t.dupe());
                markers.push(None);
            }
            _ => {
                let (name, marker) = mk_marker(cx, tparam);
                subst_map.insert(tparam.name.dupe(), marker);
                markers.push(Some(name));
            }
        }
    }
    let body = subst_markers_with_use_op(cx, Some(use_op.dupe()), &subst_map, poly_body);
    // The walk's speculative checks see a placeholder as any type, even within a check that sees
    // it as `mixed`, such as that of a conditional type whose extends type the walk evaluates.
    let env = &env.without_restrictive_placeholders();
    let mut walker = Walker::new(
        env,
        trace,
        preserve,
        reason_op.loc().dupe(),
        markers.iter().flatten().duped(),
    );
    // Outside checking, an undecided type parameter is a placeholder whose kind says whether
    // something reaches it.
    walker.track_reached = check.poly_t.3.is_typescript_loose()
        || !matches!(*cx.typing_mode(), TypingMode::CheckingMode);
    for (tparam, marker) in tparams.iter().zip(markers.iter()) {
        let Some(name) = marker else {
            continue;
        };
        walker.tparams.insert(name.dupe(), tparam.dupe());
        if let Some(default) = &tparam.default {
            let default = subst(cx, &subst_map, default);
            walker.defaults.insert(name.dupe(), default);
        }
        if !is_mixed_or_any(&tparam.bound) {
            let bound = subst(cx, &subst_map, &tparam.bound);
            walker.bounds.insert(name.dupe(), bound);
        }
    }
    walker.key_marker_sources.push(body.dupe());
    for tparam in tparams.iter() {
        if !is_mixed_or_any(&tparam.bound) {
            let bound = subst(cx, &subst_map, &tparam.bound);
            walker.key_marker_sources.push(bound);
        }
    }
    let mut return_t = None;

    macro_rules! give_up {
        ($label:lifetime, $reason:expr) => {{
            let reason: &str = &$reason;
            log(cx, || {
                format!("Implicit instantiation walk gives up: {}", reason)
            });
            break $label;
        }};
    }
    'op: {
        match op {
            Operation::Call(call) => {
                let body = walker.resolve(cx, &body);
                let funtype = match body.deref() {
                    TypeInner::DefT(_, d) => match d.deref() {
                        DefTInner::FunT(_, f) => f.dupe(),
                        _ => give_up!('op, "callee is not a function"),
                    },
                    _ => give_up!('op, "callee is not a function"),
                };
                let signature = Signature {
                    params: &funtype.params,
                    rest_param: funtype.rest_param.as_ref(),
                    this_param: Some(&funtype.this_t.0),
                    return_t: &funtype.return_t,
                };
                walker.walk_call(
                    cx,
                    reason_op,
                    &call.call_this_t,
                    &call.call_args_tlist,
                    &signature,
                    return_hint,
                )?;
                return_t = Some(funtype.return_t.dupe());
            }
            // `new C(args)`: the arguments against the constructor the class has or inherits, and its
            // instance against the hint.
            Operation::Constructor(_, args) => {
                let body = walker.resolve(cx, &body);
                let instance = match body.deref() {
                    TypeInner::DefT(_, d) => match d.deref() {
                        DefTInner::ClassT(inner) => walker.normalize(cx, inner),
                        _ => give_up!('op, "constructor of a non-class"),
                    },
                    _ => give_up!('op, "constructor of a non-class"),
                };
                let ctor = match walker.method_type_of(cx, &instance, "constructor")? {
                    Ok(None) => {
                        // Without a constructor of its own or inherited, a class that extends
                        // `any` gets its constructor from `any`. The flow-based solve calls that
                        // `any` with the new instance as the receiver, which flows the instance to
                        // `any`.
                        if let TypeInner::DefT(_, d) = walker.resolve(cx, &instance).deref()
                            && let DefTInner::InstanceT(i) = d.deref()
                            && let Some(any) = walker.any_super(cx, i)?
                        {
                            walker.walk(cx, &instance, &any)?;
                        }
                        None
                    }
                    Ok(Some(ctor)) => match walker.signature_for_call(cx, &ctor, args)? {
                        Some(f) => Some(f),
                        None => give_up!('op, "constructor is not a function"),
                    },
                    Err(no) => give_up!('op, no.why()),
                };
                let no_params: Vec<FunParam> = Vec::new();
                let signature = match &ctor {
                    Some(f) => Signature {
                        params: &f.params,
                        rest_param: f.rest_param.as_ref(),
                        this_param: None,
                        return_t: &instance,
                    },
                    None => Signature {
                        params: &no_params,
                        rest_param: None,
                        this_param: None,
                        return_t: &instance,
                    },
                };
                walker.walk_call(cx, reason_op, &instance, args, &signature, return_hint)?;
                return_t = Some(instance.dupe());
            }
            // `o.m(args)` on a generic receiver: the arguments against the method's parameters.
            Operation::Method { propref, call, .. } => {
                let receiver = walker.resolve(cx, &body);
                let name: Option<FlowSmolStr> = match propref {
                    PropRef::Named { name, .. } => name.as_str_opt().map(FlowSmolStr::new),
                    _ => None,
                };
                let Some(name) = name else {
                    give_up!('op, "computed method");
                };
                // `f.call(this, ...args)` and `f.apply(this, args)` on a generic function call it.
                if let TypeInner::DefT(_, d) = receiver.deref()
                    && let DefTInner::FunT(_, f) = d.deref()
                {
                    let f = f.dupe();
                    let args = &call.meth_args_tlist;
                    let this_arg = match args.first().map(|a| a.deref()) {
                        Some(CallArgInner::Arg(t, _, _)) => t.dupe(),
                        Some(CallArgInner::SpreadArg(_)) => {
                            give_up!('op, "spread argument");
                        }
                        None => void::why(reason_op.dupe()),
                    };
                    let signature = Signature {
                        params: &f.params,
                        rest_param: f.rest_param.as_ref(),
                        this_param: Some(&f.this_t.0),
                        return_t: &f.return_t,
                    };
                    let walked = match name.as_str() {
                        "call" => {
                            walker.walk_call(
                                cx,
                                reason_op,
                                &this_arg,
                                args.get(1..).unwrap_or(&[]),
                                &signature,
                                return_hint,
                            )?;
                            Ok(())
                        }
                        "apply" => match args.get(1).map(|a| a.deref()) {
                            Some(CallArgInner::SpreadArg(_)) => Err("spread argument"),
                            arr => {
                                walker.walk(cx, &this_arg, &f.this_t.0)?;
                                if let Some(CallArgInner::Arg(arr, _, _)) = arr {
                                    let params =
                                    reverse_resolve_spread_multiflow_subtype_full_no_resolution(
                                        cx,
                                        reason_op,
                                        &f.params,
                                        &f.rest_param,
                                        f.strictness_kind,
                                    )?;
                                    walker.walk(cx, arr, &params)?;
                                }
                                if let Some((hint, _)) = return_hint {
                                    walker.in_hint = true;
                                    walker.flipped(|w| w.walk(cx, &f.return_t, hint))?;
                                    walker.in_hint = false;
                                }
                                walker.walk_deferred(cx)?;
                                Ok(())
                            }
                        },
                        _ => Err("method of a function"),
                    };
                    if let Err(reason) = walked {
                        give_up!('op, reason);
                    }
                    return_t = Some(f.return_t.dupe());
                } else {
                    let method = match walker.method_type_of(cx, &receiver, &name)? {
                        Ok(Some(method)) => method,
                        Ok(None) => give_up!('op, "method not found"),
                        Err(no) => give_up!('op, no.why()),
                    };
                    match walker.signature_for_call(cx, &method, &call.meth_args_tlist)? {
                        Some(method) => {
                            let signature = Signature {
                                params: &method.params,
                                rest_param: method.rest_param.as_ref(),
                                this_param: Some(&method.this_t.0),
                                return_t: &method.return_t,
                            };
                            walker.walk_call(
                                cx,
                                reason_op,
                                &receiver,
                                &call.meth_args_tlist,
                                &signature,
                                return_hint,
                            )?;
                        }
                        // An overloaded method, or anything else, that says nothing about the type
                        // parameters.
                        _ if !walker.mentions(cx, &method) => {}
                        _ => give_up!('op, "method is not a function"),
                    }
                }
            }
            Operation::SubtypeLowerPoly(u) => {
                walker.walk(cx, &body, u)?;
                walker.walk_deferred(cx)?;
            }
            // `<C {...props} />`: the props against the props the component takes.
            Operation::ReactJSX { jsx_props, .. } => {
                let component = walker.resolve(cx, &body);
                let mut jsx_props = jsx_props.dupe();
                let props = match component.deref() {
                    TypeInner::DefT(_, d) => match d.deref() {
                        DefTInner::FunT(_, f) if f.params.is_empty() && f.rest_param.is_none() => {
                            None
                        }
                        DefTInner::FunT(_, f) => {
                            walker.function_component_props(cx, &jsx_props, f)?
                        }
                        DefTInner::ReactAbstractComponentT(c) => Some((c.config.dupe(), false)),
                        DefTInner::ClassT(inner) => {
                            let instance = walker.normalize(cx, inner);
                            match walker.class_component_props(cx, &instance)? {
                                Some(props) => {
                                    walker.walk_jsx_ref(cx, &jsx_props, &instance)?;
                                    // Props that are a type parameter get the props of the
                                    // element with the default props, as the config check
                                    // flows them there.
                                    if walker.marker_of(&walker.resolve(cx, &props)).is_some()
                                        && let Some(with_defaults) = walker
                                            .props_with_defaults(cx, &component, &jsx_props)?
                                    {
                                        jsx_props = with_defaults;
                                    }
                                    Some((props, false))
                                }
                                None => {
                                    give_up!('op, "class component without props");
                                }
                            }
                        }
                        _ => give_up!('op, "jsx component"),
                    },
                    _ => give_up!('op, "jsx component"),
                };
                if let Some((props, optional)) = props {
                    if optional {
                        walker.walk_to_optional(cx, &jsx_props, &props)?;
                    } else {
                        walker.walk_jsx_props(cx, &jsx_props, &props)?;
                    }
                    // The element renders what the component renders, which the flow-based solve
                    // flows to the hint. Only a render type expected of the element, such as that
                    // of a prop, also an optional one, is walked: the flow-based solve drops a
                    // best-effort hint, such as the `React.Node` of a return, when its solution
                    // fails, which the evidence of the walk does not show. (The element of a
                    // component without a render type is a `React.MixedElement`.)
                    let is_renders = |t: &Type| {
                        matches!(t.deref(), TypeInner::DefT(_, d)
                            if matches!(d.deref(), DefTInner::RendersT(_, _)))
                    };
                    let renders = match component.deref() {
                        TypeInner::DefT(_, d) => match d.deref() {
                            DefTInner::FunT(_, f) => Some(f.return_t.dupe()),
                            DefTInner::ReactAbstractComponentT(c) => Some(c.renders.dupe()),
                            _ => None,
                        },
                        _ => None,
                    };
                    let expected = return_hint.as_ref().map(|(hint, _)| {
                        let mut t = walker.resolve(cx, hint);
                        loop {
                            let inner = match t.deref() {
                                // The value of an optional prop or of a maybe type: its type,
                                // `null` or `undefined`.
                                TypeInner::UnionT(_, rep)
                                    if let [inner] = rep
                                        .members_iter()
                                        .filter(|m| !is_nullish(m, true))
                                        .collect::<Vec<_>>()
                                        .as_slice() =>
                                {
                                    (*inner).dupe()
                                }
                                _ => break,
                            };
                            t = walker.resolve(cx, &inner);
                        }
                        t
                    });
                    if let Some((_, kind)) = return_hint
                        && let Some(expected) = expected.filter(is_renders)
                        && let Some(renders) = renders.map(|t| walker.resolve(cx, &t))
                        && is_renders(&renders)
                    {
                        walker.walk_return_hint(cx, &renders, &expected, kind)?;
                    }
                    walker.walk_deferred(cx)?;
                }
            }
        }
    }

    // The flow-based solve flows each lower bound of a type parameter to its upper bounds. That
    // records the literals an annotation needs precise (`'hi'` against `'hi'`), which pinning
    // then keeps instead of generalizing. Do the same for bounds without markers, dropping the
    // errors. The type variable is unified with the types met in invariant positions, which flow
    // to its upper bounds too. As in subtyping, an upper bound with a literal of a value asks for
    // precision as well.
    // Only a lower bound with a literal of a value has a literal to keep precise. Each bound is
    // checked once, not once per pair, and the lower bounds, which can be large, only when an
    // upper bound asks.
    // The flow-based solve also flows each type parameter to its bound, so the bound is one of
    // those upper bounds, with the solution so far for the type parameters it mentions, which that
    // solve pins first, its literals still precise.
    let open_map: FlowOrdMap<SubstName, Type> = (tparams.iter().zip(markers.iter()))
        .map(|(tparam, marker)| {
            let t = match marker {
                Some(name) => {
                    let bounds = &walker.vars[name];
                    let lower = best(&bounds.lower);
                    match bounds.exact.first() {
                        Some(t) => t.dupe(),
                        None if !lower.is_empty() => {
                            type_util::union_of_ts(tparam.reason.dupe(), lower, None)
                        }
                        None => walker.current_solution(cx, name, &tparam.reason)?,
                    }
                }
                None => subst_map[&tparam.name].dupe(),
            };
            Ok((tparam.name.dupe(), t))
        })
        .collect::<Result<_, FlowJsException>>()?;
    let mut pairs: Vec<(Type, Type)> = Vec::new();
    for (tparam, marker) in tparams.iter().zip(markers.iter()) {
        let Some(name) = marker else { continue };
        let bounds = walker.vars[name].clone();
        let lower: Vec<Type> = types(&bounds.lower).duped().collect();
        let upper: Vec<Type> = types(&bounds.upper).duped().collect();
        let as_upper = |walker: &mut Walker<'_>, cx: &mut Context<'cx>, ts: &[Type]| {
            ts.iter()
                .map(|t| !walker.mentions(cx, t) && keeps_literals(cx, t))
                .collect::<Vec<bool>>()
        };
        let as_lower = |walker: &mut Walker<'_>, cx: &mut Context<'cx>, ts: &[Type]| {
            ts.iter()
                .map(|t| !walker.mentions(cx, t) && has_inferred_literal(cx, t))
                .collect::<Vec<bool>>()
        };
        let from: Vec<Type> = lower.iter().chain(&bounds.exact).duped().collect();
        if !from.is_empty() {
            let upper_ok = as_upper(&mut walker, cx, &upper);
            if upper_ok.iter().any(|ok| *ok) {
                let from_ok = as_lower(&mut walker, cx, &from);
                for (l, _) in from.iter().zip(&from_ok).filter(|(_, ok)| **ok) {
                    for (u, _) in upper.iter().zip(&upper_ok).filter(|(_, ok)| **ok) {
                        pairs.push((l.dupe(), u.dupe()));
                    }
                }
            }
        }
        // The tvar flows to the bound with its first exact bound, or its lower bounds. A bound is
        // an annotation: a literal of a value in it was not met in an invariant position, but the
        // solutions so far of the type parameters it mentions can have literals that the flow
        // needs precise.
        if !is_mixed_or_any(&walker.resolve(cx, &tparam.bound)) {
            let bound = subst(cx, &open_map, &tparam.bound);
            if !walker.mentions(cx, &bound) && keeps_literals(cx, &bound) {
                let from = match bounds.exact.first() {
                    Some(t) => vec![t.dupe()],
                    None => lower.clone(),
                };
                let from_ok = as_lower(&mut walker, cx, &from);
                let bound_ok = has_inferred_literal(cx, &bound);
                for (l, _) in from
                    .iter()
                    .zip(&from_ok)
                    .filter(|(l, ok)| **ok || (bound_ok && !walker.mentions(cx, l)))
                {
                    pairs.push((l.dupe(), bound.dupe()));
                }
            }
        }
        // Types met in invariant positions are unified with each other.
        if bounds.exact.len() > 1 {
            let exact_upper_ok = as_upper(&mut walker, cx, &bounds.exact);
            let exact_lower_ok = as_lower(&mut walker, cx, &bounds.exact);
            for (i, a) in bounds.exact.iter().enumerate() {
                for (j, b) in bounds.exact.iter().enumerate() {
                    if i != j && exact_lower_ok[i] && exact_upper_ok[j] {
                        pairs.push((a.dupe(), b.dupe()));
                    }
                }
            }
        }
    }
    // A literal that a marker carries into an index is needed precise too, as when the
    // flow-based solve flows it there.
    let mut literal_lowers: BTreeMap<SubstName, Vec<Type>> = BTreeMap::new();
    for (name, bounds) in walker.vars.iter() {
        for l in types(&bounds.lower) {
            let l = walker.resolve(cx, l);
            if is_value_literal(&l) {
                literal_lowers.entry(name.dupe()).or_default().push(l);
            }
        }
    }
    if !literal_lowers.is_empty() {
        for name in walker.ensure_key_markers(cx).iter() {
            for l in literal_lowers.get(name).into_iter().flatten() {
                flow_js_utils::update_lit_type_from_annot(cx, env, l);
            }
        }
    }
    for (l, u) in pairs {
        // Arguments against the parameters they are spread into are checked one by one, so
        // that a wrong number of them still checks the others. A type that stands for several
        // concrete types, such as a union or a maybe type, meets the bound one concrete type at a
        // time, as they reach a type variable in the flow-based solve: subtyping takes a fast path
        // for a union of literals against another one, which records none of them as needed
        // precise. (A union is a subtype of a type when each of its members is.)
        let pairs = {
            let l_res = walker.resolve(cx, &l);
            let u_res = walker.resolve(cx, &u);
            match (tuple_elements(&l_res), tuple_elements(&u_res)) {
                (Some(ls), Some(us)) => {
                    if cx.no_array_tuple_view()
                        && matches!(
                            u_res.deref(),
                            TypeInner::DefT(_, udef)
                                if matches!(
                                    udef.deref(),
                                    DefTInner::ArrT(uarr) if matches!(uarr.deref(), ArrType::TupleAT(_))
                                )
                        )
                    {
                        flow_js_utils::update_lit_type_from_annot(cx, env, &l_res);
                    }
                    ls.into_iter().zip(us).collect()
                }
                _ => match walker.concretize(cx, &l)? {
                    members if members.len() > 1 => {
                        members.into_iter().map(|m| (m, u.dupe())).collect()
                    }
                    _ => vec![(l, u)],
                },
            }
        };
        for (l, u) in pairs {
            let errors = cx.errors();
            let flowed = run_keeping_clean_flows(cx, env, preserve, |cx| {
                FlowJs::flow_t_with_env(cx, env, unknown_use(), &l, &u)
            });
            cx.reset_errors(errors);
            instantiation_solver::sandboxed(flowed)?;
        }
    }

    // In the flow-based solve, a tuple type with a spread of a type variable is resolved once the
    // variable gets the elements: the tuple then meets the elements it was given, which records
    // the literals they need precise (`[1, 2, 3]` against `[1, ...T]` keeps `T = [2, 3]`). Do the
    // same with the solution before generalization.
    let inferred: FlowOrdMap<SubstName, Type> = markers
        .iter()
        .flatten()
        .filter_map(|name| {
            let bounds = &walker.vars[name];
            let t = match bounds.exact.first() {
                Some(t) => t.dupe(),
                None if !bounds.lower.is_empty() => {
                    let lower = types(&bounds.lower).duped().collect();
                    type_util::union_of_ts(reason_op.dupe(), lower, None)
                }
                None => return None,
            };
            Some((name.dupe(), t))
        })
        .collect();
    for (arg, param) in std::mem::take(&mut walker.spread_tuple_pairs) {
        if !has_inferred_literal(cx, &arg) {
            continue;
        }
        let param = subst(cx, &inferred, &param);
        if walker.mentions(cx, &param) {
            continue;
        }
        let errors = cx.errors();
        let flowed = run_keeping_clean_flows(cx, env, preserve, |cx| {
            FlowJs::flow_t_with_env(cx, env, unknown_use(), &arg, &param)
        });
        cx.reset_errors(errors);
        instantiation_solver::sandboxed(flowed)?;
    }

    if allow_underconstrained {
        marked = Marked::new();
    }
    let pinning = Pinning {
        use_op,
        check,
        markers: &markers,
        subst_map: &subst_map,
        marked: &marked,
        has_syntactic_hint,
    };
    let init_errors = cx.errors();
    let before_pinning = walker.snapshot();
    let mut result = pin_keeping_errors(cx, env, &mut walker, &pinning, too_many_targs);
    // A type parameter without evidence is not underconstrained when the operation fails anyway
    // with the solution: pin again with the error fallback.
    if !too_many_targs && let Ok(((solution, _), true)) = &result {
        let errors = cx.errors();
        let solution: Vec<Type> = (tparams.iter())
            .map(|tparam| solution[&tparam.name].generalized.dupe())
            .collect();
        let check_env = env.with_fresh_primitive_literal_checks();
        let deferred = check_env.deferred_error_count();
        let level = cx.constraint_cache().level_count();
        cx.constraint_cache_mut().push_level();
        let failed = check_instantiation(cx, &check_env, check, &solution)
            .map(|_| cx.error_version() != errors.version());
        cx.constraint_cache_mut().truncate_to(level);
        check_env.truncate_deferred_errors(deferred);
        cx.reset_errors(errors);
        if instantiation_solver::sandboxed(failed)?.unwrap_or(true) {
            cx.reset_errors(init_errors.dupe());
            walker.restore(before_pinning);
            result = pin_keeping_errors(cx, env, &mut walker, &pinning, true);
        }
    }
    let (result, _) = result?;
    // A `_` among the explicit type arguments gets the inferred type, as in the flow-based solve.
    for (tparam, targ) in tparams.iter().zip(explicit.into_iter().flatten()) {
        if let Targ::ImplicitArg(instantiations) = targ
            && let Some(solved) = result.0.get(&tparam.name)
        {
            instantiations.add(solved.inferred.dupe());
        }
    }
    for (name, targ) in result.0.iter() {
        log(cx, || {
            format!(
                "Implicit instantiation walk solved {} = {}",
                name.string_of_subst_name(),
                flow_typing_debug::dump_t(Some(2), cx, &targ.generalized),
            )
        });
    }

    // The flow-based solve flows the result into an expected-type hint, so that a conflict fails an
    // enclosing speculation (an overload). Outside speculation, its errors are dropped, so it needs
    // no flow there.
    if let (Some((hint, flow_common::hint::HintKind::ExpectedTypeHint)), Some(return_t)) =
        (return_hint, &return_t)
        && env.speculating()
    {
        // A conditional type that the type parameters leave undecided is stuck in the flow-based
        // solve, whose result still has them as type variables, so it flows nothing there.
        let undecided_conditional = matches!(
            walker.resolve(cx, return_t).deref(),
            TypeInner::EvalT { defer_use_t, .. }
                if matches!(defer_use_t.2.deref(), Destructor::ConditionalType(_))
        ) && walker.eval_conditional(cx, return_t, false)?.is_none();
        let instantiated = if undecided_conditional {
            None
        } else {
            let solution: FlowOrdMap<SubstName, Type> = markers
                .iter()
                .zip(tparams.iter())
                .filter_map(|(marker, tparam)| {
                    let name = marker.as_ref()?;
                    let targ = result.0.get(&tparam.name)?;
                    Some((name.dupe(), targ.generalized.dupe()))
                })
                .collect();
            Some(subst(cx, &solution, return_t))
        };
        if let Some(instantiated) = instantiated {
            let errors = cx.errors();
            let flowed = run_keeping_clean_flows(cx, env, preserve, |cx| {
                FlowJs::flow_t_with_env(cx, env, unknown_use(), &instantiated, hint)
            });
            cx.reset_errors(errors);
            flowed?;
        }
    }
    Ok(result)
}

/// What pinning needs of a solve.
struct Pinning<'a> {
    use_op: &'a UseOp,
    check: &'a ImplicitInstantiationCheck,
    /// The marker of each type parameter, `None` for an explicit type argument.
    markers: &'a [Option<SubstName>],
    /// The type parameters to their markers or explicit type arguments.
    subst_map: &'a FlowOrdMap<SubstName, Type>,
    marked: &'a Marked<SubstName>,
    has_syntactic_hint: bool,
}

/// The bounds a solution comes from.
enum Source {
    /// The first exact bound, or the lower bounds.
    Lower,
    Upper,
}

/// Pins the type parameters, without the caches and errors of pinning other than the
/// underconstrained ones, and says whether there are any of those.
fn pin_keeping_errors<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    walker: &mut Walker<'_>,
    pinning: &Pinning<'_>,
    has_new_errors: bool,
) -> Result<(Solution, bool), FlowJsException> {
    let init_errors = cx.errors();
    cx.run_and_rolled_back_cache(|cx| {
        cx.reset_errors(Default::default());
        let result = pin(cx, env, walker, pinning, has_new_errors);
        // Filtering a set, even an empty one, makes a new one.
        let errors = cx.errors();
        let pinning_errors = if errors.is_empty() {
            errors
        } else {
            errors.filter(|error| {
                matches!(
                    error.msg,
                    ErrorMessage::EImplicitInstantiationUnderconstrainedError(..)
                        | ErrorMessage::EInternal(..)
                )
            })
        };
        let underconstrained = !pinning_errors.is_empty();
        cx.reset_errors(init_errors.union(&pinning_errors));
        result.map(|result| (result, underconstrained))
    })
}

/// Pins each type parameter to its bounds, in the order of `type_param_pin_order`, as `pin_types`
/// pins the tvars of the flow-based solve: its first exact bound; otherwise the union of its lower
/// bounds or, for a type parameter that the result mentions only negatively, the most specific of
/// its upper bounds, each with the other as the fallback, and of either the bounds of the highest
/// priority. A type parameter with neither takes `error_fallback`, its default or its bound, or is
/// underconstrained, as there, unless TypeScript declares the polymorphic type and nothing reaches
/// it (see `Walker::reached`). The evidence of a pinned type parameter is then walked against its
/// bound, as the flow-based solve flows each tvar to its bound: that gives the type parameters in
/// the bound, which are pinned after it, their evidence from it. A solution that mentions the
/// marker of a type parameter pinned after it takes that one's solution.
fn pin<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    walker: &mut Walker<'_>,
    pinning: &Pinning<'_>,
    has_new_errors: bool,
) -> Result<Solution, FlowJsException> {
    let (_, ref reason_op, ref op) = pinning.check.operation;
    let tparams = &pinning.check.poly_t.1;
    let mut solutions: Vec<Option<Type>> = vec![None; tparams.len()];
    let mut sources: Vec<Option<Source>> = (0..tparams.len()).map(|_| None).collect();
    let mut solved = FlowOrdMap::new();
    for index in type_param_pin_order(cx, tparams) {
        let tparam = &tparams[index];
        let bound = subst(cx, pinning.subst_map, &tparam.bound);
        let (t, source) = match &pinning.markers[index] {
            None => {
                let t = (pinning.subst_map.get(&tparam.name))
                    .expect("explicit type argument")
                    .dupe();
                log_pinned(cx, tparam, &t);
                (t, Some(Source::Lower))
            }
            Some(name) => {
                let reason = instantiation_utils::implicit_type_argument::mk_targ_reason(tparam);
                let polarity = pinning.marked.get(&tparam.name);
                let bounds = &walker.vars[name];
                let (t, source) =
                    match pin_bounds(cx, env, bounds, tparam, polarity, &reason, &solved)? {
                        Some((t, source)) => (t, Some(source)),
                        // The operation failed: a type parameter without evidence is not
                        // underconstrained.
                        None if polarity.is_some() && has_new_errors => {
                            let t = match *cx.typing_mode() {
                                TypingMode::CheckingMode => any_t::error(reason),
                                TypingMode::SynthesisMode { .. }
                                | TypingMode::HintEvaluationMode => {
                                    let bound = mixed_t::why(reason.dupe());
                                    if !walker.track_reached || walker.reached.contains(name) {
                                        placeholder_t::reached(reason, bound)
                                    } else {
                                        placeholder_t::why(reason, bound)
                                    }
                                }
                            };
                            log_pinned(cx, tparam, &t);
                            (t, None)
                        }
                        None => {
                            // The default or the bound mentions the other type parameters through
                            // their markers, which take their solutions below.
                            let default = (tparam.default.as_ref())
                                .map(|default| subst(cx, pinning.subst_map, default));
                            // As in TypeScript, a type parameter of a polymorphic type that
                            // TypeScript declares has no inference candidates when no part of the
                            // arguments or the hint reaches it: it takes its default, or else its
                            // bound, where a written `any` stands for `unknown`. A bound that is
                            // `any` otherwise, as after an error, says nothing. Outside checking, it
                            // is still undecided, as the hint of an enclosing call can decide it: a
                            // placeholder that reaches what it meets in the solve of an operation
                            // whose hint it is in only if something reaches the type parameter.
                            let reached = !walker.track_reached || walker.reached.contains(name);
                            let no_candidates =
                                !reached && matches!(*cx.typing_mode(), TypingMode::CheckingMode);
                            let (pin_bound, marked) = match walker.resolve(cx, &bound).deref() {
                                TypeInner::AnyT(r, AnySource::AnnotatedAny) if no_candidates => {
                                    (mixed_t::why(r.dupe()), false)
                                }
                                TypeInner::AnyT(..) => (bound.dupe(), polarity.is_some()),
                                _ => (bound.dupe(), polarity.is_some() && !no_candidates),
                            };
                            let t = pin_without_bounds(
                                cx,
                                env,
                                pinning.use_op,
                                tparam,
                                default.as_ref(),
                                &pin_bound,
                                marked,
                                reached,
                                &reason,
                                reason_op,
                            )?;
                            (t, None)
                        }
                    };
                solved.insert(name.dupe(), t.dupe());
                (t, source)
            }
        };
        // As the flow-based solve flows the lower bounds of a pinned tvar to its bound.
        let walk_to_bound = walker.mentions(cx, &bound) && matches!(source, Some(Source::Lower));
        if walk_to_bound {
            walker.in_bound = true;
            let walked = walker.walk(cx, &t, &bound);
            walker.in_bound = false;
            walked?;
        }
        solutions[index] = Some(t);
        sources[index] = source;
    }

    // A solution mentions the marker of a type parameter pinned after it only through evidence
    // that mentions it. In a cycle of those, the marker is `unknown`.
    let mut solutions: Vec<Type> = solutions
        .into_iter()
        .map(|t| t.expect("each type parameter is pinned"))
        .collect();
    for _ in 0..=tparams.len() {
        let pending: Vec<usize> = (0..solutions.len())
            .filter(|i| walker.mentions(cx, &solutions[*i]))
            .collect();
        if pending.is_empty() {
            break;
        }
        let map: FlowOrdMap<SubstName, Type> = (pinning.markers.iter())
            .zip(solutions.iter())
            .filter_map(|(m, t)| Some((m.as_ref()?.dupe(), t.dupe())))
            .collect();
        for i in pending {
            solutions[i] = subst(cx, &map, &solutions[i]);
        }
    }
    let unknown: FlowOrdMap<SubstName, Type> = (pinning.markers.iter())
        .zip(tparams.iter())
        .filter_map(|(m, tparam)| Some((m.as_ref()?.dupe(), mixed_t::why(tparam.reason.dupe()))))
        .collect();

    // The flow-based solve flows each tvar to its bound once the tvars that the bound mentions are
    // pinned. That records the literals the bound needs precise, also those it needs through a
    // type parameter pinned after this one, which the solution so far that the solve checks bounds
    // with before pinning does not know. Do the same with the solutions, dropping the errors. A
    // bound with a literal of a value asks for no precision: it has that literal from the solution
    // of a type parameter it mentions (`U extends T`, with `T` solved to `4`), whose literal the
    // flow would keep precise too.
    let solved: FlowOrdMap<SubstName, Type> = (pinning.markers.iter())
        .zip(solutions.iter())
        .filter_map(|(m, t)| Some((m.as_ref()?.dupe(), t.dupe())))
        .collect();
    for (tparam, t) in tparams.iter().zip(solutions.iter()) {
        let bound = subst(cx, pinning.subst_map, &tparam.bound);
        if !walker.mentions(cx, &bound) || walker.mentions(cx, t) || !has_inferred_literal(cx, t) {
            continue;
        }
        let bound = subst(cx, &solved, &bound);
        if walker.mentions(cx, &bound) || has_value_literal(cx, &bound) {
            continue;
        }
        let errors = cx.errors();
        let flowed = run_keeping_clean_flows(cx, env, walker.preserve, |cx| {
            FlowJs::flow_t_with_env(cx, env, unknown_use(), t, &bound)
        });
        cx.reset_errors(errors);
        instantiation_solver::sandboxed(flowed)?;
    }

    let explicit = match op {
        Operation::Call(c) => c.call_targs.as_deref(),
        Operation::Constructor(targs, _) | Operation::ReactJSX { targs, .. } => targs.as_deref(),
        Operation::Method { .. } | Operation::SubtypeLowerPoly(_) => None,
    };
    let call_loc = reason_op.loc().dupe();
    let mut result_map = BTreeMap::new();
    let mut result_list = Vec::with_capacity(tparams.len());
    for (i, (tparam, inferred)) in tparams.iter().zip(solutions).enumerate() {
        let inferred = if walker.mentions(cx, &inferred) {
            subst(cx, &unknown, &inferred)
        } else {
            inferred
        };
        let (inferred, generalized, widened) = match op {
            Operation::Call(_) | Operation::Constructor(_, _) | Operation::Method { .. }
                if tparam.is_const =>
            {
                // Adjust 'const' type parameters. Keeping container reasons for
                // compatibility with existing code.
                let generalized = natural_inference::convert_literal_type_to_const(
                    call_loc.dupe(),
                    cx,
                    inferred.dupe(),
                );
                let widened = inferred != generalized;
                (inferred, generalized, widened)
            }
            _ if matches!(tparam.bound.deref(), TypeInner::DefT(_, d)
                if matches!(d.deref(), DefTInner::NumGeneralT(_))) =>
            {
                let (generalized, _) = generalize_singletons(cx, env, &call_loc, true, inferred);
                (generalized.dupe(), generalized, false)
            }
            // Prevent leaking of precise singleton types
            _ => {
                let (generalized, widened) = generalize_singletons(
                    cx,
                    env,
                    &call_loc,
                    pinning.has_syntactic_hint,
                    inferred.dupe(),
                );
                let inferred = if widened {
                    inferred
                } else {
                    generalized.dupe()
                };
                (inferred, generalized, widened)
            }
        };
        let targ_loc = match explicit.and_then(|ts| ts.get(i)) {
            Some(Targ::ExplicitArg(_, loc)) => loc.dupe(),
            _ => pinning.markers[i]
                .as_ref()
                .and_then(|m| walker.vars.get(m))
                .and_then(|b| match sources[i] {
                    Some(Source::Lower) => b.lower_targ_loc.as_option(),
                    Some(Source::Upper) => b.upper_targ_loc.as_option(),
                    None => None,
                }),
        };
        result_list.push((generalized.dupe(), tparam.name.dupe()));
        result_map.insert(
            tparam.name.dupe(),
            GeneralizedTarg {
                tparam: tparam.dupe(),
                inferred,
                generalized,
                targ_loc,
                widened,
            },
        );
    }
    Ok((result_map, result_list))
}

/// The solution of `tparam` from its `bounds`, as `pin_type` pins a tvar, with the markers of the
/// type parameters already pinned replaced by their solutions. `None` without usable bounds.
fn pin_bounds<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    bounds: &Bounds,
    tparam: &TypeParam,
    polarity: Option<Polarity>,
    reason: &Reason,
    solved: &FlowOrdMap<SubstName, Type>,
) -> Result<Option<(Type, Source)>, FlowJsException> {
    let with_solved = |cx: &mut Context<'cx>, t: &Type| {
        let t = if solved.is_empty() {
            t.dupe()
        } else {
            subst(cx, solved, t)
        };
        (!flow_js_utils::tvar_visitors::has_placeholders(cx, &t)).then_some(t)
    };
    // As a tvar resolved to a type with placeholders outside checking, whatever its upper bounds
    // (`UpperPlaceholder`).
    if !matches!(*cx.typing_mode(), TypingMode::CheckingMode)
        && let Some(t) = bounds.placeholder()
    {
        cx.set_synthesis_produced_uncacheable_result();
        return Ok(Some((t.dupe(), Source::Upper)));
    }
    if let Some(t) = bounds.exact.first()
        && let Some(t) = with_solved(cx, t)
    {
        log_pinned(cx, tparam, &t);
        return Ok(Some((t, Source::Lower)));
    }
    // Each type once, in the order the walk met them, the upper bounds also in the order of their
    // priorities: the flow-based solve merges the uses through which its reversals read their bounds
    // after the others.
    let mut seen = BTreeSet::new();
    let lowers: Vec<Type> = types(&bounds.lower)
        .filter_map(|t| with_solved(cx, t))
        .filter(|t| seen.insert(t.dupe()))
        .collect();
    let mut by_priority: Vec<&(Type, Priority)> = bounds.upper.iter().collect();
    by_priority.sort_by_key(|(_, p)| *p);
    let mut seen = BTreeSet::new();
    let uppers: Vec<Type> = (by_priority.into_iter())
        .filter_map(|(t, _)| with_solved(cx, t))
        .filter(|t| seen.insert(t.dupe()))
        .collect();
    let filter_empty = tparam.default.is_some();
    let merge_lowers = |cx: &mut Context<'cx>| {
        if lowers.is_empty() {
            return None;
        }
        if lowers.len() == 1
            && let TypeInner::UnionT(r, _) = lowers[0].deref()
            && matches!(
                r.desc(false),
                Some(flow_common::reason::VirtualReasonDesc::RTypeAlias(data)) if data.1.is_some()
            )
            && !flow_js_utils::tvar_visitors::has_placeholders(cx, &lowers[0])
            && !(filter_empty
                && union_flatten_list(std::iter::once(lowers[0].dupe())).iter().any(|m| {
                    matches!(m.deref(), TypeInner::DefT(_, d) if matches!(d.deref(), DefTInner::EmptyT))
                }))
        {
            return Some(lowers[0].dupe());
        }
        let has_branch_locs = lowers.iter().any(|t| {
            matches!(
                t.deref(),
                TypeInner::UnionT(_, rep) if rep.branch_locs().is_some()
            )
        });
        if has_branch_locs {
            fn flatten_with_locs(
                t: Type,
                outer_loc: Option<&ALoc>,
                out: &mut Vec<(Type, Option<ALoc>)>,
            ) {
                match t.deref() {
                    TypeInner::UnionT(r, rep) => {
                        let use_inner =
                            outer_loc.is_some_and(|l| rep.branch_locs().is_some() && r.loc() == l);
                        for (m, mloc) in rep.members_with_branch_locs() {
                            let next_loc = if use_inner {
                                mloc.or(outer_loc)
                            } else {
                                outer_loc
                            };
                            flatten_with_locs(m.dupe(), next_loc, out);
                        }
                    }
                    _ => out.push((t, outer_loc.map(Dupe::dupe))),
                }
            }
            let mut flattened = Vec::new();
            for t in lowers.iter().duped() {
                match t.deref() {
                    TypeInner::UnionT(_, rep) if rep.branch_locs().is_some() => {
                        for (m, mloc) in rep.members_with_branch_locs() {
                            flatten_with_locs(m.dupe(), mloc, &mut flattened);
                        }
                    }
                    _ => flatten_with_locs(t, None, &mut flattened),
                }
            }
            let mut seen = BTreeSet::new();
            let filtered: Vec<(Type, Option<ALoc>)> = flattened
                .into_iter()
                .filter(|(t, _)| seen.insert(t.dupe()))
                .filter(|(t, _)| {
                    !(filter_empty
                        && matches!(t.deref(), TypeInner::DefT(_, d)
                                if matches!(d.deref(), DefTInner::EmptyT)))
                })
                .filter(|(t, _)| !flow_js_utils::tvar_visitors::has_placeholders(cx, t))
                .collect();
            if filtered.len() >= 2 && filtered.iter().all(|(_, l)| l.is_some()) {
                let items = filtered
                    .into_iter()
                    .map(|(t, l)| (t, l.expect("checked is_some")))
                    .collect();
                return type_util::union_of_ts_with_branch_locs(
                    reason.dupe(),
                    items,
                    union_rep::UnionKind::ImplicitInstantiationKind,
                )
                .map(|(t, _)| t);
            }
            let filtered: Vec<Type> = filtered.into_iter().map(|(t, _)| t).collect();
            return type_util::union_of_ts_opt(
                reason.dupe(),
                filtered,
                Some(union_rep::UnionKind::ImplicitInstantiationKind),
            );
        }
        // A type that is a member of several lower bounds is one bound.
        let mut seen = BTreeSet::new();
        let filtered: Vec<Type> = union_flatten_list(lowers.iter().duped())
            .into_iter()
            .filter(|t| seen.insert(t.dupe()))
            .filter(|t| {
                !(filter_empty
                    && matches!(t.deref(), TypeInner::DefT(_, d)
                            if matches!(d.deref(), DefTInner::EmptyT)))
            })
            .filter(|t| !flow_js_utils::tvar_visitors::has_placeholders(cx, t))
            .collect();
        type_util::union_of_ts_opt(
            reason.dupe(),
            filtered,
            Some(union_rep::UnionKind::ImplicitInstantiationKind),
        )
    };
    // The upper bounds folded to a common subtype: each replaces the one taken so far if it is a
    // subtype of it. An upper bound of `any` bounds nothing: it replaces none, so that the order of
    // the bounds does not decide the solution.
    let merge_uppers = |cx: &mut Context<'cx>| -> Result<Option<Type>, FlowJsException> {
        let mut acc: Option<Type> = None;
        for t in uppers.iter().duped() {
            acc = Some(match acc {
                Some(prev) if matches!(t.deref(), TypeInner::AnyT(..)) => prev,
                Some(prev)
                    if !(concrete_type_eq::eq_with_env(cx, env, &prev, &t)
                        || type_util::quick_subtype(None::<&mut fn(&Type)>, &t, &prev)
                        || speculative_subtyping_succeeds(
                            cx,
                            env,
                            DepthTrace::dummy_trace(),
                            unknown_use(),
                            &t,
                            &prev,
                        )?) =>
                {
                    prev
                }
                _ => t,
            });
        }
        Ok(acc)
    };
    let merged = match polarity {
        Some(Polarity::Negative) => match merge_uppers(cx)? {
            Some(t) => Some((t, Source::Upper)),
            None => merge_lowers(cx).map(|t| (t, Source::Lower)),
        },
        None | Some(Polarity::Positive | Polarity::Neutral) => match merge_lowers(cx) {
            Some(t) => Some((t, Source::Lower)),
            None => merge_uppers(cx)?.map(|t| (t, Source::Upper)),
        },
    };
    if let Some((t, _)) = &merged {
        log_pinned(cx, tparam, t);
    }
    Ok(merged)
}
