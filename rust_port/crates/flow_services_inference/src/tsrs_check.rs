/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Connects Flow's `check_service` to `flow_tsrs::TsrsWorkerSession` for TypeScript files.
//!
//! Only the target file's Flow AST (already parsed by `flow_parser`) is converted directly;
//! cross-file dependencies and global libraries come strictly from Flow's `PackedTypeSig`
//! stored in `Transaction` and `MasterContext`, loaded lazily on demand and cached per worker
//! alongside Flow's `CheckCache`.

use std::collections::BTreeSet;
use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::Hash;
use std::hash::Hasher;
use std::path::Path;
use std::sync::Arc;
use std::sync::LazyLock;
use std::sync::RwLock;

use dupe::Dupe;
use flow_aloc::ALoc;
use flow_aloc::LazyALocTable;
use flow_common::files;
use flow_common::flow_import_specifier::FlowImportSpecifier;
use flow_common::options::Options;
use flow_common::options::ReactRuntime;
use flow_common::reason;
use flow_data_structure_wrapper::smol_str::FlowSmolStr;
use flow_heap::parsing_heaps::Transaction;
use flow_lint_settings::lint_settings::LintSettings;
use flow_lint_settings::severity::Severity;
use flow_parser::ast;
use flow_parser::file_key::FileKey;
use flow_parser::loc::Loc;
use flow_parser::polymorphic_ast_mapper;
use flow_tsrs::BuiltinsCache;
use flow_tsrs::ResolvedDepTarget;
use flow_tsrs::SharedBuiltinsCache;
use flow_tsrs::SharedDepSigCache;
use flow_tsrs::TsrsDepProvider;
use flow_tsrs::TsrsDiagnosticCategory;
use flow_tsrs::TsrsTargetInput;
use flow_tsrs::TsrsWorkerSession;
use flow_type_sig::packed_type_sig::Module as PackedTypeSigModule;
use flow_type_sig::signature_error::TolerableError;
use flow_typing::type_inference;
use flow_typing_context::BuiltinsGroup;
use flow_typing_context::Context;
use flow_typing_errors::error_message::ErrorMessage;
use flow_typing_errors::error_suppressions::ErrorSuppressions;
use flow_typing_errors::flow_error::ErrorSet;
use flow_typing_errors::flow_error::error_of_msg;
use flow_typing_flow_common::flow_js_utils;
use flow_typing_type::type_::Type;
use flow_typing_type::type_::any_t;
use tsrs_core::CompilerOptions;
use tsrs_core::JsxEmit;
use tsrs_core::ModuleKind;
use tsrs_core::ScriptTarget;
use tsrs_core::Tristate;

static GLOBAL_BUILTINS_CACHE: LazyLock<SharedBuiltinsCache> =
    LazyLock::new(SharedBuiltinsCache::new);

struct UntypedTastMapper;

impl polymorphic_ast_mapper::LocMapper<ALoc, ALoc, ALoc, (ALoc, Type), std::convert::Infallible>
    for UntypedTastMapper
{
    fn on_loc_annot(&mut self, loc: &ALoc) -> Result<ALoc, std::convert::Infallible> {
        Ok(loc.dupe())
    }

    fn on_type_annot(&mut self, loc: &ALoc) -> Result<(ALoc, Type), std::convert::Infallible> {
        let r = reason::mk_reason(None, loc.dupe());
        Ok((loc.dupe(), any_t::untyped(r)))
    }
}

const RESOLVE_CACHE_SHARDS: usize = 64;

type FileRequiresMap = Arc<HashMap<FlowSmolStr, Option<ResolvedDepTarget>>>;

type JsxRuntimeCacheKey = (String, Option<Vec<(usize, FlowSmolStr)>>);

/// On-demand provider backed directly by Flow's `Transaction` so `tsrs_checker` resolves module
/// specifiers and loads `PackedTypeSig::Module`s lazily without any eager transitive BFS.
struct FlowTransactionDepProvider {
    transaction: Arc<Transaction>,
    options: Arc<Options>,
    all_unordered_libs: Arc<BTreeSet<FlowSmolStr>>,
    global_libdefs: Arc<BTreeSet<FileKey>>,
    jsx_runtime_target: Option<(FileKey, String)>,
    resolved_requires_cache: Vec<RwLock<HashMap<FileKey, Option<FileRequiresMap>>>>,
    jsx_runtime_by_dir: RwLock<HashMap<JsxRuntimeCacheKey, Option<(FileKey, String)>>>,
}

impl FlowTransactionDepProvider {
    fn new(
        transaction: Arc<Transaction>,
        options: Arc<Options>,
        all_unordered_libs: Arc<BTreeSet<FlowSmolStr>>,
        global_libdefs: Arc<BTreeSet<FileKey>>,
        jsx_runtime_target: Option<(FileKey, String)>,
    ) -> Self {
        let mut resolved_requires_cache = Vec::with_capacity(RESOLVE_CACHE_SHARDS);
        for _ in 0..RESOLVE_CACHE_SHARDS {
            resolved_requires_cache.push(RwLock::new(HashMap::new()));
        }
        Self {
            transaction,
            options,
            all_unordered_libs,
            global_libdefs,
            jsx_runtime_target,
            resolved_requires_cache,
            jsx_runtime_by_dir: RwLock::new(HashMap::new()),
        }
    }

    fn is_global_lib(&self, file_key: &FileKey) -> bool {
        file_key.is_lib_file()
            || files::is_lib_file(&self.all_unordered_libs, file_key)
            || self.global_libdefs.contains(file_key)
    }

    fn resolved_requires_for(&self, from_file: &FileKey) -> Option<FileRequiresMap> {
        let mut hasher = DefaultHasher::new();
        from_file.hash(&mut hasher);
        let shard =
            &self.resolved_requires_cache[(hasher.finish() as usize) % RESOLVE_CACHE_SHARDS];
        if let Some(cached) = shard
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(from_file)
        {
            return cached.clone();
        }
        let built = self.transaction.get_typed_parse(from_file).map(|parse| {
            let requires = parse.requires();
            let resolved_data = parse.resolved_requires_unsafe();
            let resolved_modules = resolved_data.get_resolved_modules();
            let mut map = HashMap::with_capacity(requires.len());
            for (spec, rm) in requires.iter().zip(resolved_modules.iter()) {
                let FlowImportSpecifier::Userland(userland) = spec;
                let resolved = match rm.to_result() {
                    Ok(dep) => self
                        .transaction
                        .get_provider(&dep)
                        .filter(|provider| !self.is_global_lib(provider))
                        .map(|provider| {
                            let has_typed_sig =
                                self.transaction.get_typed_parse(&provider).is_some();
                            ResolvedDepTarget {
                                file_name: provider.to_absolute(),
                                file_key: provider,
                                has_typed_sig,
                            }
                        }),
                    Err(_) => None,
                };
                map.insert(userland.dupe().into_inner(), resolved);
            }
            Arc::new(map)
        });
        let mut guard = shard.write().unwrap_or_else(|e| e.into_inner());
        guard
            .entry(from_file.dupe())
            .or_insert_with(|| built)
            .clone()
    }

    fn jsx_runtime_for(&self, from_file: &FileKey) -> Option<(FileKey, String)> {
        let abs = from_file.to_absolute();
        let dir = Path::new(&abs)
            .parent()
            .and_then(|p| p.to_str())
            .unwrap_or("")
            .to_string();
        let platform_key = if self.options.file_options.multi_platform {
            files::platform_specific_extensions_and_indices_opt(&self.options.file_options, &abs)
        } else {
            None
        };
        let cache_key = (dir, platform_key);
        if let Some(cached) = self
            .jsx_runtime_by_dir
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(&cache_key)
        {
            return cached.clone();
        }
        let resolved = resolve_jsx_runtime_from(
            &self.transaction,
            &self.options,
            &self.all_unordered_libs,
            &self.global_libdefs,
            from_file,
        )
        .or_else(|| self.jsx_runtime_target.clone());
        let mut guard = self
            .jsx_runtime_by_dir
            .write()
            .unwrap_or_else(|e| e.into_inner());
        guard.entry(cache_key).or_insert(resolved).clone()
    }
}

impl TsrsDepProvider for FlowTransactionDepProvider {
    fn resolve_module(&self, from_file: &FileKey, specifier: &str) -> Option<ResolvedDepTarget> {
        if let Some(req_map) = self.resolved_requires_for(from_file) {
            if let Some(resolved) = req_map.get(specifier) {
                return resolved.clone();
            }
        } else if specifier != "react/jsx-runtime" {
            // Untyped JS/MJS dependencies loaded via `load_untyped_js` (or unsaved buffers) have
            // no precomputed `requires` table in `Transaction`; resolve via Flow's module resolver.
            let target_spec = FlowImportSpecifier::userland(FlowSmolStr::new(specifier));
            let node_modules_containers = files::node_modules_containers
                .read()
                .unwrap_or_else(|e| e.into_inner());
            if let Ok(dep) = flow_services_module::imported_module(
                &self.options,
                &self.transaction,
                &node_modules_containers,
                from_file,
                None,
                &target_spec,
            ) && let Some(provider) = self.transaction.get_provider(&dep)
                && !self.is_global_lib(&provider)
            {
                let has_typed_sig = self.transaction.get_typed_parse(&provider).is_some();
                return Some(ResolvedDepTarget {
                    file_name: provider.to_absolute(),
                    file_key: provider,
                    has_typed_sig,
                });
            }
        }
        if specifier == "react/jsx-runtime" {
            if let Some((file_key, file_name)) = self.jsx_runtime_for(from_file) {
                return Some(ResolvedDepTarget {
                    file_key,
                    file_name,
                    has_typed_sig: true,
                });
            }
        }
        None
    }

    fn load_module_sig(&self, file_key: &FileKey) -> Option<Arc<PackedTypeSigModule<Loc>>> {
        if self.is_global_lib(file_key) {
            return None;
        }
        let parse = self.transaction.get_typed_parse(file_key)?;
        Some(parse.type_sig_unsafe(file_key))
    }

    fn load_untyped_js(&self, file_key: &FileKey) -> Option<(String, ast::Program<Loc, Loc>)> {
        if self.is_global_lib(file_key) || self.transaction.get_typed_parse(file_key).is_some() {
            return None;
        }
        let abs_path = file_key.to_absolute();
        let is_js = abs_path.ends_with(".js")
            || abs_path.ends_with(".mjs")
            || abs_path.ends_with(".cjs")
            || abs_path.ends_with(".jsx");
        if !is_js {
            return None;
        }
        let source = std::fs::read_to_string(&abs_path).ok()?;
        let parse_opts = flow_parser::ParseOptions {
            enums: self.options.enums,
            types: false,
            enable_types_in_comments: !self.options.no_comment_syntax,
            use_strict: self.options.modules_are_use_strict,
            ..Default::default()
        };
        let (ast, _errors) = flow_parser::parse_program_file::<()>(
            false,
            None,
            Some(parse_opts),
            file_key.dupe(),
            Ok(source.as_str()),
        );
        Some((source, ast))
    }
}

fn resolve_jsx_runtime_from(
    transaction: &Transaction,
    options: &Options,
    all_unordered_libs: &BTreeSet<FlowSmolStr>,
    global_libdefs: &BTreeSet<FileKey>,
    importing_file: &FileKey,
) -> Option<(FileKey, String)> {
    if options.react_runtime != ReactRuntime::Automatic {
        return None;
    }
    let mref = FlowImportSpecifier::userland(FlowSmolStr::new_inline("react/jsx-runtime"));
    let node_modules_containers = files::node_modules_containers
        .read()
        .unwrap_or_else(|e| e.into_inner());
    let Ok(dep) = flow_services_module::imported_module(
        options,
        transaction,
        &node_modules_containers,
        importing_file,
        None,
        &mref,
    ) else {
        return None;
    };
    let provider = transaction.get_provider(&dep)?;
    if provider.is_lib_file()
        || files::is_lib_file(all_unordered_libs, &provider)
        || global_libdefs.contains(&provider)
    {
        return None;
    }
    // Require a TypeScript declaration/source provider (e.g. `@types/react/jsx-runtime.d.ts`),
    // never an untyped/runtime JS file like `node_modules/react/jsx-runtime.js` under `all=true`.
    if !files::has_ts_ext(&provider) {
        return None;
    }
    transaction.get_typed_parse(&provider)?;
    let file_name = provider.to_absolute();
    Some((provider, file_name))
}

fn resolve_jsx_runtime_target(
    transaction: &Transaction,
    options: &Options,
    all_unordered_libs: &BTreeSet<FlowSmolStr>,
    global_libdefs: &BTreeSet<FileKey>,
) -> Option<(FileKey, String)> {
    let root_ts = FileKey::source_file_of_absolute(
        &options
            .root
            .join("__flow_tsrs_jsx_runtime__.tsx")
            .to_string_lossy(),
    );
    resolve_jsx_runtime_from(
        transaction,
        options,
        all_unordered_libs,
        global_libdefs,
        &root_ts,
    )
}

fn build_compiler_options(options: &Options, has_jsx_runtime: bool) -> CompilerOptions {
    let (jsx, jsx_import_source) = if has_jsx_runtime {
        (JsxEmit::REACT_JSX, "react".to_string())
    } else {
        (JsxEmit::PRESERVE, String::new())
    };
    CompilerOptions {
        strict: Tristate::True,
        target: ScriptTarget::ES2022,
        module: ModuleKind::ES_NEXT,
        jsx,
        jsx_import_source,
        allow_js: Tristate::True,
        resolve_json_module: Tristate::True,
        allow_importing_ts_extensions: Tristate::True,
        no_emit: Tristate::True,
        es_module_interop: Tristate::True,
        allow_synthetic_default_imports: Tristate::True,
        skip_lib_check: Tristate::True,
        root_dir: options.root.to_string_lossy().to_string(),
        ..Default::default()
    }
}

/// Cross-worker state shared across one `check_files` pass so every dependency `PackedTypeSig`
/// and module resolution table is converted/built at most once across all worker threads, and
/// freed cleanly when the pass finishes.
pub struct SharedTsrsState {
    builtins: Option<Arc<BuiltinsCache>>,
    dep_cache: Arc<SharedDepSigCache>,
    provider: Arc<FlowTransactionDepProvider>,
    compiler_options: CompilerOptions,
    root_dir: String,
}

pub fn mk_shared_tsrs_state(
    transaction: Arc<Transaction>,
    options: Arc<Options>,
    all_unordered_libs: Arc<BTreeSet<FlowSmolStr>>,
    global_libdefs: Arc<BTreeSet<FileKey>>,
    builtins_group: Option<&BuiltinsGroup>,
) -> Arc<SharedTsrsState> {
    let builtins: Option<Arc<BuiltinsCache>> =
        builtins_group.map(|bg| GLOBAL_BUILTINS_CACHE.get_or_build(&bg.builtins, "/.lib/lib.d.ts"));
    let jsx_runtime_target =
        resolve_jsx_runtime_target(&transaction, &options, &all_unordered_libs, &global_libdefs);
    let compiler_options = build_compiler_options(&options, jsx_runtime_target.is_some());
    let root_dir = options.root.to_string_lossy().to_string();
    let provider = Arc::new(FlowTransactionDepProvider::new(
        transaction,
        options,
        all_unordered_libs,
        global_libdefs,
        jsx_runtime_target,
    ));
    Arc::new(SharedTsrsState {
        builtins,
        dep_cache: Arc::new(SharedDepSigCache::new()),
        provider,
        compiler_options,
        root_dir,
    })
}

pub fn mk_tsrs_worker_session(
    shared: Option<&Arc<SharedTsrsState>>,
    transaction: Arc<Transaction>,
    options: Arc<Options>,
    all_unordered_libs: Arc<BTreeSet<FlowSmolStr>>,
    global_libdefs: Arc<BTreeSet<FileKey>>,
    builtins_group: Option<&BuiltinsGroup>,
) -> TsrsWorkerSession {
    if let Some(state) = shared {
        return TsrsWorkerSession::new(
            state.builtins.dupe(),
            Some(state.dep_cache.dupe()),
            state.provider.dupe(),
            state.compiler_options.clone(),
            state.root_dir.clone(),
        );
    }
    let state = mk_shared_tsrs_state(
        transaction,
        options,
        all_unordered_libs,
        global_libdefs,
        builtins_group,
    );
    TsrsWorkerSession::new(
        state.builtins.dupe(),
        Some(state.dep_cache.dupe()),
        state.provider.dupe(),
        state.compiler_options.clone(),
        state.root_dir.clone(),
    )
}

pub fn check_ts_file_via_tsrs(
    session: &mut TsrsWorkerSession,
    lint_severities: &LintSettings<Severity>,
    cx: &mut Context<'_>,
    file_key: &FileKey,
    comments: &[ast::Comment<Loc>],
    ast: &ast::Program<Loc, Loc>,
    aloc_ast: &ast::Program<ALoc, ALoc>,
) -> ast::Program<ALoc, (ALoc, Type)> {
    let abs_path = file_key.to_absolute();
    let source_text = match std::fs::read_to_string(&abs_path) {
        Ok(text) => text,
        Err(io_err) => {
            let loc = Loc {
                source: Some(file_key.dupe()),
                start: flow_parser::loc::Position { line: 1, column: 0 },
                end: flow_parser::loc::Position { line: 1, column: 0 },
            };
            flow_js_utils::add_output_non_speculating(
                cx,
                ErrorMessage::ETsDiagnostic(Box::new((
                    ALoc::of_loc(loc),
                    6053,
                    FlowSmolStr::new(format!("File '{abs_path}' could not be read: {io_err}")),
                ))),
            );
            let Ok(tast) = polymorphic_ast_mapper::program(&mut UntypedTastMapper, aloc_ast);
            return tast;
        }
    };

    let input = TsrsTargetInput {
        file_key: file_key.dupe(),
        file_name: abs_path,
        source_text: &source_text,
        ast,
    };
    let diagnostics = session.check_file(&input);

    let (severity_cover, suppressions, suppression_errors) = type_inference::scan_for_suppressions(
        false,
        lint_severities,
        vec![(file_key.dupe(), comments)],
    );
    cx.add_severity_covers(severity_cover);
    cx.add_error_suppressions(suppressions);
    for err in suppression_errors {
        flow_js_utils::add_output_non_speculating(cx, err);
    }

    for diag in diagnostics {
        if diag.category != TsrsDiagnosticCategory::Error {
            continue;
        }
        let mut msg = diag.message;
        for chain_line in diag.message_chain {
            msg.push('\n');
            msg.push_str(&chain_line);
        }
        let aloc = ALoc::of_loc(diag.loc);
        flow_js_utils::add_output_non_speculating(
            cx,
            ErrorMessage::ETsDiagnostic(Box::new((aloc, diag.code, FlowSmolStr::new(msg)))),
        );
    }

    let Ok(tast) = polymorphic_ast_mapper::program(&mut UntypedTastMapper, aloc_ast);
    tast
}

/// Checks a TypeScript file directly via `TsrsWorkerSession` without constructing a Flow
/// `Context`, Flow dependency `SigFile`s, `ALoc` AST, or untyped `TypedAst`.
pub fn check_ts_file_accs(
    session: &mut TsrsWorkerSession,
    lint_severities: &LintSettings<Severity>,
    include_suppressions: bool,
    file_key: &FileKey,
    comments: &[ast::Comment<Loc>],
    ast: &ast::Program<Loc, Loc>,
    tolerable_errors: &[TolerableError<Loc>],
    aloc_table: LazyALocTable,
) -> (ErrorSet, ErrorSet, ErrorSuppressions) {
    let mut errors = ErrorSet::new();
    let abs_path = file_key.to_absolute();
    let source_text = match std::fs::read_to_string(&abs_path) {
        Ok(text) => text,
        Err(io_err) => {
            let loc = Loc {
                source: Some(file_key.dupe()),
                start: flow_parser::loc::Position { line: 1, column: 0 },
                end: flow_parser::loc::Position { line: 1, column: 0 },
            };
            errors.add(error_of_msg(
                file_key.dupe(),
                ErrorMessage::ETsDiagnostic(Box::new((
                    ALoc::of_loc(loc),
                    6053,
                    FlowSmolStr::new(format!("File '{abs_path}' could not be read: {io_err}")),
                ))),
            ));
            let errors = if tolerable_errors.is_empty() {
                errors
            } else {
                let tolerable_error_set = crate::inference_utils::set_of_file_sig_tolerable_errors(
                    file_key.dupe(),
                    tolerable_errors,
                );
                errors.union(&tolerable_error_set)
            };
            return (errors, ErrorSet::new(), ErrorSuppressions::empty());
        }
    };

    let input = TsrsTargetInput {
        file_key: file_key.dupe(),
        file_name: abs_path,
        source_text: &source_text,
        ast,
    };
    let diagnostics = session.check_file(&input);

    let (severity_cover, mut suppressions, suppression_errors) =
        type_inference::scan_for_suppressions(
            false,
            lint_severities,
            vec![(file_key.dupe(), comments)],
        );
    for err in suppression_errors {
        errors.add(error_of_msg(file_key.dupe(), err));
    }

    for diag in diagnostics {
        if diag.category != TsrsDiagnosticCategory::Error {
            continue;
        }
        let mut msg = diag.message;
        for chain_line in diag.message_chain {
            msg.push('\n');
            msg.push_str(&chain_line);
        }
        let aloc = ALoc::of_loc(diag.loc);
        errors.add(error_of_msg(
            file_key.dupe(),
            ErrorMessage::ETsDiagnostic(Box::new((aloc, diag.code, FlowSmolStr::new(msg)))),
        ));
    }

    let errors = if tolerable_errors.is_empty() {
        errors
    } else {
        let tolerable_error_set = crate::inference_utils::set_of_file_sig_tolerable_errors(
            file_key.dupe(),
            tolerable_errors,
        );
        errors.union(&tolerable_error_set)
    };

    let mut aloc_tables = HashMap::with_capacity(1);
    aloc_tables.insert(file_key.dupe(), aloc_table);
    let (errors, warnings) =
        suppressions.filter_lints(errors, &aloc_tables, include_suppressions, &severity_cover);
    (errors, warnings, suppressions)
}
