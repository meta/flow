/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//***********************************************************************
// flow force-recheck
//***********************************************************************

use clap::CommandFactory;
use clap::Parser;
use flow_command_utils::cli::BaseFlagsArgs;
use flow_command_utils::cli::ClapCommand;
use flow_command_utils::cli::ConnectFlagsArgs;
use flow_command_utils::cli::RootFlagArgs;
use flow_command_utils::cli::Visibility;
use flow_server_env::server_prot;

#[derive(Parser, Debug)]
#[command(
    name = "force-recheck",
    about = "Forces the server to recheck a given list of files",
    after_help = "FILES may be omitted if and only if --input-file is used."
)]
struct Args {
    #[command(flatten)]
    base: BaseFlagsArgs,

    #[command(flatten)]
    connect: ConnectFlagsArgs,

    #[command(flatten)]
    root: RootFlagArgs,

    /// Invalidate the server's view of the file system (e.g. unknown changes occurred)
    #[arg(long = "missed-changes")]
    missed_changes: bool,

    /// Notify the server that the SCM mergebase has changed
    #[arg(long = "changed-mergebase")]
    changed_mergebase: bool,

    /// If the server is running in lazy mode, force it to focus on these files
    #[arg(long)]
    focus: bool,

    /// File containing list of files to recheck, one per line. If -, list of files is read from the standard input.
    #[arg(long = "input-file")]
    input_file: Option<String>,

    #[arg(value_name = "FILES")]
    files: Vec<String>,
}

fn find_parent_that_exists(path: &str) -> String {
    if std::path::Path::new(path).exists() {
        return path.to_string();
    }
    let newpath = std::path::Path::new(path).parent();
    // dirname called repeatedly should eventually return ".", which should
    // always exist. But no harm in being overly cautious. Let's detect
    // infinite recursion
    match newpath {
        Some(parent) if parent.to_string_lossy() != path => {
            find_parent_that_exists(&parent.to_string_lossy())
        }
        _ => path.to_string(),
    }
}

fn main(args: Args) {
    let base_flags = args.base.into_base_flags();
    let connect_flags = args.connect.into_connect_params();
    let root = args.root.root;
    let missed_changes = args.missed_changes;
    let changed_mergebase = args.changed_mergebase;
    let focus = args.focus;
    let input_file = args.input_file;
    let files = args.files;

    if input_file.is_none() && files.is_empty() {
        eprintln!("{}", Args::command().render_usage());
        let msg = "FILES may be omitted if and only if --input-file is used";
        eprintln!("{}", msg);
        flow_common_exit_status::exit(
            flow_common_exit_status::FlowExitStatus::CommandlineUsageError,
        )
    }

    let files =
        flow_command_utils::get_filenames_from_input(true, input_file.as_deref(), Some(&files));

    let flowconfig_name = base_flags.flowconfig_name;
    let root_hint = match (&root, files.first()) {
        (Some(root), _) => Some(root.clone()),
        (None, Some(file)) => Some(find_parent_that_exists(file)),
        (None, None) => None,
    };
    let root = flow_command_utils::guess_root(&flowconfig_name, root_hint.as_deref());

    let files: Vec<String> = files
        .iter()
        .map(|f| flow_command_utils::get_path_of_file(f))
        .collect();

    let request = server_prot::request::Command::FORCE_RECHECK {
        files,
        focus,
        missed_changes,
        changed_mergebase,
    };
    let response = flow_command_utils::connect_and_make_request(
        &flowconfig_name,
        &connect_flags,
        &root,
        &request,
    );
    match response {
        server_prot::response::Response::FORCE_RECHECK => {}
        response => flow_command_utils::failwith_bad_response(&request, &response),
    }

    flow_common_exit_status::exit(flow_common_exit_status::FlowExitStatus::NoError)
}

pub(crate) fn command() -> ClapCommand {
    ClapCommand::new(Visibility::Public, main)
}
