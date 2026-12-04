/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::path::PathBuf;

use clap::Parser;
use flow_command_utils::cli::BaseFlagsArgs;
use flow_command_utils::cli::ClapCommand;
use flow_command_utils::cli::FlowconfigFlagsArgs;
use flow_command_utils::cli::FromFlagArgs;
use flow_command_utils::cli::Visibility;

// ***********************************************************************
// flow init command
// ***********************************************************************

#[derive(Parser, Debug)]
#[command(
    name = "init",
    about = "Initializes a directory to be used as a flow root directory",
    after_help = "\
e.g. flow init /path/to/root
or   flow init
or   flow init --options \"optionA=123;optionB=456\"
or   flow init --lints \"lintA=on,lintB=off\"

If the root is not specified it is assumed to be the current working directory

This command will create and initialize /path/to/root/.flowconfig"
)]
struct Args {
    #[command(flatten)]
    base: BaseFlagsArgs,

    #[command(flatten)]
    _from: FromFlagArgs,

    #[command(flatten)]
    flowconfig: FlowconfigFlagsArgs,

    /// Semicolon-delimited list of key=value pairs
    #[arg(long)]
    options: Option<String>,

    #[arg(value_name = "ROOT")]
    root: Option<String>,
}

fn error(errs: Vec<(u32, String)>) -> ! {
    let msg = errs
        .into_iter()
        .map(|(line, msg)| format!(".flowconfig:{} {}", line, msg))
        .collect::<Vec<_>>()
        .join("\n");
    eprintln!("{}", msg);
    flow_common_exit_status::exit(flow_common_exit_status::FlowExitStatus::InvalidFlowconfig);
}

fn parse_options(options: Option<String>) -> Vec<String> {
    match options {
        None => vec![],
        Some(options) => options
            .split(';')
            .filter(|part| !part.is_empty())
            .map(str::to_string)
            .collect(),
    }
}

fn main(args: Args) {
    let base_flags = args.base.into_base_flags();
    let flowconfig_name = base_flags.flowconfig_name;
    let options = parse_options(args.options);
    let flowconfig_flags = args.flowconfig.into_flowconfig_flags();

    let root = match args.root {
        None => std::env::current_dir().unwrap(),
        Some(root) => PathBuf::from(root),
    };
    flow_event_logger::set_root(Some(root.to_string_lossy().to_string()));
    let file = root.join(&flowconfig_name);
    if file.exists() {
        eprintln!("Error: \"{}\" already exists!", file.display());
        flow_common_exit_status::exit(flow_common_exit_status::FlowExitStatus::InvalidFlowconfig);
    }

    let config = flow_config::init(
        flowconfig_flags.ignores,
        flowconfig_flags.untyped,
        flowconfig_flags.declarations,
        flowconfig_flags.includes,
        flowconfig_flags.libs,
        options,
        flowconfig_flags.raw_lint_severities,
    );
    let config = match config {
        Ok((config, warnings)) if warnings.is_empty() => config,
        Ok((_config, warnings)) => error(
            warnings
                .into_iter()
                .map(|flow_config::Warning(line, msg)| (line, msg))
                .collect(),
        ),
        Err(flow_config::Error(line, msg)) => error(vec![(line, msg)]),
    };
    let mut out = std::fs::File::create(&file)
        .unwrap_or_else(|err| panic!("failed to create {}: {}", file.display(), err));
    flow_config::write(&mut out, &config)
        .unwrap_or_else(|err| panic!("failed to write {}: {}", file.display(), err));
}

pub(crate) fn command() -> ClapCommand {
    ClapCommand::new(Visibility::Public, main)
}
