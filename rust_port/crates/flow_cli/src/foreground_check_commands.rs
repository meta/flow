/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::Path;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use clap::Parser;
use flow_command_utils::cli::BaseFlagsArgs;
use flow_command_utils::cli::ClapCommand;
use flow_command_utils::cli::ErrorDisplayFlagsArgs;
use flow_command_utils::cli::FromFlagArgs;
use flow_command_utils::cli::IgnoreVersionFlagArgs;
use flow_command_utils::cli::JsonFlagsArgs;
use flow_command_utils::cli::JsonVersionFlagArgs;
use flow_command_utils::cli::NoCgroupFlagArgs;
use flow_command_utils::cli::OffsetStyleFlagArgs;
use flow_command_utils::cli::OptionsFlagsArgs;
use flow_command_utils::cli::RootFlagArgs;
use flow_command_utils::cli::SavedStateFlagsArgs;
use flow_command_utils::cli::Visibility;
use flow_common::options::SavedStateFetcher;
use flow_common::verbose::Verbose;
use flow_common_errors::error_utils::ConcreteLocPrintableErrorSet;
use flow_common_errors::error_utils::PrintableError;
use flow_common_errors::error_utils::cli_output;
use flow_common_errors::error_utils::json_output;
use flow_data_structure_wrapper::ord_set::FlowOrdSet;
use flow_parser::file_key::FileKey;
use flow_parser::loc::Loc;

enum Printer<'a> {
    Json {
        pretty: bool,
        version: Option<json_output::JsonVersion>,
    },
    Cli(&'a cli_output::ErrorFlags),
}

// helper - print errors. used in check-and-die runs
fn format_errors(
    printer: &Printer<'_>,
    client_include_warnings: bool,
    offset_kind: flow_parser::offset_utils::OffsetKind,
    options: &flow_common::options::Options,
    (errors, warnings, suppressed_errors): (
        &ConcreteLocPrintableErrorSet,
        &ConcreteLocPrintableErrorSet,
        &[(PrintableError<Loc>, BTreeSet<Loc>)],
    ),
    lazy_msg: Option<String>,
) -> Box<dyn FnOnce(Option<serde_json::Value>)> {
    let include_warnings = client_include_warnings || options.include_warnings;
    let should_include_profile = options.profile;
    let empty = ConcreteLocPrintableErrorSet::empty();
    let warnings = if include_warnings { warnings } else { &empty };
    let strip_root = if options.strip_root {
        Some(options.root.as_path())
    } else {
        None
    };

    // The print_errors functions in the Errors modules are carefully defined to
    // perform any expensive, non-printing work when partially applied, before
    // receiving the `profiling` argument.
    //
    // We use this trick in order to actually profile this work. So, the
    // annotation on the `print_errors` binding below serves to ensure that the
    // error functions are applied enough that this expensive work happens.
    let print_errors: Box<dyn FnOnce(Option<serde_json::Value>)> = match printer {
        Printer::Json { pretty, version } => {
            let strip_root = strip_root.map(|path| path.to_string_lossy().into_owned());
            let pretty = *pretty;
            let get_json = json_output::full_status_json_of_errors(
                strip_root.as_deref(),
                suppressed_errors,
                version.clone().unwrap_or(json_output::JsonVersion::JsonV1),
                &None,
                offset_kind,
                errors,
                warnings,
            );
            let finish_formatting = move |profiling_props| {
                let res = get_json(profiling_props);
                let stdout = std::io::stdout();
                let mut out = std::io::BufWriter::new(stdout.lock());
                use std::io::Write;
                if pretty {
                    write!(out, "{}", flow_hh_json::json_to_multiline(&res))
                        .expect("failed to write errors");
                } else {
                    write!(out, "{}", flow_hh_json::json_string_of_value(&res))
                        .expect("failed to write errors");
                }
                out.flush().expect("failed to flush errors");
            };
            Box::new(move |profiling| {
                let profiling_props = match profiling {
                    Some(serde_json::Value::Object(profiling_props)) => {
                        profiling_props.into_iter().collect()
                    }
                    Some(_) | None => vec![],
                };
                finish_formatting(profiling_props);
            })
        }
        Printer::Cli(flags) => {
            let errors = suppressed_errors
                .iter()
                .fold(errors.clone(), |mut acc, (error, _)| {
                    acc.add(error.clone());
                    acc
                });
            let stdout = std::io::stdout();
            let mut out = std::io::BufWriter::new(stdout.lock());
            cli_output::print_errors(
                &mut out,
                flags,
                &None,
                strip_root,
                &errors,
                warnings,
                lazy_msg.as_deref(),
            )
            .expect("failed to write errors");
            use std::io::Write;
            out.flush().expect("failed to flush errors");
            Box::new(move |_profiling| ())
        }
    };

    Box::new(move |profiling| {
        if should_include_profile {
            print_errors(profiling)
        } else {
            print_errors(None)
        }
    })
}

struct PreparedFullCheck {
    options: Arc<flow_common::options::Options>,
    flowconfig: flow_config::FlowConfig,
}

fn prepare_full_check(
    flowconfig_name: String,
    root: PathBuf,
    options_flags: flow_command_utils::OptionsFlags,
    ignore_version: bool,
) -> PreparedFullCheck {
    let flowconfig_path = root.join(&flowconfig_name);
    let flowconfig_path = flowconfig_path.to_string_lossy().to_string();
    let (flowconfig, flowconfig_hash) =
        flow_command_utils::read_config_and_hash_or_exit(&flowconfig_path, !ignore_version);
    let flowconfig_for_assert = flowconfig.clone();
    let lazy_mode = Some(flow_config::LazyMode::NonLazy);
    // Saved state doesn't make sense for `flow full-check`, so disable it.
    let saved_state_options_flags = flow_command_utils::SavedStateFlags {
        // None would mean we would just use the value in the .flowconfig, if available.
        // Instead, let's override that and turn off saved state entirely.
        saved_state_fetcher: Some(SavedStateFetcher::DummyFetcher),
        saved_state_force_recheck: false,
        saved_state_no_fallback: false,
        saved_state_skip_version_check: false,
        saved_state_verify: false,
    };
    let mut options = Arc::new(flow_command_utils::make_options(
        flowconfig_name,
        flowconfig_hash,
        flowconfig,
        lazy_mode,
        root,
        options_flags,
        saved_state_options_flags,
    ));
    // Auto-imports indexing is only useful for IDE/LSP features (autocomplete,
    // code actions). Foreground check commands never serve those requests, so
    // skip building the export index to save time and memory.
    Arc::make_mut(&mut options).autoimports = false;
    PreparedFullCheck {
        options,
        flowconfig: flowconfig_for_assert,
    }
}

pub(crate) fn full_check_json(flowconfig_name: &str, root: &Path) -> serde_json::Value {
    let PreparedFullCheck {
        options,
        flowconfig: flowconfig_for_assert,
    } = prepare_full_check(
        flowconfig_name.to_string(),
        root.to_path_buf(),
        flow_command_utils::OptionsFlags {
            all: false,
            debug: false,
            flowconfig_flags: Default::default(),
            include_warnings: true,
            max_warnings: None,
            max_workers: None,
            merge_timeout: None,
            munge_underscore_members: false,
            builtin_lib: None,
            profile: false,
            quiet: true,
            slow_to_check_logging: Default::default(),
            strip_root: false,
            temp_dir: None,
            verbose: None,
            wait_for_recheck: None,
            vpn_less: None,
            include_suppressions: false,
            estimate_recheck_time: None,
            distributed: false,
            no_autoimports: true,
            coverage: false,
        },
        false,
    );
    flow_logging_utils::init_loggers(&options, Some(flow_hh_logger::Level::Error));
    flow_command_utils::assert_version(&flowconfig_for_assert);
    let result = Rc::new(RefCell::new(None));
    let result_for_check = Rc::clone(&result);
    flow_server::server::check_once(
        options,
        move |(errors, warnings, suppressed_errors, _)| {
            let value = json_output::full_status_json_of_errors(
                None,
                &suppressed_errors,
                json_output::JsonVersion::JsonV1,
                &None,
                flow_parser::offset_utils::OffsetKind::Utf8,
                errors,
                warnings,
            )(vec![]);
            result_for_check.borrow_mut().replace(value);
            Box::new(|_| ())
        },
        None,
    );
    result
        .borrow_mut()
        .take()
        .expect("check_once should format its errors")
}

fn check_main(
    base_flags: flow_command_utils::BaseFlags,
    error_flags: flow_command_utils::ErrorFlagsArgs,
    options_flags: flow_command_utils::OptionsFlags,
    json: bool,
    pretty: bool,
    json_version: Option<json_output::JsonVersion>,
    offset_style: Option<flow_command_utils::OffsetStyle>,
    ignore_version: bool,
    path_opt: Option<String>,
    (): (),
) {
    let flowconfig_name = base_flags.flowconfig_name;
    let root = flow_command_utils::guess_root(&flowconfig_name, path_opt.as_deref());
    let PreparedFullCheck {
        options,
        flowconfig: flowconfig_for_assert,
    } = prepare_full_check(flowconfig_name, root, options_flags, ignore_version);
    let offset_kind = flow_command_utils::offset_kind_of_offset_style(offset_style);
    // initialize loggers before doing too much, especially anything that might exit
    flow_logging_utils::init_loggers(&options, Some(flow_hh_logger::Level::Error));

    if !ignore_version {
        flow_command_utils::assert_version(&flowconfig_for_assert);
    }
    let error_flags = flow_command_utils::collect_error_flags(
        error_flags.color,
        error_flags.include_warnings,
        error_flags.max_warnings,
        error_flags.one_line,
        error_flags.list_files,
        error_flags.show_all_errors,
        error_flags.show_all_branches,
        error_flags.unicode,
        error_flags.message_width,
    );
    let client_include_warnings = error_flags.include_warnings;
    let printer = if json || json_version.is_some() || pretty {
        Printer::Json {
            pretty,
            version: json_version,
        }
    } else {
        Printer::Cli(&error_flags)
    };

    let (errors, warnings) = flow_server::server::check_once(
        options.clone(),
        |(errors, warnings, suppressed_errors, lazy_msg)| {
            let should_include_profile = options.profile;
            let print_errors = format_errors(
                &printer,
                client_include_warnings,
                offset_kind,
                &options,
                (errors, warnings, &suppressed_errors),
                lazy_msg,
            );
            Box::new(move |profiling| {
                let profiling_props = if should_include_profile {
                    Some(profiling.to_json_properties())
                } else {
                    None
                };
                print_errors(profiling_props);
            })
        },
        None,
    );
    flow_common_exit_status::exit(flow_command_utils::get_check_or_status_exit_code(
        &errors,
        &warnings,
        error_flags.max_warnings,
    ))
}

mod full_check_command {
    use super::*;

    #[derive(Parser, Debug)]
    #[command(
        name = "full-check",
        about = "Type-checks all files in the foreground (no server, can be slow on large codebases)",
        after_help = "\
Does a full Flow check in the foreground and prints the results.

This command runs the type checker directly in the foreground without connecting to a Flow server.

Flow will search upward for a .flowconfig file, beginning at ROOT.
ROOT is assumed to be the current directory if unspecified."
    )]
    pub(super) struct Args {
        #[command(flatten)]
        pub(super) base: BaseFlagsArgs,

        #[command(flatten)]
        pub(super) error_display: ErrorDisplayFlagsArgs,

        #[command(flatten)]
        pub(super) options: OptionsFlagsArgs,

        #[command(flatten)]
        pub(super) json: JsonFlagsArgs,

        #[command(flatten)]
        pub(super) json_version: JsonVersionFlagArgs,

        #[command(flatten)]
        pub(super) offset_style: OffsetStyleFlagArgs,

        #[command(flatten)]
        pub(super) ignore_version: IgnoreVersionFlagArgs,

        #[command(flatten)]
        pub(super) _from: FromFlagArgs,

        #[command(flatten)]
        pub(super) _no_cgroup: NoCgroupFlagArgs,

        #[arg(value_name = "ROOT")]
        pub(super) root: Option<String>,
    }

    pub(super) fn command() -> ClapCommand {
        ClapCommand::new(Visibility::Public, |args: Args| {
            let json_flags = args.json.into_json_flags();
            let warning_flags = args.options.warnings;
            let error_flags = args.error_display.into_error_flags_args(warning_flags);
            let options_flags = args.options.into_options_flags();
            let options_flags = flow_command_utils::OptionsFlags {
                quiet: options_flags.quiet || json_flags.json || json_flags.pretty,
                ..options_flags
            };
            super::check_main(
                args.base.into_base_flags(),
                error_flags,
                options_flags,
                json_flags.json,
                json_flags.pretty,
                args.json_version.into_json_version(),
                args.offset_style.into_offset_style(),
                args.ignore_version.ignore_version,
                args.root,
                (),
            );
        })
    }
}

mod focus_check_command {
    use super::*;

    #[derive(Parser, Debug)]
    #[command(
        name = "focus-check",
        about = "Type-checks specific files and their dependents in the foreground (no server)",
        after_help = "\
Type-checks the input files/directories and their dependents in the foreground (no server).

If --root is not specified, Flow will search upward for a .flowconfig file from the first file or dir in FILES/DIR.
If --root is not specified and FILES/DIR is omitted, a focus check is ran on the current directory."
    )]
    pub(super) struct Args {
        #[command(flatten)]
        pub(super) base: BaseFlagsArgs,

        #[command(flatten)]
        pub(super) error_display: ErrorDisplayFlagsArgs,

        #[command(flatten)]
        pub(super) options: OptionsFlagsArgs,

        #[command(flatten)]
        pub(super) json: JsonFlagsArgs,

        #[command(flatten)]
        pub(super) json_version: JsonVersionFlagArgs,

        #[command(flatten)]
        pub(super) saved_state: SavedStateFlagsArgs,

        #[command(flatten)]
        pub(super) offset_style: OffsetStyleFlagArgs,

        #[command(flatten)]
        pub(super) ignore_version: IgnoreVersionFlagArgs,

        /// Print verbose output about target file only (implies --verbose)
        #[arg(long = "verbose-focus")]
        pub(super) verbose_focus: bool,

        #[command(flatten)]
        pub(super) _from: FromFlagArgs,

        #[command(flatten)]
        pub(super) root: RootFlagArgs,

        /// File containing list of files to check, one per line. If -, list of files is read from the standard input.
        #[arg(long = "input-file")]
        pub(super) input_file: Option<String>,

        #[command(flatten)]
        pub(super) _no_cgroup: NoCgroupFlagArgs,

        #[arg(value_name = "FILES/DIRS")]
        pub(super) files: Vec<String>,
    }

    fn main(
        base_flags: flow_command_utils::BaseFlags,
        error_flags: flow_command_utils::ErrorFlagsArgs,
        options_flags: flow_command_utils::OptionsFlags,
        json: bool,
        pretty: bool,
        json_version: Option<json_output::JsonVersion>,
        saved_state_options_flags: flow_command_utils::SavedStateFlags,
        offset_style: Option<flow_command_utils::OffsetStyle>,
        ignore_version: bool,
        verbose_focus: bool,
        root: Option<String>,
        input_file: Option<String>,
        filenames: Vec<String>,
        (): (),
    ) {
        let filenames = flow_command_utils::get_filenames_from_input(
            false,
            input_file.as_deref(),
            Some(&filenames),
        );
        let flowconfig_name = base_flags.flowconfig_name;
        // If --root is explicitly set, then use that as the root. Otherwise, use the first file
        let root = flow_command_utils::guess_root(
            &flowconfig_name,
            if root.is_some() {
                root.as_deref()
            } else {
                filenames.first().map(String::as_str)
            },
        );
        let flowconfig_path = root.join(&flowconfig_name);
        let flowconfig_path = flowconfig_path.to_string_lossy().to_string();
        let (flowconfig, flowconfig_hash) =
            flow_command_utils::read_config_and_hash_or_exit(&flowconfig_path, !ignore_version);
        let flowconfig_for_assert = flowconfig.clone();
        let mut options = Arc::new(flow_command_utils::make_options(
            flowconfig_name,
            flowconfig_hash,
            flowconfig,
            Some(flow_config::LazyMode::Lazy),
            root.clone(),
            options_flags.clone(),
            saved_state_options_flags,
        ));
        // Auto-imports indexing is only useful for IDE/LSP features.
        Arc::make_mut(&mut options).autoimports = false;
        if verbose_focus {
            let opt_verbose = options.verbose.clone();
            let opt_verbose = match opt_verbose {
                Some(opt_verbose) => Arc::new(Verbose {
                    indent: opt_verbose.indent,
                    depth: opt_verbose.depth,
                    enabled_during_flowlib: opt_verbose.enabled_during_flowlib,
                    focused_files: Some(filenames.clone()),
                }),
                None => Arc::new(Verbose {
                    indent: 0,
                    depth: 1,
                    enabled_during_flowlib: false,
                    focused_files: Some(filenames.clone()),
                }),
            };
            Arc::make_mut(&mut options).verbose = Some(opt_verbose);
        }
        let offset_kind = flow_command_utils::offset_kind_of_offset_style(offset_style);
        // initialize loggers before doing too much, especially anything that might exit
        flow_logging_utils::init_loggers(&options, Some(flow_hh_logger::Level::Error));

        // do this after loggers are initialized, so we can complain properly
        let expanded_filenames =
            flow_command_utils::expand_file_list(&filenames, Some(&options.file_options));
        flow_hh_logger::info!("Checking {} files", expanded_filenames.len());

        if !ignore_version {
            flow_command_utils::assert_version(&flowconfig_for_assert);
        }

        let focus_targets: FlowOrdSet<FileKey> = expanded_filenames
            .iter()
            .map(|file| {
                let abs_path = flow_common::files::cached_canonicalize(Path::new(file.as_str()))
                    .unwrap_or_else(|_| std::path::PathBuf::from(file.as_str()));
                FileKey::source_file_of_absolute(&abs_path.to_string_lossy())
            })
            .collect();
        let error_flags = flow_command_utils::collect_error_flags(
            error_flags.color,
            error_flags.include_warnings,
            error_flags.max_warnings,
            error_flags.one_line,
            error_flags.list_files,
            error_flags.show_all_errors,
            error_flags.show_all_branches,
            error_flags.unicode,
            error_flags.message_width,
        );
        let client_include_warnings = error_flags.include_warnings;
        let printer = if json || json_version.is_some() || pretty {
            Printer::Json {
                pretty,
                version: json_version,
            }
        } else {
            Printer::Cli(&error_flags)
        };

        let (errors, warnings) = flow_server::server::check_once(
            options.clone(),
            |(errors, warnings, suppressed_errors, lazy_msg)| {
                let should_include_profile = options.profile;
                let print_errors = format_errors(
                    &printer,
                    client_include_warnings,
                    offset_kind,
                    &options,
                    (errors, warnings, &suppressed_errors),
                    lazy_msg,
                );
                Box::new(move |profiling| {
                    let profiling_props = if should_include_profile {
                        Some(profiling.to_json_properties())
                    } else {
                        None
                    };
                    print_errors(profiling_props);
                })
            },
            Some(focus_targets),
        );
        flow_common_exit_status::exit(flow_command_utils::get_check_or_status_exit_code(
            &errors,
            &warnings,
            error_flags.max_warnings,
        ))
    }

    pub(super) fn command() -> ClapCommand {
        ClapCommand::new(Visibility::Public, |args: Args| {
            let json_flags = args.json.into_json_flags();
            let warning_flags = args.options.warnings;
            let error_flags = args.error_display.into_error_flags_args(warning_flags);
            let options_flags = args.options.into_options_flags();
            let options_flags = flow_command_utils::OptionsFlags {
                quiet: options_flags.quiet || json_flags.json || json_flags.pretty,
                ..options_flags
            };
            self::main(
                args.base.into_base_flags(),
                error_flags,
                options_flags,
                json_flags.json,
                json_flags.pretty,
                args.json_version.into_json_version(),
                args.saved_state.into_saved_state_flags(),
                args.offset_style.into_offset_style(),
                args.ignore_version.ignore_version,
                args.verbose_focus,
                args.root.root,
                args.input_file,
                args.files,
                (),
            );
        })
    }
}

pub(crate) fn full_check_command() -> ClapCommand {
    full_check_command::command()
}

pub(crate) fn focus_check_command() -> ClapCommand {
    focus_check_command::command()
}
