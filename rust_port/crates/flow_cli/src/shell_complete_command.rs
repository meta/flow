/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::collections::BTreeMap;

use clap::Parser;
use flow_command_spec::arg_spec::FlagArgCount;
use flow_command_utils::cli::ClapCommand;
use flow_command_utils::cli::FromFlagArgs;
use flow_command_utils::cli::Visibility;

#[derive(Parser, Debug)]
#[command(name = "shell-complete", about = "Shell completion helper")]
struct Args {
    #[command(flatten)]
    _from: FromFlagArgs,

    /// Current term in the argument list being completed.
    #[arg(long)]
    current: Option<i32>,

    #[arg(
        value_name = "ARGV",
        trailing_var_arg = true,
        allow_hyphen_values = true
    )]
    argv: Vec<String>,
}

fn is_partial_flag(substr: &str) -> bool {
    substr.starts_with('-')
}

fn find_flag(key: &str, flags: &BTreeMap<String, bool>) -> Option<bool> {
    if !is_partial_flag(key) {
        None
    } else {
        flags.get(key).copied()
    }
}

fn get_completion(flags: &BTreeMap<String, bool>, current: usize, rest: &[String]) -> String {
    let prev = &rest[current - 1];
    match find_flag(prev, flags) {
        Some(false) | None => {
            if current < rest.len() && is_partial_flag(&rest[current]) {
                flags.keys().cloned().collect::<Vec<_>>().join(" ")
            } else {
                "FILE".to_string()
            }
        }
        Some(true) => "ARGUMENT".to_string(),
    }
}

fn legacy_completion_flags(command: &flow_command_spec::Command) -> BTreeMap<String, bool> {
    command
        .flags()
        .iter()
        .map(|(name, metadata)| {
            (
                name.clone(),
                !matches!(metadata.arg_count, FlagArgCount::Truthy),
            )
        })
        .collect()
}

fn main(args: Args) {
    let current = args.current.unwrap_or(0);
    let rest = args.argv;
    let legacy_commands = crate::all_commands();
    let clap_commands = crate::clap_commands();

    if current <= 1 {
        let names = clap_commands
            .iter()
            .map(|c| c.name())
            .chain(legacy_commands.iter().map(|c| c.name()))
            .collect::<Vec<_>>()
            .join(" ");
        println!("{names}");
    } else {
        let cmdstr = rest[1].to_ascii_lowercase();
        let flags = clap_commands
            .iter()
            .find(|c| c.name() == cmdstr)
            .map(ClapCommand::completion_flags)
            .or_else(|| {
                legacy_commands
                    .iter()
                    .find(|c| c.name() == cmdstr)
                    .map(legacy_completion_flags)
            });
        if let Some(flags) = flags {
            println!("{}", get_completion(&flags, current as usize, &rest));
        }
    }
}

pub(crate) fn command() -> ClapCommand {
    ClapCommand::new(Visibility::Internal, main)
}

#[cfg(test)]
mod tests {
    use super::get_completion;
    use super::legacy_completion_flags;

    #[test]
    fn completes_flags_and_arguments_for_clap_and_legacy_commands() {
        let query_flags = crate::query_command::command().completion_flags();
        let flag_list = get_completion(
            &query_flags,
            2,
            &["flow".to_string(), "query".to_string(), "--".to_string()],
        );
        assert!(flag_list.contains("--help"));
        assert!(flag_list.contains("--root"));
        assert!(flag_list.contains("-j"));
        assert!(flag_list.contains("--json-command"));

        let arg_needed = get_completion(
            &query_flags,
            3,
            &[
                "flow".to_string(),
                "query".to_string(),
                "--root".to_string(),
                "".to_string(),
            ],
        );
        assert_eq!(arg_needed, "ARGUMENT");

        let unknown_no_prefix = get_completion(
            &query_flags,
            3,
            &[
                "flow".to_string(),
                "query".to_string(),
                "--no-root".to_string(),
                "foo".to_string(),
            ],
        );
        assert_eq!(unknown_no_prefix, "FILE");

        let file_completion = get_completion(
            &query_flags,
            3,
            &[
                "flow".to_string(),
                "query".to_string(),
                "-j".to_string(),
                "foo".to_string(),
            ],
        );
        assert_eq!(file_completion, "FILE");

        // Legacy commands also remain completable during incremental migration.
        let status_flags = legacy_completion_flags(&crate::status_command::status_command());
        let status_list = get_completion(
            &status_flags,
            2,
            &["flow".to_string(), "status".to_string(), "--".to_string()],
        );
        assert!(status_list.contains("--json"));
        assert!(status_list.contains("--strip-root"));
    }
}
