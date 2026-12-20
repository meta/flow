/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

mod builders;
#[doc(hidden)]
pub mod component_lowering;
#[doc(hidden)]
pub mod enum_lowering;
mod error;
mod gen_id;
#[doc(hidden)]
pub mod match_lowering;
#[doc(hidden)]
pub mod record_lowering;
#[doc(hidden)]
pub mod strip_flow;

use dupe::Dupe;
pub use enum_lowering::EnumRuntime;
pub use error::BabelLoweringError;

use crate::ast;
use crate::loc::Loc;

pub struct BabelLoweringOptions {
    pub lower_enums: bool,
    pub enum_runtime: EnumRuntime,
    pub react_runtime_target: ReactRuntimeTarget,
}

pub const COMPONENT_FUNCTION_FLAG: u32 = 1 << 0;
pub const HOOK_FUNCTION_FLAG: u32 = 1 << 1;
pub const COMPONENT_PATTERN_OPTIONAL_FLAG: u32 = 1 << 2;
pub const COMPONENT_REST_TYPE_ANNOTATION_FLAG: u32 = 1 << 3;

pub struct BabelMetadata {
    component: component_lowering::ComponentMetadata,
}

impl BabelMetadata {
    pub fn flags_for_loc(&self, loc: &Loc) -> u32 {
        let mut flags = 0;
        if self.component.component_functions.contains(loc) {
            flags |= COMPONENT_FUNCTION_FLAG;
        }
        if self.component.hook_functions.contains(loc) {
            flags |= HOOK_FUNCTION_FLAG;
        }
        if self
            .component
            .component_patterns_with_optional
            .contains(loc)
        {
            flags |= COMPONENT_PATTERN_OPTIONAL_FLAG;
        }
        if self
            .component
            .component_rests_with_type_annotation
            .contains(loc)
        {
            flags |= COMPONENT_REST_TYPE_ANNOTATION_FLAG;
        }
        flags
    }
}

pub struct BabelProgram {
    pub program: ast::Program<Loc, Loc>,
    pub metadata: BabelMetadata,
}

#[derive(Debug, Clone, Copy, Default)]
pub enum ReactRuntimeTarget {
    #[default]
    React18,
    React19,
}

pub fn lower_program(
    source: &str,
    program: &ast::Program<Loc, Loc>,
    options: &BabelLoweringOptions,
) -> Result<BabelProgram, BabelLoweringError> {
    let program = if options.lower_enums {
        enum_lowering::lower_program(program, options.enum_runtime.dupe())
    } else {
        program.clone()
    };

    // Each pass below maps the whole tree, so one runs only on a program that can hold what it
    // lowers. The lexer gives `match` as a keyword, and the parser takes `component` and `hook` as
    // one, only for a word that the source spells out with no escape, so no such syntax stands in a
    // source without the word.
    let program = if source.contains("match") {
        match_lowering::lower_program(source, &program)?
    } else {
        program
    };
    let (program, component) = if source.contains("component") || source.contains("hook") {
        component_lowering::lower_program(&program, options.react_runtime_target)?
    } else {
        (program, component_lowering::ComponentMetadata::default())
    };
    // A record expression, `Point {x: 1}`, has no keyword to look for in the source.
    let program = if record_lowering::holds_record(&program) {
        record_lowering::lower_program(&program)?
    } else {
        program
    };
    let program = strip_flow::lower_program(&program);

    Ok(BabelProgram {
        program,
        metadata: BabelMetadata { component },
    })
}
