/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use clap::Args;
use clap::Parser;
use flow_command_utils::cli::BaseFlagsArgs;
use flow_command_utils::cli::ClapCommand;
use flow_command_utils::cli::ConnectFlagsArgs;
use flow_command_utils::cli::RootFlagArgs;
use flow_command_utils::cli::StripRootFlagArgs;
use flow_command_utils::cli::Visibility;
use flow_server_env::server_prot;

#[derive(Args, Debug)]
pub(crate) struct CycleArgs {
    #[command(flatten)]
    pub(crate) base: BaseFlagsArgs,

    #[command(flatten)]
    pub(crate) connect: ConnectFlagsArgs,

    #[command(flatten)]
    pub(crate) root: RootFlagArgs,

    #[command(flatten)]
    pub(crate) strip_root: StripRootFlagArgs,

    /// Only consider type dependencies
    #[arg(long)]
    pub(crate) types: bool,

    #[arg(value_name = "FILE")]
    pub(crate) file: String,
}

#[derive(Parser, Debug)]
#[command(
    name = "cycle",
    about = "Output .dot file for cycle containing the given file",
    after_help = "e.g. flow cycle path/to/file.js"
)]
struct CliArgs {
    #[command(flatten)]
    args: CycleArgs,
}

pub(crate) fn run(args: CycleArgs) {
    let base_flags = args.base.into_base_flags();
    let connect_flags = args.connect.into_connect_params();
    let root_arg = args.root.root;
    let strip_root = args.strip_root.strip_root;
    let types_only = args.types;
    let file = args.file;

    let file = flow_command_utils::expand_path(&file);
    let root = flow_command_utils::guess_root(&base_flags.flowconfig_name, root_arg.as_deref());
    let strip_root = |f: &str| {
        if strip_root {
            flow_common::files::relative_path(&root, f)
        } else {
            f.to_string()
        }
    };
    // connect to server
    let request = server_prot::request::Command::CYCLE {
        filename: file,
        types_only,
    };
    let response = flow_command_utils::connect_and_make_request(
        &base_flags.flowconfig_name,
        &connect_flags,
        &root,
        &request,
    );
    match response {
        server_prot::response::Response::CYCLE(Err(msg)) => {
            eprintln!("{}", msg);
            flow_common_exit_status::exit(flow_common_exit_status::FlowExitStatus::UnknownError);
        }
        server_prot::response::Response::CYCLE(Ok(dep_graph)) => {
            // print .dot file to stdout
            println!("digraph {{");
            for (from, dep_fs) in dep_graph {
                for dep_f in dep_fs {
                    println!("  \"{}\" -> \"{}\"", strip_root(&from), strip_root(&dep_f));
                }
            }
            print!("}}");
        }
        response => {
            flow_command_utils::failwith_bad_response(&request, &response);
        }
    }
}

pub(crate) fn command() -> ClapCommand {
    ClapCommand::new(Visibility::Public, |cli: CliArgs| run(cli.args))
}
