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
use std::sync::Arc;
use std::sync::LazyLock;

use dupe::Dupe;
use flow_aloc::ALoc;
use flow_common::files;
use flow_common::flow_import_specifier::FlowImportSpecifier;
use flow_common::options::Options;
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
use flow_tsrs::TsrsDepProvider;
use flow_tsrs::TsrsDiagnosticCategory;
use flow_tsrs::TsrsTargetInput;
use flow_tsrs::TsrsWorkerSession;
use flow_type_sig::packed_type_sig::Module as PackedTypeSigModule;
use flow_typing::type_inference;
use flow_typing_context::BuiltinsGroup;
use flow_typing_context::Context;
use flow_typing_errors::error_message::ErrorMessage;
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

/// On-demand provider backed directly by Flow's `Transaction` so `tsrs_checker` resolves module
/// specifiers and loads `PackedTypeSig::Module`s lazily without any eager transitive BFS.
struct FlowTransactionDepProvider {
    transaction: Arc<Transaction>,
    all_unordered_libs: Arc<BTreeSet<FlowSmolStr>>,
    global_libdefs: Arc<BTreeSet<FileKey>>,
}

impl FlowTransactionDepProvider {
    fn is_global_lib(&self, file_key: &FileKey) -> bool {
        file_key.is_lib_file()
            || files::is_lib_file(&self.all_unordered_libs, file_key)
            || self.global_libdefs.contains(file_key)
    }
}

impl TsrsDepProvider for FlowTransactionDepProvider {
    fn resolve_module(&self, from_file: &FileKey, specifier: &str) -> Option<ResolvedDepTarget> {
        let parse = self.transaction.get_typed_parse(from_file)?;
        let requires = parse.requires();
        let resolved_data = parse.resolved_requires_unsafe();
        let resolved_modules = resolved_data.get_resolved_modules();
        let target_spec = FlowImportSpecifier::userland(FlowSmolStr::new(specifier));
        for (spec, rm) in requires.iter().zip(resolved_modules.iter()) {
            if spec == &target_spec {
                let Ok(dep) = rm.to_result() else {
                    return None;
                };
                let provider = self.transaction.get_provider(&dep)?;
                if self.is_global_lib(&provider) {
                    return None;
                }
                let has_typed_sig = self.transaction.get_typed_parse(&provider).is_some();
                return Some(ResolvedDepTarget {
                    file_name: provider.to_absolute(),
                    file_key: provider,
                    has_typed_sig,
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
}

fn build_compiler_options(options: &Options) -> CompilerOptions {
    CompilerOptions {
        strict: Tristate::True,
        target: ScriptTarget::ES2022,
        module: ModuleKind::ES_NEXT,
        jsx: JsxEmit::PRESERVE,
        es_module_interop: Tristate::True,
        allow_synthetic_default_imports: Tristate::True,
        skip_lib_check: Tristate::True,
        root_dir: options.root.to_string_lossy().to_string(),
        ..Default::default()
    }
}

pub fn mk_tsrs_worker_session(
    transaction: Arc<Transaction>,
    options: &Options,
    all_unordered_libs: Arc<BTreeSet<FlowSmolStr>>,
    global_libdefs: Arc<BTreeSet<FileKey>>,
    builtins_group: Option<&BuiltinsGroup>,
) -> TsrsWorkerSession {
    let cached_builtins: Option<Arc<BuiltinsCache>> =
        builtins_group.map(|bg| GLOBAL_BUILTINS_CACHE.get_or_build(&bg.builtins, "/.lib/lib.d.ts"));
    let provider = Arc::new(FlowTransactionDepProvider {
        transaction,
        all_unordered_libs,
        global_libdefs,
    });
    let compiler_options = build_compiler_options(options);
    TsrsWorkerSession::new(
        cached_builtins,
        provider,
        compiler_options,
        options.root.to_string_lossy().to_string(),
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
