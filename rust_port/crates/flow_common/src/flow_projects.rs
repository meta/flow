/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::collections::BTreeMap;

use flow_data_structure_wrapper::smol_str::FlowSmolStr;
use regex::Regex;
use vec1::Vec1;

use crate::bitset::Bitset;

#[derive(Debug, Clone)]
pub struct ProjectsOptions {
    pub projects: Vec1<FlowSmolStr>,
    pub projects_overlap_mapping: BTreeMap<usize, Bitset>,
    pub projects_path_mapping: Vec<(Regex, Bitset)>,
    pub projects_strict_boundary: bool,
}

impl Default for ProjectsOptions {
    fn default() -> Self {
        Self {
            projects: Vec1::new(FlowSmolStr::new_inline("default")),
            projects_overlap_mapping: BTreeMap::new(),
            projects_path_mapping: vec![],
            projects_strict_boundary: false,
        }
    }
}

fn index_of(projects: &Vec1<FlowSmolStr>, name: &str) -> usize {
    projects.iter().position(|n| n == name).unwrap()
}

impl ProjectsOptions {
    pub fn mk(
        projects: Vec1<FlowSmolStr>,
        projects_overlap_mapping: BTreeMap<FlowSmolStr, Vec<FlowSmolStr>>,
        map_path: impl Fn(String) -> Regex,
        projects_path_mapping: Vec<(String, Vec<FlowSmolStr>)>,
        projects_strict_boundary: bool,
    ) -> Self {
        fn list_to_bitset(projects: &Vec1<FlowSmolStr>, names: &[FlowSmolStr]) -> Bitset {
            let mut bitset = Bitset::all_zero(projects.len());
            for name in names {
                bitset = bitset.set(index_of(projects, name));
            }
            bitset
        }

        let projects_overlap_mapping: BTreeMap<usize, Bitset> = projects_overlap_mapping
            .into_iter()
            .map(|(k, ns)| (index_of(&projects, &k), list_to_bitset(&projects, &ns)))
            .collect();

        let projects_path_mapping = projects_path_mapping
            .into_iter()
            .map(|(path, ns)| (map_path(path), list_to_bitset(&projects, &ns)))
            .collect();

        Self {
            projects,
            projects_overlap_mapping,
            projects_path_mapping,
            projects_strict_boundary,
        }
    }

    /// Under `experimental.projects.strict_boundary`, a file can import Haste modules from its own
    /// projects, and a file in a single project can also import the common code that includes the
    /// project. Common code cannot import code that belongs to only one of its projects. Files that
    /// match no `experimental.projects_path_mapping` are not restricted.
    pub fn can_import_haste_module(&self, importing_file: &str, provider_file: &str) -> bool {
        if !self.projects_strict_boundary {
            return true;
        }
        let (Some(importer), Some(provider)) = (
            FlowProjects::from_path(self, importing_file),
            FlowProjects::from_path(self, provider_file),
        ) else {
            return true;
        };
        importer == provider
            || self
                .projects_overlap_mapping
                .iter()
                .any(|(i, common_project_bitset)| {
                    importer.0 == Bitset::all_zero(self.projects.len()).set(*i)
                        && provider.0 == *common_project_bitset
                })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FlowProjects(Bitset);

impl FlowProjects {
    pub fn from_bitset_unchecked(v: Bitset) -> Self {
        Self(v)
    }

    pub fn to_bitset(self) -> Bitset {
        self.0
    }

    pub fn from_project_str(opts: &ProjectsOptions, project: &str) -> Self {
        Self(Bitset::all_zero(opts.projects.len()).set(index_of(&opts.projects, project)))
    }

    pub fn from_path(opts: &ProjectsOptions, path: &str) -> Option<Self> {
        if opts.projects.len() == 1 {
            Some(Self(Bitset::all_one(1)))
        } else {
            let normalized_path = path.replace('\\', "/");
            opts.projects_path_mapping
                .iter()
                .find(|(r, _)| r.is_match(&normalized_path))
                .map(|(_, bitset)| Self(*bitset))
        }
    }
}
