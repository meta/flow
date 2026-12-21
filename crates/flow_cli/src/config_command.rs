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
use flow_command_utils::cli::FromFlagArgs;
use flow_command_utils::cli::IgnoreVersionFlagArgs;
use flow_command_utils::cli::JsonFlagsArgs;
use flow_command_utils::cli::RootFlagArgs;
use flow_command_utils::cli::Visibility;
use flow_server_files::server_files_js;

#[derive(Parser, Debug)]
#[command(name = "config", about = "Read or write the .flowconfig file")]
struct CliArgs {
    #[command(flatten)]
    _from: FromFlagArgs,

    #[command(subcommand)]
    subcommand: ConfigSubcommand,
}

#[derive(Subcommand, Debug)]
enum ConfigSubcommand {
    /// Return path to .flowconfig
    #[command(name = "find", after_help = "e.g. flow config find /path/to/root")]
    Find(FindArgs),

    /// Validates the .flowconfig file
    #[command(
        name = "check",
        after_help = "e.g. flow config check /path/to/.flowconfig"
    )]
    Check(CheckArgs),
}

#[derive(Args, Debug)]
struct FindArgs {
    #[command(flatten)]
    base: BaseFlagsArgs,

    #[command(flatten)]
    json: JsonFlagsArgs,

    #[arg(value_name = "ROOT")]
    root: Option<String>,
}

#[derive(Args, Debug)]
struct CheckArgs {
    #[command(flatten)]
    base: BaseFlagsArgs,

    #[command(flatten)]
    json: JsonFlagsArgs,

    #[command(flatten)]
    root: RootFlagArgs,

    #[command(flatten)]
    ignore_version: IgnoreVersionFlagArgs,

    #[arg(value_name = "FILE")]
    file: Option<String>,
}

fn run_find(args: FindArgs) {
    let flowconfig_name = args.base.flowconfig_name;
    let flow_command_utils::JsonFlags { json, pretty } = args.json.into_json_flags();
    let root = flow_command_utils::guess_root(&flowconfig_name, args.root.as_deref())
        .to_string_lossy()
        .to_string();
    flow_event_logger::set_root(Some(root.clone()));
    if json || pretty {
        let json = serde_json::json!({ "root": root });
        flow_hh_json::print_json_endline(pretty, &json);
    } else {
        println!("{}", root);
    }
}

fn find_flowconfig(
    flowconfig_name: &str,
    root: Option<&str>,
    file: Option<&str>,
) -> (String, String) {
    match file {
        Some(file) => {
            if !std::path::Path::new(file).exists() {
                let msg = format!("Could not find file {}", file);
                eprintln!("{}", msg);
                flow_common_exit_status::exit(
                    flow_common_exit_status::FlowExitStatus::CouldNotFindFlowconfig,
                );
            }
            let root = std::path::Path::new(file)
                .parent()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|| ".".to_string());
            (file.to_string(), root)
        }
        None => {
            let root = flow_command_utils::guess_root(flowconfig_name, root);
            let file = server_files_js::config_file(flowconfig_name, &root);
            let root = root.to_string_lossy().to_string();
            (file, root)
        }
    }
}

fn json_of_issue(kind: &str, line: u32, msg: &str) -> serde_json::Value {
    serde_json::json!({
        "line": line,
        "message": msg,
        "level": kind,
    })
}

fn exit_with_json(pretty: bool, errors_json: serde_json::Value) -> ! {
    let code = flow_common_exit_status::FlowExitStatus::InvalidFlowconfig;
    let mut props = vec![("errors".to_string(), errors_json)];
    props.extend(flow_common_exit_status::json_props_of_t(code, None));
    let json = serde_json::Value::Object(props.into_iter().collect());
    flow_hh_json::print_json_endline(pretty, &json);
    flow_common_exit::unset_json_mode();
    flow_common_exit_status::exit(code);
}

fn run_check(args: CheckArgs) {
    let flowconfig_name = args.base.flowconfig_name;
    let flow_command_utils::JsonFlags { json, pretty } = args.json.into_json_flags();
    let root = args.root.root;
    let ignore_version = args.ignore_version.ignore_version;
    let file = args.file;
    let (file, root) = find_flowconfig(&flowconfig_name, root.as_deref(), file.as_deref());
    flow_event_logger::set_root(Some(root));
    match flow_config::get_with_ignored_version(&file, ignore_version) {
        Ok((config, warnings, _hash)) if warnings.is_empty() => {
            if !ignore_version {
                flow_command_utils::assert_version(&config);
            }
        }
        Ok((config, warnings, _hash)) => {
            if ignore_version {
                if json || pretty {
                    let json = serde_json::json!({});
                    flow_hh_json::print_json_endline(pretty, &json);
                }
            } else {
                flow_command_utils::assert_version(&config);
                if json || pretty {
                    let json = serde_json::Value::Array(
                        warnings
                            .iter()
                            .map(|flow_config::Warning(line, msg)| {
                                json_of_issue("warning", *line, msg)
                            })
                            .collect(),
                    );
                    exit_with_json(pretty, json);
                } else {
                    let errors: Vec<(u32, String)> = warnings
                        .iter()
                        .map(|flow_config::Warning(line, msg)| (*line, msg.clone()))
                        .collect();
                    flow_command_utils::flowconfig_multi_error(&errors);
                }
            }
        }
        Err(flow_config::Error(line, msg)) => {
            if json || pretty {
                let json = serde_json::Value::Array(vec![json_of_issue("error", line, &msg)]);
                exit_with_json(pretty, json);
            } else {
                flow_command_utils::flowconfig_multi_error(&[(line, msg)]);
            }
        }
    }
}

fn main(args: CliArgs) {
    match args.subcommand {
        ConfigSubcommand::Find(sub_args) => run_find(sub_args),
        ConfigSubcommand::Check(sub_args) => run_check(sub_args),
    }
}

pub(crate) fn command() -> ClapCommand {
    ClapCommand::new(Visibility::Public, main)
}
