//! Minimal JSON/JSONC parser producing a `tsrs_ast::SourceFile` for `tsconfig.json` without `tsrs_parser`.

use tsrs_ast::{
    self as ast, Diagnostic, Kind, Node, NodeFactory, NodeFlags, SourceFile,
    SourceFileParseOptions,
};
use tsrs_core::{P, TextRange, alloc_str};
use tsrs_diagnostics as diagnostics;
use tsrs_scanner::Scanner;

struct JsonParser {
    scanner: Scanner,
    factory: NodeFactory,
    diagnostics: Vec<P<Diagnostic>>,
    text_len: u32,
}

impl JsonParser {
    fn new(text: &'static str) -> Self {
        let mut scanner = Scanner::new();
        scanner.set_text(text);
        scanner.scan();
        Self {
            scanner,
            factory: NodeFactory::default(),
            diagnostics: Vec::new(),
            text_len: text.len() as u32,
        }
    }

    fn token(&self) -> Kind {
        self.scanner.token()
    }

    fn next(&mut self) -> Kind {
        self.scanner.scan()
    }

    fn parse_value(&mut self) -> Option<P<Node>> {
        let start = self.scanner.token_full_start();
        match self.token() {
            Kind::OpenBraceToken => Some(self.parse_object()),
            Kind::OpenBracketToken => Some(self.parse_array()),
            Kind::StringLiteral => {
                let val = alloc_str(self.scanner.token_value());
                let flags = self.scanner.token_flags();
                let end = self.scanner.token_end();
                self.next();
                let node = self.factory.new_string_literal(val, flags);
                node.set_loc(TextRange::new(start, end));
                Some(node)
            }
            Kind::NumericLiteral => {
                let val = alloc_str(self.scanner.token_value());
                let flags = self.scanner.token_flags();
                let end = self.scanner.token_end();
                self.next();
                let node = self.factory.new_numeric_literal(val, flags);
                node.set_loc(TextRange::new(start, end));
                Some(node)
            }
            Kind::MinusToken => {
                self.next();
                let operand = self.parse_value()?;
                let end = operand.end().source_offset().unwrap_or(self.scanner.token_end());
                let node = self.factory.new_prefix_unary_expression(Kind::MinusToken, operand);
                node.set_loc(TextRange::new(start, end));
                Some(node)
            }
            Kind::TrueKeyword | Kind::FalseKeyword | Kind::NullKeyword => {
                let k = self.token();
                let end = self.scanner.token_end();
                self.next();
                let node = self.factory.new_token(k);
                node.set_loc(TextRange::new(start, end));
                Some(node)
            }
            _ => None,
        }
    }

    fn parse_object(&mut self) -> P<Node> {
        let start = self.scanner.token_full_start();
        self.next(); // '{'
        let list_start = self.scanner.token_full_start();
        let mut props = Vec::new();
        while self.token() != Kind::CloseBraceToken && self.token() != Kind::EndOfFile {
            let prop_start = self.scanner.token_full_start();
            let name = match self.token() {
                Kind::StringLiteral => {
                    let val = alloc_str(self.scanner.token_value());
                    let flags = self.scanner.token_flags();
                    let end = self.scanner.token_end();
                    self.next();
                    let n = self.factory.new_string_literal(val, flags);
                    n.set_loc(TextRange::new(prop_start, end));
                    n
                }
                k if k == Kind::Identifier || ast::is_keyword_kind(k) => {
                    let val = alloc_str(self.scanner.token_value());
                    let end = self.scanner.token_end();
                    self.next();
                    let n = self.factory.new_identifier(val);
                    n.set_loc(TextRange::new(prop_start, end));
                    n
                }
                _ => {
                    self.next();
                    continue;
                }
            };
            if self.token() == Kind::ColonToken {
                self.next();
            }
            let init = match self.parse_value() {
                Some(v) => v,
                None => {
                    let n = self.factory.new_token(Kind::NullKeyword);
                    n.set_loc(TextRange::new(self.scanner.token_start(), self.scanner.token_end()));
                    n
                }
            };
            let prop_end = init.end().source_offset().unwrap_or(self.scanner.token_end());
            let prop = self.factory.new_property_assignment(None, name, None, None, init);
            prop.set_loc(TextRange::new(prop_start, prop_end));
            props.push(prop);
            if self.token() == Kind::CommaToken {
                self.next();
            } else if self.token() != Kind::CloseBraceToken {
                break;
            }
        }
        let list_end = self.scanner.token_start();
        let end = if self.token() == Kind::CloseBraceToken {
            let e = self.scanner.token_end();
            self.next();
            e
        } else {
            self.text_len
        };
        let prop_list = self.factory.new_node_list(props);
        prop_list.loc.set(TextRange::new(list_start, list_end));
        let obj = self.factory.new_object_literal_expression(prop_list, true);
        obj.set_loc(TextRange::new(start, end));
        obj
    }

    fn parse_array(&mut self) -> P<Node> {
        let start = self.scanner.token_full_start();
        self.next(); // '['
        let list_start = self.scanner.token_full_start();
        let mut elems = Vec::new();
        while self.token() != Kind::CloseBracketToken && self.token() != Kind::EndOfFile {
            if let Some(v) = self.parse_value() {
                elems.push(v);
            } else {
                self.next();
            }
            if self.token() == Kind::CommaToken {
                self.next();
            } else if self.token() != Kind::CloseBracketToken {
                break;
            }
        }
        let list_end = self.scanner.token_start();
        let end = if self.token() == Kind::CloseBracketToken {
            let e = self.scanner.token_end();
            self.next();
            e
        } else {
            self.text_len
        };
        let elem_list = self.factory.new_node_list(elems);
        elem_list.loc.set(TextRange::new(list_start, list_end));
        let arr = self.factory.new_array_literal_expression(elem_list, false);
        arr.set_loc(TextRange::new(start, end));
        arr
    }
}

pub(crate) fn parse_json_source_file(
    opts: SourceFileParseOptions,
    source_text: &str,
) -> P<SourceFile> {
    let text = alloc_str(source_text);
    let mut parser = JsonParser::new(text);
    let mut stmts = Vec::new();
    if let Some(expr) = parser.parse_value() {
        let loc = expr.loc();
        let stmt = parser.factory.new_expression_statement(expr);
        stmt.set_loc(loc);
        stmts.push(stmt);
    } else if parser.token() != Kind::EndOfFile {
        let range = TextRange::new(parser.scanner.token_start(), parser.scanner.token_end());
        parser.diagnostics.push(ast::new_diagnostic(
            None,
            range,
            &diagnostics::X_0_EXPECTED,
            &[&"{"],
        ));
    }
    let stmt_list = parser.factory.new_node_list(stmts);
    stmt_list.loc.set(TextRange::new(0, parser.text_len));
    let eof = parser.factory.new_token(Kind::EndOfFile);
    eof.set_loc(TextRange::new(parser.text_len, parser.text_len));
    let sf_node = parser.factory.new_source_file(opts, text, stmt_list, eof);
    sf_node.set_loc(TextRange::new(0, parser.text_len));
    sf_node.set_flags(sf_node.flags() | NodeFlags::JsonFile);
    ast::set_parent_in_children(sf_node);
    let sf = sf_node.as_source_file_p();
    if !parser.diagnostics.is_empty() {
        for d in &parser.diagnostics {
            d.set_file(Some(sf));
        }
        sf.set_diagnostics(&parser.diagnostics);
    }
    sf
}
