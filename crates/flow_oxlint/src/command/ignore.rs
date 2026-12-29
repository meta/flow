/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::ffi::OsString;

pub use flow_oxc_config::NoIgnoreKinds;

/// Ignore Files
#[derive(Debug, Clone)]
pub struct IgnoreOptions {
    /// Specify the file to use as your `.eslintignore`
    pub ignore_path: OsString,

    /// Specify patterns of files to ignore (in addition to those in `.eslintignore`)
    pub ignore_pattern: Vec<String>,

    /// Disable ignore sources (`all`, or comma-separated `vcs`, `cli`, `config`).
    pub no_ignore: NoIgnoreKinds,
}

impl Default for IgnoreOptions {
    fn default() -> Self {
        Self {
            ignore_path: OsString::from(".eslintignore"),
            ignore_pattern: Vec::new(),
            no_ignore: NoIgnoreKinds::NONE,
        }
    }
}

#[cfg(test)]
mod ignore_options {
    use std::ffi::OsString;
    use std::path::PathBuf;

    use super::super::lint::LintCommand;
    use super::super::lint::lint_command;
    use super::IgnoreOptions;
    use super::NoIgnoreKinds;

    fn run(arg: &str) -> Result<LintCommand, clap::Error> {
        let args = arg.split(' ').collect::<Vec<_>>();
        lint_command().run_inner(args)
    }

    fn get_ignore_options(arg: &str) -> IgnoreOptions {
        run(arg).unwrap().ignore_options
    }

    #[test]
    fn default() {
        let options = get_ignore_options(".");
        assert_eq!(options.ignore_path, OsString::from(".eslintignore"));
        assert_eq!(options.no_ignore, NoIgnoreKinds::NONE);
        assert_eq!(options.ignore_pattern.len(), 0);
    }

    #[test]
    fn ignore_path() {
        let options = get_ignore_options("--ignore-path .xxx foo.js");
        assert_eq!(options.ignore_path, PathBuf::from(".xxx"));
    }

    #[test]
    fn single_ignore_pattern() {
        let options = get_ignore_options("--ignore-pattern ./test foo.js");
        assert_eq!(options.ignore_pattern, vec![String::from("./test")]);
    }

    #[test]
    fn multiple_ignore_pattern() {
        let options = get_ignore_options("--ignore-pattern ./test --ignore-pattern bar.js foo.js");
        assert_eq!(
            options.ignore_pattern,
            vec![String::from("./test"), String::from("bar.js")]
        );
    }

    #[test]
    fn no_ignore() {
        let options = get_ignore_options("--no-ignore foo.js");
        assert_eq!(options.no_ignore, NoIgnoreKinds::ALL);
    }

    #[test]
    fn no_ignore_cli() {
        let options = get_ignore_options("--no-ignore=cli foo.js");
        assert_eq!(options.no_ignore, NoIgnoreKinds::CLI);
    }

    #[test]
    fn no_ignore_vcs() {
        let options = get_ignore_options("--no-ignore=vcs foo.js");
        assert_eq!(
            options.no_ignore,
            NoIgnoreKinds {
                vcs: true,
                cli: false,
                config: false,
            }
        );
    }

    #[test]
    fn no_ignore_unknown_kind() {
        let err = run("--no-ignore=bogus foo.js").unwrap_err().to_string();
        assert!(err.contains("'bogus' is not a known ignore kind"), "{err}");
    }

    #[test]
    fn no_ignore_space_separated_value_is_a_path() {
        let cmd = run("--no-ignore vcs").unwrap();
        assert_eq!(cmd.ignore_options.no_ignore, NoIgnoreKinds::ALL);
        assert_eq!(cmd.paths, vec![PathBuf::from("vcs")]);
    }

    #[test]
    fn no_ignore_after_double_dash_is_a_path() {
        let command = run("-- --no-ignore").unwrap();
        assert_eq!(command.ignore_options.no_ignore, NoIgnoreKinds::NONE);
        assert_eq!(command.paths, vec![PathBuf::from("--no-ignore")]);
    }

    #[test]
    fn no_ignore_typo_suggestion() {
        let err = run("--no-ignores foo.js").unwrap_err().to_string();
        assert!(err.contains("--no-ignore"), "{err}");
    }
}
