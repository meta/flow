/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::collections::BTreeMap;
use std::ffi::OsStr;

use clap::FromArgMatches;
use clap::Parser;
use clap::error::ErrorKind;
use flow_common_exit::FlowExitStatus;

use crate::apply_from_value;
use crate::die_bad_args;
use crate::exe_name;
use crate::maybe_run_in_cgroup_bool;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Visibility {
    Public,
    Internal,
    Experimental,
}

impl From<flow_command_spec::Visibility> for Visibility {
    fn from(value: flow_command_spec::Visibility) -> Self {
        match value {
            flow_command_spec::Visibility::Public => Visibility::Public,
            flow_command_spec::Visibility::Internal => Visibility::Internal,
            flow_command_spec::Visibility::Experimental => Visibility::Experimental,
        }
    }
}

impl From<Visibility> for flow_command_spec::Visibility {
    fn from(value: Visibility) -> Self {
        match value {
            Visibility::Public => flow_command_spec::Visibility::Public,
            Visibility::Internal => flow_command_spec::Visibility::Internal,
            Visibility::Experimental => flow_command_spec::Visibility::Experimental,
        }
    }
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
        let cmd = self.build_command();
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
        let bin_name = if self.name.is_empty() {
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

pub fn handle_clap_error(err: clap::Error, argv: &[String]) -> ! {
    match err.kind() {
        ErrorKind::DisplayHelp | ErrorKind::DisplayVersion => {
            err.print().expect("failed to write help output");
            flow_common_exit::exit(FlowExitStatus::NoError, None);
        }
        _ => {
            let is_pretty_or_json_arg =
                |s: &str| s.starts_with("--pretty") || s.starts_with("--json");
            if let Some(json_arg) = argv.iter().find(|s| is_pretty_or_json_arg(s)) {
                let pretty = json_arg.starts_with("--pretty");
                flow_common_exit::set_json_mode(pretty);
            }
            die_bad_args(err.to_string().trim_end());
        }
    }
}

pub fn parse_for_test<T: Parser>(argv: &[&str]) -> Result<T, clap::Error> {
    let cmd = prepare_clap_command(T::command()).no_binary_name(true);
    cmd.clone().debug_assert();
    let matches = cmd.try_get_matches_from(argv)?;
    T::from_arg_matches(&matches)
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;
    use clap::Parser;
    use clap::Subcommand;
    use clap::error::ErrorKind;

    use super::*;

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
    fn completion_flags_reports_long_short_aliases_and_value_taking() {
        let cmd = ClapCommand::new::<SampleArgs>(Visibility::Internal, |_| {});
        let flags = cmd.completion_flags();
        assert_eq!(flags.get("--max-workers"), Some(&true));
        assert_eq!(flags.get("--profile"), Some(&false));
        assert_eq!(flags.get("-j"), Some(&false));
        assert_eq!(flags.get("--json-command"), Some(&false));
        assert_eq!(flags.get("--jsonCmd"), Some(&false));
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
