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
use flow_command_utils::cli::RootFlagArgs;
use flow_command_utils::cli::StripRootFlagArgs;
use flow_command_utils::cli::Visibility;
use flow_command_utils::cli::WaitForRecheckFlagArgs;
use flow_server_env::server_prot;

// ***********************************************************************
// flow find-module (get filename of module) command
// ***********************************************************************

#[derive(Parser, Debug)]
#[command(
    name = "find-module",
    about = "Resolves a module reference to a file",
    after_help = "Example usage:\n\tflow find-module moduleref filename"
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
    wait_for_recheck: WaitForRecheckFlagArgs,

    /// Print all the candidates considered during module resolution to stderr.
    #[arg(long = "debug-show-considered-candidates")]
    debug_show_considered_candidates: bool,

    #[arg(value_name = "MODULE")]
    module: String,

    #[arg(value_name = "FILE")]
    file: String,
}

fn main(args: Args) {
    let base_flags = args.base.into_base_flags();
    let flowconfig_name = base_flags.flowconfig_name;
    let (connect_flags, json, pretty) = args.connect_and_json.into_connect_and_json();
    let root_arg = args.root.root;
    let strip_root = args.strip_root.strip_root;
    let wait_for_recheck = args.wait_for_recheck.wait_for_recheck;
    let show_considered_candidates = args.debug_show_considered_candidates;
    let moduleref = args.module;
    let filename = args.file;

    let root = flow_command_utils::guess_root(
        &flowconfig_name,
        match root_arg.as_deref() {
            Some(root) => Some(root),
            None => Some(&filename),
        },
    );

    let filename = flow_command_utils::expand_path(&filename);
    let request = server_prot::request::Command::FIND_MODULE {
        moduleref,
        filename,
        wait_for_recheck,
    };

    let response = flow_command_utils::connect_and_make_request(
        &flowconfig_name,
        &connect_flags,
        &root,
        &request,
    );
    let (resolution_result, failed_candidates) = match response {
        server_prot::response::Response::FIND_MODULE((Some(file_key), failed_candidates)) => {
            let file = file_key.to_absolute();
            if strip_root {
                (
                    flow_common::files::relative_path(&root, &file),
                    failed_candidates,
                )
            } else {
                (file, failed_candidates)
            }
        }
        server_prot::response::Response::FIND_MODULE((None, failed_candidates)) => {
            ("(unknown)".to_string(), failed_candidates)
        }
        response => {
            flow_command_utils::failwith_bad_response(&request, &response);
        }
    };

    if show_considered_candidates {
        eprintln!("The following candidates are considered during module resolution:");
        for candidate in &failed_candidates {
            eprintln!(" - {}", candidate);
        }
    }

    if json || pretty {
        flow_hh_json::print_json_endline(
            pretty,
            &serde_json::json!({
                "file": resolution_result,
            }),
        );
    } else {
        println!("{}", resolution_result);
    }
}

pub(crate) fn command() -> ClapCommand {
    ClapCommand::new(Visibility::Public, main)
}
