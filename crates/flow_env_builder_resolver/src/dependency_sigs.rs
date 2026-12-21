/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use flow_aloc::ALoc;
use flow_common::options::JsxMode;
use flow_common::options::ReactRuntime;
use flow_parser::file_key::FileKey;
use flow_typing_errors::error_message::ErrorMessage;

pub trait Context {
    fn enable_enums(&self) -> bool;
    fn file(&self) -> FileKey;
    fn jsx(&self) -> JsxMode;
    fn react_runtime(&self) -> ReactRuntime;
    fn enable_const_params(&self) -> bool;
    fn strict_property_initialization(&self) -> bool;
    fn ban_declare_function_with_implementation(&self) -> bool;
    fn stylex_shorthand_prop(&self) -> Option<&str>;
    fn object_this(&self) -> bool {
        false
    }
    /// Whether the top-level `declare module` block `name` of the file augments a module.
    fn augments_module(&mut self, _name: &str) -> bool {
        false
    }
    /// Whether the augmentation target (`None` = global scope, `Some(spec)` = augmented module)
    /// declares `name` in the type namespace (including classes, enums, namespaces, and
    /// namespace-merged functions/variables).
    fn has_augmentation_target_type(&mut self, _module: Option<&str>, _name: &str) -> bool {
        false
    }
    /// Whether the augmentation target (`None` = global scope, `Some(spec)` = augmented module)
    /// declares `name` in the value namespace.
    fn has_augmentation_target_value(&mut self, _module: Option<&str>, _name: &str) -> bool {
        false
    }
    fn jsdoc_types(&self) -> flow_parser_utils::jsdoc_type::JsdocTypeMap<ALoc> {
        flow_parser_utils::jsdoc_type::JsdocTypeMap::empty()
    }
    fn add_exhaustive_check(&mut self, loc: ALoc, cases: (Vec<ALoc>, bool));
    fn exhaustive_check(&self, loc: &ALoc) -> Option<(Vec<ALoc>, bool)>;
}

pub trait Flow {
    type Cx;
    fn add_output(cx: &mut Self::Cx, error: ErrorMessage<ALoc>);
}
