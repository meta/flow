/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use clap::Args;
use clap::Parser;
use clap::Subcommand;
use flow_command_utils::cli::BaseFlagsArgs;
use flow_command_utils::cli::ClapCommand;
use flow_command_utils::cli::ConnectAndJsonFlagsArgs;
use flow_command_utils::cli::FromFlagArgs;
use flow_command_utils::cli::PathFlagArgs;
use flow_command_utils::cli::RootFlagArgs;
use flow_command_utils::cli::StripRootFlagArgs;
use flow_command_utils::cli::Visibility;
use flow_command_utils::cli::WaitForRecheckFlagArgs;
use flow_parser::loc::LOC_NONE;
use flow_parser::loc::Loc;
use flow_server_env::server_prot;

const INSPECT_TYPES_DOC: &str = "Shows the hover type at each `// ^?` comment in a file";
const UNPACK_DOCS_DOC: &str = "Writes the Flow docs bundled into this binary to a directory";

#[derive(Parser, Debug)]
#[command(
    name = "agent-helper",
    about = "Commands for coding agents working with Flow"
)]
struct CliArgs {
    #[command(subcommand)]
    subcommand: AgentHelperSubcommand,
}

#[derive(Subcommand, Debug)]
enum AgentHelperSubcommand {
    #[command(
        name = "inspect-types",
        about = INSPECT_TYPES_DOC,
        after_help = "\
Each `// ^?` comment queries the column its `^` points at on the line above.

e.g. flow agent-helper inspect-types --reason \"why is x any\" foo.js
or   flow agent-helper inspect-types --reason \"why is x any\" < foo.js"
    )]
    InspectTypes(InspectTypesArgs),

    #[command(
        name = "unpack-docs",
        about = UNPACK_DOCS_DOC,
        after_help = "Creates DIR if needed and overwrites any docs already in it."
    )]
    UnpackDocs(UnpackDocsArgs),
}

#[derive(Args, Debug)]
struct InspectTypesArgs {
    /// Why you are running this command (required, used by logging)
    #[arg(long)]
    reason: String,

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

    /// Also show where each queried value was refined
    #[arg(long = "show-refinements")]
    show_refinements: bool,

    /// Also show what invalidated each queried value's refinements
    #[arg(long = "show-invalidations")]
    show_invalidations: bool,

    #[arg(value_name = "FILE")]
    file: Option<String>,
}

#[derive(Args, Debug)]
struct UnpackDocsArgs {
    /// Why you are running this command (required, used by logging)
    #[arg(long)]
    reason: String,

    #[command(flatten)]
    _from: FromFlagArgs,

    #[arg(value_name = "DIR")]
    dir: String,
}

fn set_reason(reason: String) {
    if reason.trim().is_empty() {
        flow_command_utils::die_bad_args("--reason must not be empty");
    }
    flow_event_logger::set_reason(Some(reason));
}

// A query that matched nothing has no type loc, so report where the `^` pointed.
fn string_of_query_loc(strip_root: Option<&str>, cursor_loc: &Loc, type_loc: &Loc) -> String {
    if *type_loc != LOC_NONE {
        return flow_common::reason::string_of_loc(strip_root, type_loc);
    }
    let source = cursor_loc
        .source
        .as_ref()
        .map(|source| flow_common::reason::string_of_source(strip_root, source))
        .unwrap_or_default();
    format!(
        "{}:{}:{}",
        source,
        cursor_loc.start.line,
        cursor_loc.start.column + 1
    )
}

fn print_inspect_types_item(
    strip_root: Option<&str>,
    show_refinements: bool,
    show_invalidations: bool,
    item: &server_prot::response::inspect_types::Item,
) {
    let server_prot::response::inspect_types::Item {
        cursor_loc,
        type_loc,
        type_str,
        refining_locs,
        refinement_invalidated,
    } = item;
    println!("{}", string_of_query_loc(strip_root, cursor_loc, type_loc));
    println!("{}", type_str.as_deref().unwrap_or("(unknown)"));
    if show_refinements && !refining_locs.is_empty() {
        let refining_locs: Vec<_> = refining_locs
            .iter()
            .map(|loc| flow_common::reason::string_of_loc(strip_root, loc))
            .collect();
        println!("Refined at {}", refining_locs.join(", "));
    }
    if show_invalidations && !refinement_invalidated.is_empty() {
        let invalidations: Vec<_> = refinement_invalidated
            .iter()
            .map(|(loc, reason)| {
                format!(
                    "{} at {}",
                    flow_common::refinement_invalidation::string_of_reason(*reason),
                    flow_common::reason::string_of_loc(strip_root, loc)
                )
            })
            .collect();
        println!("Refinement invalidated due to {}", invalidations.join(", "));
    }
}

fn json_of_inspect_types_item(
    strip_root: Option<&str>,
    show_refinements: bool,
    show_invalidations: bool,
    item: &server_prot::response::inspect_types::Item,
) -> serde_json::Value {
    let server_prot::response::inspect_types::Item {
        cursor_loc,
        type_loc,
        type_str,
        refining_locs,
        refinement_invalidated,
    } = item;
    let json_of_loc = |loc: &Loc| flow_common::reason::json_of_loc(strip_root, false, None, loc);
    let mut props = serde_json::Map::new();
    props.insert(
        "cursor".to_string(),
        serde_json::json!({
            "line": cursor_loc.start.line,
            "column": cursor_loc.start.column + 1,
        }),
    );
    props.insert(
        "loc".to_string(),
        if *type_loc == LOC_NONE {
            serde_json::Value::Null
        } else {
            json_of_loc(type_loc)
        },
    );
    props.insert("type".to_string(), serde_json::json!(type_str));
    if show_refinements {
        props.insert(
            "refinements".to_string(),
            serde_json::Value::Array(refining_locs.iter().map(json_of_loc).collect()),
        );
    }
    if show_invalidations {
        props.insert(
            "invalidations".to_string(),
            serde_json::Value::Array(
                refinement_invalidated
                    .iter()
                    .map(|(loc, reason)| {
                        serde_json::json!({
                            "loc": json_of_loc(loc),
                            "reason": flow_common::refinement_invalidation::string_of_reason(*reason),
                        })
                    })
                    .collect(),
            ),
        );
    }
    serde_json::Value::Object(props)
}

fn run_inspect_types(args: InspectTypesArgs) {
    set_reason(args.reason);
    let base_flags = args.base.into_base_flags();
    let (connect_flags, json, pretty) = args.connect_and_json.into_connect_and_json();
    let root_arg = args.root.root;
    let strip_root = args.strip_root.strip_root;
    let path = args.path.path;
    let wait_for_recheck = args.wait_for_recheck.wait_for_recheck;
    let show_refinements = args.show_refinements;
    let show_invalidations = args.show_invalidations;
    let filename = args.file;

    let file = flow_command_utils::get_file_from_filename_or_stdin(
        "agent-helper inspect-types",
        filename.as_deref(),
        path.as_deref(),
    );
    let flowconfig_name = base_flags.flowconfig_name;
    let root = flow_command_utils::find_a_root(&flowconfig_name, root_arg.as_deref(), Some(&file));
    let request =
        server_prot::request::Command::INSPECT_TYPES(server_prot::inspect_types_options::T {
            input: file,
            wait_for_recheck,
        });
    let response = flow_command_utils::connect_and_make_request(
        &flowconfig_name,
        &connect_flags,
        &root,
        &request,
    );
    match response {
        server_prot::response::Response::INSPECT_TYPES(Err(err)) => {
            if json || pretty {
                flow_hh_json::prerr_json_endline(pretty, &serde_json::json!({ "error": err }));
            } else {
                eprintln!("{}", err);
            }
        }
        server_prot::response::Response::INSPECT_TYPES(Ok(items)) => {
            let strip_root = if strip_root {
                Some(root.to_string_lossy().to_string())
            } else {
                None
            };
            if json || pretty {
                let items = items
                    .iter()
                    .map(|item| {
                        json_of_inspect_types_item(
                            strip_root.as_deref(),
                            show_refinements,
                            show_invalidations,
                            item,
                        )
                    })
                    .collect();
                flow_hh_json::print_json_endline(pretty, &serde_json::Value::Array(items));
                return;
            }
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    println!();
                }
                print_inspect_types_item(
                    strip_root.as_deref(),
                    show_refinements,
                    show_invalidations,
                    item,
                );
            }
        }
        response => {
            flow_command_utils::failwith_bad_response(&request, &response);
        }
    }
}

fn run_unpack_docs(args: UnpackDocsArgs) {
    set_reason(args.reason);
    let dir = args.dir;
    if let Err(err) = std::fs::create_dir_all(&dir).and_then(|()| flow_docs::DOCS.extract(&dir)) {
        flow_common_exit_status::exit_with_msg(
            flow_common_exit_status::FlowExitStatus::UnknownError,
            &format!("Could not unpack the docs into {dir}: {err}"),
        );
    }
}

fn main(args: CliArgs) {
    match args.subcommand {
        AgentHelperSubcommand::InspectTypes(sub_args) => run_inspect_types(sub_args),
        AgentHelperSubcommand::UnpackDocs(sub_args) => run_unpack_docs(sub_args),
    }
}

pub(crate) fn command() -> ClapCommand {
    ClapCommand::new(Visibility::Public, main)
}
