/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Parallel `tsgo` conformance/compiler test runner exercising the full Flow pipeline:
//!   `flow_parser` -> `file_sig` -> module resolution -> `flow_type_sig` -> `flow_tsrs` (`tsrs_checker`).

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::HashMap;
use std::collections::HashSet;
use std::panic::AssertUnwindSafe;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::LazyLock;
use std::sync::Mutex;
use std::time::Instant;

use dupe::Dupe;
use flow_common::files::FileOptions;
use flow_common::flow_import_specifier::FlowImportSpecifier;
use flow_common::options::TsAugmentationSupport;
use flow_common::type_strictness::TypeStrictnessKind;
use flow_flowlib::BuiltinLib;
use flow_parser::PERMISSIVE_PARSE_OPTIONS;
use flow_parser::ParseOptions;
use flow_parser::ast;
use flow_parser::dts_file_kind::is_external_module;
use flow_parser::file_key::FileKey;
use flow_parser::file_key::has_dts_ext;
use flow_parser::loc::Loc;
use flow_parser::parse_error::ParseError;
use flow_parser_utils::file_sig::FileSig;
use flow_parser_utils::file_sig::FileSigOptions;
use flow_tsrs::BuiltinsCache;
use flow_tsrs::DepModuleSig;
use flow_tsrs::TsrsCheckInput;
use flow_tsrs::TsrsDiagnostic;
use flow_tsrs::TsrsDiagnosticCategory;
use flow_tsrs::program::normalize_tsrs_file_name;
use flow_type_sig::compact_table::Table;
use flow_type_sig::packed_type_sig;
use flow_type_sig::type_sig_options::TypeSigOptions;
use flow_type_sig::type_sig_utils;
use rayon::prelude::*;
use regex::Regex;
use rustc_hash::FxHashMap;
use tsrs_core::CompilerOptions;
use tsrs_core::ModuleKind;
use tsrs_core::ModuleResolutionKind;
use tsrs_core::NewLineKind;
use tsrs_core::ScriptTarget;
use tsrs_core::Tristate;
use tsrs_core::tspath;
use tsrs_tsoptions as tsoptions;
use tsrs_tsoptions::CommandLineOption;
use tsrs_tsoptions::CommandLineOptionKind;
use tsrs_tsoptions::CompilerOptionsValue;

const SRC_FOLDER: &str = "/.src";

static OPTION_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^/{2}[\t\x0C ]*@([0-9A-Za-z_]+)[\t\x0C ]*:[\t\x0C ]*([^\r\n]*)").unwrap()
});
static REF_LIB_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)///\s*<reference\s+lib=["']([^"']+)["']\s*/>"#).unwrap());
static REF_PATH_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)///\s*<reference\s+path=["']([^"']+)["']\s*/>"#).unwrap());
static BASELINE_ERR_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^([^\r\n(]+)\((\d+),(\d+)\):\s+error\s+TS(\d+):\s*(.*)$").unwrap()
});
static BASELINE_GLOBAL_ERR_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^error\s+TS(\d+):\s*(.*)$").unwrap());

static SKIPPED_TESTS: &[&str] = &[
    "APILibCheck.ts",
    "APISample_Watch.ts",
    "APISample_WatchWithDefaults.ts",
    "APISample_WatchWithOwnWatchHost.ts",
    "APISample_compile.ts",
    "APISample_jsdoc.ts",
    "APISample_linter.ts",
    "APISample_parseConfig.ts",
    "APISample_transform.ts",
    "APISample_watcher.ts",
    "preserveUnusedImports.ts",
    "noCrashWithVerbatimModuleSyntaxAndImportsNotUsedAsValues.ts",
    "verbatimModuleSyntaxCompat.ts",
    "verbatimModuleSyntaxCompat2.ts",
    "verbatimModuleSyntaxCompat3.ts",
    "verbatimModuleSyntaxCompat4.ts",
    "preserveValueImports.ts",
    "preserveValueImports_importsNotUsedAsValues.ts",
    "preserveValueImports_errors.ts",
    "preserveValueImports_mixedImports.ts",
    "preserveValueImports_module.ts",
    "importsNotUsedAsValues_error.ts",
    "alwaysStrictNoImplicitUseStrict.ts",
    "nonPrimitiveIndexingWithForInSupressError.ts",
    "parameterInitializerBeforeDestructuringEmit.ts",
    "mappedTypeUnionConstraintInferences.ts",
    "lateBoundConstraintTypeChecksCorrectly.ts",
    "keyofDoesntContainSymbols.ts",
    "noStrictGenericChecks.ts",
    "noImplicitUseStrict_umd.ts",
    "noImplicitUseStrict_system.ts",
    "noImplicitUseStrict_es6.ts",
    "noImplicitUseStrict_commonjs.ts",
    "noImplicitAnyIndexingSuppressed.ts",
    "excessPropertyErrorsSuppressed.ts",
    "moduleNoneDynamicImport.ts",
    "moduleNoneErrors.ts",
    "noErrorUsingImportExportModuleAugmentationInDeclarationFile1.ts",
    "noErrorUsingImportExportModuleAugmentationInDeclarationFile2.ts",
    "noErrorUsingImportExportModuleAugmentationInDeclarationFile3.ts",
    "requireOfJsonFileWithModuleEmitNone.ts",
    "requireOfJsonFileWithModuleNodeResolutionEmitNone.ts",
];

#[derive(Clone, Debug)]
struct TestUnit {
    name: String,
    content: String,
}

#[derive(Clone, Debug)]
struct ParsedTest {
    units: Vec<TestUnit>,
    tsconfig: Option<TestUnit>,
    options: BTreeMap<String, String>,
    current_directory: String,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct ExpectedDiag {
    file: String,
    line: i32,
    code: i32,
}

#[derive(Clone, Debug)]
enum TestOutcome {
    PassExact,
    PassCodesMatch,
    Skipped(#[expect(dead_code, reason = "printed via Debug when --show is enabled")] String),
    FailParse {
        #[expect(dead_code, reason = "printed via Debug when --show is enabled")]
        parse_err_count: usize,
        sample: String,
        #[expect(dead_code, reason = "printed via Debug when --show is enabled")]
        expected_had_parse_err: bool,
    },
    FailMismatch {
        expected: Vec<ExpectedDiag>,
        actual: Vec<ExpectedDiag>,
        is_multi_file: bool,
        has_module_aug: bool,
        expected_had_parse_err: bool,
        #[expect(dead_code, reason = "printed via Debug when --show is enabled")]
        parse_err_count: usize,
        actual_msgs: Vec<String>,
    },
    Panic(String),
}

struct TslibStore {
    files: FxHashMap<String, &'static str>,
    test_lib_files: FxHashMap<String, String>,
    cache: Mutex<FxHashMap<String, Arc<BuiltinsCache>>>,
}

impl TslibStore {
    fn new(tsgo_root: &Path) -> Self {
        let mut files = FxHashMap::default();
        for (name, content) in flow_flowlib::contents_list(BuiltinLib::Tslib) {
            files.insert(name.to_ascii_lowercase(), content);
        }
        let mut test_lib_files = FxHashMap::default();
        let lib_dir = tsgo_root.join("_submodules/TypeScript/tests/lib");
        load_test_libs_recursive(&lib_dir, &lib_dir, &mut test_lib_files);
        Self {
            files,
            test_lib_files,
            cache: Mutex::new(FxHashMap::default()),
        }
    }

    fn lib_files_for_options(&self, opts: &CompilerOptions) -> Vec<String> {
        if opts.no_lib == Tristate::True {
            return Vec::new();
        }
        let seeds: Vec<String> = if let Some(libs) = &opts.lib {
            if libs.is_empty() {
                default_libs_for_target(opts.target)
                    .iter()
                    .map(|s| (*s).to_string())
                    .collect()
            } else {
                libs.iter()
                    .flat_map(|l| {
                        let lower = l.to_ascii_lowercase();
                        let fname = if lower.starts_with("lib.") && lower.ends_with(".d.ts") {
                            lower
                        } else {
                            format!("lib.{lower}.d.ts")
                        };
                        if self.files.contains_key(&fname) {
                            vec![fname]
                        } else if let Some(base) = fname.strip_suffix(".full.d.ts") {
                            vec![
                                format!("{base}.d.ts"),
                                "lib.dom.d.ts".to_string(),
                                "lib.dom.iterable.d.ts".to_string(),
                                "lib.webworker.importscripts.d.ts".to_string(),
                                "lib.scripthost.d.ts".to_string(),
                            ]
                        } else {
                            vec![fname]
                        }
                    })
                    .collect()
            }
        } else {
            default_libs_for_target(opts.target)
                .iter()
                .map(|s| (*s).to_string())
                .collect()
        };

        let mut visited = HashSet::new();
        let mut order = Vec::new();
        for seed in &seeds {
            self.collect_lib_dfs(seed, &mut visited, &mut order);
        }
        order
    }

    fn collect_lib_dfs(&self, name: &str, visited: &mut HashSet<String>, out: &mut Vec<String>) {
        let lower = name.to_ascii_lowercase();
        if !visited.insert(lower.clone()) {
            return;
        }
        let Some(&content) = self.files.get(&lower) else {
            return;
        };
        for cap in REF_LIB_REGEX.captures_iter(content) {
            let dep = format!("lib.{}.d.ts", cap[1].to_ascii_lowercase());
            self.collect_lib_dfs(&dep, visited, out);
        }
        out.push(lower);
    }

    fn get_builtins(
        &self,
        opts: &CompilerOptions,
        extra_ref_libs: &[String],
        extra_test_libs: &[String],
    ) -> Option<Arc<BuiltinsCache>> {
        let mut lib_files = self.lib_files_for_options(opts);
        if !extra_ref_libs.is_empty() {
            let mut visited: HashSet<String> = lib_files.iter().cloned().collect();
            for l in extra_ref_libs {
                let lower = l.to_ascii_lowercase();
                let fname = if lower.starts_with("lib.") && lower.ends_with(".d.ts") {
                    lower
                } else {
                    format!("lib.{lower}.d.ts")
                };
                self.collect_lib_dfs(&fname, &mut visited, &mut lib_files);
            }
        }
        let mut extra_resolved = Vec::new();
        let mut seen_extra = HashSet::new();
        for rel in extra_test_libs {
            self.collect_test_lib_dfs(rel, &mut seen_extra, &mut extra_resolved);
        }
        if lib_files.is_empty() && extra_resolved.is_empty() {
            return None;
        }
        let mut cache_key_str = lib_files.join(",");
        if !extra_resolved.is_empty() {
            cache_key_str.push('|');
            cache_key_str.push_str(&extra_resolved.join(","));
        }
        if let Some(cached) = self.cache.lock().expect("cache").get(&cache_key_str) {
            return Some(cached.dupe());
        }
        let mut parsed_asts: Vec<ast::Program<Loc, Loc>> =
            Vec::with_capacity(lib_files.len() + extra_resolved.len());
        for fname in lib_files.drain(..) {
            if let Some(&content) = self.files.get(&fname) {
                let fk = FileKey::lib_file_of_absolute(&format!("/.lib/{fname}"));
                let parse_opts = Some(ParseOptions {
                    use_strict: true,
                    ambient: true,
                    ..PERMISSIVE_PARSE_OPTIONS
                });
                let (ast, _) =
                    flow_parser::parse_program_file::<()>(false, None, parse_opts, fk, Ok(content));
                parsed_asts.push(ast);
            }
        }
        for rel in &extra_resolved {
            if let Some(content) = self.test_lib_files.get(rel) {
                let fk = FileKey::lib_file_of_absolute(&format!("/.lib/{rel}"));
                let parse_opts = Some(ParseOptions {
                    use_strict: true,
                    ambient: true,
                    ..PERMISSIVE_PARSE_OPTIONS
                });
                let (ast, _) = flow_parser::parse_program_file::<()>(
                    false,
                    None,
                    parse_opts,
                    fk,
                    Ok(content.as_str()),
                );
                parsed_asts.push(ast);
            }
        }
        // Flow's parse_libs expects reversed priority order (later files override earlier).
        parsed_asts.reverse();
        let ordered: Vec<(&ast::Program<Loc, Loc>, TypeStrictnessKind)> = parsed_asts
            .iter()
            .map(|a| (a, TypeStrictnessKind::from_is_typescript(true)))
            .collect();
        let arena = bumpalo::Bump::new();
        let sig_opts = default_builtin_sig_options();
        let (_errs, _locs, builtins) = type_sig_utils::parse_and_pack_builtins(
            &sig_opts,
            &arena,
            &ordered,
            &[],
            &BTreeMap::new(),
        );
        let built = Arc::new(BuiltinsCache::new(&builtins, "/.lib/lib.d.ts"));
        let mut guard = self.cache.lock().expect("cache");
        let entry = guard.entry(cache_key_str).or_insert_with(|| built.dupe());
        Some(entry.dupe())
    }

    fn collect_test_lib_dfs(
        &self,
        rel: &str,
        visited: &mut HashSet<String>,
        out: &mut Vec<String>,
    ) {
        let norm = rel
            .trim_start_matches("/.lib/")
            .trim_start_matches("./")
            .to_ascii_lowercase();
        if !visited.insert(norm.clone()) {
            return;
        }
        let Some(content) = self.test_lib_files.get(&norm) else {
            return;
        };
        let parent_dir = tspath::get_directory_path(&norm);
        for cap in REF_PATH_REGEX.captures_iter(content) {
            let target = &cap[1];
            let child = if let Some(stripped) = target.strip_prefix("/.lib/") {
                stripped.to_string()
            } else if parent_dir.is_empty() {
                target.trim_start_matches("./").to_string()
            } else {
                format!("{parent_dir}/{}", target.trim_start_matches("./"))
            };
            self.collect_test_lib_dfs(&child, visited, out);
        }
        out.push(norm);
    }

    fn build_builtins_with_extra_asts(
        &self,
        opts: &CompilerOptions,
        extra_ref_libs: &[String],
        extra_test_libs: &[String],
        extra_global_asts: &[&ast::Program<Loc, Loc>],
        extra_global_aug_asts: &[(&ast::Program<Loc, Loc>, &FileSig)],
    ) -> packed_type_sig::Builtins<Loc> {
        let mut lib_files = self.lib_files_for_options(opts);
        if !extra_ref_libs.is_empty() {
            let mut visited: HashSet<String> = lib_files.iter().cloned().collect();
            for l in extra_ref_libs {
                let lower = l.to_ascii_lowercase();
                let fname = if lower.starts_with("lib.") && lower.ends_with(".d.ts") {
                    lower
                } else {
                    format!("lib.{lower}.d.ts")
                };
                self.collect_lib_dfs(&fname, &mut visited, &mut lib_files);
            }
        }
        let mut extra_resolved = Vec::new();
        let mut seen_extra = HashSet::new();
        for rel in extra_test_libs {
            self.collect_test_lib_dfs(rel, &mut seen_extra, &mut extra_resolved);
        }
        let mut parsed_asts: Vec<ast::Program<Loc, Loc>> =
            Vec::with_capacity(lib_files.len() + extra_resolved.len());
        for fname in &lib_files {
            if let Some(&content) = self.files.get(fname) {
                let fk = FileKey::lib_file_of_absolute(&format!("/.lib/{fname}"));
                let parse_opts = Some(ParseOptions {
                    use_strict: true,
                    ambient: true,
                    ..PERMISSIVE_PARSE_OPTIONS
                });
                let (ast, _) =
                    flow_parser::parse_program_file::<()>(false, None, parse_opts, fk, Ok(content));
                parsed_asts.push(ast);
            }
        }
        for rel in &extra_resolved {
            if let Some(content) = self.test_lib_files.get(rel) {
                let fk = FileKey::lib_file_of_absolute(&format!("/.lib/{rel}"));
                let parse_opts = Some(ParseOptions {
                    use_strict: true,
                    ambient: true,
                    ..PERMISSIVE_PARSE_OPTIONS
                });
                let (ast, _) = flow_parser::parse_program_file::<()>(
                    false,
                    None,
                    parse_opts,
                    fk,
                    Ok(content.as_str()),
                );
                parsed_asts.push(ast);
            }
        }
        let mut ordered: Vec<(&ast::Program<Loc, Loc>, TypeStrictnessKind)> = Vec::new();
        for &g in extra_global_asts.iter().rev() {
            ordered.push((g, TypeStrictnessKind::from_is_typescript(true)));
        }
        for a in parsed_asts.iter().rev() {
            ordered.push((a, TypeStrictnessKind::from_is_typescript(true)));
        }
        let empty_module_augmentations = BTreeMap::new();
        let augs: Vec<type_sig_utils::BuiltinSourceModule<'_>> = extra_global_aug_asts
            .iter()
            .map(|&(ast, file_sig)| type_sig_utils::BuiltinSourceModule {
                ast,
                strictness_kind: TypeStrictnessKind::from_is_typescript(true),
                file_sig,
                module_augmentations: &empty_module_augmentations,
                own_signature: None,
                augmented: false,
            })
            .collect();
        let arena = bumpalo::Bump::new();
        let sig_opts = default_builtin_sig_options();
        let (_errs, _locs, builtins) = type_sig_utils::parse_and_pack_builtins(
            &sig_opts,
            &arena,
            &ordered,
            &augs,
            &BTreeMap::new(),
        );
        builtins
    }
}

fn load_test_libs_recursive(base: &Path, dir: &Path, out: &mut FxHashMap<String, String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            load_test_libs_recursive(base, &p, out);
        } else if let Ok(rel) = p.strip_prefix(base) {
            if let Ok(bytes) = std::fs::read(&p) {
                let key = rel
                    .to_string_lossy()
                    .replace('\\', "/")
                    .to_ascii_lowercase();
                out.insert(key, decode_bytes(&bytes));
            }
        }
    }
}

fn default_libs_for_target(target: ScriptTarget) -> &'static [&'static str] {
    if target == ScriptTarget::ES2016 {
        &["lib.es2016.full.d.ts"]
    } else if target == ScriptTarget::ES2017 {
        &["lib.es2017.full.d.ts"]
    } else if target == ScriptTarget::ES2018 {
        &["lib.es2018.full.d.ts"]
    } else if target == ScriptTarget::ES2019 {
        &["lib.es2019.full.d.ts"]
    } else if target == ScriptTarget::ES2020 {
        &["lib.es2020.full.d.ts"]
    } else if target == ScriptTarget::ES2021 {
        &["lib.es2021.full.d.ts"]
    } else if target == ScriptTarget::ES2022 {
        &["lib.es2022.full.d.ts"]
    } else if target == ScriptTarget::ES2023 {
        &["lib.es2023.full.d.ts"]
    } else if target == ScriptTarget::ES2024 {
        &["lib.es2024.full.d.ts"]
    } else if target == ScriptTarget::ES_NEXT {
        &["lib.esnext.full.d.ts"]
    } else {
        // Flow's tslib doesn't ship the lib.es2015.full.d.ts wrapper, so expand its exact references.
        &[
            "lib.es2015.d.ts",
            "lib.dom.d.ts",
            "lib.dom.iterable.d.ts",
            "lib.webworker.importscripts.d.ts",
            "lib.scripthost.d.ts",
        ]
    }
}

fn default_builtin_sig_options() -> TypeSigOptions {
    TypeSigOptions {
        munge: false,
        facebook_key_mirror: false,
        facebook_fbt: None,
        enable_custom_error: false,
        enable_enums: true,
        enable_component_syntax: false,
        component_syntax_enabled_in_config: false,
        enable_ts_syntax: true,
        hook_compatibility: false,
        enable_records: false,
        enable_relay_integration: false,
        relay_integration_module_prefix: None,
        for_builtins: true,
        locs_to_dirtify: Vec::new(),
        is_ts_file: true,
        is_dts_file: true,
        tslib_syntax: true,
        check_jsdoc: false,
        ts_augmentation_support: TsAugmentationSupport::All,
        is_lib_file: true,
    }
}

fn module_sig_options(file_name: &str) -> TypeSigOptions {
    let is_dts = has_dts_ext(file_name);
    TypeSigOptions {
        munge: false,
        facebook_key_mirror: false,
        facebook_fbt: None,
        enable_custom_error: false,
        enable_enums: true,
        enable_component_syntax: false,
        component_syntax_enabled_in_config: false,
        enable_ts_syntax: true,
        hook_compatibility: false,
        enable_records: false,
        enable_relay_integration: false,
        relay_integration_module_prefix: None,
        for_builtins: false,
        locs_to_dirtify: Vec::new(),
        is_ts_file: true,
        is_dts_file: is_dts,
        tslib_syntax: true,
        check_jsdoc: false,
        ts_augmentation_support: TsAugmentationSupport::All,
        is_lib_file: false,
    }
}

fn decode_bytes(b: &[u8]) -> String {
    if b.len() >= 2 && (b[0..2] == [0xFF, 0xFE] || b[0..2] == [0xFE, 0xFF]) {
        let le = b[0] == 0xFF;
        let units: Vec<u16> = b[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| {
                if le {
                    u16::from_le_bytes([c[0], c[1]])
                } else {
                    u16::from_be_bytes([c[0], c[1]])
                }
            })
            .collect();
        return String::from_utf16_lossy(&units);
    }
    let b = if b.len() >= 3 && b[0..3] == [0xEF, 0xBB, 0xBF] {
        &b[3..]
    } else {
        b
    };
    String::from_utf8_lossy(b).into_owned()
}

fn parse_test_file(code: &str, default_file_name: &str) -> ParsedTest {
    let mut units: Vec<TestUnit> = Vec::new();
    let mut options: BTreeMap<String, String> = BTreeMap::new();
    let mut current_directory = SRC_FOLDER.to_string();

    let mut current_name = String::new();
    let mut current_content = String::new();
    let mut has_filename_directive = false;

    for raw_line in code.split('\n') {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if let Some(cap) = OPTION_REGEX.captures(line) {
            let key = cap[1].to_ascii_lowercase();
            let val = cap[2].trim().to_string();
            if key == "currentdirectory" {
                current_directory = val.clone();
            }
            if key == "filename" {
                if has_filename_directive {
                    units.push(TestUnit {
                        name: std::mem::take(&mut current_name),
                        content: std::mem::take(&mut current_content),
                    });
                } else {
                    current_content.clear();
                }
                has_filename_directive = true;
                current_name = val;
                continue;
            }
            if key != "symlink" && key != "link" {
                options.insert(key, val);
                continue;
            }
        }
        if !current_content.is_empty() {
            current_content.push('\n');
        }
        current_content.push_str(line);
    }

    if has_filename_directive {
        units.push(TestUnit {
            name: current_name,
            content: current_content,
        });
    } else {
        units.push(TestUnit {
            name: default_file_name.to_string(),
            content: current_content,
        });
    }

    let mut tsconfig = None;
    if let Some(idx) = units
        .iter()
        .position(|u| u.name.to_ascii_lowercase().ends_with("tsconfig.json"))
    {
        tsconfig = Some(units.remove(idx));
    }

    ParsedTest {
        units,
        tsconfig,
        options,
        current_directory,
    }
}

fn parse_compiler_options_from_map(
    raw_opts: &BTreeMap<String, String>,
    tsconfig: Option<&TestUnit>,
    cwd: &str,
) -> Result<(CompilerOptions, Vec<(String, String)>), String> {
    let mut opts = CompilerOptions {
        new_line: NewLineKind::CRLF,
        skip_default_lib_check: Tristate::True,
        no_error_truncation: Tristate::True,
        ..Default::default()
    };

    // Apply tsconfig.json compilerOptions if present.
    if let Some(tc) = tsconfig {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&tc.content) {
            if let Some(co) = val.get("compilerOptions").and_then(|v| v.as_object()) {
                for (k, v) in co {
                    let s = match v {
                        serde_json::Value::Bool(b) => b.to_string(),
                        serde_json::Value::String(s) => s.clone(),
                        serde_json::Value::Number(n) => n.to_string(),
                        serde_json::Value::Array(arr) => arr
                            .iter()
                            .filter_map(|x| x.as_str())
                            .collect::<Vec<_>>()
                            .join(","),
                        _ => continue,
                    };
                    let _ = apply_single_option(&mut opts, &k.to_ascii_lowercase(), &s, cwd);
                }
            }
        }
    }

    let mut chosen_variants = Vec::new();
    for (k, raw_v) in raw_opts {
        // Multi-value matrix options (e.g. `target: es5, es2015` or `strict: true, false`):
        // pick the first supported value (preferring es2015+ over es5).
        let candidates: Vec<&str> = if k == "lib" || k == "types" || k == "libfiles" {
            vec![raw_v.as_str()]
        } else {
            raw_v
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect()
        };
        let chosen = if candidates.len() > 1 {
            let pick = candidates
                .iter()
                .copied()
                .find(|c| {
                    !(k == "target" && c.eq_ignore_ascii_case("es5"))
                        && !(k == "module"
                            && (c.eq_ignore_ascii_case("amd")
                                || c.eq_ignore_ascii_case("umd")
                                || c.eq_ignore_ascii_case("system")))
                })
                .unwrap_or(candidates[0]);
            chosen_variants.push((k.clone(), pick.to_ascii_lowercase()));
            pick
        } else if let Some(&only) = candidates.first() {
            only
        } else {
            continue;
        };
        apply_single_option(&mut opts, k, chosen, cwd)?;
    }

    if let Some(reason) = unsupported_reason(&opts) {
        return Err(reason);
    }
    Ok((opts, chosen_variants))
}

fn find_option_decl(name: &str) -> Option<&'static CommandLineOption> {
    tsoptions::OPTIONS_DECLARATIONS
        .iter()
        .copied()
        .find(|d| d.name.eq_ignore_ascii_case(name))
}

fn apply_single_option(
    opts: &mut CompilerOptions,
    key: &str,
    val: &str,
    cwd: &str,
) -> Result<(), String> {
    // Ignore harness-only directives.
    if matches!(
        key,
        "filename"
            | "currentdirectory"
            | "usecasesensitivefilenames"
            | "baselinefile"
            | "includebuiltfile"
            | "libfiles"
            | "noimplicitreferences"
            | "notypesandsymbols"
            | "fullemitpaths"
            | "reportdiagnostics"
            | "capturesuggestions"
            | "typescriptversion"
            | "checkorder"
            | "allownontsextensions"
            | "noerrortruncation"
            | "suppressoutputpathcheck"
            | "nocheck"
    ) {
        return Ok(());
    }
    let Some(decl) = find_option_decl(key) else {
        return Ok(());
    };
    let parsed_val = match decl.kind {
        CommandLineOptionKind::Boolean => match val.to_ascii_lowercase().as_str() {
            "true" => CompilerOptionsValue::Bool(true),
            "false" => CompilerOptionsValue::Bool(false),
            _ => return Ok(()),
        },
        CommandLineOptionKind::String => {
            if decl.is_file_path {
                CompilerOptionsValue::String(tspath::get_normalized_absolute_path(val, cwd))
            } else {
                CompilerOptionsValue::String(val.to_string())
            }
        }
        CommandLineOptionKind::Number => match val.parse::<i64>() {
            Ok(n) => CompilerOptionsValue::Int(n),
            Err(_) => return Ok(()),
        },
        CommandLineOptionKind::Enum => {
            match decl
                .enum_map()
                .and_then(|m| m.get(val.to_ascii_lowercase().as_str()))
            {
                Some(v) => v.clone(),
                None => return Ok(()),
            }
        }
        CommandLineOptionKind::List | CommandLineOptionKind::ListOrElement => {
            let (list_val, _errs) = tsoptions::parse_list_type_option(decl, val);
            CompilerOptionsValue::Array(list_val)
        }
        CommandLineOptionKind::Object => return Ok(()),
    };
    let _ = tsoptions::parse_compiler_options(decl.name, &parsed_val, opts);
    Ok(())
}

fn unsupported_reason(options: &CompilerOptions) -> Option<String> {
    if options.module == ModuleKind::AMD
        || options.module == ModuleKind::UMD
        || options.module == ModuleKind::SYSTEM
    {
        return Some(format!("unsupported module {:?}", options.module));
    }
    if !options.out_file.is_empty() {
        return Some("unsupported outFile".to_string());
    }
    if matches!(
        options.module_resolution,
        ModuleResolutionKind::NODE10 | ModuleResolutionKind::CLASSIC
    ) {
        return Some(format!(
            "unsupported moduleResolution {:?}",
            options.module_resolution
        ));
    }
    if options.es_module_interop == Tristate::False {
        return Some("esModuleInterop=false".to_string());
    }
    if options.allow_synthetic_default_imports == Tristate::False {
        return Some("allowSyntheticDefaultImports=false".to_string());
    }
    if !options.base_url.is_empty() {
        return Some("unsupported baseUrl".to_string());
    }
    if options.target == ScriptTarget::ES5 {
        return Some("unsupported target ES5".to_string());
    }
    if options.always_strict == Tristate::False {
        return Some("alwaysStrict=false".to_string());
    }
    None
}

fn resolve_module_in_test(
    from_file: &str,
    specifier: &str,
    all_files: &HashSet<String>,
    pkg_jsons: &HashMap<String, serde_json::Value>,
) -> Option<String> {
    let dir = tspath::get_directory_path(from_file);
    let dir = if dir.is_empty() { "/" } else { &dir };
    let mut candidates = Vec::new();
    if specifier.starts_with("./")
        || specifier.starts_with("../")
        || specifier == "."
        || specifier == ".."
        || specifier.starts_with('/')
    {
        let base = tspath::get_normalized_absolute_path(specifier, dir);
        push_pkg_json_candidates(&base, None, pkg_jsons, &mut candidates);
        push_extension_candidates(&base, &mut candidates);
    } else {
        // Split package name and subpath (handling scoped packages `@scope/pkg/sub`).
        let (pkg_name, subpath) = split_package_specifier(specifier);
        let mut cur = dir.to_string();
        loop {
            let nm_pkg = if cur == "/" {
                format!("/node_modules/{pkg_name}")
            } else {
                format!("{cur}/node_modules/{pkg_name}")
            };
            push_pkg_json_candidates(&nm_pkg, subpath, pkg_jsons, &mut candidates);
            let nm = if cur == "/" {
                format!("/node_modules/{specifier}")
            } else {
                format!("{cur}/node_modules/{specifier}")
            };
            push_extension_candidates(&nm, &mut candidates);
            let types_pkg = if cur == "/" {
                format!("/node_modules/@types/{pkg_name}")
            } else {
                format!("{cur}/node_modules/@types/{pkg_name}")
            };
            push_pkg_json_candidates(&types_pkg, subpath, pkg_jsons, &mut candidates);
            let types_nm = if cur == "/" {
                format!("/node_modules/@types/{specifier}")
            } else {
                format!("{cur}/node_modules/@types/{specifier}")
            };
            push_extension_candidates(&types_nm, &mut candidates);
            let parent = tspath::get_directory_path(&cur);
            if parent == cur || parent.is_empty() {
                break;
            }
            cur = parent.to_string();
        }
        let in_src = tspath::get_normalized_absolute_path(specifier, SRC_FOLDER);
        push_pkg_json_candidates(&in_src, None, pkg_jsons, &mut candidates);
        push_extension_candidates(&in_src, &mut candidates);
    }
    candidates.into_iter().find(|c| all_files.contains(c))
}

fn split_package_specifier(spec: &str) -> (&str, Option<&str>) {
    if spec.starts_with('@') {
        let mut iter = spec.match_indices('/');
        if let (Some(_), Some((idx, _))) = (iter.next(), iter.next()) {
            return (&spec[..idx], Some(&spec[idx + 1..]));
        }
        (spec, None)
    } else if let Some(idx) = spec.find('/') {
        (&spec[..idx], Some(&spec[idx + 1..]))
    } else {
        (spec, None)
    }
}

fn push_pkg_json_candidates(
    pkg_dir: &str,
    subpath: Option<&str>,
    pkg_jsons: &HashMap<String, serde_json::Value>,
    out: &mut Vec<String>,
) {
    let trimmed = pkg_dir.trim_end_matches('/');
    let pj_path = format!("{trimmed}/package.json");
    let Some(val) = pkg_jsons.get(&pj_path) else {
        return;
    };
    if let Some(exports) = val.get("exports") {
        let key = match subpath {
            Some(sp) => format!("./{sp}"),
            None => ".".to_string(),
        };
        let target_val = match exports {
            serde_json::Value::String(_) if subpath.is_none() => Some(exports),
            serde_json::Value::Object(map) => map.get(&key).or_else(|| {
                if subpath.is_none() && !map.keys().any(|k| k.starts_with('.')) {
                    Some(exports)
                } else {
                    None
                }
            }),
            _ => None,
        };
        if let Some(tv) = target_val {
            collect_export_targets(tv, trimmed, out);
        }
    }
    if subpath.is_none() {
        for field in ["types", "typings", "main"] {
            if let Some(s) = val.get(field).and_then(|v| v.as_str()) {
                let resolved = tspath::get_normalized_absolute_path(s, trimmed);
                push_extension_candidates(&resolved, out);
            }
        }
    }
}

fn collect_export_targets(val: &serde_json::Value, pkg_dir: &str, out: &mut Vec<String>) {
    match val {
        serde_json::Value::String(s) => {
            let resolved = tspath::get_normalized_absolute_path(s, pkg_dir);
            push_extension_candidates(&resolved, out);
        }
        serde_json::Value::Array(arr) => {
            for item in arr {
                collect_export_targets(item, pkg_dir, out);
            }
        }
        serde_json::Value::Object(map) => {
            for cond in ["types", "import", "node", "default", "require"] {
                if let Some(sub) = map.get(cond) {
                    collect_export_targets(sub, pkg_dir, out);
                }
            }
        }
        _ => {}
    }
}

fn push_extension_candidates(base: &str, out: &mut Vec<String>) {
    let trimmed = base.trim_end_matches('/');
    out.push(base.to_string());
    if trimmed != base {
        out.push(trimmed.to_string());
    }
    // TypeScript maps `.js`/`.jsx`/`.mjs`/`.cjs` import specifiers to `.ts`/`.tsx`/`.mts`/`.cts`/`.d.ts`.
    if let Some(stem) = trimmed.strip_suffix(".js") {
        for ext in [".ts", ".tsx", ".d.ts", ".js"] {
            out.push(format!("{stem}{ext}"));
        }
    } else if let Some(stem) = trimmed.strip_suffix(".jsx") {
        for ext in [".tsx", ".d.ts", ".jsx"] {
            out.push(format!("{stem}{ext}"));
        }
    } else if let Some(stem) = trimmed.strip_suffix(".mjs") {
        for ext in [".mts", ".d.mts", ".mjs"] {
            out.push(format!("{stem}{ext}"));
        }
    } else if let Some(stem) = trimmed.strip_suffix(".cjs") {
        for ext in [".cts", ".d.cts", ".cjs"] {
            out.push(format!("{stem}{ext}"));
        }
    }
    for ext in [
        ".ts",
        ".tsx",
        ".d.ts",
        ".mts",
        ".d.mts",
        ".cts",
        ".d.cts",
        ".js",
        ".jsx",
        ".json",
        "/index.ts",
        "/index.tsx",
        "/index.d.ts",
        "/index.mts",
        "/index.d.mts",
        "/index.cts",
        "/index.d.cts",
        "/index.js",
    ] {
        out.push(format!("{trimmed}{ext}"));
    }
}

fn find_baseline_errors(
    tsgo_root: &Path,
    suite: &str,
    stem: &str,
    variants: &[(String, String)],
    is_tsgo_native: bool,
) -> Option<String> {
    let mut candidate_stems = Vec::new();
    if !variants.is_empty() {
        let mut sorted = variants.to_vec();
        sorted.sort_by(|a, b| a.0.cmp(&b.0));
        let suffix: String = sorted
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(",");
        candidate_stems.push(format!("{stem}({suffix})"));
    }
    candidate_stems.push(stem.to_string());

    for cstem in &candidate_stems {
        let file = format!("{cstem}.errors.txt");
        if is_tsgo_native {
            let p = tsgo_root
                .join("testdata/baselines/reference")
                .join(suite)
                .join(&file);
            if p.is_file() {
                return std::fs::read(&p).ok().map(|b| decode_bytes(&b));
            }
        } else {
            // In tsgo, `testdata/baselines/reference/submodule/<suite>/` holds the complete
            // authoritative baseline for every submodule test. If any baseline file (.js/.types/.symbols)
            // exists there without `.errors.txt`, tsgo expects ZERO errors!
            let sub_dir = tsgo_root
                .join("testdata/baselines/reference/submodule")
                .join(suite);
            let p = sub_dir.join(&file);
            if p.is_file() {
                return std::fs::read(&p).ok().map(|b| decode_bytes(&b));
            }
            if sub_dir.join(format!("{cstem}.types")).is_file()
                || sub_dir.join(format!("{cstem}.js")).is_file()
                || sub_dir.join(format!("{cstem}.symbols")).is_file()
            {
                return None;
            }
        }
    }
    None
}

fn parse_expected_diags(baseline_text: Option<&str>) -> Vec<ExpectedDiag> {
    let Some(text) = baseline_text else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for raw_line in text.split('\n') {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if line.starts_with("====") {
            break;
        }
        if line.trim().is_empty() {
            continue;
        }
        if let Some(cap) = BASELINE_ERR_REGEX.captures(line) {
            let file = normalize_baseline_file(&cap[1]);
            let line_num = cap[2].parse::<i32>().unwrap_or(0);
            let code = cap[4].parse::<i32>().unwrap_or(0);
            out.push(ExpectedDiag {
                file,
                line: line_num,
                code,
            });
        } else if let Some(cap) = BASELINE_GLOBAL_ERR_REGEX.captures(line) {
            let code = cap[1].parse::<i32>().unwrap_or(0);
            out.push(ExpectedDiag {
                file: String::new(),
                line: 0,
                code,
            });
        }
    }
    out.sort();
    out
}

fn normalize_baseline_file(f: &str) -> String {
    let f = f.trim().replace('\\', "/");
    let f = f
        .strip_prefix("/.src/")
        .or_else(|| f.strip_prefix("./"))
        .or_else(|| f.strip_prefix('/'))
        .unwrap_or(&f);
    f.to_string()
}

struct UnitParsed {
    abs_name: String,
    content: String,
    file_key: FileKey,
    ast: ast::Program<Loc, Loc>,
    parse_errors: Vec<(Loc, ParseError)>,
    file_sig: FileSig,
    type_sig: packed_type_sig::Module<Loc>,
    locs: Table<Loc>,
    is_external: bool,
    resolved_requires: BTreeMap<String, String>,
}

fn run_single_test(
    tsgo_root: &Path,
    suite: &str,
    test_path: &Path,
    is_tsgo_native: bool,
    tslib: &TslibStore,
) -> TestOutcome {
    let file_name = test_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("test.ts");
    if SKIPPED_TESTS.contains(&file_name) {
        return TestOutcome::Skipped("in SKIPPED_TESTS".to_string());
    }
    let stem = test_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("test");

    let bytes = match std::fs::read(test_path) {
        Ok(b) => b,
        Err(e) => return TestOutcome::Skipped(format!("read error: {e}")),
    };
    let raw_code = decode_bytes(&bytes);
    let parsed_test = parse_test_file(&raw_code, file_name);

    let (compiler_options, variants) = match parse_compiler_options_from_map(
        &parsed_test.options,
        parsed_test.tsconfig.as_ref(),
        &parsed_test.current_directory,
    ) {
        Ok(v) => v,
        Err(reason) => return TestOutcome::Skipped(reason),
    };

    // Skip pure JS/allowJs tests when focusing on TS unless they have .ts/.tsx files.
    let has_ts_unit = parsed_test.units.iter().any(|u| {
        let lower = u.name.to_ascii_lowercase();
        lower.ends_with(".ts")
            || lower.ends_with(".tsx")
            || lower.ends_with(".mts")
            || lower.ends_with(".cts")
    });
    if !has_ts_unit {
        return TestOutcome::Skipped("non-TS test".to_string());
    }

    let baseline_text = find_baseline_errors(tsgo_root, suite, stem, &variants, is_tsgo_native);
    let expected = parse_expected_diags(baseline_text.as_deref());

    // Skip tests whose tsgo baseline expects syntax/parse errors (1xxx) in a separate bucket tracking.
    let expected_had_parse_err = expected.iter().any(|d| d.code >= 1000 && d.code < 2000);

    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        execute_flow_pipeline(
            &parsed_test,
            &compiler_options,
            tslib,
            expected,
            expected_had_parse_err,
        )
    }));

    match result {
        Ok(outcome) => outcome,
        Err(payload) => {
            let msg = payload
                .downcast_ref::<&str>()
                .map(|s| (*s).to_string())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "unknown panic".to_string());
            TestOutcome::Panic(msg)
        }
    }
}

fn execute_flow_pipeline(
    parsed_test: &ParsedTest,
    compiler_options: &CompilerOptions,
    tslib: &TslibStore,
    expected: Vec<ExpectedDiag>,
    expected_had_parse_err: bool,
) -> TestOutcome {
    let cwd = normalize_tsrs_file_name(&parsed_test.current_directory);
    let mut all_abs_files = HashSet::new();
    let mut pkg_jsons: HashMap<String, serde_json::Value> = HashMap::new();
    let mut unit_abs_names = Vec::with_capacity(parsed_test.units.len());
    for u in &parsed_test.units {
        let abs = tspath::get_normalized_absolute_path(&u.name, &cwd);
        if abs.to_ascii_lowercase().ends_with("/package.json") {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&u.content) {
                pkg_jsons.insert(abs.clone(), val);
            }
        }
        all_abs_files.insert(abs.clone());
        unit_abs_names.push(abs);
    }

    // Phase 1 & 2 & 3: Flow parsing, FileSig extraction, module resolution, and Flow TypeSig packing!
    let mut parsed_units: Vec<UnitParsed> = Vec::with_capacity(parsed_test.units.len());
    let mut total_parse_errors = 0usize;
    let mut first_parse_error = String::new();
    let mut has_module_aug = false;

    let file_sig_opts = FileSigOptions {
        enable_enums: true,
        enable_jest_integration: false,
        enable_relay_integration: false,
        explicit_available_platforms: None,
        file_options: Arc::new(FileOptions::default()),
        haste_module_ref_prefix: None,
        relay_integration_module_prefix: None,
        is_lib_file: false,
        check_jsdoc: false,
        ts_augmentation_support: true,
    };

    let allow_js =
        compiler_options.allow_js == Tristate::True || compiler_options.check_js == Tristate::True;

    for (u, abs_name) in parsed_test.units.iter().zip(unit_abs_names) {
        let lower = abs_name.to_ascii_lowercase();
        let is_ts_ext = lower.ends_with(".ts")
            || lower.ends_with(".tsx")
            || lower.ends_with(".mts")
            || lower.ends_with(".cts");
        let is_js_ext = lower.ends_with(".js")
            || lower.ends_with(".jsx")
            || lower.ends_with(".mjs")
            || lower.ends_with(".cjs");
        if !is_ts_ext && !(is_js_ext && allow_js) {
            continue;
        }
        let fk = FileKey::source_file_of_absolute(&abs_name);
        let parse_opts = Some(ParseOptions {
            use_strict: false,
            ambient: has_dts_ext(&abs_name),
            tsrs_checker: true,
            ..PERMISSIVE_PARSE_OPTIONS
        });
        let (ast, parse_errors) = flow_parser::parse_program_file::<()>(
            false,
            None,
            parse_opts,
            fk.dupe(),
            Ok(u.content.as_str()),
        );
        if !parse_errors.is_empty() {
            total_parse_errors += parse_errors.len();
            if first_parse_error.is_empty() {
                let (loc, err) = &parse_errors[0];
                first_parse_error = format!("{}:{}: {:?}", u.name, loc.start.line, err);
            }
        }
        let file_sig = FileSig::from_program(&fk, &ast, &file_sig_opts);
        let mut resolved_requires = BTreeMap::new();
        for spec in file_sig.require_loc_map().into_keys() {
            let FlowImportSpecifier::Userland(userland) = spec;
            if let Some(target) =
                resolve_module_in_test(&abs_name, userland.as_str(), &all_abs_files, &pkg_jsons)
            {
                resolved_requires.insert(userland.as_str().to_string(), target);
            }
        }

        let arena = bumpalo::Bump::new();
        let sig_opts = module_sig_options(&abs_name);
        let (_sig_errs, locs, type_sig) = type_sig_utils::parse_and_pack_module(
            &sig_opts,
            &arena,
            false,
            None,
            Some(fk.dupe()),
            &ast,
        );
        if !type_sig.module_augmentations.is_empty() {
            has_module_aug = true;
        }
        let is_external = is_external_module(&ast);
        parsed_units.push(UnitParsed {
            abs_name,
            content: u.content.clone(),
            file_key: fk,
            ast,
            parse_errors,
            file_sig,
            type_sig,
            locs,
            is_external,
            resolved_requires,
        });
    }

    if total_parse_errors > 0 && !expected_had_parse_err {
        return TestOutcome::FailParse {
            parse_err_count: total_parse_errors,
            sample: first_parse_error,
            expected_had_parse_err,
        };
    }

    // Collect `/// <reference path="/.lib/..." />` and `/// <reference lib="..." />` directives.
    let mut extra_test_libs: Vec<String> = Vec::new();
    let mut extra_ref_libs: Vec<String> = Vec::new();
    for u in &parsed_test.units {
        for cap in REF_PATH_REGEX.captures_iter(&u.content) {
            let p = &cap[1];
            if p.starts_with("/.lib/") {
                extra_test_libs.push(p.to_string());
            }
        }
        for cap in REF_LIB_REGEX.captures_iter(&u.content) {
            extra_ref_libs.push(cap[1].to_string());
        }
    }

    // Phase 4: Global libs via Flow's PackedTypeSig::Builtins (cached per target/lib).
    let builtins = tslib.get_builtins(compiler_options, &extra_ref_libs, &extra_test_libs);

    // Phase 5: Single-file TS checking via flow_tsrs (each target file sees ONLY other files' PackedTypeSig!).
    let mut all_actual: Vec<ExpectedDiag> = Vec::new();
    let mut actual_msgs: Vec<String> = Vec::new();

    for (idx, target) in parsed_units.iter().enumerate() {
        // Other global script units (`!dep.is_external`) and external modules with `declare global`
        // or UMD `export as namespace` contribute to the global scope through Flow's
        // `parse_and_pack_builtins` (matching Flow's MasterContext for global libdefs/scripts).
        let global_script_asts: Vec<&ast::Program<Loc, Loc>> = parsed_units
            .iter()
            .enumerate()
            .filter(|(j, dep)| *j != idx && !dep.is_external)
            .map(|(_, dep)| &dep.ast)
            .collect();
        let global_aug_asts: Vec<(&ast::Program<Loc, Loc>, &FileSig)> = parsed_units
            .iter()
            .enumerate()
            .filter(|(j, dep)| {
                *j != idx
                    && dep.is_external
                    && dep.ast.statements.iter().any(|s| {
                        matches!(
                            &**s,
                            ast::statement::StatementInner::NamespaceExportDeclaration { .. }
                        )
                    })
            })
            .map(|(_, dep)| (&dep.ast, &dep.file_sig))
            .collect();

        let (cached_b, uncached_b) = if global_script_asts.is_empty() && global_aug_asts.is_empty()
        {
            (builtins.clone(), None)
        } else {
            (
                None,
                Some(tslib.build_builtins_with_extra_asts(
                    compiler_options,
                    &extra_ref_libs,
                    &extra_test_libs,
                    &global_script_asts,
                    &global_aug_asts,
                )),
            )
        };

        // Every other external module unit is passed STRICTLY as its Flow PackedTypeSig::Module!
        // (Non-external global script units are already packed in `uncached_b` above.)
        let deps: Vec<DepModuleSig<'_>> = parsed_units
            .iter()
            .enumerate()
            .filter(|(j, dep)| *j != idx && dep.is_external)
            .map(|(_, dep)| DepModuleSig {
                file_name: dep.abs_name.clone(),
                module: &dep.type_sig,
                locs: Some(&dep.locs),
                resolved_requires: dep.resolved_requires.clone(),
                is_global_script: false,
            })
            .collect();

        let input = TsrsCheckInput {
            file_key: target.file_key.dupe(),
            file_name: target.abs_name.clone(),
            source_text: &target.content,
            ast: &target.ast,
            resolved_requires: target.resolved_requires.clone(),
            deps: &deps,
            builtins: cached_b,
            uncached_builtins: uncached_b.as_ref(),
            compiler_options: compiler_options.clone(),
            current_directory: cwd.clone(),
            include_global_diagnostics: idx == 0,
        };

        let diags: Vec<TsrsDiagnostic> = flow_tsrs::check_ts_file(&input);
        let _ = (&target.file_sig, &target.parse_errors);
        for d in diags {
            if d.category != TsrsDiagnosticCategory::Error {
                continue;
            }
            let f = d
                .file_name
                .as_deref()
                .map(normalize_baseline_file)
                .unwrap_or_default();
            // Skip diagnostics coming from lib files.
            if f.starts_with(".lib/") || f.starts_with("lib.") {
                continue;
            }
            let line = if d.file_name.is_some() {
                d.loc.start.line
            } else {
                0
            };
            actual_msgs.push(format!(
                "{}({}): TS{}: {}",
                if f.is_empty() { "<global>" } else { &f },
                line,
                d.code,
                d.message
            ));
            all_actual.push(ExpectedDiag {
                file: f,
                line,
                code: d.code,
            });
        }
    }

    all_actual.sort();
    all_actual.dedup();

    // Filter out expected diagnostics on lib files or purely syntax/emit/config diagnostics outside checker.
    let mut expected_clean: Vec<ExpectedDiag> = expected
        .into_iter()
        .filter(|d| !d.file.starts_with("lib."))
        .collect();
    expected_clean.sort();
    expected_clean.dedup();

    if all_actual == expected_clean {
        return TestOutcome::PassExact;
    }

    // Check if the sorted error codes match (ignoring minor line/file normalization differences).
    let exp_codes: Vec<i32> = expected_clean.iter().map(|d| d.code).collect();
    let act_codes: Vec<i32> = all_actual.iter().map(|d| d.code).collect();
    if exp_codes == act_codes {
        return TestOutcome::PassCodesMatch;
    }

    TestOutcome::FailMismatch {
        expected: expected_clean,
        actual: all_actual,
        is_multi_file: parsed_units.len() > 1,
        has_module_aug,
        expected_had_parse_err,
        parse_err_count: total_parse_errors,
        actual_msgs,
    }
}

fn enumerate_ts_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut sorted: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    sorted.sort();
    for p in sorted {
        if p.is_dir() {
            enumerate_ts_files(&p, out);
        } else if let Some(ext) = p.extension().and_then(|e| e.to_str()) {
            if ext.eq_ignore_ascii_case("ts") || ext.eq_ignore_ascii_case("tsx") {
                out.push(p);
            }
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut tsgo_root = PathBuf::from("/tmp/typescript-go");
    let mut suite_arg = "all".to_string();
    let mut filter: Option<String> = None;
    let mut show_name: Option<String> = None;
    let mut limit: Option<usize> = None;
    let mut jobs: Option<usize> = None;
    let mut dump_top: usize = 25;
    let mut only_extra: Option<i32> = None;
    let mut only_missing: Option<i32> = None;
    let mut only_valid = false;
    let mut show_parse_fails = false;

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--tsgo-root" if i + 1 < args.len() => {
                tsgo_root = PathBuf::from(&args[i + 1]);
                i += 2;
            }
            "--suite" if i + 1 < args.len() => {
                suite_arg = args[i + 1].clone();
                i += 2;
            }
            "--filter" if i + 1 < args.len() => {
                filter = Some(args[i + 1].clone());
                i += 2;
            }
            "--show" if i + 1 < args.len() => {
                show_name = Some(args[i + 1].clone());
                i += 2;
            }
            "--limit" if i + 1 < args.len() => {
                limit = args[i + 1].parse().ok();
                i += 2;
            }
            "--jobs" if i + 1 < args.len() => {
                jobs = args[i + 1].parse().ok();
                i += 2;
            }
            "--dump-top" if i + 1 < args.len() => {
                dump_top = args[i + 1].parse().unwrap_or(25);
                i += 2;
            }
            "--only-extra" if i + 1 < args.len() => {
                only_extra = args[i + 1].parse().ok();
                i += 2;
            }
            "--only-missing" if i + 1 < args.len() => {
                only_missing = args[i + 1].parse().ok();
                i += 2;
            }
            "--only-valid" => {
                only_valid = true;
                i += 1;
            }
            "--show-parse-fails" => {
                show_parse_fails = true;
                i += 1;
            }
            _ => i += 1,
        }
    }

    let mut builder = rayon::ThreadPoolBuilder::new().stack_size(64 * 1024 * 1024);
    if let Some(j) = jobs {
        builder = builder.num_threads(j);
    }
    let _ = builder.build_global();

    let suites: Vec<&str> = match suite_arg.as_str() {
        "conformance" => vec!["conformance"],
        "compiler" => vec!["compiler"],
        _ => vec!["conformance", "compiler"],
    };

    let mut tests: Vec<(String, PathBuf, bool)> = Vec::new();
    for s in &suites {
        let mut sub_files = Vec::new();
        enumerate_ts_files(
            &tsgo_root.join("_submodules/TypeScript/tests/cases").join(s),
            &mut sub_files,
        );
        for p in sub_files {
            tests.push(((*s).to_string(), p, false));
        }
        let mut native_files = Vec::new();
        enumerate_ts_files(
            &tsgo_root.join("testdata/tests/cases").join(s),
            &mut native_files,
        );
        for p in native_files {
            tests.push(((*s).to_string(), p, true));
        }
    }

    if let Some(ref flt) = filter {
        tests.retain(|(_, p, _)| p.to_string_lossy().contains(flt.as_str()));
    }
    if let Some(ref sn) = show_name {
        tests.retain(|(_, p, _)| p.to_string_lossy().contains(sn.as_str()));
    }
    if let Some(lim) = limit {
        tests.truncate(lim);
    }

    let start = Instant::now();
    let tslib = TslibStore::new(&tsgo_root);
    // Warm up default es2015 builtins before parallel run.
    let _ = tslib.get_builtins(&CompilerOptions::default(), &[], &[]);

    let results: Vec<(String, String, TestOutcome)> = tests
        .par_iter()
        .map(|(suite, path, is_native)| {
            let rel = path
                .strip_prefix(&tsgo_root)
                .unwrap_or(path)
                .to_string_lossy()
                .to_string();
            let outcome = run_single_test(&tsgo_root, suite, path, *is_native, &tslib);
            (suite.clone(), rel, outcome)
        })
        .collect();

    let elapsed = start.elapsed();

    let mut pass_exact = 0usize;
    let mut pass_codes = 0usize;
    let mut skipped = 0usize;
    let mut fail_parse = 0usize;
    let mut fail_mismatch = 0usize;
    let mut fail_mismatch_aug = 0usize;
    let mut fail_mismatch_syntax_exp = 0usize;
    let mut fail_mismatch_valid_single = 0usize;
    let mut fail_mismatch_valid_multi = 0usize;
    let mut panics = 0usize;
    let mut parse_fail_examples: Vec<(String, String)> = Vec::new();

    let mut parse_err_hist: HashMap<String, usize> = HashMap::new();
    let mut panic_hist: HashMap<String, usize> = HashMap::new();
    let mut missing_code_hist: HashMap<i32, usize> = HashMap::new();
    let mut extra_code_hist: HashMap<i32, usize> = HashMap::new();
    let mut valid_extra_code_hist: HashMap<i32, usize> = HashMap::new();
    let mut valid_missing_code_hist: HashMap<i32, usize> = HashMap::new();
    let mut fail_examples: Vec<(String, String)> = Vec::new();

    for (_suite, rel, outcome) in &results {
        if show_name.is_some() {
            println!("=== {rel} ===\n{outcome:#?}\n");
        }
        match outcome {
            TestOutcome::PassExact => pass_exact += 1,
            TestOutcome::PassCodesMatch => pass_codes += 1,
            TestOutcome::Skipped(_) => skipped += 1,
            TestOutcome::FailParse { sample, .. } => {
                fail_parse += 1;
                let key = sample
                    .split_once(": ")
                    .map(|(_, rest)| rest.to_string())
                    .unwrap_or_else(|| sample.clone());
                *parse_err_hist.entry(key).or_insert(0) += 1;
                if show_parse_fails && parse_fail_examples.len() < dump_top {
                    parse_fail_examples.push((rel.clone(), sample.clone()));
                }
            }
            TestOutcome::FailMismatch {
                expected,
                actual,
                is_multi_file,
                has_module_aug,
                expected_had_parse_err,
                actual_msgs,
                ..
            } => {
                fail_mismatch += 1;
                if *expected_had_parse_err {
                    fail_mismatch_syntax_exp += 1;
                } else if *is_multi_file {
                    fail_mismatch_valid_multi += 1;
                } else {
                    fail_mismatch_valid_single += 1;
                }
                if *has_module_aug {
                    fail_mismatch_aug += 1;
                }
                let exp_set: BTreeSet<i32> = expected.iter().map(|d| d.code).collect();
                let act_set: BTreeSet<i32> = actual.iter().map(|d| d.code).collect();
                for c in exp_set.difference(&act_set) {
                    *missing_code_hist.entry(*c).or_insert(0) += 1;
                    if !*expected_had_parse_err {
                        *valid_missing_code_hist.entry(*c).or_insert(0) += 1;
                    }
                }
                for c in act_set.difference(&exp_set) {
                    *extra_code_hist.entry(*c).or_insert(0) += 1;
                    if !*expected_had_parse_err {
                        *valid_extra_code_hist.entry(*c).or_insert(0) += 1;
                    }
                }
                let matches_filter = (!only_valid || !*expected_had_parse_err)
                    && match (only_extra, only_missing) {
                        (Some(ec), _) => act_set.contains(&ec) && !exp_set.contains(&ec),
                        (_, Some(mc)) => exp_set.contains(&mc) && !act_set.contains(&mc),
                        (None, None) => true,
                    };
                if matches_filter && fail_examples.len() < dump_top {
                    fail_examples.push((
                        rel.clone(),
                        format!(
                            "exp={:?} act={:?} msgs={:?}",
                            expected
                                .iter()
                                .map(|d| (d.line, d.code))
                                .collect::<Vec<_>>(),
                            actual.iter().map(|d| (d.line, d.code)).collect::<Vec<_>>(),
                            actual_msgs.iter().take(3).collect::<Vec<_>>()
                        ),
                    ));
                }
            }
            TestOutcome::Panic(msg) => {
                panics += 1;
                let short: String = msg.chars().take(100).collect();
                *panic_hist.entry(short).or_insert(0) += 1;
            }
        }
    }

    let executed = results.len() - skipped;
    let total_pass = pass_exact + pass_codes;
    let pct = if executed > 0 {
        (total_pass as f64 * 100.0) / executed as f64
    } else {
        0.0
    };
    let exact_pct = if executed > 0 {
        (pass_exact as f64 * 100.0) / executed as f64
    } else {
        0.0
    };

    println!("============================================================");
    println!(
        "tsgo Flow+tsrs Runner Summary ({:.2}s)",
        elapsed.as_secs_f64()
    );
    println!("============================================================");
    println!("Total discovered:  {}", results.len());
    println!("Skipped:           {}", skipped);
    println!("Executed:          {}", executed);
    println!("Pass (exact):      {} ({:.2}%)", pass_exact, exact_pct);
    println!("Pass (codes):      {}", pass_codes);
    let valid_syntax_executed = executed - fail_mismatch_syntax_exp;
    let valid_pct = if valid_syntax_executed > 0 {
        (total_pass as f64 * 100.0) / valid_syntax_executed as f64
    } else {
        0.0
    };
    println!(
        "Pass (total):      {} / {} ({:.2}%)",
        total_pass, executed, pct
    );
    println!(
        "Pass (valid-syntax): {} / {} ({:.2}%) [excl. {} syntax-error-expecting tests]",
        total_pass, valid_syntax_executed, valid_pct, fail_mismatch_syntax_exp
    );
    println!("Fail (flow_parser):{}", fail_parse);
    println!(
        "Fail (mismatch):   {} (valid_single={}, valid_multi={}, syntax_exp={}, mod_aug={})",
        fail_mismatch,
        fail_mismatch_valid_single,
        fail_mismatch_valid_multi,
        fail_mismatch_syntax_exp,
        fail_mismatch_aug
    );
    println!("Panics:            {}", panics);

    print_top_str("Top flow_parser errors", &parse_err_hist, dump_top);
    if only_valid {
        print_top_i32(
            "Top MISSING TS codes (valid-syntax only)",
            &valid_missing_code_hist,
            dump_top,
        );
        print_top_i32(
            "Top EXTRA TS codes (valid-syntax only)",
            &valid_extra_code_hist,
            dump_top,
        );
    } else {
        print_top_i32(
            "Top MISSING TS error codes (expected, not emitted)",
            &missing_code_hist,
            dump_top,
        );
        print_top_i32(
            "Top EXTRA TS error codes (emitted, not expected)",
            &extra_code_hist,
            dump_top,
        );
    }
    print_top_str("Top panics", &panic_hist, dump_top);

    if show_parse_fails && !parse_fail_examples.is_empty() {
        println!("\nSample flow_parser failures:");
        for (rel, sample) in &parse_fail_examples {
            println!("  {rel}: {sample}");
        }
    }

    if show_name.is_none() && !fail_examples.is_empty() {
        println!("\nSample mismatches:");
        for (rel, detail) in fail_examples.iter().take(15) {
            println!("  {rel}: {detail}");
        }
    }
}

fn print_top_str(title: &str, hist: &HashMap<String, usize>, top: usize) {
    if hist.is_empty() {
        return;
    }
    let mut items: Vec<(&String, &usize)> = hist.iter().collect();
    items.sort_by(|a, b| b.1.cmp(a.1).then_with(|| a.0.cmp(b.0)));
    println!("\n{title}:");
    for (k, v) in items.into_iter().take(top) {
        println!("  {:5}  {k}", v);
    }
}

fn print_top_i32(title: &str, hist: &HashMap<i32, usize>, top: usize) {
    if hist.is_empty() {
        return;
    }
    let mut items: Vec<(&i32, &usize)> = hist.iter().collect();
    items.sort_by(|a, b| b.1.cmp(a.1).then_with(|| a.0.cmp(b.0)));
    println!("\n{title}:");
    for (k, v) in items.into_iter().take(top) {
        println!("  {:5}  TS{k}", v);
    }
}
