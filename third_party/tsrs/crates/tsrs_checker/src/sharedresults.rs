//! Finished declaration results shared between checkers (`TSRS_SHARED_RESULTS`; on in one-shot `--fast` compilations,
//! off elsewhere; notes/design-shared-results.md).
//!
//! Every checker computes the types of the declarations its files reach, so on t3code a checker that starts on a file
//! like `binCli.ts` spends about a second building types that other checkers have already built (the trace in the
//! note: 77% of that second is declarations another checker had finished first). This prototype
//! covers one narrow category: the type of a top-level `const`/`let`/`var` without a type annotation, in a TypeScript
//! file, when the type is made only of declaration-anchored types: intrinsic and string or number literal types,
//! references to declared classes and interfaces and to tuple targets (not deferred) with such arguments, and unions
//! of those without an alias or origin.
//!
//! - **Publish.** A checker that computes such a type wraps the computation in a transparent flow memo frame
//!   (flowmemo.rs). If the frame saw no transient state older than itself (an in-progress or circular resolution, a
//!   resolving signature, a loop label, a `flowTypeCache` entry), and the computation added no diagnostic, met no
//!   circularity and reported no TS2590, the result is a function of the program, not of this checker's history. It
//!   is described in post order (`Desc`) and put in a process-wide store keyed by the program and the declaration.
//! - **Import.** A checker about to compute the type of a declaration that is in the store, and not in progress on its
//!   own resolution stack, builds the type from the description with its own constructors instead: declared types of
//!   the anchoring declarations, `createTypeReference`, literal types and `getUnionType`, all of which intern. It
//!   ends at the same object its own computation would have ended at, since that computation would have built the
//!   same interned types; shadow mode checks exactly that.
//! - **Not copied:** everything else the computation would have done in this checker: the types of the declarations
//!   and expressions it went through, node links, relation and instantiation cache entries, the intermediate types.
//!   They are computed again if and when this checker needs them, later than in a sequential history, so this
//!   checker's creation order is no longer one that a single sequential checker could have had. Type ids reach
//!   output in two places (the note's section on exactness); the gates measure whether that changes any output.
//!
//! A one-shot `--fast` compilation imports unless `TSRS_SHARED_RESULTS=0`; `=1` imports in any program, `=shadow`
//! computes every time and, when the store had the declaration before the computation started, builds the description
//! too and panics unless both are the same type. Off under Go-compatible history and in a program whose checker pool
//! has one checker, whatever the variable says. `TSRS_SHARED_RESULTS_LOG=1` prints each publishing decision on stderr;
//! `TSRS_SHARED_RESULTS_STATS=1` prints the totals at exit (shadow mode prints nothing unless asked, so outputs
//! compare).

use crate::*;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SharedResultsMode {
    Off,
    On,
    Shadow,
}

/// Set by the CLI for a one-shot `--fast` compilation (`Checker::enable_shared_results_by_default`).
static ON_BY_DEFAULT: AtomicBool = AtomicBool::new(false);

/// `TSRS_SHARED_RESULTS` when it names a mode; unset or any other value leaves the default.
fn env_override() -> Option<SharedResultsMode> {
    static MODE: OnceLock<Option<SharedResultsMode>> = OnceLock::new();
    *MODE.get_or_init(|| match std::env::var("TSRS_SHARED_RESULTS").as_deref() {
        Ok("1" | "on") => Some(SharedResultsMode::On),
        Ok("shadow") => Some(SharedResultsMode::Shadow),
        Ok("0" | "off") => Some(SharedResultsMode::Off),
        _ => None,
    })
}

fn configured_mode() -> SharedResultsMode {
    // Relaxed: set before the program and its checkers exist.
    env_override().unwrap_or(if ON_BY_DEFAULT.load(Ordering::Relaxed) {
        SharedResultsMode::On
    } else {
        SharedResultsMode::Off
    })
}

/// The program whose checkers use the store, and how many of them are alive (`join`).
static ACTIVE: Mutex<(usize, usize)> = Mutex::new((0, 0));

/// The program whose checker pool has a single checker (`Checker::note_shared_results_checker_count`), 0 if none.
static ONE_CHECKER_PROGRAM: AtomicUsize = AtomicUsize::new(0);

fn program_addr(program: &'static dyn Program) -> usize {
    std::ptr::from_ref(program).cast::<()>() as usize
}

/// Held by a checker that uses the store; dropping the last one lets the next program start with an empty store.
pub struct Guard;

impl Drop for Guard {
    fn drop(&mut self) {
        let mut active = ACTIVE.lock().unwrap();
        active.1 -= 1;
    }
}

/// A checker's bookkeeping for the store, behind one pointer so that the checker grows by little while the prototype is
/// off. `events`, `reentry_min` and `loop_serial` are written at the flow memo's taint sites in every mode.
pub struct Track {
    /// Which flow memo taint sources fired (bits below).
    pub(crate) events: u8,
    /// The call nodes whose signatures are being resolved, innermost last (sharing on or in shadow mode).
    pub(crate) resolving_calls: Vec<P<Node>>,
    /// The lowest `resolving_calls` index re-entered (`usize::MAX`: none).
    pub(crate) reentry_min: usize,
    /// The oldest flow loop stack serial whose in-process types were read (`u32::MAX`: none).
    pub(crate) loop_serial: u32,
    /// Keeps this checker's program the store's while the checker lives; held for its drop.
    _guard: Option<Guard>,
}

impl Track {
    fn boxed(guard: Option<Guard>) -> Box<Self> {
        Box::new(Self {
            events: 0,
            resolving_calls: Vec::new(),
            reentry_min: usize::MAX,
            loop_serial: u32::MAX,
            _guard: guard,
        })
    }
}

/// The mode for a checker of `program` created now, and the bookkeeping it keeps while it lives. One program at a time
/// uses the store, which is keyed by declaration addresses: the first checker of a program after every checker of
/// the previous one is gone empties it; a checker of a second program alive at the same time gets `Off`. Checkers
/// that are never dropped keep their program's store, so later programs in the process run without sharing.
pub fn join(program: &'static dyn Program) -> (SharedResultsMode, Box<Track>) {
    let mode = configured_mode();
    let addr = program_addr(program);
    // Relaxed: the pool sets it before it creates the program's checkers.
    if tsrs_core::compat::go_compatible_history()
        || mode == SharedResultsMode::Off
        || ONE_CHECKER_PROGRAM.load(Ordering::Relaxed) == addr
    {
        return (SharedResultsMode::Off, Track::boxed(None));
    }
    let mut active = ACTIVE.lock().unwrap();
    if active.1 == 0 {
        for shard in &store().shards {
            shard.lock().unwrap().clear();
        }
        active.0 = addr;
    } else if active.0 != addr {
        return (SharedResultsMode::Off, Track::boxed(None));
    }
    active.1 += 1;
    (mode, Track::boxed(Some(Guard)))
}

fn log_on() -> bool {
    static LOG: OnceLock<bool> = OnceLock::new();
    *LOG.get_or_init(|| {
        std::env::var("TSRS_SHARED_RESULTS_LOG").is_ok_and(|v| !v.is_empty() && v != "0")
    })
}

fn stats_on() -> bool {
    static STATS: OnceLock<bool> = OnceLock::new();
    *STATS.get_or_init(|| {
        std::env::var("TSRS_SHARED_RESULTS_STATS").is_ok_and(|v| !v.is_empty() && v != "0")
    })
}

/// One node of a description, in post order: arguments and members index earlier nodes.
enum Desc {
    Intrinsic(u8),
    String {
        value: Box<str>,
        fresh: bool,
    },
    Number {
        value: f64,
        fresh: bool,
    },
    /// The declared type of the class or interface declared at `declaration` (no type parameters).
    Declared {
        declaration: P<Node>,
    },
    Reference {
        declaration: P<Node>,
        args: Box<[u32]>,
    },
    /// A reference to the tuple target with these element infos (their labels are declarations) and readonly flag.
    Tuple {
        infos: Box<[TupleElementInfo]>,
        readonly: bool,
        args: Box<[u32]>,
    },
    Union {
        members: Box<[u32]>,
    },
}

#[derive(Clone)]
enum Entry {
    Desc(Arc<[Desc]>),
    /// Computed, but not describable or not clean: nobody needs to try again.
    No,
}

const SHARDS: usize = 64;

type Shard = Mutex<FxHashMap<(usize, usize), Entry>>;

struct Store {
    shards: Vec<Shard>,
}

fn store() -> &'static Store {
    static STORE: OnceLock<Store> = OnceLock::new();
    STORE.get_or_init(|| Store {
        shards: std::iter::repeat_with(|| Mutex::new(FxHashMap::default())).take(SHARDS).collect(),
    })
}

impl Store {
    fn shard(&self, key: (usize, usize)) -> &Shard {
        &self.shards[(key.1 >> 3).wrapping_mul(0x9E37_79B9) % SHARDS]
    }
    fn get(&self, key: (usize, usize)) -> Option<Entry> {
        self.shard(key).lock().unwrap().get(&key).cloned()
    }
    fn put(&self, key: (usize, usize), entry: Entry) {
        self.shard(key).lock().unwrap().entry(key).or_insert(entry);
    }
}

/// `Track::events` bits, one per flow memo taint source: 1 and 2 a re-entered call resolution, 4 an emptiness
/// answer read before the type's members were resolved, 8 the flow depth limit, 16 a reduce label, 32 the inlining
/// level, 64 a flow loop's in-process types, 128 a resolution cycle.
const HISTORY_FLOW_DEPTH: u8 = 8;
const HISTORY_FLOW_LIMITS: u8 = 8 | 32;

static IMPORTED: AtomicU64 = AtomicU64::new(0);
static PUBLISHED: AtomicU64 = AtomicU64::new(0);
static NOT_CLEAN: AtomicU64 = AtomicU64::new(0);
static NOT_DESCRIBABLE: AtomicU64 = AtomicU64::new(0);
static SHADOW_SAME: AtomicU64 = AtomicU64::new(0);
static BUILD_FAILED: AtomicU64 = AtomicU64::new(0);

fn count(c: &AtomicU64) {
    if stats_on() {
        // Relaxed: a statistic, read once at exit after the checker threads are joined.
        c.fetch_add(1, Ordering::Relaxed);
    }
}

/// What `shared_results_enter` decided.
pub enum SharedEnter {
    /// Not an eligible declaration: the worker computes it, nothing to do after.
    Plain,
    /// From the store.
    Imported(P<Type>),
    /// The worker computes it, then `shared_results_exit` gets this.
    Compute(Box<Pending>),
}

pub struct Pending {
    declaration: P<Node>,
    key: (usize, usize),
    found: Option<Entry>,
    before: Effects,
    events_before: u8,
    reentry_before: usize,
    loop_before: u32,
    calls_before: usize,
    inline_before: u32,
    serial_before: u32,
    frame: crate::flowmemo::FlowFrame,
}

/// What a computation must leave unchanged to be published (module docs).
#[derive(PartialEq, Eq, Clone, Copy)]
struct Effects {
    diagnostics: u32,
    cycles: u32,
    too_complex: u32,
}

impl Checker {
    fn shared_results_effects(&self) -> Effects {
        Effects {
            diagnostics: self.diagnostic_adds,
            cycles: self.resolution_cycles,
            too_complex: self.too_complex_reports,
        }
    }

    fn shared_results_intrinsics(&self) -> [P<Type>; 20] {
        [
            self.any_type,
            self.unknown_type,
            self.undefined_type,
            self.undefined_widening_type,
            self.missing_type,
            self.optional_type,
            self.null_type,
            self.null_widening_type,
            self.string_type,
            self.number_type,
            self.bigint_type,
            self.regular_false_type,
            self.false_type,
            self.regular_true_type,
            self.true_type,
            self.boolean_type,
            self.es_symbol_type,
            self.void_type,
            self.never_type,
            self.non_primitive_type,
        ]
    }

    fn shared_results_eligible(declaration: P<Node>) -> bool {
        if !ast::is_variable_declaration(declaration)
            || declaration.type_node().is_some()
            || declaration.initializer().is_none()
            || ast::is_in_js_file(declaration)
        {
            return false;
        }
        let Some(list) = declaration.parent().filter(|&n| ast::is_variable_declaration_list(n))
        else {
            return false;
        };
        let Some(statement) = list.parent().filter(|&n| ast::is_variable_statement(n)) else {
            return false;
        };
        statement.parent().is_some_and(|container| {
            ast::is_source_file(container) || ast::is_module_block(container)
        })
    }

    fn shared_results_key(&self, declaration: P<Node>) -> (usize, usize) {
        // One program at a time uses the store (`join`); the program is in the key as a second guard.
        (std::ptr::from_ref(self.program).cast::<()>() as usize, declaration.addr())
    }

    /// Before `getTypeOfVariableOrParameterOrProperty`'s worker computes the type of `symbol`: the type from the store
    /// when it has one (on mode), otherwise what `shared_results_exit` needs after the worker (eligible declarations).
    /// The worker keeps its single call site, as without the prototype.
    #[inline(never)]
    pub(crate) fn shared_results_enter(&mut self, symbol: P<Symbol>) -> SharedEnter {
        let declaration = match symbol.value_declaration() {
            Some(d) if Self::shared_results_eligible(d) => d,
            _ => return SharedEnter::Plain,
        };
        let key = self.shared_results_key(declaration);
        let found = store().get(key);
        if self.shared_results == SharedResultsMode::On
            && let Some(Entry::Desc(desc)) = &found
            && !self.shared_results_resolving(symbol)
        {
            if let Some(t) = self.shared_results_build(desc) {
                count(&IMPORTED);
                return SharedEnter::Imported(t);
            }
            count(&BUILD_FAILED);
        }
        let before = self.shared_results_effects();
        let events_before = std::mem::take(&mut self.shared_track.events);
        let reentry_before = std::mem::replace(&mut self.shared_track.reentry_min, usize::MAX);
        let loop_before = std::mem::replace(&mut self.shared_track.loop_serial, u32::MAX);
        let calls_before = self.shared_track.resolving_calls.len();
        let inline_before = self.inline_level;
        let serial_before = self.flow_memo.source_now();
        let frame = self.flow_frame_begin();
        SharedEnter::Compute(Box::new(Pending {
            declaration,
            key,
            found,
            before,
            events_before,
            reentry_before,
            loop_before,
            calls_before,
            inline_before,
            serial_before,
            frame,
        }))
    }

    /// After the worker computed `t` for an eligible declaration: decide whether the computation was clean, compare
    /// with the store in shadow mode, publish.
    #[inline(never)]
    pub(crate) fn shared_results_exit(&mut self, symbol: P<Symbol>, pending: Pending, t: P<Type>) {
        let Pending {
            declaration,
            key,
            found,
            before,
            events_before,
            reentry_before,
            loop_before,
            calls_before,
            inline_before,
            serial_before,
            frame,
        } = pending;
        // Transparent: what the computation did reaches the enclosing frames as if this frame had not been begun.
        let (_transient, _height, flags) = self.flow_memo.end_transparent(frame);
        let after = self.shared_results_effects();
        let track = &mut *self.shared_track;
        let events = track.events;
        track.events |= events_before;
        let reentry = track.reentry_min;
        track.reentry_min = reentry_before.min(reentry);
        let loop_serial = track.loop_serial;
        track.loop_serial = loop_before.min(loop_serial);
        // The flow memo's transient taint is stricter than this needs: it also counts state that began inside this
        // computation. Only what began before it makes the result depend on this checker's history.
        let unclean = if reentry < calls_before {
            Some("not clean: re-entered an outer call")
        } else if loop_serial < serial_before {
            Some("not clean: outer flow loop")
        } else if events & HISTORY_FLOW_LIMITS != 0
            && (inline_before > 0 || events & HISTORY_FLOW_DEPTH != 0)
        {
            Some("not clean: flow depth or inlining limit")
        } else if flags & crate::flowmemo::FLAG_TYPE_CACHE != 0 {
            Some("not clean: flow type cache")
        } else if after.diagnostics != before.diagnostics {
            Some("not clean: diagnostics")
        } else if after.cycles != before.cycles {
            Some("not clean: circularity")
        } else if after.too_complex != before.too_complex {
            Some("not clean: TS2590")
        } else {
            None
        };
        let clean = unclean.is_none();
        if let Some(Entry::Desc(desc)) = &found
            && self.shared_results == SharedResultsMode::Shadow
        {
            match self.shared_results_build(desc) {
                Some(built) if built == t => count(&SHADOW_SAME),
                built => {
                    let name = symbol.name();
                    let file = ast::get_source_file_of_node(declaration)
                        .map_or("?", |f| f.get().file_name());
                    let local = self.type_to_string_exported(t);
                    let other = built.map_or_else(
                        || "(not buildable)".to_string(),
                        |b| self.type_to_string_exported(b),
                    );
                    panic!(
                        "TSRS_SHARED_RESULTS=shadow: the type of `{name}` ({file}) computed here is `{local}` (id {:?}), the shared description builds `{other}` (id {:?}); clean here: {clean}",
                        t.id,
                        built.map(|b| b.id)
                    );
                }
            }
            return;
        }
        if found.is_none() {
            // Not clean depends on this checker's history: another checker's computation may still publish it.
            // Not describable depends on the type only.
            let outcome = if let Some(reason) = unclean {
                count(&NOT_CLEAN);
                Err(reason)
            } else {
                match self.shared_results_describe(t) {
                    Ok(desc) => {
                        count(&PUBLISHED);
                        store().put(key, Entry::Desc(desc.into()));
                        Ok(())
                    }
                    Err(reason) => {
                        count(&NOT_DESCRIBABLE);
                        store().put(key, Entry::No);
                        Err(reason)
                    }
                }
            };
            if log_on() {
                let file =
                    ast::get_source_file_of_node(declaration).map_or("?", |f| f.get().file_name());
                eprintln!(
                    "tsrs: shared results: {} {} {file}: {:?} events {events:#04x}",
                    symbol.name(),
                    t.id.0,
                    outcome
                );
            }
        }
    }

    /// `getResolvedSignature` starts resolving `node` (sharing on or in shadow mode).
    #[inline(never)]
    pub(crate) fn shared_results_call_enter(&mut self, node: P<Node>) {
        self.shared_track.resolving_calls.push(node);
    }

    #[inline(never)]
    pub(crate) fn shared_results_call_exit(&mut self) {
        self.shared_track.resolving_calls.pop();
    }

    /// A call whose signature is being resolved was asked for again (`getResolvedSignature`,
    /// `getContextualTypeForArgumentAtIndex`): remember how far out it is.
    #[cold]
    #[inline(never)]
    pub(crate) fn note_call_reentry(&mut self, node: P<Node>) {
        if self.shared_results != SharedResultsMode::Off {
            let track = &mut *self.shared_track;
            let at = track.resolving_calls.iter().rposition(|&n| n == node).unwrap_or(0);
            track.reentry_min = track.reentry_min.min(at);
        }
    }

    /// Whether the type of `symbol` is being resolved on this checker's stack (then the normal path reports the cycle).
    fn shared_results_resolving(&self, symbol: P<Symbol>) -> bool {
        self.type_resolutions.iter().any(|r| {
            r.target == TypeSystemEntity::Symbol(symbol)
                && r.property_name == TypeSystemPropertyName::Type
        })
    }

    /// The post-order description of `t`, or what part of it is outside the category.
    fn shared_results_describe(&mut self, t: P<Type>) -> Result<Vec<Desc>, &'static str> {
        let mut out = Vec::new();
        let mut index: FxHashMap<P<Type>, u32> = FxHashMap::default();
        let intrinsics = self.shared_results_intrinsics();
        self.shared_results_describe_into(t, &intrinsics, &mut out, &mut index)?;
        Ok(out)
    }

    /// The declaration that anchors a class or interface target, if it leads back to `target` in this checker.
    fn shared_results_anchor(&mut self, target: P<Type>) -> Option<P<Node>> {
        let found = self.shared_results_anchor_worker(target);
        if let Err(why) = found
            && log_on()
        {
            let name = target.symbol().map_or("?", |s| s.name());
            eprintln!(
                "tsrs: shared results: anchor {name}: {why} (object flags {:?})",
                target.object_flags()
            );
        }
        found.ok()
    }

    fn shared_results_anchor_worker(&mut self, target: P<Type>) -> Result<P<Node>, &'static str> {
        if !target.object_flags().intersects(ObjectFlags::ClassOrInterface) {
            return Err("not a class or interface");
        }
        if target.object_flags().intersects(ObjectFlags::Tuple) {
            return Err("tuple");
        }
        let symbol = target.symbol().ok_or("no symbol")?;
        let declaration = *symbol.declarations().first().ok_or("no declaration")?;
        let s = self.get_symbol_of_declaration(declaration).ok_or("declaration has no symbol")?;
        if self.get_declared_type_of_symbol(s) != target {
            return Err(if s == symbol {
                "declared type differs"
            } else {
                "declaration leads to another symbol"
            });
        }
        Ok(declaration)
    }

    fn shared_results_describe_into(
        &mut self,
        t: P<Type>,
        intrinsics: &[P<Type>; 20],
        out: &mut Vec<Desc>,
        index: &mut FxHashMap<P<Type>, u32>,
    ) -> Result<u32, &'static str> {
        if let Some(&i) = index.get(&t) {
            return Ok(i);
        }
        if out.len() > 4096 {
            return Err("too large");
        }
        let node = if let Some(i) = intrinsics.iter().position(|&x| x == t) {
            Desc::Intrinsic(i as u8)
        } else {
            let flags = t.flags();
            if t.alias().is_some() {
                return Err("alias");
            }
            if flags.intersects(TypeFlags::EnumLiteral) {
                return Err("enum literal");
            }
            if flags.intersects(TypeFlags::StringLiteral | TypeFlags::NumberLiteral) {
                let lit = t.as_literal_type();
                let fresh = lit.regular_type.get() != Some(t);
                match lit.value() {
                    Some(LiteralValue::String(s)) => Desc::String { value: s.into(), fresh },
                    Some(LiteralValue::Number(n)) => Desc::Number { value: n.0, fresh },
                    _ => return Err("literal kind"),
                }
            } else if flags.intersects(TypeFlags::Union) {
                if t.as_union_type().origin().is_some() {
                    return Err("union origin");
                }
                let mut members = Vec::with_capacity(t.types().len());
                for &m in t.types() {
                    members.push(self.shared_results_describe_into(m, intrinsics, out, index)?);
                }
                Desc::Union { members: members.into() }
            } else if flags.intersects(TypeFlags::Object) {
                let of = t.object_flags();
                if of.intersects(ObjectFlags::ClassOrInterface) {
                    if !t.as_interface_type().type_parameters().is_empty() {
                        return Err("generic declared type");
                    }
                    Desc::Declared { declaration: self.shared_results_anchor(t).ok_or("anchor")? }
                } else if of.intersects(ObjectFlags::Reference)
                    && t.target()
                        .is_some_and(|target| target.object_flags().intersects(ObjectFlags::Tuple))
                {
                    if t.as_type_reference().node.get().is_some() {
                        return Err("deferred reference");
                    }
                    let tuple = t.target().unwrap().as_tuple_type();
                    let infos: Box<[TupleElementInfo]> = tuple.element_infos.get().into();
                    let readonly = tuple.readonly.get();
                    let type_args = self.get_type_arguments(t);
                    let mut args = Vec::with_capacity(type_args.len());
                    for &a in type_args {
                        args.push(self.shared_results_describe_into(a, intrinsics, out, index)?);
                    }
                    Desc::Tuple { infos, readonly, args: args.into() }
                } else if of.intersects(ObjectFlags::Reference) {
                    if t.as_type_reference().node.get().is_some() {
                        return Err("deferred reference");
                    }
                    let declaration = t
                        .target()
                        .and_then(|target| self.shared_results_anchor(target))
                        .ok_or("anchor")?;
                    let type_args = self.get_type_arguments(t);
                    let mut args = Vec::with_capacity(type_args.len());
                    for &a in type_args {
                        args.push(self.shared_results_describe_into(a, intrinsics, out, index)?);
                    }
                    Desc::Reference { declaration, args: args.into() }
                } else if of.intersects(ObjectFlags::Anonymous) {
                    return Err("anonymous object");
                } else if of.intersects(ObjectFlags::Mapped) {
                    return Err("mapped");
                } else {
                    return Err("other object");
                }
            } else if flags.intersects(TypeFlags::Intersection) {
                return Err("intersection");
            } else {
                return Err("other type");
            }
        };
        out.push(node);
        let i = (out.len() - 1) as u32;
        index.insert(t, i);
        Ok(i)
    }

    fn shared_results_declared(&mut self, declaration: P<Node>) -> Option<P<Type>> {
        let s = self.get_symbol_of_declaration(declaration)?;
        let t = self.get_declared_type_of_symbol(s);
        t.object_flags().intersects(ObjectFlags::ClassOrInterface).then_some(t)
    }

    fn shared_results_build(&mut self, desc: &[Desc]) -> Option<P<Type>> {
        let intrinsics = self.shared_results_intrinsics();
        let mut built: Vec<P<Type>> = Vec::with_capacity(desc.len());
        for d in desc {
            let t = match d {
                Desc::Intrinsic(i) => intrinsics[*i as usize],
                Desc::String { value, fresh } => {
                    let r = self.get_string_literal_type(value);
                    if *fresh { self.get_fresh_type_of_literal_type(r) } else { r }
                }
                Desc::Number { value, fresh } => {
                    let r = self.get_number_literal_type(jsnum::Number(*value));
                    if *fresh { self.get_fresh_type_of_literal_type(r) } else { r }
                }
                Desc::Declared { declaration } => self.shared_results_declared(*declaration)?,
                Desc::Reference { declaration, args } => {
                    let target = self.shared_results_declared(*declaration)?;
                    let args: Vec<P<Type>> = args.iter().map(|&i| built[i as usize]).collect();
                    self.create_type_reference(target, &args)
                }
                Desc::Tuple { infos, readonly, args } => {
                    let target = self.get_tuple_target_type(infos, *readonly);
                    if !target.object_flags().intersects(ObjectFlags::Tuple) {
                        return None;
                    }
                    let args: Vec<P<Type>> = args.iter().map(|&i| built[i as usize]).collect();
                    self.create_type_reference(target, &args)
                }
                Desc::Union { members } => {
                    let members: Vec<P<Type>> =
                        members.iter().map(|&i| built[i as usize]).collect();
                    self.get_union_type(&members)
                }
            };
            built.push(t);
        }
        built.last().copied()
    }

    /// Turns sharing on for checkers created from here on, unless `TSRS_SHARED_RESULTS` says otherwise. The CLI calls
    /// it before a one-shot `--fast` compilation creates its program; watch mode, `--build`, the language server, the
    /// API, the linter and the test harnesses don't.
    pub fn enable_shared_results_by_default() {
        // Relaxed: see `configured_mode`.
        ON_BY_DEFAULT.store(true, Ordering::Relaxed);
    }

    /// Records how many checkers `program`'s pool creates. A program with one checker stays out of the store, whatever
    /// the mode: no other checker could import what it publishes. The pool calls it before creating the checkers.
    pub fn note_shared_results_checker_count(program: &'static dyn Program, count: usize) {
        let addr = program_addr(program);
        if count == 1 {
            // Relaxed: see `join`.
            ONE_CHECKER_PROGRAM.store(addr, Ordering::Relaxed);
        } else {
            // Relaxed: see `join`.
            let _ =
                ONE_CHECKER_PROGRAM.compare_exchange(addr, 0, Ordering::Relaxed, Ordering::Relaxed);
        }
    }

    /// Prints the process totals when `TSRS_SHARED_RESULTS_STATS` is set (call at exit).
    pub fn shared_results_finish() {
        if !stats_on() {
            return;
        }
        // Relaxed: read at exit, after the checker threads that counted were joined.
        let g = |c: &AtomicU64| c.load(Ordering::Relaxed);
        eprintln!(
            "tsrs: shared results: {} imported, {} published, {} not clean, {} not describable, {} builds failed, {} shadow checks equal",
            g(&IMPORTED),
            g(&PUBLISHED),
            g(&NOT_CLEAN),
            g(&NOT_DESCRIBABLE),
            g(&BUILD_FAILED),
            g(&SHADOW_SAME)
        );
    }
}
