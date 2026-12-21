/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::io::Write;

use clap::Args;
use clap::Parser;
use clap::Subcommand;
use flow_command_utils::cli::BaseFlagsArgs;
use flow_command_utils::cli::ClapCommand;
use flow_command_utils::cli::ConnectAndJsonFlagsArgs;
use flow_command_utils::cli::PathFlagArgs;
use flow_command_utils::cli::RootFlagArgs;
use flow_command_utils::cli::StripRootFlagArgs;
use flow_command_utils::cli::VerboseFlagsArgs;
use flow_command_utils::cli::Visibility;
use flow_command_utils::cli::WaitForRecheckFlagArgs;
use flow_parser::file_key;
use flow_parser::file_key::FileKey;
use flow_parser::loc::Loc;
use flow_parser::loc::Position;
use flow_parser_utils_output::replacement_printer;
use flow_server_env::server_prot;
use flow_server_utils::file_input::FileInput;

#[derive(Parser, Debug)]
#[command(name = "autofix", about = "Automatically insert type annotations")]
struct CliArgs {
    #[command(subcommand)]
    subcommand: AutofixSubcommand,
}

#[derive(Subcommand, Debug)]
enum AutofixSubcommand {
    /// [EXPERIMENTAL] Insert type information at file and position
    #[command(
        name = "insert-type",
        after_help = "e.g. flow autofix insert-type foo.js 12 3\nor   flow autofix insert-type 12 3 < foo.js"
    )]
    InsertType(insert_type::InsertTypeArgs),

    /// [EXPERIMENTAL] automatically fix missing-local-annot errors
    #[command(name = "missing-local-annot")]
    MissingLocalAnnot(missing_local_annot::MissingLocalAnnotArgs),

    /// [EXPERIMENTAL] automatically fix signature verification errors
    #[command(name = "exports")]
    Exports(exports::ExportsArgs),
}

// This module implements the flow command `autofix insert-type` which inserts
// a type annotation in a file at a position.
mod insert_type {
    use super::*;

    #[derive(Args, Debug)]
    pub(super) struct InsertTypeArgs {
        #[command(flatten)]
        pub(super) base: BaseFlagsArgs,

        #[command(flatten)]
        pub(super) connect_and_json: ConnectAndJsonFlagsArgs,

        #[command(flatten)]
        pub(super) root: RootFlagArgs,

        #[command(flatten)]
        pub(super) strip_root: StripRootFlagArgs,

        #[command(flatten)]
        pub(super) verbose: VerboseFlagsArgs,

        #[command(flatten)]
        pub(super) path: PathFlagArgs,

        #[command(flatten)]
        pub(super) wait_for_recheck: WaitForRecheckFlagArgs,

        /// Restrict the number of valid positions for each annotation
        #[arg(long = "strict-location")]
        pub(super) strict_location: bool,

        /// Overwrite the input file or file specified by the path flag
        #[arg(long = "in-place")]
        pub(super) in_place: bool,

        /// Omit type arguments when defaults exist and match the provided type argument
        #[arg(long = "omit-typearg-defaults")]
        pub(super) omit_typearg_defaults: bool,

        #[arg(value_name = "ARGS")]
        pub(super) args: Vec<String>,
    }

    fn handle_error(code: flow_common_exit_status::FlowExitStatus, msg: &str) -> ! {
        eprintln!("{}", msg);
        flow_common_exit_status::exit(code);
    }

    // Returns (loc, source_path_opt). The source path is a raw absolute string;
    // File_key construction is deferred until after roots are initialized.
    fn parse_args(args: &[String]) -> (Loc, Option<String>) {
        let parse_pos = |line: &str, col: &str| -> Position {
            let line: i32 = line.parse().unwrap_or_else(|_| {
                handle_error(
                    flow_common_exit_status::FlowExitStatus::UnknownError,
                    "flow autofix insert-type: failed to parse position",
                )
            });
            let col: i32 = col.parse().unwrap_or_else(|_| {
                handle_error(
                    flow_common_exit_status::FlowExitStatus::UnknownError,
                    "flow autofix insert-type: failed to parse position",
                )
            });
            let (line, column) = flow_command_utils::convert_input_pos(line, col);
            Position { line, column }
        };
        match args {
            [start_line, start_col, end_line, end_col] => {
                let start = parse_pos(start_line, start_col);
                let end = parse_pos(end_line, end_col);
                (
                    Loc {
                        source: None,
                        start,
                        end,
                    },
                    None,
                )
            }
            [start_line, start_col] => {
                let start = parse_pos(start_line, start_col);
                (
                    Loc {
                        source: None,
                        start,
                        end: start,
                    },
                    None,
                )
            }
            [file, rest @ ..] if rest.len() == 2 || rest.len() == 4 => {
                let (loc, _) = parse_args(rest);
                (loc, Some(flow_command_utils::expand_path(file)))
            }
            [] => handle_error(
                flow_common_exit_status::FlowExitStatus::UnknownError,
                "flow autofix insert-type: No position given",
            ),
            _ => handle_error(
                flow_common_exit_status::FlowExitStatus::UnknownError,
                "flow autofix insert-type: Invalid position given",
            ),
        }
    }

    fn select_output_channel(
        in_place: bool,
        path: Option<&str>,
        source_path: Option<&str>,
    ) -> Box<dyn Write> {
        match (in_place, path, source_path) {
            (false, _, _) => Box::new(std::io::stdout()),
            (true, Some(p), _) | (true, None, Some(p)) => {
                Box::new(std::fs::File::create(p).unwrap_or_else(|_| {
                    handle_error(
                        flow_common_exit_status::FlowExitStatus::PathIsNotAFile,
                        &format!("failed to open output file: {}", p),
                    )
                }))
            }
            (true, None, None) => handle_error(
                flow_common_exit_status::FlowExitStatus::UnknownError,
                "Flow: --in-place flag used without input file or explicit path",
            ),
        }
    }

    fn handle_ok(
        patch: &replacement_printer::Patch,
        input: &FileInput,
        in_place: bool,
        path: Option<&str>,
        source_path: Option<&str>,
    ) {
        match input.content_of_file_input() {
            Ok(content) => {
                let mut out = select_output_channel(in_place, path, source_path);
                out.write_all(replacement_printer::print(patch, &content).as_bytes())
                    .unwrap();
                out.flush().unwrap();
            }
            Err(msg) => handle_error(flow_common_exit_status::FlowExitStatus::UnknownError, &msg),
        }
    }

    pub(super) fn main(args: InsertTypeArgs) {
        let base_flags = args.base.into_base_flags();
        let (connect_flags, json, _pretty) = args.connect_and_json.into_connect_and_json();
        let root_arg = args.root.root;
        let strip_root_arg = args.strip_root.strip_root;
        let verbose = args.verbose.into_verbose();
        let path = args.path.path;
        let wait_for_recheck = args.wait_for_recheck.wait_for_recheck;
        let location_is_strict = args.strict_location;
        let in_place = args.in_place;
        let omit_targ_defaults = args.omit_typearg_defaults;
        let raw_args = args.args;

        let (target, source_path) = parse_args(&raw_args);
        let input = flow_command_utils::get_file_from_filename_or_stdin(
            "insert type",
            source_path.as_deref(),
            path.as_deref(),
        );
        let root = flow_command_utils::get_the_root(
            &base_flags.flowconfig_name,
            root_arg.as_deref(),
            Some(&input),
        );
        // Set root before constructing File_key so the suffix is root-relative,
        // matching the server's File_key values.
        file_key::set_project_root(&root.to_string_lossy());
        let mut target = target;
        if let Some(abs) = source_path.as_ref() {
            target.source = Some(FileKey::source_file_of_absolute(abs));
        }
        // TODO Figure out how to implement root striping
        let _strip_root = if strip_root_arg {
            Some(root.clone())
        } else {
            None
        };
        let flowconfig_name = &base_flags.flowconfig_name;
        if !json && verbose.is_some() {
            eprintln!("NOTE: --verbose writes to the server log file");
        }
        let request = server_prot::request::Command::INSERT_TYPE {
            input: input.clone(),
            target,
            verbose,
            location_is_strict,
            wait_for_recheck,
            omit_targ_defaults,
        };
        let result = flow_command_utils::connect_and_make_request(
            flowconfig_name,
            &connect_flags,
            &root,
            &request,
        );
        match result {
            server_prot::response::Response::INSERT_TYPE(Err(err)) => {
                handle_error(flow_common_exit_status::FlowExitStatus::UnknownError, &err)
            }
            // TODO implement a more useful set of error conditions
            server_prot::response::Response::INSERT_TYPE(Ok(resp)) => handle_ok(
                &resp,
                &input,
                in_place,
                path.as_deref(),
                source_path.as_deref(),
            ),
            _ => handle_error(
                flow_common_exit_status::FlowExitStatus::UnknownError,
                "Flow: invalid server response",
            ),
        }
    }
}

mod missing_local_annot {
    use super::*;

    #[derive(Args, Debug)]
    pub(super) struct MissingLocalAnnotArgs {
        #[command(flatten)]
        pub(super) base: BaseFlagsArgs,

        #[command(flatten)]
        pub(super) connect_and_json: ConnectAndJsonFlagsArgs,

        #[command(flatten)]
        pub(super) root: RootFlagArgs,

        #[command(flatten)]
        pub(super) _strip_root: StripRootFlagArgs,

        #[command(flatten)]
        pub(super) verbose: VerboseFlagsArgs,

        #[command(flatten)]
        pub(super) path: PathFlagArgs,

        #[command(flatten)]
        pub(super) wait_for_recheck: WaitForRecheckFlagArgs,

        /// Overwrite the input file or file specified by the path flag
        #[arg(long = "in-place")]
        pub(super) in_place: bool,

        #[arg(value_name = "FILE")]
        pub(super) file: String,
    }

    fn handle_error(code: flow_common_exit_status::FlowExitStatus, msg: &str) -> ! {
        eprintln!("{}", msg);
        flow_common_exit_status::exit(code);
    }

    fn select_output_channel(
        in_place: bool,
        path: Option<&str>,
        source_path: &str,
    ) -> Box<dyn Write> {
        match (in_place, path) {
            (false, _) => Box::new(std::io::stdout()),
            (true, Some(p)) => Box::new(std::fs::File::create(p).unwrap_or_else(|_| {
                handle_error(
                    flow_common_exit_status::FlowExitStatus::PathIsNotAFile,
                    &format!("failed to open output file: {}", p),
                )
            })),
            (true, None) => Box::new(std::fs::File::create(source_path).unwrap_or_else(|_| {
                handle_error(
                    flow_common_exit_status::FlowExitStatus::PathIsNotAFile,
                    &format!("failed to open output file: {}", source_path),
                )
            })),
        }
    }

    fn handle_ok(
        patch: &replacement_printer::Patch,
        input: &FileInput,
        in_place: bool,
        path: Option<&str>,
        source_path: &str,
    ) {
        let write_patch = |content: &str| {
            let mut out = select_output_channel(in_place, path, source_path);
            out.write_all(replacement_printer::print(patch, content).as_bytes())
                .unwrap();
            out.flush().unwrap();
        };
        match input.content_of_file_input() {
            Ok(content) => write_patch(&content),
            Err(msg) => handle_error(flow_common_exit_status::FlowExitStatus::UnknownError, &msg),
        }
    }

    pub(super) fn main(args: MissingLocalAnnotArgs) {
        let base_flags = args.base.into_base_flags();
        let (connect_flags, json, _pretty) = args.connect_and_json.into_connect_and_json();
        let root_arg = args.root.root;
        let verbose = args.verbose.into_verbose();
        let path = args.path.path;
        let wait_for_recheck = args.wait_for_recheck.wait_for_recheck;
        let in_place = args.in_place;
        let file = args.file;

        let source_path = flow_command_utils::expand_path(&file);
        let input = flow_command_utils::get_file_from_filename_or_stdin(
            "missing-local-annot",
            Some(source_path.as_str()),
            path.as_deref(),
        );
        let root = flow_command_utils::get_the_root(
            &base_flags.flowconfig_name,
            root_arg.as_deref(),
            Some(&input),
        );
        let flowconfig_name = &base_flags.flowconfig_name;
        if !json && verbose.is_some() {
            eprintln!("NOTE: --verbose writes to the server log file");
        }
        let request = server_prot::request::Command::AUTOFIX_MISSING_LOCAL_ANNOT {
            input: input.clone(),
            verbose,
            wait_for_recheck,
        };
        let result = flow_command_utils::connect_and_make_request(
            flowconfig_name,
            &connect_flags,
            &root,
            &request,
        );
        match result {
            server_prot::response::Response::AUTOFIX_MISSING_LOCAL_ANNOT(Err(err)) => {
                handle_error(flow_common_exit_status::FlowExitStatus::UnknownError, &err)
            }
            server_prot::response::Response::AUTOFIX_MISSING_LOCAL_ANNOT(Ok(patch)) => {
                handle_ok(&patch, &input, in_place, path.as_deref(), &source_path)
            }
            _ => handle_error(
                flow_common_exit_status::FlowExitStatus::UnknownError,
                "Flow: invalid server response",
            ),
        }
    }
}

mod exports {
    use super::*;

    #[derive(Args, Debug)]
    pub(super) struct ExportsArgs {
        #[command(flatten)]
        pub(super) base: BaseFlagsArgs,

        #[command(flatten)]
        pub(super) connect_and_json: ConnectAndJsonFlagsArgs,

        #[command(flatten)]
        pub(super) root: RootFlagArgs,

        #[command(flatten)]
        pub(super) _strip_root: StripRootFlagArgs,

        #[command(flatten)]
        pub(super) verbose: VerboseFlagsArgs,

        #[command(flatten)]
        pub(super) path: PathFlagArgs,

        #[command(flatten)]
        pub(super) wait_for_recheck: WaitForRecheckFlagArgs,

        /// Overwrite the input file or file specified by the path flag
        #[arg(long = "in-place")]
        pub(super) in_place: bool,

        /// Write the results even if errors are encountered
        #[arg(long)]
        pub(super) force: bool,

        #[arg(value_name = "FILE")]
        pub(super) file: String,
    }

    fn handle_error(code: flow_common_exit_status::FlowExitStatus, msg: &str) -> ! {
        eprintln!("{}", msg);
        flow_common_exit_status::exit(code);
    }

    fn select_output_channel(
        in_place: bool,
        path: Option<&str>,
        source_path: &str,
    ) -> Box<dyn Write> {
        match (in_place, path) {
            (false, _) => Box::new(std::io::stdout()),
            (true, Some(p)) => Box::new(std::fs::File::create(p).unwrap_or_else(|_| {
                handle_error(
                    flow_common_exit_status::FlowExitStatus::PathIsNotAFile,
                    &format!("failed to open output file: {}", p),
                )
            })),
            (true, None) => Box::new(std::fs::File::create(source_path).unwrap_or_else(|_| {
                handle_error(
                    flow_common_exit_status::FlowExitStatus::PathIsNotAFile,
                    &format!("failed to open output file: {}", source_path),
                )
            })),
        }
    }

    const AVG_ERROR_SIZE: usize = 100;

    fn append_errors(errors: &[String]) -> String {
        let mut buff = String::with_capacity(AVG_ERROR_SIZE * errors.len());
        for error in errors {
            buff.push_str(error);
        }
        buff
    }

    fn handle_ok(
        patch: &replacement_printer::Patch,
        errors: &[String],
        input: &FileInput,
        in_place: bool,
        forced: bool,
        path: Option<&str>,
        source_path: &str,
    ) {
        let write_patch = |content: &str| {
            let mut out = select_output_channel(in_place, path, source_path);
            out.write_all(replacement_printer::print(patch, content).as_bytes())
                .unwrap();
            out.flush().unwrap();
        };
        match (input.content_of_file_input(), errors, forced) {
            (Ok(content), [], _) | (Ok(content), _, true) => {
                eprint!("{}", append_errors(errors));
                write_patch(&content);
            }
            (Ok(_), errors, false) => handle_error(
                flow_common_exit_status::FlowExitStatus::UnknownError,
                &append_errors(errors),
            ),
            (Err(msg), _, _) => {
                handle_error(flow_common_exit_status::FlowExitStatus::UnknownError, &msg)
            }
        }
    }

    pub(super) fn main(args: ExportsArgs) {
        let base_flags = args.base.into_base_flags();
        let (connect_flags, json, _pretty) = args.connect_and_json.into_connect_and_json();
        let root_arg = args.root.root;
        let verbose = args.verbose.into_verbose();
        let path = args.path.path;
        let wait_for_recheck = args.wait_for_recheck.wait_for_recheck;
        let in_place = args.in_place;
        let forced = args.force;
        let file = args.file;

        let source_path = flow_command_utils::expand_path(&file);
        let input = flow_command_utils::get_file_from_filename_or_stdin(
            "exports",
            Some(source_path.as_str()),
            path.as_deref(),
        );
        let root = flow_command_utils::get_the_root(
            &base_flags.flowconfig_name,
            root_arg.as_deref(),
            Some(&input),
        );
        let flowconfig_name = &base_flags.flowconfig_name;
        if !json && verbose.is_some() {
            eprintln!("NOTE: --verbose writes to the server log file");
        }
        let request = server_prot::request::Command::AUTOFIX_EXPORTS {
            input: input.clone(),
            verbose,
            wait_for_recheck,
        };
        let result = flow_command_utils::connect_and_make_request(
            flowconfig_name,
            &connect_flags,
            &root,
            &request,
        );
        match result {
            server_prot::response::Response::AUTOFIX_EXPORTS(Err(err)) => {
                handle_error(flow_common_exit_status::FlowExitStatus::UnknownError, &err)
            }
            server_prot::response::Response::AUTOFIX_EXPORTS(Ok((patch, errors))) => handle_ok(
                &patch,
                &errors,
                &input,
                in_place,
                forced,
                path.as_deref(),
                &source_path,
            ),
            _ => handle_error(
                flow_common_exit_status::FlowExitStatus::UnknownError,
                "Flow: invalid server response",
            ),
        }
    }
}

fn main(args: CliArgs) {
    match args.subcommand {
        AutofixSubcommand::InsertType(sub_args) => insert_type::main(sub_args),
        AutofixSubcommand::MissingLocalAnnot(sub_args) => missing_local_annot::main(sub_args),
        AutofixSubcommand::Exports(sub_args) => exports::main(sub_args),
    }
}

pub(crate) fn command() -> ClapCommand {
    ClapCommand::new(Visibility::Internal, main)
}
