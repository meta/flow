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
use flow_lsp_server::flow_lsp;
use flow_server_env::lsp_connect_params::ConnectParams;
use flow_server_env::lsp_connect_params::OnMismatchBehavior;

#[derive(Parser, Debug)]
#[command(
    name = "lsp",
    about = "Acts as a server for the Language Server Protocol over stdin/stdout"
)]
struct Args {
    #[command(flatten)]
    base: BaseFlagsArgs,

    #[command(flatten)]
    temp_dir: TempDirFlagArgs,

    /// Deprecated, has no effect
    #[arg(long)]
    _lazy: bool,

    /// Deprecated, has no effect
    // Kept as free-form String (not LazyModeArg) because VS Code passes `--lazy-mode ide`.
    #[arg(long = "lazy-mode")]
    _lazy_mode: Option<String>,

    #[arg(long, hide = true)]
    autostop: bool,

    #[command(flatten)]
    _from: FromFlagArgs,
}

fn main(args: Args) {
    let base_flags = args.base.into_base_flags();
    let flowconfig_name = base_flags.flowconfig_name;
    let temp_dir = args.temp_dir.temp_dir;
    let autostop = args.autostop;

    // always set `quiet`, since the LSP doesn't want any log spew. this only applies to the
    // `start` command and does not imply a quiet server, which will still write to its log
    // file.
    let quiet = true;
    let connect_params = ConnectParams {
        retries: 0,
        timeout: None,
        no_auto_start: false,
        autostop,
        from: flow_event_logger::get_from_i_am_a_clown(),
        lazy_mode: None,
        temp_dir,
        ignore_version: false,
        quiet,
        on_mismatch: OnMismatchBehavior::ChooseNewest,
    };
    flow_lsp::run(&flowconfig_name, connect_params);
}

pub(crate) fn command() -> ClapCommand {
    ClapCommand::new(Visibility::Public, main)
}
