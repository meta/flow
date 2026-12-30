/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::collections::HashSet;
use std::ffi::OsStr;
use std::path::Path;

pub use flow_common_modulename::HasteModuleInfo;
use flow_common_modulename::Modulename;
use flow_data_structure_wrapper::smol_str::FlowSmolStr;
use flow_parser::file_key::FileKey;
use flow_parser::file_key::FileKeyInner;

/// Project-wide coarse record of non-existent (phantom) module resolution lookups.
///
/// Instead of attaching every failed lookup to each importing file and storing per-file reverse
/// edges in `file_dependents` / `haste_dependents`, coarse mode records a single server-wide set
/// of probed missing files, missing directories (e.g. non-existent `node_modules` directories),
/// and missing Haste module names. When any recorded entry becomes real during a recheck, Flow
/// re-resolves all files and rebuilds this set.
#[derive(Debug, Default, Clone, serde::Serialize, serde::Deserialize)]
pub struct CoarsePhantomDeps {
    /// Non-existent non-`package.json` files probed during module resolution.
    pub files: HashSet<FileKey>,
    /// Non-existent `package.json` paths probed during module resolution. Stored separately from
    /// `files` so symlink checks on `package.json` updates only inspect these paths.
    pub package_jsons: HashSet<FileKey>,
    /// Non-existent directories probed during module resolution (such as missing `node_modules`
    /// directories), normalized with forward slashes and no trailing separators (except root).
    pub missing_directories: HashSet<FlowSmolStr>,
    /// Non-existent Haste module names probed during module resolution.
    pub haste_modules: HashSet<HasteModuleInfo>,
}

/// Normalizes a directory path key for separator-agnostic matching on Unix and Windows
/// (`\` -> `/`, stripping trailing `/` except root `"/"` or `"C:/"`).
pub fn normalize_dir_key(dir: &str) -> Cow<'_, str> {
    fn strip_trailing_slash(mut s: &str) -> &str {
        while s.len() > 1 && s.ends_with('/') {
            if s.len() == 3 && s.as_bytes()[1] == b':' {
                break;
            }
            s = &s[..s.len() - 1];
        }
        s
    }

    if dir.contains('\\') {
        let mut owned = dir.replace('\\', "/");
        let trimmed_len = strip_trailing_slash(&owned).len();
        owned.truncate(trimmed_len);
        Cow::Owned(owned)
    } else {
        Cow::Borrowed(strip_trailing_slash(dir))
    }
}

/// Returns whether any ancestor directory of `abs_path` is matched by `contains_dir`
/// (which is queried with normalized forward-slash directory keys).
pub fn contains_missing_parent_dir_with(
    abs_path: &str,
    mut contains_dir: impl FnMut(&str) -> bool,
) -> bool {
    let normalized = normalize_dir_key(abs_path);
    let mut cur = normalized.as_ref();
    while let Some(idx) = cur.rfind('/') {
        let parent = if idx == 0 {
            "/"
        } else if idx == 2 && cur.as_bytes()[1] == b':' {
            &cur[..=idx]
        } else {
            &cur[..idx]
        };
        if contains_dir(parent) {
            return true;
        }
        if parent.len() == cur.len() {
            break;
        }
        cur = parent;
    }
    false
}

pub fn contains_missing_parent_dir_in_btree(dirs: &BTreeSet<FlowSmolStr>, abs_path: &str) -> bool {
    if dirs.is_empty() {
        return false;
    }
    contains_missing_parent_dir_with(abs_path, |dir| dirs.contains(dir))
}

fn extend_set<T: Eq + std::hash::Hash>(dst: &mut HashSet<T>, mut src: HashSet<T>) {
    if dst.len() < src.len() {
        std::mem::swap(dst, &mut src);
    }
    dst.extend(src);
}

impl CoarsePhantomDeps {
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
            && self.package_jsons.is_empty()
            && self.missing_directories.is_empty()
            && self.haste_modules.is_empty()
    }

    pub fn is_package_json(file: &FileKey) -> bool {
        matches!(file.inner(), FileKeyInner::JsonFile(_))
            && Path::new(file.as_str()).file_name() == Some(OsStr::new("package.json"))
    }

    pub fn insert_file(&mut self, file: FileKey) {
        if Self::is_package_json(&file) {
            self.package_jsons.insert(file);
        } else {
            self.files.insert(file);
        }
    }

    pub fn insert_haste(&mut self, info: HasteModuleInfo) {
        self.haste_modules.insert(info);
    }

    pub fn insert_modulename(&mut self, mname: Modulename) {
        match mname {
            Modulename::Filename(file) => self.insert_file(file),
            Modulename::Haste(info) => self.insert_haste(info),
        }
    }

    pub fn insert_missing_directory(&mut self, dir: &str) {
        let normalized = normalize_dir_key(dir);
        if !normalized.is_empty() && !self.missing_directories.contains(normalized.as_ref()) {
            self.missing_directories
                .insert(FlowSmolStr::new(normalized.as_ref()));
        }
    }

    pub fn extend(&mut self, other: Self) {
        extend_set(&mut self.files, other.files);
        extend_set(&mut self.package_jsons, other.package_jsons);
        extend_set(&mut self.missing_directories, other.missing_directories);
        extend_set(&mut self.haste_modules, other.haste_modules);
    }

    pub fn contains_missing_parent_dir(&self, abs_path: &str) -> bool {
        if self.missing_directories.is_empty() {
            return false;
        }
        contains_missing_parent_dir_with(abs_path, |dir| self.missing_directories.contains(dir))
    }

    pub fn contains_file_or_missing_parent(&self, file: &FileKey) -> bool {
        if self.files.contains(file) || self.package_jsons.contains(file) {
            return true;
        }
        if !self.missing_directories.is_empty() {
            let abs = file.to_absolute();
            return self.contains_missing_parent_dir(&abs);
        }
        false
    }

    pub fn contains_module(&self, mname: &Modulename) -> bool {
        match mname {
            Modulename::Filename(file) => self.contains_file_or_missing_parent(file),
            Modulename::Haste(info) => self.haste_modules.contains(info),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source_file(path: &str) -> FileKey {
        FileKey::new(FileKeyInner::SourceFile(path.to_owned()))
    }

    fn json_file(path: &str) -> FileKey {
        FileKey::new(FileKeyInner::JsonFile(path.to_owned()))
    }

    #[test]
    fn matches_recorded_files_haste_and_missing_parent_dirs() {
        let mut coarse = CoarsePhantomDeps::default();
        coarse.insert_file(source_file("/repo/src/missing.js"));
        coarse.insert_file(json_file("/repo/node_modules/pkg/package.json"));
        coarse.insert_missing_directory("/repo/sub/node_modules/");
        coarse.insert_missing_directory(r"C:\project\win\node_modules\");
        coarse.insert_haste(HasteModuleInfo::mk(FlowSmolStr::new("MissingHaste")));

        assert!(coarse.contains_file_or_missing_parent(&source_file("/repo/src/missing.js")));
        assert!(
            coarse
                .contains_file_or_missing_parent(&json_file("/repo/node_modules/pkg/package.json"))
        );
        assert!(coarse.package_jsons.len() == 1 && coarse.files.len() == 1);
        assert!(coarse.contains_missing_parent_dir("/repo/sub/node_modules/b/package.json"));
        assert!(coarse.contains_missing_parent_dir("/repo/sub/node_modules/b/index.js"));
        // Mixed Windows/POSIX separators match regardless of how path was joined.
        assert!(coarse.contains_missing_parent_dir(r"C:\project\win/node_modules/pkg/index.js"));
        assert!(coarse.contains_missing_parent_dir(r"C:\project\win\node_modules\pkg\index.js"));
        assert!(
            coarse.contains_module(&Modulename::Haste(HasteModuleInfo::mk(FlowSmolStr::new(
                "MissingHaste"
            ))))
        );

        // Negative cases: unrelated files in existing directories and unrelated Haste names do not match.
        assert!(!coarse.contains_file_or_missing_parent(&source_file("/repo/src/unrelated.js")));
        assert!(!coarse.contains_missing_parent_dir("/repo/sub/unrelated.js"));
        assert!(!coarse.contains_missing_parent_dir("/repo/sub/node_modules_other/b/index.js"));
        assert!(!coarse.contains_missing_parent_dir(r"C:\project\win/unrelated.js"));
        assert!(
            !coarse.contains_module(&Modulename::Haste(HasteModuleInfo::mk(FlowSmolStr::new(
                "OtherHaste"
            ))))
        );
    }
}
