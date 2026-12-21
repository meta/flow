/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::io;
use std::path::PathBuf;

use clap::Args;
use clap::Parser;
use clap::Subcommand;
use clap::ValueEnum;
use flow_command_utils::cli::ClapCommand;
use flow_command_utils::cli::Visibility;
use flow_command_utils::cli::parse_non_negative_i32;
use flow_dev_tools::ErrorCheckCommand;
use flow_dev_tools::check_type_only_changes;
use flow_dev_tools::runtests;
use flow_dev_tools::update_suppressions::Only;

#[derive(Parser, Debug)]
#[command(name = "dev-tools", about = "Runs Flow developer tools")]
struct CliArgs {
    #[command(subcommand)]
    subcommand: DevToolsSubcommand,
}

#[derive(Subcommand, Debug)]
enum DevToolsSubcommand {
    /// Adds flow comments
    #[command(
        name = "add-comments",
        after_help = "Queries Flow for the errors for ROOT. The errors automatically have a comment added on the line before them."
    )]
    AddComments(AddCommentsArgs),

    /// Checks that changes to JavaScript files only change types
    #[command(
        name = "check-type-only-changes",
        after_help = "\
Compiles both sides of every changed JavaScript file to runnable JavaScript, erasing types and
lowering Flow runtime syntax as Babel would, and compares the results with locations and comments
stripped. Exits with code 1 if the runtime code of any file changed or failed to compile.

By default, the working copy is compared against the current commit.

Examples (Mercurial revisions; use HEAD and origin/main with Git):
  Uncommitted changes:
    flow dev-tools check-type-only-changes
  The current commit:
    flow dev-tools check-type-only-changes --rev .
  The stack and uncommitted changes since master:
    flow dev-tools check-type-only-changes --mergebase-with master
  Between two revisions:
    flow dev-tools check-type-only-changes --base REV1 --rev REV2"
    )]
    CheckTypeOnlyChanges(CheckTypeOnlyChangesArgs),

    /// Runs Flow's check tests (tests/ directory)
    #[command(
        name = "runtests",
        after_help = "Runs Flow's bash-style tests from the tests/ directory using the cross-platform Rust runner."
    )]
    Runtests(RuntestsArgs),

    /// Adds and removes suppression comments
    #[command(
        name = "update-suppressions",
        after_help = "Removes unnecessary, and adds necessary, error suppression comments for ROOT."
    )]
    UpdateSuppressions(UpdateSuppressionsArgs),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum)]
enum ErrorCheckCommandArg {
    #[value(name = "check")]
    Check,
    #[value(name = "full-check")]
    FullCheck,
    #[default]
    #[value(name = "status")]
    Status,
}

impl From<ErrorCheckCommandArg> for ErrorCheckCommand {
    fn from(value: ErrorCheckCommandArg) -> Self {
        match value {
            ErrorCheckCommandArg::Check => ErrorCheckCommand::Check,
            ErrorCheckCommandArg::FullCheck => ErrorCheckCommand::FullCheck,
            ErrorCheckCommandArg::Status => ErrorCheckCommand::Status,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
enum OnlyArg {
    #[value(name = "add")]
    Add,
    #[value(name = "remove")]
    Remove,
}

impl From<OnlyArg> for Only {
    fn from(value: OnlyArg) -> Self {
        match value {
            OnlyArg::Add => Only::Add,
            OnlyArg::Remove => Only::Remove,
        }
    }
}

#[derive(Args, Debug)]
struct DevToolsCommonArgs {
    /// Set the name of the flow configuration file. (default: .flowconfig)
    #[arg(
        long = "flowconfig-name",
        visible_alias = "flowconfigName",
        default_value = ".flowconfig",
        env = "FLOW_CONFIG_NAME"
    )]
    flowconfig_name: String,

    /// The flow command to check flow errors (check|full-check|status)
    #[arg(short = 'c', long, value_enum, default_value_t = ErrorCheckCommandArg::Status)]
    check: ErrorCheckCommandArg,
}

#[derive(Args, Debug)]
struct AddCommentsArgs {
    #[command(flatten)]
    common: DevToolsCommonArgs,

    /// Path to the flow binary
    #[arg(long)]
    bin: Option<String>,

    /// Comment to add before the selected errors
    #[arg(long)]
    comment: Option<String>,

    /// DEPRECATED
    #[arg(long)]
    _all: bool,

    /// Only add comments for a specific code
    #[arg(long)]
    code: Option<String>,

    #[arg(value_name = "ROOT")]
    root: String,
}

#[derive(Args, Debug)]
struct CheckTypeOnlyChangesArgs {
    /// Revision to compare against (default: the parent of the checked revision, or the current commit for the working copy)
    #[arg(long)]
    base: Option<String>,

    /// Compare against the merge base of the checked revision and this revision
    #[arg(long = "mergebase-with")]
    mergebase_with: Option<String>,

    /// Revision to check (default: the working copy)
    #[arg(long)]
    rev: Option<String>,

    /// Print a diff of the compiled runtime code of each file whose runtime code changed
    #[arg(long = "show-diff")]
    show_diff: bool,
}

#[derive(Args, Debug)]
struct UpdateSuppressionsArgs {
    #[command(flatten)]
    common: DevToolsCommonArgs,

    /// Also remove comments from files that end in -flowtest.js or are in a __flowtests__ directory
    #[arg(long = "include-flowtest")]
    include_flowtest: bool,

    /// Comma-delimited list of site names for each ROOT
    #[arg(long)]
    sites: Option<String>,

    /// Comment to include with the suppression. Automatically prepends $FlowFixMe
    #[arg(long)]
    comment: Option<String>,

    /// Use --only add to only add comments and --only remove to only remove comments
    #[arg(long, value_enum)]
    only: Option<OnlyArg>,

    #[arg(value_name = "ROOT", required = true)]
    roots: Vec<String>,
}

#[derive(Args, Debug)]
struct RuntestsArgs {
    /// Path to tests directory
    #[arg(long = "tests-dir")]
    tests_dir: Option<String>,

    /// Flow root containing tests/
    #[arg(short = 'd')]
    dir: Option<String>,

    /// Regular expression to filter test names
    #[arg(short = 'f', long)]
    filter: Option<String>,

    /// Run a specific test
    #[arg(short = 't', long)]
    test: Option<String>,

    /// Run a specific test (Buck/TPX compatibility)
    #[arg(long = "run-test")]
    run_test: Option<String>,

    /// Number of tests to run in parallel
    #[arg(short = 'p', long, value_parser = parse_non_negative_i32)]
    parallelism: Option<i32>,

    /// Only run full-check tests
    #[arg(short = 'c', long = "check-only")]
    check_only: bool,

    /// Test using saved state
    #[arg(short = 's', long = "saved-state")]
    saved_state: bool,

    /// Re-record failing tests to update expected output
    #[arg(short = 'r', long)]
    record: bool,

    /// Quiet output (hides status, just prints results)
    #[arg(short = 'q', long)]
    quiet: bool,

    /// Verbose output (shows skipped tests)
    #[arg(short = 'v', long)]
    verbose: bool,

    /// Output results as a JSON map
    #[arg(short = 'j', long)]
    json: bool,

    /// List tests that will be run
    #[arg(short = 'l', long)]
    list: bool,

    /// List tests that will be run (Buck/TPX compatibility)
    #[arg(long = "list-tests")]
    list_tests: bool,

    #[arg(value_name = "TEST_FILTER")]
    test_filter: Option<String>,
}

fn get_bin(bin: Option<String>) -> String {
    bin.map(|bin| flow_command_utils::expand_path(&bin))
        .unwrap_or_else(|| {
            std::env::current_exe()
                .map(|path| path.to_string_lossy().to_string())
                .unwrap_or_else(|_| "flow".to_string())
        })
}

fn run(args: CliArgs) {
    match args.subcommand {
        DevToolsSubcommand::AddComments(sub_args) => run_or_exit(run_add_comments(sub_args)),
        DevToolsSubcommand::CheckTypeOnlyChanges(sub_args) => run_check_type_only_changes(sub_args),
        DevToolsSubcommand::Runtests(sub_args) => run_runtests(sub_args),
        DevToolsSubcommand::UpdateSuppressions(sub_args) => {
            run_or_exit(run_update_suppressions(sub_args))
        }
    }
}

pub(crate) fn command() -> ClapCommand {
    ClapCommand::new(Visibility::Public, run)
}

fn run_runtests(args: RuntestsArgs) {
    let args = runtests::Args {
        current_version: flow_common::flow_version::version().to_owned(),
        tests_dir: args.tests_dir,
        dir: args.dir,
        filter: args.filter,
        test: args.test,
        run_test: args.run_test,
        positional_filter: args.test_filter,
        parallelism: args.parallelism,
        check_only: args.check_only,
        saved_state: args.saved_state,
        record: args.record,
        quiet: args.quiet,
        verbose: args.verbose,
        json_output: args.json,
        list: args.list,
        list_tests: args.list_tests,
    };
    match runtests::run(args) {
        Ok(true) => {}
        Ok(false) => std::process::exit(1),
        Err(err) => flow_common_exit_status::exit_with_msg(
            flow_common_exit_status::FlowExitStatus::UnknownError,
            &format!("runtests failed: {err}"),
        ),
    }
}

fn run_check_type_only_changes(args: CheckTypeOnlyChangesArgs) {
    let base = match (args.base, args.mergebase_with) {
        (None, None) => check_type_only_changes::Base::Parent,
        (Some(base), None) => check_type_only_changes::Base::Revision(base),
        (None, Some(other)) => check_type_only_changes::Base::MergeBaseWith(other),
        (Some(_), Some(_)) => flow_common_exit_status::exit_with_msg(
            flow_common_exit_status::FlowExitStatus::CommandlineUsageError,
            "--base and --mergebase-with cannot be used together",
        ),
    };
    let result = std::env::current_dir().and_then(|dir| {
        check_type_only_changes::run(check_type_only_changes::Args {
            dir,
            base,
            rev: args.rev,
            show_diff: args.show_diff,
        })
    });
    match result {
        Ok(true) => {}
        Ok(false) => std::process::exit(1),
        Err(err) => flow_common_exit_status::exit_with_msg(
            flow_common_exit_status::FlowExitStatus::UnknownError,
            &format!("check-type-only-changes failed: {err}"),
        ),
    }
}

fn run_or_exit(result: io::Result<()>) {
    if let Err(err) = result {
        let msg = format!("dev-tools failed: {}", err);
        flow_common_exit_status::exit_with_msg(
            flow_common_exit_status::FlowExitStatus::UnknownError,
            &msg,
        );
    }
}

fn run_add_comments(args: AddCommentsArgs) -> io::Result<()> {
    flow_dev_tools::comment::add_comments::runner(flow_dev_tools::comment::add_comments::Args {
        bin: get_bin(args.bin),
        flowconfig_name: args.common.flowconfig_name,
        comment: args.comment,
        error_code: args.code,
        error_check_command: args.common.check.into(),
        root: PathBuf::from(flow_command_utils::expand_path(&args.root)),
    })
}

fn run_update_suppressions(args: UpdateSuppressionsArgs) -> io::Result<()> {
    let flowconfig_name = args.common.flowconfig_name;
    let error_check_command: ErrorCheckCommand = args.common.check.into();
    let roots = args
        .roots
        .into_iter()
        .map(|root| PathBuf::from(flow_command_utils::expand_path(&root)))
        .collect();
    flow_dev_tools::update_suppressions::runner(flow_dev_tools::update_suppressions::Args {
        comment: args.comment.unwrap_or_default(),
        roots,
        root_names: args
            .sites
            .unwrap_or_default()
            .split(',')
            .map(|site| site.trim().to_string())
            .collect(),
        include_flowtest: args.include_flowtest,
        only: args.only.map(Into::into),
        load_root: move |root: &std::path::Path| {
            let root = flow_command_utils::guess_root(&flowconfig_name, root.to_str());
            let files = crate::ls_command::get_all_flow_files(&flowconfig_name, &root);
            let result = match error_check_command {
                ErrorCheckCommand::Status => {
                    crate::status_command::status_json(&flowconfig_name, &root)?
                }
                ErrorCheckCommand::Check | ErrorCheckCommand::FullCheck => {
                    crate::foreground_check_commands::full_check_json(&flowconfig_name, &root)
                }
            };
            Ok((files, result))
        },
    })
}
