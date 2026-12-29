// @lint-ignore-every LICENSELINT
use std::ffi::OsStr;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc;

use cow_utils::CowUtils;
use flow_oxc_config::ConfigConflict;
use flow_oxc_config::ConfigDiscovery;
use flow_oxc_config::DiscoveredConfigFile;
use flow_oxc_config::is_js_config_path;
use flow_oxc_config::vp_version;
use flow_oxc_diagnostics::OxcDiagnostic;
use flow_oxc_linter::Config;
use flow_oxc_linter::ConfigBuilderError;
use flow_oxc_linter::ConfigStoreBuilder;
use flow_oxc_linter::ExternalLinter;
use flow_oxc_linter::ExternalPluginStore;
use flow_oxc_linter::LintFilter;
use flow_oxc_linter::Oxlintrc;
use ignore::DirEntry;
use rayon::prelude::*;
use rustc_hash::FxBuildHasher;
use rustc_hash::FxHashMap;
use rustc_hash::FxHashSet;

use crate::command::EnablePlugins;
use crate::utils::normalize_path;

const GIT_DIR: &str = ".git";
const NODE_MODULES_DIR: &str = "node_modules";

#[cfg(feature = "napi")]
use crate::js_config;
#[cfg(feature = "napi")]
use crate::js_config::JsConfigResult;

#[cfg(not(feature = "napi"))]
pub struct JsConfigResult {
    pub config: Option<Oxlintrc>,
}

pub fn config_discovery() -> ConfigDiscovery {
    if cfg!(feature = "napi") && vp_version().is_some() {
        ConfigDiscovery::vite_plus()
    } else {
        ConfigDiscovery::oxlint()
    }
}

pub fn config_file_names() -> Vec<&'static str> {
    config_discovery().config_file_names()
}

/// Discover config files by walking UP from each file's directory to ancestors.
///
/// Used by CLI where we have specific files to lint and need to find configs
/// that apply to them.
///
/// Example: For files `/project/src/foo.js` and `/project/src/bar/baz.js`:
/// - Checks `/project/src/bar/`, `/project/src/`, `/project/`, `/`
/// - Returns paths to matching config files found
///
/// In Vite+ mode, only `vite.config.*` is discovered.
///
/// Directories are deduplicated in memory, then checked in parallel.
/// Each upward walk stops at the root config directory, which the root config already covers.
///
/// Conflicts (multiple configs in the same dir) are returned in the second
/// tuple element so callers can surface them as load errors alongside other
/// parse/build failures.
pub fn discover_configs_in_ancestors<'a>(
    files: impl IntoIterator<Item = &'a Path>,
    base_config_path: &Path,
) -> (FxHashSet<DiscoveredConfigFile>, Vec<ConfigConflict>) {
    let discovery = config_discovery();
    let base_config_dir = base_config_path.parent();
    let mut visited_dirs = FxHashSet::<&Path>::default();
    let mut dirs = Vec::new();

    for file in files {
        for dir in file.ancestors().skip(1) {
            if !visited_dirs.insert(dir) || Some(dir) == base_config_dir {
                break;
            }
            dirs.push(dir);
        }
    }

    let results = dirs
        .into_par_iter()
        .map(|dir| discovery.find_unique_config(dir))
        .collect::<Vec<_>>();

    let mut config_paths = FxHashSet::<DiscoveredConfigFile>::default();
    let mut conflicts = Vec::new();
    for result in results {
        match result {
            Ok(Some(config)) => {
                config_paths.insert(config);
            }
            Ok(None) => {}
            Err(conflict) => conflicts.push(conflict),
        }
    }

    (config_paths, conflicts)
}

/// Discover config files by walking DOWN from a root directory.
/// Will skip the base config file (e.g., root oxlintrc) to avoid duplicate loading.
///
/// Used by LSP where we have a workspace root and need to discover all configs
/// upfront for file watching and diagnostics.
pub fn discover_configs_in_tree(
    root: &Path,
    base_config_path: &Path,
) -> impl IntoIterator<Item = DiscoveredConfigFile> {
    let walker = ignore::WalkBuilder::new(root)
        .hidden(false) // don't skip hidden files
        .parents(false) // disable gitignore from parent dirs
        .ignore(false) // disable .ignore files
        .git_global(false) // disable global gitignore
        .follow_links(true)
        .build_parallel();

    let (sender, receiver) = mpsc::channel::<Vec<DiscoveredConfigFile>>();
    let mut builder = ConfigWalkBuilder {
        sender,
        base_config_path: base_config_path.to_path_buf(),
    };
    walker.visit(&mut builder);
    drop(builder);

    receiver.into_iter().flatten()
}

// Helper types for parallel directory walking
struct ConfigWalkBuilder {
    sender: mpsc::Sender<Vec<DiscoveredConfigFile>>,
    base_config_path: PathBuf,
}

impl<'s> ignore::ParallelVisitorBuilder<'s> for ConfigWalkBuilder {
    fn build(&mut self) -> Box<dyn ignore::ParallelVisitor + 's> {
        Box::new(ConfigWalkCollector {
            configs: vec![],
            sender: self.sender.clone(),
            base_config_path: self.base_config_path.clone(),
        })
    }
}

struct ConfigWalkCollector {
    configs: Vec<DiscoveredConfigFile>,
    sender: mpsc::Sender<Vec<DiscoveredConfigFile>>,
    base_config_path: PathBuf,
}

impl Drop for ConfigWalkCollector {
    fn drop(&mut self) {
        let configs = std::mem::take(&mut self.configs);
        self.sender.send(configs).unwrap();
    }
}

impl ignore::ParallelVisitor for ConfigWalkCollector {
    fn visit(&mut self, entry: Result<DirEntry, ignore::Error>) -> ignore::WalkState {
        match entry {
            Ok(entry) => {
                // Skip `.git` and `node_modules` directories entirely - they are not part of the
                // lintable project tree for config discovery.
                if entry.file_type().is_some_and(|ft| ft.is_dir())
                    && (entry.file_name() == OsStr::new(GIT_DIR)
                        || entry.file_name() == OsStr::new(NODE_MODULES_DIR))
                {
                    return ignore::WalkState::Skip;
                }
                if let Some(config) = to_discovered_config(&entry, &self.base_config_path) {
                    self.configs.push(config);
                }
                ignore::WalkState::Continue
            }
            Err(_) => ignore::WalkState::Skip,
        }
    }
}

fn to_discovered_config(entry: &DirEntry, base_config_path: &Path) -> Option<DiscoveredConfigFile> {
    let file_type = entry.file_type()?;
    if file_type.is_dir() {
        return None;
    }
    if entry.path() == base_config_path {
        // Skip the base config file (e.g., root oxlintrc) to avoid duplicate loading
        return None;
    }
    config_discovery().discover_config_file(entry.path())
}

pub struct LoadedConfig {
    /// The directory this config applies to
    pub dir: PathBuf,
    /// The built configuration
    pub config: Config,
    /// Ignore patterns from this config
    pub ignore_patterns: Vec<String>,
    /// Paths from extends directives
    pub extended_paths: Vec<PathBuf>,
}

/// Errors that can occur when loading configs
#[derive(Debug)]
pub enum ConfigLoadError {
    /// Failed to parse the config file
    Parse {
        path: PathBuf,
        error: OxcDiagnostic,
    },
    /// Failed to build the ConfigStore
    Build {
        path: PathBuf,
        error: String,
    },

    JsConfigFileFoundButJsRuntimeNotAvailable,

    Diagnostic(OxcDiagnostic),
}

/// High-level errors that can occur when loading CLI configurations.
///
/// This groups together failures related to the root configuration file
/// and to any nested configuration files discovered during loading.
#[derive(Debug)]
pub enum CliConfigLoadError {
    /// An error that occurred while loading or parsing the root configuration.
    RootConfig(OxcDiagnostic),
    /// An error that occurred while preparing the root configuration.
    RootConfigBuild(ConfigBuilderError),
    /// One or more errors that occurred while loading nested configuration files.
    NestedConfigs(Vec<ConfigLoadError>),
}

/// Collection of the prepared root configuration and all successfully loaded nested configs.
///
/// Returned by [`ConfigLoader::load_root_and_nested`].
pub struct LoadedConfigs {
    /// The root `oxlintrc` configuration used as the base for all linting.
    pub root: Oxlintrc,
    /// The root configuration builder with CLI plugin overrides and rule filters applied.
    pub root_builder: ConfigStoreBuilder,
    /// Mapping from directory paths to the effective [`Config`] for that directory.
    pub nested: FxHashMap<PathBuf, Config>,
    /// Ignore patterns from nested configs, paired with the directory they apply to.
    pub nested_ignore_patterns: Vec<(Vec<String>, PathBuf)>,
}

pub fn materialize_default_plugins(config: &mut Oxlintrc) {
    config.plugins.get_or_insert_with(Default::default);
}

pub struct ConfigLoader<'a> {
    external_linter: Option<&'a ExternalLinter>,
    external_plugin_store: &'a mut ExternalPluginStore,
    filters: &'a [LintFilter],
    workspace_uri: Option<&'a str>,
    #[cfg(feature = "napi")]
    #[expect(clippy::struct_field_names)]
    js_config_loader: Option<&'a js_config::JsConfigLoaderCb>,
}

impl<'a> ConfigLoader<'a> {
    /// Create a new ConfigLoader
    ///
    /// # Arguments
    /// * `external_linter` - Optional external linter for plugin support
    /// * `external_plugin_store` - Store for external plugins
    /// * `filters` - Lint filters to apply to configs
    /// * `workspace_uri` - Workspace URI  - only `Some` in LSP, `None` in CLI
    pub fn new(
        external_linter: Option<&'a ExternalLinter>,
        external_plugin_store: &'a mut ExternalPluginStore,
        filters: &'a [LintFilter],
        workspace_uri: Option<&'a str>,
    ) -> Self {
        Self {
            external_linter,
            external_plugin_store,
            filters,
            workspace_uri,
            #[cfg(feature = "napi")]
            js_config_loader: None,
        }
    }

    #[cfg(feature = "napi")]
    #[must_use]
    pub fn with_js_config_loader(
        mut self,
        js_config_loader: Option<&'a js_config::JsConfigLoaderCb>,
    ) -> Self {
        if let Some(js_loader) = js_config_loader {
            self.js_config_loader = Some(js_loader);
        }

        self
    }

    pub(crate) fn create_config_builder(
        &mut self,
        config: Oxlintrc,
    ) -> Result<ConfigStoreBuilder, ConfigBuilderError> {
        ConfigStoreBuilder::from_oxlintrc(
            false,
            config,
            self.external_linter,
            self.external_plugin_store,
            self.workspace_uri,
        )
        .map(|builder| builder.with_filters(self.filters))
    }

    /// Load a single config from a file path
    fn load(path: &Path) -> Result<Oxlintrc, ConfigLoadError> {
        Oxlintrc::from_file(path).map_err(|error| ConfigLoadError::Parse {
            path: path.to_path_buf(),
            error,
        })
    }

    pub fn load_js_configs(
        &self,
        paths: &[PathBuf],
    ) -> Result<Vec<JsConfigResult>, Vec<ConfigLoadError>> {
        if paths.is_empty() {
            return Ok(Vec::new());
        }

        #[cfg(not(feature = "napi"))]
        {
            return Err(vec![
                ConfigLoadError::JsConfigFileFoundButJsRuntimeNotAvailable,
            ]);
        }

        #[cfg(feature = "napi")]
        {
            let Some(js_config_loader) = self.js_config_loader else {
                return Err(vec![
                    ConfigLoadError::JsConfigFileFoundButJsRuntimeNotAvailable,
                ]);
            };

            let paths_as_strings: Vec<String> = paths
                .iter()
                .map(|p| p.to_string_lossy().to_string())
                .collect();

            match js_config_loader(paths_as_strings) {
                Ok(results) => Ok(results),
                Err(diagnostics) => Err(diagnostics
                    .into_iter()
                    .map(ConfigLoadError::Diagnostic)
                    .collect()),
            }
        }
    }

    /// Load multiple configs, returning successes and errors separately
    ///
    /// This allows callers to decide how to handle errors (fail fast vs continue)
    fn load_many(
        &mut self,
        paths: impl IntoIterator<Item = DiscoveredConfigFile>,
        root_config_dir: Option<&Path>,
    ) -> (Vec<LoadedConfig>, Vec<ConfigLoadError>) {
        let mut configs = Vec::new();
        let mut errors = Vec::new();

        // Group by parent dir to catch multiple configs in the same directory.
        // NOTE: CLI path (`discover_configs_in_ancestors`) already enforces uniqueness,
        // so this only fires for the LSP path (`discover_configs_in_tree`)
        // where the walker streams entries without grouping.
        let mut by_dir = FxHashMap::<PathBuf, Vec<DiscoveredConfigFile>>::default();

        for config in paths {
            let Some(dir) = config.path().parent().map(Path::to_path_buf) else {
                continue;
            };

            by_dir.entry(dir).or_default().push(config);
        }

        let mut js_configs = Vec::new();

        for (dir, config_files) in by_dir {
            if config_files.len() > 1 {
                errors.push(ConfigLoadError::Diagnostic(
                    ConfigConflict::new(dir, config_files).into(),
                ));
                continue;
            }

            match config_files.into_iter().next() {
                Some(DiscoveredConfigFile::Json(path) | DiscoveredConfigFile::Jsonc(path)) => {
                    match Self::load(path.as_path()) {
                        Ok(config) => configs.push(config),
                        Err(e) => errors.push(e),
                    }
                }
                Some(DiscoveredConfigFile::Js(path) | DiscoveredConfigFile::Vite(path)) => {
                    js_configs.push(path);
                }
                None => {
                    debug_assert!(
                        false,
                        "Expected at least one config file for directory {}",
                        dir.display()
                    );
                }
            }
        }

        match self.load_js_configs(&js_configs) {
            Ok(loaded_js_configs) => {
                configs.extend(loaded_js_configs.into_iter().filter_map(|c| c.config));
            }
            Err(mut js_errors) => {
                errors.append(&mut js_errors);
            }
        }

        let mut built_configs = Vec::new();

        for config in configs {
            let path = config.path.clone();
            let dir = path.parent().unwrap().to_path_buf();
            let ignore_patterns = config.ignore_patterns.clone();
            let is_root_config = root_config_dir
                .and_then(|root| path.parent().map(|parent| parent == root))
                .unwrap_or(false);

            if !is_root_config {
                let options = &config.options;
                if options.type_aware.is_some() {
                    errors.push(ConfigLoadError::Diagnostic(
                        nested_type_aware_not_supported(&path),
                    ));
                    continue;
                }
                if options.type_check.is_some() {
                    errors.push(ConfigLoadError::Diagnostic(
                        nested_type_check_not_supported(&path),
                    ));
                    continue;
                }
                if options.deny_warnings.is_some() {
                    errors.push(ConfigLoadError::Diagnostic(
                        nested_deny_warnings_not_supported(&path),
                    ));
                    continue;
                }
                if options.max_warnings.is_some() {
                    errors.push(ConfigLoadError::Diagnostic(
                        nested_max_warnings_not_supported(&path),
                    ));
                    continue;
                }
                if options.report_unused_disable_directives.is_some() {
                    errors.push(ConfigLoadError::Diagnostic(
                        nested_report_unused_disable_directives_not_supported(&path),
                    ));
                    continue;
                }
                if options.respect_eslint_disable_directives.is_some() {
                    errors.push(ConfigLoadError::Diagnostic(
                        nested_respect_eslint_disable_directives_not_supported(&path),
                    ));
                    continue;
                }
            }

            let builder = match self.create_config_builder(config) {
                Ok(builder) => builder,
                Err(e) => {
                    errors.push(ConfigLoadError::Build {
                        path,
                        error: e.to_string(),
                    });
                    continue;
                }
            };

            let extended_paths = builder.extended_paths.clone();

            match builder
                .build(self.external_plugin_store)
                .map_err(|e| ConfigLoadError::Build {
                    path: path.clone(),
                    error: e.to_string(),
                }) {
                Ok(config) => built_configs.push(LoadedConfig {
                    dir,
                    config,
                    ignore_patterns,
                    extended_paths,
                }),
                Err(e) => errors.push(e),
            }
        }

        (built_configs, errors)
    }

    pub(crate) fn load_discovered_with_root_dir(
        &mut self,
        root_dir: &Path,
        configs: impl IntoIterator<Item = DiscoveredConfigFile>,
    ) -> (Vec<LoadedConfig>, Vec<ConfigLoadError>) {
        self.load_many(configs, Some(root_dir))
    }

    /// Try to load config from a specific directory.
    ///
    /// Checks the names from [`config_discovery`].
    ///
    /// Returns `Ok(Some(config))` if found, `Ok(None)` if not found, or `Err` on error.
    fn try_load_config_from_dir(
        &self,
        discovery: &ConfigDiscovery,
        dir: &Path,
    ) -> Result<Option<Oxlintrc>, OxcDiagnostic> {
        let config_file = discovery
            .find_unique_config(dir)
            .map_err(OxcDiagnostic::from)?;

        match config_file {
            Some(DiscoveredConfigFile::Json(path) | DiscoveredConfigFile::Jsonc(path)) => {
                Oxlintrc::from_file(&path).map(Some)
            }
            Some(DiscoveredConfigFile::Js(path)) => {
                let config = self.load_root_js_config(&path)?;
                debug_assert!(
                    config.is_some(),
                    "oxlint JS/TS config should always return a config"
                );
                Ok(config)
            }
            Some(DiscoveredConfigFile::Vite(path)) => self.load_root_js_config(&path),
            None => Ok(None),
        }
    }

    /// Load root config by searching up parent directories.
    ///
    /// It searches from the current directory up to parent directories to find a config file.
    ///
    /// # Arguments
    /// * `cwd` - Current working directory (workspace root for LSP)
    /// * `config_path` - Optional explicit path to the root config file
    ///
    /// # Returns
    /// The first config found when searching up the directory tree, or default if none found.
    pub(crate) fn load_root_config(
        &self,
        cwd: &Path,
        config_path: Option<&PathBuf>,
    ) -> Result<Oxlintrc, OxcDiagnostic> {
        // If an explicit config path is provided, use it directly
        if let Some(config_path) = config_path {
            return self.load_explicit_config(cwd, config_path);
        }

        // Search up the directory tree for a config file
        let mut current = Some(cwd);
        while let Some(dir) = current {
            if let Some(config) = self.try_load_config_from_dir(&config_discovery(), dir)? {
                return Ok(config);
            }
            // Move to parent directory
            current = dir.parent();
        }

        // No config found in any ancestor directory
        Ok(Oxlintrc::default())
    }

    /// Load an explicitly specified config file (via `--config`).
    /// For JS/TS configs, `None` from JS side (e.g., vite.config.ts without `.lint`) is an error.
    fn load_explicit_config(
        &self,
        cwd: &Path,
        config_path: &Path,
    ) -> Result<Oxlintrc, OxcDiagnostic> {
        // Normalize away `.`/`..` components:
        // this path (config's parent directory) becomes the root for `ignorePatterns` matching,
        // which is compared against the (normalized) lint target paths as a literal prefix.
        // If a root containing `..`, it never matches.
        let full_path = normalize_path(cwd.join(config_path));
        if is_js_config_path(&full_path) {
            return self.load_root_js_config(&full_path)?.ok_or_else(|| {
                OxcDiagnostic::error(format!(
                    "Expected a `lint` field in the default export of {}",
                    full_path.display()
                ))
            });
        }
        Oxlintrc::from_file(&full_path)
    }

    /// Load a single JS/TS config file. Returns `Ok(None)` when JS side signals "skip"
    /// (e.g., vite.config.ts without `.lint` field).
    fn load_root_js_config(&self, path: &Path) -> Result<Option<Oxlintrc>, OxcDiagnostic> {
        match self.load_js_configs(&[path.to_path_buf()]) {
            Ok(mut results) => Ok(results.pop().and_then(|r| r.config)),
            Err(errors) => {
                if let Some(first) = errors.into_iter().next() {
                    match first {
                        ConfigLoadError::JsConfigFileFoundButJsRuntimeNotAvailable => {
                            Err(js_config_not_supported_diagnostic(path))
                        }
                        ConfigLoadError::Diagnostic(diag) => Err(diag),
                        // `load_js_configs` only returns the two variants above, but keep this
                        // resilient if that changes.
                        ConfigLoadError::Parse { error, .. } => Err(error),
                        ConfigLoadError::Build { error, .. } => Err(OxcDiagnostic::error(error)),
                    }
                } else {
                    Err(OxcDiagnostic::error(
                        "Failed to load JavaScript/TypeScript config.",
                    ))
                }
            }
        }
    }

    /// Load root and nested configs, then prepare the root configuration builder.
    ///
    /// This is the main entry point for CLI config loading. It first loads the root
    /// `oxlintrc` configuration, then optionally discovers and loads nested configs
    /// by walking up from each file path's directory. Finally, it applies CLI plugin
    /// overrides and prepares the root configuration builder.
    ///
    /// # Arguments
    /// * `cwd` - Current working directory for resolving relative paths
    /// * `config_path` - Optional explicit path to the root config file
    /// * `paths` - File paths to lint (used for discovering nested configs)
    /// * `search_for_nested_configs` - Whether to discover nested configs in ancestor directories
    /// * `enable_plugins` - CLI plugin overrides to apply to the root config
    ///
    /// # Errors
    /// Returns [`CliConfigLoadError::RootConfig`] if the root config fails to load,
    /// [`CliConfigLoadError::NestedConfigs`] if any nested config fails to load,
    /// or [`CliConfigLoadError::RootConfigBuild`] if the root builder cannot be prepared.
    pub fn load_root_and_nested(
        &mut self,
        cwd: &Path,
        config_path: Option<&PathBuf>,
        paths: &[Arc<OsStr>],
        search_for_nested_configs: bool,
        enable_plugins: &EnablePlugins,
    ) -> Result<LoadedConfigs, CliConfigLoadError> {
        let mut oxlintrc = match self.load_root_config(cwd, config_path) {
            Ok(config) => config,
            Err(err) => return Err(CliConfigLoadError::RootConfig(err)),
        };

        let configs = if search_for_nested_configs {
            // Discover config files by walking up from each file's directory
            let (discovered_configs, conflicts) = discover_configs_in_ancestors(
                paths.iter().map(|path| Path::new(path.as_ref())),
                &oxlintrc.path,
            );

            let (configs, mut errors) = self.load_many(discovered_configs, Some(cwd));

            // Propagate upstream conflicts as load errors alongside parse/build failures.
            for conflict in conflicts {
                errors.push(ConfigLoadError::Diagnostic(conflict.into()));
            }

            // Fail if any config failed (CLI requires all configs to be valid)
            if !errors.is_empty() {
                return Err(CliConfigLoadError::NestedConfigs(errors));
            }

            configs
        } else {
            Vec::new()
        };

        // Convert loaded configs to nested config format
        let mut nested_ignore_patterns = Vec::with_capacity(configs.len());
        let nested_configs = build_nested_configs(configs, &mut nested_ignore_patterns, None);

        materialize_default_plugins(&mut oxlintrc);
        let mut plugins = oxlintrc.plugins.unwrap_or_default();
        enable_plugins.apply_overrides(&mut plugins);
        oxlintrc.plugins = Some(plugins);

        let root_builder = self
            .create_config_builder(oxlintrc.clone())
            .map_err(CliConfigLoadError::RootConfigBuild)?;

        Ok(LoadedConfigs {
            root: oxlintrc,
            root_builder,
            nested: nested_configs,
            nested_ignore_patterns,
        })
    }
}

/// Build a map of directory paths to their effective configurations.
///
/// Processes a list of loaded configs and organizes them into a hashmap keyed by
/// directory path. Also collects ignore patterns and optionally tracks extended paths.
///
/// # Arguments
/// * `configs` - Successfully loaded configurations to process
/// * `nested_ignore_patterns` - Output: populated with (ignore_patterns, directory) tuples
/// * `extended_paths` - Optional set to collect paths from `extends` directives.
///   Pass `Some` when tracking extended configs for file watching (LSP), `None` otherwise (CLI).
pub fn build_nested_configs(
    configs: Vec<LoadedConfig>,
    nested_ignore_patterns: &mut Vec<(Vec<String>, PathBuf)>,
    mut extended_paths: Option<&mut FxHashSet<PathBuf>>,
) -> FxHashMap<PathBuf, Config> {
    let mut nested_configs =
        FxHashMap::<PathBuf, Config>::with_capacity_and_hasher(configs.len(), FxBuildHasher);

    for loaded in configs {
        nested_ignore_patterns.push((loaded.ignore_patterns, loaded.dir.clone()));
        if let Some(extended_paths) = extended_paths.as_deref_mut() {
            extended_paths.extend(loaded.extended_paths);
        }
        nested_configs.insert(loaded.dir, loaded.config);
    }

    nested_configs
}

fn js_config_not_supported_diagnostic(path: &Path) -> OxcDiagnostic {
    OxcDiagnostic::error(format!(
        "JavaScript/TypeScript config file ({}) found but JS runtime not available.",
        path.to_string_lossy().cow_replace('\\', "/")
    ))
    .with_help("Run oxlint via the npm package, or use JSON config files (.oxlintrc.json or .oxlintrc.jsonc).")
}

fn nested_type_aware_not_supported(path: &Path) -> OxcDiagnostic {
    OxcDiagnostic::error(format!(
        "The `options.typeAware` option is only supported in the root config, but it was found in {}.",
        path.display()
    ))
    .with_help("Move `options.typeAware` to the root configuration file.")
}

fn nested_type_check_not_supported(path: &Path) -> OxcDiagnostic {
    OxcDiagnostic::error(format!(
        "The `options.typeCheck` option is only supported in the root config, but it was found in {}.",
        path.display()
    ))
    .with_help("Move `options.typeCheck` to the root configuration file.")
}

fn nested_deny_warnings_not_supported(path: &Path) -> OxcDiagnostic {
    OxcDiagnostic::error(format!(
        "The `options.denyWarnings` option is only supported in the root config, but it was found in {}.",
        path.display()
    ))
    .with_help("Move `options.denyWarnings` to the root configuration file.")
}

fn nested_max_warnings_not_supported(path: &Path) -> OxcDiagnostic {
    OxcDiagnostic::error(format!(
        "The `options.maxWarnings` option is only supported in the root config, but it was found in {}.",
        path.display()
    ))
    .with_help("Move `options.maxWarnings` to the root configuration file.")
}

fn nested_report_unused_disable_directives_not_supported(path: &Path) -> OxcDiagnostic {
    OxcDiagnostic::error(format!(
        "The `options.reportUnusedDisableDirectives` option is only supported in the root config, but it was found in {}.",
        path.display()
    ))
    .with_help("Move `options.reportUnusedDisableDirectives` to the root configuration file.")
}

fn nested_respect_eslint_disable_directives_not_supported(path: &Path) -> OxcDiagnostic {
    OxcDiagnostic::error(format!(
        "The `options.respectEslintDisableDirectives` option is only supported in the root config, but it was found in {}.",
        path.display()
    ))
    .with_help("Move `options.respectEslintDisableDirectives` to the root configuration file.")
}
