/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Parses `flow_oxc_*` AST definitions, `#[estree(...)]` / `#[ast_meta]`
//! annotations, and 32-bit layouts from `assert_layouts.rs` into a unified schema.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use indexmap::IndexMap;
use regex::Regex;
use syn::Attribute;
use syn::Expr;
use syn::ExprLit;
use syn::Fields;
use syn::GenericArgument;
use syn::Item;
use syn::Lit;
use syn::PathArguments;
use syn::Type;
use syn::parse::Parser;
use syn::token::Comma;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TypeRef {
    Primitive(String),
    Named(String),
    Box(Box<TypeRef>),
    Vec(Box<TypeRef>),
    Option(Box<TypeRef>),
    Cell(Box<TypeRef>),
}

impl TypeRef {
    pub fn innermost_name(&self) -> &str {
        match self {
            Self::Primitive(n) | Self::Named(n) => n,
            Self::Box(t) | Self::Vec(t) | Self::Option(t) | Self::Cell(t) => t.innermost_name(),
        }
    }

    pub fn deser_fn_name(&self) -> String {
        match self {
            Self::Primitive(p) => match p.as_str() {
                "Str" | "&str" | "Ident" => "deserializeStr".to_string(),
                "JSStr" => "deserializeJSStr".to_string(),
                "bool" => "deserializeBool".to_string(),
                "u8" => "deserializeU8".to_string(),
                "u16" => "deserializeU16".to_string(),
                "u32" => "deserializeU32".to_string(),
                "i32" => "deserializeI32".to_string(),
                "u64" => "deserializeU64".to_string(),
                "u128" => "deserializeU128".to_string(),
                "f64" => "deserializeF64".to_string(),
                other => format!("deserialize{}", upper_first(other)),
            },
            Self::Named(n) => format!("deserialize{n}"),
            Self::Box(inner) => format!(
                "deserializeBox{}",
                strip_deser_prefix(&inner.deser_fn_name())
            ),
            Self::Vec(inner) => format!(
                "deserializeVec{}",
                strip_deser_prefix(&inner.deser_fn_name())
            ),
            Self::Option(inner) => format!(
                "deserializeOption{}",
                strip_deser_prefix(&inner.deser_fn_name())
            ),
            Self::Cell(inner) => inner.deser_fn_name(),
        }
    }
}

fn strip_deser_prefix(s: &str) -> &str {
    s.strip_prefix("deserialize").unwrap_or(s)
}

pub fn upper_first(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

pub fn snake_to_camel(s: &str) -> String {
    let s = s.strip_prefix("r#").unwrap_or(s);
    let mut out = String::with_capacity(s.len());
    let mut cap_next = false;
    for c in s.chars() {
        if c == '_' {
            cap_next = true;
        } else if cap_next {
            out.extend(c.to_uppercase());
            cap_next = false;
        } else {
            out.push(c);
        }
    }
    out
}

pub fn pascal_to_camel(s: &str) -> String {
    // Match oxc_ast_tools `convert_case::Case::Camel`: e.g. `Init` -> `init`,
    // `TSModuleDeclaration` -> `tsModuleDeclaration`, `Get` -> `get`, `In` -> `in`.
    let chars = s.chars().peekable();
    let mut out = String::with_capacity(s.len());
    let mut first = true;
    for c in chars {
        if first {
            out.extend(c.to_lowercase());
            first = false;
        } else if c.is_uppercase() {
            // Lowercase consecutive uppercase letters that are followed by another uppercase or end
            // ONLY if we are still in an all-uppercase prefix (not needed for any ESTree enum
            // variant, all fieldless ESTree variants are simple PascalCase like `Init`, `Get`,
            // `Normal`, `Maybe`, `Star`, `Script`, `Module`, `Var`, `Let`, `Const`, `Value`, `Type`).
            out.push(c);
        } else {
            out.push(c);
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Niche {
    pub offset: u32,
    pub size: u32,
    pub count_start: u32,
    pub count_end: u32,
}

impl Niche {
    pub fn new(offset: u32, size: u32, count_start: u32, count_end: u32) -> Self {
        Self {
            offset,
            size,
            count_start,
            count_end,
        }
    }

    pub fn count_max(&self) -> u32 {
        self.count_start.max(self.count_end)
    }

    /// Matches rustc 1.98+ (`rust-lang/rust#155473`) and `oxc_ast_tools::Niche::value`.
    pub fn value(&self) -> u128 {
        let max_value = match self.size {
            1 => u128::from(u8::MAX),
            2 => u128::from(u16::MAX),
            4 => u128::from(u32::MAX),
            8 => u128::from(u64::MAX),
            16 => u128::MAX,
            size => panic!("Invalid niche size: {size}"),
        };
        let valid_start = u128::from(self.count_start);
        let valid_end = max_value - u128::from(self.count_end);
        let next_up = valid_end.wrapping_add(1) & max_value;

        if valid_start == 0 && valid_end == 1 {
            return next_up;
        }

        let next_down = valid_start.wrapping_sub(1) & max_value;
        let sign_bit = (max_value >> 1) + 1;
        let signed_abs = |value: u128| {
            if value < sign_bit {
                value
            } else {
                ((!value) & max_value) + 1
            }
        };

        if signed_abs(next_down) <= signed_abs(next_up) {
            next_down
        } else {
            next_up
        }
    }
}

#[derive(Debug, Clone)]
pub struct Layout32 {
    pub size: u32,
    pub align: u32,
    pub niche: Option<Niche>,
}

impl Layout32 {
    pub fn new(size: u32, align: u32) -> Self {
        Self {
            size,
            align,
            niche: None,
        }
    }

    pub fn with_niche(size: u32, align: u32, niche: Niche) -> Self {
        Self {
            size,
            align,
            niche: Some(niche),
        }
    }
}

#[derive(Debug, Default, Clone)]
pub struct EstreeStructAttrs {
    pub skip: bool,
    pub flatten: bool,
    pub no_type: bool,
    pub no_parent: bool,
    pub no_ts_def: bool,
    pub is_ts: bool,
    pub rename: Option<String>,
    pub via: Option<String>,
    pub ts_alias: Option<String>,
    pub add_ts_def: Option<String>,
    pub add_fields: Vec<(String, String)>,
    pub field_order: Vec<String>,
}

#[derive(Debug, Default, Clone)]
pub struct EstreeFieldAttrs {
    pub skip: bool,
    pub flatten: bool,
    pub no_flatten: bool,
    pub from_span: bool,
    pub rename: Option<String>,
    pub via: Option<String>,
    pub ts_type: Option<String>,
    pub prepend_to: Option<String>,
    pub append_to: Option<String>,
    pub is_ts: bool,
    pub is_js: bool,
}

#[derive(Debug, Default, Clone)]
pub struct EstreeEnumAttrs {
    pub skip: bool,
    pub no_rename_variants: bool,
    pub no_ts_def: bool,
    pub is_ts: bool,
    pub via: Option<String>,
    pub ts_alias: Option<String>,
    pub add_ts_def: Option<String>,
}

#[derive(Debug, Default, Clone)]
pub struct EstreeVariantAttrs {
    pub skip: bool,
    pub rename: Option<String>,
    pub via: Option<String>,
}

#[derive(Debug, Clone)]
pub struct FieldDef {
    pub name: String,
    pub ty: TypeRef,
    pub estree: EstreeFieldAttrs,
    pub offset_32: u32,
}

impl FieldDef {
    pub fn estree_name(&self) -> String {
        self.estree
            .rename
            .clone()
            .unwrap_or_else(|| snake_to_camel(&self.name))
    }
}

#[derive(Debug, Clone)]
pub struct StructDef {
    pub name: String,
    pub krate: String,
    pub has_lifetime: bool,
    pub derives_estree: bool,
    pub estree: EstreeStructAttrs,
    pub fields: Vec<FieldDef>,
    pub layout_32: Layout32,
    /// Ordered indices into `fields` (0..fields.len()) or `estree.add_fields` (fields.len()..).
    pub estree_field_indices: Vec<usize>,
    /// Map from target field index -> optional prepend field index.
    pub prepend_map: HashMap<usize, usize>,
    /// Map from target field index -> optional append field index.
    pub append_map: HashMap<usize, usize>,
}

#[derive(Debug, Clone)]
pub struct VariantDef {
    pub name: String,
    pub ty: Option<TypeRef>,
    pub discriminant: u8,
    pub estree: EstreeVariantAttrs,
    pub inherited_from: Option<String>,
}

#[derive(Debug, Clone)]
pub struct EnumDef {
    pub name: String,
    pub krate: String,
    pub has_lifetime: bool,
    pub derives_estree: bool,
    pub estree: EstreeEnumAttrs,
    pub own_variants: Vec<VariantDef>,
    pub inherits: Vec<String>,
    pub all_variants: Vec<VariantDef>,
    pub layout_32: Layout32,
}

impl EnumDef {
    pub fn is_fieldless(&self) -> bool {
        self.all_variants.iter().all(|v| v.ty.is_none())
    }
}

#[derive(Debug, Clone)]
pub struct MetaDef {
    pub name: String,
    pub raw_deser: Option<String>,
    pub raw_deser_inline: bool,
    pub ts_type: Option<String>,
    pub is_ts: bool,
    pub is_js: bool,
}

#[derive(Debug, Default)]
pub struct ParsedLayout32 {
    pub size: u32,
    pub align: u32,
    pub field_offsets: HashMap<String, u32>,
}

pub struct Schema {
    pub structs: IndexMap<String, StructDef>,
    pub enums: IndexMap<String, EnumDef>,
    pub metas: IndexMap<String, MetaDef>,
    pub assert_layouts_32: HashMap<String, ParsedLayout32>,
}

impl Schema {
    pub fn load(flow_dir: &Path) -> Self {
        let mut schema = Self {
            structs: IndexMap::new(),
            enums: IndexMap::new(),
            metas: IndexMap::new(),
            assert_layouts_32: HashMap::new(),
        };

        // 1. Load exact 32-bit sizes, aligns, and field offsets from `assert_layouts.rs`.
        for rel in [
            "crates/flow_oxc_span/src/generated/assert_layouts.rs",
            "crates/flow_oxc_syntax/src/generated/assert_layouts.rs",
            "crates/flow_oxc_ast/src/generated/assert_layouts.rs",
        ] {
            let content = fs::read_to_string(flow_dir.join(rel))
                .unwrap_or_else(|e| panic!("failed to read {rel}: {e}"));
            parse_assert_layouts_32(&content, &mut schema.assert_layouts_32);
        }

        // 2. Parse all `#[ast]` and `#[ast_meta]` definitions across `flow_oxc_*`.
        let source_files: &[(&str, &str)] = &[
            ("flow_oxc_span", "crates/flow_oxc_span/src/span.rs"),
            ("flow_oxc_span", "crates/flow_oxc_span/src/source_type.rs"),
            ("flow_oxc_span", "crates/flow_oxc_span/src/serialize/mod.rs"),
            ("flow_oxc_syntax", "crates/flow_oxc_syntax/src/label.rs"),
            ("flow_oxc_syntax", "crates/flow_oxc_syntax/src/node.rs"),
            ("flow_oxc_syntax", "crates/flow_oxc_syntax/src/reference.rs"),
            ("flow_oxc_syntax", "crates/flow_oxc_syntax/src/scope.rs"),
            ("flow_oxc_syntax", "crates/flow_oxc_syntax/src/symbol.rs"),
            ("flow_oxc_syntax", "crates/flow_oxc_syntax/src/operator.rs"),
            (
                "flow_oxc_syntax",
                "crates/flow_oxc_syntax/src/module_record.rs",
            ),
            ("flow_oxc_syntax", "crates/flow_oxc_syntax/src/serialize.rs"),
            ("flow_oxc_ast", "crates/flow_oxc_ast/src/ast/comment.rs"),
            ("flow_oxc_ast", "crates/flow_oxc_ast/src/ast/literal.rs"),
            ("flow_oxc_ast", "crates/flow_oxc_ast/src/ast/js.rs"),
            ("flow_oxc_ast", "crates/flow_oxc_ast/src/ast/jsx.rs"),
            ("flow_oxc_ast", "crates/flow_oxc_ast/src/ast/ts.rs"),
            ("flow_oxc_ast", "crates/flow_oxc_ast/src/ast/flow.rs"),
            ("flow_oxc_ast", "crates/flow_oxc_ast/src/serialize/basic.rs"),
            ("flow_oxc_ast", "crates/flow_oxc_ast/src/serialize/js.rs"),
            ("flow_oxc_ast", "crates/flow_oxc_ast/src/serialize/jsx.rs"),
            (
                "flow_oxc_ast",
                "crates/flow_oxc_ast/src/serialize/literal.rs",
            ),
            ("flow_oxc_ast", "crates/flow_oxc_ast/src/serialize/mod.rs"),
            ("flow_oxc_ast", "crates/flow_oxc_ast/src/serialize/ts.rs"),
        ];

        for &(krate, rel) in source_files {
            let content = fs::read_to_string(flow_dir.join(rel))
                .unwrap_or_else(|e| panic!("failed to read {rel}: {e}"));
            let file =
                syn::parse_file(&content).unwrap_or_else(|e| panic!("syn parse failed {rel}: {e}"));
            schema.ingest_items(krate, &file.items);
        }

        // 3. Register raw-transfer container types from `flow_oxc_parser_wasm::raw_transfer_types`.
        schema.register_raw_transfer_types();

        // 4. Expand `INHERIT(...)` enum variants.
        schema.resolve_inherited_enums();

        // 5. Assign 32-bit layouts, field offsets, and niches for every type.
        schema.finalize_layouts_32();

        // 6. Compute ESTree field orders and prepend/append maps.
        schema.finalize_estree_fields();

        schema
    }

    fn ingest_items(&mut self, krate: &str, items: &[Item]) {
        for item in items {
            match item {
                Item::Struct(item_struct) => {
                    if has_attr(&item_struct.attrs, "ast_meta") {
                        let meta = parse_meta_struct(item_struct);
                        self.metas.insert(meta.name.clone(), meta);
                    } else if has_attr(&item_struct.attrs, "ast") {
                        if is_foreign_ast(&item_struct.attrs) {
                            continue;
                        }
                        let def = parse_ast_struct(krate, item_struct);
                        self.structs.insert(def.name.clone(), def);
                    }
                }
                Item::Enum(item_enum) => {
                    if has_attr(&item_enum.attrs, "ast") {
                        let def = parse_ast_enum(krate, item_enum);
                        self.enums.insert(def.name.clone(), def);
                    }
                }
                Item::Macro(item_macro) => {
                    let macro_name = item_macro
                        .mac
                        .path
                        .segments
                        .last()
                        .map(|s| s.ident.to_string());
                    match macro_name.as_deref() {
                        Some("bitflags") => {
                            match parse_bitflags_macro(krate, &item_macro.mac.tokens) {
                                Ok(Some(def)) => {
                                    self.structs.insert(def.name.clone(), def);
                                }
                                Ok(None) | Err(_) => {}
                            }
                        }
                        Some("define_nonmax_u32_index_type") => {
                            match parse_index_type_macro(krate, &item_macro.mac.tokens) {
                                Ok(Some(def)) => {
                                    self.structs.insert(def.name.clone(), def);
                                }
                                Ok(None) | Err(_) => {}
                            }
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
    }

    fn register_raw_transfer_types(&mut self) {
        // `RawErrorSeverity`
        self.enums.insert(
            "RawErrorSeverity".to_string(),
            EnumDef {
                name: "RawErrorSeverity".to_string(),
                krate: "flow_oxc_parser_wasm".to_string(),
                has_lifetime: false,
                derives_estree: true,
                estree: EstreeEnumAttrs {
                    skip: false,
                    no_rename_variants: true,
                    via: None,
                    ..EstreeEnumAttrs::default()
                },
                own_variants: vec![
                    VariantDef {
                        name: "Error".to_string(),
                        ty: None,
                        discriminant: 0,
                        estree: EstreeVariantAttrs::default(),
                        inherited_from: None,
                    },
                    VariantDef {
                        name: "Warning".to_string(),
                        ty: None,
                        discriminant: 1,
                        estree: EstreeVariantAttrs::default(),
                        inherited_from: None,
                    },
                    VariantDef {
                        name: "Advice".to_string(),
                        ty: None,
                        discriminant: 2,
                        estree: EstreeVariantAttrs::default(),
                        inherited_from: None,
                    },
                ],
                inherits: vec![],
                all_variants: vec![],
                layout_32: Layout32::new(1, 1),
            },
        );

        // `RawErrorLabel`: `#[repr(C)] { span: Span, message: Option<Str> }`
        self.register_repr_c_struct(
            "RawErrorLabel",
            true,
            true,
            vec![
                ("span", TypeRef::Named("Span".to_string())),
                (
                    "message",
                    TypeRef::Option(Box::new(TypeRef::Primitive("Str".to_string()))),
                ),
            ],
        );

        // `RawError`: `#[repr(C)] { message: Str, help_message: Option<Str>, codeframe: Option<Str>, labels: Vec<RawErrorLabel>, severity: RawErrorSeverity }`
        self.register_repr_c_struct(
            "RawError",
            true,
            true,
            vec![
                ("message", TypeRef::Primitive("Str".to_string())),
                (
                    "help_message",
                    TypeRef::Option(Box::new(TypeRef::Primitive("Str".to_string()))),
                ),
                (
                    "codeframe",
                    TypeRef::Option(Box::new(TypeRef::Primitive("Str".to_string()))),
                ),
                (
                    "labels",
                    TypeRef::Vec(Box::new(TypeRef::Named("RawErrorLabel".to_string()))),
                ),
                ("severity", TypeRef::Named("RawErrorSeverity".to_string())),
            ],
        );

        // `StaticImport`: `#[repr(C)] { span: Span, module_request: NameSpan, entries: Vec<ImportEntry> }`
        self.register_repr_c_struct(
            "StaticImport",
            true,
            true,
            vec![
                ("span", TypeRef::Named("Span".to_string())),
                ("module_request", TypeRef::Named("NameSpan".to_string())),
                (
                    "entries",
                    TypeRef::Vec(Box::new(TypeRef::Named("ImportEntry".to_string()))),
                ),
            ],
        );

        // `StaticExport`: `#[repr(C)] { span: Span, entries: Vec<ExportEntry> }`
        self.register_repr_c_struct(
            "StaticExport",
            true,
            true,
            vec![
                ("span", TypeRef::Named("Span".to_string())),
                (
                    "entries",
                    TypeRef::Vec(Box::new(TypeRef::Named("ExportEntry".to_string()))),
                ),
            ],
        );

        // `EcmaScriptModule`: `#[repr(C)] { static_imports, static_exports, dynamic_imports, import_metas, has_module_syntax }`
        self.register_repr_c_struct(
            "EcmaScriptModule",
            true,
            true,
            vec![
                (
                    "static_imports",
                    TypeRef::Vec(Box::new(TypeRef::Named("StaticImport".to_string()))),
                ),
                (
                    "static_exports",
                    TypeRef::Vec(Box::new(TypeRef::Named("StaticExport".to_string()))),
                ),
                (
                    "dynamic_imports",
                    TypeRef::Vec(Box::new(TypeRef::Named("DynamicImport".to_string()))),
                ),
                (
                    "import_metas",
                    TypeRef::Vec(Box::new(TypeRef::Named("Span".to_string()))),
                ),
                ("has_module_syntax", TypeRef::Primitive("bool".to_string())),
            ],
        );

        // `RawTransferData`: `#[repr(C)] { program: Program, comments: Vec<Comment>, module: EcmaScriptModule, errors: Vec<RawError> }`
        self.register_repr_c_struct(
            "RawTransferData",
            true,
            true,
            vec![
                ("program", TypeRef::Named("Program".to_string())),
                (
                    "comments",
                    TypeRef::Vec(Box::new(TypeRef::Named("Comment".to_string()))),
                ),
                ("module", TypeRef::Named("EcmaScriptModule".to_string())),
                (
                    "errors",
                    TypeRef::Vec(Box::new(TypeRef::Named("RawError".to_string()))),
                ),
            ],
        );
    }

    fn register_repr_c_struct(
        &mut self,
        name: &str,
        has_lifetime: bool,
        no_type: bool,
        fields: Vec<(&str, TypeRef)>,
    ) {
        let fields = fields
            .into_iter()
            .map(|(fname, ty)| FieldDef {
                name: fname.to_string(),
                ty,
                estree: EstreeFieldAttrs::default(),
                offset_32: 0,
            })
            .collect();
        self.structs.insert(
            name.to_string(),
            StructDef {
                name: name.to_string(),
                krate: "flow_oxc_parser_wasm".to_string(),
                has_lifetime,
                derives_estree: true,
                estree: EstreeStructAttrs {
                    no_type,
                    no_parent: true,
                    ..EstreeStructAttrs::default()
                },
                fields,
                layout_32: Layout32::new(0, 1),
                estree_field_indices: vec![],
                prepend_map: HashMap::new(),
                append_map: HashMap::new(),
            },
        );
    }

    fn resolve_inherited_enums(&mut self) {
        let enum_names: Vec<String> = self.enums.keys().cloned().collect();
        for name in enum_names {
            let mut all = Vec::new();
            self.collect_enum_variants(&name, None, &mut all);
            all.sort_by_key(|v| v.discriminant);
            self.enums.get_mut(&name).expect("enum exists").all_variants = all;
        }
    }

    fn collect_enum_variants(
        &self,
        enum_name: &str,
        inherited_from: Option<&str>,
        out: &mut Vec<VariantDef>,
    ) {
        let def = self
            .enums
            .get(enum_name)
            .unwrap_or_else(|| panic!("unknown inherited enum `{enum_name}`"));
        for v in &def.own_variants {
            let mut v = v.clone();
            if inherited_from.is_some() {
                v.inherited_from = inherited_from.map(str::to_string);
            }
            out.push(v);
        }
        for parent in &def.inherits {
            self.collect_enum_variants(parent, Some(parent), out);
        }
    }

    fn finalize_layouts_32(&mut self) {
        // First set exact size/align from `assert_layouts.rs` for all AST structs & enums,
        // and compute niches for enums.
        for (name, edef) in &mut self.enums {
            let (size, align) = if let Some(parsed) = self.assert_layouts_32.get(name) {
                (parsed.size, parsed.align)
            } else if edef.is_fieldless() {
                (1, 1)
            } else {
                panic!("missing 32-bit layout for enum `{name}`");
            };
            let min_disc = edef
                .all_variants
                .iter()
                .map(|v| v.discriminant)
                .min()
                .unwrap_or(0);
            let max_disc = edef
                .all_variants
                .iter()
                .map(|v| v.discriminant)
                .max()
                .unwrap_or(0);
            let niches_start = u32::from(min_disc);
            let niches_end = u32::from(u8::MAX - max_disc);
            let niche = if niches_start != 0 || niches_end != 0 {
                Some(Niche::new(0, 1, niches_start, niches_end))
            } else {
                None
            };
            edef.layout_32 = Layout32 { size, align, niche };
        }

        // Compute `#[repr(C)]` layouts for `flow_oxc_parser_wasm` structs in dependency order,
        // and attach `assert_layouts.rs` offsets for AST structs.
        let struct_names: Vec<String> = self.structs.keys().cloned().collect();
        let mut computed_structs: HashMap<String, Layout32> = HashMap::new();

        // Populate AST structs' size, align, and field offsets from `assert_layouts.rs`.
        for name in &struct_names {
            let sdef = self.structs.get_mut(name).expect("struct exists");
            if sdef.krate == "flow_oxc_parser_wasm" {
                continue;
            }
            if let Some(parsed) = self.assert_layouts_32.get(name) {
                sdef.layout_32.size = parsed.size;
                sdef.layout_32.align = parsed.align;
                for field in &mut sdef.fields {
                    let raw_name = field.name.strip_prefix("r#").unwrap_or(&field.name);
                    if let Some(&off) = parsed
                        .field_offsets
                        .get(&field.name)
                        .or_else(|| parsed.field_offsets.get(raw_name))
                    {
                        field.offset_32 = off;
                    } else if field.name == "bits" {
                        // bitflags struct
                        field.offset_32 = 0;
                    }
                }
            } else if sdef.fields.len() == 1 && sdef.fields[0].name == "bits" {
                // bitflags struct (e.g. RegExpFlags: u8)
                sdef.layout_32 = Layout32::new(1, 1);
            }
        }

        // Now resolve niches for all structs (recursively via memoized calculation).
        for name in &struct_names {
            let layout = self.compute_struct_layout_32(name, &mut computed_structs);
            let sdef = self.structs.get_mut(name).expect("struct exists");
            sdef.layout_32 = layout;
        }
    }

    fn compute_struct_layout_32(
        &mut self,
        name: &str,
        memo: &mut HashMap<String, Layout32>,
    ) -> Layout32 {
        if let Some(cached) = memo.get(name) {
            return cached.clone();
        }

        let is_repr_c_custom =
            self.structs.get(name).expect("struct exists").krate == "flow_oxc_parser_wasm";

        let fields_snapshot: Vec<(usize, TypeRef, u32)> = self
            .structs
            .get(name)
            .expect("struct exists")
            .fields
            .iter()
            .enumerate()
            .map(|(i, f)| (i, f.ty.clone(), f.offset_32))
            .collect();

        if is_repr_c_custom {
            let mut offset = 0u32;
            let mut max_align = 1u32;
            let mut best_niche: Option<Niche> = None;
            let mut field_offsets = Vec::with_capacity(fields_snapshot.len());

            for (_, ty, _) in &fields_snapshot {
                let fl = self.layout_32_of_type_mut(ty, memo);
                offset = offset.next_multiple_of(fl.align);
                max_align = max_align.max(fl.align);
                if let Some(fniche) = &fl.niche {
                    if best_niche.as_ref().is_none_or(|cur| {
                        fniche.count_max() > cur.count_max()
                            || (fniche.count_max() == cur.count_max()
                                && fniche.count_start > cur.count_start)
                    }) {
                        let mut n = fniche.clone();
                        n.offset += offset;
                        best_niche = Some(n);
                    }
                }
                field_offsets.push(offset);
                offset += fl.size;
            }
            let size = offset.next_multiple_of(max_align);
            let sdef = self.structs.get_mut(name).expect("struct exists");
            for (field, off) in sdef.fields.iter_mut().zip(field_offsets) {
                field.offset_32 = off;
            }
            let layout = Layout32 {
                size,
                align: max_align,
                niche: best_niche,
            };
            memo.insert(name.to_string(), layout.clone());
            return layout;
        }

        // For AST structs, offsets/size/align are already loaded from `assert_layouts.rs`.
        // Sort fields by `offset_32` (memory layout order) to pick rustc's exact struct niche.
        let mut sorted = fields_snapshot;
        sorted.sort_by_key(|&(_, _, off)| off);

        let mut best_niche: Option<Niche> = None;
        for (_, ty, off) in &sorted {
            let fl = self.layout_32_of_type_mut(ty, memo);
            if let Some(fniche) = &fl.niche {
                if best_niche.as_ref().is_none_or(|cur| {
                    fniche.count_max() > cur.count_max()
                        || (fniche.count_max() == cur.count_max()
                            && fniche.count_start > cur.count_start)
                }) {
                    let mut n = fniche.clone();
                    n.offset += *off;
                    best_niche = Some(n);
                }
            }
        }

        let sdef = self.structs.get(name).expect("struct exists");
        let layout = Layout32 {
            size: sdef.layout_32.size,
            align: sdef.layout_32.align,
            niche: best_niche,
        };
        memo.insert(name.to_string(), layout.clone());
        layout
    }

    fn layout_32_of_type_mut(
        &mut self,
        ty: &TypeRef,
        memo: &mut HashMap<String, Layout32>,
    ) -> Layout32 {
        match ty {
            TypeRef::Primitive(p) => primitive_layout_32(p),
            TypeRef::Box(_) => Layout32::with_niche(4, 4, Niche::new(0, 4, 1, 0)),
            TypeRef::Vec(_) => Layout32::with_niche(16, 4, Niche::new(0, 4, 1, 0)),
            TypeRef::Cell(inner) => {
                let mut l = self.layout_32_of_type_mut(inner, memo);
                l.niche = None;
                l
            }
            TypeRef::Option(inner) => {
                let mut l = self.layout_32_of_type_mut(inner, memo);
                if let Some(niche) = &mut l.niche {
                    if niche.count_start == 0 {
                        niche.count_end -= 1;
                    } else {
                        niche.count_start -= 1;
                    }
                    if niche.count_start == 0 && niche.count_end == 0 {
                        l.niche = None;
                    }
                } else {
                    l.size += l.align;
                    l.niche = Some(Niche::new(0, 1, 0, 254));
                }
                l
            }
            TypeRef::Named(name) => {
                if let Some(edef) = self.enums.get(name) {
                    edef.layout_32.clone()
                } else if self.structs.contains_key(name) {
                    self.compute_struct_layout_32(name, memo)
                } else {
                    // External / skipped types like `Pattern` (RegExp), `NonMaxU32`, etc.
                    if let Some(parsed) = self.assert_layouts_32.get(name) {
                        Layout32::new(parsed.size, parsed.align)
                    } else {
                        Layout32::new(4, 4)
                    }
                }
            }
        }
    }

    pub fn layout_32_of(&self, ty: &TypeRef) -> Layout32 {
        match ty {
            TypeRef::Primitive(p) => primitive_layout_32(p),
            TypeRef::Box(_) => Layout32::with_niche(4, 4, Niche::new(0, 4, 1, 0)),
            TypeRef::Vec(_) => Layout32::with_niche(16, 4, Niche::new(0, 4, 1, 0)),
            TypeRef::Cell(inner) => {
                let mut l = self.layout_32_of(inner);
                l.niche = None;
                l
            }
            TypeRef::Option(inner) => {
                let mut l = self.layout_32_of(inner);
                if let Some(niche) = &mut l.niche {
                    if niche.count_start == 0 {
                        niche.count_end -= 1;
                    } else {
                        niche.count_start -= 1;
                    }
                    if niche.count_start == 0 && niche.count_end == 0 {
                        l.niche = None;
                    }
                } else {
                    l.size += l.align;
                    l.niche = Some(Niche::new(0, 1, 0, 254));
                }
                l
            }
            TypeRef::Named(name) => {
                if let Some(edef) = self.enums.get(name) {
                    edef.layout_32.clone()
                } else if let Some(sdef) = self.structs.get(name) {
                    sdef.layout_32.clone()
                } else if let Some(parsed) = self.assert_layouts_32.get(name) {
                    Layout32::new(parsed.size, parsed.align)
                } else {
                    panic!("unknown type `{name}` in layout_32_of");
                }
            }
        }
    }

    pub fn is_ts_field(&self, field: &FieldDef, sdef: &StructDef) -> bool {
        if field.estree.is_ts {
            return true;
        }
        if sdef.estree.is_ts {
            return false;
        }
        let innermost = field.ty.innermost_name();
        if let Some(s) = self.structs.get(innermost) {
            return s.estree.is_ts;
        }
        if let Some(e) = self.enums.get(innermost) {
            return e.estree.is_ts;
        }
        false
    }

    pub fn should_skip_field(&self, field: &FieldDef) -> bool {
        if field.estree.skip {
            return true;
        }
        let innermost = field.ty.innermost_name();
        if let Some(s) = self.structs.get(innermost) {
            return s.estree.skip;
        }
        if let Some(e) = self.enums.get(innermost) {
            return e.estree.skip;
        }
        false
    }

    pub fn should_flatten_field(&self, field: &FieldDef) -> bool {
        if field.estree.flatten {
            return true;
        }
        if field.estree.no_flatten {
            return false;
        }
        if let TypeRef::Named(n) = &field.ty {
            if let Some(s) = self.structs.get(n) {
                return s.estree.flatten;
            }
        }
        false
    }

    fn finalize_estree_fields(&mut self) {
        let names: Vec<String> = self.structs.keys().cloned().collect();
        for name in names {
            // 1. Resolve `prepend_to` / `append_to` links.
            let mut prepend_map = HashMap::new();
            let mut append_map = HashMap::new();
            let mut skip_indices = Vec::new();
            {
                let sdef = self.structs.get(&name).expect("struct exists");
                for (idx, field) in sdef.fields.iter().enumerate() {
                    if let Some(target_name) = &field.estree.prepend_to {
                        let target_idx = sdef
                            .fields
                            .iter()
                            .position(|f| f.name == *target_name)
                            .unwrap_or_else(|| {
                                panic!("prepend_to `{target_name}` not found on `{name}`")
                            });
                        prepend_map.insert(target_idx, idx);
                        skip_indices.push(idx);
                    }
                    if let Some(target_name) = &field.estree.append_to {
                        let target_idx = sdef
                            .fields
                            .iter()
                            .position(|f| f.name == *target_name)
                            .unwrap_or_else(|| {
                                panic!("append_to `{target_name}` not found on `{name}`")
                            });
                        append_map.insert(target_idx, idx);
                        skip_indices.push(idx);
                    }
                }
            }
            {
                let sdef = self.structs.get_mut(&name).expect("struct exists");
                for idx in skip_indices {
                    sdef.fields[idx].estree.skip = true;
                }
                sdef.prepend_map = prepend_map;
                sdef.append_map = append_map;
            }

            // 2. Compute ESTree field order.
            let indices = {
                let sdef = self.structs.get(&name).expect("struct exists");
                if !sdef.derives_estree {
                    vec![]
                } else if !sdef.estree.field_order.is_empty() {
                    sdef.estree
                        .field_order
                        .iter()
                        .map(|fname| {
                            let fname_clean = fname.strip_prefix("r#").unwrap_or(fname);
                            sdef.fields
                                .iter()
                                .position(|f| {
                                    f.name == *fname
                                        || f.name.strip_prefix("r#").unwrap_or(&f.name)
                                            == fname_clean
                                })
                                .or_else(|| {
                                    sdef.estree
                                        .add_fields
                                        .iter()
                                        .position(|(af, _)| af == fname)
                                        .map(|i| sdef.fields.len() + i)
                                })
                                .unwrap_or_else(|| {
                                    panic!("field_order `{fname}` not found on `{name}`")
                                })
                        })
                        .collect()
                } else {
                    let mut list = Vec::new();
                    let mut type_idx = None;
                    let mut span_idx = None;
                    for (idx, field) in sdef.fields.iter().enumerate() {
                        if !self.should_skip_field(field) {
                            match field.name.as_str() {
                                "type" => type_idx = Some(idx),
                                "span" => span_idx = Some(idx),
                                _ => list.push(idx),
                            }
                        }
                    }
                    if let Some(ti) = type_idx {
                        list.insert(0, ti);
                    }
                    for i in 0..sdef.estree.add_fields.len() {
                        list.push(sdef.fields.len() + i);
                    }
                    if let Some(si) = span_idx {
                        list.push(si);
                    }
                    list
                }
            };
            self.structs
                .get_mut(&name)
                .expect("struct exists")
                .estree_field_indices = indices;
        }
    }
}

fn primitive_layout_32(name: &str) -> Layout32 {
    match name {
        "bool" => Layout32::with_niche(1, 1, Niche::new(0, 1, 0, 254)),
        "u8" | "i8" | "AtomicBool" | "AtomicU8" | "AtomicI8" => Layout32::new(1, 1),
        "u16" | "i16" | "AtomicU16" | "AtomicI16" => Layout32::new(2, 2),
        "u32" | "i32" | "usize" | "isize" | "f32" | "AtomicU32" | "AtomicI32" | "AtomicUsize"
        | "AtomicIsize" | "AtomicPtr" => Layout32::new(4, 4),
        "u64" | "i64" | "f64" | "AtomicU64" | "AtomicI64" => Layout32::new(8, 8),
        "u128" | "i128" => Layout32::new(16, 16),
        "Str" | "&str" => Layout32::with_niche(8, 4, Niche::new(0, 4, 1, 0)),
        "Ident" => Layout32::with_niche(12, 4, Niche::new(0, 4, 1, 0)),
        // `JSStr` on 32-bit: `{ ptr: NonNull<u8> (+0), len_and_flags: { len: u32 (+4), flags: u32 (+8) } }`.
        // Niche for 0 on the pointer field.
        "JSStr" => Layout32::with_niche(12, 4, Niche::new(0, 4, 1, 0)),
        "NodeIdCounter" => Layout32::with_niche(4, 4, Niche::new(0, 4, 1, 0)),
        "NonZeroU8" | "NonZeroI8" => Layout32::with_niche(1, 1, Niche::new(0, 1, 1, 0)),
        "NonZeroU16" | "NonZeroI16" => Layout32::with_niche(2, 2, Niche::new(0, 2, 1, 0)),
        "NonZeroU32" | "NonZeroI32" | "NonZeroUsize" | "NonZeroIsize" => {
            Layout32::with_niche(4, 4, Niche::new(0, 4, 1, 0))
        }
        "NonMaxU32" => Layout32::with_niche(4, 4, Niche::new(0, 4, 0, 1)),
        "PointerAlign" => Layout32::new(0, 4),
        other => panic!("unknown primitive `{other}`"),
    }
}

fn parse_assert_layouts_32(content: &str, out: &mut HashMap<String, ParsedLayout32>) {
    let start_marker = "#[cfg(target_pointer_width = \"32\")]";
    let Some(start) = content.find(start_marker) else {
        panic!("missing 32-bit section in assert_layouts.rs");
    };
    let rest = &content[start..];
    let end = rest
        .find("#[cfg(not(any(target_pointer_width")
        .unwrap_or(rest.len());
    let section = &rest[..end];

    let re_size = Regex::new(r"assert!\(size_of::<([A-Za-z0-9_]+)>\(\) == (\d+)\);").unwrap();
    let re_align = Regex::new(r"assert!\(align_of::<([A-Za-z0-9_]+)>\(\) == (\d+)\);").unwrap();
    let re_offset =
        Regex::new(r"assert!\(offset_of!\(([A-Za-z0-9_]+),\s*([A-Za-z0-9_#]+)\) == (\d+)\);")
            .unwrap();

    for cap in re_size.captures_iter(section) {
        let name = cap[1].to_string();
        let val: u32 = cap[2].parse().unwrap();
        out.entry(name).or_default().size = val;
    }
    for cap in re_align.captures_iter(section) {
        let name = cap[1].to_string();
        let val: u32 = cap[2].parse().unwrap();
        out.entry(name).or_default().align = val;
    }
    for cap in re_offset.captures_iter(section) {
        let name = cap[1].to_string();
        let field = cap[2].to_string();
        let val: u32 = cap[3].parse().unwrap();
        out.entry(name)
            .or_default()
            .field_offsets
            .insert(field, val);
    }
}

fn has_attr(attrs: &[Attribute], name: &str) -> bool {
    attrs.iter().any(|a| a.path().is_ident(name))
}

fn is_foreign_ast(attrs: &[Attribute]) -> bool {
    for attr in attrs {
        if attr.path().is_ident("ast") {
            let s = attr.meta.to_token_stream_string();
            if s.contains("foreign") {
                return true;
            }
        }
    }
    false
}

trait MetaToString {
    fn to_token_stream_string(&self) -> String;
}

impl MetaToString for syn::Meta {
    fn to_token_stream_string(&self) -> String {
        quote::ToTokens::to_token_stream(self).to_string()
    }
}

fn derives_estree(attrs: &[Attribute]) -> bool {
    for attr in attrs {
        if attr.path().is_ident("generate_derive") {
            let s = attr.meta.to_token_stream_string();
            if s.split(|c: char| !c.is_alphanumeric() && c != '_')
                .any(|w| w == "ESTree")
            {
                return true;
            }
        }
    }
    false
}

fn parse_type(ty: &Type) -> TypeRef {
    match ty {
        Type::Reference(tr) => {
            if let Type::Path(tp) = tr.elem.as_ref() {
                if tp.path.is_ident("str") {
                    return TypeRef::Primitive("&str".to_string());
                }
            }
            parse_type(&tr.elem)
        }
        Type::Path(tp) => {
            let seg = tp.path.segments.last().expect("path segment");
            let ident = seg.ident.to_string();
            match ident.as_str() {
                "Box" | "ArenaBox" => TypeRef::Box(Box::new(first_type_arg(&seg.arguments))),
                "Vec" | "ArenaVec" => TypeRef::Vec(Box::new(first_type_arg(&seg.arguments))),
                "Option" => TypeRef::Option(Box::new(first_type_arg(&seg.arguments))),
                "Cell" => TypeRef::Cell(Box::new(first_type_arg(&seg.arguments))),
                "bool" | "u8" | "u16" | "u32" | "u64" | "u128" | "usize" | "i8" | "i16" | "i32"
                | "i64" | "i128" | "isize" | "f32" | "f64" | "Str" | "Ident" | "JSStr"
                | "NonZeroU8" | "NonZeroU16" | "NonZeroU32" | "NonZeroU64" | "NonZeroU128"
                | "NonZeroUsize" | "NonZeroI8" | "NonZeroI16" | "NonZeroI32" | "NonZeroI64"
                | "NonZeroI128" | "NonZeroIsize" | "NonMaxU32" | "AtomicBool" | "AtomicU8"
                | "AtomicU16" | "AtomicU32" | "AtomicU64" | "AtomicUsize" | "AtomicI8"
                | "AtomicI16" | "AtomicI32" | "AtomicI64" | "AtomicIsize" | "AtomicPtr"
                | "PointerAlign" | "NodeIdCounter" => TypeRef::Primitive(ident),
                _ => TypeRef::Named(ident),
            }
        }
        other => panic!("unsupported AST field type: {}", quote::quote!(#other)),
    }
}

fn first_type_arg(args: &PathArguments) -> TypeRef {
    if let PathArguments::AngleBracketed(ab) = args {
        for arg in &ab.args {
            if let GenericArgument::Type(ty) = arg {
                return parse_type(ty);
            }
        }
    }
    panic!("expected generic type argument");
}

fn parse_meta_struct(item: &syn::ItemStruct) -> MetaDef {
    let mut def = MetaDef {
        name: item.ident.to_string(),
        raw_deser: None,
        raw_deser_inline: false,
        ts_type: None,
        is_ts: has_attr(&item.attrs, "ts"),
        is_js: has_attr(&item.attrs, "js_only"),
    };
    for attr in &item.attrs {
        if attr.path().is_ident("estree") {
            for part in parse_estree_parts(attr) {
                match part {
                    EstreePart::Tag(t) if t == "raw_deser_inline" => def.raw_deser_inline = true,
                    EstreePart::KeyVal(k, v) if k == "raw_deser" => def.raw_deser = Some(v),
                    EstreePart::KeyVal(k, v) if k == "ts_type" => def.ts_type = Some(v),
                    _ => {}
                }
            }
        }
    }
    def
}

fn parse_ast_struct(krate: &str, item: &syn::ItemStruct) -> StructDef {
    let mut estree = EstreeStructAttrs {
        is_ts: has_attr(&item.attrs, "ts"),
        ..EstreeStructAttrs::default()
    };
    for attr in &item.attrs {
        if attr.path().is_ident("estree") {
            for part in parse_estree_parts(attr) {
                match part {
                    EstreePart::Tag(t) => match t.as_str() {
                        "skip" => estree.skip = true,
                        "flatten" => estree.flatten = true,
                        "no_type" => estree.no_type = true,
                        "no_parent" => estree.no_parent = true,
                        "no_ts_def" => estree.no_ts_def = true,
                        _ => {}
                    },
                    EstreePart::KeyVal(k, v) => match k.as_str() {
                        "rename" => estree.rename = Some(v),
                        "via" => estree.via = Some(v),
                        "ts_alias" => estree.ts_alias = Some(v),
                        "add_ts_def" => estree.add_ts_def = Some(v),
                        _ => {}
                    },
                    EstreePart::List(k, items) => match k.as_str() {
                        "add_fields" => {
                            for sub in items {
                                if let EstreePart::KeyVal(fk, fv) = sub {
                                    estree.add_fields.push((fk, fv));
                                }
                            }
                        }
                        "field_order" => {
                            for sub in items {
                                if let EstreePart::Tag(fname) = sub {
                                    estree.field_order.push(fname);
                                }
                            }
                        }
                        _ => {}
                    },
                }
            }
        }
    }

    let mut fields = Vec::new();
    match &item.fields {
        Fields::Named(named) => {
            for field in &named.named {
                let fname = field.ident.as_ref().expect("named field").to_string();
                let mut f_estree = EstreeFieldAttrs {
                    is_ts: has_attr(&field.attrs, "ts"),
                    is_js: has_attr(&field.attrs, "js_only"),
                    ..EstreeFieldAttrs::default()
                };
                for attr in &field.attrs {
                    if attr.path().is_ident("estree") {
                        for part in parse_estree_parts(attr) {
                            match part {
                                EstreePart::Tag(t) => match t.as_str() {
                                    "skip" => f_estree.skip = true,
                                    "flatten" => f_estree.flatten = true,
                                    "no_flatten" => f_estree.no_flatten = true,
                                    "from_span" => f_estree.from_span = true,
                                    _ => {}
                                },
                                EstreePart::KeyVal(k, v) => match k.as_str() {
                                    "rename" => f_estree.rename = Some(v),
                                    "via" => f_estree.via = Some(v),
                                    "ts_type" => f_estree.ts_type = Some(v),
                                    "prepend_to" => f_estree.prepend_to = Some(v),
                                    "append_to" => f_estree.append_to = Some(v),
                                    _ => {}
                                },
                                EstreePart::List(_, _) => {}
                            }
                        }
                    }
                }
                fields.push(FieldDef {
                    name: fname,
                    ty: parse_type(&field.ty),
                    estree: f_estree,
                    offset_32: 0,
                });
            }
        }
        Fields::Unnamed(unnamed) => {
            for (i, field) in unnamed.unnamed.iter().enumerate() {
                fields.push(FieldDef {
                    name: i.to_string(),
                    ty: parse_type(&field.ty),
                    estree: EstreeFieldAttrs::default(),
                    offset_32: 0,
                });
            }
        }
        Fields::Unit => {}
    }

    StructDef {
        name: item.ident.to_string(),
        krate: krate.to_string(),
        has_lifetime: item.generics.lifetimes().next().is_some(),
        derives_estree: derives_estree(&item.attrs),
        estree,
        fields,
        layout_32: Layout32::new(0, 1),
        estree_field_indices: vec![],
        prepend_map: HashMap::new(),
        append_map: HashMap::new(),
    }
}

fn parse_ast_enum(krate: &str, item: &syn::ItemEnum) -> EnumDef {
    let mut estree = EstreeEnumAttrs {
        is_ts: has_attr(&item.attrs, "ts"),
        ..EstreeEnumAttrs::default()
    };
    for attr in &item.attrs {
        if attr.path().is_ident("estree") {
            for part in parse_estree_parts(attr) {
                match part {
                    EstreePart::Tag(t) => match t.as_str() {
                        "skip" => estree.skip = true,
                        "no_rename_variants" => estree.no_rename_variants = true,
                        "no_ts_def" => estree.no_ts_def = true,
                        _ => {}
                    },
                    EstreePart::KeyVal(k, v) => match k.as_str() {
                        "via" => estree.via = Some(v),
                        "ts_alias" => estree.ts_alias = Some(v),
                        "add_ts_def" => estree.add_ts_def = Some(v),
                        _ => {}
                    },
                    _ => {}
                }
            }
        }
    }

    let mut own_variants = Vec::new();
    let mut inherits = Vec::new();

    for variant in &item.variants {
        if variant.ident == "INHERIT" {
            if let Fields::Unnamed(u) = &variant.fields {
                let ty = parse_type(&u.unnamed[0].ty);
                inherits.push(ty.innermost_name().to_string());
            }
            continue;
        }
        let disc = variant
            .discriminant
            .as_ref()
            .and_then(|(_, expr)| {
                if let Expr::Lit(ExprLit {
                    lit: Lit::Int(li), ..
                }) = expr
                {
                    Some(li.base10_parse::<u8>().unwrap_or_else(|e| {
                        panic!(
                            "invalid integer discriminant on `{}::{}`: {e}",
                            item.ident, variant.ident
                        )
                    }))
                } else {
                    None
                }
            })
            .unwrap_or_else(|| {
                panic!(
                    "enum `{}::{}` missing integer discriminant",
                    item.ident, variant.ident
                )
            });

        let ty = match &variant.fields {
            Fields::Unit => None,
            Fields::Unnamed(u) if u.unnamed.len() == 1 => Some(parse_type(&u.unnamed[0].ty)),
            _ => panic!(
                "unsupported enum variant shape `{}::{}`",
                item.ident, variant.ident
            ),
        };

        let mut v_estree = EstreeVariantAttrs::default();
        for attr in &variant.attrs {
            if attr.path().is_ident("estree") {
                for part in parse_estree_parts(attr) {
                    match part {
                        EstreePart::Tag(t) if t == "skip" => v_estree.skip = true,
                        EstreePart::KeyVal(k, v) if k == "rename" => v_estree.rename = Some(v),
                        EstreePart::KeyVal(k, v) if k == "via" => v_estree.via = Some(v),
                        _ => {}
                    }
                }
            }
        }

        own_variants.push(VariantDef {
            name: variant.ident.to_string(),
            ty,
            discriminant: disc,
            estree: v_estree,
            inherited_from: None,
        });
    }

    EnumDef {
        name: item.ident.to_string(),
        krate: krate.to_string(),
        has_lifetime: item.generics.lifetimes().next().is_some(),
        derives_estree: derives_estree(&item.attrs),
        estree,
        own_variants,
        inherits,
        all_variants: vec![],
        layout_32: Layout32::new(0, 1),
    }
}

fn parse_bitflags_macro(
    krate: &str,
    tokens: &proc_macro2::TokenStream,
) -> syn::Result<Option<StructDef>> {
    // Parse `#[attr]* pub struct Name: u8 { ... }` inside `bitflags! { ... }`.
    let parser = |input: syn::parse::ParseStream| -> syn::Result<Option<StructDef>> {
        let attrs = input.call(Attribute::parse_outer)?;
        let _vis: syn::Visibility = input.parse()?;
        let _struct_tok: syn::Token![struct] = input.parse()?;
        let ident: syn::Ident = input.parse()?;
        let _colon: syn::Token![:] = input.parse()?;
        let repr_ty: Type = input.parse()?;
        let _body: proc_macro2::Group = input.parse()?;
        if !has_attr(&attrs, "ast") {
            return Ok(None);
        }
        let mut estree = EstreeStructAttrs::default();
        for attr in &attrs {
            if attr.path().is_ident("estree") {
                for part in parse_estree_parts(attr) {
                    match part {
                        EstreePart::Tag(t) if t == "no_type" => estree.no_type = true,
                        EstreePart::Tag(t) if t == "skip" => estree.skip = true,
                        EstreePart::KeyVal(k, v) if k == "via" => estree.via = Some(v),
                        _ => {}
                    }
                }
            }
        }
        Ok(Some(StructDef {
            name: ident.to_string(),
            krate: krate.to_string(),
            has_lifetime: false,
            derives_estree: derives_estree(&attrs),
            estree,
            fields: vec![FieldDef {
                name: "bits".to_string(),
                ty: parse_type(&repr_ty),
                estree: EstreeFieldAttrs::default(),
                offset_32: 0,
            }],
            layout_32: Layout32::new(1, 1),
            estree_field_indices: vec![],
            prepend_map: HashMap::new(),
            append_map: HashMap::new(),
        }))
    };
    parser.parse2(tokens.clone())
}

fn parse_index_type_macro(
    krate: &str,
    tokens: &proc_macro2::TokenStream,
) -> syn::Result<Option<StructDef>> {
    let parser = |input: syn::parse::ParseStream| -> syn::Result<Option<StructDef>> {
        let attrs = input.call(Attribute::parse_outer)?;
        let _vis: syn::Visibility = input.parse()?;
        let _struct_tok: syn::Token![struct] = input.parse()?;
        let ident: syn::Ident = input.parse()?;
        let _semi: syn::Token![;] = input.parse()?;
        if !has_attr(&attrs, "ast") {
            return Ok(None);
        }
        let mut estree = EstreeStructAttrs::default();
        for attr in &attrs {
            if attr.path().is_ident("estree") {
                for part in parse_estree_parts(attr) {
                    if let EstreePart::Tag(t) = part
                        && t == "skip"
                    {
                        estree.skip = true;
                    }
                }
            }
        }
        Ok(Some(StructDef {
            name: ident.to_string(),
            krate: krate.to_string(),
            has_lifetime: false,
            derives_estree: false,
            estree,
            fields: vec![FieldDef {
                name: "0".to_string(),
                ty: TypeRef::Primitive("NonMaxU32".to_string()),
                estree: EstreeFieldAttrs::default(),
                offset_32: 0,
            }],
            layout_32: Layout32::with_niche(4, 4, Niche::new(0, 4, 0, 1)),
            estree_field_indices: vec![],
            prepend_map: HashMap::new(),
            append_map: HashMap::new(),
        }))
    };
    parser.parse2(tokens.clone())
}

#[derive(Debug)]
enum EstreePart {
    Tag(String),
    KeyVal(String, String),
    List(String, Vec<EstreePart>),
}

fn parse_estree_parts(attr: &Attribute) -> Vec<EstreePart> {
    let syn::Meta::List(ml) = &attr.meta else {
        return vec![];
    };
    parse_estree_stream(ml.tokens.clone())
}

fn parse_estree_stream(tokens: proc_macro2::TokenStream) -> Vec<EstreePart> {
    let parser = |input: syn::parse::ParseStream| -> syn::Result<Vec<EstreePart>> {
        let mut out = Vec::new();
        while !input.is_empty() {
            let ident: syn::Ident = input.call(syn::ext::IdentExt::parse_any)?;
            let key = ident.to_string();
            if input.peek(syn::Token![=]) {
                let _eq: syn::Token![=] = input.parse()?;
                let val = if input.peek(syn::LitStr) {
                    let lit: syn::LitStr = input.parse()?;
                    lit.value()
                } else {
                    let id: syn::Ident = input.call(syn::ext::IdentExt::parse_any)?;
                    id.to_string()
                };
                out.push(EstreePart::KeyVal(key, val));
            } else if input.peek(syn::token::Paren) {
                let content;
                syn::parenthesized!(content in input);
                let inner_tokens: proc_macro2::TokenStream = content.parse()?;
                let inner = parse_estree_stream(inner_tokens);
                out.push(EstreePart::List(key, inner));
            } else {
                out.push(EstreePart::Tag(key));
            }
            if input.peek(Comma) {
                let _c: Comma = input.parse()?;
            }
        }
        Ok(out)
    };
    parser.parse2(tokens).unwrap_or_default()
}

/// Helper for parsing a `TypeRef` from a `DESER[...]` string inside `raw_deser`.
pub fn parse_type_ref_str(s: &str) -> TypeRef {
    let ty: Type = syn::parse_str(s).unwrap_or_else(|e| panic!("bad DESER type `{s}`: {e}"));
    parse_type(&ty)
}
