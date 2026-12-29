/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Minimal `oxc-schemars 0.9` API shim for Flow's vendored Oxc crates.
//!
//! Upstream Oxc linter config and rule option structs derive and implement
//! `schemars::JsonSchema` against `oxc-schemars 0.9` (for website schema docs).
//! `oxlint` itself does not emit JSON schemas at runtime, so this lightweight
//! shim keeps upstream rule option files compiling cleanly without modifying
//! `third-party/rust`.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::HashMap;
use std::collections::HashSet;
use std::hash::BuildHasher;
use std::path::Path;
use std::path::PathBuf;

pub use flow_oxc_schemars_derive::JsonSchema;

pub type Map<K, V> = BTreeMap<K, V>;
pub type Set<T> = BTreeSet<T>;

pub mod r#gen {
    pub use crate::SchemaGenerator;
}

#[derive(Debug, Default, Clone)]
pub struct SchemaGenerator {
    definitions: Map<String, schema::Schema>,
}

impl SchemaGenerator {
    pub fn subschema_for<T: ?Sized + JsonSchema>(&mut self) -> schema::Schema {
        T::json_schema(self)
    }

    pub fn root_schema_for<T: ?Sized + JsonSchema>(&mut self) -> schema::RootSchema {
        schema::RootSchema {
            schema: T::json_schema(self).into_object(),
            definitions: self.definitions.clone(),
        }
    }

    pub fn dereference<'a>(&'a self, schema: &'a schema::Schema) -> Option<&'a schema::Schema> {
        let schema::Schema::Object(obj) = schema else {
            return None;
        };
        let reference = obj.reference.as_deref()?;
        let name = reference
            .strip_prefix("#/definitions/")
            .unwrap_or(reference);
        self.definitions.get(name)
    }
}

pub trait JsonSchema {
    fn schema_name() -> String;

    fn schema_id() -> Cow<'static, str> {
        Cow::Owned(Self::schema_name())
    }

    fn is_referenceable() -> bool {
        true
    }

    fn json_schema(r#gen: &mut SchemaGenerator) -> schema::Schema;
}

pub mod schema {
    use serde::Deserialize;
    use serde::Serialize;

    use crate::Map;
    use crate::Set;

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    #[serde(untagged)]
    pub enum Schema {
        Bool(bool),
        Object(SchemaObject),
    }

    impl Default for Schema {
        fn default() -> Self {
            Self::Object(SchemaObject::default())
        }
    }

    impl Schema {
        pub fn into_object(self) -> SchemaObject {
            match self {
                Self::Object(obj) => obj,
                Self::Bool(_) => SchemaObject::default(),
            }
        }
    }

    impl From<SchemaObject> for Schema {
        fn from(obj: SchemaObject) -> Self {
            Self::Object(obj)
        }
    }

    impl From<bool> for Schema {
        fn from(value: bool) -> Self {
            Self::Bool(value)
        }
    }

    #[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
    pub struct RootSchema {
        pub schema: SchemaObject,
        pub definitions: Map<String, Schema>,
    }

    #[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
    pub struct SchemaObject {
        pub metadata: Option<Box<Metadata>>,
        pub instance_type: Option<SingleOrVec<InstanceType>>,
        pub format: Option<String>,
        pub enum_values: Option<Vec<serde_json::Value>>,
        pub const_value: Option<serde_json::Value>,
        pub subschemas: Option<Box<SubschemaValidation>>,
        pub number: Option<Box<NumberValidation>>,
        pub string: Option<Box<StringValidation>>,
        pub array: Option<Box<ArrayValidation>>,
        pub object: Option<Box<ObjectValidation>>,
        pub reference: Option<String>,
        pub extensions: Map<String, serde_json::Value>,
    }

    impl SchemaObject {
        pub fn metadata(&mut self) -> &mut Metadata {
            self.metadata.get_or_insert_with(Default::default)
        }

        pub fn subschemas(&mut self) -> &mut SubschemaValidation {
            self.subschemas.get_or_insert_with(Default::default)
        }

        pub fn number(&mut self) -> &mut NumberValidation {
            self.number.get_or_insert_with(Default::default)
        }

        pub fn string(&mut self) -> &mut StringValidation {
            self.string.get_or_insert_with(Default::default)
        }

        pub fn array(&mut self) -> &mut ArrayValidation {
            self.array.get_or_insert_with(Default::default)
        }

        pub fn object(&mut self) -> &mut ObjectValidation {
            self.object.get_or_insert_with(Default::default)
        }
    }

    #[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
    pub struct Metadata {
        pub id: Option<String>,
        pub title: Option<String>,
        pub description: Option<String>,
        pub default: Option<serde_json::Value>,
        pub deprecated: bool,
        pub read_only: bool,
        pub write_only: bool,
        pub examples: Vec<serde_json::Value>,
    }

    #[derive(
        Debug,
        Clone,
        Copy,
        PartialEq,
        Eq,
        PartialOrd,
        Ord,
        Hash,
        Serialize,
        Deserialize
    )]
    #[serde(rename_all = "camelCase")]
    pub enum InstanceType {
        Null,
        Boolean,
        Object,
        Array,
        Number,
        String,
        Integer,
    }

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    #[serde(untagged)]
    pub enum SingleOrVec<T> {
        Single(Box<T>),
        Vec(Vec<T>),
    }

    impl<T> From<T> for SingleOrVec<T> {
        fn from(value: T) -> Self {
            Self::Single(Box::new(value))
        }
    }

    impl<T> From<Vec<T>> for SingleOrVec<T> {
        fn from(values: Vec<T>) -> Self {
            Self::Vec(values)
        }
    }

    #[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
    pub struct SubschemaValidation {
        pub all_of: Option<Vec<Schema>>,
        pub any_of: Option<Vec<Schema>>,
        pub one_of: Option<Vec<Schema>>,
        pub not: Option<Box<Schema>>,
        pub if_schema: Option<Box<Schema>>,
        pub then_schema: Option<Box<Schema>>,
        pub else_schema: Option<Box<Schema>>,
    }

    #[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
    pub struct NumberValidation {
        pub multiple_of: Option<f64>,
        pub maximum: Option<f64>,
        pub exclusive_maximum: Option<f64>,
        pub minimum: Option<f64>,
        pub exclusive_minimum: Option<f64>,
    }

    #[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
    pub struct StringValidation {
        pub max_length: Option<u32>,
        pub min_length: Option<u32>,
        pub pattern: Option<String>,
    }

    #[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
    pub struct ArrayValidation {
        pub items: Option<SingleOrVec<Schema>>,
        pub additional_items: Option<Box<Schema>>,
        pub max_items: Option<u32>,
        pub min_items: Option<u32>,
        pub unique_items: Option<bool>,
        pub contains: Option<Box<Schema>>,
    }

    #[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
    pub struct ObjectValidation {
        pub max_properties: Option<u32>,
        pub min_properties: Option<u32>,
        pub required: Set<String>,
        pub properties: Map<String, Schema>,
        pub pattern_properties: Map<String, Schema>,
        pub additional_properties: Option<Box<Schema>>,
        pub property_names: Option<Box<Schema>>,
    }
}

#[macro_export]
macro_rules! schema_for {
    ($type:ty) => {{
        let mut generator = $crate::SchemaGenerator::default();
        generator.root_schema_for::<$type>()
    }};
}

macro_rules! impl_primitive_schema {
    ($ty:ty, $name:expr, $instance:expr) => {
        impl JsonSchema for $ty {
            fn schema_name() -> String {
                $name.to_owned()
            }

            fn is_referenceable() -> bool {
                false
            }

            fn json_schema(_gen: &mut SchemaGenerator) -> schema::Schema {
                schema::SchemaObject {
                    instance_type: Some($instance.into()),
                    ..Default::default()
                }
                .into()
            }
        }
    };
}

impl_primitive_schema!(bool, "boolean", schema::InstanceType::Boolean);
impl_primitive_schema!(i8, "int8", schema::InstanceType::Integer);
impl_primitive_schema!(i16, "int16", schema::InstanceType::Integer);
impl_primitive_schema!(i32, "int32", schema::InstanceType::Integer);
impl_primitive_schema!(i64, "int64", schema::InstanceType::Integer);
impl_primitive_schema!(i128, "int128", schema::InstanceType::Integer);
impl_primitive_schema!(isize, "int", schema::InstanceType::Integer);
impl_primitive_schema!(u8, "uint8", schema::InstanceType::Integer);
impl_primitive_schema!(u16, "uint16", schema::InstanceType::Integer);
impl_primitive_schema!(u32, "uint32", schema::InstanceType::Integer);
impl_primitive_schema!(u64, "uint64", schema::InstanceType::Integer);
impl_primitive_schema!(u128, "uint128", schema::InstanceType::Integer);
impl_primitive_schema!(usize, "uint", schema::InstanceType::Integer);
impl_primitive_schema!(f32, "float", schema::InstanceType::Number);
impl_primitive_schema!(f64, "double", schema::InstanceType::Number);
impl_primitive_schema!(char, "string", schema::InstanceType::String);
impl_primitive_schema!(str, "string", schema::InstanceType::String);
impl_primitive_schema!(String, "string", schema::InstanceType::String);
impl_primitive_schema!(Path, "string", schema::InstanceType::String);
impl_primitive_schema!(PathBuf, "string", schema::InstanceType::String);
impl_primitive_schema!(regex::Regex, "string", schema::InstanceType::String);
impl_primitive_schema!((), "null", schema::InstanceType::Null);

impl JsonSchema for serde_json::Value {
    fn schema_name() -> String {
        "AnyValue".to_owned()
    }

    fn json_schema(_gen: &mut SchemaGenerator) -> schema::Schema {
        schema::Schema::Bool(true)
    }
}

impl JsonSchema for serde_json::Map<String, serde_json::Value> {
    fn schema_name() -> String {
        "Map_of_AnyValue".to_owned()
    }

    fn json_schema(_gen: &mut SchemaGenerator) -> schema::Schema {
        schema::SchemaObject {
            instance_type: Some(schema::InstanceType::Object.into()),
            ..Default::default()
        }
        .into()
    }
}

impl<T: ?Sized + JsonSchema> JsonSchema for &T {
    fn schema_name() -> String {
        T::schema_name()
    }

    fn is_referenceable() -> bool {
        T::is_referenceable()
    }

    fn json_schema(r#gen: &mut SchemaGenerator) -> schema::Schema {
        T::json_schema(r#gen)
    }
}

impl<T: ?Sized + JsonSchema> JsonSchema for Box<T> {
    fn schema_name() -> String {
        T::schema_name()
    }

    fn is_referenceable() -> bool {
        T::is_referenceable()
    }

    fn json_schema(r#gen: &mut SchemaGenerator) -> schema::Schema {
        T::json_schema(r#gen)
    }
}

impl<T: ?Sized + ToOwned + JsonSchema> JsonSchema for Cow<'_, T> {
    fn schema_name() -> String {
        T::schema_name()
    }

    fn is_referenceable() -> bool {
        T::is_referenceable()
    }

    fn json_schema(r#gen: &mut SchemaGenerator) -> schema::Schema {
        T::json_schema(r#gen)
    }
}

impl<T: JsonSchema> JsonSchema for Option<T> {
    fn schema_name() -> String {
        format!("Nullable_{}", T::schema_name())
    }

    fn json_schema(r#gen: &mut SchemaGenerator) -> schema::Schema {
        T::json_schema(r#gen)
    }
}

impl<T: JsonSchema> JsonSchema for Vec<T> {
    fn schema_name() -> String {
        format!("Array_of_{}", T::schema_name())
    }

    fn json_schema(r#gen: &mut SchemaGenerator) -> schema::Schema {
        schema::SchemaObject {
            instance_type: Some(schema::InstanceType::Array.into()),
            array: Some(Box::new(schema::ArrayValidation {
                items: Some(r#gen.subschema_for::<T>().into()),
                ..Default::default()
            })),
            ..Default::default()
        }
        .into()
    }
}

impl<T: JsonSchema> JsonSchema for [T] {
    fn schema_name() -> String {
        format!("Array_of_{}", T::schema_name())
    }

    fn json_schema(r#gen: &mut SchemaGenerator) -> schema::Schema {
        Vec::<T>::json_schema(r#gen)
    }
}

impl<T: JsonSchema, const N: usize> JsonSchema for [T; N] {
    fn schema_name() -> String {
        format!("Array_of_{}", T::schema_name())
    }

    fn json_schema(r#gen: &mut SchemaGenerator) -> schema::Schema {
        Vec::<T>::json_schema(r#gen)
    }
}

impl<T: JsonSchema, const N: usize> JsonSchema for smallvec::SmallVec<T, N> {
    fn schema_name() -> String {
        format!("Array_of_{}", T::schema_name())
    }

    fn json_schema(r#gen: &mut SchemaGenerator) -> schema::Schema {
        Vec::<T>::json_schema(r#gen)
    }
}

impl<K, V: JsonSchema, S> JsonSchema for HashMap<K, V, S> {
    fn schema_name() -> String {
        format!("Map_of_{}", V::schema_name())
    }

    fn json_schema(r#gen: &mut SchemaGenerator) -> schema::Schema {
        schema::SchemaObject {
            instance_type: Some(schema::InstanceType::Object.into()),
            object: Some(Box::new(schema::ObjectValidation {
                additional_properties: Some(Box::new(r#gen.subschema_for::<V>())),
                ..Default::default()
            })),
            ..Default::default()
        }
        .into()
    }
}

impl<K, V: JsonSchema> JsonSchema for BTreeMap<K, V> {
    fn schema_name() -> String {
        format!("Map_of_{}", V::schema_name())
    }

    fn json_schema(r#gen: &mut SchemaGenerator) -> schema::Schema {
        schema::SchemaObject {
            instance_type: Some(schema::InstanceType::Object.into()),
            object: Some(Box::new(schema::ObjectValidation {
                additional_properties: Some(Box::new(r#gen.subschema_for::<V>())),
                ..Default::default()
            })),
            ..Default::default()
        }
        .into()
    }
}

impl<K, V: JsonSchema, S> JsonSchema for indexmap::IndexMap<K, V, S> {
    fn schema_name() -> String {
        format!("Map_of_{}", V::schema_name())
    }

    fn json_schema(r#gen: &mut SchemaGenerator) -> schema::Schema {
        schema::SchemaObject {
            instance_type: Some(schema::InstanceType::Object.into()),
            object: Some(Box::new(schema::ObjectValidation {
                additional_properties: Some(Box::new(r#gen.subschema_for::<V>())),
                ..Default::default()
            })),
            ..Default::default()
        }
        .into()
    }
}

impl<T: JsonSchema, S: BuildHasher> JsonSchema for HashSet<T, S> {
    fn schema_name() -> String {
        format!("Set_of_{}", T::schema_name())
    }

    fn json_schema(r#gen: &mut SchemaGenerator) -> schema::Schema {
        Vec::<T>::json_schema(r#gen)
    }
}

impl<T: JsonSchema> JsonSchema for BTreeSet<T> {
    fn schema_name() -> String {
        format!("Set_of_{}", T::schema_name())
    }

    fn json_schema(r#gen: &mut SchemaGenerator) -> schema::Schema {
        Vec::<T>::json_schema(r#gen)
    }
}

impl<T: JsonSchema, S> JsonSchema for indexmap::IndexSet<T, S> {
    fn schema_name() -> String {
        format!("Set_of_{}", T::schema_name())
    }

    fn json_schema(r#gen: &mut SchemaGenerator) -> schema::Schema {
        Vec::<T>::json_schema(r#gen)
    }
}

impl<A: JsonSchema, B: JsonSchema> JsonSchema for (A, B) {
    fn schema_name() -> String {
        format!("Tuple_{}_{}", A::schema_name(), B::schema_name())
    }

    fn json_schema(r#gen: &mut SchemaGenerator) -> schema::Schema {
        schema::SchemaObject {
            instance_type: Some(schema::InstanceType::Array.into()),
            array: Some(Box::new(schema::ArrayValidation {
                items: Some(schema::SingleOrVec::Vec(vec![
                    r#gen.subschema_for::<A>(),
                    r#gen.subschema_for::<B>(),
                ])),
                ..Default::default()
            })),
            ..Default::default()
        }
        .into()
    }
}

impl<A: JsonSchema, B: JsonSchema, C: JsonSchema> JsonSchema for (A, B, C) {
    fn schema_name() -> String {
        format!(
            "Tuple_{}_{}_{}",
            A::schema_name(),
            B::schema_name(),
            C::schema_name()
        )
    }

    fn json_schema(r#gen: &mut SchemaGenerator) -> schema::Schema {
        schema::SchemaObject {
            instance_type: Some(schema::InstanceType::Array.into()),
            array: Some(Box::new(schema::ArrayValidation {
                items: Some(schema::SingleOrVec::Vec(vec![
                    r#gen.subschema_for::<A>(),
                    r#gen.subschema_for::<B>(),
                    r#gen.subschema_for::<C>(),
                ])),
                ..Default::default()
            })),
            ..Default::default()
        }
        .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smallvec_schema_matches_vec() {
        type InlineStrings = smallvec::SmallVec<String, 2>;

        assert_eq!(InlineStrings::schema_name(), Vec::<String>::schema_name());
        assert_eq!(
            SchemaGenerator::default().root_schema_for::<InlineStrings>(),
            SchemaGenerator::default().root_schema_for::<Vec<String>>(),
        );
    }
}
