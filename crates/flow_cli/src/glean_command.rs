/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::path::PathBuf;

use clap::Parser;
use flow_command_utils::cli::ClapCommand;
use flow_command_utils::cli::CodemodFlagsArgs;
use flow_command_utils::cli::Visibility;

use crate::codemod_command;
use crate::glean_runner;

#[derive(Parser, Debug)]
#[command(name = "glean", about = "Outputs Glean indexer facts as JSON")]
struct Args {
    #[command(flatten)]
    codemod: CodemodFlagsArgs,

    /// Name of directory to output the JSON into
    #[arg(long = "output-dir", value_name = "DIRNAME")]
    output_dir: Option<String>,

    /// Prefix to attach to file names (e.g. www)
    #[arg(long = "write-root", value_name = "NAME")]
    write_root: Option<String>,

    /// Additionally index direct dependencies of input files
    #[arg(long = "include-direct-deps")]
    include_direct_deps: bool,

    /// Additionally index reachable dependencies of input files
    #[arg(long = "include-reachable-deps")]
    include_reachable_deps: bool,

    /// Show schema version used by the indexer
    #[arg(long = "schema-version")]
    schema_version: bool,

    /// Log extra information from Glean run
    #[arg(long = "glean-log")]
    glean_log: bool,

    /// Maximum time to wait per file, in seconds
    #[arg(long = "glean-timeout", default_value_t = 600)]
    glean_timeout: i32,
}

fn main(args: Args) {
    let output_dir_opt = args.output_dir;
    let write_root_opt = args.write_root;
    let include_direct_deps = args.include_direct_deps;
    let include_reachable_deps = args.include_reachable_deps;
    let show_schema_version = args.schema_version;
    let glean_log = args.glean_log;
    let glean_timeout = args.glean_timeout;

    if show_schema_version {
        println!("{}", glean_runner::ALL_SCHEMA_VERSION);
        return;
    }

    if glean_timeout < 0 {
        eprintln!(
            "--glean-timeout must be a positive integer, or 0 to disable. Got {}",
            glean_timeout
        );
        flow_common_exit_status::exit(
            flow_common_exit_status::FlowExitStatus::CommandlineUsageError,
        );
    }

    let prepared = codemod_command::prepare_codemod_for_glean(args.codemod.into_codemod_params());

    match (output_dir_opt, &write_root_opt) {
        (Some(output_dir), Some(write_root)) => {
            let output_dir = PathBuf::from(output_dir);
            if !output_dir.exists() || !output_dir.is_dir() {
                eprintln!("Output directory doesn't exist. Create it.");
                flow_common_exit_status::exit(
                    flow_common_exit_status::FlowExitStatus::CommandlineUsageError,
                );
            } else if std::fs::read_dir(&output_dir).unwrap().next().is_some() {
                eprintln!("Output directory is nonempty. Empty it.");
                flow_common_exit_status::exit(
                    flow_common_exit_status::FlowExitStatus::CommandlineUsageError,
                );
            } else {
                glean_runner::make(
                    Some(output_dir),
                    write_root.clone(),
                    include_direct_deps,
                    include_reachable_deps,
                    glean_log,
                    glean_timeout,
                    &prepared,
                );
            }
        }
        (None, _) => {
            println!("--output-dir is not specified. This will be a dry-run.");
            let write_root = write_root_opt.unwrap_or_else(|| "default".to_string());
            glean_runner::make(
                None,
                write_root,
                include_direct_deps,
                include_reachable_deps,
                glean_log,
                glean_timeout,
                &prepared,
            );
        }
        _ => {
            eprintln!("--output-dir and --write-root are required.");
            flow_common_exit_status::exit(
                flow_common_exit_status::FlowExitStatus::CommandlineUsageError,
            );
        }
    }
}

pub(crate) fn command() -> ClapCommand {
    ClapCommand::new(Visibility::Internal, main)
}
