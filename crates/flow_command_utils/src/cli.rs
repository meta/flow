/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::Path;
use std::time::Duration;

use clap::ArgAction;
use clap::Args;
use clap::FromArgMatches;
use clap::Parser;
use clap::ValueEnum;
use clap::error::ErrorKind;
use flow_common::options::SavedStateFetcher;
use flow_common::slow_to_check_logging::SlowToCheckLogging;
use flow_common::verbose::Verbose;
use flow_common_errors::error_utils::cli_output;
use flow_common_errors::error_utils::json_output::JsonVersion;
use flow_common_exit::FlowExitStatus;
use flow_config::FileWatcher;
use flow_config::LazyMode;
use flow_hh_logger::Level as LogLevel;
use flow_server_utils::file_input::FileInput;

use crate::BaseFlags;
use crate::CodemodParams;
use crate::ConnectParams;
use crate::DEFAULT_CONNECT_RETRIES;
use crate::DEFAULT_FILE_WATCHER_MERGEBASE_WITH;
use crate::DEFAULT_FILE_WATCHER_TIMEOUT;
use crate::ErrorFlagsArgs;
use crate::FileWatcherFlags;
use crate::FlowconfigFlags;
use crate::JsonFlags;
use crate::OffsetStyle;
use crate::OnMismatchBehavior;
use crate::OptionsFlags;
use crate::SavedStateFlags;
use crate::UnicodeMode;
use crate::apply_from_value;
use crate::convert_input_pos;
use crate::die_bad_args;
use crate::exe_name;
use crate::expand_path;
use crate::get_file_from_filename_or_stdin;
use crate::list_of_string_arg;
use crate::maybe_run_in_cgroup_bool;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Visibility {
    Public,
    Internal,
    Experimental,
}

pub struct ClapCommand {
    name: String,
    doc: String,
    visibility: Visibility,
    build: Box<dyn Fn() -> clap::Command + Send + Sync>,
    run: Box<dyn Fn(clap::ArgMatches) + Send + Sync>,
}

impl ClapCommand {
    pub fn new<T: Parser + 'static>(
        visibility: Visibility,
        run: impl Fn(T) + Send + Sync + 'static,
    ) -> Self {
        let prototype = T::command();
        let name = prototype.get_name().to_string();
        let doc = prototype
            .get_about()
            .map(|s| s.to_string())
            .unwrap_or_default();
        Self {
            name,
            doc,
            visibility,
            build: Box::new(|| prepare_clap_command(T::command())),
            run: Box::new(move |matches| {
                let parsed = T::from_arg_matches(&matches)
                    .unwrap_or_else(|err| die_bad_args(err.to_string().trim_end()));
                run(parsed);
            }),
        }
    }

    pub fn with_command<T: FromArgMatches + 'static>(
        visibility: Visibility,
        build: impl Fn() -> clap::Command + Send + Sync + 'static,
        run: impl Fn(T) + Send + Sync + 'static,
    ) -> Self {
        let prototype = build();
        let name = prototype.get_name().to_string();
        let doc = prototype
            .get_about()
            .map(|s| s.to_string())
            .unwrap_or_default();
        Self {
            name,
            doc,
            visibility,
            build: Box::new(move || prepare_clap_command(build())),
            run: Box::new(move |matches| {
                let parsed = T::from_arg_matches(&matches)
                    .unwrap_or_else(|err| die_bad_args(err.to_string().trim_end()));
                run(parsed);
            }),
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn doc(&self) -> &str {
        &self.doc
    }

    pub fn visibility(&self) -> Visibility {
        self.visibility
    }

    pub fn build_command(&self) -> clap::Command {
        (self.build)()
    }

    pub fn completion_flags(&self) -> BTreeMap<String, bool> {
        let mut cmd = self.build_command();
        cmd.build();
        let mut flags = BTreeMap::new();
        for arg in cmd.get_arguments() {
            let takes_values = arg.get_action().takes_values();
            if let Some(long) = arg.get_long() {
                flags.insert(format!("--{long}"), takes_values);
            }
            if let Some(aliases) = arg.get_all_aliases() {
                for alias in aliases {
                    flags.insert(format!("--{alias}"), takes_values);
                }
            }
            if let Some(short) = arg.get_short() {
                flags.insert(format!("-{short}"), takes_values);
            }
            if let Some(shorts) = arg.get_all_short_aliases() {
                for short in shorts {
                    flags.insert(format!("-{short}"), takes_values);
                }
            }
        }
        flags
    }

    pub fn run(&self, argv: &[String]) {
        let exe = match std::env::var("IN_FLOW_TEST").as_deref() {
            Ok("1" | "true") => "flow".to_string(),
            Ok(_) | Err(_) => exe_name(),
        };
        let bin_name = if self.name.is_empty() || self.name == "default" {
            exe
        } else {
            format!("{exe} {}", self.name)
        };
        let cmd = self.build_command().bin_name(bin_name).no_binary_name(true);
        match cmd.clone().try_get_matches_from(argv) {
            Ok(matches) => {
                if let Some(from_value) = extract_from_in_match_chain(&cmd, &matches) {
                    apply_from_value(from_value);
                }
                if let Some(no_cgroup) = extract_no_cgroup_in_match_chain(&cmd, &matches) {
                    maybe_run_in_cgroup_bool(no_cgroup);
                }
                (self.run)(matches);
            }
            Err(err) => handle_clap_error(err, argv),
        }
    }
}

fn ignore_empty_env_vars_with<F>(cmd: clap::Command, is_empty: &F) -> clap::Command
where
    F: Fn(&OsStr) -> bool,
{
    let cmd = cmd.mut_args(|arg| {
        if let Some(env_name) = arg.get_env()
            && is_empty(env_name)
        {
            return arg.env(None::<&str>);
        }
        arg
    });
    cmd.mut_subcommands(|sub| ignore_empty_env_vars_with(sub, is_empty))
}

fn ignore_empty_env_vars(cmd: clap::Command) -> clap::Command {
    ignore_empty_env_vars_with(cmd, &|env_name| {
        std::env::var_os(env_name).is_some_and(|v| v.is_empty())
    })
}

fn configure_subcommands_recursive(cmd: clap::Command) -> clap::Command {
    let cmd = cmd
        .args_override_self(true)
        .disable_version_flag(true)
        .color(clap::ColorChoice::Never);
    cmd.mut_subcommands(configure_subcommands_recursive)
}

pub fn prepare_clap_command(cmd: clap::Command) -> clap::Command {
    ignore_empty_env_vars(configure_subcommands_recursive(cmd))
}

fn collect_match_chain<'a>(
    cmd: &'a clap::Command,
    matches: &'a clap::ArgMatches,
    chain: &mut Vec<(&'a clap::Command, &'a clap::ArgMatches)>,
) {
    chain.push((cmd, matches));
    if let Some((sub_name, sub_matches)) = matches.subcommand()
        && let Some(sub_cmd) = cmd.find_subcommand(sub_name)
    {
        collect_match_chain(sub_cmd, sub_matches, chain);
    }
}

/// Returns `None` if no command in the matched subcommand chain declares `--from`,
/// or `Some(explicit_value)` if at least one level declares `--from` (deepest explicit value wins).
fn extract_from_in_match_chain(
    cmd: &clap::Command,
    matches: &clap::ArgMatches,
) -> Option<Option<String>> {
    let mut chain = Vec::new();
    collect_match_chain(cmd, matches, &mut chain);
    let mut has_from = false;
    let mut explicit_from = None;
    for (level_cmd, level_matches) in chain.into_iter().rev() {
        if let Some(arg) = level_cmd
            .get_arguments()
            .find(|arg| arg.get_long() == Some("from"))
        {
            has_from = true;
            if explicit_from.is_none()
                && let Some(value) = level_matches.get_one::<String>(arg.get_id().as_str())
            {
                explicit_from = Some(value.clone());
            }
        }
    }
    has_from.then_some(explicit_from)
}

fn extract_no_cgroup_in_match_chain(
    cmd: &clap::Command,
    matches: &clap::ArgMatches,
) -> Option<bool> {
    let mut chain = Vec::new();
    collect_match_chain(cmd, matches, &mut chain);
    for (level_cmd, level_matches) in chain.into_iter().rev() {
        if let Some(arg) = level_cmd
            .get_arguments()
            .find(|arg| arg.get_long() == Some("no-cgroup"))
        {
            return Some(level_matches.get_flag(arg.get_id().as_str()));
        }
    }
    None
}

fn detect_json_error_mode(argv: &[String]) -> Option<bool> {
    let has_pretty = argv.iter().any(|s| s == "--pretty");
    let has_json = argv.iter().any(|s| s == "--json");
    if has_pretty || has_json {
        Some(has_pretty)
    } else {
        None
    }
}

pub fn handle_clap_error(err: clap::Error, argv: &[String]) -> ! {
    match err.kind() {
        ErrorKind::DisplayHelp | ErrorKind::DisplayVersion => {
            err.print().expect("failed to write help output");
            flow_common_exit::exit(FlowExitStatus::NoError, None);
        }
        _ => {
            if let Some(pretty) = detect_json_error_mode(argv) {
                flow_common_exit::set_json_mode(pretty);
            }
            die_bad_args(err.to_string().trim_end());
        }
    }
}

pub fn parse_env_truthy(s: &str) -> Result<bool, String> {
    Ok(!s.is_empty() && !matches!(s.to_ascii_lowercase().as_str(), "0" | "false"))
}

pub fn parse_flow_bool(s: &str) -> Result<bool, String> {
    match s {
        "true" | "1" => Ok(true),
        "false" | "0" => Ok(false),
        _ => Err("expected one of: true, false, 0, 1".to_string()),
    }
}

pub fn parse_non_negative_i32(s: &str) -> Result<i32, String> {
    let value = s
        .parse::<i32>()
        .map_err(|_| format!("expected a non-negative integer, got {s:?}"))?;
    if value < 0 {
        return Err(format!("expected a non-negative integer, got {s:?}"));
    }
    Ok(value)
}

pub fn parse_non_negative_u32(s: &str) -> Result<u32, String> {
    parse_non_negative_i32(s).map(|v| v as u32)
}

pub fn format_two_columns(
    col_width: Option<usize>,
    indent: usize,
    rows: &[(String, String)],
) -> String {
    let col_width =
        col_width.unwrap_or_else(|| rows.iter().map(|(left, _)| left.len()).max().unwrap_or(0) + 1);
    let pad = " ".repeat(indent);
    rows.iter()
        .map(|(left, right)| {
            let spaces = col_width.saturating_sub(left.len()).max(1);
            format!("{pad}{left}{}{right}", " ".repeat(spaces))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn parse_location_with_optional_filename_for_cmd(
    cmd_name: &str,
    usage: &str,
    path: Option<&str>,
    args: &[String],
) -> (FileInput, i32, i32) {
    let exit = || -> ! {
        flow_common_exit::exit(FlowExitStatus::CommandlineUsageError, Some(usage));
    };
    let (file, line, column) = match args {
        [file, line, column] => (FileInput::FileName(expand_path(file)), line, column),
        [line, column] => (
            get_file_from_filename_or_stdin(cmd_name, None, path),
            line,
            column,
        ),
        _ => exit(),
    };
    let (line, column) = match (line.parse::<i32>(), column.parse::<i32>()) {
        (Ok(line), Ok(column)) => (line, column),
        _ => exit(),
    };
    let (line, column) = convert_input_pos(line, column);
    (file, line, column)
}

#[derive(Args, Clone, Debug)]
pub struct BaseFlagsArgs {
    /// Set the name of the flow configuration file. (default: .flowconfig)
    #[arg(
        long = "flowconfig-name",
        default_value = ".flowconfig",
        env = "FLOW_CONFIG_NAME"
    )]
    pub flowconfig_name: String,
}

impl BaseFlagsArgs {
    pub fn into_base_flags(self) -> BaseFlags {
        BaseFlags {
            flowconfig_name: self.flowconfig_name,
        }
    }
}

#[derive(Args, Clone, Debug, Default)]
pub struct FromFlagArgs {
    /// Specify who is calling this CLI command (used by logging)
    #[arg(long)]
    pub from: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum JsonVersionArg {
    #[value(name = "1")]
    V1,
    #[value(name = "2")]
    V2,
}

impl From<JsonVersionArg> for JsonVersion {
    fn from(value: JsonVersionArg) -> Self {
        match value {
            JsonVersionArg::V1 => JsonVersion::JsonV1,
            JsonVersionArg::V2 => JsonVersion::JsonV2,
        }
    }
}

#[derive(Args, Clone, Copy, Debug, Default)]
pub struct JsonVersionFlagArgs {
    /// Version of the JSON output format (1 or 2)
    #[arg(long = "json-version", value_enum)]
    pub json_version: Option<JsonVersionArg>,
}

impl JsonVersionFlagArgs {
    pub fn into_json_version(self) -> Option<JsonVersion> {
        self.json_version.map(Into::into)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum)]
pub enum ColorModeArg {
    #[value(name = "never")]
    Never,
    #[value(name = "always")]
    Always,
    #[default]
    #[value(name = "auto")]
    Auto,
    #[value(name = "unstable_ide_mode_EXPOSED_FOR_TESTING", hide = true)]
    IdeDetailedError,
}

impl From<ColorModeArg> for cli_output::RenderingMode {
    fn from(value: ColorModeArg) -> Self {
        match value {
            ColorModeArg::Never => cli_output::RenderingMode::CliColorNever,
            ColorModeArg::Always => cli_output::RenderingMode::CliColorAlways,
            ColorModeArg::Auto => cli_output::RenderingMode::CliColorAuto,
            ColorModeArg::IdeDetailedError => cli_output::RenderingMode::IdeDetailedError,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum)]
pub enum UnicodeModeArg {
    #[value(name = "never")]
    Never,
    #[value(name = "always")]
    Always,
    #[default]
    #[value(name = "auto")]
    Auto,
}

impl From<UnicodeModeArg> for UnicodeMode {
    fn from(value: UnicodeModeArg) -> Self {
        match value {
            UnicodeModeArg::Never => UnicodeMode::Never,
            UnicodeModeArg::Always => UnicodeMode::Always,
            UnicodeModeArg::Auto => UnicodeMode::Auto,
        }
    }
}

/// Error display flags excluding `--include-warnings` / `--max-warnings` (which live in
/// `WarningFlagsArgs` and are also flattened by `OptionsFlagsArgs`).
#[derive(Args, Clone, Copy, Debug)]
pub struct ErrorDisplayFlagsArgs {
    /// Display terminal output in color. never, always, auto (default: auto)
    #[arg(long, value_enum, default_value_t = ColorModeArg::Auto)]
    pub color: ColorModeArg,

    /// Escapes newlines so that each error prints on one line
    #[arg(long = "one-line")]
    pub one_line: bool,

    /// List files with errors
    #[arg(long = "list-files")]
    pub list_files: bool,

    /// Print all errors (the default is to truncate after 50 errors)
    #[arg(long = "show-all-errors")]
    pub show_all_errors: bool,

    /// Print all branch errors (the default is to print the most relevant branches)
    #[arg(long = "show-all-branches")]
    pub show_all_branches: bool,

    /// Display terminal output with unicode decoration. never, always, auto (default: auto)
    #[arg(long, value_enum, default_value_t = UnicodeModeArg::Auto)]
    pub unicode: UnicodeModeArg,

    /// Sets the width of messages but not code snippets (defaults to the smaller of 120 or the terminal width)
    #[arg(long = "message-width")]
    pub message_width: Option<i32>,
}

impl ErrorDisplayFlagsArgs {
    pub fn into_error_flags_args(self, warning_flags: WarningFlagsArgs) -> ErrorFlagsArgs {
        ErrorFlagsArgs {
            color: self.color.into(),
            include_warnings: warning_flags.include_warnings,
            max_warnings: warning_flags.max_warnings,
            one_line: self.one_line,
            list_files: self.list_files,
            show_all_errors: self.show_all_errors,
            show_all_branches: self.show_all_branches,
            unicode: self.unicode.into(),
            message_width: self.message_width,
        }
    }
}

#[derive(Args, Clone, Copy, Debug)]
pub struct ErrorFlagsCliArgs {
    #[command(flatten)]
    pub warnings: WarningFlagsArgs,

    #[command(flatten)]
    pub display: ErrorDisplayFlagsArgs,
}

impl ErrorFlagsCliArgs {
    pub fn into_error_flags_args(self) -> ErrorFlagsArgs {
        self.display.into_error_flags_args(self.warnings)
    }
}

#[derive(Args, Clone, Copy, Debug, Default)]
pub struct NoCgroupFlagArgs {
    /// Don't automatically run this command in a cgroup (if cgroups are available)
    #[arg(long = "no-cgroup")]
    pub no_cgroup: bool,
}

#[derive(Args, Clone, Debug, Default)]
pub struct LogFileFlagsArgs {
    /// Path to log file (default: /tmp/flow/<escaped root path>.log)
    #[arg(long = "log-file", env = "FLOW_LOG_FILE")]
    pub log_file: Option<String>,

    /// Path to log file (default: /tmp/flow/<escaped root path>.monitor_log)
    #[arg(long = "monitor-log-file", env = "FLOW_MONITOR_LOG_FILE")]
    pub monitor_log_file: Option<String>,
}

impl LogFileFlagsArgs {
    pub fn into_log_files(self) -> (Option<String>, Option<String>) {
        fn normalize(log_file: String) -> String {
            let path = Path::new(&log_file);
            let dirname = path.parent().unwrap_or(Path::new("."));
            let basename = path.file_name().unwrap_or_default();
            dirname.join(basename).to_string_lossy().to_string()
        }
        (
            self.log_file.map(normalize),
            self.monitor_log_file.map(normalize),
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum FileWatcherArg {
    #[value(name = "none")]
    None,
    #[value(name = "dfind")]
    Dfind,
    #[value(name = "watchman")]
    Watchman,
    #[value(name = "edenfs")]
    Edenfs,
}

impl From<FileWatcherArg> for FileWatcher {
    fn from(value: FileWatcherArg) -> Self {
        match value {
            FileWatcherArg::None => FileWatcher::NoFileWatcher,
            FileWatcherArg::Dfind => FileWatcher::DFind,
            FileWatcherArg::Watchman => FileWatcher::Watchman,
            FileWatcherArg::Edenfs => FileWatcher::EdenFS,
        }
    }
}

#[derive(Args, Clone, Debug, Default)]
pub struct FileWatcherFlagsArgs {
    /// Which file watcher Flow should use (none, dfind, watchman, edenfs). Flow will ignore file system events if this is set to none. (default: dfind)
    #[arg(long = "file-watcher", value_enum)]
    pub file_watcher: Option<FileWatcherArg>,

    /// Enable debug logging for the file watcher. This is very noisy
    #[arg(
        long = "file-watcher-debug",
        env = "FLOW_FILE_WATCHER_DEBUG",
        action = ArgAction::SetTrue,
        value_parser = parse_env_truthy
    )]
    pub file_watcher_debug: bool,

    /// Maximum time to wait for the file watcher to initialize, in seconds. 0 means no timeout
    #[arg(
        long = "file-watcher-timeout",
        value_parser = parse_non_negative_u32,
        help = format!(
            "Maximum time to wait for the file watcher to initialize, in seconds. 0 means no timeout (default: {DEFAULT_FILE_WATCHER_TIMEOUT})"
        ),
    )]
    pub file_watcher_timeout: Option<u32>,

    /// Symbolic commit against which to compute the mergebase used to find changed files.
    #[arg(
        long = "file-watcher-mergebase-with",
        help = format!(
            "Symbolic commit against which to compute the mergebase used to find changed files. (default: {DEFAULT_FILE_WATCHER_MERGEBASE_WITH})"
        ),
    )]
    pub file_watcher_mergebase_with: Option<String>,

    /// Maximum time to wait for the file watcher to synchronize, in milliseconds. 0 means no timeout. Currently only used by Watchman.
    #[arg(long = "file-watcher-sync-timeout", value_parser = parse_non_negative_u32)]
    pub file_watcher_sync_timeout: Option<u32>,
}

impl FileWatcherFlagsArgs {
    pub fn into_file_watcher_flags(self) -> FileWatcherFlags {
        FileWatcherFlags {
            file_watcher: self.file_watcher.map(Into::into),
            file_watcher_debug: self.file_watcher_debug,
            file_watcher_timeout: self.file_watcher_timeout,
            file_watcher_mergebase_with: self.file_watcher_mergebase_with,
            file_watcher_sync_timeout: self.file_watcher_sync_timeout,
        }
    }
}

#[derive(Args, Clone, Copy, Debug, Default)]
pub struct NoRestartFlagArgs {
    /// If the server dies, do not try and restart it; just exit
    #[arg(long = "no-auto-restart")]
    pub no_restart: bool,
}

#[derive(Args, Clone, Copy, Debug, Default)]
pub struct CoverageFlagArgs {
    /// Compute expression coverage for `flow batch-coverage`
    #[arg(long)]
    pub coverage: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum OffsetStyleArg {
    #[value(name = "utf8-bytes")]
    Utf8Bytes,
    #[value(name = "js-indices")]
    JsIndices,
}

impl From<OffsetStyleArg> for OffsetStyle {
    fn from(value: OffsetStyleArg) -> Self {
        match value {
            OffsetStyleArg::Utf8Bytes => OffsetStyle::Utf8Bytes,
            OffsetStyleArg::JsIndices => OffsetStyle::JsIndices,
        }
    }
}

#[derive(Args, Clone, Copy, Debug, Default)]
pub struct OffsetStyleFlagArgs {
    /// How to compute offsets in JSON output (utf8-bytes, js-indices) (default: utf8-bytes)
    #[arg(long = "offset-style", value_enum)]
    pub offset_style: Option<OffsetStyleArg>,
}

impl OffsetStyleFlagArgs {
    pub fn into_offset_style(self) -> Option<OffsetStyle> {
        self.offset_style.map(Into::into)
    }
}

#[derive(Args, Clone, Debug, Default)]
pub struct TempDirFlagArgs {
    /// Directory in which to store temp files (default: FLOW_TEMP_DIR, or /tmp/flow/)
    #[arg(long = "temp-dir", env = "FLOW_TEMP_DIR")]
    pub temp_dir: Option<String>,
}

#[derive(Args, Clone, Debug, Default)]
pub struct RootFlagArgs {
    /// Project root directory containing the .flowconfig
    #[arg(long)]
    pub root: Option<String>,
}

#[derive(Args, Clone, Copy, Debug, Default)]
pub struct IgnoreVersionFlagArgs {
    /// Ignore the version constraint in .flowconfig
    #[arg(
        long = "ignore-version",
        env = "FLOW_IGNORE_VERSION",
        action = ArgAction::SetTrue,
        value_parser = parse_env_truthy
    )]
    pub ignore_version: bool,
}

#[derive(Args, Clone, Debug, Default)]
pub struct PathFlagArgs {
    /// Specify (fake) path to file when reading data from stdin
    #[arg(long)]
    pub path: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum LazyModeArg {
    #[value(name = "true")]
    True,
    #[value(name = "false")]
    False,
    #[value(name = "fs")]
    Fs,
    #[value(name = "watchman")]
    Watchman,
    #[value(name = "none")]
    None,
}

impl From<LazyModeArg> for LazyMode {
    fn from(value: LazyModeArg) -> Self {
        match value {
            LazyModeArg::True | LazyModeArg::Fs => LazyMode::Lazy,
            LazyModeArg::False | LazyModeArg::None => LazyMode::NonLazy,
            LazyModeArg::Watchman => LazyMode::WatchmanDeprecated,
        }
    }
}

#[derive(Args, Clone, Copy, Debug, Default)]
pub struct LazyFlagsArgs {
    /// Only check changed files. Shorthand for `--lazy-mode true`
    #[arg(long)]
    pub lazy: bool,

    /// If true, only check changed files
    #[arg(long = "lazy-mode", value_enum, env = "FLOW_LAZY_MODE")]
    pub lazy_mode: Option<LazyModeArg>,
}

impl LazyFlagsArgs {
    pub fn into_lazy_mode(self) -> Option<LazyMode> {
        let lazy_mode = self.lazy_mode.map(Into::into);
        if self.lazy && lazy_mode.is_none() {
            Some(LazyMode::Lazy)
        } else {
            lazy_mode
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum)]
pub enum OnMismatchBehaviorArg {
    #[default]
    #[value(name = "choose-newest")]
    ChooseNewest,
    #[value(name = "stop-server")]
    StopServer,
    #[value(name = "restart-client")]
    RestartClient,
    #[value(name = "error-client")]
    ErrorClient,
}

impl From<OnMismatchBehaviorArg> for OnMismatchBehavior {
    fn from(value: OnMismatchBehaviorArg) -> Self {
        match value {
            OnMismatchBehaviorArg::ChooseNewest => OnMismatchBehavior::ChooseNewest,
            OnMismatchBehaviorArg::StopServer => OnMismatchBehavior::StopServer,
            OnMismatchBehaviorArg::RestartClient => OnMismatchBehavior::RestartClient,
            OnMismatchBehaviorArg::ErrorClient => OnMismatchBehavior::ErrorClient,
        }
    }
}

#[derive(Args, Clone, Debug)]
pub struct ConnectFlagsNoLazyArgs {
    /// Maximum time to wait, in seconds
    #[arg(long)]
    pub timeout: Option<i32>,

    /// Set the number of retries. (default: 10)
    #[arg(long)]
    pub retries: Option<i32>,

    /// If the server is not running, do not start it; just exit
    #[arg(long = "no-auto-start")]
    pub no_auto_start: bool,

    #[command(flatten)]
    pub temp_dir: TempDirFlagArgs,

    #[command(flatten)]
    pub from: FromFlagArgs,

    #[command(flatten)]
    pub ignore_version: IgnoreVersionFlagArgs,

    /// Suppress output about server startup
    #[arg(long)]
    pub quiet: bool,

    /// What to do when the client and server are different versions (choose-newest, stop-server, restart-client, error-client) (default: choose-newest)
    #[arg(long = "on-mismatch", value_enum, default_value_t = OnMismatchBehaviorArg::ChooseNewest)]
    pub on_mismatch: OnMismatchBehaviorArg,
}

impl ConnectFlagsNoLazyArgs {
    pub fn into_connect_params(self, lazy_mode: Option<LazyMode>) -> ConnectParams {
        if let Some(n) = self.timeout
            && n <= 0
        {
            let msg = format!("Timeout must be a positive integer. Got {n}");
            flow_common_exit::exit(FlowExitStatus::CommandlineUsageError, Some(&msg));
        }
        ConnectParams {
            retries: self.retries.unwrap_or(DEFAULT_CONNECT_RETRIES),
            timeout: self.timeout,
            no_auto_start: self.no_auto_start,
            autostop: false,
            lazy_mode,
            temp_dir: self.temp_dir.temp_dir,
            ignore_version: self.ignore_version.ignore_version,
            quiet: self.quiet,
            on_mismatch: self.on_mismatch.into(),
        }
    }
}

#[derive(Args, Clone, Debug)]
pub struct ConnectFlagsArgs {
    #[command(flatten)]
    pub lazy: LazyFlagsArgs,

    #[command(flatten)]
    pub connect: ConnectFlagsNoLazyArgs,
}

impl ConnectFlagsArgs {
    pub fn into_connect_params(self) -> ConnectParams {
        let lazy_mode = self.lazy.into_lazy_mode();
        self.connect.into_connect_params(lazy_mode)
    }
}

#[derive(Args, Clone, Copy, Debug, Default)]
pub struct JsonFlagsArgs {
    /// Output results in JSON format
    #[arg(long)]
    pub json: bool,

    /// Pretty-print JSON output
    #[arg(long)]
    pub pretty: bool,
}

impl JsonFlagsArgs {
    pub fn into_json_flags(self) -> JsonFlags {
        if self.json || self.pretty {
            flow_common_exit::set_json_mode(self.pretty);
        }
        JsonFlags {
            json: self.json,
            pretty: self.pretty,
        }
    }
}

#[derive(Args, Clone, Debug)]
pub struct ConnectAndJsonFlagsArgs {
    #[command(flatten)]
    pub connect: ConnectFlagsArgs,

    #[command(flatten)]
    pub json: JsonFlagsArgs,
}

impl ConnectAndJsonFlagsArgs {
    pub fn into_connect_and_json(self) -> (ConnectParams, bool, bool) {
        let connect_flags = self.connect.into_connect_params();
        let JsonFlags { json, pretty } = self.json.into_json_flags();
        (
            ConnectParams {
                quiet: connect_flags.quiet || json || pretty,
                ..connect_flags
            },
            json,
            pretty,
        )
    }
}

#[derive(Args, Clone, Copy, Debug, Default)]
pub struct StripRootFlagArgs {
    /// Print paths without the root
    #[arg(long = "strip-root")]
    pub strip_root: bool,
}

#[derive(Args, Clone, Copy, Debug, Default)]
pub struct WaitForRecheckFlagArgs {
    /// If the server is rechecking, wait for it to complete rather than run sooner using outdated data
    #[arg(long = "wait-for-recheck", action = ArgAction::Set, value_parser = parse_flow_bool)]
    pub wait_for_recheck: Option<bool>,
}

#[derive(Args, Clone, Copy, Debug, Default)]
pub struct WaitForFilesystemFlagArgs {
    /// Catch the file watcher up before reading. Use milliseconds, true (60000), or false/0 (off).
    /// Put the bare flag after positional arguments, or use --wait-for-filesystem=VALUE.
    #[arg(
        long = "wait-for-filesystem",
        num_args = 0..=1,
        default_missing_value = "true",
        allow_negative_numbers = true,
        value_name = "MS|true|false",
        value_parser = parse_wait_for_filesystem,
    )]
    value: Option<WaitForFilesystem>,
}

impl WaitForFilesystemFlagArgs {
    pub fn timeout(self) -> Option<Duration> {
        self.value.and_then(|value| value.0)
    }
}

#[derive(Clone, Copy, Debug)]
struct WaitForFilesystem(Option<Duration>);

#[derive(Debug, thiserror::Error)]
enum WaitForFilesystemError {
    #[error("expected a timeout in milliseconds, true, or false; got {got:?}")]
    Unparseable { got: String },
    #[error("timeout cannot be negative (0 disables the barrier)")]
    Negative,
}

fn parse_wait_for_filesystem(raw: &str) -> Result<WaitForFilesystem, WaitForFilesystemError> {
    let ms = match raw {
        "true" => 60_000,
        "false" => 0,
        other => other
            .parse::<i32>()
            .map_err(|_| WaitForFilesystemError::Unparseable {
                got: other.to_owned(),
            })?,
    };
    if ms < 0 {
        return Err(WaitForFilesystemError::Negative);
    }
    Ok(WaitForFilesystem(
        (ms > 0).then(|| Duration::from_millis(ms as u64)),
    ))
}

#[derive(Args, Clone, Debug, Default)]
pub struct VerboseFlagsArgs {
    /// Print verbose info during typecheck
    #[arg(long)]
    pub verbose: bool,

    /// Indent verbose info during typecheck (implies --verbose)
    #[arg(long = "verbose-indent")]
    pub verbose_indent: bool,

    /// Recursively print types up to specified depth (default 1, implies --verbose)
    #[arg(long = "verbose-depth")]
    pub verbose_depth: Option<String>,

    /// Print verbose info while initializing the flowlib
    #[arg(long = "verbose-flowlib")]
    pub verbose_flowlib: bool,
}

impl VerboseFlagsArgs {
    pub fn into_verbose(self) -> Option<Verbose> {
        if !self.verbose && !self.verbose_indent && self.verbose_depth.is_none() {
            None
        } else {
            let depth = match self.verbose_depth {
                Some(depth) => depth.parse::<i32>().unwrap_or(1),
                None => 1,
            };
            Some(Verbose {
                indent: if self.verbose_indent { 2 } else { 0 },
                depth: if depth >= 0 { depth as u32 } else { 1 },
                enabled_during_flowlib: self.verbose_flowlib,
                focused_files: None,
            })
        }
    }
}

#[derive(Args, Clone, Debug, Default)]
pub struct FlowconfigFlagsArgs {
    /// Specify one or more ignore patterns, comma separated
    #[arg(long)]
    pub ignore: Option<String>,

    /// Specify one or more patterns, comma separated, for files to treat as untyped
    #[arg(long)]
    pub untyped: Option<String>,

    /// Specify one or more patterns, comma separated, for files to treat as declarations
    #[arg(long)]
    pub declaration: Option<String>,

    /// Specify one or more include patterns, comma separated
    #[arg(long)]
    pub include: Option<String>,

    /// Specify one or more lib files/directories, comma separated
    #[arg(long)]
    pub lib: Option<String>,

    /// Specify one or more lint rules, comma separated
    #[arg(long)]
    pub lints: Option<String>,
}

impl FlowconfigFlagsArgs {
    pub fn into_flowconfig_flags(self) -> FlowconfigFlags {
        FlowconfigFlags {
            ignores: list_of_string_arg(self.ignore),
            includes: list_of_string_arg(self.include),
            libs: list_of_string_arg(self.lib),
            raw_lint_severities: list_of_string_arg(self.lints),
            untyped: list_of_string_arg(self.untyped),
            declarations: list_of_string_arg(self.declaration),
        }
    }
}

#[derive(Args, Clone, Copy, Debug, Default)]
pub struct WarningFlagsArgs {
    /// Include warnings in the error output (warnings are excluded by default)
    #[arg(long = "include-warnings")]
    pub include_warnings: bool,

    /// Warnings above this number will cause a nonzero exit code (implies --include-warnings)
    #[arg(long = "max-warnings")]
    pub max_warnings: Option<i32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum BuiltinLibArg {
    #[value(name = "default")]
    Default,
    #[value(name = "core-only")]
    CoreOnly,
    #[value(name = "experimental.core-only-no-react", hide = true)]
    CoreOnlyNoReact,
    #[value(name = "prelude")]
    Prelude,
    #[value(name = "experimental.tslib")]
    ExperimentalTslib,
}

impl BuiltinLibArg {
    pub fn as_str(self) -> &'static str {
        match self {
            BuiltinLibArg::Default => "default",
            BuiltinLibArg::CoreOnly => "core-only",
            BuiltinLibArg::CoreOnlyNoReact => "experimental.core-only-no-react",
            BuiltinLibArg::Prelude => "prelude",
            BuiltinLibArg::ExperimentalTslib => "experimental.tslib",
        }
    }
}

#[derive(Args, Clone, Debug)]
pub struct OptionsFlagsArgs {
    /// Print debug info during typecheck
    #[arg(
        long,
        env = "FLOW_DEBUG",
        action = ArgAction::SetTrue,
        value_parser = parse_env_truthy
    )]
    pub debug: bool,

    /// Output profiling information
    #[arg(
        long,
        env = "FLOW_PROFILE",
        action = ArgAction::SetTrue,
        value_parser = parse_env_truthy
    )]
    pub profile: bool,

    /// Typecheck all files, not just @flow
    #[arg(long)]
    pub all: bool,

    /// If true, always wait for rechecks to finish before serving commands (default: false)
    #[arg(
        long = "wait-for-recheck",
        action = ArgAction::Set,
        num_args = 0..=1,
        default_missing_value = "true",
        value_parser = parse_flow_bool,
    )]
    pub wait_for_recheck: Option<bool>,

    /// Select the embedded library definitions
    #[arg(long = "builtin-lib", value_enum, env = "FLOW_BUILTIN_LIB")]
    pub builtin_lib: Option<BuiltinLibArg>,

    /// Treat any class member name with a leading underscore as private
    #[arg(long = "munge-underscore-members")]
    pub munge_underscore_members: bool,

    /// Maximum number of workers to create (capped by number of cores)
    #[arg(long = "max-workers", env = "FLOW_MAX_WORKERS")]
    pub max_workers: Option<i32>,

    #[command(flatten)]
    pub warnings: WarningFlagsArgs,

    #[command(flatten)]
    pub flowconfig: FlowconfigFlagsArgs,

    #[command(flatten)]
    pub verbose: VerboseFlagsArgs,

    /// Specify the interval in seconds to log slow to check files. (default: 5 seconds)
    #[arg(long = "log-slow-files-interval")]
    pub log_slow_files_interval: Option<i32>,

    /// Specify the threshold in seconds to log slow to check component. (default to not logging anything)
    #[arg(long = "log-slow-components-threshold")]
    pub log_slow_components_threshold: Option<i32>,

    /// Specify the threshold in seconds to log slow to check expressions. (default to not logging anything)
    #[arg(long = "log-slow-expressions-threshold")]
    pub log_slow_expressions_threshold: Option<i32>,

    #[command(flatten)]
    pub strip_root: StripRootFlagArgs,

    #[command(flatten)]
    pub temp_dir: TempDirFlagArgs,

    /// True if enable the VPN-Less mode to query and download saved state
    #[arg(
        long = "vpn-less",
        action = ArgAction::Set,
        num_args = 0..=1,
        default_missing_value = "true",
        value_parser = parse_flow_bool,
    )]
    pub vpn_less: Option<bool>,

    /// Suppress output about server startup
    #[arg(long)]
    pub quiet: bool,

    /// The maximum time in seconds to attempt to typecheck a file or cycle of files. 0 means no timeout (default: 100)
    #[arg(
        long = "merge-timeout",
        env = "FLOW_MERGE_TIMEOUT",
        value_parser = parse_non_negative_i32
    )]
    pub merge_timeout: Option<i32>,

    /// Ignore any `suppress_comment` lines in .flowconfig
    #[arg(long = "include-suppressed")]
    pub include_suppressions: bool,

    #[arg(
        long = "estimate-recheck-time",
        hide = true,
        action = ArgAction::Set,
        num_args = 0..=1,
        default_missing_value = "true",
        value_parser = parse_flow_bool,
        env = "FLOW_ESTIMATE_RECHECK_TIME",
    )]
    pub estimate_recheck_time: Option<bool>,

    #[arg(long, hide = true)]
    pub distributed: bool,

    /// Disable auto-imports (always disabled for foreground commands like full-check/focus-check)
    #[arg(long = "no-autoimports")]
    pub no_autoimports: bool,
}

impl OptionsFlagsArgs {
    pub fn into_options_flags(self) -> OptionsFlags {
        OptionsFlags {
            all: self.all,
            debug: self.debug,
            flowconfig_flags: self.flowconfig.into_flowconfig_flags(),
            include_warnings: self.warnings.include_warnings,
            max_warnings: self.warnings.max_warnings,
            max_workers: self.max_workers,
            merge_timeout: self.merge_timeout,
            munge_underscore_members: self.munge_underscore_members,
            builtin_lib: self.builtin_lib.map(|b| b.as_str().to_owned()),
            profile: self.profile,
            quiet: self.quiet,
            slow_to_check_logging: SlowToCheckLogging {
                slow_files_logging_internal: self.log_slow_files_interval.map(|x| x as f64),
                slow_components_logging_threshold: self
                    .log_slow_components_threshold
                    .map(|x| x as f64),
                slow_expressions_logging_threshold: self
                    .log_slow_expressions_threshold
                    .map(|x| x as f64),
            },
            strip_root: self.strip_root.strip_root,
            temp_dir: self.temp_dir.temp_dir,
            verbose: self.verbose.into_verbose(),
            wait_for_recheck: self.wait_for_recheck,
            vpn_less: self.vpn_less,
            include_suppressions: self.include_suppressions,
            estimate_recheck_time: self.estimate_recheck_time,
            distributed: self.distributed,
            no_autoimports: self.no_autoimports,
            coverage: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum SavedStateFetcherArg {
    #[value(name = "none")]
    None,
    #[value(name = "local")]
    Local,
    #[value(name = "scm")]
    Scm,
    #[value(name = "fb")]
    Fb,
}

impl From<SavedStateFetcherArg> for SavedStateFetcher {
    fn from(value: SavedStateFetcherArg) -> Self {
        match value {
            SavedStateFetcherArg::None => SavedStateFetcher::DummyFetcher,
            SavedStateFetcherArg::Local => SavedStateFetcher::LocalFetcher,
            SavedStateFetcherArg::Scm => SavedStateFetcher::ScmFetcher,
            SavedStateFetcherArg::Fb => SavedStateFetcher::FbFetcher,
        }
    }
}

#[derive(Args, Clone, Copy, Debug, Default)]
pub struct SavedStateFlagsArgs {
    /// Which saved state fetcher Flow should use (none, local) (default: none)
    #[arg(long = "saved-state-fetcher", value_enum)]
    pub saved_state_fetcher: Option<SavedStateFetcherArg>,

    /// Force a lazy server to recheck the changes since the saved state was generated
    #[arg(long = "saved-state-force-recheck")]
    pub saved_state_force_recheck: bool,

    /// If saved state fails to load, exit (normally fallback is to initialize from scratch)
    #[arg(long = "saved-state-no-fallback")]
    pub saved_state_no_fallback: bool,

    #[arg(
        long = "saved-state-skip-version-check-DO_NOT_USE_OR_YOU_WILL_BE_FIRED",
        hide = true,
        env = "FLOW_SAVED_STATE_SKIP_VERSION_CHECK_DO_NOT_USE_OR_YOU_WILL_BE_FIRED",
        action = ArgAction::SetTrue,
        value_parser = parse_env_truthy
    )]
    pub saved_state_skip_version_check: bool,

    /// Verifies that the saved state matches what is on disk (for debugging only)
    #[arg(long = "saved-state-verify")]
    pub saved_state_verify: bool,
}

impl SavedStateFlagsArgs {
    pub fn into_saved_state_flags(self) -> SavedStateFlags {
        SavedStateFlags {
            saved_state_fetcher: self.saved_state_fetcher.map(Into::into),
            saved_state_force_recheck: self.saved_state_force_recheck,
            saved_state_no_fallback: self.saved_state_no_fallback,
            saved_state_skip_version_check: self.saved_state_skip_version_check,
            saved_state_verify: self.saved_state_verify,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum LogLevelArg {
    #[value(name = "off")]
    Off,
    #[value(name = "fatal")]
    Fatal,
    #[value(name = "error")]
    Error,
    #[value(name = "warn")]
    Warn,
    #[value(name = "info")]
    Info,
    #[value(name = "debug")]
    Debug,
}

impl From<LogLevelArg> for LogLevel {
    fn from(value: LogLevelArg) -> Self {
        match value {
            LogLevelArg::Off => LogLevel::Off,
            LogLevelArg::Fatal => LogLevel::Fatal,
            LogLevelArg::Error => LogLevel::Error,
            LogLevelArg::Warn => LogLevel::Warn,
            LogLevelArg::Info => LogLevel::Info,
            LogLevelArg::Debug => LogLevel::Debug,
        }
    }
}

#[derive(Args, Clone, Debug)]
pub struct CodemodFlagsArgs {
    #[command(flatten)]
    pub options: OptionsFlagsArgs,

    #[command(flatten)]
    pub saved_state: SavedStateFlagsArgs,

    #[command(flatten)]
    pub from: FromFlagArgs,

    #[command(flatten)]
    pub ignore_version: IgnoreVersionFlagArgs,

    /// Edit files in place
    #[arg(long)]
    pub write: bool,

    /// Run this codemod repeatedly until no more files change
    #[arg(long)]
    pub repeat: bool,

    /// Verbosity of logging (off|fatal|error|warn|info|debug)
    #[arg(long = "log-level", value_enum, env = "FLOW_LOG_LEVEL")]
    pub log_level: Option<LogLevelArg>,

    #[command(flatten)]
    pub root: RootFlagArgs,

    /// File containing a list of paths to transform. Incompatible with stdin and FILE...
    #[arg(long = "input-file")]
    pub input_file: Option<String>,

    #[command(flatten)]
    pub base: BaseFlagsArgs,

    #[arg(value_name = "FILE")]
    pub files: Vec<String>,
}

impl CodemodFlagsArgs {
    pub fn into_codemod_params(self) -> CodemodParams {
        if !self.write && self.repeat {
            let msg = "Error: cannot run codemod with --repeat flag unless --write is also passed";
            flow_common_exit::exit(FlowExitStatus::CommandlineUsageError, Some(msg));
        }
        let anon = if self.files.is_empty() {
            None
        } else {
            Some(self.files)
        };
        CodemodParams {
            options_flags: self.options.into_options_flags(),
            saved_state_options_flags: self.saved_state.into_saved_state_flags(),
            ignore_version: self.ignore_version.ignore_version,
            write: self.write,
            repeat: self.repeat,
            log_level: self.log_level.map(Into::into),
            root: self.root.root,
            input_file: self.input_file,
            base_flag: self.base.into_base_flags(),
            anon,
        }
    }
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;
    use clap::Parser;
    use clap::Subcommand;
    use clap::error::ErrorKind;

    use super::*;

    fn parse_for_test<T: Parser>(argv: &[&str]) -> Result<T, clap::Error> {
        let cmd = prepare_clap_command(T::command()).no_binary_name(true);
        cmd.clone().debug_assert();
        let matches = cmd.try_get_matches_from(argv)?;
        T::from_arg_matches(&matches)
    }

    #[derive(Parser, Debug)]
    struct FilesystemArgs {
        #[command(flatten)]
        filesystem: WaitForFilesystemFlagArgs,

        #[arg(value_name = "FILE")]
        file: Option<String>,
    }

    #[test]
    fn filesystem_barrier_args() {
        let cases: &[(&[&str], Option<u64>)] = &[
            (&[], None),
            (&["input.js", "--wait-for-filesystem"], Some(60_000)),
            (&["--wait-for-filesystem", "true"], Some(60_000)),
            (&["--wait-for-filesystem=false", "input.js"], None),
            (&["--wait-for-filesystem", "0"], None),
            (&["--wait-for-filesystem=1"], Some(1)),
            (&["--wait-for-filesystem=2147483647"], Some(2_147_483_647)),
        ];
        for (argv, ms) in cases {
            let args = parse_for_test::<FilesystemArgs>(argv).expect("valid barrier arguments");
            assert_eq!(
                args.filesystem.timeout(),
                ms.map(Duration::from_millis),
                "{argv:?}"
            );
            if argv.contains(&"input.js") {
                assert_eq!(args.file.as_deref(), Some("input.js"));
            }
        }
        for value in ["-1", "2147483648", "input.js", ""] {
            let arg = format!("--wait-for-filesystem={value}");
            let err = parse_for_test::<FilesystemArgs>(&[&arg]).expect_err("invalid barrier value");
            assert_eq!(err.kind(), ErrorKind::ValueValidation, "{arg}");
        }
    }

    #[derive(Parser, Debug)]
    #[command(name = "sample", about = "Sample command")]
    struct SampleArgs {
        #[arg(long, env = "FLOW_MAX_WORKERS")]
        max_workers: Option<i32>,

        #[arg(long, env = "FLOW_PROFILE")]
        profile: bool,

        #[arg(short = 'j', long = "json-command", visible_alias = "jsonCmd")]
        json_command: bool,

        #[arg(long)]
        from: Option<String>,

        #[arg(long = "no-cgroup")]
        no_cgroup: bool,

        #[arg(value_name = "FILE")]
        files: Vec<String>,
    }

    #[derive(Parser, Debug)]
    #[command(name = "parent")]
    struct ParentArgs {
        #[arg(long)]
        from: Option<String>,

        #[command(subcommand)]
        sub: ChildSub,
    }

    #[derive(Subcommand, Debug)]
    enum ChildSub {
        WithFrom {
            #[arg(long)]
            from: Option<String>,
            #[arg(long, env = "FLOW_TEMP_DIR")]
            temp_dir: Option<String>,
        },
        WithoutFrom,
    }

    #[test]
    fn duplicate_flags_override_last_wins_and_positionals_append() {
        let parsed = parse_for_test::<SampleArgs>(&[
            "--max-workers",
            "2",
            "--max-workers",
            "8",
            "--profile",
            "--profile",
            "first.js",
            "-j",
            "second.js",
        ])
        .expect("duplicate flags should override last-wins");
        assert_eq!(parsed.max_workers, Some(8));
        assert!(parsed.profile);
        assert!(parsed.json_command);
        assert_eq!(parsed.files, vec!["first.js", "second.js"]);
    }

    #[test]
    fn feature_probe_help_semantics() {
        let help_err = parse_for_test::<SampleArgs>(&["--max-workers", "4", "--help"])
            .expect_err("--help should return DisplayHelp");
        assert_eq!(help_err.kind(), ErrorKind::DisplayHelp);

        let unknown_before_help = parse_for_test::<SampleArgs>(&["--does-not-exist", "--help"])
            .expect_err("unknown flag before --help should error");
        assert_eq!(unknown_before_help.kind(), ErrorKind::UnknownArgument);
    }

    #[test]
    fn empty_env_vars_are_cleared_recursively_for_flowd_compat() {
        // `facebook/flowd` exports FLOW_MAX_WORKERS="", FLOW_TEMP_DIR="", etc.
        let cleared = ignore_empty_env_vars_with(SampleArgs::command(), &|name| {
            name.to_str() == Some("FLOW_MAX_WORKERS")
        });
        let max_workers = cleared
            .get_arguments()
            .find(|a| a.get_long() == Some("max-workers"))
            .expect("expected --max-workers");
        assert!(max_workers.get_env().is_none());
        let profile = cleared
            .get_arguments()
            .find(|a| a.get_long() == Some("profile"))
            .expect("expected --profile");
        assert_eq!(
            profile.get_env().and_then(|s| s.to_str()),
            Some("FLOW_PROFILE")
        );

        let parent = ignore_empty_env_vars_with(ParentArgs::command(), &|name| {
            name.to_str() == Some("FLOW_TEMP_DIR")
        });
        let child = parent
            .find_subcommand("with-from")
            .expect("expected with-from subcommand");
        let temp_dir = child
            .get_arguments()
            .find(|a| a.get_long() == Some("temp-dir"))
            .expect("expected --temp-dir");
        assert!(temp_dir.get_env().is_none());
    }

    #[test]
    fn completion_flags_reports_long_short_aliases_help_and_value_taking() {
        let cmd = ClapCommand::new::<SampleArgs>(Visibility::Internal, |_| {});
        let flags = cmd.completion_flags();
        assert_eq!(flags.get("--help"), Some(&false));
        assert_eq!(flags.get("-h"), Some(&false));
        assert_eq!(flags.get("--max-workers"), Some(&true));
        assert_eq!(flags.get("--profile"), Some(&false));
        assert_eq!(flags.get("-j"), Some(&false));
        assert_eq!(flags.get("--json-command"), Some(&false));
        assert_eq!(flags.get("--jsonCmd"), Some(&false));
    }

    #[test]
    fn parse_env_truthy_accepts_numeric_and_boolean_values() {
        assert_eq!(parse_env_truthy("1"), Ok(true));
        assert_eq!(parse_env_truthy("true"), Ok(true));
        assert_eq!(parse_env_truthy("yes"), Ok(true));
        assert_eq!(parse_env_truthy("0"), Ok(false));
        assert_eq!(parse_env_truthy("false"), Ok(false));
        assert_eq!(parse_env_truthy("FALSE"), Ok(false));
        assert_eq!(parse_env_truthy(""), Ok(false));
    }

    #[test]
    fn detect_json_error_mode_ignores_json_version_flag() {
        let args = |xs: &[&str]| xs.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();
        assert_eq!(
            detect_json_error_mode(&args(&["--json", "--pants"])),
            Some(false)
        );
        assert_eq!(
            detect_json_error_mode(&args(&["--pretty", "--pants"])),
            Some(true)
        );
        assert_eq!(
            detect_json_error_mode(&args(&["--json", "--pretty", "--pants"])),
            Some(true)
        );
        assert_eq!(
            detect_json_error_mode(&args(&["--json-version", "3"])),
            None
        );
        assert_eq!(detect_json_error_mode(&args(&["--json-version=3"])), None);
    }

    #[test]
    fn match_chain_extracts_from_and_no_cgroup() {
        let cmd = prepare_clap_command(ParentArgs::command()).no_binary_name(true);
        let parent_only = cmd
            .clone()
            .try_get_matches_from(["--from", "parent-caller", "with-from"])
            .expect("should parse parent --from");
        assert_eq!(
            extract_from_in_match_chain(&cmd, &parent_only),
            Some(Some("parent-caller".to_string()))
        );

        let child_override = cmd
            .clone()
            .try_get_matches_from([
                "--from",
                "parent-caller",
                "with-from",
                "--from",
                "child-caller",
            ])
            .expect("should parse child --from override");
        assert_eq!(
            extract_from_in_match_chain(&cmd, &child_override),
            Some(Some("child-caller".to_string()))
        );

        let unset = cmd
            .clone()
            .try_get_matches_from(["without-from"])
            .expect("should parse without --from value");
        assert_eq!(extract_from_in_match_chain(&cmd, &unset), Some(None));

        let sample_cmd = prepare_clap_command(SampleArgs::command()).no_binary_name(true);
        let no_cg = sample_cmd
            .clone()
            .try_get_matches_from(["--no-cgroup"])
            .expect("should parse --no-cgroup");
        assert_eq!(
            extract_no_cgroup_in_match_chain(&sample_cmd, &no_cg),
            Some(true)
        );
        let default_cg = sample_cmd
            .clone()
            .try_get_matches_from::<_, &str>([])
            .expect("should parse default");
        assert_eq!(
            extract_no_cgroup_in_match_chain(&sample_cmd, &default_cg),
            Some(false)
        );
    }
}
