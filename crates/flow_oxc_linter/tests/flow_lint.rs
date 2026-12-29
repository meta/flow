/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Integration tests for Flow-forked `flow_oxc_linter`.

use std::path::Path;
use std::sync::Arc;

use flow_oxc_allocator::Allocator;
use flow_oxc_linter::AllowWarnDeny;
use flow_oxc_linter::ConfigStore;
use flow_oxc_linter::ConfigStoreBuilder;
use flow_oxc_linter::ContextSubHost;
use flow_oxc_linter::ContextSubHostOptions;
use flow_oxc_linter::ExternalPluginStore;
use flow_oxc_linter::LintFilter;
use flow_oxc_linter::LintOptions;
use flow_oxc_linter::LintPlugins;
use flow_oxc_linter::Linter;
use flow_oxc_linter::ModuleRecord;
use flow_oxc_parser::ParseOptions;
use flow_oxc_parser::Source;
use flow_oxc_semantic::SemanticBuilder;
use flow_oxc_span::SourceType;

fn lint_flow(
    source: &str,
    plugins: LintPlugins,
    filters: &[(AllowWarnDeny, &'static str)],
) -> Vec<String> {
    lint_flow_path("test.js", source, plugins, filters)
}

fn lint_flow_path(
    filename: &str,
    source: &str,
    plugins: LintPlugins,
    filters: &[(AllowWarnDeny, &'static str)],
) -> Vec<String> {
    let allocator = Allocator::default();
    let path = Path::new(filename);
    let source_type = SourceType::from_path(path).unwrap_or_else(|_| SourceType::mjs());
    let parsed =
        Source::from_str(source, source_type, &allocator).parse_with_options(ParseOptions {
            build_module_record: true,
            ..ParseOptions::default()
        });
    assert!(
        parsed.diagnostics.is_empty(),
        "unexpected parse errors: {:?}",
        parsed.diagnostics
    );

    let semantic_ret = SemanticBuilder::new_linter().build(&parsed.program);
    assert!(
        semantic_ret.diagnostics.is_empty(),
        "unexpected semantic errors: {:?}",
        semantic_ret.diagnostics
    );

    let module_record = Arc::new(ModuleRecord::new(
        path,
        parsed
            .module_record
            .as_ref()
            .expect("module record should be built"),
        &semantic_ret.semantic,
    ));
    let sub_host = ContextSubHost::new(
        semantic_ret.semantic,
        module_record,
        0,
        ContextSubHostOptions::default(),
    );

    let mut builder = ConfigStoreBuilder::default().and_builtin_plugins(plugins, true);
    let parsed_filters: Vec<LintFilter> = filters
        .iter()
        .map(|&(severity, name)| LintFilter::new(severity, name).expect("valid lint filter"))
        .collect();
    builder = builder.with_filters(&parsed_filters);

    let mut external_plugin_store = ExternalPluginStore::new(false);
    let config = ConfigStore::new(
        builder
            .build(&mut external_plugin_store)
            .expect("config should build"),
        Default::default(),
        external_plugin_store,
    );
    let linter = Linter::new(LintOptions::default(), config, None);
    let messages = linter.run(path, vec![sub_host], &allocator);
    messages
        .into_iter()
        .map(|m| {
            m.error
                .code
                .number
                .as_ref()
                .map_or_else(|| m.error.message.to_string(), |c| c.to_string())
        })
        .collect()
}

#[test]
fn flow_component_rules_of_hooks() {
    let ok = "// @flow\n\
        import { useState } from 'react';\n\
        component Counter(initial: number) {\n\
            const [count, setCount] = useState(initial);\n\
            return <button onClick={() => setCount(count + 1)}>{count}</button>;\n\
        }\n\
        export default Counter;\n";
    let diags = lint_flow(
        ok,
        LintPlugins::REACT,
        &[
            (AllowWarnDeny::Allow, "all"),
            (AllowWarnDeny::Deny, "react/rules-of-hooks"),
        ],
    );
    assert!(diags.is_empty(), "expected no diagnostics, got {diags:?}");

    let async_bad = "// @flow\n\
        import { useEffect } from 'react';\n\
        async component Bad() {\n\
            useEffect(() => {}, []);\n\
            return <div />;\n\
        }\n\
        export default Bad;\n";
    let diags = lint_flow(
        async_bad,
        LintPlugins::REACT,
        &[
            (AllowWarnDeny::Allow, "all"),
            (AllowWarnDeny::Deny, "react/rules-of-hooks"),
        ],
    );
    assert_eq!(
        diags.len(),
        1,
        "expected async component hook error: {diags:?}"
    );
}

#[test]
fn flow_match_no_unreachable() {
    let source = "// @flow\n\
        function f(x: number): number {\n\
            match (x) {\n\
                1 => { return 1; }\n\
                _ => { return 2; }\n\
                2 => { console.log('dead arm'); }\n\
            }\n\
            console.log('dead after');\n\
        }\n\
        export default f;\n";
    let diags = lint_flow(
        source,
        LintPlugins::ESLINT,
        &[
            (AllowWarnDeny::Allow, "all"),
            (AllowWarnDeny::Deny, "no-unreachable"),
        ],
    );
    assert_eq!(
        diags.len(),
        2,
        "expected 2 unreachable diagnostics: {diags:?}"
    );
}

#[test]
fn flow_declare_function_no_redeclare() {
    let source = "// @flow\n\
        declare function foo(x: number): number;\n\
        declare function foo(x: string): string;\n\
        export { foo };\n";
    let diags = lint_flow(
        source,
        LintPlugins::ESLINT,
        &[
            (AllowWarnDeny::Allow, "all"),
            (AllowWarnDeny::Deny, "no-redeclare"),
        ],
    );
    assert!(
        diags.is_empty(),
        "expected no redeclare errors, got {diags:?}"
    );
}

#[test]
fn flow_unused_vars_and_expressions() {
    let source = "// @flow\n\
        declare class Ambient { (x: number): string; }\n\
        opaque type Used = string;\n\
        export function f(x: Used): number {\n\
            (match (x) { 'a' => doWork(), _ => doOther() });\n\
            doWork() as void;\n\
            1 as number;\n\
            return 1;\n\
        }\n\
        function doWork(): void {}\n\
        function doOther(): void {}\n";
    let diags = lint_flow(
        source,
        LintPlugins::ESLINT,
        &[
            (AllowWarnDeny::Allow, "all"),
            (AllowWarnDeny::Deny, "no-unused-vars"),
            (AllowWarnDeny::Deny, "no-unused-expressions"),
        ],
    );
    assert_eq!(diags, vec!["no-unused-expressions"], "got {diags:?}");
}

#[test]
fn flow_class_elements_and_exports() {
    let source = "// @flow\n\
        export class WithIndexer {\n\
            static x: number = 1;\n\
            [string]: number;\n\
        }\n\
        export default component DefaultComp() {\n\
            return <div />;\n\
        }\n";
    let diags = lint_flow(
        source,
        LintPlugins::UNICORN | LintPlugins::TYPESCRIPT,
        &[
            (AllowWarnDeny::Allow, "all"),
            (AllowWarnDeny::Deny, "unicorn/no-static-only-class"),
            (
                AllowWarnDeny::Deny,
                "typescript/explicit-module-boundary-types",
            ),
        ],
    );
    assert!(diags.is_empty(), "expected no diagnostics, got {diags:?}");
}

#[test]
fn flow_disable_directive_and_jsx_lang() {
    let source = "// @flow\n\
        // oxlint-disable-next-line no-debugger\n\
        debugger;\n\
        export const good = <html lang='en-US' />;\n\
        export const bad = <html lang='zz-LL' />;\n";
    let diags = lint_flow(
        source,
        LintPlugins::ESLINT | LintPlugins::JSX_A11Y,
        &[
            (AllowWarnDeny::Allow, "all"),
            (AllowWarnDeny::Deny, "no-debugger"),
            (AllowWarnDeny::Deny, "jsx-a11y/lang"),
        ],
    );
    assert_eq!(diags, vec!["lang"], "got {diags:?}");
}

#[test]
fn flow_match_no_unreachable_without_other_terminators() {
    let empty_match = "// @flow\n\
        match (x) {}\n\
        foo();\n";
    let diags = lint_flow(
        empty_match,
        LintPlugins::ESLINT,
        &[
            (AllowWarnDeny::Allow, "all"),
            (AllowWarnDeny::Deny, "no-unreachable"),
        ],
    );
    assert_eq!(diags, vec!["no-unreachable"], "got {diags:?}");
}

#[test]
fn flow_component_exhaustive_deps_and_only_export_components() {
    let missing_dep = "// @flow\n\
        import { useEffect } from 'react';\n\
        component App(x: number) {\n\
            useEffect(() => { console.log(x); }, []);\n\
            return <div />;\n\
        }\n\
        export default App;\n";
    let diags = lint_flow(
        missing_dep,
        LintPlugins::REACT,
        &[
            (AllowWarnDeny::Allow, "all"),
            (AllowWarnDeny::Deny, "react/exhaustive-deps"),
        ],
    );
    assert_eq!(diags, vec!["exhaustive-deps"], "got {diags:?}");

    let default_export = "// @flow\n\
        export default component App() { return <div />; }\n";
    let diags = lint_flow_path(
        "App.jsx",
        default_export,
        LintPlugins::REACT,
        &[
            (AllowWarnDeny::Allow, "all"),
            (AllowWarnDeny::Deny, "react/only-export-components"),
        ],
    );
    assert!(diags.is_empty(), "expected no diagnostics, got {diags:?}");

    let mixed_export = "// @flow\n\
        export const x = 1;\n\
        export component App() { return <div />; }\n";
    let diags = lint_flow_path(
        "App.jsx",
        mixed_export,
        LintPlugins::REACT,
        &[
            (AllowWarnDeny::Allow, "all"),
            (AllowWarnDeny::Deny, "react/only-export-components"),
        ],
    );
    assert_eq!(diags, vec!["only-export-components"], "got {diags:?}");
}

#[test]
fn flow_hook_react_compiler_purity_and_declare_opaque_type() {
    let impure_hook = "// @flow\n\
        export hook useRandom(): number {\n\
            return Math.random();\n\
        }\n";
    let diags = lint_flow(
        impure_hook,
        LintPlugins::REACT,
        &[
            (AllowWarnDeny::Allow, "all"),
            (AllowWarnDeny::Deny, "react/purity"),
        ],
    );
    assert_eq!(diags, vec!["purity"], "got {diags:?}");

    let ambient_opaque = "// @flow\n\
        declare opaque type UnusedOpaque;\n";
    let diags = lint_flow(
        ambient_opaque,
        LintPlugins::ESLINT,
        &[
            (AllowWarnDeny::Allow, "all"),
            (AllowWarnDeny::Deny, "no-unused-vars"),
        ],
    );
    assert!(diags.is_empty(), "expected no diagnostics, got {diags:?}");
}
