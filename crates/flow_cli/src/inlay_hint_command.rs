/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use clap::Parser;
use flow_command_utils::cli::BaseFlagsArgs;
use flow_command_utils::cli::ClapCommand;
use flow_command_utils::cli::ConnectFlagsArgs;
use flow_command_utils::cli::PathFlagArgs;
use flow_command_utils::cli::RootFlagArgs;
use flow_command_utils::cli::StripRootFlagArgs;
use flow_command_utils::cli::VerboseFlagsArgs;
use flow_command_utils::cli::Visibility;
use flow_command_utils::cli::WaitForRecheckFlagArgs;
use flow_server_env::server_prot;

use crate::type_at_pos_command;

const CMD_NAME: &str = "inlay-hint_unstable_exposed_for_testing";

#[derive(Parser, Debug)]
#[command(
    name = CMD_NAME,
    about = "Compute all inlay hints available in a file (testing only, no stability guarantee)",
    after_help = "e.g. flow inlay-hint_unstable_exposed_for_testing foo.js\nor   flow inlay-hint_unstable_exposed_for_testing < foo.js"
)]
struct Args {
    #[command(flatten)]
    base: BaseFlagsArgs,

    #[command(flatten)]
    connect: ConnectFlagsArgs,

    #[command(flatten)]
    root: RootFlagArgs,

    #[command(flatten)]
    strip_root: StripRootFlagArgs,

    #[command(flatten)]
    verbose: VerboseFlagsArgs,

    #[command(flatten)]
    path: PathFlagArgs,

    #[command(flatten)]
    wait_for_recheck: WaitForRecheckFlagArgs,

    /// Omit type arguments when defaults exist and match the provided type argument
    #[arg(long = "omit-typearg-defaults")]
    omit_targ_defaults: bool,

    /// Maximum depth of type (default 40)
    #[arg(long = "max-depth", default_value_t = 40)]
    max_depth: i32,

    /// Print verbose info during normalization
    #[arg(long = "verbose-normalizer")]
    verbose_normalizer: bool,

    // internal flag for regression purposes
    #[arg(long = "do_not_use_typed_AST_for_imports", hide = true)]
    no_typed_ast_for_imports: bool,

    #[arg(value_name = "FILE")]
    file: Option<String>,
}

fn handle_response(strip_root: Option<&str>, response: server_prot::response::inlay_hint::Item) {
    let server_prot::response::inlay_hint::Item {
        cursor_loc,
        type_loc,
        tys,
        refining_locs,
        refinement_invalidated: _,
        documentation,
    } = response;
    let file = cursor_loc.source.as_ref().expect("No source");
    let cursor_loc_str = format!(
        "At {}:{}:{}",
        flow_common::reason::string_of_source(strip_root, file),
        cursor_loc.start.line,
        cursor_loc.start.column + 1
    );
    println!("{}", cursor_loc_str);
    type_at_pos_command::handle_friendly_result(
        strip_root,
        &type_loc,
        &tys,
        &refining_locs,
        documentation.as_deref(),
    );
    println!();
}

fn main(args: Args) {
    let base_flags = args.base.into_base_flags();
    let connect_flags = args.connect.into_connect_params();
    let root_arg = args.root.root;
    let strip_root = args.strip_root.strip_root;
    let verbose = args.verbose.into_verbose();
    let path = args.path.path;
    let wait_for_recheck = args.wait_for_recheck.wait_for_recheck;
    let omit_targ_defaults = args.omit_targ_defaults;
    let max_depth = args.max_depth;
    let verbose_normalizer = args.verbose_normalizer;
    let no_typed_ast_for_imports = args.no_typed_ast_for_imports;

    let file = match args.file {
        Some(file) => {
            let file = flow_command_utils::expand_path(&file);
            flow_server_utils::file_input::FileInput::FileName(file)
        }
        None => {
            flow_command_utils::get_file_from_filename_or_stdin(CMD_NAME, None, path.as_deref())
        }
    };
    let flowconfig_name = base_flags.flowconfig_name;
    let root = flow_command_utils::find_a_root(&flowconfig_name, root_arg.as_deref(), Some(&file));
    let request = server_prot::request::Command::INLAY_HINT(server_prot::inlay_hint_options::T {
        input: file,
        verbose,
        omit_targ_defaults,
        wait_for_recheck,
        verbose_normalizer,
        max_depth,
        no_typed_ast_for_imports,
    });
    let response = flow_command_utils::connect_and_make_request(
        &flowconfig_name,
        &connect_flags,
        &root,
        &request,
    );
    match response {
        server_prot::response::Response::INLAY_HINT(Err(err)) => {
            eprintln!("{}", err);
        }
        server_prot::response::Response::INLAY_HINT(Ok(response)) => {
            let strip_root = if strip_root {
                Some(root.to_string_lossy().to_string())
            } else {
                None
            };
            for item in response {
                handle_response(strip_root.as_deref(), item);
            }
        }
        response => {
            flow_command_utils::failwith_bad_response(&request, &response);
        }
    }
}

pub(crate) fn command() -> ClapCommand {
    ClapCommand::new(Visibility::Experimental, main)
}
