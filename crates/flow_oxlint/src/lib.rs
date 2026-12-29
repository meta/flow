// @lint-ignore-every LICENSELINT
mod agent_detection;
mod command;
mod config_loader;
mod init;
mod lint;
mod mode;
mod output_formatter;
mod result;
mod utils;
mod walk;

use rustc_hash::FxHashSet;

pub mod cli {
    pub use super::command::*;
    pub use super::init::*;
    pub use super::lint::CliRunner;
    pub use super::result::CliRunResult;
}

const DEFAULT_OXLINTRC_NAME: &str = ".oxlintrc.json";

/// Return a JSON blob containing metadata for all available oxlint rules.
///
/// # Panics
/// Panics if the JSON generation fails, which should never happen under normal circumstances.
pub fn get_all_rules_json() -> String {
    use crate::output_formatter::OutputFormat;
    use crate::output_formatter::OutputFormatter;

    OutputFormatter::new(OutputFormat::Json)
        .all_rules(FxHashSet::default())
        .expect("Failed to generate rules JSON")
}
