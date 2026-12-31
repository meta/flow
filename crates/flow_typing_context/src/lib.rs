/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::cell::LazyCell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::HashMap;
use std::collections::HashSet;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering as AtomicOrdering;

use dupe::Dupe;
use dupe::OptionDupedExt;
use flow_aloc::ALoc;
use flow_aloc::ALocFuzzy;
use flow_aloc::ALocFuzzyMap;
use flow_aloc::ALocId;
use flow_aloc::ALocMap;
use flow_aloc::ALocSet;
use flow_aloc::LazyALocTable;
use flow_analysis::property_assignment::Errors as PropertyAssignmentErrors;
use flow_common::augmentation_index::ModuleAugmentationTarget;
use flow_common::docblock::Docblock;
use flow_common::docblock::FlowMode;
use flow_common::docblock::JsxRuntimePragma;
use flow_common::enclosing_context::EnclosingContext;
use flow_common::files;
use flow_common::files::FileOptions;
use flow_common::flow_import_specifier::FlowImportSpecifier;
use flow_common::flow_import_specifier::Userland;
use flow_common::flow_projects::ProjectsOptions;
use flow_common::options::AssertOperator;
use flow_common::options::JsxMode;
use flow_common::options::Options;
use flow_common::options::ReactRule;
use flow_common::options::ReactRuntime;
use flow_common::platform_set::PlatformSet;
use flow_common::reason::Name;
use flow_common::reason::Reason;
use flow_common::reason::VirtualReason;
use flow_common::reason::string_of_aloc;
use flow_common::refinement_invalidation::RefinementInvalidation;
use flow_common::slow_to_check_logging::SlowToCheckLogging;
use flow_common::subst_name::SubstName;
use flow_common::type_strictness::TypeStrictnessKind;
use flow_common::verbose::Verbose;
use flow_data_structure_wrapper::int_map::IntHashMap;
use flow_data_structure_wrapper::int_map::IntHashSet;
use flow_data_structure_wrapper::multi_level_map::MultiLevelMap;
use flow_data_structure_wrapper::ord_map::FlowOrdMap;
use flow_data_structure_wrapper::ord_set::FlowOrdSet;
use flow_data_structure_wrapper::smol_str::FlowSmolStr;
use flow_data_structure_wrapper::vector::FlowVector;
use flow_env_builder::env_api::CacheableEnvError;
use flow_env_builder::name_def_types::ScopeKind;
use flow_lazy::ContextFamily;
use flow_lint_settings::lint_severity_cover::LintSeverityCover;
use flow_parser::file_key::FileKey;
use flow_parser::loc::Loc;
use flow_type_sig::compact_table;
use flow_type_sig::compact_table::Table;
use flow_typing_builtins::BuiltinNames;
use flow_typing_builtins::Builtins;
use flow_typing_errors::error_message::ErrorMessage;
use flow_typing_errors::error_suppressions::ErrorSuppressions;
use flow_typing_errors::flow_error::ErrorSet;
use flow_typing_errors::flow_error::FlowError;
use flow_typing_errors::flow_error::error_of_msg;
use flow_typing_errors::intermediate_error_types::ExpressionReferenceData;
use flow_typing_exists_check::ExistsCheck;
use flow_typing_generics::GenericId;
use flow_typing_loc_env::loc_env::LocEnv;
use flow_typing_loc_env::node_cache::NodeCache;
use flow_typing_spread_cache::SpreadCache;
use flow_typing_type::source_or_generated_id::ExactIdMap;
use flow_typing_type::source_or_generated_id::ExactIdSet;
use flow_typing_type::type_;
use flow_typing_type::type_::ConstFoldMap;
use flow_typing_type::type_::FixCacheMap;
use flow_typing_type::type_::IdCacheMap;
use flow_typing_type::type_::MergedDeclarationConflict;
use flow_typing_type::type_::MergedDeclarationData;
use flow_typing_type::type_::ModuleType;
use flow_typing_type::type_::RootUseOp;
use flow_typing_type::type_::ThisSpecializeCacheMap;
use flow_typing_type::type_::Type;
use flow_typing_type::type_::TypeContext;
use flow_typing_type::type_::TypeInner;
use flow_typing_type::type_::UseOp;
use flow_typing_type::type_::any_t;
use flow_typing_type::type_::constraint::forcing_state::ForcingState;
use flow_typing_type::type_::placeholder_t;
use flow_typing_type::type_::type_or_type_desc::ErrorTypeDesc;
use flow_typing_type::type_::type_or_type_desc::TypeOrTypeDescT;
use flow_typing_type::type_::union_rep::OptimizedUnions;
use flow_utils_concurrency::check_budget::CheckBudget;
use flow_utils_concurrency::job_error::JobError;
use regex::Regex;
use vec1::Vec1;

#[derive(Debug, Clone, Dupe)]
pub struct PropsNotFound(pub type_::properties::Id);

#[derive(Debug, Clone, Copy, Dupe)]
pub struct CallNotFound(pub i32);

#[derive(Debug, Clone, Dupe)]
pub struct ExportsNotFound(pub type_::exports::Id);

#[derive(Debug, Clone, Dupe)]
pub struct RequireNotFound(pub FlowImportSpecifier);

#[derive(Debug, Clone, Dupe)]
pub struct ModuleNotFound(pub FlowSmolStr);

/// Fields that change per-file (via `docblock_overrides` or by setting `checked = false`).
/// Small struct, cheap to clone directly.
#[derive(Debug, Clone)]
pub struct OverridableMetadata {
    pub available_platforms: Option<PlatformSet>,
    pub checked: bool,
    pub check_jsdoc: bool,
    pub has_explicit_supports_platform: bool,
    pub is_ts_global_augmentation: bool,
    /// Whether the current source module is a TypeScript module whose top-level `declare module`
    /// blocks with a string name augment the modules that the names resolve to.
    pub is_ts_module_augmentation: bool,
    pub jsx: JsxMode,
    pub munge_underscores: bool,
    pub react_runtime: ReactRuntime,
    pub strict: bool,
    pub strict_local: bool,
}

impl Default for OverridableMetadata {
    fn default() -> Self {
        Self {
            available_platforms: None,
            checked: true,
            check_jsdoc: false,
            has_explicit_supports_platform: false,
            is_ts_global_augmentation: false,
            is_ts_module_augmentation: false,
            jsx: JsxMode::JsxReact,
            munge_underscores: false,
            react_runtime: ReactRuntime::Classic,
            strict: false,
            strict_local: false,
        }
    }
}

/// Fields set once from `Options`, never modified per-file. Stored in `Rc<FrozenMetadata>` for
/// cheap cloning.
#[derive(Clone, Debug)]
pub struct FrozenMetadata {
    pub include_suppressions: bool,
    pub slow_to_check_logging: SlowToCheckLogging,
    pub verbose: Option<Arc<Verbose>>,
    pub assert_operator: AssertOperator,
    pub automatic_require_default: bool,
    pub babel_loose_array_spread: bool,
    pub ban_declare_function_with_implementation: bool,
    pub ban_spread_key_props: bool,
    pub component_syntax: bool,
    pub async_component_syntax: bool,
    pub async_component_syntax_includes: Arc<[Regex]>,
    pub definite_assignment_assertions: bool,
    pub dev_only_refinement_info_as_errors: bool,
    pub enable_const_params: bool,
    pub enable_custom_error: bool,
    pub enable_enums: bool,
    pub enable_jest_integration: bool,
    pub enable_pattern_matching: bool,
    pub enable_records: bool,
    pub enable_relay_integration: bool,
    pub facebook_fbs: Option<FlowSmolStr>,
    pub facebook_fbt: Option<FlowSmolStr>,
    pub facebook_module_interop: bool,
    pub file_options: Arc<FileOptions>,
    pub global_libdefs: Arc<BTreeSet<FileKey>>,
    pub haste_disallow_dynamic_import: bool,
    pub hook_compatibility: bool,
    pub hook_compatibility_excludes: Arc<[Regex]>,
    pub hook_compatibility_includes: Arc<[Regex]>,
    pub ignore_non_literal_requires: bool,
    pub records_includes: Arc<[Regex]>,
    pub max_workers: i32,
    pub missing_module_generators: Arc<[(Regex, String)]>,
    pub no_implicit_override: bool,
    pub no_unchecked_indexed_access: bool,
    pub package_boundary: bool,
    pub projects_options: Arc<ProjectsOptions>,
    pub react_custom_jsx_typing: bool,
    pub react_rules: Arc<[ReactRule]>,
    pub recursion_limit: i32,
    pub relay_integration_esmodules: bool,
    pub relay_integration_excludes: Arc<[Regex]>,
    pub relay_integration_module_prefix: Option<FlowSmolStr>,
    pub relay_integration_module_prefix_includes: Arc<[Regex]>,
    pub root: Arc<PathBuf>,
    pub strict_es6_import_export: bool,
    pub strict_property_initialization: bool,
    pub strip_root: bool,
    pub stylex_shorthand_prop: Option<String>,
    pub export_star_excludes_default: bool,
    pub ts_syntax: bool,
    pub typescript_library_definition_support: bool,
    pub type_expansion_recursion_limit: i32,
    pub use_unknown_in_catch_variables: bool,
}

impl Default for FrozenMetadata {
    fn default() -> Self {
        Self {
            include_suppressions: false,
            slow_to_check_logging: SlowToCheckLogging::default(),
            verbose: None,
            assert_operator: AssertOperator::Disabled,
            automatic_require_default: false,
            babel_loose_array_spread: false,
            ban_declare_function_with_implementation: false,
            ban_spread_key_props: false,
            component_syntax: true,
            async_component_syntax: false,
            async_component_syntax_includes: Arc::from([]),
            definite_assignment_assertions: false,
            dev_only_refinement_info_as_errors: false,
            enable_const_params: false,
            enable_custom_error: false,
            enable_enums: true,
            enable_jest_integration: false,
            enable_pattern_matching: false,
            enable_records: false,
            enable_relay_integration: false,
            facebook_fbs: None,
            facebook_fbt: None,
            facebook_module_interop: false,
            file_options: Arc::new(FileOptions::default()),
            global_libdefs: Arc::new(BTreeSet::new()),
            haste_disallow_dynamic_import: false,
            hook_compatibility: false,
            hook_compatibility_excludes: Arc::from([]),
            hook_compatibility_includes: Arc::from([]),
            ignore_non_literal_requires: false,
            records_includes: Arc::from([]),
            max_workers: 0,
            missing_module_generators: Arc::from([]),
            no_implicit_override: false,
            no_unchecked_indexed_access: false,
            package_boundary: false,
            projects_options: Arc::new(ProjectsOptions::default()),
            react_custom_jsx_typing: false,
            react_rules: Arc::from([]),
            recursion_limit: 10000,
            relay_integration_esmodules: false,
            relay_integration_excludes: Arc::from([]),
            relay_integration_module_prefix: None,
            relay_integration_module_prefix_includes: Arc::from([]),
            root: Arc::new(PathBuf::new()),
            strict_es6_import_export: false,
            strict_property_initialization: false,
            strip_root: true,
            stylex_shorthand_prop: None,
            export_star_excludes_default: false,
            ts_syntax: false,
            typescript_library_definition_support: false,
            type_expansion_recursion_limit: 3,
            use_unknown_in_catch_variables: false,
        }
    }
}

/// Metadata for a file. Split into frozen (shared via `Rc`) and overridable parts for cheap
/// cloning.
#[derive(Debug, Clone)]
pub struct Metadata {
    pub frozen: Rc<FrozenMetadata>,
    pub overridable: OverridableMetadata,
}

impl Default for Metadata {
    fn default() -> Self {
        Self {
            frozen: Rc::new(FrozenMetadata::default()),
            overridable: OverridableMetadata::default(),
        }
    }
}

#[derive(Debug, Clone)]
enum TestPropHitOrMiss {
    Hit,
    Miss {
        name: Option<Name>,
        prop_reason_and_object: (Reason, Type),
        use_op: UseOp,
        suggestion: Option<FlowSmolStr>,
    },
}

#[derive(Debug, Clone)]
pub struct VoidableCheck {
    pub public_property_map: type_::properties::Id,
    pub private_property_map: type_::properties::Id,
    pub errors: PropertyAssignmentErrors<ALoc>,
}

#[derive(Debug, Clone)]
pub struct PossiblyRefinedWriteState {
    pub t: Type,
    pub errors: Vec<CacheableEnvError<ALoc>>,
    pub actually_refined_refining_locs: Option<FlowOrdSet<ALoc>>,
}

#[derive(Debug, Clone)]
pub struct BuiltinsGroup {
    pub builtin_locs: Arc<compact_table::Table<Loc>>,
    pub builtins: Arc<flow_type_sig::packed_type_sig::Builtins<Loc>>,
}

#[derive(Debug, Clone)]
pub enum MasterContext {
    EmptyMasterContext {
        augmentation_index: Arc<flow_common::augmentation_index::AugmentationIndex>,
    },
    NonEmptyMasterContext {
        builtin_leader_file_key: FileKey,
        all_unordered_libs: Arc<BTreeSet<FlowSmolStr>>,
        global_libdefs: Arc<BTreeSet<FileKey>>,
        builtins: BuiltinsGroup,
        augmentation_index: Arc<flow_common::augmentation_index::AugmentationIndex>,
    },
}

impl MasterContext {
    pub fn empty() -> Self {
        Self::EmptyMasterContext {
            augmentation_index: Arc::default(),
        }
    }

    pub fn augmentation_index(&self) -> &Arc<flow_common::augmentation_index::AugmentationIndex> {
        match self {
            Self::EmptyMasterContext { augmentation_index }
            | Self::NonEmptyMasterContext {
                augmentation_index, ..
            } => augmentation_index,
        }
    }

    pub fn with_augmentation_index(
        &self,
        augmentation_index: Arc<flow_common::augmentation_index::AugmentationIndex>,
    ) -> Self {
        match self {
            Self::EmptyMasterContext { .. } => Self::EmptyMasterContext { augmentation_index },
            Self::NonEmptyMasterContext {
                builtin_leader_file_key,
                all_unordered_libs,
                global_libdefs,
                builtins,
                ..
            } => Self::NonEmptyMasterContext {
                builtin_leader_file_key: builtin_leader_file_key.dupe(),
                all_unordered_libs: all_unordered_libs.dupe(),
                global_libdefs: global_libdefs.dupe(),
                builtins: builtins.clone(),
                augmentation_index,
            },
        }
    }

    pub fn builtins_group(&self) -> Option<&BuiltinsGroup> {
        match self {
            Self::EmptyMasterContext { .. } => None,
            Self::NonEmptyMasterContext { builtins, .. } => Some(builtins),
        }
    }

    pub fn global_libdefs(&self) -> Arc<BTreeSet<FileKey>> {
        match self {
            Self::EmptyMasterContext { .. } => Arc::new(BTreeSet::new()),
            Self::NonEmptyMasterContext { global_libdefs, .. } => global_libdefs.dupe(),
        }
    }

    pub fn is_global_libdef(&self, file: &FileKey) -> bool {
        file.is_lib_file()
            || match self {
                Self::EmptyMasterContext { .. } => false,
                Self::NonEmptyMasterContext { global_libdefs, .. } => global_libdefs.contains(file),
            }
    }
}

/// Substitutes type parameters in a property, for a [LazyPropertyMap].
pub type SubstProperty = Rc<dyn for<'a> Fn(&mut Context<'a>, &type_::Property) -> type_::Property>;

/// The properties of `source` with a substitution applied, each substituted the first time it is
/// read. The whole map is substituted, and becomes an ordinary property map, the first time all of
/// its properties are asked for.
struct LazyPropertyMap {
    owner: ContextId,
    source: type_::properties::Id,
    subst: SubstProperty,
    /// The types `subst` puts in place of the free type parameters of `source`.
    targs: Rc<[Type]>,
    substituted: HashMap<Name, type_::Property>,
}

pub struct ComponentT {
    sig_cx: TypeContext<Cx>,
    lazy_property_maps: ExactIdMap<LazyPropertyMap>,
    // The property maps in which the tvar resolver found every tvar fully resolved. Until a map is
    // replaced, walking it again cannot resolve anything.
    fully_resolved_property_maps: ExactIdSet,
    // The names of the type parameters free in a property map, by its id.
    property_map_free_vars: ExactIdMap<Rc<[SubstName]>>,
    // mapping from keyed alocs to concrete locations
    aloc_tables: HashMap<FileKey, LazyALocTable>,
    synthesis_produced_uncacheable_result: bool,
    errors: ErrorSet,
    error_suppressions: ErrorSuppressions,
    severity_cover: FlowOrdMap<FileKey, LintSeverityCover>,

    // map from exists proposition locations to the types of values running through them
    exists_checks: ALocMap<BTreeSet<Type>>,
    // map from exists proposition locations to the types of excuses for them
    // If a variable appears in something like `x || ''`, the existence check
    // is excused and not considered sketchy. (The program behaves identically to how it would
    // if the null check was made explicit (`x == null ? '' : x`), and this is a fairly
    // common pattern. Excusing it eliminates a lot of noise from the lint rule.)
    // The above example assumes that x is a string. If it were a different type
    // it wouldn't be excused.
    exists_excuses: ALocMap<ExistsCheck>,
    // For the definite instance property assignment analysis, we should only
    // emit errors for a given property if VoidT flows to the type of that
    // property. Ideally, we would create a VoidT ~> property type flow when we
    // perform the analysis. The problem is that doing that causes the type
    // inference behavior to depend on lint settings which can lead to some weird
    // behavior, such as extra errors even when the lint is off. The solution is
    // to collect all of potential errors that we would have created a flow for
    // in the context and deal with them post-merge. At this point, the tvars of
    // nearly all properties will have a concrete type that we can safely pattern
    // match on without affecting other constraints. For the unresolved tvars, we
    // conservatively emit errors.
    voidable_checks: Vec<VoidableCheck>,
    test_prop_hits_and_misses: IntHashMap<i32, TestPropHitOrMiss>,
    optional_chains_useful: ALocMap<(ExpressionReferenceData<ALoc>, bool)>,
    /// Each condition with whether it is the left operand of `??`, tested for nullishness.
    conditions: FlowVector<(
        flow_parser::ast::expression::Expression<ALoc, (ALoc, Type)>,
        bool,
    )>,
    strict_comparisons: FlowVector<(
        ALoc,
        (
            flow_parser::ast::expression::Expression<ALoc, (ALoc, Type)>,
            flow_parser::ast::expression::Expression<ALoc, (ALoc, Type)>,
        ),
    )>,
    maybe_unused_promises: FlowVector<(ALoc, Type, bool)>,

    constraint_cache: type_::FlowSet,
    subst_cache: type_::SubstCacheMap<Type>,
    id_cache: IdCacheMap,
    fix_cache: FixCacheMap,
    this_specialize_cache: ThisSpecializeCacheMap,
    // Keyed on a bounded type, its upper bound and the use that narrows it, with the use's output
    // replaced: the type variable holding the narrowed upper bound. A bounded type nested in both
    // bounds of another one is narrowed for each, so without this a chain of them is narrowed an
    // exponential number of times, into types compared afresh.
    narrowing_cache: NarrowingCacheMap,
    // The stuck conditional types whose upper bounds are flowing into a use or an operation, each
    // with it, a use with its use ops reduced to their toplevel structure.
    stuck_bound_flows: Vec<(Rc<type_::NominalType>, Narrowing)>,
    // The evaluations still running whose references are flowing their upper bounds, each with
    // how many times it is.
    running_bound_flows: HashMap<type_::eval::Id, usize>,
    // The key sets, and unions with key sets, whose keys are flowing into uses, each with what
    // those uses have seen, which identifies them.
    key_set_flows: HashMap<Type, Vec<Rc<type_::concretize_seen::ConcretizeSeen>>>,
    spread_cache: SpreadCache,
    optimized_unions: OptimizedUnions,
    const_fold_cache: ConstFoldMap,

    // Post-inference checks
    delayed_forcing_tvars: FlowOrdSet<i32>,
    post_component_tvar_forcing_states: FlowVector<ForcingState<Cx>>,
    active_tvar_forcing_states: Vec<ForcingState<Cx>>,
    ts_export_cycles: HashMap<FileKey, Vec<ALoc>>,
    /// The this-specializations under way: a class, the `this` it is specialized with, and what
    /// goes on with the instance. Ordered, as the constraint cache is, so that a lookup compares
    /// keys only until they differ.
    active_this_specializations: BTreeSet<(Type, Type, type_::Cont)>,
    /// Root ids of tvars whose every reachable tvar is resolved or already forced, so forcing
    /// them again is a no-op.
    fully_forced_tvars: IntHashSet<i32>,
    /// Root ids of tvars that passed full cyclic validation without touching an `EvalT` or cycle,
    /// so subsequent `force_all` validations can skip re-walking them.
    validated_cyclic_tvars: IntHashSet<i32>,
    post_inference_validation_flows: VecDeque<(Type, UseOp, Type)>,
    /// Arbitrary deferred validation thunks. Run after main inference (when
    /// Flow_js is fully available), so a thunk can concretize types and emit
    /// context-specific errors that don't fit a simple subtyping flow. The
    /// thunk is run with the [Context] being checked.
    post_inference_validation_callbacks: Vec<PostInferenceValidationCallback>,
    /// Supports interface declaration merging. When two or more
    /// `interface Foo { ... }` declarations share a name in one scope,
    /// TS-style merging folds them into a single Foo. A consequence is that
    /// any field name appearing in more than one declaration must have
    /// agreeing types across declarations — otherwise the merged interface
    /// would be contradictory. This table is what lets us check that
    /// agreement: for each merging interface (keyed by its name_loc), we
    /// remember the field types we saw in source. After inference is done,
    /// the post-inference pass walks these and unifies any field types that
    /// appear on both sides of a merge. Interfaces not involved in any merge
    /// are absent from this table — their loc never gets a slot, so
    /// recording is a no-op for them.
    merging_interface_field_types: HashMap<ALoc, HashMap<Name, Type>>,
    /// The key and value types of each merging declaration's instance indexers;
    /// indexers with equivalent keys must agree on value types across declarations.
    merging_interface_dicts: HashMap<ALoc, Vec<(Type, Type)>>,
    /// Declaration merging compares and copies member types across
    /// declaration boundaries. Type parameter names are local to each
    /// declaration, so an absorbed declaration's member types need a
    /// positional renaming into the canonical declaration's type parameter
    /// namespace before we replay those types during checking. This table
    /// stores each merging declaration's declared type parameters, paired with
    /// the `GenericT` created for that parameter, in source order.
    merging_interface_typeparams: HashMap<ALoc, Vec<(type_::TypeParam, Type)>>,
    /// Also supports interface declaration merging, but for a different step:
    /// actually combining the property maps. Each interface InstanceT stores
    /// its own/proto properties in two heap-allocated maps identified by
    /// `Properties::Id`. To fold N decls of `Foo` into one usable type, the
    /// maps of the later decls must be merged into the maps of the first.
    /// This table records the (own_props, proto_props) id pair of every
    /// interface decl in the file so the merger (env_resolution) can look up
    /// the right maps for each side of a merge. Populated for all interfaces,
    /// not only the merging ones, since at registration time we don't gate on
    /// participation.
    interface_prop_ids: BTreeMap<ALoc, (type_::properties::Id, type_::properties::Id)>,
    /// The cell for the extends type of the conditional type of each `infer` type whose bound is
    /// implied by its positions there, keyed by the location of its name. The cell is filled once
    /// the extends type is converted, which is after the `infer` type's bound is made.
    infer_extends_types: BTreeMap<ALoc, Rc<RefCell<Option<Type>>>>,
    env_value_cache: IntHashMap<i32, PossiblyRefinedWriteState>,
    env_type_cache: IntHashMap<i32, PossiblyRefinedWriteState>,
    // Used to power an autofix that takes the lower bounds of types where we emit missing-local-annot
    // and turn them into annotations. This has to exist outside of the tvar graph because we will
    // eventually not use unresolved tvars to represent unannotated parameters. We use an ALocFuzzyMap
    // because we may compare keyed and concrete locations
    missing_local_annot_lower_bounds: ALocFuzzyMap<Vec<Type>>,
    // Used to power a code action to automatically insert appropriate render type.
    // It is key-ed by the body_loc of components.
    inferred_component_return: ALocFuzzyMap<Vec1<Type>>,
    exhaustive_checks: ALocMap<(Vec<ALoc>, bool)>,
    // Signature help
    signature_help_callee: ALocMap<Type>,
    // Hover type
    ctor_callee: ALocMap<Type>,
    callee_instantiations: ALocMap<type_::CalleeInstantiation>,
    // Union optimization checks
    union_opt: ALocMap<Type>,
    // Tvids of fully-resolved `OpenT` wrappers around primitive/template literals
    // kept precise by an implicit-instantiation check, interned by literal `Type`
    // so identical union branches (e.g. `Platform.select`) share the same tvar id.
    checked_literal_tvars: IntHashSet<u32>,
    checked_literal_tvar_cache: HashMap<Type, Type>,
    checked_props_cache:
        HashMap<(type_::properties::Id, type_::properties::PropertiesMap), type_::properties::Id>,
    // `call`/`apply`/`bind` accesses that resolved on `Function.prototype`
    // rather than on a property of the receiver. Keyed by the location of the
    // property identifier.
    fun_proto_method_lookups: ALocSet,
    enclosing_context_for_call: ALocMap<EnclosingContext>,
}

impl ComponentT {
    fn has_property_map(&self, id: &type_::properties::Id) -> bool {
        self.sig_cx.property_maps.contains_key(id) || self.lazy_property_maps.contains_key(id)
    }

    /// The property map `id` of this component, or the owner of the lazy one.
    fn property_map(
        &self,
        id: &type_::properties::Id,
    ) -> Option<Result<type_::properties::PropertiesMap, ContextId>> {
        match self.sig_cx.property_maps.get(id) {
            Some(pmap) => Some(Ok(pmap.dupe())),
            None => self.lazy_property_maps.get(id).map(|lazy| Err(lazy.owner)),
        }
    }

    /// The property `name` of the property map `id` of this component, or the owner of the lazy
    /// property map if it has yet to be substituted.
    fn prop(
        &self,
        id: &type_::properties::Id,
        name: &Name,
    ) -> Option<Result<Option<type_::Property>, ContextId>> {
        if let Some(pmap) = self.sig_cx.property_maps.get(id) {
            return Some(Ok(pmap.get(name).duped()));
        }
        let lazy = self.lazy_property_maps.get(id)?;
        Some(match lazy.substituted.get(name) {
            Some(prop) => Ok(Some(prop.dupe())),
            None => Err(lazy.owner),
        })
    }

    /// Whether the property map `id` of this component has the property `name`, or the source of
    /// the lazy one, which has the same names.
    fn has_prop(
        &self,
        id: &type_::properties::Id,
        name: &Name,
    ) -> Option<Result<bool, type_::properties::Id>> {
        match self.sig_cx.property_maps.get(id) {
            Some(pmap) => Some(Ok(pmap.contains_key(name))),
            None => self
                .lazy_property_maps
                .get(id)
                .map(|lazy| Err(lazy.source.dupe())),
        }
    }

    fn lazy_property_map_parts(
        &self,
        id: &type_::properties::Id,
    ) -> Option<(type_::properties::Id, Rc<[Type]>)> {
        self.lazy_property_maps
            .get(id)
            .map(|lazy| (lazy.source.dupe(), lazy.targs.dupe()))
    }
}

#[derive(Debug, Clone, Dupe)]
pub enum TypingMode {
    CheckingMode,
    SynthesisMode { target_loc: Option<ALoc> },
    HintEvaluationMode,
}

impl TypingMode {
    fn show_frame(&self) -> String {
        match self {
            TypingMode::CheckingMode => "CheckingMode".to_string(),
            TypingMode::SynthesisMode {
                target_loc: Some(loc),
            } => format!("SynthesisMode (target={})", string_of_aloc(None, loc)),
            TypingMode::SynthesisMode { target_loc: None } => {
                "SynthesisMode (no target)".to_string()
            }
            TypingMode::HintEvaluationMode => "HintEvaluationMode".to_string(),
        }
    }

    pub fn show(frames: &[Self]) -> String {
        frames
            .iter()
            .map(Self::show_frame)
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// The exports of a typed module. The closure runs in the context the module belongs to.
pub type ModuleTypeThunk =
    Rc<dyn for<'a> Fn(&mut Context<'a>) -> Result<Result<ModuleType, Type>, JobError>>;

#[derive(Clone, Dupe)]
pub enum ResolvedRequire {
    /// A typed module, paired with the resolved filesystem file when the specifier
    /// resolved to a file on disk (`None` for purely ambient `declare module`s).
    TypedModule(ModuleTypeThunk, Option<FileKey>),
    UncheckedModule(ALoc),
    MissingModule,
    /// The specifier resolved to a global libdef (a `[libs]` file), which is not
    /// a module. Carries the resolved libdef file so the import site can report a
    /// dedicated "cannot import a global libdef" error instead of the misleading
    /// cannot-resolve-module.
    GlobalLibdefModule(FileKey),
}

/// The meaning of a TypeScript re-export, without forcing the imported type.
#[derive(Clone, Dupe)]
pub enum TsExportKind {
    Value,
    Type,
    TypeOnlyValue,
    Cyclic(Type),
}

/// One named edge in a signature that is still being merged.
pub struct TsReExport {
    pub loc: ALoc,
    pub source: Rc<flow_lazy::Lazy<Cx, ResolvedRequire>>,
    pub remote: FlowSmolStr,
    pub kind: OnceCell<TsExportKind>,
}

/// Only classification is available on a back edge, never a partial module.
pub type TsExportLookup = Rc<
    dyn Fn(
        &mut Context<'_>,
        &FlowSmolStr,
    ) -> Result<std::ops::ControlFlow<TsExportKind, Rc<TsReExport>>, JobError>,
>;

struct ContextInner {
    ccx: ComponentId,
    file: FileKey,
    all_unordered_libs: Arc<BTreeSet<FlowSmolStr>>,
    aloc_table: LazyALocTable,
    metadata: Metadata,
    jsdoc_types: flow_parser_utils::jsdoc_type::JsdocTypeMap<ALoc>,
    budget: CheckBudget,
    resolve_require: ResolveRequire,
    // The builtins read into this context so far.
    builtin_values: HashMap<FlowSmolStr, (ALoc, Type)>,
    builtin_types: HashMap<FlowSmolStr, (ALoc, Type)>,
    builtin_modules: HashMap<FlowSmolStr, (Reason, Result<ModuleType, Type>)>,
    builtin_umd_values: HashMap<FlowSmolStr, (ALoc, Type)>,
    hint_map_arglist_cache: HashMap<(ALoc, Option<ALoc>), Vec<(ALoc, type_::CallArg)>>,
    hint_map_jsx_cache: HashMap<(Reason, String, Vec<ALoc>, ALoc), LazyHintMapJsx>,
    hint_eval_cache: MultiLevelMap<(i32, type_::HintInstantiation), Option<Type>>,
    literal_cache: LiteralCache,
    type_app_expansions: TypeAppExpansions,
    type_app_joined_bodies: TypeAppJoinedBodies,
    ts_alias_noncovariant_type_params: TsAliasNoncovariantTypeParams,
    environment: LocEnv<Cx>,
    typing_mode: TypingMode,
    //  A subset of all transitive dependencies of the current file as determined by import/require.
    // This set will only be populated with type sig files that are actually forced.
    reachable_deps: BTreeSet<FileKey>,
    refined_locations: ALocMap<FlowOrdSet<ALoc>>,
    aggressively_invalidated_locations: ALocMap<RefinementInvalidation>,
    switch_to_match_eligible_locations: ALocSet,
    assertion_call_candidates: HashSet<ALoc>,
    node_cache: NodeCache<Cx>,
    ts_import_provenance: ALocMap<(FlowImportSpecifier, FlowSmolStr)>,
}

pub type LazyHintMapJsx = Rc<flow_lazy::Lazy<Cx, Result<Type, JobError>>>;

/// Whether the implicit instantiation walk found a literal of a value, with or without template
/// literals, behind a resolved type variable or in a type. A type is keyed by its address and held,
/// so that the address stays its own.
#[derive(Default)]
pub struct LiteralCache {
    pub tvars: HashMap<(u32, bool), bool>,
    pub types: HashMap<(usize, bool), (Type, bool)>,
    /// Whether the walk found a type that can keep a literal precise, by type variable and by type.
    pub keeping_tvars: HashMap<u32, bool>,
    pub keeping_types: HashMap<usize, (Type, bool)>,
}

/// The expansions by the implicit instantiation walk of the type applications without its markers:
/// by the address of an application, the application and its expansion; by the address of an
/// expansion, the application. The types are held, so that their addresses stay their own.
#[derive(Default)]
pub struct TypeAppExpansions {
    pub expansions: HashMap<usize, (Type, Type)>,
    pub expanded_from: HashMap<usize, Type>,
}

/// The bodies of applied type aliases with a strictness joined into the types they build, by the
/// polymorphic type and the strictness: the body and the joined body.
pub type TypeAppJoinedBodies = HashMap<(type_::poly::Id, TypeStrictnessKind), (Type, Type)>;

/// The type parameters of each TypeScript type alias that declare no variance and occur other
/// than covariantly in it, by the polymorphic type.
pub type TsAliasNoncovariantTypeParams = HashMap<type_::poly::Id, Rc<BTreeSet<SubstName>>>;

pub type ResolveRequire =
    Rc<dyn for<'a> Fn(&mut Context<'a>, &FlowImportSpecifier) -> ResolvedRequire>;

pub type PostInferenceValidationCallback =
    Box<dyn for<'a> Fn(&mut Context<'a>) -> Result<(), JobError>>;

/// The family of [Context], for the generic type structures of the crates below this one.
#[derive(Debug, Clone, Copy, Dupe)]
pub enum Cx {}

/// What narrows the bound of a bounded type, for the narrowing cache: a use, a construction or a
/// property read, with its output replaced by a placeholder, a filter of nullish values at a
/// reason, making it deep read-only or hook-like at a reason, the keys an index signature key adds
/// to a key set at a reason, the rest of an object at a reason, or the conversion to a string at a
/// reason. Also what the upper bound of a stuck evaluation flows into
/// (`flow_upper_bound_unless_cycle`): a type it is checked against with a use op, or a
/// concretization.
#[derive(Debug, Clone, Dupe, PartialEq, Eq, PartialOrd, Ord)]
pub enum Narrowing {
    Use(UseOp, Type),
    Concretize(Rc<type_::ConcretizeTData>),
    Construct(Rc<type_::Construct<Cx>>),
    GetProp(Rc<type_::GetPropTData<Cx>>),
    NullishFilter(Reason, type_::NullishFilter),
    DeepReadOnly(Reason, type_::ReactDro),
    Hooklike(Reason),
    DictKey(Reason, bool),
    ToString(Reason, Option<Type>),
    ObjRest(Reason, type_::ObjRest),
}

pub type NarrowingCacheMap = MultiLevelMap<(type_::BoundedId, Type, Narrowing), Type>;

impl ContextFamily for Cx {
    type Context<'cx> = Context<'cx>;
}

#[derive(Debug, Clone, Copy, Dupe, PartialEq, Eq, Hash)]
pub struct ArenaId(u64);

impl ArenaId {
    fn fresh() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        ArenaId(NEXT.fetch_add(1, AtomicOrdering::Relaxed))
    }
}

/// A context: the arena that owns it and its index there.
#[derive(Debug, Clone, Copy, Dupe, PartialEq, Eq, Hash)]
pub struct ContextId {
    arena: ArenaId,
    index: usize,
}

#[derive(Debug, Clone, Copy, Dupe, PartialEq, Eq, Hash)]
pub struct ComponentId {
    arena: ArenaId,
    index: usize,
}

#[derive(Debug, Clone, Copy, Dupe, PartialEq, Eq, Hash)]
pub struct SigFileId {
    arena: ArenaId,
    index: usize,
}

pub type LazyType = Rc<flow_lazy::Lazy<Cx, Type>>;

pub type LocalDefEntry = (ALoc, FlowSmolStr, LazyType, LazyType);

/// The location and name of a remote reference, its type, its type in an `extends`, and its type
/// in a type position.
pub type RemoteRefEntry = (ALoc, FlowSmolStr, Type, LazyType, LazyType);

/// The tables of a packed type signature, each entry merged into types when it is first forced.
/// Entries find the file they belong to again through its [SigFileId].
pub struct SigFile {
    pub dependencies: Table<(Userland, Rc<flow_lazy::Lazy<Cx, ResolvedRequire>>)>,
    pub exports: ModuleTypeThunk,
    pub local_defs: Table<Rc<flow_lazy::Lazy<Cx, LocalDefEntry>>>,
    pub remote_refs: Table<Rc<flow_lazy::Lazy<Cx, RemoteRefEntry>>>,
    pub pattern_defs: Table<LazyType>,
    pub patterns: Table<LazyType>,
}

/// Owns contexts, the components they share, and the signature files they merge. Everything
/// that refers to one of these from elsewhere holds its id, which a context of this arena
/// resolves.
pub struct ContextArena {
    id: ArenaId,
    contexts: Vec<ContextInner>,
    components: Vec<ComponentT>,
    sig_files: Vec<Rc<SigFile>>,
    /// The contexts made for dependency files, with the signature file each one merges.
    dependencies: HashMap<FileKey, (ContextId, SigFileId)>,
    /// The single component shared by all dependency contexts in this arena.
    dependency_component: Option<ComponentId>,
    /// The builtins, if they are merged into a context of this arena, and that context.
    builtins: Option<(ContextId, Rc<Builtins<Cx>>)>,
}

impl ContextArena {
    pub fn new() -> Self {
        ContextArena {
            id: ArenaId::fresh(),
            contexts: Vec::new(),
            components: Vec::new(),
            sig_files: Vec::new(),
            dependencies: HashMap::new(),
            dependency_component: None,
            builtins: None,
        }
    }

    pub fn id(&self) -> ArenaId {
        self.id
    }

    pub fn has_context(&self, id: ContextId) -> bool {
        id.arena == self.id && id.index < self.contexts.len()
    }

    /// Makes `builtins`, whose types are merged into the context `source` when they are forced,
    /// the builtins of the contexts of this arena and of those that have it upstream.
    pub fn set_builtins(&mut self, source: ContextId, builtins: Builtins<Cx>) {
        assert!(
            self.has_context(source),
            "the builtins are merged into a context of their arena"
        );
        self.builtins = Some((source, Rc::new(builtins)));
    }

    /// What `f` finds in the components of this arena.
    #[inline]
    fn find<'s, T>(&'s self, f: impl FnMut(&'s ComponentT) -> Option<T>) -> Option<T> {
        self.components.iter().find_map(f)
    }

    pub fn add_component(&mut self) -> ComponentId {
        self.components.push(make_ccx());
        ComponentId {
            arena: self.id,
            index: self.components.len() - 1,
        }
    }

    pub fn add_context(
        &mut self,
        ccx: ComponentId,
        metadata: Metadata,
        file: FileKey,
        all_unordered_libs: Arc<BTreeSet<FlowSmolStr>>,
        aloc_table: LazyALocTable,
        resolve_require: ResolveRequire,
        budget: CheckBudget,
    ) -> ContextId {
        assert_eq!(
            ccx.arena, self.id,
            "a context shares a component of its own arena"
        );
        self.components
            .get_mut(ccx.index)
            .expect("a component id names a component of its arena")
            .aloc_tables
            .insert(file.dupe(), aloc_table.dupe());
        self.contexts.push(ContextInner {
            ccx,
            file,
            all_unordered_libs,
            aloc_table,
            metadata,
            jsdoc_types: flow_parser_utils::jsdoc_type::JsdocTypeMap::empty(),
            budget,
            resolve_require,
            builtin_values: HashMap::new(),
            builtin_types: HashMap::new(),
            builtin_modules: HashMap::new(),
            builtin_umd_values: HashMap::new(),
            hint_map_arglist_cache: HashMap::new(),
            hint_map_jsx_cache: HashMap::new(),
            hint_eval_cache: MultiLevelMap::new(),
            literal_cache: LiteralCache::default(),
            type_app_expansions: TypeAppExpansions::default(),
            type_app_joined_bodies: TypeAppJoinedBodies::default(),
            ts_alias_noncovariant_type_params: TsAliasNoncovariantTypeParams::default(),
            environment: LocEnv::empty(ScopeKind::Global),
            typing_mode: TypingMode::CheckingMode,
            reachable_deps: BTreeSet::new(),
            node_cache: NodeCache::mk_empty(),
            refined_locations: ALocMap::new(),
            aggressively_invalidated_locations: ALocMap::new(),
            switch_to_match_eligible_locations: ALocSet::new(),
            assertion_call_candidates: HashSet::new(),
            ts_import_provenance: ALocMap::new(),
        });
        ContextId {
            arena: self.id,
            index: self.contexts.len() - 1,
        }
    }

    /// Adds the signature file `mk_sig_file` builds. Its thunks may name the file by the id they
    /// are given.
    pub fn add_sig_file(&mut self, mk_sig_file: impl FnOnce(SigFileId) -> SigFile) -> SigFileId {
        let id = SigFileId {
            arena: self.id,
            index: self.sig_files.len(),
        };
        self.sig_files.push(Rc::new(mk_sig_file(id)));
        id
    }

    fn sig_file(&self, id: SigFileId) -> Rc<SigFile> {
        assert_eq!(id.arena, self.id, "sig file does not belong to this arena");
        self.sig_files[id.index].dupe()
    }

    pub fn sig_file_mut(&mut self, id: SigFileId) -> &mut SigFile {
        assert_eq!(id.arena, self.id, "sig file does not belong to this arena");
        Rc::get_mut(&mut self.sig_files[id.index])
            .expect("sig file must not be shared before dependencies are wired")
    }

    /// The context and the signature file of the dependency `file`, which `mk_dependency` makes
    /// in this arena the first time.
    fn dependency_or_insert_with(
        &mut self,
        file: &FileKey,
        mk_dependency: &MkDependency<'_>,
    ) -> (ContextId, SigFileId) {
        if let Some(dependency) = self.dependencies.get(file) {
            return *dependency;
        }
        let dependency = mk_dependency(self);
        self.dependencies.insert(file.dupe(), dependency);
        dependency
    }

    pub fn dependency_count(&self) -> usize {
        self.dependencies.len()
    }

    /// The component shared by all dependency contexts in this arena.
    pub fn dependency_component(&mut self) -> ComponentId {
        if let Some(ccx) = self.dependency_component {
            return ccx;
        }
        let ccx = self.add_component();
        self.dependency_component = Some(ccx);
        ccx
    }

    /// Drops everything this arena owns. Ids it handed out resolve to nothing afterwards.
    pub fn clear(&mut self) {
        *self = ContextArena::new();
    }
}

impl Default for ContextArena {
    fn default() -> Self {
        Self::new()
    }
}

/// Makes the context of a dependency in the arena of the dependencies, and its signature file.
pub type MkDependency<'f> = dyn Fn(&mut ContextArena) -> (ContextId, SigFileId) + 'f;

type AnnotErrors = Vec<FlowError<ALoc>>;

fn is_fully_resolved(constraints: &type_::constraint::Constraints<Cx>) -> bool {
    matches!(
        constraints,
        type_::constraint::Constraints::FullyResolved(_)
    )
}

fn is_cyclic(constraints: &type_::constraint::Constraints<Cx>) -> bool {
    matches!(
        constraints,
        type_::constraint::Constraints::FullyResolved(s) if s.already_forced_with_cyclic_error()
    )
}

fn resolved_without_forcing(constraints: &type_::constraint::Constraints<Cx>) -> Option<Type> {
    match constraints {
        type_::constraint::Constraints::Resolved(t) => Some(t.dupe()),
        type_::constraint::Constraints::FullyResolved(s) => s.forced(),
    }
}

#[derive(Debug, Clone, Copy, Dupe)]
pub enum BuiltinValueKind {
    Value,
    Type,
    /// A UMD global declared with `export as namespace`.
    UmdValue,
}

#[derive(Debug, Clone, Copy, Dupe)]
pub enum BuiltinModuleRef<'n> {
    /// The global module declared under this exact name.
    Exact(&'n str),
    /// This source module, with the `declare module` blocks that augment it merged in.
    Augmented(&'n FileKey),
}

/// What a context asks the contexts its types may come from: those of the dependencies of a
/// checked file, then those of the builtins. The questions name what they ask about by its id,
/// and the answers hold only types, so what is upstream may live longer than the one asking.
///
/// Answering can force types upstream. `errors` gets the errors that forcing them raises for the
/// checked file.
pub trait Upstream {
    fn has_property_map(&self, id: &type_::properties::Id) -> bool;
    fn has_prop(&self, id: &type_::properties::Id, name: &Name) -> Option<bool>;
    fn property_map(
        &mut self,
        id: &type_::properties::Id,
        errors: &mut AnnotErrors,
    ) -> Option<type_::properties::PropertiesMap>;
    fn prop(
        &mut self,
        id: &type_::properties::Id,
        name: &Name,
        errors: &mut AnnotErrors,
    ) -> Option<Option<type_::Property>>;
    fn lazy_property_map_parts(
        &self,
        id: &type_::properties::Id,
    ) -> Option<(type_::properties::Id, Rc<[Type]>)>;
    fn property_map_free_vars(&self, id: &type_::properties::Id) -> Option<Rc<[SubstName]>>;
    fn call_prop(&self, id: i32) -> Option<Type>;
    fn export_map(&self, id: type_::exports::Id) -> Option<type_::exports::T>;
    fn is_fully_resolved_tvar(&self, id: i32) -> Option<bool>;
    fn is_cyclic_tvar(&self, id: i32) -> Option<bool>;
    /// The type of the type variable `id`, or `Some(None)` if it has yet to be forced.
    fn resolved_tvar_without_forcing(&self, id: i32) -> Option<Option<Type>>;
    fn is_validated_cyclic_tvar(&self, id: i32) -> bool;
    fn resolve_tvar(&mut self, id: i32, errors: &mut AnnotErrors) -> Option<Type>;
    fn try_resolve_tvar(
        &mut self,
        id: i32,
        errors: &mut AnnotErrors,
    ) -> Option<Result<Type, JobError>>;
    fn ts_export_cycles(&self, file: &FileKey) -> Option<Vec<ALoc>>;
    fn builtin_names(&self) -> Option<Rc<BuiltinNames>>;
    fn read_builtin(
        &mut self,
        kind: BuiltinValueKind,
        name: &str,
        errors: &mut AnnotErrors,
    ) -> Option<(ALoc, Type)>;
    fn read_builtin_module(
        &mut self,
        module: BuiltinModuleRef<'_>,
        errors: &mut AnnotErrors,
    ) -> Option<(Reason, Result<ModuleType, Type>)>;
    /// The exports of `file`, a dependency merged in the arena `dependencies`.
    fn dependency_exports(
        &mut self,
        dependencies: ArenaId,
        file: &FileKey,
        mk_dependency: &MkDependency<'_>,
        errors: &mut AnnotErrors,
    ) -> Option<Result<Result<ModuleType, Type>, JobError>>;
}

/// The arena a [Context] works on, and what is upstream of it, borrowed exclusively for as long as
/// it works on them.
pub struct ContextStore<'a> {
    arena: &'a mut ContextArena,
    upstream: Option<&'a mut (dyn Upstream + 'a)>,
}

impl<'a> ContextStore<'a> {
    pub fn new(arena: &'a mut ContextArena, upstream: Option<&'a mut (dyn Upstream + 'a)>) -> Self {
        ContextStore { arena, upstream }
    }

    pub fn arena_mut(&mut self) -> &mut ContextArena {
        self.arena
    }

    /// Runs `f` with the context `id`, for a context downstream.
    fn with_cx<R>(
        &mut self,
        id: ContextId,
        errors: &mut AnnotErrors,
        f: impl FnOnce(&mut Context<'_>) -> R,
    ) -> R {
        let store = ContextStore {
            arena: &mut *self.arena,
            upstream: match &mut self.upstream {
                Some(upstream) => Some(&mut **upstream),
                None => None,
            },
        };
        let mut cx = Context::new(store, id);
        cx.annot_error_dst = AnnotErrorDst::Downstream(std::mem::take(errors));
        let result = f(&mut cx);
        if let AnnotErrorDst::Downstream(raised) = cx.annot_error_dst {
            *errors = raised;
        }
        result
    }

    /// Runs `f` with a context of this arena, for a context downstream. Which one doesn't matter:
    /// what is forced with it switches to its own.
    fn with_any_cx<R>(
        &mut self,
        errors: &mut AnnotErrors,
        f: impl FnOnce(&mut Context<'_>) -> R,
    ) -> R {
        let id = ContextId {
            arena: self.arena.id,
            index: 0,
        };
        self.with_cx(id, errors, f)
    }

    fn has_tvar(&self, id: i32) -> bool {
        self.arena
            .find(|ccx| ccx.sig_cx.graph.get(id).map(|_| ()))
            .is_some()
    }
}

impl Upstream for ContextStore<'_> {
    fn has_property_map(&self, id: &type_::properties::Id) -> bool {
        self.arena
            .find(|ccx| ccx.has_property_map(id).then_some(()))
            .is_some()
            || self
                .upstream
                .as_ref()
                .is_some_and(|upstream| upstream.has_property_map(id))
    }

    fn has_prop(&self, id: &type_::properties::Id, name: &Name) -> Option<bool> {
        match self.arena.find(|ccx| ccx.has_prop(id, name)) {
            Some(Ok(has_prop)) => Some(has_prop),
            Some(Err(source)) => self.has_prop(&source, name),
            None => self.upstream.as_ref()?.has_prop(id, name),
        }
    }

    fn property_map(
        &mut self,
        id: &type_::properties::Id,
        errors: &mut AnnotErrors,
    ) -> Option<type_::properties::PropertiesMap> {
        match self.arena.find(|ccx| ccx.property_map(id)) {
            Some(Ok(pmap)) => Some(pmap),
            Some(Err(owner)) => {
                Some(self.with_cx(owner, errors, |cx| cx.force_lazy_property_map(id.dupe())))
            }
            None => self.upstream.as_mut()?.property_map(id, errors),
        }
    }

    fn prop(
        &mut self,
        id: &type_::properties::Id,
        name: &Name,
        errors: &mut AnnotErrors,
    ) -> Option<Option<type_::Property>> {
        match self.arena.find(|ccx| ccx.prop(id, name)) {
            Some(Ok(prop)) => Some(prop),
            Some(Err(owner)) => {
                Some(self.with_cx(owner, errors, |cx| cx.get_prop(id.dupe(), name)))
            }
            None => self.upstream.as_mut()?.prop(id, name, errors),
        }
    }

    fn lazy_property_map_parts(
        &self,
        id: &type_::properties::Id,
    ) -> Option<(type_::properties::Id, Rc<[Type]>)> {
        self.arena
            .find(|ccx| ccx.lazy_property_map_parts(id))
            .or_else(|| self.upstream.as_ref()?.lazy_property_map_parts(id))
    }

    fn property_map_free_vars(&self, id: &type_::properties::Id) -> Option<Rc<[SubstName]>> {
        self.arena
            .find(|ccx| ccx.property_map_free_vars.get(id))
            .duped()
            .or_else(|| self.upstream.as_ref()?.property_map_free_vars(id))
    }

    fn call_prop(&self, id: i32) -> Option<Type> {
        self.arena
            .find(|ccx| ccx.sig_cx.call_props.get(&id))
            .duped()
            .or_else(|| self.upstream.as_ref()?.call_prop(id))
    }

    fn export_map(&self, id: type_::exports::Id) -> Option<type_::exports::T> {
        self.arena
            .find(|ccx| ccx.sig_cx.export_maps.get(&id))
            .duped()
            .or_else(|| self.upstream.as_ref()?.export_map(id))
    }

    fn is_fully_resolved_tvar(&self, id: i32) -> Option<bool> {
        self.arena
            .find(|ccx| ccx.sig_cx.graph.get(id))
            .map(is_fully_resolved)
            .or_else(|| self.upstream.as_ref()?.is_fully_resolved_tvar(id))
    }

    fn is_cyclic_tvar(&self, id: i32) -> Option<bool> {
        self.arena
            .find(|ccx| ccx.sig_cx.graph.get(id))
            .map(is_cyclic)
            .or_else(|| self.upstream.as_ref()?.is_cyclic_tvar(id))
    }

    fn resolved_tvar_without_forcing(&self, id: i32) -> Option<Option<Type>> {
        self.arena
            .find(|ccx| ccx.sig_cx.graph.get(id))
            .map(resolved_without_forcing)
            .or_else(|| self.upstream.as_ref()?.resolved_tvar_without_forcing(id))
    }

    fn is_validated_cyclic_tvar(&self, id: i32) -> bool {
        self.arena
            .find(|ccx| ccx.validated_cyclic_tvars.contains(&id).then_some(()))
            .is_some()
            || self
                .upstream
                .as_ref()
                .is_some_and(|upstream| upstream.is_validated_cyclic_tvar(id))
    }

    fn resolve_tvar(&mut self, id: i32, errors: &mut AnnotErrors) -> Option<Type> {
        match self.arena.find(|ccx| ccx.sig_cx.graph.get(id)) {
            Some(type_::constraint::Constraints::Resolved(t)) => Some(t.dupe()),
            Some(type_::constraint::Constraints::FullyResolved(s)) => match s.forced() {
                Some(t) => Some(t),
                None => Some(self.with_any_cx(errors, |cx| cx.resolve_tvar(id))),
            },
            None => self.upstream.as_mut()?.resolve_tvar(id, errors),
        }
    }

    fn try_resolve_tvar(
        &mut self,
        id: i32,
        errors: &mut AnnotErrors,
    ) -> Option<Result<Type, JobError>> {
        if self.has_tvar(id) {
            Some(self.with_any_cx(errors, |cx| cx.try_resolve_tvar(id)))
        } else {
            self.upstream.as_mut()?.try_resolve_tvar(id, errors)
        }
    }

    fn ts_export_cycles(&self, file: &FileKey) -> Option<Vec<ALoc>> {
        self.arena
            .find(|ccx| ccx.ts_export_cycles.get(file))
            .cloned()
            .or_else(|| self.upstream.as_ref()?.ts_export_cycles(file))
    }

    fn builtin_names(&self) -> Option<Rc<BuiltinNames>> {
        match &self.arena.builtins {
            Some((_, builtins)) => Some(builtins.names().dupe()),
            None => self.upstream.as_ref()?.builtin_names(),
        }
    }

    fn read_builtin(
        &mut self,
        kind: BuiltinValueKind,
        name: &str,
        errors: &mut AnnotErrors,
    ) -> Option<(ALoc, Type)> {
        match self.arena.builtins {
            Some((source, _)) => self.with_cx(source, errors, |cx| cx.read_builtin(kind, name)),
            None => self.upstream.as_mut()?.read_builtin(kind, name, errors),
        }
    }

    fn read_builtin_module(
        &mut self,
        module: BuiltinModuleRef<'_>,
        errors: &mut AnnotErrors,
    ) -> Option<(Reason, Result<ModuleType, Type>)> {
        match self.arena.builtins {
            Some((source, _)) => self.with_cx(source, errors, |cx| cx.read_builtin_module(module)),
            None => self.upstream.as_mut()?.read_builtin_module(module, errors),
        }
    }

    fn dependency_exports(
        &mut self,
        dependencies: ArenaId,
        file: &FileKey,
        mk_dependency: &MkDependency<'_>,
        errors: &mut AnnotErrors,
    ) -> Option<Result<Result<ModuleType, Type>, JobError>> {
        if self.arena.id == dependencies {
            let (cx_id, file_id) = self.arena.dependency_or_insert_with(file, mk_dependency);
            let exports = self.arena.sig_file(file_id).exports.dupe();
            Some(self.with_cx(cx_id, errors, |cx| exports(cx)))
        } else {
            self.upstream
                .as_mut()?
                .dependency_exports(dependencies, file, mk_dependency, errors)
        }
    }
}

/// Where the errors go that annotation inference raises in whatever context it works on.
enum AnnotErrorDst {
    /// The current context.
    Current,
    /// This context: that of the file being checked, whose check forces the signatures of its
    /// dependencies. The error reaches the file however long the dependency's context is cached.
    Checked(ContextId),
    /// The context downstream that asked for a type, once it has it.
    Downstream(AnnotErrors),
}

/// The context a check is working on, with exclusive access to the other contexts of its arena
/// and to what is upstream. Code that needs another context of the arena switches to it with
/// [Context::switch_to].
pub struct Context<'a> {
    store: ContextStore<'a>,
    id: ContextId,
    annot_error_dst: AnnotErrorDst,
    validating_post_force_tvars: IntHashSet<i32>,
    active_ts_exports: HashMap<FileKey, (ContextId, TsExportLookup)>,
}

/// A [Context] switched to another context until this is dropped.
pub struct ContextSwitch<'s, 'a> {
    cx: &'s mut Context<'a>,
    previous: ContextId,
}

impl<'a> std::ops::Deref for ContextSwitch<'_, 'a> {
    type Target = Context<'a>;

    fn deref(&self) -> &Context<'a> {
        self.cx
    }
}

impl<'a> std::ops::DerefMut for ContextSwitch<'_, 'a> {
    fn deref_mut(&mut self) -> &mut Context<'a> {
        self.cx
    }
}

impl Drop for ContextSwitch<'_, '_> {
    fn drop(&mut self) {
        self.cx.id = self.previous;
    }
}

pub fn mk_context_metadata(options: &Options, global_libdefs: Arc<BTreeSet<FileKey>>) -> Metadata {
    Metadata {
        overridable: OverridableMetadata {
            checked: options.all,
            check_jsdoc: false,
            jsx: JsxMode::JsxReact,
            munge_underscores: options.munge_underscores,
            strict: false,
            strict_local: false,
            available_platforms: None,
            has_explicit_supports_platform: false,
            is_ts_global_augmentation: false,
            is_ts_module_augmentation: false,
            react_runtime: options.react_runtime,
        },
        frozen: Rc::new(FrozenMetadata {
            include_suppressions: options.include_suppressions,
            verbose: options.verbose.dupe(),
            slow_to_check_logging: options.slow_to_check_logging,

            automatic_require_default: options.automatic_require_default,
            babel_loose_array_spread: options.babel_loose_array_spread,
            ban_declare_function_with_implementation: options
                .ban_declare_function_with_implementation,
            component_syntax: options.component_syntax,
            async_component_syntax: options.async_component_syntax,
            async_component_syntax_includes: options.async_component_syntax_includes.dupe(),
            definite_assignment_assertions: options.definite_assignment_assertions,
            hook_compatibility_excludes: options.hook_compatibility_excludes.dupe(),
            hook_compatibility_includes: options.hook_compatibility_includes.dupe(),
            hook_compatibility: options.hook_compatibility,
            records_includes: options
                .records_includes
                .iter()
                .filter_map(|s| Regex::new(s).ok())
                .collect::<Vec<_>>()
                .into(),
            dev_only_refinement_info_as_errors: options.dev_only_refinement_info_as_errors,
            enable_const_params: options.enable_const_params,
            enable_custom_error: options.enable_custom_error,
            enable_enums: options.enums,
            enable_jest_integration: options.enable_jest_integration,
            enable_pattern_matching: options.enable_pattern_matching,
            enable_records: options.enable_records,
            enable_relay_integration: options.enable_relay_integration,
            facebook_fbs: options.facebook_fbs.dupe(),
            facebook_fbt: options.facebook_fbt.dupe(),
            facebook_module_interop: options.facebook_module_interop,
            file_options: options.file_options.dupe(),
            global_libdefs,
            haste_disallow_dynamic_import: options.haste_disallow_dynamic_import,
            ignore_non_literal_requires: options.ignore_non_literal_requires,
            max_workers: options.max_workers,
            missing_module_generators: options.missing_module_generators.dupe(),
            no_implicit_override: options.no_implicit_override,
            no_unchecked_indexed_access: options.no_unchecked_indexed_access,
            package_boundary: options.package_boundary,
            projects_options: options.projects_options.dupe(),
            react_custom_jsx_typing: options.react_custom_jsx_typing,
            react_rules: options.react_rules.dupe(),
            recursion_limit: options.recursion_limit,
            relay_integration_esmodules: options.relay_integration_esmodules,
            relay_integration_excludes: options.relay_integration_excludes.dupe(),
            relay_integration_module_prefix: options.relay_integration_module_prefix.dupe(),
            relay_integration_module_prefix_includes: options
                .relay_integration_module_prefix_includes
                .dupe(),
            root: options.root.dupe(),
            strict_es6_import_export: options.strict_es6_import_export,
            strict_property_initialization: options.strict_property_initialization,
            strip_root: options.strip_root,
            stylex_shorthand_prop: options.stylex_shorthand_prop.clone(),
            export_star_excludes_default: options.export_star_excludes_default,
            ts_syntax: options.ts_syntax,
            typescript_library_definition_support: options.typescript_library_definition_support,
            assert_operator: options.assert_operator,
            type_expansion_recursion_limit: options.type_expansion_recursion_limit,
            use_unknown_in_catch_variables: options.use_unknown_in_catch_variables,
            ban_spread_key_props: options.ban_spread_key_props,
        }),
    }
}

pub fn docblock_overrides(
    docblock_info: &Docblock,
    file_key: &FileKey,
    mut metadata: Metadata,
) -> Metadata {
    let jsx = match docblock_info.jsx() {
        Some(jsx_pragma) => {
            let jsx_expr = flow_aloc::loc_to_aloc_expression_owned(jsx_pragma.expression.dupe());
            JsxMode::JsxPragma(jsx_pragma.raw.clone(), jsx_expr)
        }
        None => JsxMode::JsxReact,
    };
    metadata.overridable.jsx = jsx;

    match docblock_info.jsx_runtime() {
        Some(JsxRuntimePragma::Classic) => {
            metadata.overridable.react_runtime = ReactRuntime::Classic
        }
        Some(JsxRuntimePragma::Automatic) => {
            metadata.overridable.react_runtime = ReactRuntime::Automatic
        }
        None => {}
    }

    match docblock_info.flow() {
        None => {}
        Some(FlowMode::OptIn) => {
            metadata.overridable.checked = true;
        }
        Some(FlowMode::OptInStrict) => {
            metadata.overridable.checked = true;
            metadata.overridable.strict = true;
        }
        Some(FlowMode::OptInStrictLocal) => {
            metadata.overridable.checked = true;
            metadata.overridable.strict_local = true;
        }
        // --all (which sets metadata.checked = true) overrides @noflow, so there are
        // currently no scenarios where we'd change checked = true to false. in the
        // future, there may be a case where checked defaults to true (but is not
        // forced to be true ala --all), but for now we do *not* want to force
        // checked = false here.
        Some(FlowMode::OptOut) => {}
    }

    if docblock_info.prevent_munge() {
        metadata.overridable.munge_underscores = false;
    }

    if docblock_info.check_jsdoc()
        && !file_key.is_lib_file()
        && !flow_common::files::has_ts_ext(file_key)
    {
        metadata.overridable.check_jsdoc = true;
    }

    let explicit_available_platforms = docblock_info.supports_platform();
    let available_platforms = flow_common::platform_set::available_platforms(
        &metadata.frozen.file_options,
        file_key.as_str(),
        explicit_available_platforms,
    );
    metadata.overridable.available_platforms = available_platforms;
    metadata.overridable.has_explicit_supports_platform = explicit_available_platforms.is_some();

    let is_builtin_ts_module = flow_common::files::is_builtin_ts_module(
        &metadata.frozen.file_options,
        &file_key.to_absolute(),
    );
    if flow_common::files::has_ts_ext(file_key) || is_builtin_ts_module {
        // .ts files are always checked, consistent with `types_checked` in `parsing_service_js`
        metadata.overridable.checked = true;
        metadata.overridable.check_jsdoc = false;
        metadata.overridable.munge_underscores = false;
        let frozen = Rc::make_mut(&mut metadata.frozen);
        frozen.ts_syntax = true;
        // TS `enum`s are a distinct feature from Flow Enums and are always available
        // in .ts files, regardless of the `enums` option (which gates Flow Enums).
        frozen.enable_enums = true;
        if is_builtin_ts_module {
            frozen.component_syntax = true;
        }
    }

    metadata
}

fn empty_sig_cx() -> TypeContext<Cx> {
    thread_local! {
        static CACHED_EVALUATED: type_::eval::Map<Type> = Default::default();
    }
    TypeContext {
        graph: type_::constraint::Graph::with_capacity(16),
        property_maps: ExactIdMap::new(),
        call_props: IntHashMap::with_capacity_and_hasher(128, Default::default()),
        export_maps: IntHashMap::with_capacity_and_hasher(4, Default::default()),
        evaluated: CACHED_EVALUATED.with(|c| c.clone()),
    }
}

fn make_ccx() -> ComponentT {
    thread_local! {
        static CACHED_ORD_SET: FlowOrdSet<i32> = FlowOrdSet::new();
        static CACHED_SEVERITY_COVER: FlowOrdMap<FileKey, LintSeverityCover> = FlowOrdMap::new();
    }
    ComponentT {
        sig_cx: empty_sig_cx(),
        lazy_property_maps: ExactIdMap::new(),
        fully_resolved_property_maps: ExactIdSet::new(),
        property_map_free_vars: ExactIdMap::new(),
        aloc_tables: HashMap::new(),
        synthesis_produced_uncacheable_result: false,
        delayed_forcing_tvars: CACHED_ORD_SET.with(|c| c.clone()),
        post_component_tvar_forcing_states: FlowVector::new(),
        active_tvar_forcing_states: Vec::new(),
        ts_export_cycles: HashMap::new(),
        active_this_specializations: BTreeSet::new(),
        fully_forced_tvars: IntHashSet::default(),
        validated_cyclic_tvars: IntHashSet::default(),
        post_inference_validation_flows: VecDeque::new(),
        post_inference_validation_callbacks: Vec::new(),
        merging_interface_field_types: HashMap::new(),
        merging_interface_dicts: HashMap::new(),
        merging_interface_typeparams: HashMap::new(),
        interface_prop_ids: BTreeMap::new(),
        infer_extends_types: BTreeMap::new(),
        env_value_cache: IntHashMap::default(),
        env_type_cache: IntHashMap::default(),
        missing_local_annot_lower_bounds: BTreeMap::new(),
        inferred_component_return: BTreeMap::new(),
        errors: ErrorSet::empty(),
        error_suppressions: ErrorSuppressions::empty(),
        severity_cover: CACHED_SEVERITY_COVER.with(|c| c.clone()),
        exists_checks: ALocMap::new(),
        exists_excuses: ALocMap::new(),
        voidable_checks: Vec::new(),
        test_prop_hits_and_misses: IntHashMap::default(),
        optional_chains_useful: ALocMap::new(),
        conditions: FlowVector::new(),
        strict_comparisons: FlowVector::new(),
        maybe_unused_promises: FlowVector::new(),
        constraint_cache: type_::FlowSet::default(),
        subst_cache: Default::default(),
        id_cache: Default::default(),
        fix_cache: Default::default(),
        this_specialize_cache: Default::default(),
        narrowing_cache: MultiLevelMap::new(),
        stuck_bound_flows: Vec::new(),
        running_bound_flows: HashMap::new(),
        key_set_flows: HashMap::new(),
        spread_cache: SpreadCache::new(),
        optimized_unions: OptimizedUnions::default(),
        const_fold_cache: Default::default(),
        exhaustive_checks: ALocMap::new(),
        signature_help_callee: ALocMap::new(),
        ctor_callee: ALocMap::new(),
        callee_instantiations: ALocMap::new(),
        union_opt: ALocMap::new(),
        checked_literal_tvars: IntHashSet::default(),
        checked_literal_tvar_cache: HashMap::new(),
        checked_props_cache: HashMap::new(),
        fun_proto_method_lookups: ALocSet::new(),
        enclosing_context_for_call: ALocMap::new(),
    }
}

/// Outcome of resolving a chain of `OpenT` wrappers on [`Context`].
pub enum FindResolved {
    /// Reached a non-`OpenT` type.
    Type(Type),
    /// The `OpenT` chain looped back to an already-visited tvar (holds the existing `OpenT` `Type`).
    Cycle(Type),
    /// Resolution stopped before leaving `OpenT` because the policy declined to force this tvar
    /// (for example an unforced `FullyResolved` tvar or an implicit type parameter; holds the
    /// existing `OpenT` `Type`).
    Stopped(Type),
}

impl FindResolved {
    pub fn into_type(self) -> Type {
        match self {
            FindResolved::Type(t) | FindResolved::Cycle(t) | FindResolved::Stopped(t) => t,
        }
    }
}

impl<'a> Context<'a> {
    /// The context `id` of the arena of `store`.
    pub fn new(store: ContextStore<'a>, id: ContextId) -> Self {
        assert!(
            store.arena.has_context(id),
            "{id:?} is not a context of this arena"
        );
        Context {
            store,
            id,
            annot_error_dst: AnnotErrorDst::Current,
            validating_post_force_tvars: IntHashSet::default(),
            active_ts_exports: HashMap::new(),
        }
    }

    pub fn id(&self) -> ContextId {
        self.id
    }

    /// Works on the context `id`, of the same arena, until the returned switch is dropped.
    pub fn switch_to(&mut self, id: ContextId) -> ContextSwitch<'_, 'a> {
        assert!(
            self.store.arena.has_context(id),
            "{id:?} is not a context of this arena"
        );
        let previous = std::mem::replace(&mut self.id, id);
        ContextSwitch { cx: self, previous }
    }

    fn inner(&self) -> &ContextInner {
        &self.store.arena.contexts[self.id.index]
    }

    fn inner_mut(&mut self) -> &mut ContextInner {
        &mut self.store.arena.contexts[self.id.index]
    }

    fn ccx(&self) -> &ComponentT {
        let arena = &*self.store.arena;
        &arena.components[arena.contexts[self.id.index].ccx.index]
    }

    fn ccx_mut(&mut self) -> &mut ComponentT {
        let arena = &mut *self.store.arena;
        let ccx = arena.contexts[self.id.index].ccx.index;
        &mut arena.components[ccx]
    }

    /// What `f` finds in the component of this context, or else in a later one of the arena.
    #[inline]
    fn find_in_arena<'s, T>(&'s self, f: impl FnMut(&'s ComponentT) -> Option<T>) -> Option<T> {
        let arena = &*self.store.arena;
        let ccx = arena.contexts[self.id.index].ccx.index;
        arena.components[ccx..].iter().find_map(f)
    }

    /// Asks what is upstream, and raises the errors that answering raised.
    fn ask_upstream<R>(
        &mut self,
        ask: impl FnOnce(&mut dyn Upstream, &mut AnnotErrors) -> Option<R>,
    ) -> Option<R> {
        let mut errors = Vec::new();
        let answer = ask(&mut **self.store.upstream.as_mut()?, &mut errors);
        for error in errors {
            match &mut self.annot_error_dst {
                // Nobody checks the file, so nobody reads its errors.
                AnnotErrorDst::Current => {}
                AnnotErrorDst::Checked(_) | AnnotErrorDst::Downstream(_) => {
                    self.add_annot_error(error)
                }
            }
        }
        answer
    }

    pub fn sig_file(&self, id: SigFileId) -> Rc<SigFile> {
        self.store.arena.sig_file(id)
    }

    /// Adds a signature file to the arena that owns this context.
    pub fn add_sig_file(&mut self, mk_sig_file: impl FnOnce(SigFileId) -> SigFile) -> SigFileId {
        self.store.arena.add_sig_file(mk_sig_file)
    }

    /// The exports of `file`, a dependency of the current context which `mk_dependency` makes in
    /// the arena `dependencies` the first time: the arena of the current context, or one upstream.
    pub fn dependency_exports(
        &mut self,
        dependencies: ArenaId,
        file: &FileKey,
        mk_dependency: &MkDependency<'_>,
    ) -> Result<Result<ModuleType, Type>, JobError> {
        if self.store.arena.id == dependencies {
            let (cx_id, file_id) = self
                .store
                .arena
                .dependency_or_insert_with(file, mk_dependency);
            let exports = self.sig_file(file_id).exports.dupe();
            exports(&mut self.switch_to(cx_id))
        } else {
            self.ask_upstream(|upstream, errors| {
                upstream.dependency_exports(dependencies, file, mk_dependency, errors)
            })
            .expect(
                "a context that imports a dependency has the arena of the dependencies upstream",
            )
        }
    }

    /// Whether annotation inference reports errors on the current context, as it does for the file
    /// being checked but not for its dependencies.
    pub fn is_annot_error_dst(&self) -> bool {
        match &self.annot_error_dst {
            AnnotErrorDst::Current => true,
            AnnotErrorDst::Checked(id) => *id == self.id,
            AnnotErrorDst::Downstream(_) => false,
        }
    }

    /// Reports the errors that annotation inference raises on `dst_cx`, a context of this arena,
    /// whatever context it works on.
    pub fn set_annot_error_dst(&mut self, dst_cx: ContextId) {
        self.annot_error_dst = AnnotErrorDst::Checked(dst_cx);
    }

    fn add_annot_error(&mut self, error: FlowError<ALoc>) {
        match &mut self.annot_error_dst {
            AnnotErrorDst::Current => self.add_error(error),
            AnnotErrorDst::Checked(id) => {
                let id = *id;
                self.switch_to(id).add_error(error);
            }
            AnnotErrorDst::Downstream(errors) => errors.push(error),
        }
    }

    /// Replaces how this context resolves its requires, for a context whose requires can only be
    /// resolved once it exists.
    pub fn set_resolve_require(&mut self, resolve_require: ResolveRequire) {
        self.inner_mut().resolve_require = resolve_require;
    }

    pub fn sig_cx(&self) -> &TypeContext<Cx> {
        &self.ccx().sig_cx
    }

    // modules

    pub fn in_declare_module(&self) -> bool {
        self.inner().environment.scope_kind == ScopeKind::DeclareModule
    }

    pub fn in_declare_namespace(&self) -> bool {
        self.inner().environment.scope_kind == ScopeKind::DeclareNamespace
    }

    // accessors

    pub fn metadata(&self) -> &Metadata {
        &self.inner().metadata
    }

    pub fn babel_loose_array_spread(&self) -> bool {
        self.inner().metadata.frozen.babel_loose_array_spread
    }

    pub fn ban_declare_function_with_implementation(&self) -> bool {
        self.inner()
            .metadata
            .frozen
            .ban_declare_function_with_implementation
    }

    pub fn file(&self) -> &FileKey {
        &self.inner().file
    }

    pub fn type_strictness_kind(&self) -> TypeStrictnessKind {
        TypeStrictnessKind::from_is_typescript(files::has_ts_ext(self.file()))
    }

    pub fn check_budget(&self) -> Result<(), JobError> {
        self.inner().budget.check()
    }

    /// Returns the per-file budget so dependency contexts (e.g., those built
    /// inside `dep_file`) can inherit the parent file's cancel + timeout
    /// budget rather than starting a fresh one.
    pub fn budget(&self) -> CheckBudget {
        self.inner().budget
    }

    pub fn is_configured_lib_file(&self, file: &FileKey) -> bool {
        files::is_lib_file(&self.inner().all_unordered_libs, file)
    }

    pub fn is_global_libdef(&self, file: &FileKey) -> bool {
        self.is_configured_lib_file(file)
            || self.inner().metadata.frozen.global_libdefs.contains(file)
    }

    pub fn is_builtin_ts_module(&self, file: &FileKey) -> bool {
        files::is_builtin_ts_module(
            &self.inner().metadata.frozen.file_options,
            &file.to_absolute(),
        )
    }

    pub fn is_libdef(&self, file: &FileKey) -> bool {
        self.is_global_libdef(file) || self.is_builtin_ts_module(file)
    }

    pub fn is_lib_reason(&self, reason: &Reason) -> bool {
        reason
            .loc()
            .source()
            .is_some_and(|file| self.is_libdef(file))
    }

    pub fn is_global_lib_context(&self) -> bool {
        self.is_global_libdef(&self.inner().file)
    }

    pub fn is_lib_context(&self) -> bool {
        self.is_libdef(&self.inner().file)
    }

    pub fn under_declaration_context(&self) -> bool {
        self.is_lib_context()
            || self.inner().file.check_suffix(".flow")
            || flow_parser::file_key::has_dts_ext(self.inner().file.as_str())
            || self.in_declare_module()
            || self.in_declare_namespace()
    }

    fn in_dirlist(&self, dirs: &[Regex]) -> bool {
        match dirs {
            [] => false,
            _ => {
                let filename = self.inner().file.to_absolute();
                let normalized_filename =
                    flow_common::sys_utils::normalize_filename_dir_sep(&filename);
                dirs.iter().any(|r| r.is_match(&normalized_filename))
            }
        }
    }

    /// The names of the builtins.
    pub fn builtin_names(&self) -> Rc<BuiltinNames> {
        self.store.builtin_names().unwrap_or_default()
    }

    /// Reads a builtin from the context it is merged into.
    fn read_builtin(&mut self, kind: BuiltinValueKind, name: &str) -> Option<(ALoc, Type)> {
        let Some((source, builtins)) = &self.store.arena.builtins else {
            return self.ask_upstream(|upstream, errors| upstream.read_builtin(kind, name, errors));
        };
        let lazy_val = match kind {
            BuiltinValueKind::Value => builtins.global_value(name),
            BuiltinValueKind::Type => builtins.global_type(name),
            BuiltinValueKind::UmdValue => builtins.global_umd_value(name),
        }?
        .dupe();
        let source = *source;
        Some(lazy_val.get_forced(&mut self.switch_to(source)).clone())
    }

    /// Reads a builtin module from the context it is merged into.
    fn read_builtin_module(
        &mut self,
        module: BuiltinModuleRef<'_>,
    ) -> Option<(Reason, Result<ModuleType, Type>)> {
        let Some((source, builtins)) = &self.store.arena.builtins else {
            return self
                .ask_upstream(|upstream, errors| upstream.read_builtin_module(module, errors));
        };
        let (reason, forcing_state) = match module {
            BuiltinModuleRef::Exact(name) => builtins.global_module(name),
            BuiltinModuleRef::Augmented(file) => builtins.augmented_module(file),
        }?
        .clone();
        let source = *source;
        let module = forcing_state.force(
            &mut self.switch_to(source),
            |cx, r| Err(cx.on_cyclic_tvar_error(r.dupe())),
            |r| Err(any_t::error(r.dupe())),
        );
        Some((reason, module))
    }

    pub fn builtin_value_opt(&mut self, name: &str) -> Option<(ALoc, Type)> {
        if let Some((l, t)) = self.inner().builtin_values.get(name) {
            return Some((l.dupe(), t.dupe()));
        }
        let (l, t) = self.read_builtin(BuiltinValueKind::Value, name)?;
        self.inner_mut()
            .builtin_values
            .insert(FlowSmolStr::from(name), (l.dupe(), t.dupe()));
        Some((l, t))
    }

    pub fn builtin_type_opt(&mut self, name: &str) -> Option<(ALoc, Type)> {
        if let Some((l, t)) = self.inner().builtin_types.get(name) {
            return Some((l.dupe(), t.dupe()));
        }
        match self.read_builtin(BuiltinValueKind::Type, name) {
            Some((l, t)) => {
                self.inner_mut()
                    .builtin_types
                    .insert(FlowSmolStr::from(name), (l.dupe(), t.dupe()));
                Some((l, t))
            }
            None => self
                .builtin_value_opt(name)
                .or_else(|| self.builtin_umd_value_opt(name)),
        }
    }

    /// The UMD global `name` declared with `export as namespace`.
    pub fn builtin_umd_value_opt(&mut self, name: &str) -> Option<(ALoc, Type)> {
        if let Some((l, t)) = self.inner().builtin_umd_values.get(name) {
            return Some((l.dupe(), t.dupe()));
        }
        let (l, t) = self.read_builtin(BuiltinValueKind::UmdValue, name)?;
        self.inner_mut()
            .builtin_umd_values
            .insert(FlowSmolStr::from(name), (l.dupe(), t.dupe()));
        Some((l, t))
    }

    /// Looks up a declared builtin module by its exact declared name (no wildcard matching).
    pub fn exact_builtin_module_opt(
        &mut self,
        name: &str,
    ) -> Option<(Reason, Result<ModuleType, Type>)> {
        if let Some((r, module)) = self.inner().builtin_modules.get(name) {
            return Some((r.dupe(), module.dupe()));
        }
        let (r, module) = self.read_builtin_module(BuiltinModuleRef::Exact(name))?;
        self.inner_mut()
            .builtin_modules
            .insert(FlowSmolStr::from(name), (r.dupe(), module.dupe()));
        Some((r, module))
    }

    pub fn builtin_module_opt(
        &mut self,
        name: &Userland,
    ) -> Option<(Reason, Result<ModuleType, Type>)> {
        if let Some((r, module)) = self.inner().builtin_modules.get(name.as_str()) {
            return Some((r.dupe(), module.dupe()));
        }
        let canonical_name = self.builtin_names().resolve_module_name(name)?;
        self.exact_builtin_module_opt(canonical_name.as_str())
    }

    /// The source module `file`, with the `declare module` blocks that augment it merged in.
    pub fn augmented_module_opt(
        &mut self,
        file: &FileKey,
    ) -> Option<(Reason, Result<ModuleType, Type>)> {
        self.read_builtin_module(BuiltinModuleRef::Augmented(file))
    }

    /// The module that the top-level `declare module` block `name` of the current file augments,
    /// with the augmentations merged in.
    pub fn module_augmentation_opt(
        &mut self,
        name: &str,
    ) -> Option<(Reason, Result<ModuleType, Type>)> {
        let names = self.builtin_names();
        match names.module_augmentation_target(self.file(), name)? {
            ModuleAugmentationTarget::File(target) => self.augmented_module_opt(target),
            ModuleAugmentationTarget::Library(module) => {
                self.read_builtin_module(BuiltinModuleRef::Exact(module))
            }
        }
    }

    pub fn component_syntax(&self) -> bool {
        self.inner().metadata.frozen.component_syntax || self.is_global_lib_context()
    }

    pub fn async_component_syntax(&self) -> bool {
        self.in_dirlist(&self.inner().metadata.frozen.async_component_syntax_includes)
            || self.inner().metadata.frozen.async_component_syntax
    }

    /// TypeScript has no hook syntax, so TypeScript files are always in hook compatibility mode.
    pub fn hook_compatibility(&self) -> bool {
        self.is_ts_file()
            || self.in_dirlist(&self.inner().metadata.frozen.hook_compatibility_includes)
            || (self.inner().metadata.frozen.hook_compatibility
                && !self.in_dirlist(&self.inner().metadata.frozen.hook_compatibility_excludes))
    }

    pub fn disallow_dynamic_import(&self) -> bool {
        self.inner().metadata.frozen.haste_disallow_dynamic_import
            && flow_common::files::haste_name_opt(
                &self.inner().metadata.frozen.file_options,
                &self.inner().file,
            )
            .is_some()
    }

    pub fn react_rule_enabled(&self, rule: ReactRule) -> bool {
        self.inner().metadata.frozen.react_rules.contains(&rule)
    }

    pub fn dev_only_refinement_info_as_errors(&self) -> bool {
        self.inner()
            .metadata
            .frozen
            .dev_only_refinement_info_as_errors
    }

    pub fn enable_const_params(&self) -> bool {
        self.inner().metadata.frozen.enable_const_params
            || self.inner().metadata.overridable.strict
            || self.inner().metadata.overridable.strict_local
    }

    pub fn strict_property_initialization(&self) -> bool {
        self.inner().metadata.frozen.strict_property_initialization
    }

    pub fn enable_custom_error(&self) -> bool {
        self.inner().metadata.frozen.enable_custom_error
    }

    pub fn enable_enums(&self) -> bool {
        self.is_ts_file() || self.inner().metadata.frozen.enable_enums
    }

    pub fn enable_jest_integration(&self) -> bool {
        self.inner().metadata.frozen.enable_jest_integration
    }

    pub fn enable_pattern_matching(&self) -> bool {
        self.inner().metadata.frozen.enable_pattern_matching
    }

    pub fn enable_records(&self) -> bool {
        self.inner().metadata.frozen.enable_records
            && match &self.inner().metadata.frozen.records_includes[..] {
                [] => true,
                dirs => self.in_dirlist(dirs),
            }
    }

    pub fn enable_relay_integration(&self) -> bool {
        self.inner().metadata.frozen.enable_relay_integration
            && flow_common::relay_options::enabled_for_file(
                &self.inner().metadata.frozen.relay_integration_excludes,
                &self.inner().file,
            )
    }

    pub fn relay_integration_esmodules(&self) -> bool {
        self.inner().metadata.frozen.relay_integration_esmodules
    }

    pub fn relay_integration_module_prefix(&self) -> Option<String> {
        flow_common::relay_options::module_prefix_for_file(
            &self
                .inner()
                .metadata
                .frozen
                .relay_integration_module_prefix_includes,
            &self.inner().file,
            self.inner()
                .metadata
                .frozen
                .relay_integration_module_prefix
                .as_deref(),
        )
    }

    pub fn errors(&self) -> ErrorSet {
        self.ccx().errors.dupe()
    }

    pub fn error_version(&self) -> u64 {
        self.ccx().errors.version()
    }

    #[inline]
    #[expect(
        clippy::too_many_arguments,
        reason = "hot-path flow cache insert forwarding FlowSet::add_with_scope"
    )]
    pub fn add_constraint_cache_with_scope(
        &mut self,
        restrictive_placeholders: bool,
        literal_checks_id: u32,
        speculating: bool,
        open_scope: bool,
        l: type_::Type,
        use_op: type_::UseOp,
        u: type_::Type,
        full_use_op: &type_::UseOp,
    ) -> (type_::FlowCacheInsert, u64) {
        let ccx = self.ccx_mut();
        let res = ccx.constraint_cache.add_with_scope(
            restrictive_placeholders,
            literal_checks_id,
            speculating,
            open_scope,
            l,
            use_op,
            u,
            full_use_op,
        );
        if matches!(res, type_::FlowCacheInsert::FailedHit) {
            ccx.errors.bump_version();
        }
        (res, ccx.errors.version())
    }

    #[inline]
    pub fn finish_flow_scope(
        &mut self,
        level_idx: u32,
        log_start: u32,
        scope_gen: u64,
        error_version: u64,
        is_err: bool,
        full_use_op: &type_::UseOp,
    ) {
        let ccx = self.ccx_mut();
        if is_err || ccx.errors.version() != error_version {
            ccx.constraint_cache.rollback_scope(
                level_idx,
                log_start,
                scope_gen,
                !is_err,
                full_use_op,
            );
            if !is_err {
                ccx.errors.bump_version();
            }
        } else {
            ccx.constraint_cache.complete_clean_scope(level_idx);
        }
    }

    pub fn error_suppressions(&self) -> &ErrorSuppressions {
        &self.ccx().error_suppressions
    }

    pub fn take_error_suppressions(&mut self) -> ErrorSuppressions {
        std::mem::take(&mut self.ccx_mut().error_suppressions)
    }

    pub fn evaluated(&self) -> type_::eval::Map<Type> {
        self.ccx().sig_cx.evaluated.dupe()
    }

    pub fn get_evaluated(&self, id: &type_::eval::Id) -> Option<Type> {
        self.ccx().sig_cx.evaluated.get(id).duped()
    }

    pub fn add_evaluated(&mut self, id: type_::eval::Id, t: Type) {
        let ccx = self.ccx_mut();
        ccx.sig_cx.evaluated.insert(id, t);
    }

    pub fn remove_evaluated(&mut self, id: &type_::eval::Id) {
        self.ccx_mut().sig_cx.evaluated.remove(id);
    }
    pub fn file_options(&self) -> Arc<FileOptions> {
        self.inner().metadata.frozen.file_options.dupe()
    }

    pub fn aloc_tables(&self) -> &HashMap<FileKey, LazyALocTable> {
        &self.ccx().aloc_tables
    }

    pub fn find_props(&mut self, id: type_::properties::Id) -> type_::properties::PropertiesMap {
        match self.find_in_arena(|ccx| ccx.property_map(&id)) {
            Some(Ok(pmap)) => pmap,
            Some(Err(owner)) if owner == self.id => self.force_lazy_property_map(id),
            Some(Err(owner)) => self.switch_to(owner).force_lazy_property_map(id),
            None => self
                .ask_upstream(|upstream, errors| upstream.property_map(&id, errors))
                .unwrap_or_else(|| panic!("{:?}", PropsNotFound(id))),
        }
    }

    pub fn find_props_opt(
        &mut self,
        id: type_::properties::Id,
    ) -> Option<type_::properties::PropertiesMap> {
        if self.has_property_map(&id) {
            Some(self.find_props(id))
        } else {
            None
        }
    }

    /// Substitutes the properties of the lazy property map `id` that have not been read yet, and
    /// makes it an ordinary property map.
    fn force_lazy_property_map(
        &mut self,
        id: type_::properties::Id,
    ) -> type_::properties::PropertiesMap {
        let (source, subst) = match self.ccx().lazy_property_maps.get(&id) {
            Some(lazy) => (lazy.source.dupe(), lazy.subst.dupe()),
            None => panic!("{:?}", PropsNotFound(id)),
        };
        let source_map = self.find_props(source);
        let pmap = source_map.ident_map_with_name(|name, prop| {
            let substituted = self
                .ccx()
                .lazy_property_maps
                .get(&id)
                .and_then(|lazy| lazy.substituted.get(name))
                .duped();
            match substituted {
                Some(prop) => prop,
                None => subst(self, prop),
            }
        });
        let ccx = self.ccx_mut();
        ccx.lazy_property_maps.remove(&id);
        ccx.sig_cx.property_maps.insert(&id, pmap.dupe());
        pmap
    }

    /// Adds the property map `id`, whose properties are those of `source` substituted with
    /// `subst` when they are read, and in which `free_vars` are the free type parameters.
    pub fn add_lazy_property_map(
        &mut self,
        id: type_::properties::Id,
        source: type_::properties::Id,
        subst: SubstProperty,
        targs: Rc<[Type]>,
        free_vars: Rc<[SubstName]>,
    ) {
        let owner = self.id;
        let ccx = self.ccx_mut();
        ccx.fully_resolved_property_maps.remove(&id);
        ccx.property_map_free_vars.insert(&id, free_vars);
        ccx.lazy_property_maps.insert(
            &id,
            LazyPropertyMap {
                owner,
                source,
                subst,
                targs,
                substituted: HashMap::new(),
            },
        );
    }

    /// The source and the substituted types of the property map `id`, if it is lazy and not forced.
    pub fn lazy_property_map_parts(
        &self,
        id: &type_::properties::Id,
    ) -> Option<(type_::properties::Id, Rc<[Type]>)> {
        self.find_in_arena(|ccx| ccx.lazy_property_map_parts(id))
            .or_else(|| self.store.upstream.as_ref()?.lazy_property_map_parts(id))
    }

    pub fn property_map_free_vars(&self, id: &type_::properties::Id) -> Option<Rc<[SubstName]>> {
        self.find_in_arena(|ccx| ccx.property_map_free_vars.get(id))
            .duped()
            .or_else(|| self.store.upstream.as_ref()?.property_map_free_vars(id))
    }

    pub fn set_property_map_free_vars(
        &mut self,
        id: type_::properties::Id,
        free_vars: Rc<[SubstName]>,
    ) {
        self.ccx_mut().property_map_free_vars.insert(&id, free_vars);
    }

    pub fn find_call(&self, id: i32) -> Type {
        self.find_in_arena(|ccx| ccx.sig_cx.call_props.get(&id))
            .duped()
            .or_else(|| self.store.upstream.as_ref()?.call_prop(id))
            .ok_or(CallNotFound(id))
            .unwrap()
    }

    pub fn find_exports(&self, id: type_::exports::Id) -> type_::exports::T {
        self.find_in_arena(|ccx| ccx.sig_cx.export_maps.get(&id))
            .duped()
            .or_else(|| self.store.upstream.as_ref()?.export_map(id))
            .ok_or(ExportsNotFound(id))
            .unwrap()
    }

    pub fn find_require(&mut self, mref: &FlowImportSpecifier) -> ResolvedRequire {
        let resolve_require = self.inner().resolve_require.dupe();
        resolve_require(self, mref)
    }

    pub fn graph(&self) -> &type_::constraint::Graph<type_::constraint::Constraints<Cx>> {
        &self.ccx().sig_cx.graph
    }

    pub fn graph_mut(
        &mut self,
    ) -> &mut type_::constraint::Graph<type_::constraint::Constraints<Cx>> {
        &mut self.ccx_mut().sig_cx.graph
    }

    pub fn is_checked(&self) -> bool {
        self.inner().metadata.overridable.checked
    }

    pub fn is_verbose(&self) -> bool {
        match &self.inner().metadata.frozen.verbose {
            None => false,
            Some(v) if v.focused_files.is_none() => {
                v.enabled_during_flowlib || !self.is_lib_context()
            }
            Some(v) => {
                let file = &self.inner().file;
                if self.is_lib_context() {
                    v.enabled_during_flowlib
                } else {
                    v.focused_files.as_ref().is_some_and(|files| {
                        let abs = file.to_absolute();
                        files.iter().any(|f| f == &abs)
                    })
                }
            }
        }
    }

    pub fn is_strict(&self) -> bool {
        self.in_declare_module() || self.inner().metadata.overridable.strict
    }

    pub fn is_strict_local(&self) -> bool {
        self.inner().metadata.overridable.strict_local
    }

    pub fn available_platforms(&self) -> Option<&PlatformSet> {
        self.inner()
            .metadata
            .overridable
            .available_platforms
            .as_ref()
    }

    pub fn has_explicit_supports_platform(&self) -> bool {
        self.inner()
            .metadata
            .overridable
            .has_explicit_supports_platform
    }

    pub fn include_suppressions(&self) -> bool {
        self.inner().metadata.frozen.include_suppressions
    }

    pub fn severity_cover(&self) -> &FlowOrdMap<FileKey, LintSeverityCover> {
        &self.ccx().severity_cover
    }

    pub fn has_property_map(&self, id: &type_::properties::Id) -> bool {
        self.find_in_arena(|ccx| ccx.has_property_map(id).then_some(()))
            .is_some()
            || self
                .store
                .upstream
                .as_ref()
                .is_some_and(|upstream| upstream.has_property_map(id))
    }

    pub fn projects_options(&self) -> &ProjectsOptions {
        &self.inner().metadata.frozen.projects_options
    }

    pub fn react_custom_jsx_typing(&self) -> bool {
        self.inner().metadata.frozen.react_custom_jsx_typing
    }

    pub fn react_runtime(&self) -> ReactRuntime {
        self.inner().metadata.overridable.react_runtime
    }

    pub fn recursion_limit(&self) -> i32 {
        self.inner().metadata.frozen.recursion_limit
    }

    pub fn root(&self) -> &PathBuf {
        &self.inner().metadata.frozen.root
    }

    pub fn facebook_fbs(&self) -> Option<&str> {
        self.inner().metadata.frozen.facebook_fbs.as_deref()
    }

    pub fn facebook_fbt(&self) -> Option<&str> {
        self.inner().metadata.frozen.facebook_fbt.as_deref()
    }

    pub fn facebook_module_interop(&self) -> bool {
        self.inner().metadata.frozen.facebook_module_interop
    }

    pub fn should_ignore_non_literal_requires(&self) -> bool {
        self.inner().metadata.frozen.ignore_non_literal_requires
    }

    pub fn should_munge_underscores(&self) -> bool {
        self.inner().metadata.overridable.munge_underscores
    }

    pub fn check_jsdoc(&self) -> bool {
        self.inner().metadata.overridable.check_jsdoc
            && !self.is_global_lib_context()
            && !self.file().is_lib_file()
    }

    pub fn jsdoc_types(&self) -> flow_parser_utils::jsdoc_type::JsdocTypeMap<ALoc> {
        self.inner().jsdoc_types.dupe()
    }

    pub fn set_jsdoc_types(
        &mut self,
        jsdoc_types: flow_parser_utils::jsdoc_type::JsdocTypeMap<ALoc>,
    ) {
        self.inner_mut().jsdoc_types = jsdoc_types;
    }

    pub fn should_strip_root(&self) -> bool {
        self.inner().metadata.frozen.strip_root
    }

    pub fn stylex_shorthand_prop(&self) -> Option<&str> {
        self.inner()
            .metadata
            .frozen
            .stylex_shorthand_prop
            .as_deref()
    }

    pub fn export_star_excludes_default(&self) -> bool {
        self.inner().metadata.frozen.export_star_excludes_default
    }

    pub fn package_boundary(&self) -> bool {
        self.inner().metadata.frozen.package_boundary
    }

    pub fn ts_syntax(&self) -> bool {
        self.inner().metadata.frozen.ts_syntax || self.is_global_lib_context()
    }

    /// Whether TypeScript's definite assignment assertions (`let x!: T`, `value!: T`) are
    /// enabled. TypeScript files always allow them.
    pub fn definite_assignment_assertions(&self) -> bool {
        self.is_ts_file() || self.inner().metadata.frozen.definite_assignment_assertions
    }

    pub fn typescript_library_definition_support(&self) -> bool {
        self.inner()
            .metadata
            .frozen
            .typescript_library_definition_support
    }

    /// Whether the current source module contributes a supported `declare global` block or a
    /// `.d.ts` `export as namespace` UMD global.
    pub fn is_ts_global_augmentation(&self) -> bool {
        self.inner().metadata.overridable.is_ts_global_augmentation
    }

    pub fn is_ts_module_augmentation(&self) -> bool {
        self.inner().metadata.overridable.is_ts_module_augmentation
    }

    pub fn is_ts_file(&self) -> bool {
        files::has_ts_ext(self.file())
    }

    pub fn assert_operator_enabled(&self) -> bool {
        self.is_ts_file() || self.inner().metadata.frozen.assert_operator.usable()
    }

    pub fn assert_operator_specialized(&self) -> bool {
        !self.is_ts_file() && self.inner().metadata.frozen.assert_operator.specialized()
    }

    pub fn type_expansion_recursion_limit(&self) -> i32 {
        self.inner().metadata.frozen.type_expansion_recursion_limit
    }

    pub fn delayed_forcing_tvars(&self) -> &FlowOrdSet<i32> {
        &self.ccx().delayed_forcing_tvars
    }

    fn post_component_tvar_forcing_states(&mut self) -> FlowVector<ForcingState<Cx>> {
        std::mem::take(&mut self.ccx_mut().post_component_tvar_forcing_states)
    }

    pub fn force_post_component_tvars(&mut self) -> Result<(), JobError> {
        for state in self.post_component_tvar_forcing_states().iter() {
            if self.is_active_tvar_forcing_state(state) {
                self.ccx_mut()
                    .post_component_tvar_forcing_states
                    .push_back(state.clone());
            } else {
                self.try_force_fully_resolved_tvar(state)?;
            }
        }
        Ok(())
    }

    pub fn is_fully_forced_tvar(&self, root_id: i32) -> bool {
        self.ccx().fully_forced_tvars.contains(&root_id)
    }

    pub fn add_fully_forced_tvars(&mut self, root_ids: impl IntoIterator<Item = i32>) {
        self.ccx_mut().fully_forced_tvars.extend(root_ids);
    }

    /// Whether the fully resolved type variable `id` is being forced.
    pub fn is_active_tvar(&self, id: i32) -> bool {
        match self.find_constraints(id) {
            Some(type_::constraint::Constraints::FullyResolved(state)) => {
                self.is_active_tvar_forcing_state(state)
            }
            // Nothing upstream is still being forced once it has answered.
            Some(type_::constraint::Constraints::Resolved(_)) | None => false,
        }
    }

    fn is_active_tvar_forcing_state(&self, state: &ForcingState<Cx>) -> bool {
        self.ccx()
            .active_tvar_forcing_states
            .iter()
            .any(|active| active.ptr_eq(state))
    }

    /// The flows queued for the post-inference validation, which runs them once.
    pub fn take_post_inference_validation_flows(&mut self) -> VecDeque<(Type, UseOp, Type)> {
        std::mem::take(&mut self.ccx_mut().post_inference_validation_flows)
    }

    /// The callbacks queued for the post-inference validation, which runs them once.
    pub fn take_post_inference_validation_callbacks(
        &mut self,
    ) -> Vec<PostInferenceValidationCallback> {
        std::mem::take(&mut self.ccx_mut().post_inference_validation_callbacks)
    }

    /// Reserve a slot in `merging_interface_field_types` for every interface
    /// that participates in a merge, so later `record_interface_field` calls
    /// know who to record for in O(1). The set of participating interfaces is
    /// whatever env_builder reported in `interface_merge_conflicts`; we don't
    /// compute it ourselves.
    pub fn init_interface_merge_field_index(&mut self) {
        let interface_merge_conflicts =
            self.environment().var_info.interface_merge_conflicts.dupe();
        let declare_class_interface_merge_conflicts = self
            .environment()
            .var_info
            .declare_class_interface_merge_conflicts
            .dupe();
        let ccx = self.ccx_mut();
        ccx.merging_interface_typeparams.clear();
        ccx.merging_interface_dicts.clear();
        let table = &mut ccx.merging_interface_field_types;
        table.clear();
        let mut install = |good_loc: &ALoc, bad_locs: &Vec<ALoc>| {
            table.entry(good_loc.dupe()).or_insert_with(HashMap::new);
            for bad_loc in bad_locs {
                table.entry(bad_loc.dupe()).or_insert_with(HashMap::new);
            }
        };
        for (good_loc, bad_locs) in interface_merge_conflicts.iter() {
            install(good_loc, bad_locs);
        }
        for (good_loc, bad_locs) in declare_class_interface_merge_conflicts.iter() {
            install(good_loc, bad_locs);
        }
    }

    pub fn record_interface_tparams(
        &mut self,
        id_loc: ALoc,
        tparams: &type_::TypeParams,
        tparams_map: &FlowOrdMap<SubstName, Type>,
    ) {
        if !self
            .ccx()
            .merging_interface_field_types
            .contains_key(&id_loc)
        {
            return;
        }

        let tparams = match tparams {
            None => Vec::new(),
            Some((_, tparams)) => tparams
                .iter()
                .filter_map(|tparam| {
                    tparams_map
                        .get(&tparam.name)
                        .map(|t| (tparam.dupe(), t.dupe()))
                })
                .collect(),
        };
        self.ccx_mut()
            .merging_interface_typeparams
            .insert(id_loc, tparams);
    }

    /// TypeScript declaration merging matches type parameters positionally,
    /// not by spelling. The source declaration may write
    /// `interface Foo<TValue>`, while the canonical declaration wrote
    /// `interface Foo<T>`. Member types copied or compared from the source
    /// declaration therefore need `TValue` substituted with the canonical
    /// `GenericT` for `T`. A length mismatch means another validation owns
    /// the arity error, so the checker leaves the member types unchanged.
    pub fn interface_tparam_subst_map(
        &self,
        source_loc: &ALoc,
        target_loc: &ALoc,
    ) -> FlowOrdMap<SubstName, Type> {
        let typeparams = &self.ccx().merging_interface_typeparams;
        let (Some(source_tparams), Some(target_tparams)) =
            (typeparams.get(source_loc), typeparams.get(target_loc))
        else {
            return FlowOrdMap::new();
        };
        if source_tparams.len() != target_tparams.len() {
            return FlowOrdMap::new();
        }
        source_tparams
            .iter()
            .zip(target_tparams)
            .map(|((source_tparam, _), (_, target_t))| (source_tparam.name.dupe(), target_t.dupe()))
            .collect()
    }

    /// Remember that interface `id_loc` declared a Field named `name` of type
    /// `t`. Only matters for interfaces that participate in declaration
    /// merging — for anyone else, the absence of a slot in the table makes
    /// this a no-op. If the same name shows up twice in one declaration (a
    /// syntax-level oddity that the rest of the diff treats as "first
    /// wins"), we keep the first type so the post-inference check sees the
    /// same type the merger sees.
    pub fn record_interface_field(&mut self, id_loc: ALoc, name: Name, t: Type) {
        if let Some(inner) = self
            .ccx_mut()
            .merging_interface_field_types
            .get_mut(&id_loc)
        {
            inner.entry(name).or_insert(t);
        }
    }

    pub fn record_interface_dict(&mut self, id_loc: ALoc, key: Type, value: Type) {
        let ccx = self.ccx_mut();
        if ccx.merging_interface_field_types.contains_key(&id_loc) {
            ccx.merging_interface_dicts
                .entry(id_loc)
                .or_default()
                .push((key, value));
        }
    }

    fn merged_declaration_type(&self, loc: &ALoc) -> TypeOrTypeDescT {
        self.environment()
            .find_ordinary_write(loc.dupe())
            .map(|entry| TypeOrTypeDescT::Type(entry.t.dupe()))
            .unwrap_or(TypeOrTypeDescT::TypeDesc(ErrorTypeDesc::Unknown))
    }

    pub fn merged_declaration_use_op(
        conflict: MergedDeclarationConflict,
        first_decl_loc: ALoc,
        first_decl: TypeOrTypeDescT,
        current_decl_loc: ALoc,
    ) -> UseOp {
        UseOp::op(RootUseOp::MergedDeclaration(Box::new(
            MergedDeclarationData {
                conflict,
                first_decl_loc,
                first_decl,
                current_decl: VirtualReason::new(None, current_decl_loc),
            },
        )))
    }

    /// Per-merge-group indexer obligations for interface declaration merging.
    /// Each group lists declarations that have recorded indexers in source order,
    /// paired with their declaration type and tparam substitution into the first
    /// declaration's namespace.
    pub fn interface_merge_dict_groups(
        &self,
    ) -> Vec<
        Vec<(
            ALoc,
            TypeOrTypeDescT,
            FlowOrdMap<SubstName, Type>,
            Vec<(Type, Type)>,
        )>,
    > {
        let interface_conflicts = self.environment().var_info.interface_merge_conflicts.dupe();
        let dc_conflicts = self
            .environment()
            .var_info
            .declare_class_interface_merge_conflicts
            .dupe();
        let dicts = &self.ccx().merging_interface_dicts;
        let walk = |conflicts: &FlowOrdMap<ALoc, Vec<ALoc>>,
                    acc: &mut Vec<
            Vec<(
                ALoc,
                TypeOrTypeDescT,
                FlowOrdMap<SubstName, Type>,
                Vec<(Type, Type)>,
            )>,
        >| {
            for (good_loc, bad_locs) in conflicts.iter() {
                let mut group = Vec::new();
                if let Some(good_dicts) = dicts.get(good_loc) {
                    group.push((
                        good_loc.dupe(),
                        self.merged_declaration_type(good_loc),
                        FlowOrdMap::new(),
                        good_dicts.clone(),
                    ));
                }
                for bad_loc in bad_locs {
                    if let Some(bad_dicts) = dicts.get(bad_loc) {
                        group.push((
                            bad_loc.dupe(),
                            self.merged_declaration_type(bad_loc),
                            self.interface_tparam_subst_map(bad_loc, good_loc),
                            bad_dicts.clone(),
                        ));
                    }
                }
                if group.len() >= 2 {
                    acc.push(group);
                }
            }
        };
        let mut acc = Vec::new();
        walk(&interface_conflicts, &mut acc);
        walk(&dc_conflicts, &mut acc);
        acc
    }

    /// The list of "these two types should be the same, and here's why"
    /// obligations that interface declaration merging produces. Post-inference
    /// substitutes the current declaration's type parameters into the earlier
    /// declaration's namespace and unifies shared fields and repeated type
    /// parameter defaults.
    pub fn interface_merge_unify_tasks(
        &self,
    ) -> Vec<(UseOp, FlowOrdMap<SubstName, Type>, Type, Type)> {
        let interface_conflicts = self.environment().var_info.interface_merge_conflicts.dupe();
        let dc_conflicts = self
            .environment()
            .var_info
            .declare_class_interface_merge_conflicts
            .dupe();
        let fields = &self.ccx().merging_interface_field_types;
        let typeparams = &self.ccx().merging_interface_typeparams;
        let walk =
            |conflicts: &FlowOrdMap<ALoc, Vec<ALoc>>,
             acc: &mut Vec<(UseOp, FlowOrdMap<SubstName, Type>, Type, Type)>| {
                for (good_loc, bad_locs) in conflicts.iter() {
                    let Some(good_fields) = fields.get(good_loc) else {
                        continue;
                    };
                    let first_decl = self.merged_declaration_type(good_loc);
                    for bad_loc in bad_locs {
                        let Some(bad_fields) = fields.get(bad_loc) else {
                            continue;
                        };
                        let use_op = Self::merged_declaration_use_op(
                            MergedDeclarationConflict::Property,
                            good_loc.dupe(),
                            first_decl.clone(),
                            bad_loc.dupe(),
                        );
                        let tparam_subst_map = self.interface_tparam_subst_map(bad_loc, good_loc);
                        for (name, bad_t) in bad_fields.iter() {
                            if let Some(good_t) = good_fields.get(name) {
                                acc.push((
                                    use_op.dupe(),
                                    tparam_subst_map.dupe(),
                                    bad_t.dupe(),
                                    good_t.dupe(),
                                ));
                            }
                        }
                    }

                    let declaration_locs: Vec<&ALoc> =
                        std::iter::once(good_loc).chain(bad_locs.iter()).collect();
                    let declaration_tparams: Option<Vec<_>> = declaration_locs
                        .iter()
                        .map(|loc| typeparams.get(*loc))
                        .collect();
                    let Some(declaration_tparams) = declaration_tparams else {
                        continue;
                    };
                    let Some(arity) = declaration_tparams.first().map(|tparams| tparams.len())
                    else {
                        continue;
                    };
                    if declaration_tparams
                        .iter()
                        .any(|tparams| tparams.len() != arity)
                    {
                        continue;
                    }

                    let mut first_defaults: Vec<Option<(ALoc, Type)>> =
                        std::iter::repeat_with(|| None).take(arity).collect();
                    for (decl_loc, tparams) in declaration_locs.iter().zip(declaration_tparams) {
                        for (index, (tparam, _)) in tparams.iter().enumerate() {
                            let Some(default) = tparam.default.as_ref() else {
                                continue;
                            };
                            match &first_defaults[index] {
                                None => {
                                    first_defaults[index] =
                                        Some(((*decl_loc).dupe(), default.dupe()));
                                }
                                Some((first_loc, first_default)) => {
                                    let use_op = UseOp::op(RootUseOp::MergedDeclaration(Box::new(
                                        MergedDeclarationData {
                                            conflict: MergedDeclarationConflict::TypeParamDefault,
                                            first_decl_loc: first_loc.dupe(),
                                            first_decl: self.merged_declaration_type(first_loc),
                                            current_decl: VirtualReason::new(
                                                None,
                                                (*decl_loc).dupe(),
                                            ),
                                        },
                                    )));
                                    acc.push((
                                        use_op,
                                        self.interface_tparam_subst_map(decl_loc, first_loc),
                                        default.dupe(),
                                        first_default.dupe(),
                                    ));
                                }
                            }
                        }
                    }
                }
            };
        let mut acc = Vec::new();
        walk(&interface_conflicts, &mut acc);
        walk(&dc_conflicts, &mut acc);
        acc
    }

    pub fn interface_prop_ids(
        &self,
    ) -> &BTreeMap<ALoc, (type_::properties::Id, type_::properties::Id)> {
        &self.ccx().interface_prop_ids
    }

    /// Hand the merger a way to find this declaration's property maps later.
    /// The ids point at the heap-allocated maps that back its InstanceT; the
    /// merger takes those ids and copies properties between them when
    /// several decls of the same interface need to be folded together.
    pub fn add_interface_prop_ids(
        &mut self,
        loc: ALoc,
        own_props: type_::properties::Id,
        proto_props: type_::properties::Id,
    ) {
        self.ccx_mut()
            .interface_prop_ids
            .insert(loc, (own_props, proto_props));
    }

    pub fn infer_extends_type_cell(&mut self, name_loc: ALoc) -> Rc<RefCell<Option<Type>>> {
        self.ccx_mut()
            .infer_extends_types
            .entry(name_loc)
            .or_default()
            .dupe()
    }

    pub fn set_infer_extends_type(&mut self, name_loc: ALoc, extends_t: Type) {
        *self.infer_extends_type_cell(name_loc).borrow_mut() = Some(extends_t);
    }

    pub fn env_cache_find_opt(
        &self,
        for_value: bool,
        id: i32,
    ) -> Option<PossiblyRefinedWriteState> {
        let cache = if for_value {
            &self.ccx().env_value_cache
        } else {
            &self.ccx().env_type_cache
        };
        cache.get(&id).cloned()
    }

    pub fn missing_local_annot_lower_bounds(&self) -> &ALocFuzzyMap<Vec<Type>> {
        &self.ccx().missing_local_annot_lower_bounds
    }

    pub fn inferred_component_return(&self) -> &ALocFuzzyMap<Vec1<Type>> {
        &self.ccx().inferred_component_return
    }

    pub fn use_unknown_in_catch_variables(&self) -> bool {
        self.inner().metadata.frozen.use_unknown_in_catch_variables
    }

    pub fn ban_spread_key_props(&self) -> bool {
        self.inner().metadata.frozen.ban_spread_key_props
    }

    pub fn verbose(&self) -> Option<&Verbose> {
        self.inner().metadata.frozen.verbose.as_deref()
    }

    pub fn slow_to_check_logging(&self) -> &SlowToCheckLogging {
        &self.inner().metadata.frozen.slow_to_check_logging
    }

    pub fn max_workers(&self) -> i32 {
        self.inner().metadata.frozen.max_workers
    }

    pub fn missing_module_generators(&self) -> &[(Regex, String)] {
        &self.inner().metadata.frozen.missing_module_generators
    }

    pub fn no_implicit_override(&self) -> bool {
        self.inner().metadata.frozen.no_implicit_override
    }

    pub fn no_unchecked_indexed_access(&self) -> bool {
        self.inner().metadata.frozen.no_unchecked_indexed_access
    }

    pub fn jsx(&self) -> &JsxMode {
        &self.inner().metadata.overridable.jsx
    }

    pub fn exists_checks(&self) -> &ALocMap<BTreeSet<Type>> {
        &self.ccx().exists_checks
    }

    pub fn exists_excuses(&self) -> &ALocMap<ExistsCheck> {
        &self.ccx().exists_excuses
    }

    pub fn exists_excuses_mut(&mut self) -> &mut ALocMap<ExistsCheck> {
        &mut self.ccx_mut().exists_excuses
    }

    pub fn voidable_checks(&self) -> &Vec<VoidableCheck> {
        &self.ccx().voidable_checks
    }

    pub fn reachable_deps(&self) -> &BTreeSet<FileKey> {
        &self.inner().reachable_deps
    }

    pub fn environment(&self) -> &LocEnv<Cx> {
        &self.inner().environment
    }

    pub fn environment_mut(&mut self) -> &mut LocEnv<Cx> {
        &mut self.inner_mut().environment
    }

    pub fn typing_mode(&self) -> &TypingMode {
        &self.inner().typing_mode
    }

    pub fn node_cache(&self) -> &NodeCache<Cx> {
        &self.inner().node_cache
    }

    pub fn node_cache_mut(&mut self) -> &mut NodeCache<Cx> {
        &mut self.inner_mut().node_cache
    }

    pub fn refined_locations(&self) -> &ALocMap<FlowOrdSet<ALoc>> {
        &self.inner().refined_locations
    }

    pub fn aggressively_invalidated_locations(&self) -> &ALocMap<RefinementInvalidation> {
        &self.inner().aggressively_invalidated_locations
    }

    pub fn switch_to_match_eligible_locations(&self) -> &ALocSet {
        &self.inner().switch_to_match_eligible_locations
    }

    pub fn add_ts_import_provenance(
        &mut self,
        def_loc: ALoc,
        source: FlowImportSpecifier,
        remote_name: FlowSmolStr,
    ) {
        self.inner_mut()
            .ts_import_provenance
            .insert(def_loc, (source, remote_name));
    }

    pub fn find_ts_import_provenance(
        &self,
        def_loc: &ALoc,
    ) -> Option<(FlowImportSpecifier, FlowSmolStr)> {
        self.inner()
            .ts_import_provenance
            .get(def_loc)
            .map(|(s, r)| (s.dupe(), r.dupe()))
    }

    pub fn hint_map_arglist_cache(
        &self,
    ) -> &HashMap<(ALoc, Option<ALoc>), Vec<(ALoc, type_::CallArg)>> {
        &self.inner().hint_map_arglist_cache
    }

    pub fn hint_map_jsx_cache(
        &self,
    ) -> &HashMap<(Reason, String, Vec<ALoc>, ALoc), LazyHintMapJsx> {
        &self.inner().hint_map_jsx_cache
    }

    pub fn hint_map_jsx_cache_mut(
        &mut self,
    ) -> &mut HashMap<(Reason, String, Vec<ALoc>, ALoc), LazyHintMapJsx> {
        &mut self.inner_mut().hint_map_jsx_cache
    }

    pub fn hint_map_arglist_cache_mut(
        &mut self,
    ) -> &mut HashMap<(ALoc, Option<ALoc>), Vec<(ALoc, type_::CallArg)>> {
        &mut self.inner_mut().hint_map_arglist_cache
    }

    /// The cached result of the hint decomposition `id` evaluated with `instantiation`.
    pub fn hint_eval_cache_find_opt(
        &self,
        id: i32,
        instantiation: type_::HintInstantiation,
    ) -> Option<Option<Type>> {
        self.inner()
            .hint_eval_cache
            .get(&(id, instantiation))
            .duped()
    }

    pub fn automatic_require_default(&self) -> bool {
        self.inner().metadata.frozen.automatic_require_default
    }

    pub fn pid_prefix(&self) -> String {
        if self.max_workers() > 0 {
            format!("[{}] ", std::process::id())
        } else {
            String::new()
        }
    }

    // Mutators

    pub fn add_exhaustive_check(&mut self, loc: ALoc, x: (Vec<ALoc>, bool)) {
        self.ccx_mut().exhaustive_checks.insert(loc, x);
    }

    pub fn add_error(&mut self, error: FlowError<ALoc>) {
        self.ccx_mut().errors.add(error);
    }

    pub fn reset_errors(&mut self, errors: ErrorSet) {
        self.ccx_mut().errors = errors;
    }

    /// Run [f] with the current error set snapshotted, then restore it.
    /// Useful when a probe must call into machinery that can emit unrelated
    /// errors as a side effect (e.g. concretization). The snapshot is
    /// restored even if [f] returns an [Err].
    pub fn with_suppressed_errors<T, E>(
        &mut self,
        f: impl FnOnce(&mut Self) -> Result<T, E>,
    ) -> Result<T, E> {
        let saved = self.errors();
        let level = self.constraint_cache().level_count();
        self.constraint_cache_mut().push_level();
        let r = f(self);
        self.constraint_cache_mut().truncate_to(level);
        self.reset_errors(saved);
        r
    }

    pub fn add_error_suppressions(&mut self, suppressions: ErrorSuppressions) {
        self.ccx_mut().error_suppressions.union(suppressions);
    }

    pub fn add_severity_covers(&mut self, severity_covers: FlowOrdMap<FileKey, LintSeverityCover>) {
        self.ccx_mut().severity_cover.extend(severity_covers);
    }

    pub fn add_property_map(
        &mut self,
        id: type_::properties::Id,
        pmap: type_::properties::PropertiesMap,
    ) {
        let ccx = self.ccx_mut();
        ccx.lazy_property_maps.remove(&id);
        ccx.property_map_free_vars.remove(&id);
        ccx.fully_resolved_property_maps.remove(&id);
        ccx.sig_cx.property_maps.insert(&id, pmap);
    }

    pub fn is_property_map_fully_resolved(&self, id: &type_::properties::Id) -> bool {
        self.ccx().fully_resolved_property_maps.contains(id)
    }

    pub fn mark_property_map_fully_resolved(&mut self, id: type_::properties::Id) {
        self.ccx_mut().fully_resolved_property_maps.insert(&id);
    }

    pub fn add_call_prop(&mut self, id: i32, t: Type) {
        self.ccx_mut().sig_cx.call_props.insert(id, t);
    }

    pub fn add_export_map(&mut self, id: type_::exports::Id, tmap: type_::exports::T) {
        self.ccx_mut().sig_cx.export_maps.insert(id, tmap);
    }

    pub fn add_tvar(&mut self, id: i32, constraints: type_::constraint::Constraints<Cx>) {
        self.graph_mut().insert(id, constraints);
    }

    pub fn add_fresh_tvar(&mut self, id: i32, constraints: type_::constraint::Constraints<Cx>) {
        self.graph_mut().insert_fresh(id, constraints);
    }

    pub fn set_synthesis_produced_uncacheable_result(&mut self) {
        match self.inner().typing_mode {
            TypingMode::SynthesisMode { .. } => {
                self.ccx_mut().synthesis_produced_uncacheable_result = true;
            }
            _ => {}
        }
    }

    /// A placeholder, for a type parameter that something reaches when `reached` (see
    /// `PlaceholderTData::reached`).
    pub fn mk_placeholder(&mut self, reason: Reason, bound: Type, reached: bool) -> Type {
        self.set_synthesis_produced_uncacheable_result();
        if reached {
            placeholder_t::reached(reason, bound)
        } else {
            placeholder_t::why(reason, bound)
        }
    }

    /// Queues the forcing of the fully resolved type variable `id` of this context's component.
    pub fn add_post_component_tvar(&mut self, id: i32) {
        let ccx = self.ccx_mut();
        let Some(type_::constraint::Constraints::FullyResolved(state)) = ccx.sig_cx.graph.get(id)
        else {
            panic!("add_post_component_tvar: {id} is not a fully resolved type variable here");
        };
        let state = state.clone();
        ccx.delayed_forcing_tvars.insert(id);
        ccx.post_component_tvar_forcing_states.push_front(state);
    }

    pub fn add_post_inference_subtyping_check(&mut self, l: Type, use_op: UseOp, u: Type) {
        self.ccx_mut()
            .post_inference_validation_flows
            .push_front((l, use_op, u));
    }

    pub fn add_post_inference_validation_callback(&mut self, f: PostInferenceValidationCallback) {
        self.ccx_mut().post_inference_validation_callbacks.push(f);
    }

    pub fn add_env_cache_entry(&mut self, for_value: bool, id: i32, t: PossiblyRefinedWriteState) {
        if for_value {
            self.ccx_mut().env_value_cache.insert(id, t);
        } else {
            self.ccx_mut().env_type_cache.insert(id, t);
        }
    }

    pub fn add_voidable_check(&mut self, voidable_check: VoidableCheck) {
        self.ccx_mut().voidable_checks.push(voidable_check);
    }

    pub fn add_reachable_dep(&mut self, file_key: FileKey) {
        self.inner_mut().reachable_deps.insert(file_key);
    }

    pub fn add_refined_location(&mut self, read_loc: ALoc, refining_locs: FlowOrdSet<ALoc>) {
        self.inner_mut()
            .refined_locations
            .insert(read_loc, refining_locs);
    }

    pub fn add_aggressively_invalidated_location(
        &mut self,
        loc: ALoc,
        info: RefinementInvalidation,
    ) {
        self.inner_mut()
            .aggressively_invalidated_locations
            .insert(loc, info);
    }

    pub fn add_switch_to_match_eligible_location(&mut self, loc: ALoc) {
        self.inner_mut()
            .switch_to_match_eligible_locations
            .insert(loc);
    }

    /// Records a call whose finalized callee is a single assertion function.
    pub fn add_assertion_call_candidate(&mut self, callee_loc: ALoc) {
        self.inner_mut()
            .assertion_call_candidates
            .insert(callee_loc);
    }

    /// Whether call checking recorded an assertion function at this callee.
    pub fn is_assertion_call_candidate(&self, callee_loc: &ALoc) -> bool {
        self.inner().assertion_call_candidates.contains(callee_loc)
    }

    pub fn add_missing_local_annot_lower_bound(&mut self, loc: ALoc, t: Type) {
        self.ccx_mut()
            .missing_local_annot_lower_bounds
            .entry(ALocFuzzy(loc))
            .or_insert_with(Vec::new)
            .push(t);
    }

    pub fn add_inferred_component_return(&mut self, loc: ALoc, t: Type) {
        let aloc_fuzzy = ALocFuzzy(loc);
        let return_map = &mut self.ccx_mut().inferred_component_return;
        match return_map.get_mut(&aloc_fuzzy) {
            None => {
                return_map.insert(aloc_fuzzy, Vec1::new(t));
            }
            Some(bounds) => {
                bounds.push(t);
            }
        }
    }

    pub fn set_evaluated(&mut self, evaluated: type_::eval::Map<Type>) {
        self.ccx_mut().sig_cx.evaluated = evaluated;
    }

    pub fn set_exists_checks(&mut self, exists_checks: ALocMap<BTreeSet<Type>>) {
        self.ccx_mut().exists_checks = exists_checks;
    }

    pub fn set_signature_help_callee(&mut self, loc: ALoc, t: Type) {
        self.ccx_mut().signature_help_callee.insert(loc, t);
    }

    pub fn get_signature_help_callee(&self, loc: &ALoc) -> Option<Type> {
        self.ccx().signature_help_callee.get(loc).duped()
    }

    pub fn set_ctor_callee(&mut self, loc: ALoc, t: Type) {
        self.ccx_mut().ctor_callee.insert(loc, t);
    }

    pub fn get_ctor_callee(&self, loc: &ALoc) -> Option<Type> {
        self.ccx().ctor_callee.get(loc).duped()
    }

    /// Records how a call instantiated its polymorphic callee, keyed by the
    /// identifier that names the callee.
    pub fn set_callee_instantiation(&mut self, loc: ALoc, inst: type_::CalleeInstantiation) {
        self.ccx_mut().callee_instantiations.insert(loc, inst);
    }

    pub fn get_callee_instantiation(&self, loc: &ALoc) -> Option<type_::CalleeInstantiation> {
        self.ccx().callee_instantiations.get(loc).duped()
    }

    pub fn checked_literal_tvar(&self, t: &Type) -> Option<Type> {
        self.ccx().checked_literal_tvar_cache.get(t).duped()
    }

    pub fn record_checked_literal_tvar(&mut self, t: Type, tvar: Type, id: u32) {
        let ccx = self.ccx_mut();
        ccx.checked_literal_tvars.insert(id);
        ccx.checked_literal_tvar_cache.insert(t, tvar);
    }

    pub fn is_checked_literal_tvar(&self, id: u32) -> bool {
        self.ccx().checked_literal_tvars.contains(&id)
    }

    pub fn intern_checked_property_map(
        &mut self,
        source_id: type_::properties::Id,
        props: type_::properties::PropertiesMap,
    ) -> type_::properties::Id {
        let key = (source_id, props);
        if let Some(id) = self.ccx().checked_props_cache.get(&key) {
            return id.dupe();
        }
        let id = self.generate_property_map(key.1.dupe());
        self.ccx_mut().checked_props_cache.insert(key, id.dupe());
        id
    }

    pub fn record_fun_proto_method_lookup(&mut self, loc: ALoc) {
        self.ccx_mut().fun_proto_method_lookups.insert(loc);
    }

    pub fn is_fun_proto_method_lookup(&self, loc: &ALoc) -> bool {
        self.ccx().fun_proto_method_lookups.contains(loc)
    }

    pub fn set_enclosing_context_for_call(&mut self, loc: ALoc, t: EnclosingContext) {
        self.ccx_mut().enclosing_context_for_call.insert(loc, t);
    }

    pub fn get_enclosing_context_for_call(&self, loc: &ALoc) -> Option<EnclosingContext> {
        // Calls are recorded at concrete locations, so a keyed one, such as that of a conditional
        // type from a signature, is not a call.
        if loc.is_keyed() {
            return None;
        }
        self.ccx().enclosing_context_for_call.get(loc).cloned()
    }

    pub fn set_union_opt(&mut self, loc: ALoc, t: Type) {
        self.ccx_mut().union_opt.insert(loc, t);
    }

    pub fn iter_union_opt<F>(&mut self, f: F)
    where
        F: FnMut(&mut Self, &ALoc, &Type),
    {
        let mut f = f;
        for (loc, t) in self.ccx().union_opt.clone().iter() {
            f(self, loc, t);
        }
    }

    pub fn add_exists_check(&mut self, loc: ALoc, t: Type) {
        let checks = &mut self.ccx_mut().exists_checks;
        match checks.get_mut(&loc) {
            Some(tset) => {
                tset.insert(t);
            }
            None => {
                let mut tset = BTreeSet::default();
                tset.insert(t);
                checks.insert(loc, tset);
            }
        }
    }

    pub fn set_exists_excuses(&mut self, exists_excuses: ALocMap<ExistsCheck>) {
        self.ccx_mut().exists_excuses = exists_excuses;
    }
}

pub struct CacheSnapshot {
    constraint_cache_level_count: usize,
    // subst_cache, id_cache, fix_cache, this_specialize_cache,
    // narrowing_cache, const_fold_cache use MultiLevelMap — their state is tracked internally
    // via push_level/pop_level, not stored here.
    snapshot_spread_cache: SpreadCache,
    snapshot_evaluated: type_::eval::Map<Type>,
}

impl<'a> Context<'a> {
    pub fn take_cache_snapshot(&mut self) -> CacheSnapshot {
        let ccx = self.ccx_mut();
        ccx.subst_cache.push_level();
        ccx.id_cache.push_level();
        ccx.fix_cache.push_level();
        ccx.this_specialize_cache.push_level();
        ccx.narrowing_cache.push_level();
        ccx.const_fold_cache.push_level();
        let constraint_cache_level_count = ccx.constraint_cache.level_count();
        ccx.constraint_cache.push_level();
        CacheSnapshot {
            constraint_cache_level_count,
            snapshot_spread_cache: ccx.spread_cache.dupe(),
            snapshot_evaluated: ccx.sig_cx.evaluated.dupe(),
        }
    }

    pub fn restore_cache_snapshot(&mut self, snapshot: CacheSnapshot) {
        let CacheSnapshot {
            constraint_cache_level_count,
            snapshot_spread_cache,
            snapshot_evaluated,
        } = snapshot;
        let ccx = self.ccx_mut();
        ccx.constraint_cache
            .truncate_to(constraint_cache_level_count);
        ccx.subst_cache.pop_level();
        ccx.id_cache.pop_level();
        ccx.fix_cache.pop_level();
        ccx.this_specialize_cache.pop_level();
        ccx.narrowing_cache.pop_level();
        ccx.const_fold_cache.pop_level();
        ccx.spread_cache = snapshot_spread_cache;
        self.set_evaluated(snapshot_evaluated);
    }

    pub fn run_and_rolled_back_cache<F, R>(&mut self, f: F) -> R
    where
        F: FnOnce(&mut Self) -> R,
    {
        let cache_snapshot = self.take_cache_snapshot();
        let result = f(self);
        self.restore_cache_snapshot(cache_snapshot);
        result
    }

    pub fn run_in_synthesis_mode<F, R>(
        &mut self,
        reset_forcing_state: bool,
        target_loc: Option<ALoc>,
        f: F,
    ) -> (bool, R)
    where
        F: FnOnce(&mut Self) -> R,
    {
        let old_typing_mode = self.inner().typing_mode.dupe();
        let old_synthesis_produced_uncacheable_result =
            self.ccx().synthesis_produced_uncacheable_result;
        let old_delayed_forcing_tvars = self.ccx().delayed_forcing_tvars.dupe();
        let old_post_component_tvar_forcing_states =
            self.ccx().post_component_tvar_forcing_states.dupe();
        self.ccx_mut().synthesis_produced_uncacheable_result = false;
        self.inner_mut().typing_mode = TypingMode::SynthesisMode { target_loc };
        let cache_snapshot = self.take_cache_snapshot();
        // The cache snapshot leaves out the decompositions hint evaluation keeps for later hints,
        // and the expressions env resolution keeps for checking. Those computed while synthesizing
        // can depend on placeholders, or miss their hints, so they are dropped too.
        self.inner_mut().hint_eval_cache.push_level();
        self.node_cache_mut().push_level();

        let result = f(self);

        let synthesis_produced_uncacheable_result =
            self.ccx().synthesis_produced_uncacheable_result;

        self.restore_cache_snapshot(cache_snapshot);
        self.inner_mut().hint_eval_cache.pop_level();
        self.node_cache_mut().pop_level();
        self.inner_mut().typing_mode = old_typing_mode;
        self.ccx_mut().synthesis_produced_uncacheable_result =
            old_synthesis_produced_uncacheable_result;
        if reset_forcing_state {
            let ccx = self.ccx_mut();
            ccx.delayed_forcing_tvars = old_delayed_forcing_tvars;
            ccx.post_component_tvar_forcing_states = old_post_component_tvar_forcing_states;
        }

        (synthesis_produced_uncacheable_result, result)
    }

    pub fn run_in_synthesis_mode_with_errors<F, R>(
        &mut self,
        target_loc: Option<ALoc>,
        f: F,
    ) -> (bool, (R, ErrorSet))
    where
        F: FnOnce(&mut Self) -> R,
    {
        // Since this mode resets errors, we make sure to reset_forcing_state so that
        // we don't raise errors in a post-inference pass.
        self.run_in_synthesis_mode(true, target_loc, |cx| {
            let original_errors = cx.ccx().errors.dupe();
            cx.reset_errors(ErrorSet::new());
            let t = f(cx);
            let new_errors = cx.ccx().errors.dupe();
            cx.reset_errors(original_errors);
            (t, new_errors)
        })
    }

    /// Run a signature tvar's thunk as a normal check. The `flow_js` half of
    /// this — dropping the enclosing speculation and type-application
    /// expansion — is `FlowJsEnv::signature_tvar_env`.
    pub fn run_in_signature_tvar_env<F, R>(&mut self, f: F) -> R
    where
        F: FnOnce(&mut Self) -> R,
    {
        let saved_typing_mode = self.inner().typing_mode.dupe();
        self.inner_mut().typing_mode = TypingMode::CheckingMode;

        let result = f(self);

        self.inner_mut().typing_mode = saved_typing_mode;

        result
    }

    /// Hint evaluation is an independent unit of type evaluation, so it runs
    /// with the caches rolled back afterwards. Its `flow_js` half — dropping
    /// the enclosing speculation and expansion — is
    /// `FlowJsEnv::signature_tvar_env` applied at the call site.
    pub fn run_in_hint_eval_mode<F, R>(&mut self, f: F) -> R
    where
        F: FnOnce(&mut Self) -> R,
    {
        let old_typing_mode = self.inner().typing_mode.dupe();
        self.inner_mut().typing_mode = TypingMode::HintEvaluationMode;
        let cache_snapshot = self.take_cache_snapshot();

        let result = f(self);

        self.restore_cache_snapshot(cache_snapshot);
        self.inner_mut().typing_mode = old_typing_mode;

        result
    }

    pub fn test_prop_hit(&mut self, id: i32) {
        self.ccx_mut()
            .test_prop_hits_and_misses
            .insert(id, TestPropHitOrMiss::Hit);
    }

    pub fn test_prop_miss(
        &mut self,
        id: i32,
        name: Option<Name>,
        prop_reason_and_object: (Reason, Type),
        use_op: UseOp,
        suggestion: Option<FlowSmolStr>,
    ) {
        if !self.ccx().test_prop_hits_and_misses.contains_key(&id) {
            self.ccx_mut().test_prop_hits_and_misses.insert(
                id,
                TestPropHitOrMiss::Miss {
                    name,
                    prop_reason_and_object,
                    use_op,
                    suggestion,
                },
            );
        }
    }

    pub fn test_prop_get_never_hit(
        &self,
    ) -> Vec<(Option<Name>, (Reason, Type), UseOp, Option<FlowSmolStr>)> {
        self.ccx()
            .test_prop_hits_and_misses
            .values()
            .filter_map(|hit_or_miss| match hit_or_miss {
                TestPropHitOrMiss::Hit => None,
                TestPropHitOrMiss::Miss {
                    name,
                    prop_reason_and_object,
                    use_op,
                    suggestion,
                } => Some((
                    name.dupe(),
                    prop_reason_and_object.dupe(),
                    use_op.dupe(),
                    suggestion.dupe(),
                )),
            })
            .collect()
    }

    pub fn add_condition(
        &mut self,
        e: flow_parser::ast::expression::Expression<ALoc, (ALoc, Type)>,
        nullish_test: bool,
    ) {
        self.ccx_mut().conditions.push((e, nullish_test));
    }

    pub fn get_all_conditions(
        &self,
    ) -> FlowVector<(
        flow_parser::ast::expression::Expression<ALoc, (ALoc, Type)>,
        bool,
    )> {
        self.ccx().conditions.dupe()
    }

    pub fn add_strict_comparison(
        &mut self,
        comp: (
            ALoc,
            (
                flow_parser::ast::expression::Expression<ALoc, (ALoc, Type)>,
                flow_parser::ast::expression::Expression<ALoc, (ALoc, Type)>,
            ),
        ),
    ) {
        self.ccx_mut().strict_comparisons.push(comp);
    }

    pub fn get_all_strict_comparisons(
        &self,
    ) -> FlowVector<(
        ALoc,
        (
            flow_parser::ast::expression::Expression<ALoc, (ALoc, Type)>,
            flow_parser::ast::expression::Expression<ALoc, (ALoc, Type)>,
        ),
    )> {
        self.ccx().strict_comparisons.dupe()
    }

    pub fn mark_optional_chain(
        &mut self,
        loc: ALoc,
        lhs_expression: ExpressionReferenceData<ALoc>,
        useful: bool,
    ) {
        self.ccx_mut()
            .optional_chains_useful
            .entry(loc)
            .and_modify(|(_, u)| {
                *u = *u || useful;
            })
            .or_insert((lhs_expression, useful));
    }

    pub fn unnecessary_optional_chains(&self) -> Vec<(ALoc, ExpressionReferenceData<ALoc>)> {
        let mut result = Vec::new();
        for (loc, (lhs_expression, useful)) in self.ccx().optional_chains_useful.iter() {
            if !useful {
                result.push((loc.dupe(), lhs_expression.dupe()));
            }
        }
        result
    }

    pub fn mark_maybe_unused_promise(&mut self, loc: ALoc, t: Type, async_: bool) {
        self.ccx_mut().maybe_unused_promises.push((loc, t, async_));
    }

    pub fn maybe_unused_promises(&self) -> FlowVector<(ALoc, Type, bool)> {
        self.ccx().maybe_unused_promises.dupe()
    }

    pub fn add_hint_eval_cache_entry(
        &mut self,
        id: i32,
        instantiation: type_::HintInstantiation,
        result: Option<Type>,
    ) {
        self.inner_mut()
            .hint_eval_cache
            .insert((id, instantiation), result);
    }

    pub fn literal_cache_mut(&mut self) -> &mut LiteralCache {
        &mut self.inner_mut().literal_cache
    }

    pub fn type_app_expansions_mut(&mut self) -> &mut TypeAppExpansions {
        &mut self.inner_mut().type_app_expansions
    }

    pub fn type_app_joined_bodies_mut(&mut self) -> &mut TypeAppJoinedBodies {
        &mut self.inner_mut().type_app_joined_bodies
    }

    pub fn ts_alias_noncovariant_type_params_mut(&mut self) -> &mut TsAliasNoncovariantTypeParams {
        &mut self.inner_mut().ts_alias_noncovariant_type_params
    }

    // utils

    pub fn iter_props<F>(&mut self, id: type_::properties::Id, f: F)
    where
        F: Fn(&flow_common::reason::Name, &type_::Property),
    {
        self.find_props(id).iter().for_each(|(k, v)| f(k, v))
    }

    pub fn try_iter_props<F, E>(&mut self, id: type_::properties::Id, mut f: F) -> Result<(), E>
    where
        F: FnMut(&mut Self, &flow_common::reason::Name, &type_::Property) -> Result<(), E>,
    {
        for (k, v) in self.find_props(id).iter() {
            f(self, k, v)?;
        }
        Ok(())
    }

    pub fn fold_props<F, A>(&mut self, id: type_::properties::Id, f: F, init: A) -> A
    where
        F: Fn(&flow_common::reason::Name, &type_::Property, A) -> A,
    {
        self.find_props(id)
            .iter()
            .fold(init, |acc, (k, v)| f(k, v, acc))
    }

    pub fn has_prop(&self, id: type_::properties::Id, x: &flow_common::reason::Name) -> bool {
        match self.find_in_arena(|ccx| ccx.has_prop(&id, x)) {
            Some(Ok(has_prop)) => has_prop,
            Some(Err(source)) => self.has_prop(source, x),
            None => self
                .store
                .upstream
                .as_ref()
                .and_then(|upstream| upstream.has_prop(&id, x))
                .unwrap_or_else(|| panic!("{:?}", PropsNotFound(id))),
        }
    }

    pub fn get_prop(
        &mut self,
        id: type_::properties::Id,
        x: &flow_common::reason::Name,
    ) -> Option<type_::Property> {
        match self.find_in_arena(|ccx| ccx.prop(&id, x)) {
            Some(Ok(prop)) => prop,
            Some(Err(owner)) if owner == self.id => {
                let lazy = self.ccx().lazy_property_maps.get(&id)?;
                let (source, subst) = (lazy.source.dupe(), lazy.subst.dupe());
                let prop = self.get_prop(source, x)?;
                let prop = subst(self, &prop);
                if let Some(lazy) = self.ccx_mut().lazy_property_maps.get_mut(&id) {
                    lazy.substituted.insert(x.dupe(), prop.dupe());
                }
                Some(prop)
            }
            Some(Err(owner)) => self.switch_to(owner).get_prop(id, x),
            None => self
                .ask_upstream(|upstream, errors| upstream.prop(&id, x, errors))
                .unwrap_or_else(|| panic!("{:?}", PropsNotFound(id))),
        }
    }

    // constructors

    pub fn make_aloc_id(&self, aloc: &ALoc) -> ALocId {
        let table = self.inner().aloc_table.dupe();
        ALocId::of_aloc(aloc, move || LazyCell::force(&*table).dupe())
    }

    pub fn make_generic_id(&self, name: SubstName, loc: &ALoc, recursive: bool) -> GenericId {
        GenericId::make_bound_id(self.make_aloc_id(loc), name, recursive)
    }

    pub fn generate_property_map(
        &mut self,
        pmap: type_::properties::PropertiesMap,
    ) -> type_::properties::Id {
        let id = type_::properties::Id::generate_id();
        self.add_property_map(id.dupe(), pmap);
        id
    }

    pub fn make_source_property_map(
        &mut self,
        pmap: type_::properties::PropertiesMap,
        type_sig: bool,
        aloc: &ALoc,
    ) -> type_::properties::Id {
        // To prevent cases where we might compare a concrete and an abstract
        // aloc (like in a cycle) we abstractify all incoming alocs before adding
        // them to the map. The only exception is for library files, which have only
        // concrete definitions and by definition cannot appear in cycles.
        let aloc_id = self.make_aloc_id(aloc);
        let id = type_::properties::Id::of_aloc_id(type_sig, aloc_id);
        self.add_property_map(id.dupe(), pmap);
        id
    }

    pub fn make_call_prop(&mut self, t: Type) -> i32 {
        let id = flow_common::reason::mk_id() as i32;
        self.add_call_prop(id, t);
        id
    }

    pub fn make_export_map(&mut self, tmap: type_::exports::T) -> type_::exports::Id {
        let id = type_::exports::Id::mk_id();
        self.add_export_map(id.dupe(), tmap);
        id
    }

    pub fn make_source_poly_id(&self, type_sig: bool, aloc: &ALoc) -> type_::poly::Id {
        let aloc_id = self.make_aloc_id(aloc);
        type_::poly::Id::of_aloc_id(type_sig, aloc_id)
    }

    /// The constraints of a type variable of this arena.
    #[inline]
    fn find_constraints(&self, id: i32) -> Option<&type_::constraint::Constraints<Cx>> {
        self.find_in_arena(|ccx| ccx.sig_cx.graph.get(id))
    }

    fn tvar_not_found(&self, id: i32) -> ! {
        panic!("TvarNotFound({}) in file {:?}", id, self.file())
    }

    pub fn set_constraints(&mut self, id: i32, constraints: type_::constraint::Constraints<Cx>) {
        let file = self.file().dupe();
        let slot = self
            .graph_mut()
            .get_mut(id)
            .unwrap_or_else(|| panic!("set_constraints: TvarNotFound({}) in file {:?}", id, file));
        *slot = constraints;
    }

    pub fn is_validated_cyclic_tvar(&self, id: i32) -> bool {
        self.find_in_arena(|ccx| ccx.validated_cyclic_tvars.contains(&id).then_some(()))
            .is_some()
            || self
                .store
                .upstream
                .as_ref()
                .is_some_and(|upstream| upstream.is_validated_cyclic_tvar(id))
    }

    pub fn mark_validated_cyclic_tvar(&mut self, id: i32) {
        self.ccx_mut().validated_cyclic_tvars.insert(id);
    }

    /// Register a named lookup for the duration of the signature merge of the module `provider`.
    pub fn with_ts_exports<R>(
        &mut self,
        provider: FileKey,
        lookup: TsExportLookup,
        f: impl FnOnce(&mut Self) -> R,
    ) -> R {
        self.active_ts_exports
            .insert(provider.dupe(), (self.id(), lookup));
        let result = f(self);
        self.active_ts_exports.remove(&provider);
        result
    }

    /// Resolving the provider's full module thunk here would recurse into its own merge.
    pub fn active_ts_exports(&self, file: &FileKey) -> Option<(ContextId, TsExportLookup)> {
        self.active_ts_exports.get(file).duped()
    }

    /// Cache the diagnostic with the signature, not with the first importer to force it.
    /// The latter might be checking an unrelated file or probing with errors suppressed.
    pub fn record_ts_export_cycle(&mut self, loc: ALoc) {
        if let Some(file) = loc.source() {
            self.ccx_mut()
                .ts_export_cycles
                .entry(file.dupe())
                .or_default()
                .push(loc);
        }
    }

    /// A circular re-export is an error in the provider that declares it.
    pub fn report_ts_export_cycles(&mut self) {
        if let Some(locs) = self
            .store
            .upstream
            .as_ref()
            .and_then(|upstream| upstream.ts_export_cycles(self.file()))
        {
            for loc in locs {
                self.add_error(error_of_msg(
                    self.file().dupe(),
                    ErrorMessage::ETrivialRecursiveDefinition(loc),
                ));
            }
        }
    }

    pub fn is_validating_post_force_tvar(&self, id: i32) -> bool {
        self.validating_post_force_tvars.contains(&id)
    }

    pub fn with_validating_post_force_tvar<R>(
        &mut self,
        id: i32,
        f: impl FnOnce(&mut Self) -> R,
    ) -> R {
        let inserted = self.validating_post_force_tvars.insert(id);
        let result = f(self);
        if inserted {
            self.validating_post_force_tvars.remove(&id);
        }
        result
    }

    pub fn on_cyclic_tvar_error(&mut self, reason: Reason) -> Type {
        let msg = ErrorMessage::ETrivialRecursiveDefinition(reason.loc().dupe());
        let file = reason.loc().source().unwrap_or_else(|| self.file()).dupe();
        let error = error_of_msg(file, msg);
        if self.is_verbose() {
            eprintln!("\nCyclic type: {:?}", reason);
        }
        self.add_annot_error(error);
        any_t::error(reason)
    }

    fn force_fully_resolved_tvar(&mut self, s: &ForcingState<Cx>) -> Type {
        if let Some(t) = s.forced() {
            return t;
        }
        let len = self.ccx().active_tvar_forcing_states.len();
        self.ccx_mut().active_tvar_forcing_states.push(s.clone());
        let t = s.force(
            self,
            |cx, reason| cx.on_cyclic_tvar_error(reason.dupe()),
            |reason| type_::any_t::error(reason.dupe()),
        );
        self.ccx_mut().active_tvar_forcing_states.truncate(len);
        t
    }

    /// Records that `c` is being this-specialized with `this` for the continuation `k`. Returns
    /// whether it was not already under way.
    pub fn enter_this_specialization(&mut self, key: (Type, Type, type_::Cont)) -> bool {
        self.ccx_mut().active_this_specializations.insert(key)
    }

    pub fn leave_this_specialization(&mut self, key: &(Type, Type, type_::Cont)) {
        self.ccx_mut().active_this_specializations.remove(key);
    }

    fn try_force_fully_resolved_tvar(&mut self, s: &ForcingState<Cx>) -> Result<Type, JobError> {
        if s.forced().is_some() {
            return s.try_force(self, |cx, reason| cx.on_cyclic_tvar_error(reason.dupe()));
        }
        let len = self.ccx().active_tvar_forcing_states.len();
        self.ccx_mut().active_tvar_forcing_states.push(s.clone());
        let t = s.try_force(self, |cx, reason| cx.on_cyclic_tvar_error(reason.dupe()));
        self.ccx_mut().active_tvar_forcing_states.truncate(len);
        t
    }

    /// Whether the type variable `id` is fully resolved: its type, which may still have to be
    /// forced, has no placeholders.
    pub fn is_fully_resolved_tvar(&self, id: i32) -> bool {
        self.find_constraints(id)
            .map(is_fully_resolved)
            .or_else(|| self.store.upstream.as_ref()?.is_fully_resolved_tvar(id))
            .unwrap_or_else(|| self.tvar_not_found(id))
    }

    /// The type of the type variable `id`, unless it has yet to be forced.
    pub fn resolved_tvar_without_forcing(&self, id: i32) -> Option<Type> {
        self.find_constraints(id)
            .map(resolved_without_forcing)
            .or_else(|| {
                self.store
                    .upstream
                    .as_ref()?
                    .resolved_tvar_without_forcing(id)
            })
            .unwrap_or_else(|| self.tvar_not_found(id))
    }

    /// Whether forcing the type variable `id` turned out to depend on its own type.
    pub fn is_cyclic_tvar(&self, id: i32) -> bool {
        self.find_constraints(id)
            .map(is_cyclic)
            .or_else(|| self.store.upstream.as_ref()?.is_cyclic_tvar(id))
            .unwrap_or_else(|| self.tvar_not_found(id))
    }

    /// Resolves the fully resolved type variable `id`, whose type depends on itself, to an error.
    /// It is one of this arena, which is where it is being validated.
    pub fn force_cyclic_tvar_error(&mut self, id: i32) {
        if let Some(type_::constraint::Constraints::FullyResolved(s)) = self.find_constraints(id) {
            let s = s.clone();
            s.force_cyclic_error(self, |cx, r| cx.on_cyclic_tvar_error(r.dupe()));
        }
    }

    pub fn resolve_tvar(&mut self, id: i32) -> Type {
        match self.find_constraints(id) {
            Some(type_::constraint::Constraints::Resolved(t)) => t.dupe(),
            Some(type_::constraint::Constraints::FullyResolved(s)) => {
                if let Some(t) = s.forced() {
                    return t;
                }
                let s = s.clone();
                self.force_fully_resolved_tvar(&s)
            }
            None => self
                .ask_upstream(|upstream, errors| upstream.resolve_tvar(id, errors))
                .unwrap_or_else(|| self.tvar_not_found(id)),
        }
    }

    pub fn try_resolve_tvar(&mut self, id: i32) -> Result<Type, JobError> {
        match self.find_constraints(id) {
            Some(type_::constraint::Constraints::Resolved(t)) => Ok(t.dupe()),
            Some(type_::constraint::Constraints::FullyResolved(s)) => {
                let s = s.clone();
                self.try_force_fully_resolved_tvar(&s)
            }
            None => self
                .ask_upstream(|upstream, errors| upstream.try_resolve_tvar(id, errors))
                .unwrap_or_else(|| self.tvar_not_found(id)),
        }
    }

    pub fn find_resolved_with<C, E>(
        mut cx: C,
        t_in: &Type,
        mut step_open: impl FnMut(&mut C, &type_::Tvar) -> Result<Option<Type>, E>,
    ) -> Result<FindResolved, E> {
        struct TvarCycleGuard {
            inline: [i32; 8],
            len: usize,
            overflow: Option<IntHashSet<i32>>,
        }

        impl TvarCycleGuard {
            #[inline]
            fn with_first(id: i32) -> Self {
                let mut inline = [0i32; 8];
                inline[0] = id;
                Self {
                    inline,
                    len: 1,
                    overflow: None,
                }
            }

            #[inline]
            fn insert(&mut self, id: i32) -> bool {
                if let Some(set) = &mut self.overflow {
                    set.insert(id)
                } else if self.inline[..self.len].contains(&id) {
                    false
                } else if self.len < self.inline.len() {
                    self.inline[self.len] = id;
                    self.len += 1;
                    true
                } else {
                    let mut set: IntHashSet<i32> = self.inline.into_iter().collect();
                    set.insert(id);
                    self.overflow = Some(set);
                    true
                }
            }
        }

        let (mut cur, mut seen) = match &**t_in {
            TypeInner::OpenT(tvar) => match step_open(&mut cx, tvar)? {
                Some(next) => match &*next {
                    TypeInner::OpenT(_) => (next, TvarCycleGuard::with_first(tvar.id() as i32)),
                    _ => return Ok(FindResolved::Type(next)),
                },
                None => return Ok(FindResolved::Stopped(t_in.dupe())),
            },
            _ => return Ok(FindResolved::Type(t_in.dupe())),
        };

        loop {
            match &*cur {
                TypeInner::OpenT(tvar) => {
                    if !seen.insert(tvar.id() as i32) {
                        return Ok(FindResolved::Cycle(cur));
                    }
                    match step_open(&mut cx, tvar)? {
                        Some(next) => cur = next,
                        None => return Ok(FindResolved::Stopped(cur)),
                    }
                }
                _ => return Ok(FindResolved::Type(cur)),
            }
        }
    }

    pub fn find_resolved_result(&mut self, t_in: &Type) -> FindResolved {
        let Ok(res) = Self::find_resolved_with(self, t_in, |cx, tvar| {
            Ok::<_, std::convert::Infallible>(Some(cx.resolve_tvar(tvar.id() as i32)))
        });
        res
    }

    pub fn find_resolved(&mut self, t_in: &Type) -> Type {
        self.find_resolved_result(t_in).into_type()
    }

    pub fn find_resolved_non_implicit(&mut self, t_in: &Type) -> FindResolved {
        let Ok(res) = Self::find_resolved_with(self, t_in, |cx, tvar| {
            Ok::<_, std::convert::Infallible>(
                tvar.implicit_type_param()
                    .is_none()
                    .then(|| cx.resolve_tvar(tvar.id() as i32)),
            )
        });
        res
    }

    pub fn find_resolved_without_forcing(&self, t_in: &Type) -> FindResolved {
        let Ok(res) = Self::find_resolved_with(self, t_in, |cx, tvar| {
            Ok::<_, std::convert::Infallible>(cx.resolved_tvar_without_forcing(tvar.id() as i32))
        });
        res
    }

    pub fn try_find_resolved(&mut self, t_in: &Type) -> Result<FindResolved, JobError> {
        Self::find_resolved_with(self, t_in, |cx, tvar| {
            cx.try_resolve_tvar(tvar.id() as i32).map(Some)
        })
    }

    pub fn constraint_cache(&self) -> &type_::FlowSet {
        &self.ccx().constraint_cache
    }

    pub fn constraint_cache_mut(&mut self) -> &mut type_::FlowSet {
        &mut self.ccx_mut().constraint_cache
    }

    pub fn subst_cache(&self) -> &type_::SubstCacheMap<Type> {
        &self.ccx().subst_cache
    }

    pub fn subst_cache_mut(&mut self) -> &mut type_::SubstCacheMap<Type> {
        &mut self.ccx_mut().subst_cache
    }

    pub fn id_cache(&self) -> &IdCacheMap {
        &self.ccx().id_cache
    }

    pub fn id_cache_mut(&mut self) -> &mut IdCacheMap {
        &mut self.ccx_mut().id_cache
    }

    pub fn fix_cache(&self) -> &FixCacheMap {
        &self.ccx().fix_cache
    }

    pub fn fix_cache_mut(&mut self) -> &mut FixCacheMap {
        &mut self.ccx_mut().fix_cache
    }

    pub fn this_specialize_cache(&self) -> &ThisSpecializeCacheMap {
        &self.ccx().this_specialize_cache
    }

    pub fn this_specialize_cache_mut(&mut self) -> &mut ThisSpecializeCacheMap {
        &mut self.ccx_mut().this_specialize_cache
    }

    pub fn narrowing_cache(&self) -> &NarrowingCacheMap {
        &self.ccx().narrowing_cache
    }

    pub fn narrowing_cache_mut(&mut self) -> &mut NarrowingCacheMap {
        &mut self.ccx_mut().narrowing_cache
    }

    pub fn stuck_bound_flows(&self) -> &[(Rc<type_::NominalType>, Narrowing)] {
        &self.ccx().stuck_bound_flows
    }

    pub fn stuck_bound_flows_mut(&mut self) -> &mut Vec<(Rc<type_::NominalType>, Narrowing)> {
        &mut self.ccx_mut().stuck_bound_flows
    }

    pub fn running_bound_flows(&self) -> &HashMap<type_::eval::Id, usize> {
        &self.ccx().running_bound_flows
    }

    pub fn running_bound_flows_mut(&mut self) -> &mut HashMap<type_::eval::Id, usize> {
        &mut self.ccx_mut().running_bound_flows
    }

    pub fn key_set_flows_mut(
        &mut self,
    ) -> &mut HashMap<Type, Vec<Rc<type_::concretize_seen::ConcretizeSeen>>> {
        &mut self.ccx_mut().key_set_flows
    }

    pub fn optimized_unions(&self) -> &OptimizedUnions {
        &self.ccx().optimized_unions
    }

    pub fn optimized_unions_mut(&mut self) -> &mut OptimizedUnions {
        &mut self.ccx_mut().optimized_unions
    }

    pub fn spread_cache(&self) -> &SpreadCache {
        &self.ccx().spread_cache
    }

    pub fn spread_cache_mut(&mut self) -> &mut SpreadCache {
        &mut self.ccx_mut().spread_cache
    }

    pub fn const_fold_cache(&self) -> &ConstFoldMap {
        &self.ccx().const_fold_cache
    }

    pub fn const_fold_cache_mut(&mut self) -> &mut ConstFoldMap {
        &mut self.ccx_mut().const_fold_cache
    }

    pub fn exhaustive_check(&self, loc: &ALoc) -> Option<(Vec<ALoc>, bool)> {
        self.ccx().exhaustive_checks.get(loc).cloned()
    }

    /// A specialized callee recorded by the checker, which never runs inside a
    /// speculative branch (see `FlowJsEnv`), so it starts with no speculation
    /// state of its own.
    pub fn new_specialized_callee(&self) -> type_::SpecializedCallee {
        type_::SpecializedCallee {
            init_speculation_state: None,
            finalized: std::rc::Rc::new(std::cell::RefCell::new(std::collections::VecDeque::new())),
            speculative_candidates: std::rc::Rc::new(std::cell::RefCell::new(
                std::collections::VecDeque::new(),
            )),
            sig_help: std::rc::Rc::new(std::cell::RefCell::new(std::collections::VecDeque::new())),
            instantiation: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use flow_aloc::ALocTable;
    use flow_common::reason::locationless_reason;
    use flow_parser::loc::LOC_NONE;
    use flow_typing_type::type_::constraint::Constraints;

    use super::*;

    fn add_context(arena: &mut ContextArena, path: &str) -> ContextId {
        let file = FileKey::source_file_of_absolute(path);
        let aloc_table: LazyALocTable = Rc::new(LazyCell::new(Box::new({
            let file = file.dupe();
            move || Rc::new(ALocTable::empty(file))
        })));
        let ccx = arena.add_component();
        arena.add_context(
            ccx,
            Metadata::default(),
            file,
            Arc::default(),
            aloc_table,
            Rc::new(|_: &mut Context<'_>, _: &FlowImportSpecifier| ResolvedRequire::MissingModule),
            CheckBudget::new(None),
        )
    }

    /// Adds a type variable whose type depends on itself.
    fn add_cyclic_tvar(cx: &mut Context<'_>) -> i32 {
        let id = flow_common::reason::mk_id() as i32;
        let file = cx.file().dupe();
        let reason = flow_common::reason::mk_reason(
            None,
            ALoc::of_loc(Loc {
                source: Some(file),
                ..LOC_NONE
            }),
        );
        let state =
            ForcingState::of_lazy_t(reason, move |cx: &mut Context<'_>| cx.resolve_tvar(id));
        cx.add_tvar(id, Constraints::FullyResolved(state));
        id
    }

    #[test]
    fn direct_recursive_forcing_still_reports_a_cycle() {
        let mut arena = ContextArena::new();
        let cx_id = add_context(&mut arena, "/forcing_test.js");
        let mut cx = Context::new(ContextStore::new(&mut arena, None), cx_id);
        let id = add_cyclic_tvar(&mut cx);
        cx.resolve_tvar(id);
        assert!(cx.is_cyclic_tvar(id));
        assert_eq!(cx.errors().len(), 1);
    }

    #[test]
    fn a_context_switches_to_the_contexts_of_its_arena() {
        let mut arena = ContextArena::new();
        let first = add_context(&mut arena, "/first.js");
        let second = add_context(&mut arena, "/second.js");
        let mut cx = Context::new(ContextStore::new(&mut arena, None), first);
        assert_eq!(cx.switch_to(second).file().as_str(), "/second.js");
        assert_eq!(cx.id(), first, "dropping the switch switches back");
    }

    #[test]
    fn a_dependency_reports_to_the_file_whose_check_forces_it() {
        let mut dependencies = ContextArena::new();
        let dependency = add_context(&mut dependencies, "/dependency.js");
        let tvars: Vec<i32> = {
            let mut cx = Context::new(ContextStore::new(&mut dependencies, None), dependency);
            (0..2).map(|_| add_cyclic_tvar(&mut cx)).collect()
        };
        for (file, tvar) in ["/first.js", "/second.js"].into_iter().zip(tvars) {
            let mut checked = ContextArena::new();
            let checked_id = add_context(&mut checked, file);
            let mut upstream = ContextStore::new(&mut dependencies, None);
            let mut cx = Context::new(
                ContextStore::new(&mut checked, Some(&mut upstream)),
                checked_id,
            );
            cx.set_annot_error_dst(checked_id);
            cx.resolve_tvar(tvar);
            assert_eq!(cx.errors().len(), 1);
        }
        let cx = Context::new(ContextStore::new(&mut dependencies, None), dependency);
        assert_eq!(cx.errors().len(), 0);
    }

    #[test]
    fn clearing_an_arena_invalidates_its_ids() {
        let mut arena = ContextArena::new();
        let id = add_context(&mut arena, "/a.js");
        arena.clear();
        add_context(&mut arena, "/b.js");
        assert!(!arena.has_context(id));
    }

    #[test]
    fn fallback_lazy_property_map_forces_in_owning_context() {
        let mut deps = ContextArena::new();
        let dep_id = add_context(&mut deps, "/dep.js");
        let prop_name = Name::new(FlowSmolStr::new_inline("a"));
        let nested_ids: Rc<RefCell<Vec<type_::properties::Id>>> = Rc::new(RefCell::new(Vec::new()));
        let (lazy_get, lazy_find) = {
            let mut dep_cx = Context::new(ContextStore::new(&mut deps, None), dep_id);
            let mut src_pmap = type_::properties::PropertiesMap::new();
            src_pmap.insert(
                prop_name.dupe(),
                type_::Property::new(type_::PropertyInner::Field(type_::FieldData {
                    extra_locs: None,
                    key_loc: None,
                    type_: type_::any_t::error(locationless_reason(None)),
                    polarity: flow_common::polarity::Polarity::Neutral,
                    optional: false,
                })),
            );
            let src_id = dep_cx.generate_property_map(src_pmap);
            let subst: SubstProperty = {
                let out = nested_ids.dupe();
                Rc::new(move |cx: &mut Context<'_>, prop: &type_::Property| {
                    out.borrow_mut()
                        .push(cx.generate_property_map(type_::properties::PropertiesMap::new()));
                    prop.dupe()
                })
            };
            let (lazy_get, lazy_find) = (
                type_::properties::Id::generate_id(),
                type_::properties::Id::generate_id(),
            );
            for id in [&lazy_get, &lazy_find] {
                dep_cx.add_lazy_property_map(
                    id.dupe(),
                    src_id.dupe(),
                    subst.dupe(),
                    Rc::from([]),
                    Rc::from([]),
                );
            }
            (lazy_get, lazy_find)
        };

        {
            let mut first = ContextArena::new();
            let first_id = add_context(&mut first, "/first.js");
            let mut upstream = ContextStore::new(&mut deps, None);
            let mut cx = Context::new(ContextStore::new(&mut first, Some(&mut upstream)), first_id);
            assert!(cx.lazy_property_map_parts(&lazy_get).is_some());
            assert!(cx.get_prop(lazy_get, &prop_name).is_some());
            let _ = cx.find_props(lazy_find);
        }

        let nested = nested_ids.borrow();
        assert_eq!(nested.len(), 2);
        let mut second = ContextArena::new();
        let second_id = add_context(&mut second, "/second.js");
        let mut upstream = ContextStore::new(&mut deps, None);
        let cx = Context::new(
            ContextStore::new(&mut second, Some(&mut upstream)),
            second_id,
        );
        assert!(nested.iter().all(|id| cx.has_property_map(id)));
    }
}
