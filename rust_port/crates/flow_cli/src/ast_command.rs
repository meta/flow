/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::collections::VecDeque;
use std::io::Read;
use std::path::Path;

use clap::ArgAction;
use clap::Parser;
use clap::ValueEnum;
use flow_command_utils::cli::ClapCommand;
use flow_command_utils::cli::FromFlagArgs;
use flow_command_utils::cli::OffsetStyleFlagArgs;
use flow_command_utils::cli::PathFlagArgs;
use flow_command_utils::cli::Visibility;
use flow_command_utils::cli::parse_flow_bool;
use flow_parser::PERMISSIVE_PARSE_OPTIONS;
use flow_parser::ParseOptions;
use flow_parser::estree_translator;
use flow_parser::file_key::FileKey;
use flow_parser::file_key::FileKeyInner;
use flow_server_utils::file_input::FileInput;
use serde_json::json;

// ***********************************************************************
// flow ast command
// ***********************************************************************

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
enum AstFileType {
    #[value(name = "js")]
    FileJs,
    #[value(name = "json")]
    FileJson,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum)]
enum AstIncludeComments {
    #[default]
    #[value(name = "true")]
    CommentsTrue,
    #[value(name = "false")]
    CommentsFalse,
    #[value(name = "docblock-only")]
    CommentsDocblock,
}

#[derive(Parser, Debug)]
#[command(
    name = "ast",
    about = "Print the AST",
    after_help = "e.g. flow ast foo.js\nor   flow ast < foo.js"
)]
struct Args {
    /// Include a list of syntax tokens in the output
    #[arg(long)]
    tokens: bool,

    /// Pretty-print JSON output
    #[arg(long)]
    pretty: bool,

    /// Checks whether the file parses, returning any errors but not the AST
    #[arg(long)]
    check: bool,

    // undocumented
    #[arg(long, hide = true)]
    debug: bool,

    /// Prints the AST structurally without locations to be used in pattern matching
    #[arg(long)]
    pattern: bool,

    /// Type of input file (js or json)
    #[arg(long = "type", value_enum)]
    file_type: Option<AstFileType>,

    /// Parse in strict mode
    #[arg(long)]
    strict: bool,

    /// Disable enum support
    #[arg(long = "no-enums")]
    no_enums: bool,

    /// Disable support for component syntax
    #[arg(long = "no-component-syntax")]
    no_component_syntax: bool,

    /// Include or drop comments in the output (true, false or docblock-only) (default: true)
    #[arg(long = "include-comments", value_enum, default_value_t = AstIncludeComments::CommentsTrue)]
    include_comments: AstIncludeComments,

    /// Include or drop location information in the output (default: true)
    #[arg(
        long = "include-locs",
        action = ArgAction::Set,
        value_parser = parse_flow_bool,
        default_value_t = true,
    )]
    include_locs: bool,

    #[command(flatten)]
    offset_style: OffsetStyleFlagArgs,

    #[command(flatten)]
    _from: FromFlagArgs,

    #[command(flatten)]
    path: PathFlagArgs,

    #[arg(value_name = "FILE")]
    file: Option<String>,
}

enum AstResultType {
    AstJson(flow_parser::ast::expression::Expression<flow_parser::loc::Loc, flow_parser::loc::Loc>),
    AstJs(flow_parser::ast::Program<flow_parser::loc::Loc, flow_parser::loc::Loc>),
}

fn get_file(path: Option<String>, filename: Option<String>) -> FileInput {
    match filename {
        Some(filename) => FileInput::FileName(flow_command_utils::expand_path(&filename)),
        None => {
            let mut content = String::new();
            std::io::stdin()
                .read_to_string(&mut content)
                .expect("failed to read stdin");
            FileInput::FileContent(path, content.into())
        }
    }
}

fn offset(
    offset_table: &flow_parser::offset_utils::OffsetTable,
    position: flow_parser::loc::Position,
) -> usize {
    offset_table.offset(position).unwrap() as usize
}

fn translate_token(
    offset_table: &flow_parser::offset_utils::OffsetTable,
    token: &flow_parser::TokenSinkResult,
) -> serde_json::Value {
    let context = match token.token_context {
        flow_parser::LexMode::Normal => "normal",
        flow_parser::LexMode::Type => "type",
        flow_parser::LexMode::JsxTag => "jsxTag",
        flow_parser::LexMode::JsxChild => "jsxChild",
        flow_parser::LexMode::Regexp => "regexp",
    };
    json!({
        "type": token.token_kind.as_str(),
        "context": context,
        "loc": {
            "start": {
                "line": token.token_loc.start.line,
                "column": token.token_loc.start.column,
            },
            "end": {
                "line": token.token_loc.end.line,
                "column": token.token_loc.end.column,
            },
        },
        "range": [
            offset(offset_table, token.token_loc.start),
            offset(offset_table, token.token_loc.end),
        ],
        "value": token.token_kind.to_value(),
    })
}

fn main(args: Args) {
    let include_tokens = args.tokens;
    let pretty = args.pretty;
    let check = args.check;
    let debug = args.debug;
    let pattern = args.pattern;
    let file_type_opt = args.file_type;
    let use_strict = args.strict;
    let no_enums = args.no_enums;
    let no_component_syntax = args.no_component_syntax;
    let include_comments = args.include_comments;
    let include_locs = args.include_locs;
    let offset_style = args.offset_style.into_offset_style();
    let path = args.path.path;
    let filename = args.file;

    let use_relative_path = filename
        .as_ref()
        .is_some_and(|filename| Path::new(filename).is_relative());
    let file = get_file(path.clone(), filename.clone());
    let content = file.content_of_file_input_unsafe();
    let file_type = match file_type_opt {
        Some(t) => t,
        None => match filename.as_deref() {
            Some(filename) if flow_common::files::is_json_file(filename) => AstFileType::FileJson,
            Some(_) | None => AstFileType::FileJs,
        },
    };

    let offset_kind = flow_command_utils::offset_kind_of_offset_style(offset_style);
    let offset_style = match offset_style {
        None | Some(flow_command_utils::OffsetStyle::Utf8Bytes) => {
            estree_translator::OffsetStyle::Utf8Bytes
        }
        Some(flow_command_utils::OffsetStyle::JsIndices) => {
            estree_translator::OffsetStyle::JsIndices
        }
    };
    let config = estree_translator::Config {
        include_locs,
        include_filename: true,
        offset_style,
    };

    // Record token stream into a list when the --tokens flag is passed.
    // Note that tokens stream in in order, so the list is constructed in reverse
    // order.
    let mut tokens: VecDeque<serde_json::Value> = VecDeque::new();
    let offset_table =
        flow_parser::offset_utils::OffsetTable::make_with_kind(offset_kind, &content);
    let mut token_sink = |token_data: flow_parser::TokenSinkResult| {
        tokens.push_front(translate_token(&offset_table, &token_data));
    };
    let token_sink = if !include_tokens {
        None
    } else {
        Some(&mut token_sink as &mut dyn FnMut(flow_parser::TokenSinkResult))
    };

    // Make the parser as permissive as possible.
    // TODO: make these CLI flags
    let parse_options = Some(ParseOptions {
        components: !no_component_syntax,
        enums: !no_enums,
        use_strict,
        ..PERMISSIVE_PARSE_OPTIONS
    });

    let filename = file.path_of_file_input().map(str::to_owned);
    let filename = if use_relative_path {
        filename.as_ref().map(|filename| {
            flow_common::files::relative_path(
                &std::env::current_dir().expect("failed to get current directory"),
                filename,
            )
        })
    } else {
        filename
    };

    let (ast, errors) = match file_type {
        AstFileType::FileJs => {
            // flow ast is a standalone parser - use the raw constructor
            // so paths are stored as-is without root stripping.
            let filekey = filename
                .clone()
                .map(|filename| FileKey::new(FileKeyInner::SourceFile(filename)));
            let (ocaml_ast, errors) = match filekey.clone() {
                Some(filekey) => flow_parser::parse_program_file::<()>(
                    false,
                    token_sink,
                    parse_options,
                    filekey,
                    Ok(&content),
                ),
                None => flow_parser::parse_program_without_file(
                    false,
                    token_sink,
                    parse_options,
                    Ok(&content),
                ),
            };

            if debug {
                eprintln!("{:?}", ocaml_ast);
            }
            if pattern {
                eprintln!("{:?}", ocaml_ast);
            }
            (AstResultType::AstJs(ocaml_ast), errors)
        }
        AstFileType::FileJson => {
            let filekey = filename
                .clone()
                .map(|filename| FileKey::new(FileKeyInner::JsonFile(filename)));
            let (ocaml_ast, errors) = flow_parser::parse_json_file(
                false,
                token_sink,
                parse_options,
                filekey.clone(),
                Ok(&content),
            );

            if debug {
                eprintln!("{:?}", ocaml_ast);
            }
            if pattern {
                eprintln!("{:?}", ocaml_ast);
            }
            (AstResultType::AstJson(ocaml_ast), errors)
        }
    };

    let tokens: Vec<serde_json::Value> = tokens.into_iter().rev().collect();
    let results = if check {
        let mut obj = serde_json::Map::new();
        obj.insert(
            "errors".to_string(),
            estree_translator::errors(
                &offset_table,
                config.include_filename,
                config.offset_style,
                &errors,
            ),
        );
        obj.insert("tokens".to_string(), serde_json::Value::Array(tokens));
        serde_json::Value::Object(obj)
    } else {
        let translated_ast = match ast {
            AstResultType::AstJs(mut ast) => {
                match include_comments {
                    AstIncludeComments::CommentsTrue => {}
                    AstIncludeComments::CommentsFalse => {
                        flow_parser::comment_utils::strip_all_comments(&mut ast, false);
                    }
                    AstIncludeComments::CommentsDocblock => {
                        flow_parser::comment_utils::strip_all_comments(&mut ast, true);
                    }
                }
                estree_translator::program(&offset_table, &config, &ast)
            }
            AstResultType::AstJson(mut ast) => {
                match include_comments {
                    AstIncludeComments::CommentsTrue => {}
                    AstIncludeComments::CommentsFalse | AstIncludeComments::CommentsDocblock => {
                        flow_parser::comment_utils::strip_inlined_comments_expression(&mut ast);
                    }
                }
                estree_translator::expression(&offset_table, &config, false, &ast)
            }
        };
        match translated_ast {
            serde_json::Value::Object(mut params) => {
                let errors_value = estree_translator::errors(
                    &offset_table,
                    config.include_filename,
                    config.offset_style,
                    &errors,
                );
                let tokens_value = serde_json::Value::Array(tokens);
                let mut properties = serde_json::Map::new();
                properties.insert("errors".to_string(), errors_value);
                properties.insert("tokens".to_string(), tokens_value);
                properties.append(&mut params);
                serde_json::Value::Object(properties)
            }
            _ => panic!("expected translated_ast to be a JSON object"),
        }
    };
    flow_hh_json::print_json_endline(pretty, &results);
}

pub(crate) fn command() -> ClapCommand {
    ClapCommand::new(Visibility::Public, main)
}
