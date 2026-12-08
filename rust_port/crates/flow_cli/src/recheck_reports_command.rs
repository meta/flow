/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use clap::Parser;
use flow_command_utils::cli::BaseFlagsArgs;
use flow_command_utils::cli::ClapCommand;
use flow_command_utils::cli::ConnectFlagsArgs;
use flow_command_utils::cli::RootFlagArgs;
use flow_command_utils::cli::Visibility;
use flow_common_exit_status::FlowExitStatus;
use flow_common_exit_status::exit_with_msg;
use flow_server_env::server_prot;
use flow_server_env::server_prot::response::RecheckReports;
use flow_server_env::server_prot::response::RecheckReportsError;

#[derive(Parser, Debug)]
#[command(
    name = "recheck-reports_unstable_exposed_for_testing",
    about = "Read and clear recheck reports from a running test server (testing only)",
    after_help = "The first call installs the test observer. Each call waits for recheck and prints the sorted file names reported since the last call, or JSON null if any report had unknown scope."
)]
struct Args {
    #[command(flatten)]
    base: BaseFlagsArgs,

    #[command(flatten)]
    connect: ConnectFlagsArgs,

    #[command(flatten)]
    root: RootFlagArgs,
}

fn main(args: Args) {
    let flowconfig_name = args.base.into_base_flags().flowconfig_name;
    let mut connect = args.connect.into_connect_params();
    connect.no_auto_start = true;
    let root = flow_command_utils::guess_root(&flowconfig_name, args.root.root.as_deref());
    let request = server_prot::request::Command::RECHECK_REPORTS_FOR_TESTING;
    let response =
        flow_command_utils::connect_and_make_request(&flowconfig_name, &connect, &root, &request);
    match response {
        server_prot::response::Response::RECHECK_REPORTS_FOR_TESTING(Ok(reports)) => {
            match reports {
                RecheckReports::Files(files) => println!("{}", serde_json::json!(files)),
                RecheckReports::Unknown => println!("null"),
            }
        }
        server_prot::response::Response::RECHECK_REPORTS_FOR_TESTING(Err(error)) => {
            let message = match error {
                RecheckReportsError::NotInFlowTest => "The server was not started in test mode",
                RecheckReportsError::ObserverAlreadySet => {
                    "The server already has a recheck observer"
                }
            };
            exit_with_msg(FlowExitStatus::CommandlineUsageError, message);
        }
        other => flow_command_utils::failwith_bad_response(&request, &other),
    }
}

pub(crate) fn command() -> ClapCommand {
    ClapCommand::new(Visibility::Experimental, main)
}
