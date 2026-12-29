/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::ffi::OsString;
use std::path::Path;
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::OnceLock;

use clap::Arg;
use clap::ArgAction;
use clap::ArgMatches;
use clap::Command;
use clap::builder::OsStringValueParser;
use clap::builder::TypedValueParser as _;
use flow_oxc_config::NoIgnoreKinds;
use flow_oxc_linter::AllowWarnDeny;
use flow_oxc_linter::FixKind;
use flow_oxc_linter::LintPlugins;
use flow_oxc_linter::OxlintOptions;

use super::MiscOptions;
use super::VERSION;
use super::ignore::IgnoreOptions;
use super::validate_path;
use crate::output_formatter::OutputFormat;

#[derive(Debug, Clone)]
pub struct LintCommand {
    pub basic_options: BasicOptions,
    pub filter: Vec<(AllowWarnDeny, String)>,
    pub enable_plugins: EnablePlugins,
    pub fix_options: FixOptions,
    pub ignore_options: IgnoreOptions,
    pub warning_options: WarningOptions,
    pub output_options: OutputOptions,
    pub list_rules: bool,
    pub misc_options: MiscOptions,
    pub disable_nested_config: bool,
    pub type_aware: bool,
    pub type_check: bool,
    pub type_check_only: bool,
    pub inline_config_options: InlineConfigOptions,
    pub suppression_options: SuppressionOptions,
    pub paths: Vec<PathBuf>,
}

#[derive(Debug, Default, Clone)]
pub struct SuppressionOptions {
    pub suppress_all: bool,
    pub prune_suppressions: bool,
}

impl LintCommand {
    pub fn config_options(&self) -> OxlintOptions {
        let mut options = OxlintOptions::default();
        options.type_aware = (self.type_check_only || self.type_aware).then_some(true);
        options.type_check = (self.type_check_only || self.type_check).then_some(true);
        options.deny_warnings = self.warning_options.deny_warnings.then_some(true);
        options.max_warnings = self.warning_options.max_warnings;
        options.report_unused_disable_directives = if self.type_check_only {
            Some(AllowWarnDeny::Allow)
        } else {
            match self.inline_config_options.report_unused_directives {
                ReportUnusedDirectives::WithoutSeverity(true) => Some(AllowWarnDeny::Warn),
                ReportUnusedDirectives::WithoutSeverity(false) => None,
                ReportUnusedDirectives::WithSeverity(severity) => severity,
            }
        };
        options
    }

    pub fn handle_threads(&self) {
        Self::init_rayon_thread_pool(self.misc_options.threads);
    }

    #[expect(clippy::print_stderr)]
    fn init_rayon_thread_pool(threads: Option<usize>) {
        static RAYON_INIT: OnceLock<()> = OnceLock::new();

        let thread_count = if let Some(thread_count) = threads
            && thread_count > 0
        {
            thread_count
        } else if let Ok(thread_count) = std::thread::available_parallelism() {
            thread_count.get()
        } else {
            eprintln!(
                "Unable to determine available thread count. Defaulting to 1.\nConsider specifying the number of threads explicitly with `--threads` option."
            );
            1
        };

        RAYON_INIT.get_or_init(|| {
            if let Err(err) = rayon::ThreadPoolBuilder::new()
                .num_threads(thread_count)
                .build_global()
            {
                tracing::debug!("rayon global thread pool already initialized: {err}");
            }
        });
    }
}

/// Basic Configuration
#[derive(Debug, Default, Clone)]
pub struct BasicOptions {
    pub config: Option<PathBuf>,
    pub tsconfig: Option<PathBuf>,
    pub init: bool,
}

/// Fix Problems
#[derive(Debug, Default, Clone)]
pub struct FixOptions {
    pub fix: bool,
    pub fix_suggestions: bool,
    pub fix_dangerously: bool,
}

impl FixOptions {
    pub fn fix_kind(&self) -> FixKind {
        let mut kind = FixKind::None;

        if self.fix {
            kind.set(FixKind::SafeFix, true);
        }

        if self.fix_suggestions {
            kind.set(FixKind::Suggestion, true);
        }

        if self.fix_dangerously {
            kind.set(FixKind::DangerousFixOrSuggestion, true);
        }

        kind
    }

    pub fn is_enabled(&self) -> bool {
        self.fix || self.fix_suggestions || self.fix_dangerously
    }
}

/// Handle Warnings
#[derive(Debug, Default, Clone)]
pub struct WarningOptions {
    pub quiet: bool,
    pub deny_warnings: bool,
    pub max_warnings: Option<usize>,
}

/// Output
#[derive(Debug, Clone)]
pub struct OutputOptions {
    pub format: OutputFormat,
    pub debug: DebugOptions,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DebugOption {
    /// Print the list of files that will be linted
    Files,

    /// Enable per-rule timing information
    Timings,
}

impl DebugOption {
    const FILES_NAME: &str = "files";
    const TIMINGS_NAME: &str = "timings";
}

impl FromStr for DebugOption {
    type Err = String;

    fn from_str(option: &str) -> Result<Self, Self::Err> {
        match option {
            Self::FILES_NAME => Ok(Self::Files),
            Self::TIMINGS_NAME => Ok(Self::Timings),
            _ => Err(format!("'{option}' is not a known debug option")),
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct DebugOptions {
    options: Vec<DebugOption>,
}

impl DebugOptions {
    pub fn contains(&self, option: DebugOption) -> bool {
        self.options.contains(&option)
    }
}

impl FromStr for DebugOptions {
    type Err = String;

    fn from_str(options: &str) -> Result<Self, Self::Err> {
        let options = options
            .split(',')
            .filter(|option| !option.is_empty())
            .map(DebugOption::from_str)
            .collect::<Result<Vec<_>, _>>()?;

        if options.contains(&DebugOption::Files)
            && options.iter().any(|option| *option != DebugOption::Files)
        {
            return Err("debug option 'files' cannot be combined with other debug options".into());
        }

        Ok(Self { options })
    }
}

fn default_output_format() -> OutputFormat {
    if cfg!(debug_assertions) {
        OutputFormat::Default
    } else if !cfg!(test) && crate::agent_detection::is_agent() {
        OutputFormat::Agent
    } else if std::env::var("GITHUB_ACTIONS").is_ok_and(|value| value == "true") {
        OutputFormat::Github
    } else {
        OutputFormat::Default
    }
}

/// Enable/Disable Plugins
#[expect(clippy::struct_field_names)]
#[derive(Debug, Default, Clone)]
pub struct EnablePlugins {
    pub unicorn_plugin: OverrideToggle,
    pub oxc_plugin: OverrideToggle,
    pub typescript_plugin: OverrideToggle,
    pub import_plugin: OverrideToggle,
    pub react_plugin: OverrideToggle,
    pub jsdoc_plugin: OverrideToggle,
    pub jest_plugin: OverrideToggle,
    pub vitest_plugin: OverrideToggle,
    pub jsx_a11y_plugin: OverrideToggle,
    pub nextjs_plugin: OverrideToggle,
    pub react_perf_plugin: OverrideToggle,
    pub promise_plugin: OverrideToggle,
    pub node_plugin: OverrideToggle,
    pub vue_plugin: OverrideToggle,
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverrideToggle {
    Enable,
    Disable,
    #[default]
    NotSet,
}

impl From<Option<bool>> for OverrideToggle {
    fn from(value: Option<bool>) -> Self {
        match value {
            Some(true) => Self::Enable,
            Some(false) => Self::Disable,
            None => Self::NotSet,
        }
    }
}

impl From<OverrideToggle> for Option<bool> {
    fn from(value: OverrideToggle) -> Self {
        match value {
            OverrideToggle::Enable => Some(true),
            OverrideToggle::Disable => Some(false),
            OverrideToggle::NotSet => None,
        }
    }
}

impl OverrideToggle {
    #[inline]
    pub fn is_enabled(self) -> bool {
        matches!(self, Self::Enable)
    }

    #[inline]
    pub fn is_not_set(self) -> bool {
        matches!(self, Self::NotSet)
    }

    pub fn inspect<F>(self, f: F)
    where
        F: FnOnce(bool),
    {
        if let Some(v) = self.into() {
            f(v);
        }
    }
}

impl EnablePlugins {
    pub fn apply_overrides(&self, plugins: &mut LintPlugins) {
        self.react_plugin
            .inspect(|yes| plugins.set(LintPlugins::REACT, yes));
        self.unicorn_plugin
            .inspect(|yes| plugins.set(LintPlugins::UNICORN, yes));
        self.oxc_plugin
            .inspect(|yes| plugins.set(LintPlugins::OXC, yes));
        self.typescript_plugin
            .inspect(|yes| plugins.set(LintPlugins::TYPESCRIPT, yes));
        self.import_plugin
            .inspect(|yes| plugins.set(LintPlugins::IMPORT, yes));
        self.jsdoc_plugin
            .inspect(|yes| plugins.set(LintPlugins::JSDOC, yes));
        self.jest_plugin
            .inspect(|yes| plugins.set(LintPlugins::JEST, yes));
        self.vitest_plugin
            .inspect(|yes| plugins.set(LintPlugins::VITEST, yes));
        self.jsx_a11y_plugin
            .inspect(|yes| plugins.set(LintPlugins::JSX_A11Y, yes));
        self.nextjs_plugin
            .inspect(|yes| plugins.set(LintPlugins::NEXTJS, yes));
        self.react_perf_plugin
            .inspect(|yes| plugins.set(LintPlugins::REACT_PERF, yes));
        self.promise_plugin
            .inspect(|yes| plugins.set(LintPlugins::PROMISE, yes));
        self.node_plugin
            .inspect(|yes| plugins.set(LintPlugins::NODE, yes));
        self.vue_plugin
            .inspect(|yes| plugins.set(LintPlugins::VUE, yes));
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReportUnusedDirectives {
    WithoutSeverity(bool),
    WithSeverity(Option<AllowWarnDeny>),
}

/// Inline Configuration Comments
#[derive(Debug, Clone)]
pub struct InlineConfigOptions {
    pub report_unused_directives: ReportUnusedDirectives,
}

pub struct LintCommandParser;

pub fn lint_command() -> LintCommandParser {
    LintCommandParser
}

fn parse_severity(s: &str) -> Result<AllowWarnDeny, String> {
    AllowWarnDeny::try_from(s).map_err(|_| "Invalid severity value".to_owned())
}

fn parse_validated_os_path(s: OsString) -> Result<PathBuf, String> {
    validate_path(Path::new(&s))
}

fn flag_arg(id: &'static str, long: &'static str, help: &'static str) -> Arg {
    Arg::new(id)
        .long(long)
        .action(ArgAction::SetTrue)
        .help(help)
}

fn build_clap_command() -> Command {
    Command::new("oxlint")
        .version(VERSION)
        .about("Oxlint with Flow syntax support")
        // Basic options
        .arg(
            Arg::new("config")
                .short('c')
                .long("config")
                .value_name("./.oxlintrc.json")
                .value_parser(clap::value_parser!(PathBuf))
                .help("Oxlint configuration file"),
        )
        .arg(
            Arg::new("tsconfig")
                .long("tsconfig")
                .value_name("./tsconfig.json")
                .value_parser(clap::value_parser!(PathBuf))
                .help("Override the TypeScript config used for import resolution"),
        )
        .arg(flag_arg(
            "init",
            "init",
            "Initialize oxlint configuration with default values",
        ))
        // Lint filters (repeatable, order-preserving via ArgMatches::indices_of)
        .arg(
            Arg::new("allow")
                .short('A')
                .long("allow")
                .value_name("NAME")
                .action(ArgAction::Append)
                .help("Allow the rule or category (suppress the lint)"),
        )
        .arg(
            Arg::new("warn")
                .short('W')
                .long("warn")
                .value_name("NAME")
                .action(ArgAction::Append)
                .help("Warn on the rule or category (emit a warning)"),
        )
        .arg(
            Arg::new("deny")
                .short('D')
                .long("deny")
                .value_name("NAME")
                .action(ArgAction::Append)
                .help("Deny the rule or category (emit an error)"),
        )
        // Plugins
        .arg(flag_arg(
            "disable_unicorn_plugin",
            "disable-unicorn-plugin",
            "Disable unicorn plugin, which is turned on by default",
        ))
        .arg(flag_arg(
            "disable_oxc_plugin",
            "disable-oxc-plugin",
            "Disable oxc unique rules, which is turned on by default",
        ))
        .arg(flag_arg(
            "disable_typescript_plugin",
            "disable-typescript-plugin",
            "Disable TypeScript plugin, which is turned on by default",
        ))
        .arg(flag_arg(
            "import_plugin",
            "import-plugin",
            "Enable import plugin and detect ESM problems",
        ))
        .arg(flag_arg(
            "react_plugin",
            "react-plugin",
            "Enable react plugin, which is turned off by default",
        ))
        .arg(flag_arg(
            "jsdoc_plugin",
            "jsdoc-plugin",
            "Enable jsdoc plugin and detect JSDoc problems",
        ))
        .arg(flag_arg(
            "jest_plugin",
            "jest-plugin",
            "Enable the Jest plugin and detect test problems",
        ))
        .arg(flag_arg(
            "vitest_plugin",
            "vitest-plugin",
            "Enable the Vitest plugin and detect test problems",
        ))
        .arg(flag_arg(
            "jsx_a11y_plugin",
            "jsx-a11y-plugin",
            "Enable the JSX-a11y plugin and detect accessibility problems",
        ))
        .arg(flag_arg(
            "nextjs_plugin",
            "nextjs-plugin",
            "Enable the Next.js plugin and detect Next.js problems",
        ))
        .arg(flag_arg(
            "react_perf_plugin",
            "react-perf-plugin",
            "Enable the React performance plugin and detect rendering performance problems",
        ))
        .arg(flag_arg(
            "promise_plugin",
            "promise-plugin",
            "Enable the promise plugin and detect promise usage problems",
        ))
        .arg(flag_arg(
            "node_plugin",
            "node-plugin",
            "Enable the node plugin and detect node usage problems",
        ))
        .arg(flag_arg(
            "vue_plugin",
            "vue-plugin",
            "Enable the vue plugin and detect vue usage problems",
        ))
        // Fix options
        .arg(flag_arg(
            "fix",
            "fix",
            "Fix as many issues as possible. Only unfixed issues are reported in the output",
        ))
        .arg(flag_arg(
            "fix_suggestions",
            "fix-suggestions",
            "Apply auto-fixable suggestions. May change program behavior",
        ))
        .arg(flag_arg(
            "fix_dangerously",
            "fix-dangerously",
            "Apply dangerous fixes and suggestions",
        ))
        // Ignore options
        .arg(
            Arg::new("ignore_path")
                .long("ignore-path")
                .value_name("PATH")
                .value_parser(clap::value_parser!(OsString))
                .default_value(".eslintignore")
                .help("Specify the file to use as your `.eslintignore`"),
        )
        .arg(
            Arg::new("ignore_pattern")
                .long("ignore-pattern")
                .value_name("PAT")
                .action(ArgAction::Append)
                .help(
                    "Specify patterns of files to ignore (in addition to those in `.eslintignore`)",
                ),
        )
        .arg(
            Arg::new("no_ignore")
                .long("no-ignore")
                .value_name("KINDS")
                .num_args(0..=1)
                .require_equals(true)
                .default_missing_value(NoIgnoreKinds::ALL_NAME)
                .value_parser(NoIgnoreKinds::from_str)
                .help("Disable ignore files (`--no-ignore` or `--no-ignore=vcs,cli,config`)"),
        )
        // Warning options
        .arg(flag_arg(
            "quiet",
            "quiet",
            "Disable reporting on warnings, only errors are reported",
        ))
        .arg(flag_arg(
            "deny_warnings",
            "deny-warnings",
            "Ensure warnings produce a non-zero exit code",
        ))
        .arg(
            Arg::new("max_warnings")
                .long("max-warnings")
                .value_name("INT")
                .value_parser(clap::value_parser!(usize))
                .help("Specify a warning threshold"),
        )
        // Output options
        .arg(
            Arg::new("format")
                .short('f')
                .long("format")
                .value_name("FORMAT")
                .value_parser(OutputFormat::from_str)
                .help("Use a specific output format"),
        )
        .arg(
            Arg::new("debug")
                .long("debug")
                .value_name("OPTIONS")
                .value_parser(DebugOptions::from_str)
                .help("Enable debug output options (`files` or `timings`)"),
        )
        // Mode / misc options
        .arg(flag_arg(
            "rules",
            "rules",
            "List all the rules that are currently registered",
        ))
        .arg(flag_arg(
            "silent",
            "silent",
            "Do not display any diagnostics",
        ))
        .arg(flag_arg(
            "no_error_on_unmatched_pattern",
            "no-error-on-unmatched-pattern",
            "Do not exit with an error when no files are selected for linting",
        ))
        .arg(
            Arg::new("threads")
                .long("threads")
                .value_name("INT")
                .value_parser(clap::value_parser!(usize))
                .help("Number of threads to use"),
        )
        .arg(flag_arg(
            "print_config",
            "print-config",
            "Output the configuration to be used",
        ))
        .arg(flag_arg(
            "disable_nested_config",
            "disable-nested-config",
            "Disable the automatic loading of nested configuration files",
        ))
        .arg(flag_arg(
            "type_aware",
            "type-aware",
            "Enable rules that require type information",
        ))
        .arg(flag_arg(
            "type_check",
            "type-check",
            "Enable type checking (includes TypeScript compiler diagnostics)",
        ))
        .arg(
            flag_arg(
                "type_check_only",
                "type-check-only",
                "Run only TypeScript type checking diagnostics",
            )
            .hide(true),
        )
        // Inline config options
        .arg(
            flag_arg(
                "report_unused_disable_directives",
                "report-unused-disable-directives",
                "Report unused disable directives",
            )
            .conflicts_with("report_unused_disable_directives_severity"),
        )
        .arg(
            Arg::new("report_unused_disable_directives_severity")
                .long("report-unused-disable-directives-severity")
                .value_name("SEVERITY")
                .value_parser(parse_severity)
                .help("Specify severity for unused disable directives"),
        )
        // Suppression options
        .arg(
            flag_arg(
                "suppress_all",
                "suppress-all",
                "Generate suppressions for all current violations",
            )
            .hide(true),
        )
        .arg(
            flag_arg(
                "prune_suppressions",
                "prune-suppressions",
                "Remove entries for violations that no longer exist",
            )
            .hide(true),
        )
        // Positional paths
        .arg(
            Arg::new("paths")
                .value_name("PATH")
                .num_args(0..)
                .value_parser(OsStringValueParser::new().try_map(parse_validated_os_path))
                .help("Single file, single path or list of paths"),
        )
}

fn toggle_enable(matches: &ArgMatches, id: &str) -> OverrideToggle {
    if matches.get_flag(id) {
        OverrideToggle::Enable
    } else {
        OverrideToggle::NotSet
    }
}

fn toggle_disable(matches: &ArgMatches, id: &str) -> OverrideToggle {
    if matches.get_flag(id) {
        OverrideToggle::Disable
    } else {
        OverrideToggle::NotSet
    }
}

fn extract_filters(matches: &ArgMatches) -> Vec<(AllowWarnDeny, String)> {
    let mut indexed: Vec<(usize, AllowWarnDeny, String)> = Vec::new();
    for (id, severity) in [
        ("allow", AllowWarnDeny::Allow),
        ("warn", AllowWarnDeny::Warn),
        ("deny", AllowWarnDeny::Deny),
    ] {
        if let (Some(indices), Some(values)) =
            (matches.indices_of(id), matches.get_many::<String>(id))
        {
            for (idx, val) in indices.zip(values) {
                indexed.push((idx, severity, val.clone()));
            }
        }
    }
    indexed.sort_by_key(|(idx, _, _)| *idx);
    indexed
        .into_iter()
        .map(|(_, severity, name)| (severity, name))
        .collect()
}

fn from_matches(matches: &ArgMatches) -> LintCommand {
    let report_unused_directives = if let Some(&severity) =
        matches.get_one::<AllowWarnDeny>("report_unused_disable_directives_severity")
    {
        ReportUnusedDirectives::WithSeverity(Some(severity))
    } else {
        ReportUnusedDirectives::WithoutSeverity(
            matches.get_flag("report_unused_disable_directives"),
        )
    };

    LintCommand {
        basic_options: BasicOptions {
            config: matches.get_one::<PathBuf>("config").cloned(),
            tsconfig: matches.get_one::<PathBuf>("tsconfig").cloned(),
            init: matches.get_flag("init"),
        },
        filter: extract_filters(matches),
        enable_plugins: EnablePlugins {
            unicorn_plugin: toggle_disable(matches, "disable_unicorn_plugin"),
            oxc_plugin: toggle_disable(matches, "disable_oxc_plugin"),
            typescript_plugin: toggle_disable(matches, "disable_typescript_plugin"),
            import_plugin: toggle_enable(matches, "import_plugin"),
            react_plugin: toggle_enable(matches, "react_plugin"),
            jsdoc_plugin: toggle_enable(matches, "jsdoc_plugin"),
            jest_plugin: toggle_enable(matches, "jest_plugin"),
            vitest_plugin: toggle_enable(matches, "vitest_plugin"),
            jsx_a11y_plugin: toggle_enable(matches, "jsx_a11y_plugin"),
            nextjs_plugin: toggle_enable(matches, "nextjs_plugin"),
            react_perf_plugin: toggle_enable(matches, "react_perf_plugin"),
            promise_plugin: toggle_enable(matches, "promise_plugin"),
            node_plugin: toggle_enable(matches, "node_plugin"),
            vue_plugin: toggle_enable(matches, "vue_plugin"),
        },
        fix_options: FixOptions {
            fix: matches.get_flag("fix"),
            fix_suggestions: matches.get_flag("fix_suggestions"),
            fix_dangerously: matches.get_flag("fix_dangerously"),
        },
        ignore_options: IgnoreOptions {
            ignore_path: matches
                .get_one::<OsString>("ignore_path")
                .cloned()
                .unwrap_or_else(|| OsString::from(".eslintignore")),
            ignore_pattern: matches
                .get_many::<String>("ignore_pattern")
                .map(|vals| vals.cloned().collect())
                .unwrap_or_default(),
            no_ignore: matches
                .get_one::<NoIgnoreKinds>("no_ignore")
                .copied()
                .unwrap_or(NoIgnoreKinds::NONE),
        },
        warning_options: WarningOptions {
            quiet: matches.get_flag("quiet"),
            deny_warnings: matches.get_flag("deny_warnings"),
            max_warnings: matches.get_one::<usize>("max_warnings").copied(),
        },
        output_options: OutputOptions {
            format: matches
                .get_one::<OutputFormat>("format")
                .copied()
                .unwrap_or_else(default_output_format),
            debug: matches
                .get_one::<DebugOptions>("debug")
                .cloned()
                .unwrap_or_default(),
        },
        list_rules: matches.get_flag("rules"),
        misc_options: MiscOptions {
            silent: matches.get_flag("silent"),
            no_error_on_unmatched_pattern: matches.get_flag("no_error_on_unmatched_pattern"),
            threads: matches.get_one::<usize>("threads").copied(),
            print_config: matches.get_flag("print_config"),
        },
        disable_nested_config: matches.get_flag("disable_nested_config"),
        type_aware: matches.get_flag("type_aware"),
        type_check: matches.get_flag("type_check"),
        type_check_only: matches.get_flag("type_check_only"),
        inline_config_options: InlineConfigOptions {
            report_unused_directives,
        },
        suppression_options: SuppressionOptions {
            suppress_all: matches.get_flag("suppress_all"),
            prune_suppressions: matches.get_flag("prune_suppressions"),
        },
        paths: matches
            .get_many::<PathBuf>("paths")
            .map(|vals| vals.cloned().collect())
            .unwrap_or_default(),
    }
}

impl LintCommandParser {
    pub fn run(self) -> LintCommand {
        let matches = build_clap_command().get_matches();
        from_matches(&matches)
    }

    pub fn run_inner<I, T>(self, args: I) -> Result<LintCommand, clap::Error>
    where
        I: IntoIterator<Item = T>,
        T: Into<OsString> + Clone,
    {
        let argv =
            std::iter::once(OsString::from("oxlint")).chain(args.into_iter().map(Into::into));
        let matches = build_clap_command().try_get_matches_from(argv)?;
        Ok(from_matches(&matches))
    }
}

#[cfg(test)]
mod plugins {
    use flow_oxc_linter::LintPlugins;

    use super::EnablePlugins;
    use super::OverrideToggle;

    #[test]
    fn test_override_default() {
        let mut plugins = LintPlugins::default();
        let enable = EnablePlugins::default();

        enable.apply_overrides(&mut plugins);
        assert_eq!(plugins, LintPlugins::default());
    }

    #[test]
    fn test_overrides() {
        let mut plugins = LintPlugins::default();
        let enable = EnablePlugins {
            react_plugin: OverrideToggle::Enable,
            unicorn_plugin: OverrideToggle::Disable,
            ..EnablePlugins::default()
        };
        let expected = LintPlugins::default()
            .union(LintPlugins::REACT)
            .difference(LintPlugins::UNICORN);

        enable.apply_overrides(&mut plugins);
        assert_eq!(plugins, expected);
    }

    #[test]
    fn test_override_vitest() {
        let mut plugins = LintPlugins::default();
        let enable = EnablePlugins {
            vitest_plugin: OverrideToggle::Enable,
            ..EnablePlugins::default()
        };
        let expected = LintPlugins::default() | LintPlugins::VITEST;

        enable.apply_overrides(&mut plugins);
        assert_eq!(plugins, expected);
    }
}

#[cfg(test)]
mod warning_options {
    use super::WarningOptions;
    use super::lint_command;

    fn get_warning_options(arg: &str) -> WarningOptions {
        let args = arg.split(' ').collect::<Vec<_>>();
        lint_command().run_inner(args).unwrap().warning_options
    }

    #[test]
    fn default() {
        let options = get_warning_options(".");
        assert!(!options.quiet);
        assert_eq!(options.max_warnings, None);
    }

    #[test]
    fn quiet() {
        let options = get_warning_options("--quiet .");
        assert!(options.quiet);
    }

    #[test]
    fn max_warnings() {
        let options = get_warning_options("--max-warnings 10 .");
        assert_eq!(options.max_warnings, Some(10));
    }
}

#[cfg(test)]
mod lint_options {
    use std::fs::File;
    use std::path::PathBuf;

    use flow_oxc_linter::AllowWarnDeny;

    use super::DebugOption;
    use super::DebugOptions;
    use super::LintCommand;
    use super::OutputFormat;
    use super::lint_command;

    fn get_lint_options(arg: &str) -> LintCommand {
        let args = arg.split(' ').collect::<Vec<_>>();
        lint_command().run_inner(args).unwrap()
    }

    #[test]
    fn default() {
        let options = get_lint_options(".");
        assert_eq!(options.paths, vec![PathBuf::from(".")]);
        assert!(!options.fix_options.fix);
        assert!(!options.list_rules);
        assert_eq!(options.output_options.format, OutputFormat::Default);
        assert_eq!(options.output_options.debug, DebugOptions::default());
    }

    #[test]
    fn multiple_paths() {
        let temp_dir = tempfile::tempdir().expect("Could not create a temp dir");
        let file_foo = temp_dir.path().join("foo.js");
        File::create(&file_foo).expect("Could not create foo.js temp file");
        let file_bar = temp_dir.path().join("bar.js");
        File::create(&file_bar).expect("Could not create bar.js temp file");
        let file_baz = temp_dir.path().join("baz");
        File::create(&file_baz).expect("Could not create baz temp file");

        let options = lint_command()
            .run_inner([&file_foo, &file_bar, &file_baz])
            .unwrap();
        assert_eq!(options.paths, [file_foo, file_bar, file_baz]);
    }

    #[test]
    fn no_parent_path() {
        let err = lint_command()
            .run_inner(["../parent_dir"])
            .unwrap_err()
            .to_string();
        assert!(err.contains("PATH must not contain \"..\""), "{err}");
    }

    #[test]
    fn fix() {
        let options = get_lint_options("--fix test.js");
        assert!(options.fix_options.fix);
    }

    #[test]
    fn filter_preserves_left_to_right_order() {
        let options = get_lint_options(
            "-D suspicious --deny pedantic -A no-debugger --allow no-var -W eqeqeq src",
        );
        assert_eq!(
            options.filter,
            [
                (AllowWarnDeny::Deny, "suspicious".into()),
                (AllowWarnDeny::Deny, "pedantic".into()),
                (AllowWarnDeny::Allow, "no-debugger".into()),
                (AllowWarnDeny::Allow, "no-var".into()),
                (AllowWarnDeny::Warn, "eqeqeq".into()),
            ]
        );
    }

    #[test]
    fn format() {
        let options = get_lint_options("-f json");
        assert_eq!(options.output_options.format, OutputFormat::Json);
        assert_eq!(options.paths.len(), 0);

        let options = get_lint_options("-f agent");
        assert_eq!(options.output_options.format, OutputFormat::Agent);
    }

    #[test]
    fn debug() {
        let options = get_lint_options("--debug timings src");
        assert!(options.output_options.debug.contains(DebugOption::Timings));
        assert_eq!(options.paths, vec![PathBuf::from("src")]);

        let options = get_lint_options("--debug files src");
        assert!(options.output_options.debug.contains(DebugOption::Files));
        assert_eq!(options.paths, vec![PathBuf::from("src")]);
    }

    #[test]
    fn debug_files_is_exclusive() {
        let err = lint_command()
            .run_inner(["--debug", "files,timings"])
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("debug option 'files' cannot be combined with other debug options"),
            "{err}"
        );
        assert!(
            lint_command()
                .run_inner(["--debug", "files", "--debug", "timings", "a.js"])
                .is_err(),
            "repeating --debug should be rejected"
        );
        assert!(
            lint_command()
                .run_inner(["--no-ignore=vcs", "--no-ignore=cli", "a.js"])
                .is_err(),
            "repeating --no-ignore should be rejected"
        );
    }

    #[test]
    fn debug_error() {
        let err = lint_command()
            .run_inner(["--debug", "foo"])
            .unwrap_err()
            .to_string();
        assert!(err.contains("'foo' is not a known debug option"), "{err}");
    }

    #[test]
    fn format_error() {
        let err = lint_command()
            .run_inner(["-f", "asdf"])
            .unwrap_err()
            .to_string();
        assert!(err.contains("'asdf' is not a known format"), "{err}");
    }

    #[test]
    fn list_rules() {
        let options = get_lint_options("--rules");
        assert!(options.list_rules);
    }

    #[test]
    fn disable_nested_config() {
        let options = get_lint_options("--disable-nested-config");
        assert!(options.disable_nested_config);
        let options = get_lint_options(".");
        assert!(!options.disable_nested_config);
    }

    #[test]
    fn type_aware_and_type_check() {
        assert!(get_lint_options("--type-aware").type_aware);
        assert!(!get_lint_options(".").type_aware);
        assert!(get_lint_options("--type-check").type_check);
        assert!(!get_lint_options(".").type_check);
        assert!(get_lint_options("--type-check-only").type_check_only);
        assert!(!get_lint_options(".").type_check_only);
    }

    #[test]
    fn suppress_and_prune() {
        let options = get_lint_options("--suppress-all --prune-suppressions");
        assert!(options.suppression_options.prune_suppressions);
        assert!(options.suppression_options.suppress_all);
    }
}

#[cfg(test)]
mod inline_config_options {
    use flow_oxc_linter::AllowWarnDeny;

    use super::LintCommand;
    use super::ReportUnusedDirectives;
    use super::lint_command;

    fn get_lint_options(arg: &str) -> LintCommand {
        let args = arg.split(' ').collect::<Vec<_>>();
        lint_command().run_inner(args).unwrap()
    }

    #[test]
    fn default() {
        let options = get_lint_options(".");
        assert_eq!(
            options.inline_config_options.report_unused_directives,
            ReportUnusedDirectives::WithoutSeverity(false)
        );
    }

    #[test]
    fn without_severity() {
        let options = get_lint_options("--report-unused-disable-directives");
        assert_eq!(
            options.inline_config_options.report_unused_directives,
            ReportUnusedDirectives::WithoutSeverity(true)
        );
    }

    #[test]
    fn with_severity_warn() {
        let options = get_lint_options("--report-unused-disable-directives-severity=warn");
        assert_eq!(
            options.inline_config_options.report_unused_directives,
            ReportUnusedDirectives::WithSeverity(Some(AllowWarnDeny::Warn))
        );
    }

    #[test]
    fn with_severity_error() {
        let options = get_lint_options("--report-unused-disable-directives-severity error");
        assert_eq!(
            options.inline_config_options.report_unused_directives,
            ReportUnusedDirectives::WithSeverity(Some(AllowWarnDeny::Deny))
        );
    }
}
