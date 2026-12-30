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
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;

pub use flow_common_modulename::HasteModuleInfo;
use flow_common_modulename::Modulename;
use flow_data_structure_wrapper::smol_str::FlowSmolStr;
use flow_parser::file_key::FileKey;
use flow_parser::file_key::FileKeyInner;

/// Number of `u64` words in one 512-bit (64-byte cache-line) Bloom filter block.
pub const BLOOM_BLOCK_WORDS: usize = 8;

/// File-count threshold above which full coarse resolution uses a shared lock-free Bloom filter
/// instead of an exact `HashSet<u64>`. Small repos and incremental deltas stay exact (zero FPs).
pub const BLOOM_PARSED_FILES_THRESHOLD: usize = 16_384;

/// Maximum entries in `CoarseKeyFilter::Exact` before promoting to a Bloom filter on `extend`.
const EXACT_MAX_ENTRIES: usize = 65_536;

const TAG_LIB_FILE: u8 = 0;
const TAG_SOURCE_FILE: u8 = 1;
const TAG_JSON_FILE: u8 = 2;
const TAG_RESOURCE_FILE: u8 = 3;
const TAG_HASTE: u8 = 4;

const K1: u64 = 0x9e37_79b9_7f4a_7c15;
const K2: u64 = 0xbf58_476d_1ce4_e5b9;
const K3: u64 = 0x94d0_49bb_1331_11eb;

#[inline]
fn mix64(mut x: u64) -> u64 {
    x = (x ^ (x >> 30)).wrapping_mul(K2);
    x = (x ^ (x >> 27)).wrapping_mul(K3);
    x ^ (x >> 31)
}

/// Deterministic 64-bit hash over `(tag, bytes)` — stable across processes and saved states.
fn hash_tagged_bytes(tag: u8, bytes: &[u8]) -> u64 {
    let mut h = mix64((tag as u64) ^ (bytes.len() as u64).wrapping_mul(K1));
    let (chunks, rem) = bytes.as_chunks::<8>();
    for chunk in chunks {
        let word = u64::from_le_bytes(*chunk);
        h = (h ^ word).rotate_left(27).wrapping_mul(K1).wrapping_add(K2);
    }
    if !rem.is_empty() {
        let mut tail = 0u64;
        for (i, &b) in rem.iter().enumerate() {
            tail |= (b as u64) << (i * 8);
        }
        h = (h ^ tail).rotate_left(27).wrapping_mul(K1).wrapping_add(K2);
    }
    mix64(h)
}

/// Hashes a `FileKey` using its discriminant and root-relative suffix (`as_str()`), so hashes
/// relocate cleanly across roots when loaded from saved state.
#[inline]
pub fn hash_file_key(file: &FileKey) -> u64 {
    let (tag, s) = match file.inner() {
        FileKeyInner::LibFile(s) => (TAG_LIB_FILE, s.as_str()),
        FileKeyInner::SourceFile(s) => (TAG_SOURCE_FILE, s.as_str()),
        FileKeyInner::JsonFile(s) => (TAG_JSON_FILE, s.as_str()),
        FileKeyInner::ResourceFile(s) => (TAG_RESOURCE_FILE, s.as_str()),
    };
    hash_tagged_bytes(tag, s.as_bytes())
}

#[inline]
pub fn hash_haste_module(info: &HasteModuleInfo) -> u64 {
    hash_tagged_bytes(TAG_HASTE, info.module_name().as_bytes())
}

#[inline]
pub fn hash_modulename(mname: &Modulename) -> u64 {
    match mname {
        Modulename::Filename(file) => hash_file_key(file),
        Modulename::Haste(info) => hash_haste_module(info),
    }
}

/// Computes the 8-word (512-bit) cache-line bitmask for one hash `h` (8 probe bits).
#[inline]
fn bloom_block_masks(h: u64) -> [u64; BLOOM_BLOCK_WORDS] {
    let h2 = mix64(h ^ K1);
    let h3 = mix64(h2 ^ K2);
    let mut masks = [0u64; BLOOM_BLOCK_WORDS];
    for shift in [0u32, 16, 32, 48] {
        let b1 = ((h2 >> shift) & 511) as usize;
        masks[b1 >> 6] |= 1u64 << (b1 & 63);
        let b2 = ((h3 >> shift) & 511) as usize;
        masks[b2 >> 6] |= 1u64 << (b2 & 63);
    }
    masks
}

fn bloom_num_blocks_for_keys(expected_keys: usize) -> usize {
    // Target ~16+ bits/key (rounded up to a power-of-two number of 512-bit blocks).
    // On ~10M keys this picks 524,288 blocks (32 MiB, ~0.003% FP rate).
    let min_blocks = expected_keys.saturating_mul(16).div_ceil(512).max(1);
    min_blocks.next_power_of_two()
}

/// Compact membership filter for missing file and Haste module probes.
///
/// Small sets (small repos and incremental recheck deltas) stay exact (`HashSet<u64>`), while
/// large repositories use a fixed-size cache-line-blocked Bloom filter (`Vec<u64>`, zero string
/// allocations, ~10–20 ms saved-state load).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum CoarseKeyFilter {
    Exact(HashSet<u64>),
    Bloom { num_blocks: usize, words: Vec<u64> },
}

impl Default for CoarseKeyFilter {
    fn default() -> Self {
        Self::Exact(HashSet::new())
    }
}

impl CoarseKeyFilter {
    pub fn with_expected_keys(expected_keys: usize) -> Self {
        if expected_keys >= EXACT_MAX_ENTRIES {
            let num_blocks = bloom_num_blocks_for_keys(expected_keys);
            Self::Bloom {
                num_blocks,
                words: vec![0u64; num_blocks * BLOOM_BLOCK_WORDS],
            }
        } else {
            Self::Exact(HashSet::new())
        }
    }

    pub fn is_empty(&self) -> bool {
        match self {
            Self::Exact(set) => set.is_empty(),
            Self::Bloom { words, .. } => words.iter().all(|&w| w == 0),
        }
    }

    #[inline]
    pub fn insert_hash(&mut self, h: u64) {
        match self {
            Self::Exact(set) => {
                set.insert(h);
                if set.len() > EXACT_MAX_ENTRIES {
                    self.promote_if_oversized();
                }
            }
            Self::Bloom { num_blocks, words } => {
                let base = ((h as usize) & (*num_blocks - 1)) * BLOOM_BLOCK_WORDS;
                let masks = bloom_block_masks(h);
                for i in 0..BLOOM_BLOCK_WORDS {
                    words[base + i] |= masks[i];
                }
            }
        }
    }

    #[inline]
    pub fn contains_hash(&self, h: u64) -> bool {
        match self {
            Self::Exact(set) => set.contains(&h),
            Self::Bloom { num_blocks, words } => {
                let base = ((h as usize) & (*num_blocks - 1)) * BLOOM_BLOCK_WORDS;
                let masks = bloom_block_masks(h);
                for i in 0..BLOOM_BLOCK_WORDS {
                    if (words[base + i] & masks[i]) != masks[i] {
                        return false;
                    }
                }
                true
            }
        }
    }

    pub fn extend(&mut self, other: Self) {
        match (self, other) {
            (Self::Exact(dst), Self::Exact(mut src)) => {
                if dst.len() < src.len() {
                    std::mem::swap(dst, &mut src);
                }
                dst.extend(src);
            }
            (Self::Bloom { num_blocks, words }, Self::Exact(src)) => {
                for h in src {
                    let base = ((h as usize) & (*num_blocks - 1)) * BLOOM_BLOCK_WORDS;
                    let masks = bloom_block_masks(h);
                    for i in 0..BLOOM_BLOCK_WORDS {
                        words[base + i] |= masks[i];
                    }
                }
            }
            (this @ Self::Exact(_), Self::Bloom { num_blocks, words }) => {
                let Self::Exact(old_exact) =
                    std::mem::replace(this, Self::Bloom { num_blocks, words })
                else {
                    unreachable!()
                };
                for h in old_exact {
                    this.insert_hash(h);
                }
            }
            (
                Self::Bloom {
                    num_blocks: dst_blocks,
                    words: dst_words,
                },
                Self::Bloom {
                    num_blocks: src_blocks,
                    words: src_words,
                },
            ) => {
                if *dst_blocks == src_blocks {
                    for (d, s) in dst_words.iter_mut().zip(src_words.iter()) {
                        *d |= *s;
                    }
                } else if src_blocks > *dst_blocks {
                    // Fold larger power-of-two filter into smaller one (`block & (dst_blocks - 1)`).
                    let mask = *dst_blocks - 1;
                    for block in 0..src_blocks {
                        let dst_base = (block & mask) * BLOOM_BLOCK_WORDS;
                        let src_base = block * BLOOM_BLOCK_WORDS;
                        for i in 0..BLOOM_BLOCK_WORDS {
                            dst_words[dst_base + i] |= src_words[src_base + i];
                        }
                    }
                } else {
                    // Fold `dst` into the smaller `src`, then swap.
                    let mask = src_blocks - 1;
                    let mut merged = src_words;
                    for block in 0..*dst_blocks {
                        let dst_base = (block & mask) * BLOOM_BLOCK_WORDS;
                        let src_base = block * BLOOM_BLOCK_WORDS;
                        for i in 0..BLOOM_BLOCK_WORDS {
                            merged[dst_base + i] |= dst_words[src_base + i];
                        }
                    }
                    *dst_blocks = src_blocks;
                    *dst_words = merged;
                }
            }
        }
    }

    pub fn promote_if_oversized(&mut self) {
        if let Self::Exact(set) = self
            && set.len() > EXACT_MAX_ENTRIES
        {
            let num_blocks = bloom_num_blocks_for_keys(set.len().saturating_mul(2));
            let mut words = vec![0u64; num_blocks * BLOOM_BLOCK_WORDS];
            for &h in set.iter() {
                let base = ((h as usize) & (num_blocks - 1)) * BLOOM_BLOCK_WORDS;
                let masks = bloom_block_masks(h);
                for i in 0..BLOOM_BLOCK_WORDS {
                    words[base + i] |= masks[i];
                }
            }
            *self = Self::Bloom { num_blocks, words };
        }
    }
}

/// Lock-free shared Bloom filter populated directly by `ResolveRequires` worker threads.
///
/// Avoids per-worker `FileKey` cloning and single-threaded set merging on large repositories.
pub struct AtomicBloomFilter {
    num_blocks: usize,
    words: Vec<AtomicU64>,
}

impl AtomicBloomFilter {
    pub fn for_parsed_files(num_parsed_files: usize) -> Self {
        let expected_keys = num_parsed_files.saturating_mul(4);
        let num_blocks = bloom_num_blocks_for_keys(expected_keys);
        let total_words = num_blocks * BLOOM_BLOCK_WORDS;
        let mut words = Vec::with_capacity(total_words);
        words.resize_with(total_words, || AtomicU64::new(0));
        Self { num_blocks, words }
    }

    #[inline]
    pub fn insert_hash(&self, h: u64) {
        let base = ((h as usize) & (self.num_blocks - 1)) * BLOOM_BLOCK_WORDS;
        let masks = bloom_block_masks(h);
        for i in 0..BLOOM_BLOCK_WORDS {
            let m = masks[i];
            if m != 0 {
                let slot = &self.words[base + i];
                if (slot.load(Ordering::Relaxed) & m) != m {
                    slot.fetch_or(m, Ordering::Relaxed);
                }
            }
        }
    }

    #[inline]
    pub fn insert_file(&self, file: &FileKey) {
        self.insert_hash(hash_file_key(file));
    }

    #[inline]
    pub fn insert_haste(&self, info: &HasteModuleInfo) {
        self.insert_hash(hash_haste_module(info));
    }

    #[inline]
    pub fn insert_modulename(&self, mname: &Modulename) {
        self.insert_hash(hash_modulename(mname));
    }

    pub fn into_filter(self) -> CoarseKeyFilter {
        let words: Vec<u64> = self.words.into_iter().map(AtomicU64::into_inner).collect();
        CoarseKeyFilter::Bloom {
            num_blocks: self.num_blocks,
            words,
        }
    }
}

/// Project-wide coarse record of non-existent (phantom) module resolution lookups.
///
/// Instead of attaching every failed lookup to each importing file and storing per-file reverse
/// edges in `file_dependents` / `haste_dependents`, coarse mode records:
/// - `keys`: a compact membership filter (`Exact(HashSet<u64>)` when small, cache-line-blocked
///   Bloom filter when large) covering all probed missing files and missing Haste module names.
/// - `package_jsons`: non-existent `package.json` paths under `node_modules` resolver directories,
///   kept explicitly so `symlink_changes` can detect symlinks arriving for missing packages.
/// - `missing_directories`: non-existent directories (such as missing `node_modules` dirs),
///   normalized with forward slashes and no trailing separators (except root).
#[derive(Debug, Default, Clone, serde::Serialize, serde::Deserialize)]
pub struct CoarsePhantomDeps {
    /// Compact membership filter for missing files (including `package.json`) and Haste names.
    pub keys: CoarseKeyFilter,
    /// Non-existent `package.json` paths under `node_modules` resolver directories, stored
    /// explicitly so `symlink_changes` can stat them when a `package.json` changes.
    pub package_jsons: HashSet<FileKey>,
    /// Non-existent directories probed during module resolution (such as missing `node_modules`
    /// directories), normalized with forward slashes and no trailing separators (except root).
    pub missing_directories: HashSet<FlowSmolStr>,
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
        self.keys.is_empty() && self.package_jsons.is_empty() && self.missing_directories.is_empty()
    }

    pub fn is_package_json(file: &FileKey) -> bool {
        matches!(file.inner(), FileKeyInner::JsonFile(_))
            && Path::new(file.as_str()).file_name() == Some(OsStr::new("package.json"))
    }

    pub fn insert_file(&mut self, file: &FileKey) {
        self.keys.insert_hash(hash_file_key(file));
    }

    pub fn insert_symlink_package_json(&mut self, file: FileKey) {
        self.keys.insert_hash(hash_file_key(&file));
        self.package_jsons.insert(file);
    }

    pub fn insert_haste(&mut self, info: &HasteModuleInfo) {
        self.keys.insert_hash(hash_haste_module(info));
    }

    pub fn insert_modulename(&mut self, mname: &Modulename) {
        self.keys.insert_hash(hash_modulename(mname));
    }

    pub fn insert_missing_directory(&mut self, dir: &str) {
        let normalized = normalize_dir_key(dir);
        if !normalized.is_empty() && !self.missing_directories.contains(normalized.as_ref()) {
            self.missing_directories
                .insert(FlowSmolStr::new(normalized.as_ref()));
        }
    }

    pub fn extend(&mut self, other: Self) {
        self.keys.extend(other.keys);
        self.keys.promote_if_oversized();
        extend_set(&mut self.package_jsons, other.package_jsons);
        extend_set(&mut self.missing_directories, other.missing_directories);
    }

    pub fn contains_missing_parent_dir(&self, abs_path: &str) -> bool {
        if self.missing_directories.is_empty() {
            return false;
        }
        contains_missing_parent_dir_with(abs_path, |dir| self.missing_directories.contains(dir))
    }

    pub fn contains_file_or_missing_parent(&self, file: &FileKey) -> bool {
        if self.keys.contains_hash(hash_file_key(file)) || self.package_jsons.contains(file) {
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
            Modulename::Haste(info) => self.keys.contains_hash(hash_haste_module(info)),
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
        coarse.insert_file(&source_file("/repo/src/missing.js"));
        coarse.insert_symlink_package_json(json_file("/repo/node_modules/pkg/package.json"));
        coarse.insert_missing_directory("/repo/sub/node_modules/");
        coarse.insert_missing_directory(r"C:\project\win\node_modules\");
        coarse.insert_haste(&HasteModuleInfo::mk(FlowSmolStr::new("MissingHaste")));

        assert!(coarse.contains_file_or_missing_parent(&source_file("/repo/src/missing.js")));
        assert!(
            coarse
                .contains_file_or_missing_parent(&json_file("/repo/node_modules/pkg/package.json"))
        );
        assert_eq!(coarse.package_jsons.len(), 1);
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

    #[test]
    fn atomic_bloom_filter_matches_all_inserted_keys_with_low_fp() {
        let atomic = AtomicBloomFilter::for_parsed_files(20_000);
        for i in 0..10_000usize {
            atomic.insert_file(&source_file(&format!("src/dir{}/missing_{i}.js", i % 50)));
            atomic.insert_haste(&HasteModuleInfo::mk(FlowSmolStr::new(format!(
                "MissingHaste_{i}"
            ))));
        }
        let mut coarse = CoarsePhantomDeps {
            keys: atomic.into_filter(),
            ..Default::default()
        };
        // Extend with an incremental Exact delta.
        let mut delta = CoarsePhantomDeps::default();
        delta.insert_file(&source_file("src/added_later.js"));
        coarse.extend(delta);

        // Zero false negatives.
        for i in 0..10_000usize {
            assert!(
                coarse.contains_file_or_missing_parent(&source_file(&format!(
                    "src/dir{}/missing_{i}.js",
                    i % 50
                )))
            );
            assert!(
                coarse.contains_module(&Modulename::Haste(HasteModuleInfo::mk(FlowSmolStr::new(
                    format!("MissingHaste_{i}")
                ))))
            );
        }
        assert!(coarse.contains_file_or_missing_parent(&source_file("src/added_later.js")));

        // Low false positive rate (< 1% on 10,000 unrelated probes).
        let fps = (0..10_000usize)
            .filter(|i| {
                coarse.contains_file_or_missing_parent(&source_file(&format!(
                    "src/unrelated/file_{i}.js"
                )))
            })
            .count();
        assert!(fps < 100, "unexpectedly high Bloom FP count: {fps}/10000");
    }
}
