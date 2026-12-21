/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::collections::BTreeSet;
use std::io::Write;
use std::path::PathBuf;

use clap::Parser;
use flow_command_utils::cli::BaseFlagsArgs;
use flow_command_utils::cli::ClapCommand;
use flow_command_utils::cli::ConnectAndJsonFlagsArgs;
use flow_command_utils::cli::ErrorFlagsCliArgs;
use flow_command_utils::cli::JsonVersionFlagArgs;
use flow_command_utils::cli::OffsetStyleFlagArgs;
use flow_command_utils::cli::RootFlagArgs;
use flow_command_utils::cli::StripRootFlagArgs;
use flow_command_utils::cli::VerboseFlagsArgs;
use flow_command_utils::cli::Visibility;
use flow_command_utils::cli::WaitForRecheckFlagArgs;
use flow_common_errors::error_utils::ConcreteLocPrintableErrorSet;
use flow_common_errors::error_utils::PrintableError;
use flow_parser::loc::Loc;
use flow_server_env::server_prot;
use flow_server_utils::file_input::FileInput;

//***********************************************************************
// flow check-contents command
//***********************************************************************

#[derive(Parser, Debug)]
#[command(
    name = "check-contents",
    about = "Run typechecker on contents from stdin",
    after_help = "\
Runs a flow check on the contents of stdin. If FILE is provided, then
check-contents pretends that the contents of stdin come from FILE

e.g. flow check-contents < foo.js
or   flow check-contents foo.js < foo.js"
)]
struct Args {
    #[command(flatten)]
    base: BaseFlagsArgs,

    #[command(flatten)]
    connect_and_json: ConnectAndJsonFlagsArgs,

    #[command(flatten)]
    json_version: JsonVersionFlagArgs,

    #[command(flatten)]
    offset_style: OffsetStyleFlagArgs,

    #[command(flatten)]
    root: RootFlagArgs,

    #[command(flatten)]
    error_flags: ErrorFlagsCliArgs,

    #[command(flatten)]
    strip_root: StripRootFlagArgs,

    #[command(flatten)]
    verbose: VerboseFlagsArgs,

    #[command(flatten)]
    wait_for_recheck: WaitForRecheckFlagArgs,

    /// Ignore absence of an @flow pragma
    #[arg(long)]
    all: bool,

    #[arg(value_name = "FILE")]
    filename: Option<String>,
}

fn main(args: Args) {
    let base_flags = args.base.into_base_flags();
    let (option_values, json, pretty) = args.connect_and_json.into_connect_and_json();
    let json_version = args.json_version.into_json_version();
    let offset_style = args.offset_style.into_offset_style();
    let root = args.root.root;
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
    let strip_root = args.strip_root.strip_root;
    let verbose = args.verbose.into_verbose();
    let wait_for_recheck = args.wait_for_recheck.wait_for_recheck;
    let all = args.all;
    let file = args.filename;

    let file = flow_command_utils::get_file_from_filename_or_stdin(
        "check-contents",
        None,
        file.as_deref(),
    );
    let flowconfig_name = base_flags.flowconfig_name;
    let root = flow_command_utils::guess_root(
        &flowconfig_name,
        match root.as_deref() {
            Some(root) => Some(root),
            None => file.path_of_file_input(),
        },
    );
    // pretty implies json
    let json = json || json_version.is_some() || pretty;
    let offset_kind = flow_command_utils::offset_kind_of_offset_style(offset_style);
    if !option_values.quiet && verbose.is_some() {
        eprintln!("NOTE: --verbose writes to the server log file");
    }

    let include_warnings = error_flags.include_warnings;
    let request = server_prot::request::Command::CHECK_FILE {
        input: file.clone(),
        verbose,
        force: all,
        include_warnings,
        wait_for_recheck,
    };
    let server_response = flow_command_utils::connect_and_make_request(
        &flowconfig_name,
        &option_values,
        &root,
        &request,
    );
    let response = match server_response {
        server_prot::response::Response::CHECK_FILE(response) => response,
        response => flow_command_utils::failwith_bad_response(&request, &response),
    };
    let stdin_file = match &file {
        FileInput::FileContent(None, contents) => Some((PathBuf::from("-"), contents.to_string())),
        FileInput::FileContent(Some(path), contents) => {
            Some((PathBuf::from(path), contents.to_string()))
        }
        _ => None,
    };
    let strip_root = if strip_root { Some(root) } else { None };
    let print_json =
        |errors: &ConcreteLocPrintableErrorSet,
         warnings: &ConcreteLocPrintableErrorSet,
         suppressed_errors: &[(PrintableError<Loc>, BTreeSet<Loc>)]| {
            let strip_root = strip_root
                .as_deref()
                .map(|root| root.to_string_lossy().into_owned());
            let stdout = std::io::stdout();
            let mut out = stdout.lock();
            flow_common_errors::error_utils::json_output::print_errors_with_offset_kind(
                &mut out,
                strip_root.as_deref(),
                suppressed_errors,
                pretty,
                json_version
                    .unwrap_or(flow_common_errors::error_utils::json_output::JsonVersion::JsonV1),
                &stdin_file,
                offset_kind,
                errors,
                warnings,
            )
            .expect("failed to write json errors");
            out.flush().expect("failed to flush json errors");
        };
    match response {
        server_prot::response::StatusResponse::ERRORS {
            errors,
            warnings,
            suppressed_errors,
        } => {
            if json {
                print_json(&errors, &warnings, &suppressed_errors)
            } else {
                let stdout = std::io::stdout();
                let mut out = stdout.lock();
                flow_common_errors::error_utils::cli_output::print_errors(
                    &mut out,
                    &error_flags,
                    &stdin_file,
                    strip_root.as_deref(),
                    &errors,
                    &warnings,
                    None,
                )
                .expect("failed to write cli errors");
                out.flush().expect("failed to flush cli errors");
                // Return a successful exit code if there were only warnings.
                flow_common_exit_status::exit(flow_command_utils::get_check_or_status_exit_code(
                    &errors,
                    &warnings,
                    error_flags.max_warnings,
                ))
            }
        }
        server_prot::response::StatusResponse::NO_ERRORS => {
            if json {
                print_json(
                    &ConcreteLocPrintableErrorSet::empty(),
                    &ConcreteLocPrintableErrorSet::empty(),
                    &[],
                )
            } else {
                let stdout = std::io::stdout();
                let mut out = stdout.lock();
                writeln!(out, "No errors!").expect("failed to write success output");
                out.flush().expect("failed to flush success output");
            }
            flow_common_exit_status::exit(flow_common_exit_status::FlowExitStatus::NoError)
        }
        server_prot::response::StatusResponse::NOT_COVERED => {
            if json {
                print_json(
                    &ConcreteLocPrintableErrorSet::empty(),
                    &ConcreteLocPrintableErrorSet::empty(),
                    &[],
                )
            } else {
                let stdout = std::io::stdout();
                let mut out = stdout.lock();
                writeln!(out, "File is not @flow!").expect("failed to write not-covered output");
                out.flush().expect("failed to flush not-covered output");
            }
            flow_common_exit_status::exit(flow_common_exit_status::FlowExitStatus::NoError)
        }
    }
}

pub(crate) fn command() -> ClapCommand {
    ClapCommand::new(Visibility::Public, main)
}
