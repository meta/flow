/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Adapter that parses with `flow_oxc_parser` and converts the resulting
//! `flow_oxc_ast` into `flow_parser`'s AST (`Program<Loc, Loc>`).

pub mod class;
pub mod comment;
pub mod expression;
pub mod jsx;
pub mod literal;
pub mod matching;
pub mod pattern;
pub mod span;
pub mod statement;
pub mod types;

use std::cell::Cell;
use std::cell::RefCell;
use std::path::Path;
use std::sync::Arc;

use dupe::Dupe;
use flow_data_structure_wrapper::smol_str::FlowSmolStr;
use flow_oxc_allocator::Allocator;
use flow_oxc_ast::ast as oxc;
use flow_oxc_diagnostics::OxcDiagnostic;
use flow_oxc_parser::FlowCommentSyntaxMode;
use flow_oxc_parser::ParseOptions as OxcParseOptions;
use flow_oxc_parser::Parser;
use flow_oxc_span::SourceType;
use flow_parser::CommentSyntaxMode;
use flow_parser::ParseOptions;
use flow_parser::ast;
use flow_parser::file_key::FileKey;
use flow_parser::loc::LOC_NONE;
use flow_parser::loc::Loc;
use flow_parser::parse_error::ParseError;

use crate::span::SpanConverter;

/// State shared while converting one `flow_oxc_ast::ast::Program` into a
/// `flow_parser::ast::Program<Loc, Loc>`.
pub struct Converter<'a> {
    pub(crate) spans: SpanConverter<'a>,
    pub(crate) is_flow: bool,
    pub(crate) module_ref_prefix: Option<FlowSmolStr>,
    pub(crate) ambient_depth: Cell<u32>,
    pub(crate) comments: &'a [oxc::Comment],
    pub(crate) extra_errors: RefCell<Vec<(Loc, ParseError)>>,
}

impl<'a> Converter<'a> {
    pub fn new(source_text: &'a str, file_key: Option<FileKey>) -> Self {
        Self::with_is_flow(source_text, file_key, true)
    }

    pub fn with_is_flow(source_text: &'a str, file_key: Option<FileKey>, is_flow: bool) -> Self {
        Self {
            spans: SpanConverter::new(source_text, file_key),
            is_flow,
            module_ref_prefix: None,
            ambient_depth: Cell::new(0),
            comments: &[],
            extra_errors: RefCell::new(Vec::new()),
        }
    }

    pub fn with_context(
        source_text: &'a str,
        file_key: Option<FileKey>,
        is_flow: bool,
        module_ref_prefix: Option<FlowSmolStr>,
        is_dts: bool,
        comments: &'a [oxc::Comment],
    ) -> Self {
        Self {
            spans: SpanConverter::new(source_text, file_key),
            is_flow,
            module_ref_prefix,
            ambient_depth: Cell::new(if is_dts { 1 } else { 0 }),
            comments,
            extra_errors: RefCell::new(Vec::new()),
        }
    }

    pub fn is_flow(&self) -> bool {
        self.is_flow
    }

    pub fn module_ref_prefix(&self) -> Option<&str> {
        self.module_ref_prefix.as_deref()
    }

    pub fn is_ambient(&self) -> bool {
        self.ambient_depth.get() > 0
    }

    pub fn with_ambient<T>(&self, f: impl FnOnce() -> T) -> T {
        let prev = self.ambient_depth.get();
        self.ambient_depth.set(prev + 1);
        let res = f();
        self.ambient_depth.set(prev);
        res
    }

    pub fn without_ambient<T>(&self, f: impl FnOnce() -> T) -> T {
        let prev = self.ambient_depth.replace(0);
        let res = f();
        self.ambient_depth.set(prev);
        res
    }

    pub fn comments_for(&self, span: flow_oxc_span::Span) -> Option<ast::Syntax<Loc, ()>> {
        comment::attach_comments(&self.spans, self.comments, span)
    }

    pub fn push_error(&self, loc: Loc, error: ParseError) {
        self.extra_errors.borrow_mut().push((loc, error));
    }

    pub fn into_extra_errors(self) -> Vec<(Loc, ParseError)> {
        self.extra_errors.into_inner()
    }

    pub fn spans(&self) -> &SpanConverter<'a> {
        &self.spans
    }

    pub fn convert_program(&self, program: &oxc::Program<'_>) -> ast::Program<Loc, Loc> {
        let mut statements = Vec::with_capacity(program.directives.len() + program.body.len());
        for dir in &program.directives {
            statements.push(literal::convert_directive(&self.spans, dir));
        }
        for stmt in &program.body {
            statements.push(self.convert_statement(stmt));
        }
        let interpreter = program
            .hashbang
            .as_ref()
            .map(|hb| literal::convert_hashbang(&self.spans, hb));
        let all_comments = comment::convert_comments(&self.spans, &program.comments);
        ast::Program {
            loc: self.spans.loc(program.span),
            statements: Arc::from(statements),
            interpreter,
            comments: None,
            all_comments,
        }
    }
}

/// Map `flow_parser`'s [`CommentSyntaxMode`] into `flow_oxc_parser`'s [`FlowCommentSyntaxMode`].
pub fn to_oxc_comment_syntax_mode(mode: CommentSyntaxMode) -> FlowCommentSyntaxMode {
    match mode {
        CommentSyntaxMode::Recognize => FlowCommentSyntaxMode::Recognize,
        CommentSyntaxMode::IgnoreFileWithFormatDirective => {
            FlowCommentSyntaxMode::IgnoreFileWithFormatDirective
        }
        CommentSyntaxMode::IgnoreAll => FlowCommentSyntaxMode::IgnoreAll,
        CommentSyntaxMode::RecognizeOnlyForFileWithNoformat => {
            FlowCommentSyntaxMode::RecognizeOnlyForFileWithNoformat
        }
    }
}

/// Choose the [`SourceType`] for a Flow/JS/TS file path and parse options.
pub fn source_type_for_file(
    file_key: Option<&FileKey>,
    parse_options: Option<&ParseOptions>,
) -> SourceType {
    let path_str = file_key.map(|k| k.as_str()).unwrap_or("");
    let is_ts_ext = path_str.ends_with(".ts")
        || path_str.ends_with(".tsx")
        || path_str.ends_with(".mts")
        || path_str.ends_with(".cts");
    if is_ts_ext && let Ok(st) = SourceType::from_path(Path::new(path_str)) {
        return st;
    }
    let enable_flow = parse_options.is_none_or(|opts| opts.types);
    let base = if path_str.ends_with(".mjs") {
        SourceType::mjs()
    } else if path_str.ends_with(".cjs") {
        SourceType::cjs()
    } else {
        SourceType::unambiguous()
    };
    base.with_flow(enable_flow).with_jsx(true)
}

/// Convert an already-parsed `flow_oxc_ast` [`oxc::Program`] and its diagnostics into
/// a `flow_parser` [`ast::Program<Loc, Loc>`] and error list.
pub fn convert_program(
    source_text: &str,
    file_key: Option<FileKey>,
    program: &oxc::Program<'_>,
    diagnostics: &[OxcDiagnostic],
) -> (ast::Program<Loc, Loc>, Vec<(Loc, ParseError)>) {
    convert_program_with_options(source_text, file_key, program, diagnostics, None, false)
}

fn convert_program_with_options(
    source_text: &str,
    file_key: Option<FileKey>,
    program: &oxc::Program<'_>,
    diagnostics: &[OxcDiagnostic],
    module_ref_prefix: Option<FlowSmolStr>,
    explicit_ambient: bool,
) -> (ast::Program<Loc, Loc>, Vec<(Loc, ParseError)>) {
    let is_ambient = explicit_ambient || program.source_type.is_typescript_definition();
    let converter = Converter::with_context(
        source_text,
        file_key,
        program.source_type.is_flow(),
        module_ref_prefix,
        is_ambient,
        &program.comments,
    );
    let ast = converter.convert_program(program);
    let mut errors = comment::convert_diagnostics(&converter.spans, diagnostics);
    errors.extend(converter.into_extra_errors());
    (ast, errors)
}

/// Parse a source file with `flow_oxc_parser` and convert it to a `flow_parser` AST.
pub fn parse_program_file(
    parse_options: Option<ParseOptions>,
    file_name: FileKey,
    content: Result<&str, ()>,
) -> (ast::Program<Loc, Loc>, Vec<(Loc, ParseError)>) {
    let Ok(source_text) = content else {
        let loc = Loc {
            source: Some(file_name),
            ..LOC_NONE
        };
        let empty = ast::Program {
            loc: loc.dupe(),
            statements: Arc::from([]),
            interpreter: None,
            comments: None,
            all_comments: Arc::from([]),
        };
        return (empty, vec![(loc, ParseError::MalformedUnicode)]);
    };
    parse_with_file_opt(parse_options, Some(file_name), source_text)
}

/// Parse a source buffer without a `FileKey` (e.g. unsaved LSP documents).
pub fn parse_program_without_file(
    parse_options: Option<ParseOptions>,
    content: Result<&str, ()>,
) -> (ast::Program<Loc, Loc>, Vec<(Loc, ParseError)>) {
    let Ok(source_text) = content else {
        let empty = ast::Program {
            loc: LOC_NONE,
            statements: Arc::from([]),
            interpreter: None,
            comments: None,
            all_comments: Arc::from([]),
        };
        return (empty, vec![(LOC_NONE, ParseError::MalformedUnicode)]);
    };
    parse_with_file_opt(parse_options, None, source_text)
}

fn parse_with_file_opt(
    parse_options: Option<ParseOptions>,
    file_name: Option<FileKey>,
    source_text: &str,
) -> (ast::Program<Loc, Loc>, Vec<(Loc, ParseError)>) {
    let source_type = source_type_for_file(file_name.as_ref(), parse_options.as_ref());
    let comment_mode = parse_options
        .as_ref()
        .map_or(FlowCommentSyntaxMode::Recognize, |opts| {
            to_oxc_comment_syntax_mode(opts.comment_syntax)
        });
    let allow_return_outside_function = parse_options
        .as_ref()
        .is_some_and(|opts| opts.allow_return_outside_function);
    let explicit_ambient = parse_options.as_ref().is_some_and(|opts| opts.ambient);
    let module_ref_prefix = parse_options.and_then(|opts| opts.module_ref_prefix);
    let oxc_options = OxcParseOptions {
        preserve_parens: false,
        allow_return_outside_function,
        flow_comment_syntax: comment_mode,
        ..OxcParseOptions::default()
    };
    let allocator = Allocator::default();
    let ret = Parser::new(&allocator, source_text, source_type)
        .with_options(oxc_options)
        .parse();
    convert_program_with_options(
        source_text,
        file_name,
        &ret.program,
        &ret.diagnostics,
        module_ref_prefix,
        explicit_ambient,
    )
}

#[cfg(test)]
mod tests {
    use std::ops::Deref;

    use flow_oxc_span::Span;
    use flow_parser::file_key::FileKeyInner;
    use flow_parser::loc::Position;

    use super::*;

    fn test_file(name: &str) -> FileKey {
        FileKey::new(FileKeyInner::SourceFile(name.to_owned()))
    }

    #[test]
    fn span_converter_handles_ascii_crlf_unicode_and_line_separators() {
        let src = "abc\r\n日本語\nxy\u{2028}z\rq";
        let file = test_file("test.js");
        let conv = SpanConverter::new(src, Some(file.dupe()));

        assert_eq!(conv.position(0), Position { line: 1, column: 0 });
        assert_eq!(conv.position(3), Position { line: 1, column: 3 });
        // After \r\n (bytes 3..5), line 2 starts at byte 5
        assert_eq!(conv.position(5), Position { line: 2, column: 0 });
        // "日本語" is 9 UTF-8 bytes
        assert_eq!(conv.position(14), Position { line: 2, column: 9 });
        // After \n (byte 14), line 3 starts at byte 15
        assert_eq!(conv.position(15), Position { line: 3, column: 0 });
        // "xy" is 2 bytes, U+2028 is 3 bytes (17..20)
        assert_eq!(conv.position(20), Position { line: 4, column: 0 });
        // "z" is 1 byte (20), \r is 1 byte (21), "q" starts at byte 22
        assert_eq!(conv.position(22), Position { line: 5, column: 0 });

        let loc = conv.loc(Span::new(5, 14));
        assert_eq!(loc.source, Some(file));
        assert_eq!(loc.start, Position { line: 2, column: 0 });
        assert_eq!(loc.end, Position { line: 2, column: 9 });
        assert_eq!(conv.slice(Span::new(5, 14)), "日本語");
    }

    #[test]
    fn converts_comments_directives_and_hashbang() {
        let src = "#!/usr/bin/env node\n'use strict';\n// line comment\n/* block */\n";
        let file = test_file("test.js");
        let (prog, errors) = parse_program_file(None, file.dupe(), Ok(src));
        assert!(errors.is_empty(), "unexpected errors: {errors:?}");
        assert_eq!(
            prog.interpreter.as_ref().map(|(_, s)| s.as_str()),
            Some("/usr/bin/env node")
        );
        assert_eq!(prog.statements.len(), 1);
        match prog.statements[0].deref() {
            ast::statement::StatementInner::Expression { inner, .. } => {
                assert_eq!(inner.directive.as_deref(), Some("use strict"));
            }
            other => panic!("expected directive statement, got {other:?}"),
        }
        assert_eq!(prog.all_comments.len(), 2);
        assert_eq!(prog.all_comments[0].kind, ast::CommentKind::Line);
        assert_eq!(&*prog.all_comments[0].text, " line comment");
        assert_eq!(prog.all_comments[1].kind, ast::CommentKind::Block);
        assert_eq!(&*prog.all_comments[1].text, " block ");
    }

    #[test]
    fn converts_literals_and_diagnostics() {
        let allocator = Allocator::default();
        let src = "const a = 42; const b = 9007199254740993n; const c = /foo/gi; const d = 'hi';";
        let ret = Parser::new(&allocator, src, SourceType::mjs()).parse();
        assert!(ret.diagnostics.is_empty());
        let spans = SpanConverter::new(src, None);

        // Verify diagnostic conversion on invalid syntax
        let bad_src = "const = ;";
        let (_, errs) = parse_program_file(None, test_file("bad.js"), Ok(bad_src));
        assert!(!errs.is_empty(), "expected syntax error");
        assert_eq!(errs[0].0.start.line, 1);

        // Verify literal helpers directly
        if let oxc::Statement::VariableDeclaration(decl) = &ret.program.body[0]
            && let Some(oxc::Expression::NumericLiteral(num)) = &decl.declarations[0].init
        {
            let converted = literal::convert_numeric_literal(&spans, num);
            assert_eq!(converted.value, 42.0);
            assert_eq!(converted.raw.as_str(), "42");
        } else {
            panic!("expected numeric literal");
        }
        if let oxc::Statement::VariableDeclaration(decl) = &ret.program.body[1]
            && let Some(oxc::Expression::BigIntLiteral(bi)) = &decl.declarations[0].init
        {
            let converted = literal::convert_bigint_literal(&spans, bi);
            assert_eq!(converted.value, Some(9007199254740993));
            assert_eq!(converted.raw.as_str(), "9007199254740993n");
        } else {
            panic!("expected bigint literal");
        }
        if let oxc::Statement::VariableDeclaration(decl) = &ret.program.body[2]
            && let Some(oxc::Expression::RegExpLiteral(re)) = &decl.declarations[0].init
        {
            let converted = literal::convert_regexp_literal(&spans, re);
            assert_eq!(converted.pattern.as_str(), "foo");
            assert_eq!(converted.flags, "gi");
            assert_eq!(converted.raw, "/foo/gi");
        } else {
            panic!("expected regexp literal");
        }
        if let oxc::Statement::VariableDeclaration(decl) = &ret.program.body[3]
            && let Some(oxc::Expression::StringLiteral(s)) = &decl.declarations[0].init
        {
            let converted = literal::convert_string_literal(&spans, s);
            assert_eq!(converted.value.as_str(), "hi");
            assert_eq!(converted.raw.as_str(), "'hi'");
        } else {
            panic!("expected string literal");
        }
    }

    #[test]
    fn declare_class_call_properties() {
        let src = r#"
declare class C {
  (...text: string[]): string;
  static (options?: { a?: number }, offset?: number): string;
  static <T>(iter: ?Array<T>): C;
  static m(): void;
}
class Runtime {
  static(x: number): number { return x; }
}
"#;
        let (prog, errs) = parse_program_file(None, test_file("a.js"), Ok(src));
        assert!(errs.is_empty(), "{errs:?}");
        let ast::statement::StatementInner::DeclareClass { inner: dc, .. } =
            prog.statements[0].deref()
        else {
            panic!("expected DeclareClass");
        };
        assert_eq!(dc.body.1.properties.len(), 4);
        match &dc.body.1.properties[0] {
            ast::types::object::Property::CallProperty(cp) => {
                assert!(!cp.static_);
                assert!(cp.value.1.params.rest.is_some());
            }
            other => panic!("expected instance CallProperty, got {other:?}"),
        }
        match &dc.body.1.properties[1] {
            ast::types::object::Property::CallProperty(cp) => {
                assert!(cp.static_);
                assert_eq!(cp.value.1.params.params.len(), 2);
            }
            other => panic!("expected static CallProperty, got {other:?}"),
        }
        match &dc.body.1.properties[2] {
            ast::types::object::Property::CallProperty(cp) => {
                assert!(cp.static_);
                assert!(cp.value.1.tparams.is_some());
            }
            other => panic!("expected generic static CallProperty, got {other:?}"),
        }
        assert!(matches!(
            &dc.body.1.properties[3],
            ast::types::object::Property::NormalProperty(p) if p.static_ && p.method
        ));
        // Runtime class method named `static` stays a regular method.
        let ast::statement::StatementInner::ClassDeclaration { inner: cls, .. } =
            prog.statements[1].deref()
        else {
            panic!("expected ClassDeclaration");
        };
        assert!(matches!(
            &cls.body.body[0],
            ast::class::BodyElement::Method(m) if !m.static_
        ));

        // Methods named `static` with modifiers stay normal methods, not call properties.
        let mod_src = r#"
declare class M {
  static static(): void;
  abstract static(): void;
  override static(): void;
}
"#;
        let (prog, errs) = parse_program_file(None, test_file("a.js"), Ok(mod_src));
        assert!(errs.is_empty(), "{errs:?}");
        let ast::statement::StatementInner::DeclareClass { inner: dc, .. } =
            prog.statements[0].deref()
        else {
            panic!("expected DeclareClass");
        };
        assert_eq!(dc.body.1.properties.len(), 3);
        assert!(dc.body.1.properties.iter().all(|p| matches!(
            p,
            ast::types::object::Property::NormalProperty(np) if np.method
        )));

        // Non-`declare` `class` inside Flow `declare module` keeps `static(...)` as a method.
        let dm_src = "declare module 'm' { class C { static(x: number): void; } }";
        let (prog, errs) = parse_program_file(None, test_file("a.js"), Ok(dm_src));
        assert!(errs.is_empty(), "{errs:?}");
        let ast::statement::StatementInner::DeclareModule { inner: dm, .. } =
            prog.statements[0].deref()
        else {
            panic!("expected DeclareModule");
        };
        let ast::statement::StatementInner::ClassDeclaration { inner: cls, .. } =
            dm.body.1.body[0].deref()
        else {
            panic!("expected ClassDeclaration");
        };
        assert!(matches!(
            &cls.body.body[0],
            ast::class::BodyElement::DeclareMethod(m) if !m.static_
        ));
        for bad in [
            "declare class C { (this?: C): void; }",
            "declare class C { (a: number, this: C): void; }",
            "declare class C { (...this: Array<C>): void; }",
        ] {
            let (_, errs) = parse_program_file(None, test_file("a.js"), Ok(bad));
            assert!(!errs.is_empty(), "expected error for `{bad}`");
        }
    }

    #[test]
    fn ambient_dts_declare_class_and_declare_export() {
        // `.d.ts` ambient classes become DeclareClass, while `.js.flow` stays ClassDeclaration.
        let (dts_prog, errs) = parse_program_file(
            None,
            test_file("def.d.ts"),
            Ok("export class C { prop: string; }"),
        );
        assert!(errs.is_empty(), "{errs:?}");
        assert!(matches!(
            dts_prog.statements[0].deref(),
            ast::statement::StatementInner::DeclareExportDeclaration { .. }
        ));
        let (flow_prog, errs) = parse_program_file(
            None,
            test_file("def.js.flow"),
            Ok("export class C { [k: string]: number; }"),
        );
        assert!(errs.is_empty(), "{errs:?}");
        assert!(matches!(
            flow_prog.statements[0].deref(),
            ast::statement::StatementInner::ExportNamedDeclaration { .. }
        ));

        // `declare export { ... }` / `declare export *` become DeclareExportDeclaration;
        // `declare export type { ... }` / `declare export type *` preserve ExportType.
        let (prog, errs) = parse_program_file(
            None,
            test_file("a.js"),
            Ok(
                "declare function F(): void;\ndeclare export { F as default };\ndeclare export * from 'm';\ntype T = number;\ndeclare export type { T };\ndeclare export type * from 'm';",
            ),
        );
        assert!(errs.is_empty(), "{errs:?}");
        assert!(matches!(
            prog.statements[1].deref(),
            ast::statement::StatementInner::DeclareExportDeclaration { .. }
        ));
        assert!(matches!(
            prog.statements[2].deref(),
            ast::statement::StatementInner::DeclareExportDeclaration { .. }
        ));
        assert!(matches!(
            prog.statements[4].deref(),
            ast::statement::StatementInner::ExportNamedDeclaration { inner, .. }
                if inner.export_kind == ast::statement::ExportKind::ExportType
        ));
        assert!(matches!(
            prog.statements[5].deref(),
            ast::statement::StatementInner::ExportNamedDeclaration { inner, .. }
                if inner.export_kind == ast::statement::ExportKind::ExportType
        ));

        // `declare class` extends call (`ExtendsCall`).
        let (prog, errs) = parse_program_file(
            None,
            test_file("a.js"),
            Ok("declare class C<T> extends M<T>(NS.Base<T>) {}"),
        );
        assert!(errs.is_empty(), "{errs:?}");
        let ast::statement::StatementInner::DeclareClass { inner: dc, .. } =
            prog.statements[0].deref()
        else {
            panic!("expected DeclareClass");
        };
        assert!(matches!(
            dc.extends.as_ref().map(|(_, e)| e),
            Some(ast::statement::DeclareClassExtends::ExtendsCall { .. })
        ));

        // Function bodies inside ambient files clear ambient depth (`without_ambient`).
        let (fn_prog, errs) = parse_program_file(
            Some(ParseOptions {
                ambient: true,
                ..ParseOptions::default()
            }),
            test_file("foo.js"),
            Ok("function f() { let x; x = 1; return x; }"),
        );
        assert!(errs.is_empty(), "{errs:?}");
        let ast::statement::StatementInner::FunctionDeclaration { inner: func, .. } =
            fn_prog.statements[0].deref()
        else {
            panic!("expected FunctionDeclaration");
        };
        let ast::function::Body::BodyBlock((_, block)) = &func.body else {
            panic!("expected BodyBlock");
        };
        assert!(matches!(
            block.body[0].deref(),
            ast::statement::StatementInner::VariableDeclaration { .. }
        ));

        // Non-ambient `namespace N { export class C { ... } }` in `.ts` stays `ClassDeclaration`.
        let (ts_ns_prog, errs) = parse_program_file(
            None,
            test_file("ns.ts"),
            Ok(
                "namespace N { export class C { m(): number { return 1; } static { let x = 1; } } }",
            ),
        );
        assert!(errs.is_empty(), "{errs:?}");
        let ast::statement::StatementInner::DeclareNamespace { inner: ns, .. } =
            ts_ns_prog.statements[0].deref()
        else {
            panic!("expected DeclareNamespace");
        };
        assert!(matches!(
            ns.body.1.body[0].deref(),
            ast::statement::StatementInner::ExportNamedDeclaration { .. }
        ));

        // Static blocks clear ambient depth (`without_ambient`).
        let (sb_prog, errs) = parse_program_file(
            Some(ParseOptions {
                ambient: true,
                ..ParseOptions::default()
            }),
            test_file("sb.js"),
            Ok("class C { static { let x; x = 1; } }"),
        );
        assert!(errs.is_empty(), "{errs:?}");
        let ast::statement::StatementInner::ClassDeclaration { inner: cls, .. } =
            sb_prog.statements[0].deref()
        else {
            panic!("expected ClassDeclaration");
        };
        let ast::class::BodyElement::StaticBlock(sb) = &cls.body.body[0] else {
            panic!("expected StaticBlock");
        };
        assert!(matches!(
            sb.body[0].deref(),
            ast::statement::StatementInner::VariableDeclaration { .. }
        ));
    }
}
