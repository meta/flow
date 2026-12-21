/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! The dynamic scope of a `flow_js` solve.
//!
//! Speculation, type-application expansion and implicit instantiation are
//! nested scopes of the constraint solver, not properties of the file being
//! checked, so they are carried in a [`FlowJsEnv`] threaded through `flow_js`
//! rather than in `Context`. The value is immutable: a nested scope derives a
//! new env, so a scope cannot outlive the call that created it and there is
//! nothing to restore on the way out.
//!
//! The scope stops at the edge of the solver. A checker entry point, a lazily
//! forced tvar, a hint evaluation and a module forcing each start their own
//! solve at [`FlowJsEnv::entry`], so code above `flow_js` sees the default env
//! and calls the plain `foo` rather than the `foo_with_env` it wraps. The one
//! way a live scope reaches that code is a closure the solver calls back
//! *inside* the scope — a speculation case and a `flow_js` helper-trait method
//! — which is why those take an env of their own.

use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::HashMap;
use std::ops::Deref;
use std::rc::Rc;

use dupe::Dupe;
use dupe::IterDupedExt;
use flow_aloc::ALoc;
use flow_aloc::ALocId;
use flow_aloc::ALocSet;
use flow_typing_context::Narrowing;
use flow_typing_errors::error_message::ErrorMessage;
use flow_typing_type::type_::BoundedId;
use flow_typing_type::type_::ConcretizeTData;
use flow_typing_type::type_::DepthTrace;
use flow_typing_type::type_::ImplicitTypeParam;
use flow_typing_type::type_::NominalType;
use flow_typing_type::type_::PlaceholderTData;
use flow_typing_type::type_::SpecState;
use flow_typing_type::type_::SpeculationHintState;
use flow_typing_type::type_::Type;
use flow_typing_type::type_::TypeInner;
use flow_typing_type::type_::UseOp;
use flow_typing_type::type_::eval;
use flow_typing_type::type_::mixed_t;
use flow_typing_type::type_::type_collector::TypeCollector;
use flow_typing_type::type_::union_rep::UnionRep;

#[derive(Debug, Clone)]
pub enum InformationForSynthesisLogging {
    CallInformationForSynthesisLogging {
        lhs_t: Type,
        call_callee_hint_ref: Rc<RefCell<SpeculationHintState>>,
    },
    NoInformationForSynthesisLogging,
}

// Next, a model for "cases." A case serves as the context for a speculative
// match. In other words, while we're trying to execute a flow in speculation
// mode, we use this data structure to record stuff.
//
// A case carries a (local) index that identifies which type we're currently
// considering among the members of a union or intersection type. This is used
// only for error reporting.
#[derive(Debug, Clone)]
pub struct Case {
    pub case_id: i32,
    pub errors: Rc<RefCell<Vec<ErrorMessage<ALoc>>>>,
    pub information_for_synthesis_logging: InformationForSynthesisLogging,
}

/// A branch is a wrapper around a case, that also carries the speculation id of
/// the spec currently being processed.
#[derive(Debug, Clone)]
pub struct Branch {
    pub speculation_id: i32,
    pub case: Case,
}

pub mod type_app_expansion {
    use super::*;

    // Array types function like type applications but are not implemented as such. Unless
    // we decide to unify their implementation with regular typeapps, they need special
    // handling here. Object, intersection, template literal and spread tuple types are
    // counted by where they were written, since a type argument like `{v: T}`, `T & string`,
    // `` `a${T}` `` or `[...T, U]` can grow without a nested type application.
    #[derive(Debug, Clone, Dupe, PartialEq, Eq, PartialOrd, Ord)]
    pub enum Root {
        Type(Type),
        ImplicitTypeArg(Rc<ImplicitTypeParam>),
        Array(ALoc),
        ROArray(ALoc),
        Tuple(ALoc, usize),
        Obj(ALoc),
        Intersection(ALoc),
        TemplateLiteral(ALoc),
        SpreadTuple(ALoc),
    }

    pub type RootSet = BTreeSet<Root>;

    #[derive(Debug, Clone, Copy, Dupe, PartialEq, Eq)]
    pub enum Bound {
        Lower,
        Upper,
        /// Specialized for a type destructor. A spread specializes its first operand this way
        /// but its later operands as lower bounds, within the continuation of the first one, so
        /// these expansions are counted apart from the lower bound ones.
        Destructed,
    }

    #[derive(Debug, Clone)]
    pub struct Entry(pub Type, pub Vec<RootSet>, pub Bound);
}

use type_app_expansion::Bound;
use type_app_expansion::Entry;
use type_app_expansion::RootSet;

/// One entered speculation branch, holding the branches it is nested in.
#[derive(Debug)]
struct SpeculationFrame {
    branch: Branch,
    enclosing: Option<Rc<SpeculationFrame>>,
}

/// One entry of the expansion stack, holding the entries below it.
#[derive(Debug)]
struct TypeAppFrame {
    entry: StackEntry,
    enclosing: Option<Rc<TypeAppFrame>>,
}

#[derive(Debug)]
enum StackEntry {
    TypeApp(Entry),
    /// Where the union or object spread with this id started resolving its parts.
    Parts(i32),
    /// Where the bound of a type with this identity, whose type arguments have these roots
    /// (computed lazily on a second encounter with differing type arguments), started flowing in
    /// its place.
    Bound(BoundedId, OnceCell<Vec<RootSet>>),
    /// Where the search of a prototype chain went on from an instance of the class with this
    /// id, whose type arguments have these roots.
    Instance(ALocId, Vec<RootSet>),
    /// Where evaluating the destructor with this id started, to prevent re-entering a cached
    /// cyclic `EvalT`.
    Eval(eval::Id),
    /// Where resolving the type variable with this id started during an inspection walk, to
    /// prevent re-entering a self-referential alias (`OpenT -> UnionT/TemplateLiteralT -> OpenT`).
    Tvar(i32),
    /// Where inspecting a `TemplateLiteralT` started, to cut cycles even when distinct use-site
    /// lazy tvars or repositioned copies expand to the same `TemplateLiteralT` (e.g.
    /// `type K = 'a' | `${Id<K>}${Id<K>}``).
    TemplateLiteral(Type),
    /// Where structural unification of `(t1, t2)` started, so recursive aliases unified directly
    /// without going through `naive_unify` terminate coinductively.
    Unify(Type, Type),
}

/// One check of a generic value against a type (`PolyT ~> u`), holding the checks it is nested in.
#[derive(Debug)]
struct PolymorphicLowerFrame {
    tparams_loc: ALoc,
    enclosing: Option<Rc<PolymorphicLowerFrame>>,
}

/// Per-solve primitive/template literal check scope. Carries a thread-local unique non-zero `id`
/// included in `constraint_cache` keys so a solve never skips `update_lit_type_from_annot`
/// on a flow cached under a different scope while still getting cache hits within its own scope.
#[derive(Debug)]
struct PrimitiveLiteralChecks {
    id: u32,
    locs: RefCell<ALocSet>,
}

impl PrimitiveLiteralChecks {
    fn new(locs: ALocSet) -> Rc<Self> {
        thread_local! {
            static NEXT_ID: Cell<u32> = const { Cell::new(1) };
        }
        let id = NEXT_ID.with(|cell| {
            let id = cell.get();
            cell.set(if id == u32::MAX { 1 } else { id + 1 });
            id
        });
        Rc::new(Self {
            id,
            locs: RefCell::new(locs),
        })
    }
}

/// A type that a concretization reached, with the env and the depth trace of the flow that
/// reached it, and the use_op of the concretization there, with the frames the flow added to it.
#[derive(Debug, Clone)]
pub struct Reached {
    pub t: Type,
    pub env: FlowJsEnv,
    pub trace: DepthTrace,
    pub use_op: Option<UseOp>,
}

/// A union that a concretization met, whose members its caller flows into the concretization
/// `u` one at a time, each gone on with before the next, as a use flowing in its place goes
/// through the members of a union. Each member flows under the env and at the depth of the flow
/// that met the union, in the windows open there: the flows into the bounds of stuck conditional
/// types and running evaluations, and the type applications the concretization was expanding.
#[derive(Debug, Clone)]
pub struct DeferredUnion {
    pub rep: UnionRep,
    pub u: ConcretizeTData,
    pub env: FlowJsEnv,
    pub trace: DepthTrace,
    pub stuck_bound_flows: Vec<(Rc<NominalType>, Narrowing)>,
    pub running_bound_flows: HashMap<eval::Id, usize>,
    pub expanding_type_apps: Vec<Type>,
}

/// What a concretization reached, in the order reached: a type, or a union whose members are
/// still to flow into it.
#[derive(Debug, Clone)]
pub enum ReachedItem {
    Type(Reached),
    Union(Box<DeferredUnion>),
}

/// The types reached so far by the concretization whose results go to `collector`, holding the
/// concretizations it is nested in, and the speculation branch it runs in.
#[derive(Debug)]
struct ReachedTypes {
    collector: TypeCollector,
    reached: RefCell<ReachedList>,
    enclosing: Option<Rc<ReachedTypes>>,
    speculation: Option<Rc<SpeculationFrame>>,
    /// Whether the concretization leaves the unions it meets to its caller (see
    /// [`FlowJsEnv::defer_union`]).
    defers_unions: bool,
}

/// What a concretization reached, in the order reached. Most concretizations reach a single
/// type, which is kept without a list of its own.
#[derive(Debug, Default)]
pub struct ReachedList {
    first: Option<ReachedItem>,
    rest: Vec<ReachedItem>,
}

impl ReachedList {
    fn push(&mut self, reached: ReachedItem) {
        if self.first.is_none() {
            self.first = Some(reached);
        } else {
            self.rest.push(reached);
        }
    }

    fn for_each_union(&mut self, mut f: impl FnMut(&mut DeferredUnion)) {
        for item in self.first.iter_mut().chain(self.rest.iter_mut()) {
            if let ReachedItem::Union(deferred) = item {
                f(deferred);
            }
        }
    }
}

impl IntoIterator for ReachedList {
    type Item = ReachedItem;
    type IntoIter =
        std::iter::Chain<std::option::IntoIter<ReachedItem>, std::vec::IntoIter<ReachedItem>>;

    fn into_iter(self) -> Self::IntoIter {
        self.first.into_iter().chain(self.rest)
    }
}

/// The environment for `flow_js` related functions. Callers outside the
/// `flow_js` system use [`FlowJsEnv::entry`]; any non-default env out there
/// must be carefully audited (see the module docs for the two ways one can
/// legitimately get there).
///
/// Deriving an env is on the hot path of every entry into the solver, so the
/// scope stacks are shared with the env derived from rather than copied: only
/// entering a scope allocates, and only the single frame it pushes.
#[derive(Debug, Clone, Dupe, Default)]
pub struct FlowJsEnv {
    /// The innermost speculation branch being tried, or [`None`] when we are
    /// not speculating, in which case errors are reported instead of being
    /// deferred to a branch.
    speculation: Option<Rc<SpeculationFrame>>,
    /// The innermost type application being expanded, used to cut off expansion
    /// that would otherwise diverge.
    instantiation_stack: Option<Rc<TypeAppFrame>>,
    /// The innermost check of a generic value against a type, used to cut off checks that would
    /// otherwise recur through the generic value's own type.
    polymorphic_lower_stack: Option<Rc<PolymorphicLowerFrame>>,
    /// Whether an implicit-instantiation solve is ongoing.
    implicit_instantiation: bool,
    /// Primitive/template literal locations checked against a precise type during the
    /// active implicit-instantiation solve (or overloaded call), or [`None`] outside one.
    primitive_literal_checks: Option<Rc<PrimitiveLiteralChecks>>,
    /// Whether placeholders are seen without their bounds, as TypeScript's
    /// restrictive instantiation sees type parameters when it decides that a
    /// conditional type definitely holds.
    restrictive_placeholders: bool,
    /// The bounds of the `infer` types of the conditional type being checked, by the id of the
    /// tvar that stands for each, as template literal types consult them (see
    /// `template_literal_type::flow_matched_placeholder`).
    infer_type_bounds: Option<Rc<BTreeMap<u32, Type>>>,
    /// The innermost concretization under way that records the types it reaches with where it
    /// reached them (see [`FlowJsEnv::reaching_types`]), or [`None`] outside such a
    /// concretization.
    reached_types: Option<Rc<ReachedTypes>>,
}

impl FlowJsEnv {
    /// The env at a checker entry point: not speculating, nothing expanding,
    /// not solving type arguments.
    pub fn entry() -> Self {
        Self::default()
    }

    // ---- speculation ----

    pub fn speculating(&self) -> bool {
        self.speculation.is_some()
    }

    /// The enclosing branches, innermost first.
    fn branches(&self) -> impl Iterator<Item = &Branch> + '_ {
        std::iter::successors(self.speculation.as_deref(), |frame| {
            frame.enclosing.as_deref()
        })
        .map(|frame| &frame.branch)
    }

    /// The innermost branch, identified by its speculation and case ids.
    pub fn speculation_id(&self) -> Option<SpecState> {
        self.speculation.as_ref().map(|frame| SpecState {
            speculation_id: frame.branch.speculation_id,
            case_id: frame.branch.case.case_id,
        })
    }

    /// The speculation ids of the enclosing branches, outermost first.
    pub fn speculation_id_path(&self) -> impl Iterator<Item = i32> + '_ {
        let mut path: Vec<i32> = self
            .branches()
            .map(|branch| branch.speculation_id)
            .collect();
        path.reverse();
        path.into_iter()
    }

    /// Record an error against the innermost branch, to be replayed if that
    /// branch turns out to be the one that wins. A no-op when not speculating.
    pub fn defer_error(&self, msg: ErrorMessage<ALoc>) {
        if let Some(frame) = &self.speculation {
            frame.branch.case.errors.borrow_mut().push(msg);
        }
    }

    /// How many errors the innermost branch has deferred.
    pub fn deferred_error_count(&self) -> usize {
        self.speculation
            .as_ref()
            .map_or(0, |frame| frame.branch.case.errors.borrow().len())
    }

    /// Drop the errors that the innermost branch deferred after the first `count`. To throw away
    /// the errors of a computation that gets redone, take `count` from `deferred_error_count`
    /// before it and call this after it.
    pub fn truncate_deferred_errors(&self, count: usize) {
        if let Some(frame) = &self.speculation {
            frame.branch.case.errors.borrow_mut().truncate(count);
        }
    }

    /// Enter `branch`. What the branch expands is its own business and is
    /// discarded along with the branch, so expansion starts over.
    pub fn with_branch(&self, branch: Branch) -> Self {
        Self {
            speculation: Some(Rc::new(SpeculationFrame {
                branch,
                enclosing: self.speculation.dupe(),
            })),
            instantiation_stack: self.instantiation_stack.dupe(),
            polymorphic_lower_stack: self.polymorphic_lower_stack.dupe(),
            implicit_instantiation: self.implicit_instantiation,
            primitive_literal_checks: self.primitive_literal_checks.dupe(),
            restrictive_placeholders: self.restrictive_placeholders,
            infer_type_bounds: self.infer_type_bounds.dupe(),
            reached_types: self.reached_types.dupe(),
        }
    }

    /// The same env, but not speculating. Use it for a computation whose errors are thrown away,
    /// like a hint. Inside a speculation branch, an error fails the branch or is deferred to it,
    /// so even a thrown-away error would affect the branch.
    pub fn without_speculation(&self) -> Self {
        Self {
            speculation: None,
            ..self.dupe()
        }
    }

    // ---- implicit instantiation ----

    pub fn in_implicit_instantiation(&self) -> bool {
        self.implicit_instantiation
    }

    pub fn solving_implicit_instantiation(&self) -> Self {
        Self {
            implicit_instantiation: true,
            primitive_literal_checks: Some(
                self.primitive_literal_checks
                    .dupe()
                    .unwrap_or_else(|| PrimitiveLiteralChecks::new(ALocSet::new())),
            ),
            ..self.dupe()
        }
    }

    /// Clear the literal-check scope while preserving `implicit_instantiation`, for phases
    /// after `generalize_singletons` that should run under the normal `id == 0` cache scope.
    pub fn without_primitive_literal_checks(&self) -> Self {
        Self {
            primitive_literal_checks: None,
            ..self.dupe()
        }
    }

    /// Derive an env with an isolated literal-check set, preserving `implicit_instantiation`.
    pub fn with_fresh_primitive_literal_checks(&self) -> Self {
        Self {
            primitive_literal_checks: self
                .implicit_instantiation
                .then(|| PrimitiveLiteralChecks::new(ALocSet::new())),
            ..self.dupe()
        }
    }

    /// Derive an env with a private copy of the current literal-check set so speculative
    /// lookups can add checks without mutating `self`.
    pub fn fork_primitive_literal_checks(&self) -> Self {
        Self {
            primitive_literal_checks: if self.implicit_instantiation
                && let Some(checks) = &self.primitive_literal_checks
            {
                Some(PrimitiveLiteralChecks::new(checks.locs.borrow().clone()))
            } else {
                None
            },
            ..self.dupe()
        }
    }

    /// Unique id of the active literal-check scope when recording checks, or `0` outside one.
    pub fn primitive_literal_checks_id(&self) -> u32 {
        if self.implicit_instantiation
            && let Some(checks) = &self.primitive_literal_checks
        {
            checks.id
        } else {
            0
        }
    }

    pub fn record_primitive_literal_check(&self, loc: ALoc) {
        if self.implicit_instantiation
            && let Some(checks) = &self.primitive_literal_checks
        {
            checks.locs.borrow_mut().insert(loc);
        }
    }

    pub fn record_primitive_literal_checks(&self, locs: &ALocSet) {
        if self.implicit_instantiation
            && let Some(checks) = &self.primitive_literal_checks
        {
            checks.locs.borrow_mut().extend(locs.iter().duped());
        }
    }

    pub fn unrecord_primitive_literal_check(&self, loc: &ALoc) {
        if let Some(checks) = &self.primitive_literal_checks {
            checks.locs.borrow_mut().remove(loc);
        }
    }

    pub fn is_primitive_literal_checked(&self, loc: &ALoc) -> bool {
        self.primitive_literal_checks
            .as_ref()
            .is_some_and(|checks| checks.locs.borrow().contains(loc))
    }

    pub fn has_primitive_literal_checks(&self) -> bool {
        self.primitive_literal_checks
            .as_ref()
            .is_some_and(|checks| !checks.locs.borrow().is_empty())
    }

    pub fn take_primitive_literal_checks(&self) -> ALocSet {
        self.primitive_literal_checks
            .as_ref()
            .map_or_else(ALocSet::new, |checks| {
                std::mem::take(&mut *checks.locs.borrow_mut())
            })
    }

    pub fn with_restrictive_placeholders(&self) -> Self {
        Self {
            restrictive_placeholders: true,
            ..self.dupe()
        }
    }

    /// The same env, but seeing placeholders as `any`, as the check that a conditional type
    /// definitely fails does, even when that conditional type is evaluated inside a restrictive
    /// check.
    pub fn without_restrictive_placeholders(&self) -> Self {
        Self {
            restrictive_placeholders: false,
            ..self.dupe()
        }
    }

    pub fn restrictive_placeholders(&self) -> bool {
        self.restrictive_placeholders
    }

    pub fn with_infer_type_bounds(&self, bounds: BTreeMap<u32, Type>) -> Self {
        Self {
            infer_type_bounds: Some(Rc::new(bounds)),
            ..self.dupe()
        }
    }

    /// The bound of the `infer` type that the tvar `id` stands for, if it is one of the conditional
    /// type being checked.
    pub fn infer_type_bound(&self, id: u32) -> Option<&Type> {
        self.infer_type_bounds.as_ref()?.get(&id)
    }

    /// What a use sees a frozen tvar as.
    pub fn placeholder_bound(&self, tvar: &PlaceholderTData) -> Type {
        if self.restrictive_placeholders {
            mixed_t::make(tvar.reason.dupe())
        } else {
            tvar.bound.dupe()
        }
    }

    // ---- type application expansion ----

    /// Detect whether expanding `c<ts>` would loop, given the roots `tss` of
    /// `ts`. Returns the env to expand under, or [`None`] if `limit`
    /// possibly-expanding occurrences of `c` are already on the stack.
    pub fn push_typeapp_unless_loop(
        &self,
        limit: i32,
        side: Bound,
        c: &Type,
        tss: Vec<RootSet>,
    ) -> Option<Self> {
        let expanding = std::iter::successors(self.instantiation_stack.as_deref(), |frame| {
            frame.enclosing.as_deref()
        });
        let mut count = 0;
        for frame in expanding {
            if let StackEntry::TypeApp(Entry(prev_c, prev_tss, prev_side)) = &frame.entry
                && c == prev_c
                && possibly_expanding_targs(prev_tss, &tss)
                && side == *prev_side
            {
                count += 1;
                if count >= limit {
                    return None;
                }
            }
        }
        Some(Self {
            speculation: self.speculation.dupe(),
            instantiation_stack: Some(Rc::new(TypeAppFrame {
                entry: StackEntry::TypeApp(Entry(c.dupe(), tss, side)),
                enclosing: self.instantiation_stack.dupe(),
            })),
            polymorphic_lower_stack: self.polymorphic_lower_stack.dupe(),
            implicit_instantiation: self.implicit_instantiation,
            primitive_literal_checks: self.primitive_literal_checks.dupe(),
            restrictive_placeholders: self.restrictive_placeholders,
            infer_type_bounds: self.infer_type_bounds.dupe(),
            reached_types: self.reached_types.dupe(),
        })
    }

    pub fn push_parts_marker(&self, id: i32) -> Self {
        Self {
            instantiation_stack: Some(Rc::new(TypeAppFrame {
                entry: StackEntry::Parts(id),
                enclosing: self.instantiation_stack.dupe(),
            })),
            ..self.dupe()
        }
    }

    /// Pops the type applications expanded since `push_parts_marker(id)`.
    pub fn pop_to_parts_marker(&self, id: i32) -> Self {
        let mut stack = &self.instantiation_stack;
        while let Some(frame) = stack
            && !matches!(frame.entry, StackEntry::Parts(marker) if marker == id)
        {
            stack = &frame.enclosing;
        }
        Self {
            instantiation_stack: stack.dupe(),
            ..self.dupe()
        }
    }

    /// Detect whether flowing the bound of the type with identity `bounded_id` in its place would
    /// loop, given a lazy root collector `compute_roots` for its type arguments: an opaque type
    /// can be a member of its own upper bound (`D<X>: D<X> | null`). An occurrence counts, like a
    /// type application, when its type arguments are the same or possibly expanding; roots are
    /// only collected when a prior frame on the stack shares the same identity with differing type
    /// arguments. Returns the env to flow the bound under, or [`None`] if `limit` such occurrences
    /// are already flowing their bounds.
    pub fn push_bound_unless_loop(
        &self,
        limit: i32,
        bounded_id: &BoundedId,
        mut compute_roots: impl FnMut(&BoundedId) -> Vec<RootSet>,
    ) -> Option<Self> {
        let expanding = std::iter::successors(self.instantiation_stack.as_deref(), |frame| {
            frame.enclosing.as_deref()
        });
        let mut count = 0;
        let mut curr_tss: Option<Vec<RootSet>> = None;
        for frame in expanding {
            if let StackEntry::Bound(prev, prev_tss) = &frame.entry
                && prev.same_identity(bounded_id)
            {
                let matches = if prev.same_type_args(bounded_id) {
                    true
                } else {
                    let prev_roots = prev_tss.get_or_init(|| compute_roots(prev));
                    let curr_roots = curr_tss.get_or_insert_with(|| compute_roots(bounded_id));
                    possibly_expanding_targs(prev_roots, curr_roots)
                };
                if matches {
                    count += 1;
                    if count >= limit {
                        return None;
                    }
                }
            }
        }
        let cell = match curr_tss {
            Some(tss) => OnceCell::from(tss),
            None => OnceCell::new(),
        };
        Some(Self {
            instantiation_stack: Some(Rc::new(TypeAppFrame {
                entry: StackEntry::Bound(bounded_id.clone(), cell),
                enclosing: self.instantiation_stack.dupe(),
            })),
            ..self.dupe()
        })
    }

    /// Detect whether going on up the prototype chain from an instance of the class `class_id`,
    /// given the roots `tss` of its type arguments, would loop: classes can extend each other with
    /// ever larger type arguments (`declare class A<T> extends B<Array<T>>`, `declare class B<T>
    /// extends A<Array<T>>`), which a search of the chain, and the checks it makes on the way,
    /// would follow forever. An occurrence counts, like a type application, when its type
    /// arguments are possibly expanding. Returns the env to go on under, or [`None`] if `limit`
    /// such occurrences are already on the stack.
    pub fn push_instance_unless_loop(
        &self,
        limit: i32,
        class_id: &ALocId,
        tss: Vec<RootSet>,
    ) -> Option<Self> {
        let expanding = std::iter::successors(self.instantiation_stack.as_deref(), |frame| {
            frame.enclosing.as_deref()
        });
        let mut count = 0;
        for frame in expanding {
            if let StackEntry::Instance(prev_id, prev_tss) = &frame.entry
                && prev_id == class_id
                && possibly_expanding_targs(prev_tss, &tss)
            {
                count += 1;
                if count >= limit {
                    return None;
                }
            }
        }
        Some(Self {
            instantiation_stack: Some(Rc::new(TypeAppFrame {
                entry: StackEntry::Instance(class_id.dupe(), tss),
                enclosing: self.instantiation_stack.dupe(),
            })),
            ..self.dupe()
        })
    }

    /// Whether the destructor `id` is already being evaluated on the active expansion stack.
    pub fn is_eval_active(&self, id: &eval::Id) -> bool {
        std::iter::successors(self.instantiation_stack.as_deref(), |frame| {
            frame.enclosing.as_deref()
        })
        .any(|frame| matches!(&frame.entry, StackEntry::Eval(prev_id) if prev_id == id))
    }

    /// Detect whether structurally unifying `(t1, t2)` again would loop on recursive type aliases.
    /// Returns the env to unify under, or [`None`] if `(t1, t2)` (in this order) is already on
    /// the stack.
    pub fn push_unify_unless_loop(&self, t1: &Type, t2: &Type) -> Option<Self> {
        let active = std::iter::successors(self.instantiation_stack.as_deref(), |frame| {
            frame.enclosing.as_deref()
        })
        .any(|frame| {
            matches!(
                &frame.entry,
                StackEntry::Unify(a, b) if a.ptr_eq(t1) && b.ptr_eq(t2)
            )
        });
        if active {
            return None;
        }
        Some(Self {
            instantiation_stack: Some(Rc::new(TypeAppFrame {
                entry: StackEntry::Unify(t1.dupe(), t2.dupe()),
                enclosing: self.instantiation_stack.dupe(),
            })),
            ..self.dupe()
        })
    }

    /// Detect whether evaluating the destructor `id` again would loop on a cached cyclic `EvalT`.
    /// Returns the env to evaluate under, or [`None`] if `id` is already on the stack.
    pub fn push_eval_unless_loop(&self, id: &eval::Id) -> Option<Self> {
        if self.is_eval_active(id) {
            return None;
        }
        Some(Self {
            instantiation_stack: Some(Rc::new(TypeAppFrame {
                entry: StackEntry::Eval(id.dupe()),
                enclosing: self.instantiation_stack.dupe(),
            })),
            ..self.dupe()
        })
    }

    /// Whether the type variable `id` is already being resolved on the active expansion stack.
    pub fn is_tvar_active(&self, id: i32) -> bool {
        std::iter::successors(self.instantiation_stack.as_deref(), |frame| {
            frame.enclosing.as_deref()
        })
        .any(|frame| matches!(frame.entry, StackEntry::Tvar(prev_id) if prev_id == id))
    }

    /// Push a type variable `id` already verified to be inactive on the stack.
    pub fn push_tvar_unchecked(&self, id: i32) -> Self {
        Self {
            instantiation_stack: Some(Rc::new(TypeAppFrame {
                entry: StackEntry::Tvar(id),
                enclosing: self.instantiation_stack.dupe(),
            })),
            ..self.dupe()
        }
    }

    /// Whether a bound frame with the exact same identity and type arguments is already active.
    pub fn is_exact_bound_active(&self, bounded_id: &BoundedId) -> bool {
        std::iter::successors(self.instantiation_stack.as_deref(), |frame| {
            frame.enclosing.as_deref()
        })
        .any(|frame| {
            matches!(
                &frame.entry,
                StackEntry::Bound(prev, _)
                    if prev.same_identity(bounded_id) && prev.same_type_args(bounded_id)
            )
        })
    }

    /// Detect whether resolving the type variable `id` again would loop through a self-referential
    /// alias. Returns the env to continue under, or [`None`] if `id` is already on the stack.
    pub fn push_tvar_unless_loop(&self, id: i32) -> Option<Self> {
        if self.is_tvar_active(id) {
            return None;
        }
        Some(self.push_tvar_unchecked(id))
    }

    /// Detect whether inspecting `t` (`TemplateLiteralT`) again would loop through a
    /// self-referential template literal type, including repositioned copies with identical
    /// quasis and placeholder pointers.
    pub fn push_template_literal_unless_loop(&self, t: &Type) -> Option<Self> {
        let same_template = |a: &Type, b: &Type| {
            if a.ptr_eq(b) {
                return true;
            }
            match (a.deref(), b.deref()) {
                (
                    TypeInner::TemplateLiteralT {
                        quasis: qa,
                        types: ta,
                        ..
                    },
                    TypeInner::TemplateLiteralT {
                        quasis: qb,
                        types: tb,
                        ..
                    },
                ) => {
                    qa == qb
                        && ta.len() == tb.len()
                        && ta.iter().zip(tb.iter()).all(|(x, y)| x.ptr_eq(y))
                }
                _ => false,
            }
        };
        let active = std::iter::successors(self.instantiation_stack.as_deref(), |frame| {
            frame.enclosing.as_deref()
        })
        .any(|frame| matches!(&frame.entry, StackEntry::TemplateLiteral(prev) if same_template(prev, t)));
        if active {
            return None;
        }
        Some(Self {
            instantiation_stack: Some(Rc::new(TypeAppFrame {
                entry: StackEntry::TemplateLiteral(t.dupe()),
                enclosing: self.instantiation_stack.dupe(),
            })),
            ..self.dupe()
        })
    }

    /// Detect whether checking the generic value declared at `tparams_loc` against a type would
    /// loop. Returns the env to check under, or [`None`] if `limit` checks of a generic value
    /// declared there are already on the stack. With
    ///
    ///   declare class Thenable<T> {
    ///     then<U>(f: (T) => U): Thenable<U>;
    ///   }
    ///
    /// checking a `Thenable<number>` against the `Promise` interface checks `then` against
    /// `Promise`'s `then`, whose return type is a `Thenable` checked against a `Promise` again.
    pub fn push_polymorphic_lower_unless_loop(
        &self,
        limit: i32,
        tparams_loc: &ALoc,
    ) -> Option<Self> {
        let checking = std::iter::successors(self.polymorphic_lower_stack.as_deref(), |frame| {
            frame.enclosing.as_deref()
        });
        let mut count = 0;
        for frame in checking {
            if frame.tparams_loc == *tparams_loc {
                count += 1;
                if count >= limit {
                    return None;
                }
            }
        }
        Some(Self {
            polymorphic_lower_stack: Some(Rc::new(PolymorphicLowerFrame {
                tparams_loc: tparams_loc.dupe(),
                enclosing: self.polymorphic_lower_stack.dupe(),
            })),
            ..self.dupe()
        })
    }

    /// Force a signature tvar's thunk: neither the enclosing speculation nor
    /// the enclosing expansion applies to it.
    pub fn signature_tvar_env(&self) -> Self {
        Self {
            speculation: None,
            instantiation_stack: None,
            polymorphic_lower_stack: None,
            implicit_instantiation: self.implicit_instantiation,
            primitive_literal_checks: None,
            restrictive_placeholders: false,
            infer_type_bounds: None,
            reached_types: None,
        }
    }

    // ---- reached types ----

    pub fn is_reaching_collector(&self, collector: &TypeCollector) -> bool {
        self.reached_types
            .as_ref()
            .is_some_and(|frame| frame.collector == *collector)
    }

    /// Derive the env of a concretization whose results go to `collector` and are recorded with
    /// the env and the depth trace of the flow that reached each, for a caller that goes on with
    /// each result there, as a use flowing in its place would: under the type application
    /// expansions that produced it, which cut off a type that expands back into itself. With
    /// `defers_unions`, the concretization leaves the unions it meets to its caller (see
    /// [`FlowJsEnv::defer_union`]); without, it flows their members at once.
    pub fn reaching_types(&self, collector: &TypeCollector, defers_unions: bool) -> Self {
        Self {
            reached_types: Some(Rc::new(ReachedTypes {
                collector: collector.dupe(),
                reached: RefCell::new(ReachedList::default()),
                enclosing: self.reached_types.dupe(),
                speculation: self.speculation.dupe(),
                defers_unions,
            })),
            ..self.dupe()
        }
    }

    /// Record that the concretization whose results go to `collector` reached `t` under this env,
    /// at the depth `trace`, with its use_op `use_op` there. Its caller goes on with `t` inside the
    /// concretizations that one is nested in, which a type reached in a nested one can be handed
    /// back to, and in the speculation branch that one runs in: a branch entered within the
    /// concretization has ended by the time the caller goes on.
    pub fn add_reached_type(
        &self,
        collector: &TypeCollector,
        t: Type,
        trace: DepthTrace,
        use_op: Option<UseOp>,
    ) {
        let mut reached_types = &self.reached_types;
        while let Some(frame) = reached_types {
            if frame.collector == *collector {
                frame.reached.borrow_mut().push(ReachedItem::Type(Reached {
                    t,
                    env: Self {
                        reached_types: frame.enclosing.dupe(),
                        speculation: frame.speculation.dupe(),
                        ..self.dupe()
                    },
                    trace,
                    use_op,
                }));
                return;
            }
            reached_types = &frame.enclosing;
        }
    }

    /// Record that the concretization whose results go to `collector` met a union under this env,
    /// whose members its caller flows into it (see [`DeferredUnion`]), with `deferred` given this
    /// env. The env records in the concretization's record only once the union is taken from it
    /// (see [`FlowJsEnv::take_reached_types`]), so that the record never holds itself. Records
    /// nothing, and returns false, outside a concretization that defers unions, or within a
    /// speculation branch entered within it, which has ended by the time the caller goes on: the
    /// members flow at once there.
    pub fn defer_union(
        &self,
        collector: &TypeCollector,
        deferred: impl FnOnce(Self) -> DeferredUnion,
    ) -> bool {
        let mut reached_types = &self.reached_types;
        while let Some(frame) = reached_types {
            if frame.collector == *collector {
                let same_branch = match (&frame.speculation, &self.speculation) {
                    (None, None) => true,
                    (Some(a), Some(b)) => Rc::ptr_eq(a, b),
                    _ => false,
                };
                if !frame.defers_unions || !same_branch {
                    return false;
                }
                let env = Self {
                    reached_types: frame.enclosing.dupe(),
                    ..self.dupe()
                };
                frame
                    .reached
                    .borrow_mut()
                    .push(ReachedItem::Union(Box::new(deferred(env))));
                return true;
            }
            reached_types = &frame.enclosing;
        }
        false
    }

    /// The types recorded under the env derived by `reaching_types`, in the order reached. The
    /// members of a deferred union taken with them record what they reach in the same record.
    pub fn take_reached_types(&self) -> ReachedList {
        let Some(reached_types) = &self.reached_types else {
            return ReachedList::default();
        };
        let mut reached = std::mem::take(&mut *reached_types.reached.borrow_mut());
        reached.for_each_union(|deferred| deferred.env.reached_types = self.reached_types.dupe());
        reached
    }
}

// Say that targs are possibly expanding when, given previous targs and
// current targs, each previously non-empty targ is contained in the
// corresponding current targ.
fn possibly_expanding_targs(prev_tss: &[RootSet], tss: &[RootSet]) -> bool {
    let mut seen_nonempty_prev_ts = false;
    let mut prev_iter = prev_tss.iter();
    let mut curr_iter = tss.iter();

    loop {
        match (prev_iter.next(), curr_iter.next()) {
            (Some(prev_ts), Some(ts)) => {
                // if prev_ts is not a subset of ts, we have found a counterexample
                // and we can bail out
                if !prev_ts.is_subset(ts) {
                    return false;
                }
                // otherwise, we recurse on the remaining targs, updating the bit
                seen_nonempty_prev_ts = seen_nonempty_prev_ts || !prev_ts.is_empty();
            }
            // we have found no counterexamples, so it comes down to whether we've
            // seen any non-empty prev_ts
            (None, None) => return seen_nonempty_prev_ts,
            // something's wrong around arities, but that's not our problem, so bail out
            _ => return false,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use flow_typing_type::type_::DepthTrace;
    use flow_typing_type::type_::locationless;
    use flow_typing_type::type_::type_collector::TypeCollector;

    use super::Branch;
    use super::Case;
    use super::FlowJsEnv;
    use super::InformationForSynthesisLogging;
    use super::ReachedItem;

    #[test]
    fn reached_type_handed_back_to_enclosing_concretization() {
        let outer = TypeCollector::create();
        let inner = TypeCollector::create();
        let outer_env = FlowJsEnv::entry().reaching_types(&outer, true);
        let inner_env = outer_env.reaching_types(&inner, true);
        inner_env.add_reached_type(
            &inner,
            locationless::mixed_t::t(),
            DepthTrace::dummy_trace(),
            None,
        );
        let [ReachedItem::Type(reached)] = <[ReachedItem; 1]>::try_from(
            inner_env
                .take_reached_types()
                .into_iter()
                .collect::<Vec<_>>(),
        )
        .expect("the inner concretization should have reached one type") else {
            panic!("the inner concretization should have reached a type");
        };
        // The caller of the inner concretization goes on inside the outer one.
        reached
            .env
            .add_reached_type(&outer, reached.t, reached.trace, reached.use_op);
        assert_eq!(
            outer_env.take_reached_types().into_iter().count(),
            1,
            "the type handed back should be recorded by the outer concretization"
        );
    }

    #[test]
    fn reached_type_goes_on_outside_branch_entered_in_concretization() {
        let collector = TypeCollector::create();
        let env = FlowJsEnv::entry().reaching_types(&collector, true);
        env.with_branch(Branch {
            speculation_id: 1,
            case: Case {
                case_id: 0,
                errors: Rc::new(RefCell::new(Vec::new())),
                information_for_synthesis_logging:
                    InformationForSynthesisLogging::NoInformationForSynthesisLogging,
            },
        })
        .add_reached_type(
            &collector,
            locationless::mixed_t::t(),
            DepthTrace::dummy_trace(),
            None,
        );
        let [ReachedItem::Type(reached)] =
            <[ReachedItem; 1]>::try_from(env.take_reached_types().into_iter().collect::<Vec<_>>())
                .expect("the concretization should have reached one type")
        else {
            panic!("the concretization should have reached a type");
        };
        assert!(
            !reached.env.speculating(),
            "the branch has ended by the time the caller goes on with the type"
        );
    }
}
