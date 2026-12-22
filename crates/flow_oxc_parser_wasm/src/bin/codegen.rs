/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Code generator for `flow_oxc_parser_wasm`:
//! - `crates/flow_oxc_parser_wasm/src/generated/assert_layouts.rs`
//! - `crates/flow_oxc_parser_wasm/src/generated/utf8_to_utf16_visit.rs`
//! - `packages/flow-parser/oxc-based-src/generated/deserialize_{ts,js}_range.{js,d.ts}`
//! - `packages/flow-parser/oxc-based-src/generated/constants.{js,d.ts}`
//! - `packages/flow-parser/oxc-based-src/generated/visitorKeys.{js,d.ts}`
//! - `packages/flow-parser/oxc-based-src/generated/rawTransfer.d.ts`
//! - `packages/flow-parser/oxc-based-src/generated/ast.d.ts`

mod codegen {
    pub mod assert_layouts;
    pub mod raw_transfer_js;
    pub mod schema;
    pub mod ts_types;
    pub mod utf8_visit;
}

use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    let flow_dir = find_flow_dir();
    let schema = codegen::schema::Schema::load(&flow_dir);

    let raw = codegen::raw_transfer_js::generate_all(&schema);
    let assert_layouts_rs =
        codegen::assert_layouts::generate_assert_layouts(&schema, &raw.used_options);
    let utf8_visit_rs = codegen::utf8_visit::generate_utf8_visit(&schema);
    let ts_types = codegen::ts_types::generate_ts_types(&schema);

    let rust_gen_dir = flow_dir.join("crates/flow_oxc_parser_wasm/src/generated");
    fs::create_dir_all(&rust_gen_dir).expect("create rust generated dir");
    fs::write(rust_gen_dir.join("assert_layouts.rs"), assert_layouts_rs)
        .expect("write assert_layouts.rs");
    fs::write(rust_gen_dir.join("utf8_to_utf16_visit.rs"), utf8_visit_rs)
        .expect("write utf8_to_utf16_visit.rs");

    let js_gen_dir = flow_dir.join("packages/flow-parser/oxc-based-src/generated");
    fs::create_dir_all(&js_gen_dir).expect("create js generated dir");
    for (filename, code) in &raw.deserializers {
        fs::write(js_gen_dir.join(filename), code)
            .unwrap_or_else(|e| panic!("write {filename}: {e}"));
        let dts_name = filename.replace(".js", ".d.ts");
        fs::write(js_gen_dir.join(&dts_name), &ts_types.deserialize_dts)
            .unwrap_or_else(|e| panic!("write {dts_name}: {e}"));
    }
    fs::write(js_gen_dir.join("constants.js"), &raw.constants_js).expect("write constants.js");
    fs::write(js_gen_dir.join("constants.d.ts"), &ts_types.constants_dts)
        .expect("write constants.d.ts");
    fs::write(js_gen_dir.join("visitorKeys.js"), &raw.visitor_keys_js)
        .expect("write visitorKeys.js");
    fs::write(
        js_gen_dir.join("visitorKeys.d.ts"),
        &ts_types.visitor_keys_dts,
    )
    .expect("write visitorKeys.d.ts");
    fs::write(
        js_gen_dir.join("rawTransfer.d.ts"),
        &ts_types.raw_transfer_dts,
    )
    .expect("write rawTransfer.d.ts");
    fs::write(js_gen_dir.join("ast.d.ts"), &ts_types.ast_dts).expect("write ast.d.ts");

    println!(
        "Generated {} structs, {} enums, {} metas, {} Option layouts, {} JS deserializers, and TS .d.ts definitions into {}",
        schema.structs.len(),
        schema.enums.len(),
        schema.metas.len(),
        raw.used_options.len(),
        raw.deserializers.len(),
        flow_dir.display()
    );
}

fn find_flow_dir() -> PathBuf {
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--flow-dir" {
            return PathBuf::from(args.next().expect("missing --flow-dir value"));
        }
    }
    let cwd = env::current_dir().expect("current_dir");
    for candidate in [cwd.clone(), cwd.join("fbcode/flow"), cwd.join("flow")] {
        if candidate
            .join("crates/flow_oxc_ast/src/ast/flow.rs")
            .is_file()
        {
            return candidate;
        }
    }
    panic!("could not locate fbcode/flow; pass --flow-dir <path>");
}
