/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::ops::ControlFlow;
use std::ops::Deref;

use dupe::Dupe;
use flow_data_structure_wrapper::smol_str::FlowSmolStr;
use flow_parser::ast;
use flow_parser::ast::expression::ExpressionInner;
use flow_parser::loc::Loc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExportResolution<T> {
    Matched(T),
    Blocked,
    NoMatchingCondition,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ConditionValue {
    Null,
    Path(FlowSmolStr),
    Nested(Vec<(FlowSmolStr, ConditionValue)>),
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ExportConditionMap {
    conditions: Vec<(FlowSmolStr, ConditionValue)>,
}

impl ExportConditionMap {
    pub fn empty() -> Self {
        ExportConditionMap {
            conditions: Vec::new(),
        }
    }

    pub fn create(conditions: Vec<(FlowSmolStr, ConditionValue)>) -> Self {
        ExportConditionMap { conditions }
    }

    fn create_from_shorthand_value(value: ConditionValue) -> Self {
        let conditions = vec![(FlowSmolStr::new("default"), value)];
        ExportConditionMap::create(conditions)
    }

    pub fn create_from_shorthand(path: FlowSmolStr) -> Self {
        ExportConditionMap::create_from_shorthand_value(ConditionValue::Path(path))
    }

    pub fn resolve_package_target<T>(
        &self,
        pattern_match: Option<&str>,
        valid_conditions: &[impl AsRef<str>],
        mut try_resolve: impl FnMut(&str) -> ControlFlow<Option<T>>,
    ) -> ExportResolution<T> {
        let mut saw_targeted_target = false;
        match pick_target(
            valid_conditions,
            pattern_match,
            &self.conditions,
            &mut saw_targeted_target,
            &mut try_resolve,
        ) {
            ControlFlow::Break(result) => result,
            ControlFlow::Continue(()) => {
                if saw_targeted_target {
                    ExportResolution::Blocked
                } else {
                    ExportResolution::NoMatchingCondition
                }
            }
        }
    }

    pub fn parse(expr: &ast::expression::Expression<Loc, Loc>) -> Option<Self> {
        match expr.deref() {
            ExpressionInner::NullLiteral { .. } => Some(
                ExportConditionMap::create_from_shorthand_value(ConditionValue::Null),
            ),
            ExpressionInner::StringLiteral { inner, .. } => Some(
                ExportConditionMap::create_from_shorthand(inner.value.dupe()),
            ),
            ExpressionInner::Object { inner, .. } => {
                let conditions = parse_condition_map(&inner.properties);
                Some(ExportConditionMap::create(conditions))
            }
            _ => None,
        }
    }
}

fn is_targeted_condition(valid_conditions: &[impl AsRef<str>], candidate_condition: &str) -> bool {
    valid_conditions
        .iter()
        .any(|c| c.as_ref() == candidate_condition)
        || candidate_condition == "default"
}

fn pick_target<T>(
    valid_conditions: &[impl AsRef<str>],
    pattern_match: Option<&str>,
    conditions: &[(FlowSmolStr, ConditionValue)],
    saw_targeted_target: &mut bool,
    try_resolve: &mut impl FnMut(&str) -> ControlFlow<Option<T>>,
) -> ControlFlow<ExportResolution<T>> {
    for (candidate_condition, value) in conditions {
        if !is_targeted_condition(valid_conditions, candidate_condition.as_str()) {
            continue;
        }
        match value {
            ConditionValue::Null => {
                return ControlFlow::Break(ExportResolution::Blocked);
            }
            ConditionValue::Nested(child_condition_map) => {
                pick_target(
                    valid_conditions,
                    pattern_match,
                    child_condition_map,
                    saw_targeted_target,
                    try_resolve,
                )?;
            }
            ConditionValue::Path(target_path) => {
                *saw_targeted_target = true;
                let result = match pattern_match {
                    Some(pattern_match) => {
                        let resolved_path = target_path.replacen('*', pattern_match, 1);
                        try_resolve(&resolved_path)
                    }
                    None => try_resolve(target_path.as_str()),
                };
                match result {
                    ControlFlow::Break(Some(dep)) => {
                        return ControlFlow::Break(ExportResolution::Matched(dep));
                    }
                    ControlFlow::Break(None) => {
                        return ControlFlow::Break(ExportResolution::NoMatchingCondition);
                    }
                    ControlFlow::Continue(()) => {}
                }
            }
        }
    }
    ControlFlow::Continue(())
}

fn parse_condition_property_value(
    expr: &ast::expression::Expression<Loc, Loc>,
) -> Option<ConditionValue> {
    match expr.deref() {
        ExpressionInner::NullLiteral { .. } => Some(ConditionValue::Null),
        ExpressionInner::StringLiteral { inner, .. } => {
            Some(ConditionValue::Path(inner.value.dupe()))
        }
        ExpressionInner::Object { inner, .. } => Some(ConditionValue::Nested(parse_condition_map(
            &inner.properties,
        ))),
        _ => None,
    }
}

fn parse_condition_property(
    property: &ast::expression::object::Property<Loc, Loc>,
) -> Option<(FlowSmolStr, ConditionValue)> {
    if let ast::expression::object::Property::NormalProperty(
        ast::expression::object::NormalProperty::Init {
            key: ast::expression::object::Key::StringLiteral((_loc, lit)),
            value,
            ..
        },
    ) = property
    {
        if let Some(value) = parse_condition_property_value(value) {
            return Some((lit.value.dupe(), value));
        }
    }
    None
}

fn parse_condition_map(
    properties: &[ast::expression::object::Property<Loc, Loc>],
) -> Vec<(FlowSmolStr, ConditionValue)> {
    properties
        .iter()
        .filter_map(parse_condition_property)
        .collect()
}
