/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::HashMap;
use std::collections::HashSet;
use std::ffi::OsStr;
use std::hash::Hash;
use std::hash::Hasher;
use std::path::Component;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::LazyLock;
use std::sync::Mutex;
use std::sync::OnceLock;
use std::sync::RwLock;

use dupe::Dupe;
use flow_data_structure_wrapper::smol_str::FlowSmolStr;
use flow_parser::file_key::DCTS_EXT;
use flow_parser::file_key::DMTS_EXT;
use flow_parser::file_key::DTS_EXT;
use flow_parser::file_key::FileKey;
use flow_parser::file_key::has_dts_ext;
use regex::Regex;

use crate::options::ModuleSystem;
use crate::path_matcher::PathMatcher;
use crate::path_matcher::RootedGlob;
use crate::sys_utils::normalize_filename_dir_sep;

// Sharded cache for std::fs::canonicalize() to avoid kernel dcache lock contention
// when many threads call realpath concurrently.
const CANONICALIZE_CACHE_SHARDS: usize = 128;

struct CanonicalizeCache {
    shards: [Mutex<HashMap<PathBuf, Option<PathBuf>>>; CANONICALIZE_CACHE_SHARDS],
}

impl CanonicalizeCache {
    fn new() -> Self {
        Self {
            shards: std::array::from_fn(|_| Mutex::new(HashMap::new())),
        }
    }

    fn get_or_insert(&self, path: &Path) -> std::io::Result<PathBuf> {
        let mut hasher = std::hash::DefaultHasher::new();
        path.hash(&mut hasher);
        let shard_idx = (hasher.finish() as usize) % CANONICALIZE_CACHE_SHARDS;

        let mut shard = self.shards[shard_idx].lock().unwrap();
        if let Some(cached) = shard.get(path) {
            match cached {
                Some(p) => Ok(p.clone()),
                None => Err(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "cached canonicalize failure",
                )),
            }
        } else {
            // Use `dunce::canonicalize` instead of `std::fs::canonicalize`: on
            // Windows the latter returns a `\\?\` verbatim path, whose `?` is an
            // illegal filename character once the root is escaped into derived
            // paths (e.g. the server lock file), causing spurious "server already
            // running" failures. `dunce` strips the prefix when it is safe to do
            // so and is a passthrough to std on other platforms.
            let result = dunce::canonicalize(path);
            let cached_value = result.as_ref().ok().cloned();
            shard.insert(path.to_path_buf(), cached_value);
            result
        }
    }

    fn clear(&self) {
        for shard in &self.shards {
            shard.lock().unwrap().clear();
        }
    }
}

static CANONICALIZE_CACHE: OnceLock<CanonicalizeCache> = OnceLock::new();

/// Cached version of std::fs::canonicalize(). Thread-safe, uses sharded locking.
pub fn cached_canonicalize(path: &Path) -> std::io::Result<PathBuf> {
    CANONICALIZE_CACHE
        .get_or_init(CanonicalizeCache::new)
        .get_or_insert(path)
}

/// Makes [`cached_canonicalize`] ask the file system again, for when symlinks may have changed.
pub fn clear_canonicalize_cache() {
    CANONICALIZE_CACHE
        .get_or_init(CanonicalizeCache::new)
        .clear();
}

/// Whether the crawl reports the file at `path` by that path. It reports a file reached through a
/// symlink, or under `node_modules`, by its real path.
pub fn is_crawled_path(root: &Path, path: &Path) -> bool {
    let is_symlink =
        std::fs::symlink_metadata(path).is_ok_and(|metadata| metadata.file_type().is_symlink());
    !should_canonicalize_discovered_entry(path, is_symlink, Some(root), &mut HashMap::new())
        || dunce::canonicalize(path).is_ok_and(|real| real == path)
}

fn resolved_path<'a>(original: &'a str, resolved: &Path) -> Cow<'a, str> {
    let Some(resolved) = resolved.to_str() else {
        return Cow::Borrowed(original);
    };
    if resolved == original {
        Cow::Borrowed(original)
    } else {
        Cow::Owned(resolved.to_string())
    }
}

/// Canonicalizes a path, returning the original string when no UTF-8 result is available.
pub fn canonicalize_path(path: &str) -> Cow<'_, str> {
    match cached_canonicalize(Path::new(path)) {
        Ok(resolved) => resolved_path(path, &resolved),
        Err(_) => Cow::Borrowed(path),
    }
}

// utilities for supported filenames

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LibDirKind {
    Prelude,
    Flowlib,
    FlowlibWithoutReact,
    FlowlibWithLibDomDts,
    Tslib,
}

#[derive(Debug, Clone)]
pub struct LibDir {
    kind: LibDirKind,
    path: PathBuf,
    canonical_path: OnceLock<Option<PathBuf>>,
}

impl PartialEq for LibDir {
    fn eq(&self, other: &Self) -> bool {
        self.kind == other.kind && self.path == other.path
    }
}

impl Eq for LibDir {}

impl LibDir {
    pub fn new(kind: LibDirKind, path: PathBuf) -> Self {
        Self {
            kind,
            path,
            canonical_path: OnceLock::new(),
        }
    }

    pub fn kind(&self) -> LibDirKind {
        self.kind
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn contains(&self, path: &Path) -> bool {
        if path.starts_with(&self.path) {
            return true;
        }
        self.canonical_path
            .get_or_init(|| match dunce::canonicalize(&self.path) {
                Ok(canonical) if canonical != self.path => Some(canonical),
                Ok(_) | Err(_) => None,
            })
            .as_ref()
            .is_some_and(|canonical| path.starts_with(canonical))
    }
}
#[derive(Debug, Clone)]
pub struct IgnorePattern {
    pub negated: bool,
    pub backup: Option<String>,
    pub matcher: RootedGlob,
}

#[derive(Debug, Clone)]
pub struct UntypedPattern {
    pub negated: bool,
    pub matcher: RootedGlob,
}

#[derive(Debug, Clone)]
pub struct FileOptions {
    pub default_lib_dir: Option<LibDir>,
    /// The files of `default_lib_dir`, in the order the builtin libraries are merged.
    pub default_lib_files: Vec<FlowSmolStr>,
    pub ignores: Vec<IgnorePattern>,
    pub untyped: Vec<UntypedPattern>,
    pub declarations: Vec<(String, Regex)>,
    pub implicitly_include_root: bool,
    pub includes: PathMatcher,
    pub haste_paths_excludes: Vec<Regex>,
    pub haste_paths_includes: Vec<Regex>,
    pub lib_paths: Vec<PathBuf>,
    pub module_declaration_dirnames: Vec<String>,
    pub module_file_exts: Vec<FlowSmolStr>,
    pub module_resource_exts: HashSet<FlowSmolStr>,
    pub multi_platform: bool,
    pub multi_platform_extensions: Vec<FlowSmolStr>,
    pub multi_platform_extension_group_mapping: Vec<(FlowSmolStr, Vec<FlowSmolStr>)>,
    pub node_resolver_dirnames: Vec<String>,
    pub typescript_library_definition_support_includes: Vec<RootedGlob>,
}

impl Default for FileOptions {
    fn default() -> Self {
        Self {
            default_lib_dir: None,
            default_lib_files: Vec::new(),
            ignores: Vec::new(),
            untyped: Vec::new(),
            declarations: Vec::new(),
            implicitly_include_root: true,
            includes: PathMatcher::empty(),
            haste_paths_excludes: Vec::new(),
            haste_paths_includes: Vec::new(),
            lib_paths: Vec::new(),
            module_declaration_dirnames: Vec::new(),
            module_file_exts: Vec::new(),
            module_resource_exts: HashSet::new(),
            multi_platform: false,
            multi_platform_extensions: Vec::new(),
            multi_platform_extension_group_mapping: Vec::new(),
            node_resolver_dirnames: vec!["node_modules".to_string()],
            typescript_library_definition_support_includes: Vec::new(),
        }
    }
}

// During node module resolution, we need to look for node_modules/ directories
// as we walk up the path. But checking each directory for them would be expensive.
// So instead we memorize which directories contain node_modules/ directories.
//
// This is complicated by the node_resolver_dirnames option, which means
// node_modules/ directories might go by other names. So we need to keep track
// of which directories contain node_modules/ directories and which aliases we've
// seen
#[allow(non_upper_case_globals)]
pub static node_modules_containers: LazyLock<RwLock<BTreeMap<FlowSmolStr, BTreeSet<FlowSmolStr>>>> =
    LazyLock::new(|| RwLock::new(BTreeMap::new()));

/// Records the node_modules directories under `root` that contain any of `paths`, as the crawl
/// does for the directories it walks.
pub fn add_node_modules_containers(
    options: &FileOptions,
    root: &Path,
    paths: impl IntoIterator<Item = String>,
) {
    let mut containers = node_modules_containers.write().unwrap();
    for path in paths {
        for dir in Path::new(&path).ancestors().skip(1) {
            if !dir.starts_with(root) {
                break;
            }
            if let (Some(container), Some(dirname)) = (dir.parent(), dir.file_name())
                && is_node_module(options, &dir.to_string_lossy())
            {
                containers
                    .entry(FlowSmolStr::new(container.to_string_lossy()))
                    .or_default()
                    .insert(FlowSmolStr::new(dirname.to_string_lossy()));
            }
        }
    }
}

#[derive(Debug)]
pub struct SymlinkMap {
    building_paths: Mutex<Option<HashMap<PathBuf, PathBuf>>>,
    complete_paths: OnceLock<HashMap<PathBuf, PathBuf>>,
}

impl Default for SymlinkMap {
    fn default() -> Self {
        Self {
            building_paths: Mutex::new(Some(HashMap::new())),
            complete_paths: OnceLock::new(),
        }
    }
}

impl SymlinkMap {
    fn insert(&self, path: PathBuf, real_path: PathBuf) {
        self.building_paths
            .lock()
            .expect("symlink map lock should not be poisoned")
            .as_mut()
            .expect("paths cannot be inserted after the map is complete")
            .insert(path, real_path);
    }

    pub fn mark_complete(&self) {
        let paths = self
            .building_paths
            .lock()
            .expect("symlink map lock should not be poisoned")
            .take()
            .expect("symlink map should only be completed once");
        self.complete_paths
            .set(paths)
            .expect("symlink map should only be completed once");
    }

    pub fn is_complete(&self) -> bool {
        self.complete_paths.get().is_some()
    }

    /// Returns `None` when the map is not complete (e.g. not a full init run).
    pub fn try_resolve<'a>(&self, normalized_path: &'a str) -> Option<Cow<'a, str>> {
        let paths = self.complete_paths.get()?;
        let mut path = Cow::Borrowed(Path::new(normalized_path));
        // A path can be under a directory symlink the crawl didn't follow. Each step resolves part
        // of the rest of the path, so there's at most one per component, even if a stale
        // canonicalization made the map cycle.
        for _ in Path::new(normalized_path).components() {
            let Some((link, real_path)) = path.ancestors().find_map(|dir| paths.get_key_value(dir))
            else {
                break;
            };
            let rest = path
                .strip_prefix(link)
                .expect("a path should start with its ancestor");
            path = Cow::Owned(if rest.as_os_str().is_empty() {
                real_path.clone()
            } else {
                real_path.join(rest)
            });
        }
        Some(resolved_path(normalized_path, &path))
    }
}

pub fn lexically_normalize_path(path: &str) -> Cow<'_, str> {
    if !path
        .split(&['/', '\\'][..])
        .any(|component| component == "." || component == "..")
    {
        return Cow::Borrowed(path);
    }

    let mut normalized = PathBuf::new();
    for component in Path::new(path).components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            component => normalized.push(component),
        }
    }
    resolved_path(path, &normalized)
}

pub const GLOBAL_FILE_NAME: &str = "(global)";
pub const FLOW_EXT: &str = ".flow";

pub fn has_flow_ext(file: &FileKey) -> bool {
    file.check_suffix(FLOW_EXT)
}

pub fn chop_flow_ext(file: &FileKey) -> FileKey {
    if has_flow_ext(file) {
        file.chop_suffix(FLOW_EXT)
    } else {
        file.dupe()
    }
}

pub fn has_ts_ext(file: &FileKey) -> bool {
    file.check_suffix(".ts")
        || file.check_suffix(".tsx")
        || file.check_suffix(".mts")
        || file.check_suffix(".cts")
}

pub fn js_to_dts(path: &str) -> Option<String> {
    if let Some(stem) = path
        .strip_suffix(".js")
        .or_else(|| path.strip_suffix(".jsx"))
    {
        Some(format!("{}{}", stem, DTS_EXT))
    } else if let Some(stem) = path.strip_suffix(".mjs") {
        Some(format!("{}{}", stem, DMTS_EXT))
    } else {
        path.strip_suffix(".cjs")
            .map(|stem| format!("{}{}", stem, DCTS_EXT))
    }
}

/// Maps a TypeScript source extension (`.ts`, `.tsx`, `.mts`, `.cts`) to its declaration
/// counterpart (`.d.ts`, `.d.mts`, `.d.cts`), returning `None` for declaration files themselves.
pub fn ts_to_dts(path: &str) -> Option<String> {
    if path.ends_with(DTS_EXT) || path.ends_with(DMTS_EXT) || path.ends_with(DCTS_EXT) {
        return None;
    }
    if let Some(stem) = path
        .strip_suffix(".ts")
        .or_else(|| path.strip_suffix(".tsx"))
    {
        Some(format!("{}{}", stem, DTS_EXT))
    } else if let Some(stem) = path.strip_suffix(".mts") {
        Some(format!("{}{}", stem, DMTS_EXT))
    } else {
        path.strip_suffix(".cts")
            .map(|stem| format!("{}{}", stem, DCTS_EXT))
    }
}

/// The `.js` file that the TypeScript declaration file `X.d.ts` declares, `X.js`.
pub fn dts_to_js(file: &FileKey) -> Option<FileKey> {
    file.check_suffix(DTS_EXT)
        .then(|| file.chop_suffix(DTS_EXT).with_suffix(".js"))
}

pub fn has_declaration_ext(file: &FileKey) -> bool {
    has_flow_ext(file)
}

pub fn chop_declaration_ext(file: &FileKey) -> FileKey {
    if has_flow_ext(file) {
        chop_flow_ext(file)
    } else {
        file.dupe()
    }
}

/// A Haste declaration file takes precedence over the `.js` file it declares, whose Haste module
/// it provides: `X.js.flow` and the TypeScript declaration file `X.d.ts` both declare `X.js`.
pub fn has_haste_declaration_ext(file: &FileKey) -> bool {
    has_declaration_ext(file) || dts_to_js(file).is_some()
}

pub fn chop_haste_declaration_ext(file: &FileKey) -> FileKey {
    dts_to_js(file).unwrap_or_else(|| chop_declaration_ext(file))
}

pub fn is_prefix(prefix: &str, path: &str) -> bool {
    if prefix.ends_with(std::path::MAIN_SEPARATOR) {
        return path.starts_with(prefix);
    }
    if path == prefix {
        return true;
    }
    if let Some(rest) = path.strip_prefix(prefix) {
        return rest.starts_with(std::path::MAIN_SEPARATOR);
    }
    false
}

/// Like `is_prefix` but always uses '/' as the separator. Use this when
/// comparing against File_key suffixes, which are always '/'-based for saved
/// state portability, even on Windows.
pub fn is_file_key_prefix(prefix: &str, suffix: &str) -> bool {
    if suffix == prefix {
        return true;
    }
    let prefix_with_sep = if prefix.ends_with('/') {
        prefix.to_string()
    } else {
        format!("{}/", prefix)
    };
    suffix.starts_with(&prefix_with_sep)
}

pub fn haste_name_opt(options: &FileOptions, file: &FileKey) -> Option<String> {
    fn is_valid_haste_char(c: char) -> bool {
        c.is_ascii_alphanumeric() || c == '$' || c == '_' || c == '.' || c == '-'
    }

    fn extract_haste_name(normalized_file_name: &str) -> String {
        use std::path::Path;

        // Get basename
        let basename = Path::new(normalized_file_name)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(normalized_file_name);

        // Chop .flow suffix if present
        let without_flow = basename.strip_suffix(".flow").unwrap_or(basename);

        // Chop .js suffix if present
        match without_flow.strip_suffix(".js") {
            None => normalized_file_name.to_string(),
            Some(name) => {
                // Validate all characters
                if !name.is_empty() && name.chars().all(is_valid_haste_char) {
                    name.to_string()
                } else {
                    normalized_file_name.to_string()
                }
            }
        }
    }

    // Standardize \ to / in path for Windows
    let abs_path = file.to_absolute();
    let normalized_file_name = normalize_filename_dir_sep(&abs_path);

    let matches_includes = options
        .haste_paths_includes
        .iter()
        .any(|r| r.is_match(&normalized_file_name));
    let matches_excludes = options
        .haste_paths_excludes
        .iter()
        .any(|r| r.is_match(&normalized_file_name));

    if matches_includes && !matches_excludes {
        Some(extract_haste_name(&normalized_file_name))
    } else {
        None
    }
}

pub fn grouped_platform_extension_opt<'a>(
    options: &'a FileOptions,
    filename: &str,
) -> Option<&'a (FlowSmolStr, Vec<FlowSmolStr>)> {
    options
        .multi_platform_extension_group_mapping
        .iter()
        .find(|(group_ext, _platforms)| {
            options
                .module_file_exts
                .iter()
                .any(|module_ext| filename.ends_with(&format!("{}{}", group_ext, module_ext)))
        })
}

pub fn relative_interface_mref_of_possibly_platform_specific_file(
    options: &FileOptions,
    file: &FileKey,
) -> Option<String> {
    if !options.multi_platform {
        return None;
    }

    options.module_file_exts.iter().find_map(|module_file_ext| {
        if !file.check_suffix(module_file_ext) {
            return None;
        }
        let file_without_module_file_ext = file.chop_suffix(module_file_ext);
        let platform_match = options
            .multi_platform_extensions
            .iter()
            .find_map(|platform_ext| {
                if file_without_module_file_ext.check_suffix(platform_ext) {
                    let base_file = file_without_module_file_ext.chop_suffix(platform_ext);
                    let base = base_file.as_str();
                    let basename = std::path::Path::new(base)
                        .file_name()
                        .and_then(|s| s.to_str())?;
                    Some(format!("./{}.js", basename))
                } else {
                    None
                }
            });

        if platform_match.is_some() {
            return platform_match;
        }
        if let Some((group_ext, _)) = grouped_platform_extension_opt(options, file.as_str()) {
            let base_file = file_without_module_file_ext.chop_suffix(group_ext);
            let base = base_file.as_str();
            let basename = std::path::Path::new(base)
                .file_name()
                .and_then(|s| s.to_str())?;
            Some(format!("./{}.js", basename))
        } else {
            None
        }
    })
}

pub fn platform_specific_extensions_and_indices_opt(
    options: &FileOptions,
    filename: &str,
) -> Option<Vec<(usize, FlowSmolStr)>> {
    let single_match =
        options
            .multi_platform_extensions
            .iter()
            .enumerate()
            .find_map(|(idx, platform_ext)| {
                if options.module_file_exts.iter().any(|module_ext| {
                    filename.ends_with(&format!("{}{}", platform_ext, module_ext))
                }) {
                    Some((idx, platform_ext.dupe()))
                } else {
                    None
                }
            });

    if let Some(result) = single_match {
        return Some(vec![result]);
    }

    if let Some((_group_ext, platforms)) = grouped_platform_extension_opt(options, filename) {
        Some(
            platforms
                .iter()
                .filter_map(|p| {
                    let ext = FlowSmolStr::from(format!(".{}", p));
                    options
                        .multi_platform_extensions
                        .iter()
                        .position(|e| e == &ext)
                        .map(|idx| (idx, ext))
                })
                .collect(),
        )
    } else {
        None
    }
}

pub fn chop_platform_suffix_for_file(options: &FileOptions, file: &FileKey) -> FileKey {
    let platform_extensions: Vec<FlowSmolStr> = options
        .multi_platform_extensions
        .iter()
        .chain(
            options
                .multi_platform_extension_group_mapping
                .iter()
                .map(|(ext, _)| ext),
        )
        .cloned()
        .collect();

    platform_extensions
        .into_iter()
        .find_map(|platform_ext| {
            options.module_file_exts.iter().find_map(|module_ext| {
                let ext = format!("{}{}", platform_ext, module_ext);
                if file.check_suffix(&ext) {
                    let chopped = file.chop_suffix(&ext);
                    Some(chopped.with_suffix(module_ext))
                } else {
                    None
                }
            })
        })
        .unwrap_or_else(|| file.dupe())
}

pub fn chop_platform_suffix_for_haste_module(options: &FileOptions, module_name: &str) -> String {
    let platform_extensions: Vec<FlowSmolStr> = options
        .multi_platform_extensions
        .iter()
        .chain(
            options
                .multi_platform_extension_group_mapping
                .iter()
                .map(|(ext, _)| ext),
        )
        .cloned()
        .collect();

    platform_extensions
        .into_iter()
        .find_map(|platform_ext| module_name.strip_suffix(platform_ext.as_str()))
        .unwrap_or(module_name)
        .to_owned()
}

pub fn is_json_file(filename: &str) -> bool {
    if let Some(ext) = Path::new(filename).extension() {
        ext == "json"
    } else {
        false
    }
}

// This is the set of file extensions which we watch for changes
pub fn get_all_watched_extensions(options: &FileOptions) -> HashSet<String> {
    let mut result: HashSet<_> = options
        .module_file_exts
        .iter()
        .map(|s| s.as_str().to_owned())
        .collect();
    result.extend(
        options
            .module_resource_exts
            .iter()
            .map(|s| s.as_str().to_owned()),
    );
    result
}

pub fn is_valid_path(options: &FileOptions, path: &str) -> bool {
    // Given a file foo.bar.baz.bat, checks the extensions .bat, .baz.bat, and .bar.baz.bat
    fn check_ext(options: &FileOptions, basename: &str) -> bool {
        let basename = basename.strip_suffix(FLOW_EXT).unwrap_or(basename);
        basename.match_indices('.').rev().any(|(idx, _)| {
            if idx == 0 {
                return false;
            }
            let ext = &basename[idx..];
            options.module_file_exts.iter().any(|e| e.as_str() == ext)
                || options.module_resource_exts.contains(ext)
        })
    }

    let Some(basename) = Path::new(path).file_name().and_then(|s| s.to_str()) else {
        return false;
    };
    if basename.starts_with('.') && !is_json_file(basename) {
        return false;
    }
    if has_dts_ext(path) && !is_included_typescript_library_definition(options, path) {
        return false;
    }
    check_ext(options, basename) || basename == "package.json"
}

pub fn is_node_module(options: &FileOptions, path: &str) -> bool {
    let basename = Path::new(path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string();
    options.node_resolver_dirnames.contains(&basename)
}

pub fn is_flow_file(options: &FileOptions, path: &str) -> bool {
    is_valid_path(options, path) && !Path::new(path).is_dir()
}

pub fn make_path_absolute(root: &Path, path_str: &str) -> PathBuf {
    let path = Path::new(path_str);
    let joined = if path.is_relative() {
        root.join(path)
    } else {
        PathBuf::from(path)
    };
    cached_canonicalize(&joined).unwrap_or(joined)
}

pub static ABSOLUTE_PATH_REGEXP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(/|[A-Za-z]:[/\\])").unwrap());

pub const PROJECT_ROOT_TOKEN: &str = "<PROJECT_ROOT>";
pub const BUILTIN_ROOT_TOKEN: &str = "<BUILTINS>";
fn can_prune_dir(options: &FileOptions) -> bool {
    options
        .ignores
        .iter()
        .all(|pattern| !pattern.negated && pattern.matcher.supports_directory_pruning())
}

pub fn is_in_flowlib(options: &FileOptions, path: &str) -> bool {
    options
        .default_lib_dir
        .as_ref()
        .is_some_and(|libdir| libdir.contains(Path::new(path)))
}

/// The position of a builtin library file in the order the builtin libraries are merged.
pub fn default_lib_position(options: &FileOptions, path: &str) -> Option<usize> {
    if !is_in_flowlib(options, path) {
        return None;
    }
    let name = Path::new(path).file_name()?;
    options
        .default_lib_files
        .iter()
        .position(|file| OsStr::new(file.as_str()) == name)
}

/// true if a TypeScript library definition is a bundled compiler library or matches an
/// `experimental.typescript_library_definition_support.includes` glob. Without any includes,
/// every library definition is included.
fn is_included_typescript_library_definition(options: &FileOptions, path: &str) -> bool {
    let includes = &options.typescript_library_definition_support_includes;
    includes.is_empty()
        || is_in_flowlib(options, path)
        || includes.iter().any(|pattern| pattern.is_match(path))
}

pub fn ordered_and_unordered_lib_paths(options: &FileOptions) -> Vec<String> {
    let (libs, filter): (Vec<PathBuf>, Box<dyn Fn(&str) -> bool + '_>) =
        match &options.default_lib_dir {
            None => (
                options.lib_paths.clone(),
                Box::new(|path: &str| is_valid_path(options, path)),
            ),
            Some(libdir) => {
                let libs = &options.lib_paths;
                let root = libdir.path().to_path_buf();
                let root_resolved = root.to_string_lossy().to_string();
                let filter: Box<dyn Fn(&str) -> bool + '_> = Box::new(move |path: &str| {
                    is_prefix(&root_resolved, path) || is_valid_path(options, path)
                });
                let mut new_libs = vec![root];
                new_libs.extend(libs.iter().cloned());
                (new_libs, filter)
            }
        };

    let libs: Vec<String> = if libs.is_empty() {
        Vec::new()
    } else {
        libs.iter()
            .flat_map(|lib| {
                let lib_str = lib.to_string_lossy().to_string();
                let filter_prime = |path: &str| -> bool {
                    (path == lib_str || filter(path))
                        && !is_json_file(path)
                        && !is_dynamically_discovered_builtin_ts_libdef(options, path)
                };

                let mut files: std::collections::BTreeSet<String> =
                    std::collections::BTreeSet::new();
                let mut symlink_ancestor_cache = HashMap::new();
                if lib.exists() {
                    for entry in jwalk::WalkDir::new(lib)
                        .skip_hidden(false)
                        .parallelism(jwalk::Parallelism::RayonNewPool(2))
                        .into_iter()
                        .filter_map(|e| e.ok())
                    {
                        let path = entry.path();
                        if entry.file_type().is_dir() {
                            continue;
                        }
                        if !entry.file_type().is_file() {
                            continue;
                        }
                        if should_canonicalize_discovered_entry(
                            &path,
                            entry.path_is_symlink(),
                            None,
                            &mut symlink_ancestor_cache,
                        ) {
                            if let Ok(real_path) = cached_canonicalize(&path) {
                                let path_str = real_path.to_string_lossy().to_string();
                                if filter_prime(&path_str) {
                                    files.insert(path_str);
                                }
                            }
                        } else {
                            let path_str = path.to_string_lossy().to_string();
                            if filter_prime(&path_str) {
                                files.insert(path_str);
                            }
                        }
                    }
                }
                // The builtin libraries are merged in the order of their contents list.
                let mut files: Vec<String> = files.into_iter().collect();
                files.sort_by_cached_key(|path| default_lib_position(options, path));
                files
            })
            .collect()
    };

    libs
}

/// The bundled TypeScript/Flow libraries that are external modules. Their `.js` names keep their
/// declarations Flow-strict, and an optional specifier registers the module's exports as a builtin
/// module (such as `"react"`).
const BUILTIN_TS_MODULES: &[(&str, Option<&str>)] = &[
    ("lib.es2025.iterator.js", None),
    ("react.js", Some("react")),
    ("react-jsx-runtime.js", Some("react/jsx-runtime")),
    ("react-jsx-dev-runtime.js", Some("react/jsx-dev-runtime")),
    ("react-compiler-runtime.js", Some("react/compiler-runtime")),
];

pub fn has_builtin_ts_module_name(path: &str) -> bool {
    Path::new(path)
        .file_name()
        .is_some_and(|name| BUILTIN_TS_MODULES.iter().any(|(module, _)| name == *module))
}

pub fn builtin_ts_module_specifier(path: &str) -> Option<&'static str> {
    let name = Path::new(path).file_name()?.to_str()?;
    BUILTIN_TS_MODULES
        .iter()
        .find_map(|(module, specifier)| (*module == name).then_some(*specifier))
        .flatten()
}

pub fn is_builtin_ts_module(options: &FileOptions, path: &str) -> bool {
    has_builtin_ts_module_name(path) && is_in_flowlib(options, path)
}

fn is_dynamically_discovered_builtin_ts_libdef(options: &FileOptions, path: &str) -> bool {
    (has_dts_ext(path) || has_builtin_ts_module_name(path)) && is_in_flowlib(options, path)
}

fn is_configured_lib_file_non_json(options: &FileOptions, path: &str) -> bool {
    if is_in_flowlib(options, path) {
        return !has_dts_ext(path) && !has_builtin_ts_module_name(path);
    }
    if options.lib_paths.is_empty() {
        return false;
    }
    let path_obj = Path::new(path);
    let mut valid_path = None;
    options.lib_paths.iter().any(|lib_path| {
        path_obj.starts_with(lib_path)
            && (path_obj == lib_path
                || *valid_path.get_or_insert_with(|| is_valid_path(options, path)))
    })
}

pub fn is_configured_lib_file(options: &FileOptions, path: &str) -> bool {
    !is_json_file(path) && is_configured_lib_file_non_json(options, path)
}

fn is_matching_regex_path(path: &str, pattern: &str, regex: &Regex, current: bool) -> bool {
    if pattern.starts_with('!') {
        current && !regex.is_match(path)
    } else {
        current || regex.is_match(path)
    }
}

fn is_matching_glob_path(path: &str, negated: bool, matcher: &RootedGlob, current: bool) -> bool {
    if negated {
        current && !matcher.is_match(path)
    } else {
        current || matcher.is_match(path)
    }
}

fn is_matching(path: &str, pattern_list: &[(String, Regex)]) -> bool {
    pattern_list.iter().fold(false, |current, (pattern, rx)| {
        is_matching_regex_path(path, pattern, rx, current)
    })
}

fn is_matching_untyped(path: &str, pattern_list: &[UntypedPattern]) -> bool {
    pattern_list.iter().fold(false, |current, pattern| {
        is_matching_glob_path(path, pattern.negated, &pattern.matcher, current)
    })
}

fn is_matching_ignore(path: &str, pattern_list: &[IgnorePattern]) -> (bool, Option<String>) {
    pattern_list.iter().fold(
        (false, None),
        |(matched_already, current_backup), pattern| {
            let matches =
                is_matching_glob_path(path, pattern.negated, &pattern.matcher, matched_already);
            let new_backup = if matches && current_backup.is_none() {
                pattern.backup.clone()
            } else {
                current_backup
            };
            (matches, new_backup)
        },
    )
}

/// true if a file path matches an `[ignore]` entry in config
pub fn is_ignored(options: &FileOptions, path: &str) -> (bool, Option<String>) {
    // On Windows, the path may use \ instead of /, but let's standardize the
    // ignore regex to use /
    let path = normalize_filename_dir_sep(path);
    is_matching_ignore(&path, &options.ignores)
}

/// true if a file path matches an `[untyped]` entry in config
pub fn is_untyped(options: &FileOptions, path: &str) -> bool {
    // On Windows, the path may use \ instead of /, but let's standardize the
    // ignore glob to use /
    let path = normalize_filename_dir_sep(path);
    is_matching_untyped(&path, &options.untyped)
}

/// true if a file path matches a `[declarations]` entry in config
pub fn is_declaration(options: &FileOptions, path: &str) -> bool {
    // On Windows, the path may use \ instead of /, but let's standardize the
    // ignore regex to use /
    let path = normalize_filename_dir_sep(path);
    is_matching(&path, &options.declarations)
}

/// true if a file path matches an `[include]` path in config
pub fn is_included(options: &FileOptions, f: &str) -> bool {
    options.includes.matches(f)
}

pub fn wanted(options: &FileOptions, include_libdef: bool, path: &str) -> bool {
    let is_lib_file = is_configured_lib_file(options, path);
    if include_libdef {
        !is_ignored(options, path).0
            || is_lib_file
            || is_dynamically_discovered_builtin_ts_libdef(options, path)
    } else {
        !is_ignored(options, path).0 && !is_lib_file
    }
}

// Calls `next` repeatedly until it is resolved, returning a SSet of results
pub fn get_all(next: &mut dyn FnMut() -> Vec<String>) -> BTreeSet<String> {
    let mut accum = BTreeSet::new();
    loop {
        let result = next();
        if result.is_empty() {
            return accum;
        } else {
            for x in result {
                accum.insert(x);
            }
        }
    }
}

pub static DIR_SEP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[/\\]").unwrap());

pub static CURRENT_DIR_NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\.").unwrap());

pub static PARENT_DIR_NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\.\.").unwrap());

pub fn watched_paths(options: &FileOptions) -> Vec<PathBuf> {
    let mut stems = options.includes.stems().to_vec();
    stems.sort();
    // Drop a stem if a previously-kept stem is its ancestor. `dedup_by` calls
    // the closure with `(later, earlier)`; returning true removes the later
    // element.
    stems.dedup_by(|b, a| b.starts_with(&*a));
    stems
}

const MAX_FILES: usize = 1000;

fn has_symlink_ancestor(path: &Path, symlink_ancestor_cache: &mut HashMap<PathBuf, bool>) -> bool {
    fn dir_has_symlink_in_path(
        dir: &Path,
        symlink_ancestor_cache: &mut HashMap<PathBuf, bool>,
    ) -> bool {
        if let Some(result) = symlink_ancestor_cache.get(dir) {
            return *result;
        }

        let parent_has_symlink = dir
            .parent()
            .is_some_and(|parent| dir_has_symlink_in_path(parent, symlink_ancestor_cache));
        let is_symlink = std::fs::symlink_metadata(dir)
            .map(|metadata| metadata.file_type().is_symlink())
            .unwrap_or(false);
        let result = parent_has_symlink || is_symlink;
        symlink_ancestor_cache.insert(dir.to_path_buf(), result);
        result
    }

    path.parent()
        .is_some_and(|parent| dir_has_symlink_in_path(parent, symlink_ancestor_cache))
}

fn has_symlink_ancestor_under_root(
    root: &Path,
    path: &Path,
    symlink_ancestor_cache: &mut HashMap<PathBuf, bool>,
) -> bool {
    fn dir_has_symlink_in_path(
        root: &Path,
        dir: &Path,
        symlink_ancestor_cache: &mut HashMap<PathBuf, bool>,
    ) -> bool {
        if !dir.starts_with(root) {
            return false;
        }
        if let Some(result) = symlink_ancestor_cache.get(dir) {
            return *result;
        }

        let parent_has_symlink = dir != root
            && dir.parent().is_some_and(|parent| {
                dir_has_symlink_in_path(root, parent, symlink_ancestor_cache)
            });
        let is_symlink = dir != root
            && std::fs::symlink_metadata(dir)
                .map(|metadata| metadata.file_type().is_symlink())
                .unwrap_or(false);
        let result = parent_has_symlink || is_symlink;
        symlink_ancestor_cache.insert(dir.to_path_buf(), result);
        result
    }

    path.parent()
        .is_some_and(|parent| dir_has_symlink_in_path(root, parent, symlink_ancestor_cache))
}

fn should_canonicalize_discovered_entry(
    path: &Path,
    path_is_symlink: bool,
    symlink_ancestor_root: Option<&Path>,
    symlink_ancestor_cache: &mut HashMap<PathBuf, bool>,
) -> bool {
    path_is_symlink
        || path
            .components()
            .any(|component| component.as_os_str() == OsStr::new("node_modules"))
        || match symlink_ancestor_root {
            None => has_symlink_ancestor(path, symlink_ancestor_cache),
            Some(root) => has_symlink_ancestor_under_root(root, path, symlink_ancestor_cache),
        }
}

fn wanted_filter(options: &FileOptions, path: &Path, all: bool, include_libdef: bool) -> bool {
    let path_str = path.to_string_lossy();
    all || wanted(options, include_libdef, &path_str)
}

fn is_valid_or_lib_path(options: &FileOptions, path_str: &str, include_libdef: bool) -> bool {
    is_valid_path(options, path_str)
        || (include_libdef && is_dynamically_discovered_builtin_ts_libdef(options, path_str))
        || (include_libdef && is_configured_lib_file(options, path_str))
}

fn realpath_filter(options: &FileOptions, path: &Path, all: bool, include_libdef: bool) -> bool {
    let path_str = path.to_string_lossy();
    is_valid_or_lib_path(options, &path_str, include_libdef)
        && wanted_filter(options, path, all, include_libdef)
}

/// Whether `path` is somewhere the crawl looks: under `subdir` when the crawl is limited to one,
/// and under the root (when it is implicitly included), an `[include]` path or a libdef.
fn path_is_in_crawl_scope(
    options: &FileOptions,
    root: &Path,
    subdir: Option<&Path>,
    path: &Path,
    include_libdef: bool,
) -> bool {
    subdir.is_none_or(|subdir| path.starts_with(subdir))
        && ((options.implicitly_include_root && path.starts_with(root)) || {
            let path_str = path.to_string_lossy();
            is_included(options, &path_str)
                || (include_libdef
                    && is_dynamically_discovered_builtin_ts_libdef(options, &path_str))
                || (include_libdef && is_configured_lib_file(options, &path_str))
        })
}

/// Whether the crawl reports the file at `path`.
fn crawl_path_filter(
    options: &FileOptions,
    root: &Path,
    subdir: Option<&Path>,
    path: &Path,
    all: bool,
    include_libdef: bool,
) -> bool {
    path_is_in_crawl_scope(options, root, subdir, path, include_libdef)
        && realpath_filter(options, path, all, include_libdef)
}

/// A file reached through an in-scope directory link can have a real path outside
/// the project. Its siblings were also visible through that directory.
pub fn linked_parent(options: &FileOptions, root: &Path, file: &FileKey) -> Option<PathBuf> {
    if !file.as_str().starts_with("../") {
        return None;
    }
    let mut path = file.to_path_buf();
    if path_is_in_crawl_scope(options, root, None, &path, true) {
        return None;
    }
    path.pop();
    Some(path)
}

/// Fast pre-filter before touching the filesystem: checks extension validity and crawl scope
/// without running `[ignore]` globs.
pub fn is_lazy_node_module_candidate_path(
    options: &FileOptions,
    root: &Path,
    path: &Path,
    linked: bool,
) -> bool {
    let path_str = path.to_string_lossy();
    is_valid_or_lib_path(options, &path_str, true)
        && (linked || path_is_in_crawl_scope(options, root, None, path, true))
}

/// Apply the crawl filters given a logical path and its already-verified canonical regular-file
/// path.
pub fn lazy_node_module_file_of_real_path(
    options: &FileOptions,
    root: &Path,
    path: &Path,
    real_path: &Path,
    linked: bool,
) -> Option<FileKey> {
    if !is_lazy_node_module_candidate_path(options, root, path, linked)
        || !wanted_filter(options, path, false, true)
        || (real_path != path && !realpath_filter(options, real_path, false, true))
    {
        return None;
    }
    Some(filename_from_string(options, real_path.to_str()?))
}

/// Apply the crawl filters to both the requested path and the canonical heap key.
pub fn lazy_node_module_file(
    options: &FileOptions,
    root: &Path,
    path: &Path,
    linked: bool,
) -> Option<FileKey> {
    if !is_lazy_node_module_candidate_path(options, root, path, linked) {
        return None;
    }
    let Ok(real_path) = cached_canonicalize(path) else {
        return None;
    };
    if !real_path.is_file()
        || !wanted_filter(options, path, false, true)
        || (real_path != path && !realpath_filter(options, &real_path, false, true))
    {
        return None;
    }
    Some(filename_from_string(options, real_path.to_str()?))
}

/// When a resolver directory didn't exist yet, resolution left a phantom on the
/// package manifest, even for a package that will only have an index file.
pub fn package_manifest(options: &FileOptions, file: &FileKey) -> Option<FileKey> {
    let path = file.to_path_buf();
    let dir = path
        .ancestors()
        .skip(1)
        .find(|p| is_node_module(options, &p.to_string_lossy()))?;
    let mut parts = path
        .strip_prefix(dir)
        .expect("directory is an ancestor")
        .iter();
    let first = parts.next()?;
    let mut package = dir.join(first);
    if first.to_str()?.starts_with('@') {
        package.push(parts.next()?);
    }
    if package == path {
        package.set_extension("");
    }
    Some(FileKey::json_file_of_absolute(
        package.join("package.json").to_str()?,
    ))
}

pub fn under_node_modules(options: &FileOptions, root: &Path, path: &Path) -> bool {
    path.strip_prefix(root)
        .unwrap_or(path)
        .components()
        .any(|component| {
            options
                .node_resolver_dirnames
                .iter()
                .any(|name| component.as_os_str() == OsStr::new(name))
        })
}

/// Whether the initial full crawl covers a path, making an absent alias mapping conclusive.
pub fn initial_crawl_covers_path(options: &FileOptions, root: &Path, path: &Path) -> bool {
    path_is_in_crawl_scope(options, root, None, path, true)
        && (wanted_filter(options, path, false, true)
            || has_symlink_ancestor_under_root(root, path, &mut HashMap::new()))
}

// A haste_commonjs package is global, and its name need not match its directory.
// Visit only the manifests at the package boundary, including @scope/package.
fn for_each_package_manifest(dir: &Path, mut visit: impl FnMut(PathBuf)) {
    let Ok(packages) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in packages.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('@') {
            if let Ok(scoped) = std::fs::read_dir(entry.path()) {
                for package in scoped.flatten() {
                    visit(package.path().join("package.json"));
                }
            }
        } else if !name.starts_with('.') {
            visit(entry.path().join("package.json"));
        }
    }
}

/// Creates a "next" function for finding the files in a given FlowConfig root.
/// This means all the files under the root (if the implicit behavior is enabled)
/// and all the included files, minus the ignored files and the libs.
///
/// If `all` is true, ignored files and libs are also returned.
/// If `include_libdef` is true, libdef files are also included.
/// If subdir is set, then we return the subset of files under subdir.
pub fn make_next_files(
    root: &Path,
    subdir: Option<&Path>,
    all: bool,
    sort: bool,
    options: Arc<FileOptions>,
    include_libdef: bool,
    lazy_node_modules: Option<ModuleSystem>,
    symlink_map: Option<&SymlinkMap>,
    mut send_chunked: impl FnMut(Vec<PathBuf>),
) {
    let haste_packages = lazy_node_modules == Some(ModuleSystem::Haste);
    let lazy_node_modules = lazy_node_modules.is_some();
    let node_module_filter = |file: &str| is_node_module(&options, file);

    let starting_point_paths = {
        let mut starting_point_paths: Vec<PathBuf> = if include_libdef {
            let mut paths: Vec<PathBuf> = options
                .default_lib_dir
                .as_ref()
                .map(|libdir| libdir.path().to_path_buf())
                .into_iter()
                .collect();
            paths.extend(options.lib_paths.iter().cloned());
            paths
        } else {
            Vec::new()
        };
        if let Some(subdir) = subdir {
            starting_point_paths.push(subdir.to_path_buf());
        } else {
            starting_point_paths.extend(watched_paths(&options));
        }
        if lazy_node_modules {
            starting_point_paths.retain(|path| {
                !under_node_modules(&options, root, path)
                    || is_in_flowlib(&options, &path.to_string_lossy())
            });
        }
        starting_point_paths.sort();
        starting_point_paths.dedup_by(|b, a| b.starts_with(&*a));
        // Explicit libraries are roots even when installed inside a deferred directory.
        if lazy_node_modules && include_libdef {
            starting_point_paths.extend(
                options
                    .lib_paths
                    .iter()
                    .filter(|p| under_node_modules(&options, root, p))
                    .cloned(),
            );
        }
        starting_point_paths
    };

    let can_prune = can_prune_dir(&options);
    let mut chunk = Vec::new();
    let mut symlink_ancestor_cache = HashMap::new();
    let mut reported_real_paths = HashSet::new();
    for starting_point_path in starting_point_paths {
        let duped_options = options.dupe();
        let root_buf = root.to_path_buf();
        let crawl_root = subdir.unwrap_or(root).to_path_buf();
        for entry in jwalk::WalkDir::new(starting_point_path)
            .skip_hidden(false)
            .sort(sort)
            .follow_links(true)
            .parallelism(jwalk::Parallelism::RayonNewPool(2))
            .process_read_dir(move |_depth, path, _read_dir_state, children| {
                let prunes = |dir: &Path| {
                    can_prune && !wanted_filter(&duped_options, dir, all, include_libdef)
                };
                if prunes(path) {
                    children.clear();
                }
                // Don't follow a symlink to a directory the crawl reads anyway, or to one the walk
                // is already in. Either can close a cycle, e.g. between packages linked into each
                // other's node_modules.
                for entry in children.iter_mut().flatten() {
                    // Keep the directory entry (and hence its container) but never read its children.
                    if lazy_node_modules && entry.read_children.is_some()
                        && is_node_module(&duped_options, &entry.path().to_string_lossy())
                        && !duped_options.lib_paths.iter().any(|lib| entry.path().starts_with(lib))
                    {
                        entry.read_children = None;
                        continue;
                    }
                    if entry.read_children.is_none() || !entry.path_is_symlink() {
                        continue;
                    }
                    let Ok(target) = cached_canonicalize(&entry.path()) else {
                        continue;
                    };
                    // Only under the root does the crawl report what's under a symlink by its real
                    // path.
                    let crawled_directly = entry.parent_path().starts_with(&root_buf)
                        && target.starts_with(&crawl_root)
                        && !(lazy_node_modules && under_node_modules(&duped_options, &root_buf, &target))
                        // The crawl reports everything under the target itself.
                        && (duped_options.implicitly_include_root
                            || duped_options.includes.matches_subtree(&target.to_string_lossy()))
                        // A pruned target is still followed, so the symlinks inside it resolve.
                        && !prunes(&target);
                    if crawled_directly
                        || path
                            .ancestors()
                            .take(entry.depth)
                            .any(|dir| cached_canonicalize(dir).is_ok_and(|dir| dir == target))
                    {
                        entry.read_children = None;
                    }
                }
            })
        {
            let Ok(entry) = entry else {
                continue;
            };
            if entry.file_type().is_dir() {
                let path = entry.path();
                let path_str = path.to_string_lossy();
                if node_module_filter(path_str.as_ref()) {
                    if haste_packages && entry.read_children.is_none() {
                        for_each_package_manifest(&path, |manifest| {
                            if let Some(file) = lazy_node_module_file(&options, root, &manifest, false) {
                                let path = file.to_path_buf();
                                if reported_real_paths.insert(path.clone()) {
                                    chunk.push(path);
                                    if chunk.len() == MAX_FILES {
                                        chunk.reverse();
                                        send_chunked(std::mem::take(&mut chunk));
                                    }
                                }
                            }
                        });
                    }
                    let dirname = Path::new(&*path_str)
                        .parent()
                        .map(|p| p.to_string_lossy().to_string())
                        .unwrap_or_default();
                    let basename = Path::new(&*path_str)
                        .file_name()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_default();
                    let mut containers = node_modules_containers.write().unwrap();
                    containers
                        .entry(FlowSmolStr::new(&dirname))
                        .or_default()
                        .insert(FlowSmolStr::new(&basename));
                }
                // A directory symlink that `process_read_dir` didn't follow.
                if let Some(symlink_map) = symlink_map
                    && entry.path_is_symlink()
                    && entry.read_children.is_none()
                    && let Ok(real_path) = cached_canonicalize(&path)
                {
                    symlink_map.insert(path, real_path);
                }
                continue;
            }
            if !entry.file_type().is_file() {
                continue;
            }
            let path = entry.path();

            if let Some(symlink_map) = symlink_map
                && (entry.path_is_symlink()
                    || has_symlink_ancestor_under_root(root, &path, &mut symlink_ancestor_cache))
                && let Ok(real_path) = cached_canonicalize(&path)
                && real_path != path
            {
                symlink_map.insert(path.clone(), real_path);
            }

            if !crawl_path_filter(&options, root, subdir, &path, all, include_libdef) {
                continue;
            }
            if should_canonicalize_discovered_entry(
                &path,
                entry.path_is_symlink(),
                Some(root),
                &mut symlink_ancestor_cache,
            ) {
                // Note: try_exists() check removed because canonicalize() already
                // verifies the path exists (returns Err for non-existent paths).
                if let Ok(real_path) = cached_canonicalize(&path) {
                    if (path == real_path
                        || realpath_filter(&options, &real_path, all, include_libdef))
                        // The crawl can reach a file through several symlinks.
                        && reported_real_paths.insert(real_path.clone())
                    {
                        chunk.push(real_path);
                        if chunk.len() == MAX_FILES {
                            chunk.reverse();
                            send_chunked(chunk);
                            chunk = Vec::new();
                        }
                    }
                }
            } else {
                chunk.push(path);
                if chunk.len() == MAX_FILES {
                    chunk.reverse();
                    send_chunked(chunk);
                    chunk = Vec::new();
                }
            }
        }
    }
    if !chunk.is_empty() {
        chunk.reverse();
        send_chunked(chunk);
    }
}

pub fn expand_project_root_token(root: &Path, s: &str) -> String {
    let root_str = root.to_string_lossy();
    let root = normalize_filename_dir_sep(&root_str);
    s.replace(PROJECT_ROOT_TOKEN, &root)
}

pub fn expand_project_root_token_as_relative(s: &str) -> String {
    let s = s.replace(PROJECT_ROOT_TOKEN, "");
    let s = if s.starts_with('/') || s.starts_with('\\') {
        s[1..].to_string()
    } else {
        s
    };
    normalize_filename_dir_sep(&s).into_owned()
}

pub fn expand_builtin_root_token(flowlib_dir: &Path, s: &str) -> String {
    let flowlib_str = flowlib_dir.to_string_lossy();
    let flowlib_dir_str = normalize_filename_dir_sep(&flowlib_str);
    s.replace(BUILTIN_ROOT_TOKEN, &flowlib_dir_str)
}

pub fn normalized_concat(dir: &str, file: &str) -> String {
    let path = Path::new(dir).join(file);
    normalize_filename_dir_sep(&path.to_string_lossy()).into_owned()
}

pub fn normalized_root_prefix(root: &Path) -> String {
    let root = format!("{}{}", root.to_string_lossy(), std::path::MAIN_SEPARATOR);
    normalize_filename_dir_sep(&root).into_owned()
}

fn is_windows_root(root: &str) -> bool {
    cfg!(windows)
        && root.len() == 2
        && root.as_bytes()[1] == b':'
        && root.as_bytes()[0].is_ascii_alphabetic()
}

#[cfg(windows)]
fn msys_absolute_path(file: &str) -> Option<String> {
    fn drive_path(rest: &str) -> Option<String> {
        let bytes = rest.as_bytes();
        if bytes.len() == 1 && bytes[0].is_ascii_alphabetic() {
            return Some(format!("{}:/", char::from(bytes[0]).to_ascii_uppercase()));
        }
        if bytes.len() >= 2
            && bytes[0].is_ascii_alphabetic()
            && (bytes[1] == b'/' || bytes[1] == b'\\')
        {
            let drive = char::from(bytes[0]).to_ascii_uppercase();
            return Some(format!("{}:/{}", drive, &rest[2..]));
        }
        None
    }

    let rest = file.strip_prefix('/')?;
    drive_path(rest).or_else(|| rest.strip_prefix("cygdrive/").and_then(drive_path))
}

// Split on both '/' and '\\' to match OCaml behavior
pub fn normalize_path(dir: &str, file: &str) -> String {
    #[cfg(windows)]
    let normalized_file;
    #[cfg(windows)]
    let file = match msys_absolute_path(file) {
        Some(path) => {
            normalized_file = path;
            normalized_file.as_str()
        }
        None => file,
    };

    let parts: Vec<&str> = file.split(&['/', '\\'][..]).collect();
    match parts.as_slice() {
        ["", rest @ ..] if !rest.is_empty() => {
            // /<names> => /<names>
            construct_path(std::path::MAIN_SEPARATOR_STR, rest)
        }
        [root, rest @ ..] if is_windows_root(root) => {
            // c:\<names> => C:\<names>
            let root = root.to_uppercase();
            construct_path(&format!("{}{}", root, std::path::MAIN_SEPARATOR), rest)
        }
        _ => normalize_path_parts(dir, &parts),
    }
}

fn normalize_path_parts(dir: &str, parts: &[&str]) -> String {
    match parts {
        [".", rest @ ..] => {
            // ./<names> => dir/names
            normalize_path_parts(dir, rest)
        }
        ["..", rest @ ..] => {
            // ../<names> => parent(dir)/<names>
            let parent = Path::new(dir)
                .parent()
                .unwrap_or(Path::new(""))
                .to_string_lossy();
            normalize_path_parts(&parent, rest)
        }
        ["", rest @ ..] if !rest.is_empty() => {
            // .//<names> => dir/<names>
            normalize_path_parts(dir, rest)
        }
        _ => {
            // <names> => dir/<names>
            construct_path(dir, parts)
        }
    }
}

pub fn construct_path(dir: &str, parts: &[&str]) -> String {
    parts.iter().fold(dir.to_string(), |acc, part| {
        Path::new(&acc).join(part).to_string_lossy().into_owned()
    })
}

pub fn split_path(path: &str) -> Vec<String> {
    fn split_path_inner(path: &str, acc: &mut Vec<String>) {
        let dir = Path::new(path)
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_string());

        if path == dir {
            // Reached root
            // For relative paths like ".", stop
            if !Path::new(&dir).is_relative() {
                // For absolute paths, add the root
                match acc.first() {
                    // "/" becomes ["/"]
                    None => acc.insert(0, dir),
                    Some(_) => {
                        // "/path/to/foo.js" becomes ["/path", "to", "foo.js"]
                        let new_first =
                            Path::new(&dir).join(&acc[0]).to_string_lossy().into_owned();
                        acc[0] = new_first;
                    }
                }
            }
        } else {
            let basename = Path::new(path)
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            acc.insert(0, basename);
            split_path_inner(&dir, acc);
        }
    }

    let mut result = Vec::new();
    split_path_inner(path, &mut result);
    result
}

fn make_relative(root: &[String], file: &[String]) -> Vec<String> {
    match (root, file) {
        ([dir1, root_rest @ ..], [dir2, file_rest @ ..]) if dir1 == dir2 => {
            make_relative(root_rest, file_rest)
        }
        (root, file) => {
            let mut result = vec!["..".to_string(); root.len()];
            result.extend_from_slice(file);
            result
        }
    }
}

pub fn relative_path(root: &Path, file: &str) -> String {
    let file_path = Path::new(file);
    match file_path.strip_prefix(root) {
        Ok(relative) => normalize_filename_dir_sep(&relative.to_string_lossy()).into_owned(),
        Err(_) => {
            // Fallback to component-based relative path computation
            let root = root.to_string_lossy();
            let root = normalize_filename_dir_sep(&root);
            let file = normalize_filename_dir_sep(file);
            let root_components = split_path(&root);
            let file_components = split_path(&file);
            make_relative(&root_components, &file_components).join("/")
        }
    }
}

fn path_with_trailing_sep(path: &Path) -> String {
    let path = path.to_string_lossy();
    if path.ends_with('/') || path.ends_with('\\') {
        path.into_owned()
    } else {
        format!("{}{}", path, std::path::MAIN_SEPARATOR)
    }
}

fn dirname_slash(path: &str) -> &str {
    match path.rfind('/') {
        Some(0) => "/",
        Some(i) => &path[..i],
        None => path,
    }
}

pub fn absolute_path(root: &Path, file: &str) -> String {
    if file == "." || file.is_empty() {
        return root.to_string_lossy().into_owned();
    }

    if Path::new(file).is_absolute() {
        return file.to_string();
    }

    let file = normalize_filename_dir_sep(file);
    let parts: Vec<&str> = file.split('/').collect();
    let has_dots = parts.iter().any(|part| *part == "." || *part == "..");
    if !has_dots {
        return format!("{}{}", path_with_trailing_sep(root), file);
    }

    let root = root.to_string_lossy();
    let root = normalize_filename_dir_sep(&root);
    let root_len = root.len();
    let root = if root_len > 1 && root.ends_with('/') {
        &root[..root_len - 1]
    } else {
        &root
    };

    let mut dir = root.to_string();
    let mut i = 0;
    while i < parts.len() {
        match parts[i] {
            "" | "." => i += 1,
            ".." => {
                dir = dirname_slash(&dir).to_string();
                i += 1;
            }
            _ => {
                let remaining = parts[i..].join("/");
                let sep = if !dir.is_empty() && dir.ends_with('/') {
                    ""
                } else {
                    "/"
                };
                return format!("{}{}{}", dir, sep, remaining);
            }
        }
    }

    dir
}

// helper to get the full path to the "flow-typed" library dir
pub fn get_flowtyped_path(root: &Path) -> PathBuf {
    make_path_absolute(root, "flow-typed")
}

fn dot_extension(path: &str) -> Option<&str> {
    let basename = Path::new(path).file_name()?.to_str()?;
    let idx = basename.rfind('.')?;
    (idx > 0).then(|| &basename[idx..])
}

pub fn filename_from_string(options: &FileOptions, path: &str) -> flow_parser::file_key::FileKey {
    use flow_parser::file_key::FileKey;

    match dot_extension(path) {
        Some(".json") => FileKey::json_file_of_absolute(path),
        Some(ext) if options.module_resource_exts.contains(ext) => {
            FileKey::resource_file_of_absolute(path)
        }
        _ if is_configured_lib_file_non_json(options, path) => FileKey::lib_file_of_absolute(path),
        _ => FileKey::source_file_of_absolute(path),
    }
}

/// Returns the key used to store a configured library file.
pub fn lib_file_key(path: &str) -> flow_parser::file_key::FileKey {
    use flow_parser::file_key::FileKey;

    FileKey::lib_file_of_absolute(path)
}

/// Returns whether a file is one of the discovered global library files.
pub fn is_lib_file(
    all_unordered_libs: &std::collections::BTreeSet<FlowSmolStr>,
    file: &flow_parser::file_key::FileKey,
) -> bool {
    if file.is_lib_file() {
        return true;
    }
    let absolute = file.to_absolute();
    all_unordered_libs.contains(absolute.as_str())
        || (std::path::MAIN_SEPARATOR != '/'
            && all_unordered_libs.contains(
                absolute
                    .replace('/', std::path::MAIN_SEPARATOR_STR)
                    .as_str(),
            ))
}

pub fn mkdirp(path_str: &str, _perm: u32) {
    // On Windows, paths may use the verbatim (`\\?\C:\...`) or device
    // (`\\.\C:\...`) prefix. The `?` and `.` are illegal filename characters,
    // and our splitting logic below would otherwise turn them into a path
    // component, causing `mkdir ?` / `mkdir .` to fail with "filename,
    // directory name, or volume label syntax is incorrect" (os error 123).
    // Strip the prefix so we operate on a normal absolute path.
    #[cfg(windows)]
    let path_str = path_str
        .strip_prefix(r"\\?\")
        .or_else(|| path_str.strip_prefix(r"\\.\"))
        .unwrap_or(path_str);

    let parts: Vec<&str> = path_str
        .split(&['/', '\\'][..])
        .filter(|s| !s.is_empty())
        .collect();
    // If path_str is absolute, then path_prefix will be something like C:\ on
    // Windows and / on Linux
    let path_prefix = ABSOLUTE_PATH_REGEXP
        .find(path_str)
        .map(|m| m.as_str().to_string())
        .unwrap_or_default();
    // On Windows, the Str.split above will mean the first part of an absolute
    // path will be something like C:, so let's remove that
    let parts: &[&str] = match parts.as_slice() {
        [first_part, rest @ ..]
            if format!("{}{}", first_part, std::path::MAIN_SEPARATOR) == path_prefix =>
        {
            rest
        }
        _ => &parts,
    };
    parts.iter().fold(path_prefix, |path_str, part| {
        let new_path_str = Path::new(&path_str)
            .join(part)
            .to_string_lossy()
            .into_owned();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            match std::fs::DirBuilder::new().mode(_perm).create(&new_path_str) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => panic!("mkdirp: mkdir {} failed: {}", new_path_str, e),
            }
        }
        #[cfg(not(unix))]
        {
            match std::fs::create_dir(&new_path_str) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => panic!("mkdirp: mkdir {} failed: {}", new_path_str, e),
            }
        }
        new_path_str
    });
}

pub fn generate_is_within_node_modules_fn(
    root: &Path,
    options: &FileOptions,
) -> impl Fn(&str) -> bool {
    let root_components = split_path(&root.to_string_lossy());
    let node_resolver_dirnames: HashSet<String> =
        options.node_resolver_dirnames.iter().cloned().collect();

    move |path: &str| -> bool {
        let file_components = split_path(path);
        let relative_parts = make_relative(&root_components, &file_components);
        relative_parts
            .iter()
            .any(|part| node_resolver_dirnames.contains(part))
    }
}

pub fn is_within_node_modules(root: &Path, options: &FileOptions, path: &str) -> bool {
    let checker = generate_is_within_node_modules_fn(root, options);
    checker(path)
}

pub fn imaginary_realpath(path: &str) -> String {
    // Realpath fails on non-existent paths. So let's find the longest prefix which exists. We
    // recurse using Path::exists, which is just a single stat, as opposed to canonicalize which
    // stats /foo, then /foo/bar, then /foo/bar/baz, etc
    fn find_real_prefix(path: &str, rev_suffix: &mut Vec<String>) -> String {
        let basename = Path::new(path)
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        rev_suffix.insert(0, basename);
        let prefix = Path::new(path)
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| ".".to_string());
        // Sys.file_exists should always return true for / and for . so we should never get into
        // infinite recursion. Let's assert that
        assert!(prefix != path);
        if Path::new(&prefix).exists() {
            prefix
        } else {
            find_real_prefix(&prefix, rev_suffix)
        }
    }

    let mut rev_suffix = Vec::new();
    let real_prefix = find_real_prefix(path, &mut rev_suffix);
    let abs = cached_canonicalize(Path::new(&real_prefix))
        .unwrap_or_else(|_| panic!("Realpath failed for existent path {}", real_prefix));
    let abs_str = abs.to_string_lossy().into_owned();
    rev_suffix.iter().fold(abs_str, |acc, part| {
        Path::new(&acc).join(part).to_string_lossy().into_owned()
    })
}

pub fn module_file_exts(options: &FileOptions) -> Vec<&str> {
    options
        .module_file_exts
        .iter()
        .map(|s| s.as_str())
        .collect()
}

pub fn node_resolver_dirnames(options: &FileOptions) -> &[String] {
    &options.node_resolver_dirnames
}

pub fn module_declaration_dirnames(options: &FileOptions) -> &[String] {
    &options.module_declaration_dirnames
}

pub fn canonicalize_filenames(
    cwd: &str,
    handle_imaginary: &dyn Fn(&str) -> String,
    filenames: &[String],
) -> Vec<String> {
    filenames
        .iter()
        .map(|filename| {
            let filename = crate::sys_utils::expanduser(filename);
            let filename = normalize_path(cwd, &filename);
            match cached_canonicalize(Path::new(&filename)) {
                Ok(abs) => abs.to_string_lossy().to_string(),
                Err(_) => handle_imaginary(&filename),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::FileOptions;
    use super::IgnorePattern;
    use crate::path_matcher::RootedGlob;

    #[test]
    fn is_valid_path_rejects_path_without_filename() {
        assert!(!super::is_valid_path(&FileOptions::default(), ""));
    }

    #[cfg(windows)]
    #[test]
    fn is_valid_path_rejects_windows_drive_root() {
        assert!(!super::is_valid_path(&FileOptions::default(), r"C:\"));
    }

    #[test]
    fn ignore_globs_preserve_ordered_negation() {
        let root = Path::new("/project");
        let patterns = vec![
            IgnorePattern {
                negated: false,
                backup: None,
                matcher: RootedGlob::new(root, "legacy/**").expect("test glob should compile"),
            },
            IgnorePattern {
                negated: false,
                backup: None,
                matcher: RootedGlob::new(root, "generated/**").expect("test glob should compile"),
            },
            IgnorePattern {
                negated: true,
                backup: None,
                matcher: RootedGlob::new(root, "generated/keep/**")
                    .expect("test glob should compile"),
            },
        ];

        assert_eq!(
            super::is_matching_ignore("/project/legacy/file.js", &patterns),
            (true, None)
        );
        assert_eq!(
            super::is_matching_ignore("/project/generated/file.js", &patterns),
            (true, None)
        );
        assert_eq!(
            super::is_matching_ignore("/project/generated/keep/file.js", &patterns),
            (false, None)
        );
    }

    #[cfg(windows)]
    #[test]
    fn cached_canonicalize_strips_windows_verbatim_prefix() {
        let tmp = std::env::temp_dir().join(format!(
            "flow_cached_canonicalize_verbatim_prefix_test_{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&tmp).unwrap();

        let canonical = super::cached_canonicalize(&tmp).unwrap();

        let canonical = canonical.to_string_lossy();
        assert!(
            !canonical.starts_with(r"\\?\"),
            "expected cached_canonicalize to strip Windows verbatim prefix, got {}",
            canonical
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[cfg(windows)]
    #[test]
    fn mkdirp_handles_windows_verbatim_prefix() {
        // Repro for the panic
        //   mkdirp: mkdir ? failed: The filename, directory name, or
        //   volume label syntax is incorrect. (os error 123)
        // which used to fire when a path with the `\\?\` (verbatim) prefix
        // was passed in: the splitting logic produced a `?` directory
        // component that Windows refuses to create.
        let tmp = std::env::temp_dir();
        let tmp_str = tmp.to_string_lossy();
        // Make sure we exercise a `\\?\C:\...` style path even when the
        // platform's temp dir is plain.
        let extended = if tmp_str.starts_with(r"\\?\") {
            tmp_str.to_string()
        } else {
            format!(r"\\?\{}", tmp_str)
        };
        let nested = format!(
            "{}\\flow_mkdirp_verbatim_prefix_test\\nested\\dir",
            extended.trim_end_matches(['\\', '/']),
        );
        // Clean up first (ignore errors), then create.
        let _ = std::fs::remove_dir_all(format!(
            "{}\\flow_mkdirp_verbatim_prefix_test",
            tmp.to_string_lossy().trim_end_matches(['\\', '/']),
        ));
        super::mkdirp(&nested, 0o755);
        // The created directory should be reachable via the plain path
        // form, since the `\\?\` prefix is just an access-mode hint.
        let plain = format!(
            "{}\\flow_mkdirp_verbatim_prefix_test\\nested\\dir",
            tmp.to_string_lossy().trim_end_matches(['\\', '/']),
        );
        assert!(
            std::path::Path::new(&plain).is_dir(),
            "expected mkdirp to create {} when called with the \\\\?\\ prefix",
            plain
        );
        // Cleanup.
        let _ = std::fs::remove_dir_all(format!(
            "{}\\flow_mkdirp_verbatim_prefix_test",
            tmp.to_string_lossy().trim_end_matches(['\\', '/']),
        ));
    }

    #[test]
    fn absolute_path_preserves_relative_suffix_separators() {
        let root = if cfg!(windows) {
            std::path::Path::new(r"C:\project")
        } else {
            std::path::Path::new("/project")
        };
        let expected = if cfg!(windows) {
            r"C:\project\packages/app"
        } else {
            "/project/packages/app"
        };

        assert_eq!(super::absolute_path(root, "packages/app"), expected);
    }

    #[test]
    fn absolute_path_resolves_parent_segments_like_file_keys() {
        let root = if cfg!(windows) {
            std::path::Path::new(r"C:\tmp\project")
        } else {
            std::path::Path::new("/tmp/project")
        };
        let expected = if cfg!(windows) {
            "C:/tmp/outside/helper.js"
        } else {
            "/tmp/outside/helper.js"
        };

        assert_eq!(super::absolute_path(root, "../outside/helper.js"), expected);
    }

    #[cfg(not(windows))]
    #[test]
    fn normalize_path_ignores_empty_names_after_the_first() {
        assert_eq!(
            super::normalize_path("/project/dist", ".//index.js"),
            "/project/dist/index.js"
        );
        assert_eq!(
            super::normalize_path("/project/dist", "..//lib/index.js"),
            "/project/lib/index.js"
        );
        assert_eq!(
            super::normalize_path("/project/dist", "/lib/index.js"),
            "/lib/index.js"
        );
    }

    #[test]
    fn symlink_map_resolves_a_cycle_from_a_stale_canonicalization() {
        // The canonicalize cache outlives a re-init, so links can map into each other.
        let map = super::SymlinkMap::default();
        map.insert("/root/a".into(), "/root/b/sub".into());
        map.insert("/root/b".into(), "/root/a/sub".into());
        map.mark_complete();
        assert!(map.try_resolve("/root/a/x.js").is_some());
    }

    #[cfg(windows)]
    #[test]
    fn normalize_path_accepts_msys_drive_paths() {
        assert_eq!(
            super::normalize_path(r"C:\cwd", "/c/project/bar.js"),
            r"C:\project\bar.js"
        );
        assert_eq!(
            super::normalize_path(r"C:\cwd", "/cygdrive/c/project/bar.js"),
            r"C:\project\bar.js"
        );
    }

    #[cfg(unix)]
    #[test]
    fn is_in_flowlib_resolves_symlinked_lib_dir_and_unextracted_ancestor() {
        use std::os::unix::fs::symlink;

        let base = std::env::temp_dir().join(format!(
            "flow_is_in_flowlib_symlink_test_{}",
            std::process::id()
        ));
        if base.exists() {
            std::fs::remove_dir_all(&base).expect("cleanup stale test dir");
        }
        let real_parent = base.join("real_parent");
        let real_lib = real_parent.join("real_lib");
        std::fs::create_dir_all(&real_lib).expect("create real_lib");
        let real_parent_canon = dunce::canonicalize(&real_parent).expect("canonicalize parent");
        let real_lib_canon = dunce::canonicalize(&real_lib).expect("canonicalize lib");

        let link_parent = base.join("link_parent");
        let link_lib = base.join("link_lib");
        symlink(&real_parent, &link_parent).expect("symlink parent");
        symlink(&real_lib, &link_lib).expect("symlink lib");

        // Existing symlinked default_lib_dir
        let opts_existing = FileOptions {
            default_lib_dir: Some(super::LibDir::new(
                super::LibDirKind::Flowlib,
                link_lib.clone(),
            )),
            ..FileOptions::default()
        };
        assert!(super::is_in_flowlib(
            &opts_existing,
            &link_lib.join("core.js").to_string_lossy()
        ));
        assert!(super::is_in_flowlib(
            &opts_existing,
            &real_lib_canon.join("core.js").to_string_lossy()
        ));
        assert!(!super::is_in_flowlib(
            &opts_existing,
            &real_parent_canon
                .join("real_lib_other/core.js")
                .to_string_lossy()
        ));

        // Leaf extracted after `LibDir::new` under a symlinked ancestor (e.g. macOS
        // `/tmp` -> `/private/tmp` where `file_options` runs before `extract_flowlibs_or_exit`).
        let extracted_later = link_parent.join("flowlib_extracted_later");
        let libdir_extracted_later =
            super::LibDir::new(super::LibDirKind::Flowlib, extracted_later.clone());
        let libdir_unqueried = libdir_extracted_later.clone();
        std::fs::create_dir_all(&extracted_later).expect("extract flowlib dir");
        let opts_extracted_later = FileOptions {
            default_lib_dir: Some(libdir_extracted_later),
            ..FileOptions::default()
        };
        assert!(super::is_in_flowlib(
            &opts_extracted_later,
            &extracted_later.join("core.js").to_string_lossy()
        ));
        assert!(super::is_in_flowlib(
            &opts_extracted_later,
            &real_parent_canon
                .join("flowlib_extracted_later/core.js")
                .to_string_lossy()
        ));
        assert!(!super::is_in_flowlib(
            &opts_extracted_later,
            &real_parent_canon.join("other/core.js").to_string_lossy()
        ));
        // Equality ignores lazy canonical-path cache state.
        assert_eq!(
            opts_extracted_later.default_lib_dir.as_ref(),
            Some(&libdir_unqueried)
        );

        std::fs::remove_dir_all(&base).expect("cleanup test dir");
    }

    #[test]
    fn is_configured_lib_file_handles_flowlib_and_lib_paths() {
        use std::path::PathBuf;

        use flow_data_structure_wrapper::smol_str::FlowSmolStr;

        let flowlib = PathBuf::from("/flow_test_flowlib");
        let opts_empty_libs = FileOptions {
            default_lib_dir: Some(super::LibDir::new(
                super::LibDirKind::Flowlib,
                flowlib.clone(),
            )),
            module_file_exts: vec![FlowSmolStr::new(".js"), FlowSmolStr::new(".d.ts")],
            ..FileOptions::default()
        };
        assert!(super::is_configured_lib_file(
            &opts_empty_libs,
            "/flow_test_flowlib/core.js"
        ));
        assert!(super::is_configured_lib_file(
            &opts_empty_libs,
            "/flow_test_flowlib/noext"
        ));
        assert!(!super::is_configured_lib_file(
            &opts_empty_libs,
            "/flow_test_flowlib/pkg.json"
        ));
        assert!(!super::is_configured_lib_file(
            &opts_empty_libs,
            "/flow_test_flowlib/lib.dom.d.ts"
        ));
        assert!(!super::is_configured_lib_file(
            &opts_empty_libs,
            "/flow_test_flowlib/lib.es2025.iterator.js"
        ));
        assert!(!super::is_configured_lib_file(
            &opts_empty_libs,
            "/project/src/index.js"
        ));

        let opts_with_libs = FileOptions {
            lib_paths: vec![
                PathBuf::from("/project/libs"),
                PathBuf::from("/project/libs/custom_noext"),
            ],
            ..opts_empty_libs
        };
        assert!(!super::is_configured_lib_file(
            &opts_with_libs,
            "/project/src/index.js"
        ));
        assert!(super::is_configured_lib_file(
            &opts_with_libs,
            "/project/libs/foo.js"
        ));
        assert!(super::is_configured_lib_file(
            &opts_with_libs,
            "/project/libs/lib.es2025.iterator.js"
        ));
        assert!(super::is_configured_lib_file(
            &opts_with_libs,
            "/project/libs/foo.d.ts"
        ));
        assert!(!super::is_configured_lib_file(
            &opts_with_libs,
            "/project/libs/foo.txt"
        ));
        assert!(!super::is_configured_lib_file(
            &opts_with_libs,
            "/project/libs/foo.json"
        ));
        // Exact file path in lib_paths matches even without a watched extension and even when
        // preceded by an overlapping parent directory in lib_paths.
        assert!(super::is_configured_lib_file(
            &opts_with_libs,
            "/project/libs/custom_noext"
        ));
    }

    #[test]
    fn is_valid_path_handles_extensions_dotfiles_and_dts_includes() {
        use std::collections::HashSet;
        use std::path::PathBuf;

        use flow_data_structure_wrapper::smol_str::FlowSmolStr;

        let root = Path::new("/project");
        let opts = FileOptions {
            default_lib_dir: Some(super::LibDir::new(
                super::LibDirKind::Flowlib,
                PathBuf::from("/flow_test_flowlib"),
            )),
            module_file_exts: vec![
                FlowSmolStr::new(".js"),
                FlowSmolStr::new(".d.ts"),
                FlowSmolStr::new(".bar.baz"),
            ],
            module_resource_exts: HashSet::from([FlowSmolStr::new(".png")]),
            typescript_library_definition_support_includes: vec![
                RootedGlob::new(root, "types/**").expect("valid glob"),
            ],
            ..FileOptions::default()
        };

        assert!(super::is_valid_path(&opts, "/project/foo.js"));
        assert!(super::is_valid_path(&opts, "/project/foo.js.flow"));
        assert!(super::is_valid_path(&opts, "/project/foo.bar.baz"));
        assert!(super::is_valid_path(&opts, "/project/foo.bar.baz.flow"));
        assert!(super::is_valid_path(&opts, "/project/foo.png"));
        assert!(super::is_valid_path(&opts, "/project/package.json"));
        assert!(!super::is_valid_path(&opts, "/project/.js"));
        assert!(!super::is_valid_path(&opts, "/project/.foo.js"));
        assert!(!super::is_valid_path(&opts, "/project/.foo.png"));
        assert!(!super::is_valid_path(&opts, "/project/foo.flow"));
        assert!(!super::is_valid_path(&opts, "/project/foo."));
        assert!(super::is_valid_path(&opts, "/project/foo..js"));
        assert!(super::is_valid_path(&opts, "/project/types/a.d.ts"));
        assert!(super::is_valid_path(
            &opts,
            "/flow_test_flowlib/lib.dom.d.ts"
        ));
        assert!(!super::is_valid_path(&opts, "/project/src/a.d.ts"));

        assert!(!super::is_valid_path(&opts, "/project/.meta.json"));
        let mut opts = opts;
        opts.module_file_exts.push(FlowSmolStr::new(".json"));
        assert!(super::is_valid_path(&opts, "/project/.meta.json"));
        assert!(!super::is_valid_path(&opts, "/project/.json"));
    }

    #[test]
    fn filename_from_string_classifies_json_resource_lib_and_source() {
        use std::collections::HashSet;
        use std::path::PathBuf;

        use flow_data_structure_wrapper::smol_str::FlowSmolStr;
        use flow_parser::file_key::FileKey;

        let opts = FileOptions {
            default_lib_dir: Some(super::LibDir::new(
                super::LibDirKind::Flowlib,
                PathBuf::from("/flow_test_flowlib"),
            )),
            module_file_exts: vec![FlowSmolStr::new(".js")],
            module_resource_exts: HashSet::from([FlowSmolStr::new(".png")]),
            ..FileOptions::default()
        };

        assert_eq!(
            super::filename_from_string(&opts, "/project/package.json"),
            FileKey::json_file_of_absolute("/project/package.json")
        );
        assert_eq!(
            super::filename_from_string(&opts, "/project/.foo.json"),
            FileKey::json_file_of_absolute("/project/.foo.json")
        );
        // Dotfile named `.json` has no extension per `Path::extension`.
        assert_eq!(
            super::filename_from_string(&opts, "/project/.json"),
            FileKey::source_file_of_absolute("/project/.json")
        );
        assert_eq!(
            super::filename_from_string(&opts, "/project/img.png"),
            FileKey::resource_file_of_absolute("/project/img.png")
        );
        assert_eq!(
            super::filename_from_string(&opts, "/flow_test_flowlib/core.js"),
            FileKey::lib_file_of_absolute("/flow_test_flowlib/core.js")
        );
        assert_eq!(
            super::filename_from_string(&opts, "/flow_test_flowlib/lib.dom.d.ts"),
            FileKey::source_file_of_absolute("/flow_test_flowlib/lib.dom.d.ts")
        );
        assert_eq!(
            super::filename_from_string(&opts, "/flow_test_flowlib/lib.es2025.iterator.js"),
            FileKey::source_file_of_absolute("/flow_test_flowlib/lib.es2025.iterator.js")
        );
        assert_eq!(
            super::filename_from_string(&opts, "/project/src/index.js"),
            FileKey::source_file_of_absolute("/project/src/index.js")
        );
    }
}
