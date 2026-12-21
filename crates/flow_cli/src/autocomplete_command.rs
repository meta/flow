/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use clap::CommandFactory;
use clap::Parser;
use flow_command_utils::cli::BaseFlagsArgs;
use flow_command_utils::cli::ClapCommand;
use flow_command_utils::cli::ConnectAndJsonFlagsArgs;
use flow_command_utils::cli::RootFlagArgs;
use flow_command_utils::cli::StripRootFlagArgs;
use flow_command_utils::cli::Visibility;
use flow_command_utils::cli::WaitForRecheckFlagArgs;
use flow_lsp::lsp_fmt;
use flow_server_env::flow_lsp_conversions;
use flow_server_env::server_prot;
use flow_services_autocomplete::autocomplete_sigil;

// ***********************************************************************
// flow autocomplete command
// ***********************************************************************

#[derive(Parser, Debug)]
#[command(
    name = "autocomplete",
    about = "Queries autocompletion information",
    after_help = "\
If line and column is specified, then the magic autocomplete token is
automatically inserted at the specified position.

Example usage:
\tflow autocomplete < foo.js
\tflow autocomplete path/to/foo.js < foo.js
\tflow autocomplete 12 35 < foo.js"
)]
struct Args {
    #[command(flatten)]
    base: BaseFlagsArgs,

    #[command(flatten)]
    connect_and_json: ConnectAndJsonFlagsArgs,

    #[command(flatten)]
    root: RootFlagArgs,

    #[command(flatten)]
    strip_root: StripRootFlagArgs,

    #[command(flatten)]
    wait_for_recheck: WaitForRecheckFlagArgs,

    /// Output results as LSP responses
    #[arg(long)]
    lsp: bool,

    /// Include suggestions that can be imported from other files
    #[arg(long)]
    imports: bool,

    // experimental: rank imports by usage
    #[arg(long = "imports-ranked-usage", hide = true)]
    imports_ranked_usage: bool,

    /// Show internal ranking info (for debugging)
    #[arg(long = "show-ranking-info")]
    show_ranking_info: bool,

    #[arg(value_name = "ARGS")]
    args: Vec<String>,
}

// legacy editor integrations inserted the "AUTO332" token themselves. modern ones give us the
// cursor location. this function converts the legacy input to the modern input.
fn extract_cursor(
    input: flow_server_utils::file_input::FileInput,
) -> (flow_server_utils::file_input::FileInput, Option<(i32, i32)>) {
    let contents = input.content_of_file_input_unsafe();
    match autocomplete_sigil::extract_cursor(&contents) {
        None => (input, None),
        Some((contents, cursor)) => {
            let input = flow_server_utils::file_input::FileInput::FileContent(
                input.path_of_file_input().map(str::to_string),
                contents.into(),
            );
            (input, Some(cursor))
        }
    }
}

fn file_input_from_stdin(filename: Option<&str>) -> flow_server_utils::file_input::FileInput {
    flow_command_utils::get_file_from_filename_or_stdin("autocomplete", None, filename)
}

fn parse_args(args: &[String]) -> (flow_server_utils::file_input::FileInput, Option<(i32, i32)>) {
    match args {
        [] => {
            let input = file_input_from_stdin(None);
            extract_cursor(input)
        }
        [filename] => {
            let input = file_input_from_stdin(Some(filename.as_str()));
            extract_cursor(input)
        }
        [line, column] => {
            let cursor = flow_command_utils::convert_input_pos(
                line.parse().expect("invalid line"),
                column.parse().expect("invalid column"),
            );
            let input = file_input_from_stdin(None);
            (input, Some(cursor))
        }
        [filename, line, column] => {
            let cursor = flow_command_utils::convert_input_pos(
                line.parse().expect("invalid line"),
                column.parse().expect("invalid column"),
            );
            let input = file_input_from_stdin(Some(filename.as_str()));
            (input, Some(cursor))
        }
        _ => {
            eprintln!("{}", Args::command().render_usage());
            flow_common_exit_status::exit(
                flow_common_exit_status::FlowExitStatus::CommandlineUsageError,
            );
        }
    }
}

fn autocomplete_result_to_json(
    strip_root: &Option<std::path::PathBuf>,
    item: &server_prot::response::completion::CompletionItem,
) -> serde_json::Value {
    let name = &item.name;
    let _ = strip_root;
    serde_json::json!({
        "name": name,
        "type": item.itemDetail.clone().unwrap_or_default(),
    })
}

fn autocomplete_response_to_json(
    strip_root: &Option<std::path::PathBuf>,
    response: &server_prot::response::AutocompleteResponse,
) -> serde_json::Value {
    match response {
        Err(error) => serde_json::json!({
            "error": error,
            // TODO: remove this? kept for BC
            "result": [],
        }),
        Ok((completion, _ac_type)) => {
            let results = completion
                .items
                .iter()
                .map(|item| autocomplete_result_to_json(strip_root, item))
                .collect::<Vec<_>>();
            serde_json::json!({ "result": results })
        }
    }
}

fn main(args: Args) {
    let base_flags = args.base.into_base_flags();
    let (connect_flags, json, pretty) = args.connect_and_json.into_connect_and_json();
    let root_arg = args.root.root;
    let strip_root = args.strip_root.strip_root;
    let wait_for_recheck = args.wait_for_recheck.wait_for_recheck;
    let lsp = args.lsp;
    let imports = args.imports;
    let imports_ranked_usage = args.imports_ranked_usage;
    let show_ranking_info = args.show_ranking_info;
    let raw_args = args.args;

    let (input, cursor_opt) = parse_args(&raw_args);
    let root = flow_command_utils::guess_root(
        &base_flags.flowconfig_name,
        match root_arg.as_deref() {
            Some(root) => Some(root),
            None => input.path_of_file_input(),
        },
    );
    let strip_root = if strip_root { Some(root.clone()) } else { None };
    match cursor_opt {
        None => {
            if json || pretty {
                let value = serde_json::json!({ "result": [] });
                flow_hh_json::print_json_endline(pretty, &value);
            }
        }
        Some(cursor) => {
            let request = server_prot::request::Command::AUTOCOMPLETE {
                input,
                cursor,
                trigger_character: None,
                wait_for_recheck,
                imports,
                imports_ranked_usage,
                show_ranking_info,
            };
            let response = flow_command_utils::connect_and_make_request(
                &base_flags.flowconfig_name,
                &connect_flags,
                &root,
                &request,
            );
            match response {
                server_prot::response::Response::AUTOCOMPLETE(result) => {
                    if lsp {
                        if let Ok((completion, ac_type)) = result {
                            for (index, item) in completion.items.into_iter().enumerate() {
                                let lsp_item = flow_lsp_conversions::flow_completion_item_to_lsp(
                                    None,
                                    None,
                                    None,
                                    &ac_type,
                                    true,
                                    &|_| true,
                                    true,
                                    true,
                                    true,
                                    index,
                                    item,
                                );
                                let json_value = lsp_fmt::completion_item_fmt::to_json(
                                    "<PLACEHOLDER_PROJECT_URL>",
                                    &lsp_item,
                                );
                                flow_hh_json::print_json_endline(true, &json_value);
                            }
                        }
                    } else if json || pretty {
                        let value = autocomplete_response_to_json(&strip_root, &result);
                        flow_hh_json::print_json_endline(pretty, &value);
                    } else {
                        match result {
                            Err(error) => eprintln!("Error: {}", error),
                            Ok((completion, _ac_type)) => {
                                for item in completion.items {
                                    println!(
                                        "{} {}",
                                        item.name,
                                        item.itemDetail.as_deref().unwrap_or_default()
                                    );
                                }
                            }
                        }
                    }
                }
                response => {
                    flow_command_utils::failwith_bad_response(&request, &response);
                }
            }
        }
    }
}

pub(crate) fn command() -> ClapCommand {
    ClapCommand::new(Visibility::Public, main)
}
