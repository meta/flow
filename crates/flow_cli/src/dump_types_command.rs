/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use clap::Parser;
use flow_command_utils::cli::BaseFlagsArgs;
use flow_command_utils::cli::ClapCommand;
use flow_command_utils::cli::ConnectAndJsonFlagsArgs;
use flow_command_utils::cli::PathFlagArgs;
use flow_command_utils::cli::RootFlagArgs;
use flow_command_utils::cli::StripRootFlagArgs;
use flow_command_utils::cli::Visibility;
use flow_command_utils::cli::WaitForFilesystemFlagArgs;
use flow_command_utils::cli::WaitForRecheckFlagArgs;
use flow_common::dump_types_document::DocumentOptions;
use flow_common::for_tool_options::ForToolLayout;
use flow_common_errors::error_utils;
use flow_server_env::server_prot;

// ***********************************************************************
// flow dump-types command
// ***********************************************************************

#[derive(Parser, Debug)]
#[command(
    name = "dump-types",
    about = "Outputs types for every expression in the file",
    after_help = "e.g. flow dump-types foo.js\nor   flow dump-types < foo.js"
)]
struct Args {
    #[command(flatten)]
    base: BaseFlagsArgs,

    #[command(flatten)]
    connect_and_json: ConnectAndJsonFlagsArgs,

    #[command(flatten)]
    root: RootFlagArgs,

    #[command(flatten)]
    strip_root: StripRootFlagArgs,

    #[command(flatten)]
    path: PathFlagArgs,

    #[command(flatten)]
    wait_for_recheck: WaitForRecheckFlagArgs,

    #[command(flatten)]
    wait_for_filesystem: WaitForFilesystemFlagArgs,

    /// Evaluate type destructors where possible, including in --for-tool output. Leaves $ReactDeepReadOnly unevaluated
    #[arg(long = "evaluate-type-destructors")]
    evaluate_type_destructors: bool,

    /// Print each type as JSON for programs to read: the type as Flow's checker represents it, cut off below DEPTH levels of nesting (default 10)
    #[arg(long = "for-tool", num_args = 0..=1, value_name = "DEPTH")]
    for_tool: Option<Option<i32>>,

    /// Print each repeated type larger than N bytes (default 256) once, in a shared $defs table, and refer to it elsewhere. Types stay strings of JSON unless --json-direct is given. With --graph, N is ignored. Requires --for-tool and --json
    #[arg(long, num_args = 0..=1, default_missing_value = "256", value_name = "N")]
    dedup: Option<i32>,

    /// Print the same $defs/$ref format as --dedup, but with every type printed once and no depth limit, so refs can form cycles. The same source tree prints the same bytes: the dump waits for a running recheck to finish, and fails a file whose check runs out of time. Requires --for-tool and --json, and cannot be combined with a --for-tool DEPTH or --wait-for-recheck false
    #[arg(long)]
    graph: bool,

    /// With --graph, how many types a file may have (default 1000000); a file that has more fails. Requires --graph
    #[arg(long = "graph-node-cap")]
    graph_node_cap: Option<i32>,

    /// Print each type as a JSON value rather than as a string of JSON, in an object whose "schema" field says so. Requires --for-tool and --json
    #[arg(long = "json-direct")]
    json_direct: bool,

    /// Always print an object whose "schema" field lists every option that shapes the output, even where the output would otherwise be a plain array. Readers that expect the plain array cannot read it. Requires --for-tool and --json
    #[arg(long = "force-schema")]
    force_schema: bool,

    #[arg(value_name = "FILE")]
    file: Option<String>,
}

fn types_to_json(
    file_content: Option<&String>,
    strip_root: Option<&str>,
    document: DocumentOptions,
    types: &[(flow_parser::loc::Loc, String)],
) -> Result<serde_json::Value, serde_json::Error> {
    let offset_table =
        file_content.map(|s| flow_parser::offset_utils::OffsetTable::make(s.as_str()));
    let entries = types
        .iter()
        .map(|(loc, t)| {
            let mut json = serde_json::Map::new();
            json.insert("type".to_string(), document.type_value(t)?);
            json.insert("reasons".to_string(), serde_json::Value::Array(vec![]));
            json.insert(
                "loc".to_string(),
                flow_common::reason::json_of_loc(strip_root, false, offset_table.as_ref(), loc),
            );
            json.extend(error_utils::deprecated_json_props_of_loc(strip_root, loc));
            Ok(serde_json::Value::Object(json))
        })
        .collect::<Result<_, _>>()?;
    Ok(serde_json::Value::Array(entries))
}

fn handle_response(
    types: Vec<(flow_parser::loc::Loc, String)>,
    defs: Option<String>,
    json: bool,
    document: DocumentOptions,
    file_content: Option<&String>,
    pretty: bool,
    strip_root: Option<&str>,
) {
    if json {
        // The server produced both the types and `$defs`, so a parse failure is unreachable in
        // practice; report it rather than emit a wrong shape.
        let types_json = match types_to_json(file_content, strip_root, document, &types) {
            Ok(types_json) => types_json,
            Err(err) => {
                eprintln!("dump-types: could not parse a type as JSON: {err}");
                return;
            }
        };
        let defs_json = match defs.map(|defs| serde_json::from_str(&defs)).transpose() {
            Ok(defs_json) => defs_json,
            Err(err) => {
                eprintln!("dump-types: could not re-parse $defs: {err}");
                return;
            }
        };
        flow_hh_json::print_json_endline(pretty, &document.document(types_json, defs_json));
    } else {
        let out = types
            .into_iter()
            .map(|(loc, ty)| {
                format!(
                    "{}: {}",
                    flow_common::reason::string_of_loc(strip_root, &loc),
                    ty
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        println!("{}", out);
    }
}

fn handle_error(
    err: String,
    file_content: Option<&String>,
    json: bool,
    document: DocumentOptions,
    pretty: bool,
    strip_root: Option<&str>,
    for_tool: Option<ForToolLayout>,
) {
    if json {
        flow_hh_json::prerr_json_endline(
            pretty,
            &serde_json::json!({
                "error": err,
            }),
        );
        // Also output an empty payload on stdout, for JSON parsers. It has to keep the shape the
        // caller asked for, so a `--dedup` or `--graph` consumer is not handed a bare array on the
        // error path.
        let empty_defs = match for_tool {
            Some(ForToolLayout::Tree {
                dedup_threshold: Some(_),
                ..
            })
            | Some(ForToolLayout::Graph { .. }) => Some("{}".to_owned()),
            Some(ForToolLayout::Tree {
                dedup_threshold: None,
                ..
            })
            | None => None,
        };
        handle_response(
            vec![],
            empty_defs,
            json,
            document,
            file_content,
            pretty,
            strip_root,
        );
    } else {
        eprintln!("{}", err);
    }
}

/// Which of `dump-types`' modifiers an invocation passed, and what they modify.
struct Modifiers {
    for_tool: bool,
    /// `--for-tool` was given a DEPTH rather than taking the default.
    for_tool_depth: bool,
    json: bool,
    dedup: bool,
    graph_node_cap: bool,
    document: DocumentOptions,
    wait_for_recheck: Option<bool>,
    path: bool,
    file: bool,
}

/// Exits with a usage error naming the first modifier that would be ignored.
fn reject_inapplicable_modifiers(m: &Modifiers) {
    // Each shapes the `--for-tool --json` payload, and only that.
    let for_tool_json_modifiers = [
        ("--dedup", m.dedup),
        ("--graph", m.document.graph),
        ("--json-direct", m.document.json_direct),
        ("--force-schema", m.document.force_schema),
    ];
    if !(m.for_tool && m.json)
        && let Some((flag, _)) = for_tool_json_modifiers.iter().find(|(_, used)| *used)
    {
        let missing = [("--for-tool", m.for_tool), ("--json", m.json)]
            .into_iter()
            .filter(|(_, present)| !present)
            .map(|(flag, _)| flag)
            .collect::<Vec<_>>();
        usage_error(&format!("{flag} requires {}", missing.join(" and ")));
    }
    if m.document.graph && m.for_tool_depth {
        usage_error("--graph has no depth limit, so it cannot be combined with a --for-tool DEPTH");
    }
    if m.graph_node_cap && !m.document.graph {
        usage_error("--graph-node-cap requires --graph");
    }
    if m.document.graph && m.wait_for_recheck == Some(false) {
        usage_error(
            "--graph waits for a running recheck, so it cannot be combined with --wait-for-recheck false",
        );
    }
    if m.path && m.file {
        usage_error("--path applies only to a file read from stdin, not to a FILE argument");
    }
}

fn usage_error(msg: &str) -> ! {
    flow_common_exit_status::exit_with_msg(
        flow_common_exit_status::FlowExitStatus::CommandlineUsageError,
        &format!("dump-types: {msg}"),
    )
}

fn main(args: Args) {
    let base_flags = args.base.into_base_flags();
    let flowconfig_name = base_flags.flowconfig_name;
    let (connect_flags, json_flag, pretty) = args.connect_and_json.into_connect_and_json();
    let root_arg = args.root.root;
    let strip_root = args.strip_root.strip_root;
    let path = args.path.path;
    let wait_for_recheck = args.wait_for_recheck.wait_for_recheck;
    let evaluate_type_destructors = args.evaluate_type_destructors;
    let for_tool_depth = matches!(args.for_tool, Some(Some(_)));
    let for_tool = args.for_tool.map(|depth| depth.unwrap_or(10));
    let graph = args.graph;
    let graph_node_cap: Option<usize> = args.graph_node_cap.map(|n| n.max(0) as usize);
    // Opt-in: without it the output shape is exactly what it has always been.
    let dedup_threshold: Option<usize> = args.dedup.map(|n| n.max(0) as usize);
    let filename = args.file;

    let document = DocumentOptions {
        json_direct: args.json_direct,
        force_schema: args.force_schema,
        graph,
    };

    let json = json_flag || pretty;

    reject_inapplicable_modifiers(&Modifiers {
        for_tool: for_tool.is_some(),
        for_tool_depth,
        json,
        dedup: dedup_threshold.is_some(),
        graph_node_cap: graph_node_cap.is_some(),
        document,
        wait_for_recheck,
        path: path.is_some(),
        file: filename.is_some(),
    });
    let for_tool = for_tool.map(|depth| {
        if graph {
            ForToolLayout::Graph {
                node_cap: graph_node_cap.unwrap_or(ForToolLayout::DEFAULT_GRAPH_NODE_CAP),
            }
        } else {
            ForToolLayout::Tree {
                depth,
                dedup_threshold,
            }
        }
    });
    let file = flow_command_utils::get_file_from_filename_or_stdin(
        "dump-types",
        filename.as_deref(),
        path.as_deref(),
    );
    let file_content = file.content_of_file_input().ok();
    let root = flow_command_utils::guess_root(
        &flowconfig_name,
        match root_arg.as_deref() {
            Some(root) => Some(root),
            None => file.path_of_file_input(),
        },
    );
    let strip_root = if strip_root {
        Some(root.to_string_lossy().to_string())
    } else {
        None
    };
    let request = server_prot::request::Command::DUMP_TYPES {
        input: file,
        evaluate_type_destructors,
        for_tool,
        wait_for_recheck,
        wait_for_filesystem: args.wait_for_filesystem.timeout(),
    };
    let response = flow_command_utils::connect_and_make_request(
        &flowconfig_name,
        &connect_flags,
        &root,
        &request,
    );
    match response {
        server_prot::response::Response::DUMP_TYPES(Err(err)) => {
            handle_error(
                err,
                file_content.as_ref(),
                json,
                document,
                pretty,
                strip_root.as_deref(),
                for_tool,
            );
        }
        server_prot::response::Response::DUMP_TYPES(Ok((response, defs))) => {
            handle_response(
                response,
                defs,
                json,
                document,
                file_content.as_ref(),
                pretty,
                strip_root.as_deref(),
            );
        }
        response => {
            flow_command_utils::failwith_bad_response(&request, &response);
        }
    }
}

pub(crate) fn command() -> ClapCommand {
    ClapCommand::new(Visibility::Internal, main)
}
