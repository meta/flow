/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use clap::CommandFactory;
use clap::Parser;
use flow_command_utils::cli::BaseFlagsArgs;
use flow_command_utils::cli::ClapCommand;
use flow_command_utils::cli::ConnectAndJsonFlagsArgs;
use flow_command_utils::cli::PathFlagArgs;
use flow_command_utils::cli::RootFlagArgs;
use flow_command_utils::cli::StripRootFlagArgs;
use flow_command_utils::cli::Visibility;
use flow_command_utils::cli::WaitForRecheckFlagArgs;
use flow_command_utils::cli::parse_location_with_optional_filename_for_cmd;
use flow_common_errors::error_utils;
use flow_server_env::server_prot;
use serde_json::json;

#[derive(Parser, Debug)]
#[command(
    name = "get-def",
    about = "Gets the definition location of a variable or property",
    after_help = "e.g. flow get-def foo.js 12 3\nor   flow get-def 12 3 < foo.js"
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

    #[arg(value_name = "ARGS")]
    args: Vec<String>,
}

fn main(args: Args) {
    let base_flags = args.base.into_base_flags();
    let (connect_flags, json, pretty) = args.connect_and_json.into_connect_and_json();
    let root_arg = args.root.root;
    let strip_root = args.strip_root.strip_root;
    let path = args.path.path;
    let wait_for_recheck = args.wait_for_recheck.wait_for_recheck;
    let raw_args = args.args;
    let usage = Args::command().render_usage().to_string();
    let (input, line, column) = parse_location_with_optional_filename_for_cmd(
        "get-def",
        &usage,
        path.as_deref(),
        &raw_args,
    );
    let root = flow_command_utils::guess_root(
        &base_flags.flowconfig_name,
        match root_arg.as_deref() {
            Some(root) => Some(root),
            None => input.path_of_file_input(),
        },
    );
    let strip_root = if strip_root {
        Some(root.to_string_lossy().to_string())
    } else {
        None
    };
    let request = server_prot::request::Command::GET_DEF {
        input: input.clone(),
        line,
        r#char: column,
        wait_for_recheck,
    };
    let response = flow_command_utils::connect_and_make_request(
        &base_flags.flowconfig_name,
        &connect_flags,
        &root,
        &request,
    );
    match response {
        server_prot::response::Response::GET_DEF(Ok(locs)) => {
            if json || pretty {
                let json = match locs.as_slice() {
                    [loc] => serde_json::Value::Object(
                        error_utils::deprecated_json_props_of_loc(strip_root.as_deref(), loc)
                            .into_iter()
                            .collect(),
                    ),
                    locs => serde_json::Value::Array(
                        locs.iter()
                            .map(|loc| {
                                serde_json::Value::Object(
                                    error_utils::deprecated_json_props_of_loc(
                                        strip_root.as_deref(),
                                        loc,
                                    )
                                    .into_iter()
                                    .collect(),
                                )
                            })
                            .collect(),
                    ),
                };
                flow_hh_json::print_json_endline(pretty, &json);
            } else {
                let from = flow_event_logger::get_from_i_am_a_clown();
                if from.as_deref() == Some("vim") || from.as_deref() == Some("emacs") {
                    for loc in &locs {
                        println!(
                            "{}",
                            error_utils::vim_emacs_output::string_of_loc(
                                strip_root.as_deref(),
                                loc,
                            )
                        );
                    }
                } else {
                    for loc in &locs {
                        println!(
                            "{}",
                            flow_common::reason::range_string_of_loc(strip_root.as_deref(), loc)
                        );
                    }
                }
            }
        }
        server_prot::response::Response::GET_DEF(Err(error)) => {
            if json || pretty {
                flow_hh_json::print_json_endline(pretty, &json!({ "error": error }));
            } else {
                let file_str = match input.filename_of_file_input() {
                    "-" => "-".to_string(),
                    s => flow_common::reason::string_of_source(
                        strip_root.as_deref(),
                        &flow_parser::file_key::FileKey::source_file_of_absolute(s),
                    ),
                };
                eprintln!(
                    "Could not get definition for {}:{}:{}\n{}",
                    file_str, line, column, error
                );
            }
        }
        response => {
            flow_command_utils::failwith_bad_response(&request, &response);
        }
    }
}

pub(crate) fn command() -> ClapCommand {
    ClapCommand::new(Visibility::Public, main)
}
