/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

mod ignore;
mod lint;

use std::path::Path;
use std::path::PathBuf;

pub use self::ignore::IgnoreOptions;
pub use self::ignore::NoIgnoreKinds;
pub use self::lint::DebugOption;
pub use self::lint::DebugOptions;
pub use self::lint::EnablePlugins;
pub use self::lint::LintCommand;
pub use self::lint::LintCommandParser;
pub use self::lint::OutputOptions;
pub use self::lint::OverrideToggle;
pub use self::lint::ReportUnusedDirectives;
pub use self::lint::WarningOptions;
pub use self::lint::lint_command;

pub const VERSION: &str = "1.100.0";

/// Miscellaneous
#[derive(Debug, Default, Clone)]
pub struct MiscOptions {
    /// Do not display any diagnostics
    pub silent: bool,

    /// Do not exit with an error when no files are selected for linting
    /// (for example, after applying ignore patterns)
    pub no_error_on_unmatched_pattern: bool,

    /// Number of threads to use. Set to 1 for using only 1 CPU core.
    pub threads: Option<usize>,

    /// This option outputs the configuration to be used.
    /// When present, no linting is performed and only config-related options are valid.
    pub print_config: bool,
}

pub(super) fn validate_path(path: &Path) -> Result<PathBuf, String> {
    if path
        .components()
        .all(|c| c != std::path::Component::ParentDir)
    {
        Ok(path.to_path_buf())
    } else {
        Err(format!("`{}`: {PATHS_ERROR_MESSAGE}", path.display()))
    }
}

const PATHS_ERROR_MESSAGE: &str = "PATH must not contain \"..\"";

#[cfg(test)]
mod misc_options {
    use super::MiscOptions;
    use super::lint::lint_command;

    fn get_misc_options(arg: &str) -> MiscOptions {
        let args = arg.split(' ').collect::<Vec<_>>();
        lint_command().run_inner(args).unwrap().misc_options
    }

    #[test]
    fn default() {
        let options = get_misc_options(".");
        assert!(!options.no_error_on_unmatched_pattern);
        assert!(options.threads.is_none());
    }

    #[test]
    fn no_error_on_unmatched_pattern() {
        let options = get_misc_options("--no-error-on-unmatched-pattern .");
        assert!(options.no_error_on_unmatched_pattern);
    }

    #[test]
    fn threads() {
        let options = get_misc_options("--threads 4 .");
        assert_eq!(options.threads, Some(4));
    }
}
