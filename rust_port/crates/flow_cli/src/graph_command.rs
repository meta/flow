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
use flow_command_utils::cli::ConnectFlagsArgs;
use flow_command_utils::cli::RootFlagArgs;
use flow_command_utils::cli::StripRootFlagArgs;
use flow_command_utils::cli::Visibility;
use flow_server_env::server_prot;

use crate::cycle_command;

#[derive(Parser, Debug)]
#[command(
    name = "graph",
    about = "Outputs dependency graphs of flow repositories"
)]
struct CliArgs {
    #[command(subcommand)]
    subcommand: GraphSubcommand,
}

#[derive(Subcommand, Debug)]
enum GraphSubcommand {
    /// Produces a graph of the dependency cycle containing the input file
    #[command(name = "cycle", after_help = "e.g. flow graph cycle path/to/file.js")]
    Cycle(cycle_command::CycleArgs),

    /// Output .dot file for the dependency graph of a repository
    #[command(
        name = "dep-graph",
        after_help = "\
e.g. flow graph dep-graph --out path/to/output --root path/to/root
e.g. flow graph dep-graph --out path/to/output
or   flow graph dep-graph --strip-root --out path/to/output --root path/to/root
Flow will search upward for a .flowconfig file, beginning at ROOT.
ROOT is assumed to be the current directory if unspecified.
If --strip-root is specified, the file paths in the output graph
will be relative to ROOT.
The graph will be output in FILE."
    )]
    DepGraph(DepGraphArgs),
}

#[derive(Args, Debug)]
struct DepGraphArgs {
    #[command(flatten)]
    base: BaseFlagsArgs,

    #[command(flatten)]
    connect: ConnectFlagsArgs,

    #[command(flatten)]
    strip_root: StripRootFlagArgs,

    /// Location to print the output file
    #[arg(long)]
    out: String,

    /// Only consider type dependencies
    #[arg(long)]
    types: bool,

    #[command(flatten)]
    root: RootFlagArgs,
}

fn dep_graph_main(args: DepGraphArgs) {
    let base_flags = args.base.into_base_flags();
    let connect_flags = args.connect.into_connect_params();
    let strip_root = args.strip_root.strip_root;
    let outfile = args.out;
    let types_only = args.types;
    let root_arg = args.root.root;

    let root = flow_command_utils::guess_root(&base_flags.flowconfig_name, root_arg.as_deref());
    // Create the outfile if it doesn't already exist
    let outfile = flow_common::files::imaginary_realpath(&outfile);
    // connect to server
    let request = server_prot::request::Command::GRAPH_DEP_GRAPH {
        root: root.to_string_lossy().to_string(),
        strip_root,
        outfile,
        types_only,
    };
    let response = flow_command_utils::connect_and_make_request(
        &base_flags.flowconfig_name,
        &connect_flags,
        &root,
        &request,
    );
    match response {
        server_prot::response::Response::GRAPH_DEP_GRAPH(Ok(())) => {}
        server_prot::response::Response::GRAPH_DEP_GRAPH(Err(msg)) => {
            eprintln!("{}", msg);
            flow_common_exit_status::exit(flow_common_exit_status::FlowExitStatus::UnknownError);
        }
        response => {
            flow_command_utils::failwith_bad_response(&request, &response);
        }
    }
}

fn main(args: CliArgs) {
    match args.subcommand {
        GraphSubcommand::Cycle(sub_args) => cycle_command::run(sub_args),
        GraphSubcommand::DepGraph(sub_args) => dep_graph_main(sub_args),
    }
}

pub(crate) fn command() -> ClapCommand {
    ClapCommand::new(Visibility::Public, main)
}
