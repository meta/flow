// Go `internal/contentmapper/filematcher.go`. It lives in tsoptions with the other content-mapper definitions
// (contentmappers.rs, notes/contentmappers.md "Crate layout"): ParsedCommandLine builds it, and the checker,
// transformers and output paths use it.

use std::sync::Arc;

use tsrs_core::tspath::{self, ExtensionRewrite};
use tsrs_vfs::vfsmatch::{self, SpecMatcher};

use crate::contentmappers::Mapper;

// FileMatcher is the static, host-independent file association data for a project.
// filematcher.go:9
#[derive(Debug)]
pub struct FileMatcher {
    mappers: Arc<[Mapper]>,
    includes: Vec<Option<SpecMatcher>>,
    use_case_sensitive_file_names: bool,
    // The directory the includes are relative to, for `resolution_inputs_key`.
    base_directory: String,
}

// filematcher.go:15
pub fn new_file_matcher(
    mappers: Arc<[Mapper]>,
    base_directory: &str,
    use_case_sensitive_file_names: bool,
) -> FileMatcher {
    let includes = mappers
        .iter()
        .map(|mapper| {
            vfsmatch::new_spec_matcher(
                mapper.definition.include.as_deref().unwrap_or(&[]),
                base_directory,
                vfsmatch::Usage::ContentMapperInclude,
                use_case_sensitive_file_names,
            )
        })
        .collect();
    FileMatcher {
        mappers,
        includes,
        use_case_sensitive_file_names,
        base_directory: base_directory.to_string(),
    }
}

impl FileMatcher {
    // filematcher.go:23
    pub fn get_mapper_for_file_name(&self, file_name: &str) -> Option<&Mapper> {
        self.match_(file_name).0
    }

    // filematcher.go:28
    pub fn extension_for_file_name(&self, file_name: &str) -> String {
        self.match_(file_name).1
    }

    // filematcher.go:33 (Go's nil receiver is `Option<&FileMatcher>` at the callers that can pass one.)
    fn match_(&self, file_name: &str) -> (Option<&Mapper>, String) {
        let mut fallback = None;
        let mut longest_extension = String::new();
        for (i, mapper) in self.mappers.iter().enumerate() {
            let extension = longest_extension_of(
                file_name,
                &mapper.definition.extensions,
                self.use_case_sensitive_file_names,
            );
            if extension.is_empty() {
                continue;
            }
            if mapper.definition.include.is_some() {
                let Some(matcher) = &self.includes[i] else {
                    // An empty include matches nothing.
                    continue;
                };
                if !matcher.match_file_name(file_name) {
                    continue;
                }
                return (Some(mapper), extension);
            }
            if extension.len() > longest_extension.len() {
                fallback = Some(mapper);
                longest_extension = extension;
            }
        }
        (fallback, longest_extension)
    }

    // HasRegisteredExtension reports whether any mapper registers the file's extension.
    // filematcher.go:64
    pub fn has_registered_extension(&self, file_name: &str) -> bool {
        self.mappers.iter().any(|mapper| {
            !longest_extension_of(
                file_name,
                &mapper.definition.extensions,
                self.use_case_sensitive_file_names,
            )
            .is_empty()
        })
    }

    // IsUnclaimed reports whether a registered extension matches but no mapper claims the file.
    // filematcher.go:76
    pub fn is_unclaimed(&self, file_name: &str) -> bool {
        self.has_registered_extension(file_name)
            && self.get_mapper_for_file_name(file_name).is_none()
    }
}

impl tsrs_module::ContentMapperFileMatcher for FileMatcher {
    fn has_registered_extension(&self, file_name: &str) -> bool {
        FileMatcher::has_registered_extension(self, file_name)
    }

    fn is_unclaimed(&self, file_name: &str) -> bool {
        FileMatcher::is_unclaimed(self, file_name)
    }

    // The mappers' extensions and includes, and what the includes are matched against.
    fn resolution_inputs_key(&self) -> String {
        if self.mappers.is_empty() {
            return String::new();
        }
        let mappers: Vec<_> = self
            .mappers
            .iter()
            .map(|m| (&m.definition.extensions, m.definition.include.as_deref()))
            .collect();
        format!("{:?}", (&self.base_directory, self.use_case_sensitive_file_names, mappers))
    }
}

// Go `RootedFilePath.LongestExtension(extensions, caseSensitivity)`.
fn longest_extension_of(
    file_name: &str,
    extensions: &[String],
    use_case_sensitive_file_names: bool,
) -> String {
    let extensions: Vec<&str> = extensions.iter().map(String::as_str).collect();
    tspath::get_longest_extension_from_path(file_name, &extensions, !use_case_sensitive_file_names)
}

// Go `(*FileMatcher).IsUnclaimed` on a possibly nil matcher.
pub fn is_unclaimed(matcher: Option<&FileMatcher>, file_name: &str) -> bool {
    matcher.is_some_and(|matcher| matcher.is_unclaimed(file_name))
}

// RewritesForImport uses the source-relative spelling of the import, not its resolved target.
// The checker validates any disagreement with resolution.
// filematcher.go:76. tsrs returns an empty list at once: Go filters it to the same empty list after resolving the
// path, and a project without content mappers would otherwise pay for that on every import.
pub fn rewrites_for_import<'a>(
    rewrites: &'a [ExtensionRewrite],
    importing_file: &str,
    specifier: &str,
    extension_for_file_name: Option<&dyn Fn(&str) -> String>,
    use_case_sensitive_file_names: bool,
) -> &'a [ExtensionRewrite] {
    if rewrites.is_empty() {
        return rewrites;
    }
    if !importing_file.is_empty()
        && let Some(extension_for_file_name) = extension_for_file_name
        && tspath::path_is_relative(specifier)
    {
        let path = tspath::get_normalized_absolute_path(
            specifier,
            &tspath::get_directory_path(importing_file),
        );
        return filter_extension_rewrites(
            rewrites,
            &extension_for_file_name(&path),
            use_case_sensitive_file_names,
        );
    }
    rewrites
}

// FilterExtensionRewrites selects the rewrite for the winning mapper's extension, rather than a
// longer extension registered by a mapper that does not claim this file.
// filematcher.go:86. tsrs skips canonicalizing the extension when there is nothing to match it against.
pub fn filter_extension_rewrites<'a>(
    rewrites: &'a [ExtensionRewrite],
    extension: &str,
    use_case_sensitive_file_names: bool,
) -> &'a [ExtensionRewrite] {
    if !extension.is_empty() && !rewrites.is_empty() {
        let canonical_extension =
            tspath::get_canonical_file_name(extension, use_case_sensitive_file_names);
        for (i, rewrite) in rewrites.iter().enumerate() {
            if tspath::get_canonical_file_name(&rewrite.source, use_case_sensitive_file_names)
                == canonical_extension
            {
                return &rewrites[i..=i];
            }
        }
    }
    &[]
}
