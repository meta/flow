/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use clap::Parser;
use flow_command_utils::cli::BaseFlagsArgs;
use flow_command_utils::cli::ClapCommand;
use flow_command_utils::cli::FromFlagArgs;
use flow_command_utils::cli::TempDirFlagArgs;
use flow_command_utils::cli::Visibility;
use flow_commands_connect::command_connect_simple as CCS;
use flow_commands_connect::command_connect_simple::CCSError;
use flow_commands_connect::command_connect_simple::MismatchBehavior;
use flow_commands_connect::command_mean_kill;
use flow_server_env::socket_handshake;

// ***********************************************************************
// flow stop command
// ***********************************************************************

#[derive(Parser, Debug)]
#[command(
    name = "stop",
    about = "Stops a Flow server",
    after_help = "\
Flow will search upward for a .flowconfig file, beginning at ROOT.
ROOT is assumed to be current directory if unspecified"
)]
struct Args {
    #[command(flatten)]
    base: BaseFlagsArgs,

    #[command(flatten)]
    temp_dir: TempDirFlagArgs,

    #[command(flatten)]
    _from: FromFlagArgs,

    /// Quiet mode
    #[arg(long)]
    quiet: bool,

    #[arg(value_name = "ROOT")]
    root: Option<String>,
}

fn main(args: Args) {
    let base_flags = args.base.into_base_flags();
    let flowconfig_name = base_flags.flowconfig_name;
    let temp_dir = args.temp_dir.temp_dir;
    let quiet = args.quiet;
    let root_arg = args.root;

    let root = flow_command_utils::guess_root(&flowconfig_name, root_arg.as_deref());
    // Resolve the temp dir the same way `start`/`status` do (platform temp dir
    // via `default_temp_dir`), otherwise `stop` looks for the server's lock and
    // socket files in the wrong place (e.g. the Unix `/tmp/flow` on Windows) and
    // reports "no server to kill" even when a server is running.
    let tmp_dir = flow_command_utils::normalize_temp_dir(&temp_dir)
        .to_string_lossy()
        .to_string();

    if !quiet {
        eprintln!("Trying to connect to server for `{}`", root.display());
    }

    let client_handshake = (
        socket_handshake::ClientToMonitor1 {
            client_build_id: socket_handshake::build_revision(),
            client_version: flow_common::flow_version::version().to_string(),
            is_stop_request: true,
            server_should_hangup_if_still_initializing: false,
            version_mismatch_strategy: socket_handshake::VersionMismatchStrategy::AlwaysStopServer,
        },
        socket_handshake::ClientToMonitor2 {
            client_type: socket_handshake::ClientType::Ephemeral,
        },
    );

    let attempt_mean_kill = || match command_mean_kill::mean_kill(&flowconfig_name, &tmp_dir, &root)
    {
        Ok(()) => {
            if !quiet {
                eprintln!("Successfully killed server for `{}`", root.display());
            }
        }
        Err(command_mean_kill::FailedToKill::Message(err)) => {
            if !quiet {
                match err {
                    Some(err) => eprintln!("{}", err),
                    None => {
                        eprintln!("Failed to kill server meanly for `{}`", root.display());
                        flow_common_exit_status::exit(
                            flow_common_exit_status::FlowExitStatus::KillError,
                        );
                    }
                }
            }
        }
    };

    match CCS::connect_once(&flowconfig_name, &client_handshake, &tmp_dir, &root) {
        Ok(_) => {
            if !quiet {
                eprintln!(
                    "Told server for `{}` to die. Waiting for confirmation...",
                    root.display()
                );
            }
            let mut i = 0;
            while command_mean_kill::server_exists(&flowconfig_name, &tmp_dir, &root) {
                i += 1;
                if i < 5 {
                    std::thread::sleep(std::time::Duration::from_secs(1));
                } else {
                    eprintln!("Failed to kill server nicely for `{}`", root.display());
                    flow_common_exit_status::exit(
                        flow_common_exit_status::FlowExitStatus::KillError,
                    )
                }
            }
            if !quiet {
                eprintln!("Successfully killed server for `{}`", root.display());
            }
        }
        Err(CCSError::ServerMissing) => {
            if !quiet {
                eprintln!("Warning: no server to kill for `{}`", root.display());
            }
        }
        Err(CCSError::BuildIdMismatch(MismatchBehavior::ServerExited)) => {
            if !quiet {
                eprintln!("Successfully killed server for `{}`", root.display());
            }
        }
        Err(CCSError::BuildIdMismatch(MismatchBehavior::ClientShouldError { .. }))
        | Err(CCSError::ServerBusy(_))
        | Err(CCSError::ServerSocketMissing) => {
            if !quiet {
                eprintln!("Attempting to meanly kill server for `{}`", root.display());
            }
            attempt_mean_kill();
        }
    }
}

pub(crate) fn command() -> ClapCommand {
    ClapCommand::new(Visibility::Public, main)
}
