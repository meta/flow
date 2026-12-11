/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use crate::ast;
    use crate::jsdoc;
    use crate::jsdoc::param;

    // ****************************
    // * AST construction helpers *
    // ****************************

    fn mk_line_comment(text: &str) -> Option<ast::Syntax<(), ()>> {
        Some(ast::Syntax {
            leading: Arc::from([ast::Comment {
                loc: (),
                kind: ast::CommentKind::Line,
                text: Arc::from(text),
                on_newline: false,
            }]),
            trailing: Arc::from([]),
            internal: (),
        })
    }

    fn mk_block_comment(text: &str) -> Option<ast::Syntax<(), ()>> {
        Some(ast::Syntax {
            leading: Arc::from([ast::Comment {
                loc: (),
                kind: ast::CommentKind::Block,
                text: Arc::from(text),
                on_newline: false,
            }]),
            trailing: Arc::from([]),
            internal: (),
        })
    }

    fn mk_block_comments(leading: &[&str], trailing: &[&str]) -> Option<ast::Syntax<(), ()>> {
        let block = |text: &&str| ast::Comment {
            loc: (),
            kind: ast::CommentKind::Block,
            text: Arc::from(*text),
            on_newline: false,
        };
        Some(ast::Syntax {
            leading: leading.iter().map(block).collect(),
            trailing: trailing.iter().map(block).collect(),
            internal: (),
        })
    }

    // ***********
    // * testing *
    // ***********

    fn string_of_option<T>(f: impl Fn(&T) -> String, opt: &Option<T>) -> String {
        match opt {
            None => "None".to_string(),
            Some(x) => format!("Some {}", f(x)),
        }
    }
    fn mk_test(
        comment: Option<ast::Syntax<(), ()>>,
        should_not_parse: bool,
        description: Option<Option<String>>,
        params: Option<Vec<(String, param::T)>>,
        unrecognized_tags: Option<Vec<(String, Option<String>)>>,
        deprecated: Option<String>,
    ) {
        match jsdoc::of_comments(comment.as_ref()) {
            None => assert!(should_not_parse, "JSDoc didn't parse"),
            Some((_, jsdoc)) => {
                if let Some(ref description) = description {
                    assert_eq!(
                        description,
                        jsdoc.description(),
                        "description mismatch: expected {:?}, got {:?}",
                        string_of_option(|s: &String| format!("{:?}", s), description),
                        string_of_option(|s: &String| format!("{:?}", s), jsdoc.description()),
                    );
                }
                if let Some(ref params) = params {
                    assert_eq!(params, &jsdoc.params().0, "params mismatch",);
                }
                assert_eq!(
                    deprecated.as_ref(),
                    jsdoc.deprecated(),
                    "deprecated mismatch",
                );
                if let Some(ref unrecognized_tags) = unrecognized_tags {
                    assert_eq!(
                        unrecognized_tags,
                        &jsdoc.unrecognized_tags().0,
                        "unrecognized tags mismatch",
                    );
                }
            }
        }
    }

    #[test]
    fn dont_parse_line() {
        mk_test(mk_line_comment("* foo"), true, None, None, None, None);
    }

    #[test]
    fn parse_description() {
        mk_test(
            mk_block_comment("* foo"),
            false,
            Some(Some(" foo".to_string())),
            None,
            None,
            None,
        );
    }

    #[test]
    fn parse_deprecated_with_str() {
        mk_test(
            mk_block_comment("* @deprecated foo"),
            false,
            None,
            None,
            None,
            Some(" foo".to_string()),
        );
    }

    #[test]
    fn parse_deprecated_without_str() {
        mk_test(
            mk_block_comment("* @deprecated"),
            false,
            None,
            None,
            None,
            Some("".to_string()),
        );
    }

    #[test]
    fn trim_asterisks() {
        mk_test(
            mk_block_comment(
                r#"*
                    *   foo
                    *   bar
                    *   @snap crackle
                    *   "#,
            ),
            false,
            Some(Some("\n   foo\n   bar".to_string())),
            None,
            None,
            None,
        );
    }

    #[test]
    fn pick_last_jsdoc_containing_leading_comment() {
        mk_test(
            mk_block_comments(&["* foo", "bar", "* baz", "snap"], &["* crackle"]),
            false,
            Some(Some(" baz".to_string())),
            None,
            None,
            None,
        );
    }

    #[test]
    fn no_description() {
        mk_test(
            mk_block_comment("*\n @unsupported"),
            false,
            Some(None),
            None,
            None,
            None,
        );
    }

    #[test]
    fn simple_param_descriptions() {
        mk_test(
            mk_block_comment(
                r#"* overall description
                    * @param a description for a
                    * @param {ignore this} b description for b
                    * @param c - hyphen before description for c
                    * @param d
                      @param
                      @param e  multiline
                    *           param description
                    * @unsupported tag to be skipped
                    * @arg f - arg alias for param tag
                    * @argument g - argument alias for param tag
                      @param
                      @param h
                      @param i description before eof"#,
            ),
            false,
            Some(Some(" overall description".to_string())),
            Some(vec![
                (
                    "a".to_string(),
                    vec![(
                        param::Path::Name,
                        param::Info {
                            description: Some("description for a".to_string()),
                            optional: param::Optionality::NotOptional,
                        },
                    )],
                ),
                (
                    "b".to_string(),
                    vec![(
                        param::Path::Name,
                        param::Info {
                            description: Some("description for b".to_string()),
                            optional: param::Optionality::NotOptional,
                        },
                    )],
                ),
                (
                    "c".to_string(),
                    vec![(
                        param::Path::Name,
                        param::Info {
                            description: Some(" hyphen before description for c".to_string()),
                            optional: param::Optionality::NotOptional,
                        },
                    )],
                ),
                (
                    "d".to_string(),
                    vec![(
                        param::Path::Name,
                        param::Info {
                            description: None,
                            optional: param::Optionality::NotOptional,
                        },
                    )],
                ),
                (
                    "e".to_string(),
                    vec![(
                        param::Path::Name,
                        param::Info {
                            description: Some(
                                "multiline\n           param description".to_string(),
                            ),
                            optional: param::Optionality::NotOptional,
                        },
                    )],
                ),
                (
                    "f".to_string(),
                    vec![(
                        param::Path::Name,
                        param::Info {
                            description: Some(" arg alias for param tag".to_string()),
                            optional: param::Optionality::NotOptional,
                        },
                    )],
                ),
                (
                    "g".to_string(),
                    vec![(
                        param::Path::Name,
                        param::Info {
                            description: Some(" argument alias for param tag".to_string()),
                            optional: param::Optionality::NotOptional,
                        },
                    )],
                ),
                (
                    "h".to_string(),
                    vec![(
                        param::Path::Name,
                        param::Info {
                            description: None,
                            optional: param::Optionality::NotOptional,
                        },
                    )],
                ),
                (
                    "i".to_string(),
                    vec![(
                        param::Path::Name,
                        param::Info {
                            description: Some("description before eof".to_string()),
                            optional: param::Optionality::NotOptional,
                        },
                    )],
                ),
            ]),
            None,
            None,
        );
    }

    #[test]
    fn advanced_params() {
        mk_test(
            mk_block_comment(
                r#"*
                    * @param [foo] - optional foo
                    * @param bar[] - element path of bar
                    * @param bar.x - member x path of bar
                    * @param [bar.y=this is a default] - optional member y path of bar with default
                    * @param [baz[]=this is another default] - optional element path of baz with default
                    * @param baz.bar.foo member foo of member bar of baz
                    * @param baz[].foo.bar member bar of member foo of element of baz
                    * @param qux.x.y[].z
                    * @param [qux[][].x]
                    * @param [qux=has a default]
                  "#,
            ),
            false,
            None,
            Some(vec![
                (
                    "foo".to_string(),
                    vec![(
                        param::Path::Name,
                        param::Info {
                            description: Some(" optional foo".to_string()),
                            optional: param::Optionality::Optional,
                        },
                    )],
                ),
                (
                    "bar".to_string(),
                    vec![
                        (
                            param::Path::Element(Box::new(param::Path::Name)),
                            param::Info {
                                description: Some(" element path of bar".to_string()),
                                optional: param::Optionality::NotOptional,
                            },
                        ),
                        (
                            param::Path::Member(Box::new(param::Path::Name), "x".to_string()),
                            param::Info {
                                description: Some(" member x path of bar".to_string()),
                                optional: param::Optionality::NotOptional,
                            },
                        ),
                        (
                            param::Path::Member(Box::new(param::Path::Name), "y".to_string()),
                            param::Info {
                                description: Some(
                                    " optional member y path of bar with default".to_string(),
                                ),
                                optional: param::Optionality::OptionalWithDefault(
                                    "this is a default".to_string(),
                                ),
                            },
                        ),
                    ],
                ),
                (
                    "baz".to_string(),
                    vec![
                        (
                            param::Path::Element(Box::new(param::Path::Name)),
                            param::Info {
                                description: Some(
                                    " optional element path of baz with default".to_string(),
                                ),
                                optional: param::Optionality::OptionalWithDefault(
                                    "this is another default".to_string(),
                                ),
                            },
                        ),
                        (
                            param::Path::Member(
                                Box::new(param::Path::Member(
                                    Box::new(param::Path::Name),
                                    "bar".to_string(),
                                )),
                                "foo".to_string(),
                            ),
                            param::Info {
                                description: Some("member foo of member bar of baz".to_string()),
                                optional: param::Optionality::NotOptional,
                            },
                        ),
                        (
                            param::Path::Member(
                                Box::new(param::Path::Member(
                                    Box::new(param::Path::Element(Box::new(param::Path::Name))),
                                    "foo".to_string(),
                                )),
                                "bar".to_string(),
                            ),
                            param::Info {
                                description: Some(
                                    "member bar of member foo of element of baz".to_string(),
                                ),
                                optional: param::Optionality::NotOptional,
                            },
                        ),
                    ],
                ),
                (
                    "qux".to_string(),
                    vec![
                        (
                            param::Path::Member(
                                Box::new(param::Path::Element(Box::new(param::Path::Member(
                                    Box::new(param::Path::Member(
                                        Box::new(param::Path::Name),
                                        "x".to_string(),
                                    )),
                                    "y".to_string(),
                                )))),
                                "z".to_string(),
                            ),
                            param::Info {
                                description: None,
                                optional: param::Optionality::NotOptional,
                            },
                        ),
                        (
                            param::Path::Member(
                                Box::new(param::Path::Element(Box::new(param::Path::Element(
                                    Box::new(param::Path::Name),
                                )))),
                                "x".to_string(),
                            ),
                            param::Info {
                                description: None,
                                optional: param::Optionality::Optional,
                            },
                        ),
                        (
                            param::Path::Name,
                            param::Info {
                                description: None,
                                optional: param::Optionality::OptionalWithDefault(
                                    "has a default".to_string(),
                                ),
                            },
                        ),
                    ],
                ),
            ]),
            None,
            None,
        );
    }

    #[test]
    fn description_tag() {
        mk_test(
            mk_block_comment(
                r#"* this description will be overridden
                    * @param a description for a
                    * @description this description overrides the first one
                    *   and can have multiple lines
                    * @param b another parameter"#,
            ),
            false,
            Some(Some(
                " this description overrides the first one\n   and can have multiple lines"
                    .to_string(),
            )),
            Some(vec![
                (
                    "a".to_string(),
                    vec![(
                        param::Path::Name,
                        param::Info {
                            description: Some("description for a".to_string()),
                            optional: param::Optionality::NotOptional,
                        },
                    )],
                ),
                (
                    "b".to_string(),
                    vec![(
                        param::Path::Name,
                        param::Info {
                            description: Some("another parameter".to_string()),
                            optional: param::Optionality::NotOptional,
                        },
                    )],
                ),
            ]),
            None,
            None,
        );
    }

    #[test]
    fn desc_tag() {
        mk_test(
            mk_block_comment(
                r#"* this description will be overridden
                    * @param a description for a
                    * @desc this desc overrides the first one
                    *   and can have multiple lines
                    * @param b another parameter"#,
            ),
            false,
            Some(Some(
                " this desc overrides the first one\n   and can have multiple lines".to_string(),
            )),
            Some(vec![
                (
                    "a".to_string(),
                    vec![(
                        param::Path::Name,
                        param::Info {
                            description: Some("description for a".to_string()),
                            optional: param::Optionality::NotOptional,
                        },
                    )],
                ),
                (
                    "b".to_string(),
                    vec![(
                        param::Path::Name,
                        param::Info {
                            description: Some("another parameter".to_string()),
                            optional: param::Optionality::NotOptional,
                        },
                    )],
                ),
            ]),
            None,
            None,
        );
    }

    #[test]
    fn unrecognized_tags() {
        mk_test(
            mk_block_comment(
                r#"* description
                    * @explorer-desc
                    * contents of explorer-desc tag
                    * @explorer-ignore
                    * @explorer-title some title
                    * @desc description 2 "#,
            ),
            false,
            Some(Some(" description 2".to_string())),
            None,
            Some(vec![
                (
                    "explorer-desc".to_string(),
                    Some("\n contents of explorer-desc tag".to_string()),
                ),
                ("explorer-ignore".to_string(), None),
                (
                    "explorer-title".to_string(),
                    Some(" some title".to_string()),
                ),
            ]),
            None,
        );
    }

    #[test]
    fn parse_type_tag_and_locs() {
        use std::ops::Deref;

        use crate::ast::types;
        use crate::ast::types::TypeInner;
        use crate::loc::Loc;
        use crate::loc::Position;

        let comment_loc = Loc {
            source: None,
            start: Position { line: 1, column: 0 },
            end: Position {
                line: 1,
                column: 21,
            },
        };
        let doc = jsdoc::parse("* @type {string} ").expect("should parse jsdoc");
        let Some(jsdoc::ParsedType::Type(annot)) = doc.parse_type(&comment_loc) else {
            panic!("expected ParsedType::Type");
        };
        assert!(matches!(annot.annotation.deref(), TypeInner::String { .. }));
        assert_eq!(
            annot.loc.start,
            Position {
                line: 1,
                column: 11
            }
        );
        assert_eq!(
            annot.loc.end,
            Position {
                line: 1,
                column: 17
            }
        );

        // Multiline object type with `*` margin preserves exact line/column locs.
        let multi = "*\n * @type {{\n *   a: string,\n *   b: number,\n * }}\n ";
        let doc = jsdoc::parse(multi).expect("should parse multiline jsdoc");
        let Some(jsdoc::ParsedType::Type(annot)) = doc.parse_type(&comment_loc) else {
            panic!("expected multiline ParsedType::Type");
        };
        let TypeInner::Object { inner: obj, .. } = annot.annotation.deref() else {
            panic!("expected Object type");
        };
        assert_eq!(obj.properties.len(), 2);
        let types::object::Property::NormalProperty(p0) = &obj.properties[0] else {
            panic!("expected normal property");
        };
        let types::object::PropertyValue::Init(Some(t0)) = &p0.value else {
            panic!("expected init value");
        };
        assert_eq!(t0.loc().start, Position { line: 3, column: 8 });
        assert_eq!(
            t0.loc().end,
            Position {
                line: 3,
                column: 14
            }
        );
    }

    #[test]
    fn parse_type_tag_syntax_and_normalization() {
        use std::ops::Deref;

        use crate::ast::types;
        use crate::ast::types::TypeInner;
        use crate::loc::Loc;
        use crate::loc::Position;

        let loc = Loc {
            source: None,
            start: Position { line: 1, column: 0 },
            end: Position {
                line: 1,
                column: 40,
            },
        };
        let parse_ty = |comment: &str| -> types::Type<Loc, Loc> {
            let doc = jsdoc::parse(comment).expect("should parse jsdoc");
            let Some(jsdoc::ParsedType::Type(annot)) = doc.parse_type(&loc) else {
                panic!("expected ParsedType::Type for `{comment}`");
            };
            annot.annotation
        };

        assert!(matches!(
            jsdoc::parse("* @type {const} ").unwrap().parse_type(&loc),
            Some(jsdoc::ParsedType::Const)
        ));
        assert!(matches!(
            parse_ty("* @type {*} ").deref(),
            TypeInner::Any { .. }
        ));
        assert!(matches!(
            parse_ty("* @type {?} ").deref(),
            TypeInner::Any { .. }
        ));
        assert!(matches!(
            parse_ty("* @type {?number} ").deref(),
            TypeInner::Union { inner, .. }
                if matches!(inner.types.0.deref(), TypeInner::Null { .. })
                    && matches!(inner.types.1.deref(), TypeInner::Number { .. })
                    && inner.types.0.loc().start < inner.types.1.loc().start
        ));
        assert!(matches!(
            parse_ty("* @type {number?} ").deref(),
            TypeInner::Union { inner, .. }
                if matches!(inner.types.0.deref(), TypeInner::Number { .. })
                    && matches!(inner.types.1.deref(), TypeInner::Null { .. })
                    && inner.types.0.loc().start < inner.types.1.loc().start
        ));
        assert!(matches!(
            parse_ty("* @type {!number} ").deref(),
            TypeInner::Number { .. }
        ));
        assert!(matches!(
            parse_ty("* @type {number!=} ").deref(),
            TypeInner::Union { .. }
        ));
        assert!(matches!(
            parse_ty("* @type {String} ").deref(),
            TypeInner::String { .. }
        ));
        assert!(matches!(
            parse_ty("* @type {object} ").deref(),
            TypeInner::Interface { .. }
        ));
        assert!(matches!(
            parse_ty("* @type {Object.<string, number>} ").deref(),
            TypeInner::Object { .. }
        ));
        assert!(matches!(
            parse_ty("* @type {function(string, number=): boolean} ").deref(),
            TypeInner::Function { .. }
        ));
        assert!(matches!(
            parse_ty("* @type {function(new: Date, string)} ").deref(),
            TypeInner::ConstructorType {
                from_jsdoc: true,
                ..
            }
        ));
        assert!(matches!(
            parse_ty("* @type {string?[]} ").deref(),
            TypeInner::Array { .. }
        ));
        assert!(matches!(
            parse_ty("* @type {\n  * | string\n} ").deref(),
            TypeInner::Union { inner, .. } if matches!(inner.types.0.deref(), TypeInner::Any { .. })
        ));

        // Labels named `object` / `String` are preserved as identifiers.
        let fn_t = parse_ty("* @type {(a?: number, object: string, String: boolean) => void} ");
        let TypeInner::Function { inner: fn_ty, .. } = fn_t.deref() else {
            panic!("expected Function");
        };
        assert_eq!(fn_ty.params.params.len(), 3);
        assert!(matches!(
            &fn_ty.params.params[1].param,
            types::function::ParamKind::Labeled { name, .. } if name.name == "object"
        ));
        assert!(matches!(
            &fn_ty.params.params[2].param,
            types::function::ParamKind::Labeled { name, .. } if name.name == "String"
        ));

        // Import types are marked `from_jsdoc: true`.
        let import_t = parse_ty("* @type {import('./types').Pet} ");
        let TypeInner::Generic { inner: g, .. } = import_t.deref() else {
            panic!("expected Generic");
        };
        let types::generic::Identifier::Qualified(q) = &g.id else {
            panic!("expected Qualified");
        };
        assert!(matches!(
            &q.qualification,
            types::generic::Identifier::ImportTypeAnnot(it) if it.from_jsdoc
        ));

        // Combined tags (`@flow` / `@deprecated` + `@type`) and nested braces in `@param`.
        let combined = jsdoc::parse("*\n * @flow\n * @deprecated old\n * @type {number}\n ")
            .expect("should parse combined");
        assert_eq!(combined.deprecated().map(String::as_str), Some(" old"));
        assert!(matches!(
            combined.parse_type(&loc),
            Some(jsdoc::ParsedType::Type(a)) if matches!(a.annotation.deref(), TypeInner::Number { .. })
        ));

        let nested_param =
            jsdoc::parse("* @param {{a: number}} x desc").expect("should parse nested param");
        assert_eq!(nested_param.params().0.len(), 1);
        assert_eq!(nested_param.params().0[0].0, "x");

        // Malformed `@type` yields None silently.
        assert!(
            jsdoc::parse("* @type {not valid !!!} ")
                .unwrap()
                .parse_type(&loc)
                .is_none()
        );

        // Unclosed or bare `@type` overrides earlier `@type` without swallowing a following tag.
        assert!(
            jsdoc::parse("*\n * @type {number}\n * @type {unclosed\n ")
                .unwrap()
                .parse_type(&loc)
                .is_none()
        );
        let bare_then_type =
            jsdoc::parse("*\n * @type {number}\n * @type\n * @type {string}\n ").unwrap();
        assert!(matches!(
            bare_then_type.parse_type(&loc),
            Some(jsdoc::ParsedType::Type(a)) if matches!(a.annotation.deref(), TypeInner::String { .. })
        ));
        let bare_then_deprecated = jsdoc::parse("*\n * @type\n * @deprecated old\n ").unwrap();
        assert!(bare_then_deprecated.parse_type(&loc).is_none());
        assert_eq!(
            bare_then_deprecated.deprecated().map(String::as_str),
            Some(" old")
        );

        // `find_last_type_tag` stops at the last comment carrying `@type` (no fallthrough).
        let mk_block = |text: &str| crate::ast::Comment {
            loc: loc.clone(),
            kind: crate::ast::CommentKind::Block,
            text: text.into(),
            on_newline: true,
        };
        let parse_list = |comments: &[crate::ast::Comment<Loc>]| {
            let (loc, doc) = jsdoc::find_last_type_tag(comments)?;
            doc.parse_type(loc)
        };
        assert!(matches!(
            parse_list(&[mk_block("* @type {number} "), mk_block("* @type {const} "),]),
            Some(jsdoc::ParsedType::Const)
        ));
        assert!(
            parse_list(&[
                mk_block("* @type {number} "),
                mk_block("* @type {unclosed "),
            ])
            .is_none()
        );
    }
}
