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
use flow_command_utils::cli::ConnectFlagsArgs;
use flow_command_utils::cli::PathFlagArgs;
use flow_command_utils::cli::RootFlagArgs;
use flow_command_utils::cli::Visibility;
use flow_command_utils::cli::WaitForRecheckFlagArgs;
use flow_lsp::lsp_fmt;
use flow_parser_utils_output::replacement_printer;
use flow_parser_utils_output::replacement_printer::Patch;
use flow_server_env::server_prot;
use flow_server_utils::file_input::FileInput;

// This module implements the flow command `apply-code-action`
// which exposes LSP code-actions via the CLI
fn handle_error(code: Option<flow_common_exit_status::FlowExitStatus>, msg: &str) -> ! {
    eprintln!("{}", msg);
    flow_common_exit_status::exit(
        code.unwrap_or(flow_common_exit_status::FlowExitStatus::UnknownError),
    )
}

#[derive(Parser, Debug)]
#[command(
    name = "apply-code-action",
    about = "Apply code actions (quickfixes, imports)"
)]
struct CliArgs {
    #[command(subcommand)]
    subcommand: ApplyCodeActionSubcommand,
}

#[derive(Subcommand, Debug)]
enum ApplyCodeActionSubcommand {
    /// Runs all safe quickfixes. If requested, run one additional best effort quickfix
    #[command(name = "experimental.quickfix")]
    Quickfix(quickfix::QuickfixArgs),

    /// Runs the 'source.addMissingImports' code action
    #[command(name = "source.addMissingImports")]
    SourceAddMissingImports(source_add_missing_imports::AddMissingImportsArgs),

    /// Shows import suggestions for all unbound names in the file ranked by usage
    #[command(name = "suggestImports")]
    SuggestImports(suggest_imports::SuggestImportsArgs),
}

mod quickfix {
    use super::*;

    #[derive(Args, Debug)]
    pub(super) struct QuickfixArgs {
        #[command(flatten)]
        pub(super) base: BaseFlagsArgs,

        #[command(flatten)]
        pub(super) connect: ConnectFlagsArgs,

        #[command(flatten)]
        pub(super) root: RootFlagArgs,

        #[command(flatten)]
        pub(super) path: PathFlagArgs,

        #[command(flatten)]
        pub(super) wait_for_recheck: WaitForRecheckFlagArgs,

        /// Overwrite the input file
        #[arg(long = "in-place")]
        pub(super) in_place: bool,

        /// Whether to include one best effort quickfix
        #[arg(long = "include-best-effort-fix")]
        pub(super) include_best_effort_fix: bool,

        #[arg(value_name = "FILE")]
        pub(super) file: String,
    }

    fn handle_ok(in_place: bool, patch: &Patch, source_path: &str, input: &FileInput) {
        let write_patch = |content: &str| {
            let mut output_channel: Box<dyn Write> = if in_place {
                Box::new(std::fs::File::create(source_path).unwrap_or_else(|error| {
                    handle_error(None, &format!("{}: {}", source_path, error))
                }))
            } else {
                Box::new(std::io::stdout())
            };
            output_channel
                .write_all(replacement_printer::print(patch, content).as_bytes())
                .unwrap();
            output_channel.flush().unwrap();
        };
        match input.content_of_file_input() {
            Ok(content) => write_patch(&content),
            Err(msg) => handle_error(None, &msg),
        }
    }

    pub(super) fn main(args: QuickfixArgs) {
        let base_flags = args.base.into_base_flags();
        let connect_params = args.connect.into_connect_params();
        let root_arg = args.root.root;
        let path = args.path.path;
        let wait_for_recheck = args.wait_for_recheck.wait_for_recheck;
        let in_place = args.in_place;
        let include_best_effort_fix = args.include_best_effort_fix;
        let file = args.file;

        let source_path = flow_command_utils::expand_path(&file);
        let input = flow_command_utils::get_file_from_filename_or_stdin(
            "Apply available quickfixes",
            Some(source_path.as_str()),
            path.as_deref(),
        );
        let root = flow_command_utils::get_the_root(
            &base_flags.flowconfig_name,
            root_arg.as_deref(),
            Some(&input),
        );
        let flowconfig_name = base_flags.flowconfig_name;
        let request = server_prot::request::Command::APPLY_CODE_ACTION {
            input: input.clone(),
            action: server_prot::code_action::T::Quickfix {
                include_best_effort_fix,
            },
            wait_for_recheck,
        };
        let response = flow_command_utils::connect_and_make_request(
            &flowconfig_name,
            &connect_params,
            &root,
            &request,
        );
        match response {
            server_prot::response::Response::APPLY_CODE_ACTION(Ok(patch)) => {
                handle_ok(in_place, &patch, source_path.as_str(), &input)
            }
            _ => handle_error(None, "Flow: invalid server response"),
        }
    }
}

mod source_add_missing_imports {
    use super::*;

    #[derive(Args, Debug)]
    pub(super) struct AddMissingImportsArgs {
        #[command(flatten)]
        pub(super) base: BaseFlagsArgs,

        #[command(flatten)]
        pub(super) connect: ConnectFlagsArgs,

        #[command(flatten)]
        pub(super) root: RootFlagArgs,

        #[command(flatten)]
        pub(super) path: PathFlagArgs,

        #[command(flatten)]
        pub(super) wait_for_recheck: WaitForRecheckFlagArgs,

        /// Overwrite the input file
        #[arg(long = "in-place")]
        pub(super) in_place: bool,

        #[arg(value_name = "FILE")]
        pub(super) file: String,
    }

    fn handle_ok(in_place: bool, patch: &Patch, source_path: &str, input: &FileInput) {
        let write_patch = |content: &str| {
            let mut output_channel: Box<dyn Write> = if in_place {
                Box::new(std::fs::File::create(source_path).unwrap_or_else(|error| {
                    handle_error(None, &format!("{}: {}", source_path, error))
                }))
            } else {
                Box::new(std::io::stdout())
            };
            output_channel
                .write_all(replacement_printer::print(patch, content).as_bytes())
                .unwrap();
            output_channel.flush().unwrap();
        };
        match input.content_of_file_input() {
            Ok(content) => write_patch(&content),
            Err(msg) => handle_error(None, &msg),
        }
    }

    pub(super) fn main(args: AddMissingImportsArgs) {
        let base_flags = args.base.into_base_flags();
        let connect_params = args.connect.into_connect_params();
        let root_arg = args.root.root;
        let path = args.path.path;
        let wait_for_recheck = args.wait_for_recheck.wait_for_recheck;
        let in_place = args.in_place;
        let file = args.file;

        let source_path = flow_command_utils::expand_path(&file);
        let input = flow_command_utils::get_file_from_filename_or_stdin(
            "Add mising imports",
            Some(source_path.as_str()),
            path.as_deref(),
        );
        let root = flow_command_utils::get_the_root(
            &base_flags.flowconfig_name,
            root_arg.as_deref(),
            Some(&input),
        );
        let flowconfig_name = base_flags.flowconfig_name;
        let request = server_prot::request::Command::APPLY_CODE_ACTION {
            input: input.clone(),
            action: server_prot::code_action::T::SourceAddMissingImports,
            wait_for_recheck,
        };
        let response = flow_command_utils::connect_and_make_request(
            &flowconfig_name,
            &connect_params,
            &root,
            &request,
        );
        match response {
            server_prot::response::Response::APPLY_CODE_ACTION(Ok(patch)) => {
                handle_ok(in_place, &patch, source_path.as_str(), &input)
            }
            _ => handle_error(None, "Flow: invalid server response"),
        }
    }
}

mod suggest_imports {
    use super::*;

    #[derive(Args, Debug)]
    pub(super) struct SuggestImportsArgs {
        #[command(flatten)]
        pub(super) base: BaseFlagsArgs,

        #[command(flatten)]
        pub(super) connect_and_json: ConnectAndJsonFlagsArgs,

        #[command(flatten)]
        pub(super) root: RootFlagArgs,

        #[command(flatten)]
        pub(super) path: PathFlagArgs,

        #[command(flatten)]
        pub(super) wait_for_recheck: WaitForRecheckFlagArgs,

        /// Overwrite the input file
        #[arg(long = "in-place")]
        pub(super) _in_place: bool,

        #[arg(value_name = "FILE")]
        pub(super) file: String,
    }

    fn handle_ok(
        pretty: bool,
        lsp_result: std::collections::BTreeMap<
            String,
            Vec<server_prot::response::CodeActionOrCommand>,
        >,
    ) {
        let result_json = serde_json::Value::Object(
            lsp_result
                .into_iter()
                .map(|(name, result)| (name, lsp_fmt::print_code_action_result("", &result)))
                .collect::<serde_json::Map<String, serde_json::Value>>(),
        );
        flow_hh_json::print_json_endline(pretty, &result_json);
    }

    pub(super) fn main(args: SuggestImportsArgs) {
        let base_flags = args.base.into_base_flags();
        let json = args.connect_and_json.json.json;
        let pretty = args.connect_and_json.json.pretty;
        let mut connect_params = args.connect_and_json.connect.into_connect_params();
        connect_params.quiet = connect_params.quiet || json || pretty;
        let root_arg = args.root.root;
        let path = args.path.path;
        let wait_for_recheck = args.wait_for_recheck.wait_for_recheck;
        let file = args.file;

        let source_path = flow_command_utils::expand_path(&file);
        let input = flow_command_utils::get_file_from_filename_or_stdin(
            "Show import suggestions",
            Some(source_path.as_str()),
            path.as_deref(),
        );
        let root = flow_command_utils::get_the_root(
            &base_flags.flowconfig_name,
            root_arg.as_deref(),
            Some(&input),
        );
        let flowconfig_name = base_flags.flowconfig_name;
        let request = server_prot::request::Command::APPLY_CODE_ACTION {
            input,
            action: server_prot::code_action::T::SuggestImports,
            wait_for_recheck,
        };
        let response = flow_command_utils::connect_and_make_request(
            &flowconfig_name,
            &connect_params,
            &root,
            &request,
        );
        match response {
            server_prot::response::Response::SUGGEST_IMPORTS(Ok(result_json)) => {
                let result: std::collections::BTreeMap<
                    String,
                    Vec<server_prot::response::CodeActionOrCommand>,
                > = serde_json::from_str(&result_json)
                    .unwrap_or_else(|e| handle_error(None, &format!("Flow: parse error: {}", e)));
                handle_ok(pretty, result)
            }
            _ => handle_error(None, "Flow: invalid server response"),
        }
    }
}

fn main(args: CliArgs) {
    match args.subcommand {
        ApplyCodeActionSubcommand::Quickfix(sub_args) => quickfix::main(sub_args),
        ApplyCodeActionSubcommand::SourceAddMissingImports(sub_args) => {
            source_add_missing_imports::main(sub_args)
        }
        ApplyCodeActionSubcommand::SuggestImports(sub_args) => suggest_imports::main(sub_args),
    }
}

pub(crate) fn command() -> ClapCommand {
    ClapCommand::new(Visibility::Internal, main)
}
