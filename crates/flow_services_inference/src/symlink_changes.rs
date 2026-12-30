/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::path::Path;
use std::path::PathBuf;

use dupe::IterDupedExt;
use flow_common::files;
use flow_common::options::Options;
use flow_data_structure_wrapper::ord_set::FlowOrdSet;
use flow_heap::coarse_phantom_deps::CoarsePhantomDeps;
use flow_heap::heap_state::HeapReader;
use flow_heap::parsing_heaps::Transaction;
use flow_parser::file_key::FileKey;
use flow_utils_concurrency::map_reduce;
use flow_utils_concurrency::thread_pool::ThreadPool;

pub(crate) fn is_package_json(file: &FileKey) -> bool {
    CoarsePhantomDeps::is_package_json(file)
}

fn changed_packages_in_updates(
    reader: &HeapReader<'_>,
    options: &Options,
    updates: &FlowOrdSet<FileKey>,
) -> Vec<String> {
    updates
        .iter()
        .filter(|file| {
            is_package_json(file) && {
                let package = reader.get_package_info(file);
                (package.is_some() && package != reader.get_package_info_committed(file))
                    || (options.lazy_node_modules
                        && reader.get_parse(file).is_none()
                        && file.to_path_buf().is_file())
            }
        })
        .map(FileKey::to_absolute)
        .collect()
}

fn find_linked_package_jsons(
    pool: &ThreadPool,
    options: &Options,
    candidates: Vec<FileKey>,
    changed_packages: &[String],
) -> Vec<FileKey> {
    if candidates.is_empty() || changed_packages.is_empty() {
        return Vec::new();
    }
    let chunk_size = 1.max(candidates.len() / pool.num_workers() + 1);
    let chunks: Vec<Vec<FileKey>> = candidates
        .chunks(chunk_size)
        .map(<[FileKey]>::to_vec)
        .collect();
    let found: Vec<FileKey> = map_reduce::fold(
        pool,
        chunks,
        |acc: &mut Vec<FileKey>, chunk| {
            // Most recorded paths do not exist: a `stat` rules them out before canonicalizing,
            // which costs one system call per component.
            acc.extend(
                chunk
                    .iter()
                    .filter(|file| {
                        let path = file.to_absolute();
                        std::fs::metadata(&path).is_ok()
                            && files::cached_canonicalize(Path::new(&path)).is_ok_and(|real| {
                                changed_packages
                                    .iter()
                                    .any(|package| Path::new(package) == real)
                            })
                    })
                    .duped(),
            )
        },
        |acc, other| acc.extend(other),
    );
    if !found.is_empty() {
        files::add_node_modules_containers(
            &options.file_options,
            &options.root,
            found.iter().map(FileKey::to_absolute),
        );
    }
    found
}

/// Returns the package.json paths that files recorded reading, that are not heap files, and that
/// now lead through a symlink to a package.json whose package changed in this recheck: a link
/// created since those files were resolved. Call it after the recheck has parsed `updates`. Also
/// records the node_modules directories on those paths.
pub(crate) fn package_json_paths_through_links(
    pool: &ThreadPool,
    transaction: &Transaction,
    options: &Options,
    updates: &FlowOrdSet<FileKey>,
) -> Vec<FileKey> {
    let access = transaction.latest_heap_reader();
    let reader = access.reader();
    let changed_packages = changed_packages_in_updates(&reader, options, updates);
    if changed_packages.is_empty() {
        return Vec::new();
    }

    let candidates: Vec<FileKey> = reader
        .committed_file_dependencies()
        .filter(|file| is_package_json(file) && reader.get_parse(file).is_none())
        .duped()
        .collect();
    find_linked_package_jsons(pool, options, candidates, &changed_packages)
}

/// Checks coarse phantom `package.json` paths (symlink targets arriving for previously missing
/// packages) and coarse `missing_directories` (newly created directories such as `node_modules`).
/// Updates `node_modules_containers` when any are found and returns whether a coarse phantom
/// became real.
pub(crate) fn coarse_symlink_or_missing_dir_became_real(
    pool: &ThreadPool,
    transaction: &Transaction,
    options: &Options,
    updates: &FlowOrdSet<FileKey>,
    coarse_phantoms: &CoarsePhantomDeps,
) -> bool {
    let access = transaction.latest_heap_reader();
    let reader = access.reader();
    let changed_packages = changed_packages_in_updates(&reader, options, updates);

    let mut became_real = false;
    if !changed_packages.is_empty() && !coarse_phantoms.package_jsons.is_empty() {
        let candidates: Vec<FileKey> = coarse_phantoms
            .package_jsons
            .iter()
            .filter(|file| reader.get_parse(file).is_none())
            .duped()
            .collect();
        if !find_linked_package_jsons(pool, options, candidates, &changed_packages).is_empty() {
            became_real = true;
        }
    }

    // Only stat missing directories when a package.json changed or a new file arrived (avoiding
    // per-directory stat calls on routine edits to existing files; linking to an already-committed
    // package without a package.json change is outside the tracked symlink triggers).
    if !coarse_phantoms.missing_directories.is_empty()
        && (became_real
            || !changed_packages.is_empty()
            || updates
                .iter()
                .any(|file| reader.get_parse_committed(file).is_none()))
    {
        let existing_dirs: Vec<String> = coarse_phantoms
            .missing_directories
            .iter()
            .filter(|dir| std::fs::metadata(dir.as_str()).is_ok_and(|meta| meta.is_dir()))
            .map(|dir| {
                // Reconstruct with native path separators (Windows uses `\` in
                // `node_modules_containers` keys, while `missing_directories` stores `/`).
                let native_dir: PathBuf = Path::new(dir.as_str()).components().collect();
                native_dir
                    .join("package.json")
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        if !existing_dirs.is_empty() {
            files::clear_canonicalize_cache();
            files::add_node_modules_containers(&options.file_options, &options.root, existing_dirs);
            became_real = true;
        }
    }

    became_real
}
