// @lint-ignore-every LICENSELINT
//! Shared configuration utilities for Oxc command-line tools.

mod discovery;
pub mod fast_glob;
mod glob_set;
mod ignore_patterns;
mod no_ignore;
mod walk;

pub use discovery::ConfigConflict;
pub use discovery::ConfigDiscovery;
pub use discovery::DiscoveredConfigFile;
pub use discovery::is_js_config_path;
pub use discovery::vp_version;
pub use glob_set::GlobSet;
pub use glob_set::validate_glob_pattern;
pub use ignore_patterns::validate_ignore_pattern;
pub use no_ignore::NoIgnoreKinds;
#[cfg(feature = "bpaf")]
pub use no_ignore::no_ignore_kinds;
pub use walk::GitignoreChecker;
pub use walk::all_paths_have_vcs_boundary;
pub use walk::configure_walk_builder;
