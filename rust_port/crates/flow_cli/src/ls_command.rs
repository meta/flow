/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;

use clap::Parser;
use flow_command_utils::cli::BaseFlagsArgs;
use flow_command_utils::cli::ClapCommand;
use flow_command_utils::cli::FromFlagArgs;
use flow_command_utils::cli::IgnoreVersionFlagArgs;
use flow_command_utils::cli::JsonFlagsArgs;
use flow_command_utils::cli::RootFlagArgs;
use flow_command_utils::cli::StripRootFlagArgs;
use flow_command_utils::cli::Visibility;
use flow_common::files;
use flow_common::files::FileOptions;

// ***********************************************************************
// flow ls (list files) command
// ***********************************************************************

#[derive(Parser, Debug)]
#[command(name = "ls", about = "Lists files visible to Flow")]
struct Args {
    #[command(flatten)]
    base: BaseFlagsArgs,

    #[command(flatten)]
    ignore_version: IgnoreVersionFlagArgs,

    #[command(flatten)]
    strip_root: StripRootFlagArgs,

    /// Specify one or more ignore patterns, comma separated
    #[arg(long)]
    ignore: Option<String>,

    /// Specify one or more include patterns, comma separated
    #[arg(long)]
    include: Option<String>,

    /// Specify one or more patterns, comma separated, for files to treat as untyped
    #[arg(long)]
    untyped: Option<String>,

    /// Specify one or more patterns, comma separated, for files to treat as declarations
    #[arg(long)]
    declaration: Option<String>,

    #[command(flatten)]
    root: RootFlagArgs,

    #[command(flatten)]
    json: JsonFlagsArgs,

    #[command(flatten)]
    _from: FromFlagArgs,

    /// Even list ignored files
    #[arg(long)]
    all: bool,

    /// Even list non-existent specified files (normally they are silently dropped). Non-existent files are never considered to be libs.
    #[arg(long)]
    imaginary: bool,

    /// Output what kind of file each file is and why Flow cares about it
    #[arg(long)]
    explain: bool,

    /// File containing list of files to ls, one per line. If -, list of files is read from the standard input.
    #[arg(long = "input-file")]
    input_file: Option<String>,

    #[arg(value_name = "FILE")]
    files_or_dirs: Vec<String>,
}

enum FileResult {
    ImplicitlyIncluded,
    ExplicitlyIncluded,
    ImplicitlyIgnored,
    ExplicitlyIgnored(Option<String>),
    ImplicitLib,
    ExplicitLib,
    ConfigFile,
}

fn string_of_file_result(r: &FileResult) -> &'static str {
    match r {
        FileResult::ImplicitlyIncluded => "ImplicitlyIncluded",
        FileResult::ExplicitlyIncluded => "ExplicitlyIncluded",
        FileResult::ImplicitlyIgnored => "ImplicitlyIgnored",
        FileResult::ExplicitlyIgnored(_) => "ExplicitlyIgnored",
        FileResult::ImplicitLib => "ImplicitLib",
        FileResult::ExplicitLib => "ExplicitLib",
        FileResult::ConfigFile => "ConfigFile",
    }
}

fn string_of_file_result_with_padding(r: &FileResult) -> &'static str {
    match r {
        FileResult::ImplicitlyIncluded => "ImplicitlyIncluded",
        FileResult::ExplicitlyIncluded => "ExplicitlyIncluded",
        FileResult::ImplicitlyIgnored => "ImplicitlyIgnored ",
        FileResult::ExplicitlyIgnored(_) => "ExplicitlyIgnored ",
        FileResult::ImplicitLib => "ImplicitLib       ",
        FileResult::ExplicitLib => "ExplicitLib       ",
        FileResult::ConfigFile => "ConfigFile        ",
    }
}

fn explain(
    flowconfig_name: &str,
    root: &Path,
    options: &FileOptions,
    raw_file: &str,
) -> (String, FileResult) {
    let file = files::cached_canonicalize(Path::new(raw_file))
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| raw_file.to_string());
    let file_path = Path::new(&file);
    let result = {
        let (is_ignored, backup) = files::is_ignored(options, &file);
        let is_lib = file_path.exists() && files::is_configured_lib_file(options, &file);
        if is_lib {
            // This is a lib file
            let flowtyped_path = files::get_flowtyped_path(root);
            if file_path.starts_with(&flowtyped_path) {
                FileResult::ImplicitLib
            } else {
                FileResult::ExplicitLib
            }
        } else if flow_server_files::server_files_js::config_file(flowconfig_name, root) == file {
            FileResult::ConfigFile
        } else if is_ignored {
            FileResult::ExplicitlyIgnored(backup)
        } else if options.implicitly_include_root && file_path.starts_with(root) {
            FileResult::ImplicitlyIncluded
        } else if files::is_included(options, &file) {
            FileResult::ExplicitlyIncluded
        } else {
            FileResult::ImplicitlyIgnored
        }
    };
    (raw_file.to_string(), result)
}

fn json_of_files_with_explanations(
    files_with_results: &[(String, FileResult)],
) -> serde_json::Value {
    let mut map = serde_json::Map::new();
    for (file, res) in files_with_results {
        let value = match res {
            FileResult::ExplicitlyIgnored(Some(backup)) => {
                serde_json::json!({
                    "explanation": string_of_file_result(res),
                    "backup": backup,
                })
            }
            _ => {
                serde_json::json!({
                    "explanation": string_of_file_result(res),
                })
            }
        };
        map.insert(file.clone(), value);
    }
    serde_json::Value::Object(map)
}

fn iter_get_next(f: &mut dyn FnMut(&str), get_next: &mut dyn FnMut() -> Vec<String>) {
    loop {
        let result = get_next();
        if result.is_empty() {
            break;
        }
        for item in &result {
            f(item);
        }
    }
}

fn make_options(
    flowconfig: &flow_config::FlowConfig,
    root: &Path,
    ignore_flag: Option<String>,
    include_flag: Option<String>,
    untyped_flag: Option<String>,
    declaration_flag: Option<String>,
) -> Arc<FileOptions> {
    if ignore_flag.is_none()
        && include_flag.is_none()
        && untyped_flag.is_none()
        && declaration_flag.is_none()
    {
        return flow_command_utils::file_options_of_flowconfig(root, flowconfig);
    }

    let includes = flow_command_utils::list_of_string_arg(include_flag);
    let ignores: Vec<(String, Option<String>)> =
        flow_command_utils::list_of_string_arg(ignore_flag)
            .into_iter()
            .map(|ignore| (ignore, None))
            .collect();
    let untyped = flow_command_utils::list_of_string_arg(untyped_flag);
    let declarations = flow_command_utils::list_of_string_arg(declaration_flag);
    let libs: Vec<String> = vec![];
    let temp_dir = flow_command_utils::normalize_temp_dir(&None);
    flow_command_utils::file_options(
        flowconfig,
        root,
        Some("prelude"),
        temp_dir.as_path(),
        ignores,
        includes,
        libs,
        untyped,
        declarations,
    )
}

// The problem with Files.wanted is that it says yes to everything except ignored files and libs.
// So implicitly ignored files (like files in another directory) pass the Files.wanted check
fn wanted(root: &Path, config_file: &str, options: &FileOptions, file: &str) -> bool {
    if file == config_file {
        return true;
    }
    let file_path = Path::new(file);
    files::wanted(options, true, file)
        && ((options.implicitly_include_root && file_path.starts_with(root))
            || files::is_included(options, file)
            || (file_path.exists() && files::is_configured_lib_file(options, file)))
}

// Directories will return a closure that returns every file under that
// directory. Individual files will return a closure that returns just that file
fn get_ls_files(
    root: &Path,
    config_file: &str,
    all: bool,
    options: Arc<FileOptions>,
    imaginary: bool,
    file_or_dir: Option<&str>,
) -> Box<dyn FnMut() -> Vec<String>> {
    match file_or_dir {
        None => {
            let mut all_files = Vec::new();
            let options_for_filter = Arc::clone(&options);
            files::make_next_files(root, None, all, true, options, true, None, None, |chunk| {
                for p in chunk {
                    let path = p.to_string_lossy();
                    if !files::is_in_flowlib(&options_for_filter, &path) {
                        all_files.push(path.into_owned());
                    }
                }
            });
            let mut returned = false;
            Box::new(move || {
                if returned {
                    vec![]
                } else {
                    returned = true;
                    std::mem::take(&mut all_files)
                }
            })
        }
        Some(dir) if Path::new(dir).is_dir() => {
            let subdir = Path::new(dir).to_path_buf();
            let mut all_files = Vec::new();
            let options_for_filter = Arc::clone(&options);
            files::make_next_files(
                root,
                Some(&subdir),
                all,
                true,
                options,
                true,
                None,
                None,
                |chunk| {
                    for p in chunk {
                        let path = p.to_string_lossy();
                        if !files::is_in_flowlib(&options_for_filter, &path) {
                            all_files.push(path.into_owned());
                        }
                    }
                },
            );
            let mut returned = false;
            Box::new(move || {
                if returned {
                    vec![]
                } else {
                    returned = true;
                    std::mem::take(&mut all_files)
                }
            })
        }
        Some(file) => {
            if (Path::new(file).exists() || imaginary)
                // Make flow ls never report flowlib files
                && !files::is_in_flowlib(&options, file)
                && (all || wanted(root, config_file, &options, file))
            {
                let file = files::cached_canonicalize(Path::new(file))
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_else(|_| file.to_string());
                let mut returned = false;
                Box::new(move || {
                    if returned {
                        vec![]
                    } else {
                        returned = true;
                        vec![file.clone()]
                    }
                })
            } else {
                Box::new(Vec::new)
            }
        }
    }
}

// We have a list of get_next() functions. This combines them into a single
// get_next function
fn concat_get_next(
    mut get_nexts: Vec<Box<dyn FnMut() -> Vec<String>>>,
) -> Box<dyn FnMut() -> Vec<String>> {
    let mut index = 0;
    Box::new(move || {
        while index < get_nexts.len() {
            let result = get_nexts[index]();
            if result.is_empty() {
                index += 1;
            } else {
                return result;
            }
        }
        vec![]
    })
}

// Append a constant list of files to the get_next function
fn get_next_append_const(
    mut get_next: Box<dyn FnMut() -> Vec<String>>,
    items: Vec<String>,
) -> Box<dyn FnMut() -> Vec<String>> {
    let mut remaining = Some(items);
    Box::new(move || {
        let result = get_next();
        if !result.is_empty() {
            return result;
        }
        remaining.take().unwrap_or_default()
    })
}

pub(crate) fn get_all_flow_files(flowconfig_name: &str, root: &Path) -> Vec<String> {
    let config_path = root.join(flowconfig_name);
    let config_path = config_path.to_string_lossy().to_string();
    let (flowconfig, _) = flow_command_utils::read_config_and_hash_or_exit(&config_path, true);
    let options = flow_command_utils::file_options_of_flowconfig(root, &flowconfig);
    let config_file = flow_server_files::server_files_js::config_file(flowconfig_name, root);
    let mut next_files = get_ls_files(root, &config_file, false, options, false, None);
    next_files = get_next_append_const(next_files, vec![config_file]);
    files::get_all(&mut *next_files).into_iter().collect()
}

fn main_impl(args: Args) {
    let base_flags = args.base.into_base_flags();
    let flowconfig_name = base_flags.flowconfig_name;
    let ignore_version = args.ignore_version.ignore_version;
    let strip_root = args.strip_root.strip_root;
    let ignore_flag = args.ignore;
    let include_flag = args.include;
    let untyped_flag = args.untyped;
    let declaration_flag = args.declaration;
    let root_flag = args.root.root;
    let json_flags = args.json.into_json_flags();
    let json = json_flags.json;
    let pretty = json_flags.pretty;
    let all = args.all;
    let imaginary = args.imaginary;
    let reason = args.explain;
    let input_file = args.input_file;
    let root_or_files = args.files_or_dirs;

    let files_or_dirs = flow_command_utils::get_filenames_from_input(
        true,
        input_file.as_deref(),
        Some(&root_or_files),
    );
    let root_hint: Option<String> = match &root_flag {
        Some(r) => Some(r.clone()),
        None => match files_or_dirs.first() {
            Some(first_file) => {
                // If the first_file doesn't exist or if we can't find a .flowconfig, we'll error. If
                // --strip-root is passed, we want the error to contain a relative path.
                let first_file = if strip_root {
                    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
                    files::relative_path(&cwd, first_file)
                } else {
                    first_file.to_string()
                };
                Some(first_file)
            }
            None => None,
        },
    };
    let root = flow_command_utils::guess_root(&flowconfig_name, root_hint.as_deref());
    let config_path = root.join(&flowconfig_name);
    let config_path_str = config_path.to_string_lossy().to_string();
    let (flowconfig, warnings, _hash) =
        match flow_config::get_with_ignored_version(&config_path_str, ignore_version) {
            Ok(r) => r,
            Err(flow_config::Error(line, msg)) => {
                eprintln!(".flowconfig:{} {}", line, msg);
                flow_common_exit_status::exit(
                    flow_common_exit_status::FlowExitStatus::InvalidFlowconfig,
                );
            }
        };
    if !ignore_version && !warnings.is_empty() {
        for flow_config::Warning(line, message) in &warnings {
            eprintln!(".flowconfig:{} {}", line, message);
        }
        std::process::exit(8);
    }
    let options = make_options(
        &flowconfig,
        &root,
        ignore_flag,
        include_flag,
        untyped_flag,
        declaration_flag,
    );
    let config_file_absolute =
        flow_server_files::server_files_js::config_file(&flowconfig_name, &root);
    let mut next_files: Box<dyn FnMut() -> Vec<String>> = if files_or_dirs.is_empty() {
        get_ls_files(
            &root,
            &config_file_absolute,
            all,
            Arc::clone(&options),
            imaginary,
            None,
        )
    } else {
        let get_nexts: Vec<Box<dyn FnMut() -> Vec<String>>> = files_or_dirs
            .iter()
            .map(|f| {
                get_ls_files(
                    &root,
                    &config_file_absolute,
                    all,
                    Arc::clone(&options),
                    imaginary,
                    Some(f),
                )
            })
            .collect();
        concat_get_next(get_nexts)
    };
    let root_str = format!("{}/", root.to_string_lossy());
    let include_config_file = files_or_dirs.is_empty()
        || files_or_dirs
            .iter()
            .any(|f| Path::new(f).is_dir() && root.starts_with(Path::new(f)));
    if include_config_file {
        next_files = get_next_append_const(next_files, vec![config_file_absolute.clone()]);
    }
    let normalize_filename = |filename: &str| -> String {
        if !strip_root {
            filename.to_string()
        } else {
            files::relative_path(Path::new(&root_str), filename)
        }
    };
    if json || pretty {
        let all_files = files::get_all(&mut *next_files);
        let files: Vec<String> = all_files.into_iter().collect();

        let json_value = if reason {
            // Mapping may cause a stack overflow. To avoid that, we always use rev_map.
            // Since the amount of rev_maps we use is odd, we reverse the list once more
            // at the end
            let files_with_results: Vec<(String, FileResult)> = files
                .iter()
                .map(|f| {
                    let (file, result) = explain(&flowconfig_name, &root, &options, f);
                    (normalize_filename(&file), result)
                })
                .collect();
            json_of_files_with_explanations(&files_with_results)
        } else {
            let arr: Vec<serde_json::Value> = files
                .iter()
                .map(|f| serde_json::Value::String(normalize_filename(f)))
                .collect();
            serde_json::Value::Array(arr)
        };

        if pretty {
            println!("{}", serde_json::to_string_pretty(&json_value).unwrap());
        } else {
            println!("{}", serde_json::to_string(&json_value).unwrap());
        }
    } else {
        if reason {
            iter_get_next(
                &mut |filename: &str| {
                    let (f, r) = explain(&flowconfig_name, &root, &options, filename);
                    println!(
                        "{}    {}",
                        string_of_file_result_with_padding(&r),
                        normalize_filename(&f)
                    );
                },
                &mut *next_files,
            );
        } else {
            iter_get_next(
                &mut |filename: &str| {
                    println!("{}", normalize_filename(filename));
                },
                &mut *next_files,
            );
        }
    }
}

pub(crate) fn command() -> ClapCommand {
    ClapCommand::new(Visibility::Public, main_impl)
}
