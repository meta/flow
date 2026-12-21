/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::io::Write;

use clap::Parser;
use flow_command_utils::cli::BaseFlagsArgs;
use flow_command_utils::cli::ClapCommand;
use flow_command_utils::cli::ConnectFlagsArgs;
use flow_command_utils::cli::RootFlagArgs;
use flow_command_utils::cli::Visibility;
use flow_server_env::server_prot;

// flow save-state command

#[derive(Parser, Debug)]
#[command(
    name = "save-state",
    about = "Tell the server to create a saved-state file",
    after_help = "e.g. flow save-state --root path/to/root --out path/to/my_saved_state"
)]
struct Args {
    #[command(flatten)]
    base: BaseFlagsArgs,

    #[command(flatten)]
    connect: ConnectFlagsArgs,

    #[command(flatten)]
    root: RootFlagArgs,

    /// Write to the expected path for the SCM fetcher
    #[arg(long, overrides_with = "no_scm")]
    scm: bool,

    #[arg(long = "no-scm", hide = true, overrides_with = "scm")]
    no_scm: bool,

    /// The path to the new saved-state file
    #[arg(long)]
    out: Option<String>,
}

fn main(args: Args) {
    let base_flags = args.base.into_base_flags();
    let flowconfig_name = base_flags.flowconfig_name;
    let connect_flags = args.connect.into_connect_params();
    let root_arg = args.root.root;
    let scm = args.scm;
    let out = args.out;

    let root = flow_command_utils::guess_root(&flowconfig_name, root_arg.as_deref());

    let out = match (scm, out) {
        (false, None) => {
            eprintln!("--out or --scm is required");
            flow_common_exit_status::exit(
                flow_common_exit_status::FlowExitStatus::CommandlineUsageError,
            )
        }
        (true, Some(_)) => {
            eprintln!("--out and --scm are mutually exclusive");
            flow_common_exit_status::exit(
                flow_common_exit_status::FlowExitStatus::CommandlineUsageError,
            )
        }
        (true, None) => server_prot::request::SaveStateOut::Scm,
        (false, Some(out)) => server_prot::request::SaveStateOut::File(std::path::PathBuf::from(
            flow_common::files::imaginary_realpath(&out),
        )),
    };

    let request = server_prot::request::Command::SAVE_STATE { out };
    let response = flow_command_utils::connect_and_make_request(
        &flowconfig_name,
        &connect_flags,
        &root,
        &request,
    );
    match response {
        server_prot::response::Response::SAVE_STATE(Err(msg)) => {
            eprintln!("{}", msg);
            flow_common_exit_status::exit(flow_common_exit_status::FlowExitStatus::UnknownError)
        }
        server_prot::response::Response::SAVE_STATE(Ok(msg)) => {
            println!("{}", msg);
            std::io::stdout().flush().expect("failed to flush stdout");
        }
        response => flow_command_utils::failwith_bad_response(&request, &response),
    }
}

pub(crate) fn command() -> ClapCommand {
    ClapCommand::new(Visibility::Public, main)
}
