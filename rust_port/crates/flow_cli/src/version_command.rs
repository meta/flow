/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use clap::Parser;
use flow_command_utils::cli::ClapCommand;
use flow_command_utils::cli::FromFlagArgs;
use flow_command_utils::cli::JsonFlagsArgs;
use flow_command_utils::cli::Visibility;
use flow_common::flow_version;
use flow_server_env::socket_handshake;

#[derive(Parser, Debug)]
#[command(
    name = "version",
    about = "Print version information",
    after_help = "e.g. flow version\nor   flow version --json\nor   flow version /path/to/root"
)]
struct Args {
    #[command(flatten)]
    json: JsonFlagsArgs,

    #[command(flatten)]
    _from: FromFlagArgs,

    /// Return only the binary
    #[arg(long)]
    binary: bool,

    /// Return only the version number
    #[arg(long)]
    semver: bool,

    #[arg(value_name = "ROOT")]
    _root: Option<String>,
}

fn print_semver(json: bool, pretty: bool) {
    if json || pretty {
        let json = serde_json::json!({
            "semver": flow_version::version(),
        });
        flow_hh_json::print_json_endline(pretty, &json);
    } else {
        println!("{}", flow_version::version());
    }
}

fn print_binary(json: bool, pretty: bool) {
    let binary = std::env::current_exe()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| "<unknown>".to_string());
    if json || pretty {
        let json = serde_json::json!({
            "binary": binary,
        });
        flow_hh_json::print_json_endline(pretty, &json);
    } else {
        println!("{}", binary);
    }
}

fn main(args: Args) {
    let json_flags = args.json.into_json_flags();
    let json = json_flags.json;
    let pretty = json_flags.pretty;
    let binary = args.binary;
    let semver = args.semver;

    if semver {
        print_semver(json, pretty);
    } else if binary {
        print_binary(json, pretty);
    } else if json || pretty {
        let binary_path = std::env::current_exe()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|_| "<unknown>".to_string());
        let json = serde_json::json!({
            "semver": flow_version::version(),
            "binary": binary_path,
            "build_id": socket_handshake::build_revision(),
            "flow_build_id": flow_common_build_id::get_build_id(),
        });
        flow_hh_json::print_json_endline(pretty, &json);
    } else {
        flow_command_utils::print_version();
    };
    flow_common_exit_status::exit(flow_common_exit_status::FlowExitStatus::NoError);
}

pub(crate) fn command() -> ClapCommand {
    ClapCommand::new(Visibility::Public, main)
}
