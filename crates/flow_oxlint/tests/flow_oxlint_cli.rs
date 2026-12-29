/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! End-to-end CLI tests for `flow_oxlint`.

use std::fs;
use std::process::ExitCode;
use std::process::Termination;

use flow_oxlint::cli::CliRunner;
use flow_oxlint::cli::lint_command;

fn run_cli(cwd: &std::path::Path, args: &[&str]) -> (ExitCode, String, String) {
    let command = lint_command()
        .run_inner(args)
        .expect("CLI args should parse");
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let result = CliRunner::new(command, None)
        .with_cwd(cwd.to_path_buf())
        .run(&mut stdout, &mut stderr);
    (
        result.report(),
        String::from_utf8(stdout).expect("utf-8 stdout"),
        String::from_utf8(stderr).expect("utf-8 stderr"),
    )
}

#[test]
fn cli_lints_flow_component_and_respects_filter_order() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file = dir.path().join("App.js");
    fs::write(
        &file,
        "// @flow\n\
        import { useState } from 'react';\n\
        opaque type ID = string;\n\
        export component App(id: ID) {\n\
            const [count, setCount] = useState(0);\n\
            debugger;\n\
            return <button onClick={() => setCount(count + 1)}>{id}:{count}</button>;\n\
        }\n",
    )
    .expect("write App.js");
    let path_str = file.to_str().expect("utf-8 path");

    // Default + react plugin catches `no-debugger` (exits failure) without flagging Flow component hooks.
    let (code, stdout, _stderr) = run_cli(
        dir.path(),
        &[
            "--react-plugin",
            "-D",
            "no-debugger",
            "-f",
            "json",
            path_str,
        ],
    );
    assert_eq!(code, ExitCode::FAILURE, "stdout:\n{stdout}");
    let json: serde_json::Value = serde_json::from_str(&stdout).expect("valid json output");
    let diags = json["diagnostics"].as_array().expect("diagnostics array");
    assert_eq!(diags.len(), 1, "expected only no-debugger: {stdout}");
    assert_eq!(diags[0]["code"], "eslint(no-debugger)");

    // Left-to-right filter ordering: `-D no-debugger -A no-debugger` allows it -> exit success.
    let (code, stdout, _stderr) = run_cli(
        dir.path(),
        &[
            "--react-plugin",
            "-D",
            "no-debugger",
            "-A",
            "no-debugger",
            "-f",
            "json",
            path_str,
        ],
    );
    assert_eq!(code, ExitCode::SUCCESS, "stdout:\n{stdout}");
}

#[test]
fn cli_supports_jsonc_config_and_rules_listing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let config = dir.path().join(".oxlintrc.jsonc");
    fs::write(
        &config,
        "{\n\
            // Comment in JSONC config\n\
            \"rules\": {\n\
                \"no-debugger\": \"error\",\n\
            }\n\
        }\n",
    )
    .expect("write config");
    let file = dir.path().join("clean.js");
    fs::write(
        &file,
        "// @flow\n\
        export function f(x: number): number {\n\
            match (x) {\n\
                1 => { return 10; }\n\
                _ => { return 20; }\n\
            }\n\
        }\n",
    )
    .expect("write clean.js");

    let (code, stdout, _stderr) = run_cli(
        dir.path(),
        &[
            "-c",
            config.to_str().expect("utf-8 config path"),
            file.to_str().expect("utf-8 file path"),
        ],
    );
    assert_eq!(code, ExitCode::SUCCESS, "stdout:\n{stdout}");

    let (code, stdout, _stderr) = run_cli(dir.path(), &["--rules"]);
    assert_eq!(code, ExitCode::SUCCESS);
    assert!(
        stdout.contains("no-debugger"),
        "rules output missing no-debugger"
    );
}
