/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::io::Read;

use clap::Parser;
use flow_command_utils::cli::BaseFlagsArgs;
use flow_command_utils::cli::ClapCommand;
use flow_command_utils::cli::ConnectFlagsArgs;
use flow_command_utils::cli::RootFlagArgs;
use flow_command_utils::cli::Visibility;
use flow_command_utils::cli::WaitForFilesystemFlagArgs;
use flow_server_env::server_prot;

#[derive(Parser, Debug)]
#[command(
    name = "query",
    about = "Queries per-file metadata as JSON",
    after_help = "e.g. flow query '{\"fields\": [\"name\"]}'"
)]
struct Args {
    #[command(flatten)]
    base: BaseFlagsArgs,

    #[command(flatten)]
    connect: ConnectFlagsArgs,

    #[command(flatten)]
    root: RootFlagArgs,

    #[command(flatten)]
    wait_for_filesystem: WaitForFilesystemFlagArgs,

    /// Read the query from stdin
    #[arg(short = 'j', long = "json-command")]
    json_command: bool,

    #[arg(value_name = "QUERY")]
    query: Option<String>,
}

fn run(args: Args) {
    let base_flags = args.base.into_base_flags();
    let connect_flags = args.connect.into_connect_params();
    let root_arg = args.root.root;
    let from_stdin = args.json_command;
    let positional = args.query;

    // The query body comes from exactly one source: -j (stdin) or the positional argument.
    let query_json = match (from_stdin, positional) {
        (true, Some(_)) => flow_common_exit_status::exit_with_msg(
            flow_common_exit_status::FlowExitStatus::CommandlineUsageError,
            "-j/--json-command and a positional query are mutually exclusive",
        ),
        (true, None) => {
            let mut buf = String::new();
            if let Err(e) = std::io::stdin().read_to_string(&mut buf) {
                flow_common_exit_status::exit_with_msg(
                    flow_common_exit_status::FlowExitStatus::InputError,
                    &format!("Failed to read query from stdin: {e}"),
                );
            }
            buf
        }
        (false, Some(json)) => json,
        (false, None) => flow_common_exit_status::exit_with_msg(
            flow_common_exit_status::FlowExitStatus::CommandlineUsageError,
            "A query argument or -j is required",
        ),
    };

    let query: server_prot::request::Query = match serde_json::from_str(&query_json) {
        Ok(query) => query,
        Err(e) => flow_common_exit_status::exit_with_msg(
            flow_common_exit_status::FlowExitStatus::CommandlineUsageError,
            &format!("Invalid JSON query: {e}"),
        ),
    };

    let root = flow_command_utils::guess_root(&base_flags.flowconfig_name, root_arg.as_deref());
    let request = server_prot::request::Command::QUERY {
        query,
        wait_for_filesystem: args.wait_for_filesystem.timeout(),
    };
    let response = flow_command_utils::connect_and_make_request(
        &base_flags.flowconfig_name,
        &connect_flags,
        &root,
        &request,
    );
    match response {
        server_prot::response::Response::QUERY(Err(msg)) => {
            eprintln!("{}", msg);
            flow_common_exit_status::exit(flow_common_exit_status::FlowExitStatus::UnknownError);
        }
        server_prot::response::Response::QUERY(Ok(json)) => {
            println!("{}", json);
        }
        response => {
            flow_command_utils::failwith_bad_response(&request, &response);
        }
    }
}

pub(crate) fn command() -> ClapCommand {
    ClapCommand::new(Visibility::Internal, run)
}
