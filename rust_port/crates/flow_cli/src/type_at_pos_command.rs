/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

// ***********************************************************************
// flow type-at-pos command
// ***********************************************************************

use std::path::Path;

use clap::CommandFactory;
use clap::Parser;
use flow_command_utils::cli::BaseFlagsArgs;
use flow_command_utils::cli::ClapCommand;
use flow_command_utils::cli::ConnectAndJsonFlagsArgs;
use flow_command_utils::cli::PathFlagArgs;
use flow_command_utils::cli::RootFlagArgs;
use flow_command_utils::cli::StripRootFlagArgs;
use flow_command_utils::cli::VerboseFlagsArgs;
use flow_command_utils::cli::Visibility;
use flow_command_utils::cli::WaitForRecheckFlagArgs;
use flow_command_utils::cli::parse_location_with_optional_filename_for_cmd;
use flow_common_errors::error_utils;
use flow_parser::loc_sig::LocSig;
use flow_server_env::server_prot;

#[derive(Parser, Debug)]
#[command(
    name = "type-at-pos",
    about = "Shows the type at a given file and position",
    after_help = "e.g. flow type-at-pos foo.js 12 3\nor   flow type-at-pos 12 3 < foo.js"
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
    verbose: VerboseFlagsArgs,

    #[command(flatten)]
    path: PathFlagArgs,

    #[command(flatten)]
    wait_for_recheck: WaitForRecheckFlagArgs,

    /// Includes an expanded version of the returned JSON type (implies --json)
    #[arg(long = "expand-json-output")]
    expand_json_output: bool,

    /// Omit type arguments when defaults exist and match the provided type argument
    #[arg(long = "omit-typearg-defaults")]
    omit_typearg_defaults: bool,

    /// Maximum depth of type (default 40)
    #[arg(long = "max-depth", default_value_t = 40)]
    max_depth: i32,

    /// Print verbose info during normalization
    #[arg(long = "verbose-normalizer")]
    verbose_normalizer: bool,

    /// Print internal representation of the type for debugging purposes. You should not depend on the output.
    #[arg(long = "debug-print-internal-repr")]
    debug_print_internal_repr: bool,

    // internal flag for regression purposes
    #[arg(long = "do_not_use_typed_AST_for_imports", hide = true)]
    do_not_use_typed_ast_for_imports: bool,

    #[arg(value_name = "ARGS")]
    args: Vec<String>,
}

pub(crate) fn handle_friendly_result(
    strip_root: Option<&str>,
    loc: &flow_parser::loc::Loc,
    tys: &Option<server_prot::response::infer_type::FriendlyResponse>,
    refining_locs: &[flow_parser::loc::Loc],
    documentation: Option<&str>,
) {
    let (ty, instantiation, refs) = match tys {
        Some(server_prot::response::infer_type::FriendlyResponse {
            type_str,
            instantiation,
            refs,
        }) => (type_str.as_str(), instantiation.as_ref(), refs.as_ref()),
        None => ("(unknown)", None, None),
    };
    let instantiation = instantiation
        .map(|targs| format!("\n\nInstantiation:\n{targs}"))
        .unwrap_or_default();
    let doc = documentation
        .map(|documentation| format!("{documentation}\n"))
        .unwrap_or_default();
    let range = if *loc == flow_parser::loc::Loc::none() {
        String::new()
    } else {
        format!(
            "\n{}",
            flow_common::reason::range_string_of_loc(strip_root, loc)
        )
    };
    let str_of_loc = |loc: &flow_parser::loc::Loc| -> Option<String> {
        let source = loc.source.as_ref()?;
        let source_str = source.to_absolute();
        let basename = Path::new(&source_str)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(&source_str);
        let lib = if source.is_lib_file() { "(lib) " } else { "" };
        Some(format!(
            "{}{}:{}:{}",
            lib, basename, loc.start.line, loc.start.column
        ))
    };
    let refs = match refs {
        None => String::new(),
        Some(refs) => {
            let refs = refs
                .iter()
                .filter_map(|(name, loc)| {
                    str_of_loc(loc).map(|loc| format!("'{}' defined at {}", name, loc))
                })
                .collect::<Vec<_>>();
            match refs.as_slice() {
                [] => String::new(),
                _ => format!("\n\n{}\n", refs.join("\n")),
            }
        }
    };
    let refinement_info = {
        let refining_locs = refining_locs
            .iter()
            .filter_map(str_of_loc)
            .collect::<Vec<_>>();
        match refining_locs.as_slice() {
            [] => String::new(),
            _ => format!("\n\nRefined at {}\n", refining_locs.join(", ")),
        }
    };
    println!("{doc}{ty}{instantiation}{refs}{refinement_info}{range}");
}

fn handle_response(
    file_contents: Option<String>,
    pretty: bool,
    strip_root: Option<&str>,
    response: server_prot::response::infer_type::T,
) {
    let server_prot::response::infer_type::T {
        loc,
        tys,
        refining_locs,
        refinement_invalidated: _,
        documentation,
    } = response;
    match tys {
        server_prot::response::infer_type::Payload::Json(types) => {
            // Wrap the server's pre-serialized "types" JSON as a `RawValue` so the
            // duplicate keys produced by `ty_debug::json_of_utility` survive the
            // round-trip — `serde_json::Map` would deduplicate them.
            let types_raw = serde_json::value::RawValue::from_string(types)
                .expect("type-at-pos: server payload is valid JSON");
            let offset_table = file_contents
                .as_deref()
                .map(flow_parser::offset_utils::OffsetTable::make);
            let loc_json =
                flow_common::reason::json_of_loc(strip_root, false, offset_table.as_ref(), &loc);
            let deprecated = error_utils::deprecated_json_props_of_loc(strip_root, &loc);
            // Fields are declared in alphabetical order so the serde-derived
            // serializer emits them in the same order OCaml's `Hh_json`
            // (`sort_keys=true`) does.
            #[derive(serde::Serialize)]
            struct OuterResponse<'a> {
                #[serde(skip_serializing_if = "Option::is_none")]
                documentation: Option<&'a str>,
                end: &'a serde_json::Value,
                endline: &'a serde_json::Value,
                line: &'a serde_json::Value,
                loc: &'a serde_json::Value,
                path: &'a serde_json::Value,
                reasons: &'a [serde_json::Value],
                start: &'a serde_json::Value,
                types: &'a serde_json::value::RawValue,
            }
            // `deprecated_json_props_of_loc` returns a fixed key order:
            // path, line, endline, start, end. Bind them by name.
            let null = serde_json::Value::Null;
            let mut path = &null;
            let mut line = &null;
            let mut endline = &null;
            let mut start = &null;
            let mut end = &null;
            for (k, v) in &deprecated {
                match k.as_str() {
                    "path" => path = v,
                    "line" => line = v,
                    "endline" => endline = v,
                    "start" => start = v,
                    "end" => end = v,
                    _ => {}
                }
            }
            let reasons: [serde_json::Value; 0] = [];
            let outer = OuterResponse {
                documentation: documentation.as_deref(),
                end,
                endline,
                line,
                loc: &loc_json,
                path,
                reasons: &reasons,
                start,
                types: &types_raw,
            };
            let compact = serde_json::to_string(&outer).expect("type-at-pos: serialize outer");
            if pretty {
                println!(
                    "{}",
                    flow_hh_json::pretty_print_compact_at_indent(&compact, "")
                );
            } else {
                println!("{compact}");
            }
        }
        server_prot::response::infer_type::Payload::Friendly(tys) => {
            handle_friendly_result(
                strip_root,
                &loc,
                &tys,
                &refining_locs,
                documentation.as_deref(),
            );
        }
    }
}

fn handle_error(err: String, json: bool, pretty: bool) {
    if json {
        flow_hh_json::prerr_json_endline(
            pretty,
            &serde_json::json!({
                "error": err,
            }),
        );
    } else {
        eprintln!("{}", err);
    }
}

fn main(args: Args) {
    let base_flags = args.base.into_base_flags();
    let (connect_flags, json_flag, pretty) = args.connect_and_json.into_connect_and_json();
    let root_arg = args.root.root;
    let strip_root = args.strip_root.strip_root;
    let verbose = args.verbose.into_verbose();
    let path = args.path.path;
    let wait_for_recheck = args.wait_for_recheck.wait_for_recheck;
    let expanded = args.expand_json_output;
    let json = json_flag || pretty || expanded;
    let omit_targ_defaults = args.omit_typearg_defaults;
    let max_depth = args.max_depth;
    let verbose_normalizer = args.verbose_normalizer;
    let debug_print_internal_repr = args.debug_print_internal_repr;
    let no_typed_ast_for_imports = args.do_not_use_typed_ast_for_imports;
    let raw_args = args.args;

    let usage = Args::command().render_usage().to_string();
    let (file, line, column) = parse_location_with_optional_filename_for_cmd(
        "type-at-pos",
        &usage,
        path.as_deref(),
        &raw_args,
    );
    let root = flow_command_utils::find_a_root(
        &base_flags.flowconfig_name,
        root_arg.as_deref(),
        Some(&file),
    );
    let strip_root = if strip_root { Some(root.clone()) } else { None };
    if !json && verbose.is_some() {
        eprintln!("NOTE: --verbose writes to the server log file");
    }
    let request = server_prot::request::Command::INFER_TYPE(server_prot::infer_type_options::T {
        input: file.clone(),
        line,
        r#char: column,
        verbose,
        omit_targ_defaults,
        wait_for_recheck,
        verbose_normalizer,
        max_depth,
        json,
        strip_root: strip_root.clone(),
        expanded,
        debug_print_internal_repr,
        no_typed_ast_for_imports,
    });
    let response = flow_command_utils::connect_and_make_request(
        &base_flags.flowconfig_name,
        &connect_flags,
        &root,
        &request,
    );
    match response {
        server_prot::response::Response::INFER_TYPE(Err(err)) => handle_error(err, json, pretty),
        server_prot::response::Response::INFER_TYPE(Ok(response)) => {
            let file_contents = file.content_of_file_input().ok();
            let strip_root_string = strip_root
                .as_ref()
                .map(|root| root.to_string_lossy().to_string());
            handle_response(
                file_contents,
                pretty,
                strip_root_string.as_deref(),
                response,
            );
        }
        response => {
            flow_command_utils::failwith_bad_response(&request, &response);
        }
    }
}

pub(crate) fn command() -> ClapCommand {
    ClapCommand::new(Visibility::Public, main)
}
