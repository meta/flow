// @lint-ignore-every LICENSELINT
//! Methods defined in the [ECMAScript Language Specification](https://tc39.es/ecma262).
//!
//! # Cargo features
//!
//! - `side_effects`: Enables side-effect analysis.
//! - `constant_evaluation`: Enables constant evaluation and implies `side_effects`.

// [Syntax-Directed Operations](https://tc39.es/ecma262/#sec-syntax-directed-operations)
mod bound_names;
mod contains_super;
mod is_simple_parameter_list;
mod private_bound_identifiers;
mod prop_name;

// Abstract Operations
mod array_join;
#[cfg(feature = "constant_evaluation")]
mod is_less_than;
mod string_char_at;
mod string_char_code_at;
mod string_index_of;
mod string_last_index_of;
mod string_search;
mod string_to_big_int;
mod string_to_number;
mod to_big_int;
mod to_boolean;
mod to_int_32;
mod to_integer_or_infinity;
mod to_number;
mod to_numeric;
mod to_primitive;
mod to_string;
mod value;
mod value_type;

// other
mod to_integer_index;

#[cfg(feature = "constant_evaluation")]
pub mod constant_evaluation;
mod global_context;
mod number_literal;
#[cfg(feature = "side_effects")]
pub mod side_effects;

pub use self::array_join::ArrayJoin;
pub use self::bound_names::BoundNames;
pub use self::contains_super::ContainsSuper;
pub use self::global_context::GlobalContext;
pub use self::global_context::WithoutGlobalReferenceInformation;
pub use self::is_simple_parameter_list::IsSimpleParameterList;
pub use self::number_literal::with_number_literal;
pub use self::private_bound_identifiers::PrivateBoundIdentifiers;
pub use self::prop_name::PropName;
pub use self::string_char_at::StringCharAt;
pub use self::string_char_at::StringCharAtResult;
pub use self::string_char_code_at::StringCharCodeAt;
pub use self::string_index_of::StringIndexOf;
pub use self::string_last_index_of::StringLastIndexOf;
pub use self::string_to_big_int::StringToBigInt;
pub use self::string_to_number::StringToNumber;
pub use self::to_big_int::ToBigInt;
pub use self::to_boolean::ToBoolean;
pub use self::to_int_32::ToInt32;
pub use self::to_int_32::ToUint32;
pub use self::to_integer_index::ToIntegerIndex;
pub use self::to_number::ToNumber;
pub use self::to_primitive::ToPrimitive;
pub use self::to_string::ToJsString;
pub use self::value::ConstantValue;
pub use self::value_type::DetermineValueType;
pub use self::value_type::ValueType;
