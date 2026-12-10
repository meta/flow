/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::collections::BTreeSet;
use std::io;
use std::io::Write;
use std::path::Path;
use std::path::PathBuf;

use clap::Args;
use clap::CommandFactory;
use clap::Parser;
use flow_command_utils::ConnectParams;
use flow_command_utils::OffsetStyle;
use flow_command_utils::cli::BaseFlagsArgs;
use flow_command_utils::cli::ClapCommand;
use flow_command_utils::cli::ConnectAndJsonFlagsArgs;
use flow_command_utils::cli::ErrorFlagsCliArgs;
use flow_command_utils::cli::JsonVersionFlagArgs;
use flow_command_utils::cli::OffsetStyleFlagArgs;
use flow_command_utils::cli::StripRootFlagArgs;
use flow_command_utils::cli::Visibility;
use flow_command_utils::cli::format_two_columns;
use flow_common_errors::error_utils::ConcreteLocPrintableErrorSet;
use flow_common_errors::error_utils::PrintableError;
use flow_common_errors::error_utils::cli_output;
use flow_common_errors::error_utils::json_output;
use flow_parser::loc::Loc;
use flow_server_env::server_prot;

struct StatusArgs {
    root: PathBuf,
    output_json: bool,
    output_json_version: Option<json_output::JsonVersion>,
    offset_style: Option<OffsetStyle>,
    pretty: bool,
    error_flags: cli_output::ErrorFlags,
    strip_root: bool,
    show_lazy_status: bool,
}

#[derive(Args, Debug)]
struct StatusCommonArgs {
    #[command(flatten)]
    base: BaseFlagsArgs,

    #[command(flatten)]
    connect_and_json: ConnectAndJsonFlagsArgs,

    #[command(flatten)]
    json_version: JsonVersionFlagArgs,

    #[command(flatten)]
    offset_style: OffsetStyleFlagArgs,

    #[command(flatten)]
    error_flags: ErrorFlagsCliArgs,

    #[command(flatten)]
    strip_root: StripRootFlagArgs,

    /// Show whether the server is in lazy mode
    #[arg(long = "show-lazy-status")]
    show_lazy_status: bool,

    #[arg(value_name = "ROOT")]
    root: Option<String>,
}

#[derive(Parser, Debug)]
struct ExplicitStatusCliArgs {
    #[command(flatten)]
    common: StatusCommonArgs,
}

#[derive(Parser, Debug)]
#[command(name = "default")]
struct DefaultStatusCliArgs {
    #[command(flatten)]
    common: StatusCommonArgs,

    /// Print version number and exit
    #[arg(long)]
    version: bool,

    /// Show all commands including internal and experimental ones
    #[arg(long = "help-all")]
    help_all: bool,
}

fn request_status(
    flowconfig_name: &str,
    root: &Path,
    connect_flags: &ConnectParams,
    include_warnings: bool,
) -> (
    server_prot::response::StatusResponse,
    server_prot::response::LazyStats,
    Option<String>,
) {
    let request = server_prot::request::Command::STATUS { include_warnings };
    match flow_command_utils::connect_and_make_request(
        flowconfig_name,
        connect_flags,
        root,
        &request,
    ) {
        server_prot::response::Response::STATUS {
            status_response,
            lazy_stats,
            watcher_error,
        } => (status_response, lazy_stats, watcher_error),
        response => flow_command_utils::failwith_bad_response(&request, &response),
    }
}

pub(crate) fn status_json(flowconfig_name: &str, root: &Path) -> io::Result<serde_json::Value> {
    let (response, _, watcher_error) =
        request_status(flowconfig_name, root, &ConnectParams::default(), true);
    let mut json = match response {
        server_prot::response::StatusResponse::ERRORS {
            errors,
            warnings,
            suppressed_errors,
        } => json_output::full_status_json_of_errors(
            None,
            &suppressed_errors,
            json_output::JsonVersion::JsonV1,
            &None,
            flow_parser::offset_utils::OffsetKind::Utf8,
            &errors,
            &warnings,
        )(vec![]),
        server_prot::response::StatusResponse::NO_ERRORS => {
            serde_json::json!({"passed": true, "errors": []})
        }
        server_prot::response::StatusResponse::NOT_COVERED => {
            return Err(io::Error::other("Flow server did not cover this root"));
        }
    };
    if let Some(reason) = watcher_error {
        json["watcherError"] = serde_json::Value::String(reason);
    }
    Ok(json)
}

fn check_status(flowconfig_name: &str, args: &StatusArgs, connect_flags: &ConnectParams) {
    let (response, lazy_stats, watcher_error) = request_status(
        flowconfig_name,
        &args.root,
        connect_flags,
        args.error_flags.include_warnings,
    );
    if let Some(reason) = &watcher_error {
        eprintln!("Warning: Flow results may be stale: {reason}");
    }
    let strip_root = if args.strip_root {
        Some(args.root.clone())
    } else {
        None
    };
    let offset_kind = flow_command_utils::offset_kind_of_offset_style(args.offset_style);
    let print_json =
        |errors: &ConcreteLocPrintableErrorSet,
         warnings: &ConcreteLocPrintableErrorSet,
         suppressed_errors: &[(PrintableError<Loc>, BTreeSet<Loc>)]| {
            let strip_root = strip_root
                .as_deref()
                .map(|root| root.to_string_lossy().into_owned());
            let stdout = std::io::stdout();
            let mut out = stdout.lock();
            json_output::format_errors(
                &mut out,
                strip_root.as_deref(),
                suppressed_errors,
                args.pretty,
                args.output_json_version
                    .unwrap_or(json_output::JsonVersion::JsonV1),
                &None,
                offset_kind,
                errors,
                warnings,
            )(
                watcher_error
                    .iter()
                    .map(|reason| {
                        (
                            "watcherError".to_string(),
                            serde_json::Value::String(reason.clone()),
                        )
                    })
                    .collect(),
            )
            .expect("failed to write json errors");
            out.flush().expect("failed to flush json errors");
        };
    let lazy_msg = args.show_lazy_status.then(|| {
        if lazy_stats.lazy_mode {
            format!(
                "The Flow server is currently in lazy mode and is only checking {}/{} files.\nTo learn more, visit flow.org/en/docs/lang/lazy-modes",
                lazy_stats.checked_files, lazy_stats.total_files
            )
        } else {
            "The Flow server is not in lazy mode.".to_string()
        }
    });
    match response {
        server_prot::response::StatusResponse::ERRORS {
            errors,
            warnings,
            suppressed_errors,
        } => {
            let error_flags = &args.error_flags;
            let from = flow_event_logger::get_from_i_am_a_clown();
            if args.output_json {
                print_json(&errors, &warnings, &suppressed_errors)
            } else if matches!(from.as_deref(), Some("vim") | Some("emacs")) {
                let strip_root = strip_root
                    .as_deref()
                    .map(|root| root.to_string_lossy().into_owned());
                let stdout = std::io::stdout();
                let mut out = stdout.lock();
                flow_common_errors::error_utils::vim_emacs_output::print_errors(
                    strip_root.as_deref(),
                    &mut out,
                    &errors,
                    &warnings,
                )
                .expect("failed to write vim/emacs errors");
                out.flush().expect("failed to flush vim/emacs errors");
            } else {
                let mut cli_errors = errors.clone();
                for (error, _) in &suppressed_errors {
                    cli_errors.add(error.clone());
                }
                let stdout = std::io::stdout();
                let mut out = stdout.lock();
                flow_common_errors::error_utils::cli_output::print_errors(
                    &mut out,
                    error_flags,
                    &None,
                    strip_root.as_deref(),
                    &cli_errors,
                    &warnings,
                    lazy_msg.as_deref(),
                )
                .expect("failed to write cli errors");
                out.flush().expect("failed to flush cli errors");
            }
            flow_common_exit_status::exit(flow_command_utils::get_check_or_status_exit_code(
                &errors,
                &warnings,
                error_flags.max_warnings,
            ))
        }
        server_prot::response::StatusResponse::NO_ERRORS => {
            if args.output_json {
                print_json(
                    &ConcreteLocPrintableErrorSet::empty(),
                    &ConcreteLocPrintableErrorSet::empty(),
                    &[],
                )
            } else {
                println!("No errors!");
                if let Some(msg) = &lazy_msg {
                    println!("\n{}", msg);
                }
            }
            flow_common_exit_status::exit(flow_common_exit_status::FlowExitStatus::NoError)
        }
        server_prot::response::StatusResponse::NOT_COVERED => {
            let msg = "Why on earth did the server respond with NOT_COVERED?";
            eprintln!("{}", msg);
            flow_common_exit_status::exit(flow_common_exit_status::FlowExitStatus::UnknownError)
        }
    }
}

fn run_status_common(args: StatusCommonArgs) {
    let base_flags = args.base.into_base_flags();
    let flowconfig_name = base_flags.flowconfig_name;
    let root = flow_command_utils::guess_root(&flowconfig_name, args.root.as_deref());

    let (connect_flags, json, pretty) = args.connect_and_json.into_connect_and_json();
    let json_version = args.json_version.into_json_version();
    let offset_style = args.offset_style.into_offset_style();
    let json = json || json_version.is_some() || pretty;

    let error_flags_args = args.error_flags.into_error_flags_args();
    let error_flags = flow_command_utils::collect_error_flags(
        error_flags_args.color,
        error_flags_args.include_warnings,
        error_flags_args.max_warnings,
        error_flags_args.one_line,
        error_flags_args.list_files,
        error_flags_args.show_all_errors,
        error_flags_args.show_all_branches,
        error_flags_args.unicode,
        error_flags_args.message_width,
    );

    let status_args = StatusArgs {
        root,
        output_json: json,
        output_json_version: json_version,
        offset_style,
        pretty,
        error_flags,
        strip_root: args.strip_root.strip_root,
        show_lazy_status: args.show_lazy_status,
    };

    check_status(&flowconfig_name, &status_args, &connect_flags)
}

fn print_help_all(command_info: &[CommandInfo]) {
    let by_visibility = |visibility| {
        let mut result: Vec<_> = command_info
            .iter()
            .filter(|command| command.visibility == visibility)
            .map(|command| (command.name.clone(), command.doc.clone()))
            .collect();
        result.sort_by(|(a, _), (b, _)| a.cmp(b));
        result
    };
    let public = by_visibility(Visibility::Public);
    let experimental = by_visibility(Visibility::Experimental);
    let internal = by_visibility(Visibility::Internal);
    let col_width = 1 + public
        .iter()
        .chain(experimental.iter())
        .chain(internal.iter())
        .map(|(name, _)| name.len())
        .max()
        .unwrap_or(0);
    let fmt = |commands: &[(String, String)]| format_two_columns(Some(col_width), 1, commands);
    let mut help_all = format!(
        "Documentation: {}\n\nUsage: {} [COMMAND] \n\nValid values for COMMAND:\n{}\n",
        crate::extra_commands::docs_url(),
        flow_command_utils::exe_name(),
        fmt(&public),
    );
    if !experimental.is_empty() {
        help_all.push_str(&format!(
            "\nExperimental commands (may change or be removed):\n{}\n",
            fmt(&experimental),
        ));
    }
    if !internal.is_empty() {
        help_all.push_str(&format!(
            "\nInternal commands (not part of the public API):\n{}\n",
            fmt(&internal),
        ));
    }
    print!("{}", help_all);
    flow_common_exit_status::exit(flow_common_exit_status::FlowExitStatus::NoError);
}

fn run_default(args: DefaultStatusCliArgs, command_info: &[CommandInfo]) {
    if args.version {
        flow_command_utils::print_version();
        flow_common_exit_status::exit(flow_common_exit_status::FlowExitStatus::NoError);
    }
    if args.help_all {
        print_help_all(command_info);
    }
    run_status_common(args.common)
}

pub(crate) struct CommandInfo {
    pub(crate) name: String,
    pub(crate) doc: String,
    pub(crate) visibility: Visibility,
}

fn explicit_command(name: &'static str) -> ClapCommand {
    let about = "(default) Shows current Flow errors by asking the Flow server";
    let after_help = "\
Flow will search upward for a .flowconfig file, beginning at ROOT.
ROOT is assumed to be the current directory if unspecified.
A server will be started if none is running over ROOT.";
    ClapCommand::with_command::<ExplicitStatusCliArgs>(
        Visibility::Public,
        move || {
            ExplicitStatusCliArgs::command()
                .name(name)
                .about(about)
                .after_help(after_help)
        },
        |args| run_status_common(args.common),
    )
}

pub(crate) fn status_command() -> ClapCommand {
    explicit_command("status")
}

pub(crate) fn check_command() -> ClapCommand {
    explicit_command("check")
}

pub(crate) fn default_command(command_info: Vec<CommandInfo>) -> ClapCommand {
    let mut public_command_info = command_info
        .iter()
        .filter(|command| command.visibility == Visibility::Public)
        .map(|command| (command.name.clone(), command.doc.clone()))
        .collect::<Vec<_>>();
    public_command_info.sort_by(|(a, _), (b, _)| a.cmp(b));
    let cmd_usage = format_two_columns(None, 1, &public_command_info);
    let before_help = format!(
        "Documentation: {}\n\nUsage: {} [COMMAND]\n\nValid values for COMMAND:\n{}\n\nDefault values if unspecified:\n  COMMAND\tstatus",
        crate::extra_commands::docs_url(),
        flow_command_utils::exe_name(),
        cmd_usage
    );
    ClapCommand::with_command::<DefaultStatusCliArgs>(
        Visibility::Internal,
        move || {
            DefaultStatusCliArgs::command()
                .name("default")
                .about("")
                .before_help(before_help.clone())
        },
        move |args| run_default(args, &command_info),
    )
}
