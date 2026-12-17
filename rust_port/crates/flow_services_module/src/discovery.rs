/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::path::Path;
use std::path::PathBuf;

use flow_common::files;
use flow_common::flow_import_specifier::FlowImportSpecifier;
use flow_common::options::Options;
use flow_common_modulename::Modulename;
use flow_data_structure_wrapper::ord_set::FlowOrdSet;
use flow_data_structure_wrapper::smol_str::FlowSmolStr;
use flow_heap::heap_state::HeapReader;
use flow_heap::parsing_heaps::Transaction;
use flow_heap::resolved_requires::Dependency;
use flow_parser::file_key::FileKey;

use crate::ModuleLookup;
use crate::ModuleResolver;
use crate::PhantomAcc;
use crate::imported_module_with_resolver;
use crate::record_phantom_dependency;
use crate::resolve_require;
use crate::store_resolved_requires;

/// Per-importer state used only while probing files in deferred directories.
pub(super) struct Discovery<'a> {
    resolver: ModuleResolver<'a>,
    not_found: Option<&'a FlowOrdSet<FileKey>>,
    linked_parent: Option<PathBuf>,
    // Only the first candidate per specifier matters until we know what it provides.
    pending: RefCell<Option<FileKey>>,
}

impl ModuleLookup for Discovery<'_> {
    fn reader(&self) -> HeapReader<'_> {
        self.resolver.reader()
    }

    fn resolve_symlinks<'b>(&self, path: &'b str) -> Cow<'b, str> {
        self.resolver.resolve_symlinks(path)
    }

    fn discovery(&self) -> Option<&Discovery<'_>> {
        Some(self)
    }
}

impl<'a> Discovery<'a> {
    fn new(
        options: &'a Options,
        transaction: &'a Transaction,
        file: &FileKey,
        not_found: Option<&'a FlowOrdSet<FileKey>>,
    ) -> Self {
        let linked_parent = files::linked_parent(&options.file_options, &options.root, file)
            .filter(|_| transaction.get_parse(file).is_some())
            .map(|parent| {
                // A linked entry under dist/ can import ../src. The manifest was
                // discovered through the link and is keyed by its real path.
                parent
                    .ancestors()
                    .find(|dir| {
                        dir.join("package.json").to_str().is_some_and(|path| {
                            transaction
                                .get_package_info(&FileKey::json_file_of_absolute(path))
                                .is_some()
                        })
                    })
                    .map(Path::to_path_buf)
                    .unwrap_or(parent)
            });
        Self {
            resolver: ModuleResolver::new(options, transaction),
            not_found,
            linked_parent,
            pending: RefCell::new(None),
        }
    }

    pub(super) fn deferred_directory(&self, parent: &str, dirname: &str) -> bool {
        let parent = Path::new(parent);
        let root = &self.resolver.options.root;
        let options = &self.resolver.options.file_options;
        // The initial walk already recorded ordinary containers. Only probe the
        // filesystem below deferred trees or when an include starts inside one.
        if self.linked_parent.is_none() && !files::under_node_modules(options, root, parent) {
            if options.implicitly_include_root && parent.starts_with(root.as_path()) {
                return false;
            }
            let dir = parent.join(dirname);
            return options
                .includes
                .stems()
                .iter()
                .any(|stem| stem.starts_with(&dir))
                && dir.is_dir();
        }
        parent.join(dirname).is_dir()
    }

    pub(super) fn probe<'b>(
        &self,
        path: &'b str,
        phantom_acc: Option<&mut PhantomAcc>,
        package_json: bool,
    ) -> Cow<'b, str> {
        let options = self.resolver.options;
        let normalized_path = files::lexically_normalize_path(path);
        let logical = Path::new(normalized_path.as_ref());
        let linked = self
            .linked_parent
            .as_ref()
            .is_some_and(|dir| logical.starts_with(dir));
        if !linked && !files::under_node_modules(&options.file_options, &options.root, logical) {
            return self.resolver.resolve_symlinks(path);
        }
        if self.pending.borrow().is_some() {
            return normalized_path;
        }
        let candidate = |path: &str| {
            files::lazy_node_module_file(
                &options.file_options,
                &options.root,
                Path::new(path),
                linked,
            )
            .filter(|f| !self.not_found.is_some_and(|files| files.contains(f)))
        };
        // A standalone .js.flow provides the name of the (possibly absent) .js next to its real path.
        let declaration = if !package_json && !normalized_path.ends_with(files::FLOW_EXT) {
            candidate(&format!("{normalized_path}{}", files::FLOW_EXT))
        } else {
            None
        };
        if let Some(file) = declaration.or_else(|| candidate(&normalized_path)) {
            let provider = files::chop_flow_ext(&file);
            if phantom_acc.is_some() && self.reader().get_parse(&file).is_none() {
                *self.pending.borrow_mut() = Some(file);
            }
            return Cow::Owned(provider.to_absolute());
        }
        // Watchers report the real path when a higher-priority candidate appears
        // under a package symlink. Record the miss there as well as at the link.
        if let Some(acc) = phantom_acc
            && let Some(parent) = logical.parent()
            && let Ok(real) = files::cached_canonicalize(parent)
            && real != parent
            && let Some(name) = logical.file_name()
            && let Some(path) = real.join(name).to_str()
        {
            let key = files::filename_from_string(&options.file_options, path);
            let mname = Modulename::eponymous_module(key);
            let dep = self.reader().get_dependency(&mname);
            record_phantom_dependency(mname, dep, Some(acc));
        }
        normalized_path
    }
}

pub fn discover_import(
    options: &Options,
    transaction: &Transaction,
    node_modules_containers: &BTreeMap<FlowSmolStr, BTreeSet<FlowSmolStr>>,
    file: &FileKey,
    phantom_acc: Option<&mut PhantomAcc>,
    spec: &FlowImportSpecifier,
) -> (
    Result<Dependency, Option<FlowImportSpecifier>>,
    Option<FileKey>,
) {
    let lookup = Discovery::new(options, transaction, file, None);
    let resolved = imported_module_with_resolver(
        options,
        &lookup,
        node_modules_containers,
        file,
        phantom_acc,
        spec,
    );
    (resolved, lookup.pending.take())
}

/// Commit resolutions and reverse edges only once all the candidates are in the heap.
pub fn discover_requires(
    options: &Options,
    transaction: &Transaction,
    node_modules_containers: &BTreeMap<FlowSmolStr, BTreeSet<FlowSmolStr>>,
    file: &FileKey,
    not_found: &FlowOrdSet<FileKey>,
) -> Result<(), BTreeSet<FileKey>> {
    let lookup = Discovery::new(options, transaction, file, Some(not_found));
    let requires = lookup.resolver.get_requires_unsafe(file);
    let mut phantom_acc = PhantomAcc::default();
    let mut pending = BTreeSet::new();
    let resolved_modules = requires
        .iter()
        .map(|spec| {
            let resolved = resolve_require(
                &lookup,
                options,
                transaction,
                node_modules_containers,
                file,
                &mut phantom_acc,
                spec,
            );
            if let Some(candidate) = lookup.pending.take() {
                pending.insert(candidate);
            }
            resolved
        })
        .collect();
    if !pending.is_empty() {
        return Err(pending);
    }
    store_resolved_requires(&lookup.resolver, file, resolved_modules, phantom_acc);
    Ok(())
}
