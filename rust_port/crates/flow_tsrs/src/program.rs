/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::cell::Cell;
use std::collections::hash_map::Entry;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::MutexGuard;

use dupe::Dupe;
use dupe::OptionDupedExt;
use flow_parser::file_key::FileKey;
use flow_parser::loc::Loc;
use flow_type_sig::packed_type_sig;
use rustc_hash::FxHashMap;
use rustc_hash::FxHashSet;
use tsrs_ast as ast;
use tsrs_ast::CommentDirective;
use tsrs_ast::CommentDirectiveKind;
use tsrs_ast::Kind;
use tsrs_ast::ModifierFlags;
use tsrs_ast::ModifierList;
use tsrs_ast::Node;
use tsrs_ast::NodeFlags;
use tsrs_ast::NodeList;
use tsrs_ast::NodeVisitor;
use tsrs_ast::NodeVisitorHooks;
use tsrs_ast::SourceFile;
use tsrs_ast::SourceFileMetaData;
use tsrs_ast::SourceFileParseOptions;
use tsrs_core::CompilerOptions;
use tsrs_core::LanguageVariant;
use tsrs_core::ModuleKind;
use tsrs_core::P;
use tsrs_core::ResolutionMode;
use tsrs_core::ScriptKind;
use tsrs_core::TextPos;
use tsrs_core::TextRange;
use tsrs_core::alloc_str;
use tsrs_core::alloc_vec;
use tsrs_core::tspath;
use tsrs_core::tspath::Path;
use tsrs_module::ModeAwareCache;
use tsrs_module::ResolvedModule;
use tsrs_module::mode_aware_cache_get;
use tsrs_module::packagejson;
use tsrs_module::symlinks::KnownSymlinks;
use tsrs_modulespecifiers::ModuleSpecifierGenerationHost;
use tsrs_tsoptions::ParsedCommandLine;
use tsrs_tsoptions::SourceOutputAndProjectReference;
use tsrs_tsoptions::outputpaths::OutputPathsHost;

/// Normalizes a file name to an absolute forward-slash path as required by `tsrs_ast::SourceFile`.
pub fn normalize_tsrs_file_name(name: &str) -> String {
    let forward = name.replace('\\', "/");
    let rooted = if forward.starts_with('/') {
        forward
    } else {
        format!("/{forward}")
    };
    tspath::normalize_path(&rooted)
}

pub fn tsrs_path_of(file_name: &str) -> Path {
    Path::new(normalize_tsrs_file_name(file_name))
}

pub fn script_kind_for_file_name(file_name: &str) -> ScriptKind {
    let lower = file_name.to_ascii_lowercase();
    if lower.ends_with(".tsx") {
        ScriptKind::TSX
    } else if lower.ends_with(".jsx") {
        ScriptKind::JSX
    } else if lower.ends_with(".js") || lower.ends_with(".mjs") || lower.ends_with(".cjs") {
        ScriptKind::JS
    } else if lower.ends_with(".json") {
        ScriptKind::JSON
    } else {
        ScriptKind::TS
    }
}

pub fn is_declaration_file_name(file_name: &str) -> bool {
    let lower = file_name.to_ascii_lowercase();
    lower.ends_with(".d.ts") || lower.ends_with(".d.mts") || lower.ends_with(".d.cts")
}

/// Scans comment text for TypeScript `@ts-expect-error` and `@ts-ignore` directives.
pub fn scan_comment_directives(text: &str) -> Vec<CommentDirective> {
    let mut directives = Vec::new();
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    while i < len {
        match bytes[i] {
            b'"' | b'\'' | b'`' => {
                let quote = bytes[i];
                i += 1;
                while i < len {
                    if bytes[i] == b'\\' {
                        i += 2;
                        continue;
                    }
                    if bytes[i] == quote {
                        i += 1;
                        break;
                    }
                    i += 1;
                }
            }
            b'/' if i + 1 < len && bytes[i + 1] == b'/' => {
                let start = i;
                i += 2;
                while i < len && bytes[i] != b'\n' && bytes[i] != b'\r' {
                    i += 1;
                }
                let comment_body = &text[start + 2..i];
                if let Some(kind) = classify_directive_line(comment_body) {
                    directives.push(CommentDirective {
                        loc: TextRange::new(start as u32, i as u32),
                        kind,
                    });
                }
            }
            b'/' if i + 1 < len && bytes[i + 1] == b'*' => {
                let start = i;
                i += 2;
                while i + 1 < len && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                    i += 1;
                }
                let body_end = if i + 1 < len {
                    let end = i;
                    i += 2;
                    end
                } else {
                    i = len;
                    len
                };
                if let Some(comment_body) = text.get(start + 2..body_end) {
                    // TypeScript inspects the last line of a multi-line comment for @ts-ignore / @ts-expect-error.
                    if let Some(last_line) = comment_body.rsplit('\n').next() {
                        if let Some(kind) = classify_directive_line(last_line) {
                            directives.push(CommentDirective {
                                loc: TextRange::new(start as u32, i as u32),
                                kind,
                            });
                        }
                    }
                }
            }
            _ => {
                i += 1;
            }
        }
    }
    directives
}

fn classify_directive_line(line: &str) -> Option<CommentDirectiveKind> {
    let trimmed = line.trim_start_matches(|c: char| c.is_whitespace() || c == '/' || c == '*');
    if let Some(rest) = trimmed.strip_prefix("@ts-expect-error") {
        if rest.is_empty()
            || !rest
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
        {
            return Some(CommentDirectiveKind::ExpectError);
        }
    } else if let Some(rest) = trimmed.strip_prefix("@ts-ignore") {
        if rest.is_empty()
            || !rest
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
        {
            return Some(CommentDirectiveKind::Ignore);
        }
    }
    None
}

/// Returns true if the leading comment trivia at the top of `text` contains a TypeScript
/// `// @ts-nocheck` directive (not superseded by a later `// @ts-check` directive), matching
/// TypeScript's `getCheckJsDirective` behavior.
pub fn has_ts_nocheck_directive(text: &str) -> bool {
    let mut rest = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    // Skip optional shebang line.
    if let Some(after_shebang) = rest.strip_prefix("#!") {
        rest = match after_shebang.find(['\n', '\r', '\u{2028}', '\u{2029}']) {
            Some(pos) => &after_shebang[pos..],
            None => "",
        };
    }
    let mut enabled: Option<bool> = None;
    while !rest.is_empty() {
        rest = rest.trim_start_matches(char::is_whitespace);
        if let Some(after_slashes) = rest.strip_prefix("//") {
            let line_end = after_slashes
                .find(['\n', '\r', '\u{2028}', '\u{2029}'])
                .unwrap_or(after_slashes.len());
            let line = &after_slashes[..line_end];
            rest = &after_slashes[line_end..];
            // Accept `//` or `///` (matching TypeScript's `getCheckJsDirective`).
            let after_opt_third = line.strip_prefix('/').unwrap_or(line);
            let trimmed = after_opt_third.trim_start_matches(char::is_whitespace);
            let trimmed_bytes = trimmed.as_bytes();
            let matches_tag = |tag: &str| -> bool {
                if let Some(prefix) = trimmed_bytes.get(..tag.len())
                    && prefix.eq_ignore_ascii_case(tag.as_bytes())
                {
                    let tail = &trimmed[tag.len()..];
                    tail.is_empty()
                        || tail
                            .chars()
                            .next()
                            .is_some_and(|c| c.is_whitespace() || c == ':')
                } else {
                    false
                }
            };
            if matches_tag("@ts-nocheck") {
                enabled = Some(false);
            } else if matches_tag("@ts-check") {
                enabled = Some(true);
            }
        } else if let Some(after_open) = rest.strip_prefix("/*") {
            match after_open.find("*/") {
                Some(close_pos) => {
                    rest = &after_open[close_pos + 2..];
                }
                None => break,
            }
        } else {
            break;
        }
    }
    enabled == Some(false)
}

/// Finalizes a newly built `tsrs_ast::SourceFile` (parents, flags, module indicators, imports,
/// ambient modules, comment directives) and runs `tsrs_binder::bind_source_file`.
pub fn finish_and_bind_source_file(
    sf_node: P<Node>,
    script_kind: ScriptKind,
    is_declaration_file: bool,
    extra_flags: NodeFlags,
    parse_opts: &SourceFileParseOptions,
    comment_directives: Vec<CommentDirective>,
) -> P<SourceFile> {
    let sf = sf_node.as_source_file_p();
    let text_len = sf.text().len() as u32;
    sf_node.set_loc(TextRange::new(0, text_len));
    ast::set_parent_in_children(sf_node);

    let language_variant = match script_kind {
        ScriptKind::JSX | ScriptKind::TSX => LanguageVariant::JSX,
        _ => LanguageVariant::Standard,
    };
    sf.is_declaration_file.set(is_declaration_file);
    sf.language_variant.set(language_variant);
    sf.script_kind.set(script_kind);
    let mut flags = sf_node.flags() | extra_flags;
    let is_js = matches!(script_kind, ScriptKind::JS | ScriptKind::JSX);
    if is_js {
        flags |= NodeFlags::JavaScriptFile;
    }
    if is_declaration_file {
        flags |= NodeFlags::Ambient;
    }
    sf_node.set_flags(flags);
    finalize_ast_locs_and_flags(sf_node, is_declaration_file, is_js);
    sf.set_has_lazy_jsdoc(false);
    sf.set_jsdoc_cache(FxHashMap::default());
    if !comment_directives.is_empty() {
        sf.comment_directives.set(alloc_vec(comment_directives));
    }

    ast::set_external_module_indicator(&sf, parse_opts.external_module_indicator_options);
    if is_js
        && sf
            .external_module_indicator
            .get()
            .is_none_or(|ind| ind == sf.as_node())
    {
        set_commonjs_module_indicator(sf);
    }
    collect_external_module_references(sf);
    tsrs_binder::bind_source_file(sf);
    sf
}

fn set_commonjs_module_indicator(sf: P<SourceFile>) {
    fn walk(node: P<Node>, found: &mut Option<P<Node>>) -> bool {
        if found.is_some() {
            return true;
        }
        if node.kind() == Kind::CallExpression {
            if ast::is_require_call(node, false)
                || ast::get_assignment_declaration_kind(node)
                    == ast::JSDeclarationKind::ObjectDefinePropertyExports
            {
                *found = Some(node);
                return true;
            }
        } else if node.kind() == Kind::BinaryExpression
            && matches!(
                ast::get_assignment_declaration_kind(node),
                ast::JSDeclarationKind::ModuleExports | ast::JSDeclarationKind::ExportsProperty
            )
            && node
                .parent()
                .is_some_and(|p| p.kind() == Kind::ExpressionStatement)
        {
            *found = Some(node);
            return true;
        }
        node.for_each_child(&mut |child| walk(child, found))
    }
    let mut found = None;
    let _ = walk(sf.as_node(), &mut found);
    if found.is_some() {
        sf.common_js_module_indicator.set(found);
    }
}

/// Ensures every node, token, modifier, NodeList, and ModifierList in `sf_node` has a valid
/// non-synthetic `TextRange`, tight `NodeList` end bounds (no spurious trailing commas), and
/// propagated syntactic context flags (`Ambient`, `AwaitContext`, `YieldContext`, `JavaScriptFile`).
fn finalize_ast_locs_and_flags(sf_node: P<Node>, is_declaration_file: bool, is_js_file: bool) {
    #[derive(Clone, Copy)]
    struct Ctx {
        parent_loc: TextRange,
        ambient: bool,
        await_ctx: bool,
        yield_ctx: bool,
    }

    let state = Rc::new(Cell::new(Ctx {
        parent_loc: sf_node.loc(),
        ambient: is_declaration_file,
        await_ctx: false,
        yield_ctx: false,
    }));

    let pos_or = |pos: TextPos, default: u32| -> u32 {
        match pos {
            TextPos::Source(p) => p.get(),
            TextPos::Synthetic => default,
        }
    };

    let sf_text: &'static str = sf_node.as_source_file().text();
    let text_len = sf_text.len() as u32;
    let valid_char_span = move |p: u32| -> (u32, u32) {
        if text_len == 0 {
            return (0, 0);
        }
        let mut s = p.min(text_len) as usize;
        while s > 0 && !sf_text.is_char_boundary(s) {
            s -= 1;
        }
        if s < sf_text.len() {
            let ch_len = sf_text[s..].chars().next().map_or(1, char::len_utf8);
            (s as u32, (s + ch_len) as u32)
        } else {
            let last_len = sf_text.chars().next_back().map_or(1, char::len_utf8);
            ((sf_text.len() - last_len) as u32, text_len)
        }
    };
    let fix_node_loc = move |node: P<Node>, fallback: TextRange| -> (TextRange, bool) {
        let loc = node.loc();
        if loc.pos().is_synthetic() || loc.end().is_synthetic() {
            if node.kind() == Kind::EndOfFile {
                let r = TextRange::new(text_len, text_len);
                node.set_loc(r);
                return (r, false);
            }
            let p = pos_or(fallback.pos(), 0).min(text_len);
            // In `tsrs_ast`, a non-synthetic node with `pos == end` is treated as
            // `node_is_missing(node) == true`! Ensure synthetic nodes/tokens receive a
            // non-empty valid UTF-8 char span within `0..text_len` whenever `text_len > 0`.
            let (s, e) = valid_char_span(p);
            let r = TextRange::new(s, e);
            node.set_loc(r);
            (r, true)
        } else {
            (loc, false)
        }
    };

    let apply_flags = move |node: P<Node>, ctx: Ctx| {
        let mut f = node.flags();
        if ctx.ambient {
            f |= NodeFlags::Ambient;
        }
        if ctx.await_ctx {
            f |= NodeFlags::AwaitContext;
        }
        if ctx.yield_ctx {
            f |= NodeFlags::YieldContext;
        }
        if is_js_file {
            f |= NodeFlags::JavaScriptFile;
        }
        node.set_flags(f);
    };

    let state_visit = state.clone();
    let visit = Rc::new(
        move |v: &mut NodeVisitor, node: P<Node>| -> Option<P<Node>> {
            let prev = state_visit.get();
            let (loc, was_synthetic) = fix_node_loc(node, prev.parent_loc);

            // Determine whether this node enters an ambient context (e.g. `declare ...`).
            let has_declare = node.modifiers().is_some_and(|m| {
                m.nodes()
                    .iter()
                    .any(|&tok| tok.kind() == Kind::DeclareKeyword)
            });
            let self_ambient = prev.ambient || has_declare;

            // Check if this node is a function-like boundary that resets/sets AwaitContext & YieldContext.
            let is_fn_boundary = matches!(
                node.kind(),
                Kind::FunctionDeclaration
                    | Kind::FunctionExpression
                    | Kind::ArrowFunction
                    | Kind::MethodDeclaration
                    | Kind::GetAccessor
                    | Kind::SetAccessor
                    | Kind::Constructor
                    | Kind::ClassStaticBlockDeclaration
            );
            let (child_await, child_yield) = if is_fn_boundary {
                let is_async = node.modifiers().is_some_and(|m| {
                    m.nodes()
                        .iter()
                        .any(|&tok| tok.kind() == Kind::AsyncKeyword)
                });
                let is_gen = match node.kind() {
                    Kind::FunctionDeclaration => {
                        node.as_function_declaration().asterisk_token().is_some()
                    }
                    Kind::FunctionExpression => {
                        node.as_function_expression().asterisk_token().is_some()
                    }
                    Kind::MethodDeclaration => {
                        node.as_method_declaration().asterisk_token().is_some()
                    }
                    _ => false,
                };
                (is_async, is_gen)
            } else {
                (prev.await_ctx, prev.yield_ctx)
            };

            apply_flags(
                node,
                Ctx {
                    parent_loc: loc,
                    ambient: self_ambient,
                    await_ctx: prev.await_ctx,
                    yield_ctx: prev.yield_ctx,
                },
            );

            state_visit.set(Ctx {
                parent_loc: loc,
                ambient: self_ambient,
                await_ctx: child_await,
                yield_ctx: child_yield,
            });
            let _ = v.visit_each_child(Some(node));
            // If this container node started synthetic, expand its span to enclose all children so
            // `parent.pos() <= child.pos() <= child.end() <= parent.end()` always holds.
            if was_synthetic {
                let mut min_pos: Option<u32> = None;
                let mut max_end: Option<u32> = None;
                node.for_each_child_static(&mut |child| {
                    if let (Some(cp), Some(ce)) =
                        (child.pos().source_offset(), child.end().source_offset())
                    {
                        if cp < ce {
                            min_pos = Some(min_pos.map_or(cp, |m| m.min(cp)));
                            max_end = Some(max_end.map_or(ce, |m| m.max(ce)));
                        }
                    }
                    false
                });
                if let (Some(mp), Some(me)) = (min_pos, max_end) {
                    if mp < me {
                        node.set_loc(TextRange::new(mp, me));
                    }
                }
            }
            // A function/method declaration's own name belongs to the enclosing scope's await/yield context,
            // NOT the function's own body context (e.g. `async function await() {}` is valid in non-async scope).
            if is_fn_boundary {
                if let Some(name_node) = node.name() {
                    let mut nf = name_node.flags();
                    if !prev.await_ctx {
                        nf.remove(NodeFlags::AwaitContext);
                    }
                    if !prev.yield_ctx {
                        nf.remove(NodeFlags::YieldContext);
                    }
                    name_node.set_flags(nf);
                }
            }
            state_visit.set(prev);
            Some(node)
        },
    );

    let state_tok = state.clone();
    let visit_token = Rc::new(
        move |_tok: Option<P<Node>>, _v: &mut NodeVisitor| -> Option<P<Node>> {
            let tok = _tok?;
            let ctx = state_tok.get();
            fix_node_loc(tok, ctx.parent_loc);
            apply_flags(tok, ctx);
            Some(tok)
        },
    );

    let state_nodes = state.clone();
    let visit_nodes = Rc::new(
        move |list: Option<P<NodeList>>, v: &mut NodeVisitor| -> Option<P<NodeList>> {
            let list = list?;
            let ctx = state_nodes.get();
            for &child in list.nodes() {
                let _ = v.visit_node(Some(child));
            }
            let new_loc = if !list.nodes().is_empty() {
                let mut start = u32::MAX;
                let mut end = 0u32;
                for &c in list.nodes() {
                    let cp = pos_or(c.pos(), 0);
                    let ce = pos_or(c.end(), cp).max(cp);
                    start = start.min(cp);
                    end = end.max(ce);
                }
                TextRange::new(start, end.max(start))
            } else if !list.loc().pos().is_synthetic() && !list.loc().end().is_synthetic() {
                list.loc()
            } else {
                let p = pos_or(ctx.parent_loc.pos(), 0);
                TextRange::new(p, p)
            };
            list.loc.set(new_loc);
            Some(list)
        },
    );

    let state_mods = state.clone();
    let visit_modifiers = Rc::new(
        move |mods: Option<P<ModifierList>>, v: &mut NodeVisitor| -> Option<P<ModifierList>> {
            let mods = mods?;
            let ctx = state_mods.get();
            for &m in mods.nodes() {
                let _ = v.visit_node(Some(m));
            }
            let new_loc = if !mods.nodes().is_empty() {
                let mut start = u32::MAX;
                let mut end = 0u32;
                for &m in mods.nodes() {
                    let mp = pos_or(m.pos(), 0);
                    let me = pos_or(m.end(), mp).max(mp);
                    start = start.min(mp);
                    end = end.max(me);
                }
                TextRange::new(start, end.max(start))
            } else {
                let p = pos_or(ctx.parent_loc.pos(), 0);
                TextRange::new(p, p)
            };
            mods.list.loc.set(new_loc);
            Some(mods)
        },
    );

    let mut visitor = ast::new_node_visitor(
        Some(visit),
        None,
        NodeVisitorHooks {
            visit_token: Some(visit_token),
            visit_nodes: Some(visit_nodes),
            visit_modifiers: Some(visit_modifiers),
            ..Default::default()
        },
    );
    let _ = visitor.visit_node(Some(sf_node));
}

fn collect_external_module_references(file: P<SourceFile>) {
    let mut imports = Vec::new();
    let mut module_augmentations = Vec::new();
    let mut ambient_module_names = Vec::new();
    for &node in file.statements().nodes() {
        collect_module_refs_stmt(
            file,
            &mut imports,
            &mut module_augmentations,
            &mut ambient_module_names,
            node,
            false,
        );
    }
    if file
        .as_node()
        .flags()
        .intersects(NodeFlags::PossiblyContainsDynamicImport)
        || ast::is_in_js_file(Some(file.as_node()))
    {
        ast::for_each_dynamic_import_or_require_call(
            file,
            true,
            true,
            |_node: P<Node>, module_specifier: P<Node>| {
                imports.push(module_specifier);
                false
            },
        );
    }
    file.imports.set(alloc_vec(imports));
    file.module_augmentations
        .set(alloc_vec(module_augmentations));
    file.ambient_module_names
        .set(alloc_vec(ambient_module_names));
}

fn collect_module_refs_stmt(
    file: P<SourceFile>,
    imports: &mut Vec<P<Node>>,
    module_augmentations: &mut Vec<P<Node>>,
    ambient_module_names: &mut Vec<&'static str>,
    node: P<Node>,
    in_ambient_module: bool,
) {
    if ast::is_any_import_or_re_export(node) {
        if let Some(module_name_expr) =
            ast::get_external_module_name(node).filter(|e| ast::is_string_literal(*e))
        {
            let module_name = module_name_expr.text();
            if !module_name.is_empty()
                && (!in_ambient_module || !tspath::is_external_module_name_relative(module_name))
            {
                imports.push(module_name_expr);
            }
        }
        return;
    }
    if ast::is_module_declaration(node)
        && ast::is_ambient_module(node)
        && (in_ambient_module
            || ast::has_syntactic_modifier(node, ModifierFlags::Ambient)
            || file.is_declaration_file())
    {
        let name_node = node.as_module_declaration().name();
        let name_text = name_node.text();
        if ast::is_external_module(file)
            || (in_ambient_module && !tspath::is_external_module_name_relative(name_text))
        {
            module_augmentations.push(name_node);
        } else if !in_ambient_module {
            ambient_module_names.push(name_text);
            if let Some(body) = node.body() {
                for &statement in body.statements() {
                    collect_module_refs_stmt(
                        file,
                        imports,
                        module_augmentations,
                        ambient_module_names,
                        statement,
                        true,
                    );
                }
            }
        }
    }
}

/// Resolved target returned by [`TsrsDepProvider::resolve_module`] from Flow's module graph.
#[derive(Clone)]
pub struct ResolvedDepTarget {
    pub file_key: FileKey,
    pub file_name: String,
    pub has_typed_sig: bool,
}

/// On-demand provider bridging Flow's `Transaction` (resolved requires + `PackedTypeSig::Module`)
/// directly into `tsrs_checker::Program` without eager transitive graph walks.
pub trait TsrsDepProvider: Send + Sync + 'static {
    fn resolve_module(&self, from_file: &FileKey, specifier: &str) -> Option<ResolvedDepTarget>;

    fn load_module_sig(&self, file_key: &FileKey) -> Option<Arc<packed_type_sig::Module<Loc>>>;

    /// Load an untyped JS/MJS/CJS dependency's source text and Flow AST on demand when Flow's
    /// transaction has no `PackedTypeSig` for it (e.g. `.mjs` modules under `all=false`).
    fn load_untyped_js(
        &self,
        _file_key: &FileKey,
    ) -> Option<(String, flow_parser::ast::Program<Loc, Loc>)> {
        None
    }
}

struct LazyDepCache {
    file_keys_by_path: FxHashMap<String, FileKey>,
    resolved_modules: FxHashMap<(Path, String), Option<P<ResolvedModule>>>,
    dep_files: FxHashMap<String, Option<P<SourceFile>>>,
    accessed_augmented_files: FxHashSet<String>,
    loaded_dep_count: usize,
    active_target: Option<(String, P<SourceFile>)>,
    active_target_referenced: bool,
    /// Normalized paths of modules directly augmented by `active_target`'s own `declare module`
    /// blocks. Only those specific targets bypass `BuiltinsCache::augmented_files` so
    /// `tsrs_checker` merges the target's blocks once without stripping unrelated augmentations
    /// (such as `"react"` when a `.tsx` file contains `declare global` or augments another module).
    target_augmented_paths: FxHashSet<String>,
    augmenting_dep_keys: FxHashMap<String, FileKey>,
    augmenting_deps: Vec<(FileKey, String)>,
}

struct LazyDepState {
    provider: Arc<dyn TsrsDepProvider>,
    cache: Mutex<LazyDepCache>,
}

impl LazyDepState {
    fn lock_cache(&self) -> MutexGuard<'_, LazyDepCache> {
        self.cache.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Program implementation connecting `tsrs_checker` to Flow's already-parsed target AST,
/// Flow's `PackedTypeSig`-derived dependency declarations, Flow's `Builtins` declarations,
/// and Flow's already-resolved module graph.
pub struct FlowTsrsProgram {
    options: P<CompilerOptions>,
    source_files: &'static [P<SourceFile>],
    files_by_path: FxHashMap<String, P<SourceFile>>,
    resolved_modules: FxHashMap<Path, ModeAwareCache<P<ResolvedModule>>>,
    packages_map: FxHashMap<String, bool>,
    default_lib_paths: FxHashSet<Path>,
    current_directory: String,
    symlinks: P<KnownSymlinks>,
    use_case_sensitive_file_names: bool,
    lazy: Option<LazyDepState>,
    builtins: Option<Arc<crate::BuiltinsCache>>,
    dep_cache: Option<Arc<crate::SharedDepSigCache>>,
}

impl FlowTsrsProgram {
    pub fn new(
        options: P<CompilerOptions>,
        source_files: Vec<P<SourceFile>>,
        resolved_modules: FxHashMap<Path, ModeAwareCache<P<ResolvedModule>>>,
        default_lib_paths: FxHashSet<Path>,
        current_directory: String,
    ) -> Self {
        Self::new_inner(
            options,
            source_files,
            resolved_modules,
            default_lib_paths,
            current_directory,
            None,
            None,
            None,
        )
    }

    pub fn new_lazy(
        options: P<CompilerOptions>,
        source_files: Vec<P<SourceFile>>,
        default_lib_paths: FxHashSet<Path>,
        current_directory: String,
        provider: Arc<dyn TsrsDepProvider>,
        builtins: Option<Arc<crate::BuiltinsCache>>,
        dep_cache: Option<Arc<crate::SharedDepSigCache>>,
    ) -> Self {
        let lazy = LazyDepState {
            provider,
            cache: Mutex::new(LazyDepCache {
                file_keys_by_path: FxHashMap::default(),
                resolved_modules: FxHashMap::default(),
                dep_files: FxHashMap::default(),
                accessed_augmented_files: FxHashSet::default(),
                loaded_dep_count: 0,
                active_target: None,
                active_target_referenced: false,
                target_augmented_paths: FxHashSet::default(),
                augmenting_dep_keys: FxHashMap::default(),
                augmenting_deps: Vec::new(),
            }),
        };
        Self::new_inner(
            options,
            source_files,
            FxHashMap::default(),
            default_lib_paths,
            current_directory,
            Some(lazy),
            builtins,
            dep_cache,
        )
    }

    fn new_inner(
        options: P<CompilerOptions>,
        source_files: Vec<P<SourceFile>>,
        resolved_modules: FxHashMap<Path, ModeAwareCache<P<ResolvedModule>>>,
        default_lib_paths: FxHashSet<Path>,
        current_directory: String,
        lazy: Option<LazyDepState>,
        builtins: Option<Arc<crate::BuiltinsCache>>,
        dep_cache: Option<Arc<crate::SharedDepSigCache>>,
    ) -> Self {
        let mut files_by_path = FxHashMap::default();
        for &sf in &source_files {
            files_by_path.insert(sf.file_name().to_string(), sf);
            files_by_path.insert(sf.path().as_str().to_string(), sf);
        }
        let source_files = alloc_vec(source_files);
        let mut ks = KnownSymlinks::default();
        ks.cwd = current_directory.clone();
        ks.use_case_sensitive_file_names = true;
        let symlinks = P::new(ks);
        Self {
            options,
            source_files,
            files_by_path,
            resolved_modules,
            packages_map: FxHashMap::default(),
            default_lib_paths,
            current_directory,
            symlinks,
            use_case_sensitive_file_names: true,
            lazy,
            builtins,
            dep_cache,
        }
    }

    pub(crate) fn set_active_target(
        &self,
        normalized_path: &str,
        file_key: FileKey,
        target_sf: P<SourceFile>,
    ) {
        if let Some(lazy) = &self.lazy {
            let mut target_augmented_paths = FxHashSet::default();
            let mut worklist: Vec<(FileKey, String)> = Vec::new();
            for &aug_name in target_sf.module_augmentations() {
                if aug_name.kind() == tsrs_ast::Kind::StringLiteral {
                    let spec = aug_name.as_string_literal().text();
                    if let Some(resolved) = lazy.provider.resolve_module(&file_key, spec) {
                        let norm = normalize_tsrs_file_name(&resolved.file_name);
                        if target_augmented_paths.insert(norm.clone()) {
                            worklist.push((resolved.file_key, norm));
                        }
                    }
                }
            }
            // Also bypass `builtins.augmented_files` for any module transitively re-exported by
            // an augmented target so checking the augmenting file itself does not double-merge
            // its own `declare module` declarations onto the pre-merged origin copy.
            while let Some((cur_fk, _)) = worklist.pop() {
                let Some(sig) = lazy.provider.load_module_sig(&cur_fk) else {
                    continue;
                };
                for spec in flow_type_sig::type_sig_utils::reexport_module_refs(&sig) {
                    if let Some(resolved) = lazy.provider.resolve_module(&cur_fk, spec.as_str()) {
                        let norm = normalize_tsrs_file_name(&resolved.file_name);
                        if target_augmented_paths.insert(norm.clone()) {
                            worklist.push((resolved.file_key, norm));
                        }
                    }
                }
            }
            let mut guard = lazy.lock_cache();
            guard
                .file_keys_by_path
                .insert(normalized_path.to_string(), file_key);
            guard.active_target = Some((normalized_path.to_string(), target_sf));
            guard.active_target_referenced = false;
            guard.target_augmented_paths = target_augmented_paths;
            guard.augmenting_deps.clear();
        }
    }

    pub(crate) fn clear_active_target(&self) {
        if let Some(lazy) = &self.lazy {
            let mut guard = lazy.lock_cache();
            guard.active_target = None;
        }
    }

    pub(crate) fn register_file_key(&self, normalized_path: &str, file_key: FileKey) {
        if let Some(lazy) = &self.lazy {
            let mut guard = lazy.lock_cache();
            guard
                .file_keys_by_path
                .entry(normalized_path.to_string())
                .or_insert(file_key);
        }
    }

    pub(crate) fn has_cached_dep(&self, normalized_path: &str) -> bool {
        self.lazy.as_ref().is_some_and(|lazy| {
            let guard = lazy.lock_cache();
            guard.dep_files.contains_key(normalized_path)
                || guard.accessed_augmented_files.contains(normalized_path)
        })
    }

    pub(crate) fn take_active_target_referenced(&self) -> bool {
        self.lazy.as_ref().is_some_and(|lazy| {
            let mut guard = lazy.lock_cache();
            let referenced = guard.active_target_referenced;
            guard.active_target_referenced = false;
            referenced
        })
    }

    pub(crate) fn take_augmenting_deps(&self) -> Vec<(FileKey, String)> {
        self.lazy.as_ref().map_or_else(Vec::new, |lazy| {
            std::mem::take(&mut lazy.lock_cache().augmenting_deps)
        })
    }

    pub(crate) fn cached_dep_count(&self) -> usize {
        self.lazy
            .as_ref()
            .map_or(0, |lazy| lazy.lock_cache().loaded_dep_count)
    }

    pub fn make_resolved_module(
        specifier: &str,
        target_file_name: &str,
        has_typed_sig: bool,
    ) -> P<ResolvedModule> {
        let normalized = normalize_tsrs_file_name(target_file_name);
        let raw_ext = tspath::try_get_extension_from_path(&normalized);
        let ext = if has_typed_sig {
            match raw_ext {
                ".js" | ".jsx" => ".d.ts",
                ".mjs" => ".d.mts",
                ".cjs" => ".d.cts",
                other => other,
            }
        } else {
            raw_ext
        };
        let resolved_using_ts_extension =
            tspath::file_extension_is_one_of(specifier, tspath::SUPPORTED_TS_EXTENSIONS_FLAT);
        P::new(ResolvedModule {
            resolution_diagnostics: &[],
            resolved_file_name: alloc_str(&normalized),
            original_path: "",
            extension: alloc_str(ext),
            resolved_using_ts_extension,
            resolved_using_extra_extensions: false,
            package_id: Default::default(),
            is_external_library_import: normalized.contains("/node_modules/"),
            is_custom_resolution: false,
            alternate_result: "",
            unclaimed_content_mapper_file: "",
        })
    }

    fn lookup_file(&self, file_name: &str) -> Option<P<SourceFile>> {
        if let Some(&sf) = self.files_by_path.get(file_name) {
            return Some(sf);
        }
        let norm = normalize_tsrs_file_name(file_name);
        if let Some(&sf) = self.files_by_path.get(&norm) {
            return Some(sf);
        }
        let lazy = self.lazy.as_ref()?;
        let dep_fk = {
            let mut guard = lazy.lock_cache();
            // Return the active target AST for self-imports or mutual cycles so nominal types
            // (classes, enums, unique symbols) never split across `target_sf` and `dep_sf`.
            if let Some((active_path, active_sf)) = &guard.active_target
                && active_path == &norm
            {
                let sf = *active_sf;
                guard.active_target_referenced = true;
                return Some(sf);
            }
            // Prefer the pre-merged augmented module signature from `Builtins::augmented_modules`
            // (matching Flow's `check_service::typed_augmented_module_opt`), except when checking an
            // augmenting file itself (where `tsrs_checker` merges the target's own blocks directly).
            if !guard.target_augmented_paths.contains(&norm)
                && let Some(builtins) = &self.builtins
                && let Some(&aug_sf) = builtins.augmented_files.get(&norm)
            {
                guard.accessed_augmented_files.insert(norm);
                return Some(aug_sf);
            }
            if let Some(&cached) = guard.dep_files.get(&norm) {
                if let Some(aug_fk) = guard.augmenting_dep_keys.get(&norm).duped() {
                    guard.augmenting_deps.push((aug_fk, norm));
                }
                return cached;
            }
            guard.file_keys_by_path.get(&norm).duped()?
        };
        // Convert outside the lock so nested allocations/lookups never re-enter it.
        let converted = if let Some(cache) = &self.dep_cache {
            cache.get_or_convert(&dep_fk, &norm, lazy.provider.as_ref(), &self.options)
        } else if let Some(sig) = lazy.provider.load_module_sig(&dep_fk) {
            Some(crate::sig_convert::convert_module_sig_to_source_file(
                &sig, &norm, false,
            ))
        } else if let Some((source, ast)) = lazy.provider.load_untyped_js(&dep_fk) {
            Some(crate::ast_convert::convert_flow_program_to_source_file(
                &norm,
                &source,
                &ast,
                &self.options,
            ))
        } else {
            None
        };
        // When `Builtins::augmented_modules` already holds merged module augmentations, don't
        // trigger the isolated 2-pass fallback purely for `module_augmentations` on a dependency
        // (doing so would double-merge that dep's `declare module` block onto `augmented_files`).
        let builtins_has_augmented_modules = self
            .builtins
            .as_ref()
            .is_some_and(|b| !b.augmented_files.is_empty());
        let has_augmentations = converted.is_some_and(|sf| {
            (!builtins_has_augmented_modules && !sf.module_augmentations().is_empty())
                || !sf.pattern_ambient_modules().is_empty()
                || sf.global_exports().is_some()
        });
        let mut guard = lazy.lock_cache();
        if has_augmentations {
            guard
                .augmenting_dep_keys
                .entry(norm.clone())
                .or_insert_with(|| dep_fk.dupe());
            guard.augmenting_deps.push((dep_fk, norm.clone()));
        }
        match guard.dep_files.entry(norm) {
            Entry::Occupied(occ) => *occ.get(),
            Entry::Vacant(vac) => {
                let inserted = *vac.insert(converted);
                if inserted.is_some() {
                    guard.loaded_dep_count += 1;
                }
                inserted
            }
        }
    }

    fn lookup_resolved_module(
        &self,
        source_file: P<SourceFile>,
        module_reference: &str,
        mode: ResolutionMode,
    ) -> Option<P<ResolvedModule>> {
        if let Some(map) = self.resolved_modules.get(source_file.path()) {
            let hit = mode_aware_cache_get(map, module_reference, mode)
                .or_else(|| mode_aware_cache_get(map, module_reference, ModuleKind::NONE))
                .or_else(|| mode_aware_cache_get(map, module_reference, ModuleKind::COMMON_JS))
                .or_else(|| mode_aware_cache_get(map, module_reference, ModuleKind::ESM))
                .copied();
            if hit.is_some() {
                return hit;
            }
        }
        let lazy = self.lazy.as_ref()?;
        let key = (source_file.path().clone(), module_reference.to_string());
        let (from_fk, effective_spec) = {
            let guard = lazy.lock_cache();
            if let Some(&cached) = guard.resolved_modules.get(&key) {
                return cached;
            }
            if let Some(builtins) = &self.builtins
                && let Some((opt_src_fk, raw_spec)) =
                    builtins.builtin_module_refs.get(module_reference)
            {
                let from_fk = opt_src_fk
                    .dupe()
                    .or_else(|| {
                        builtins
                            .augmented_file_keys
                            .get(source_file.path().as_str())
                            .duped()
                    })
                    .or_else(|| {
                        guard
                            .file_keys_by_path
                            .get(source_file.path().as_str())
                            .duped()
                    })?;
                (from_fk, raw_spec.as_str())
            } else {
                let from_fk = self
                    .builtins
                    .as_ref()
                    .and_then(|b| {
                        b.augmented_file_keys
                            .get(source_file.path().as_str())
                            .duped()
                    })
                    .or_else(|| {
                        guard
                            .file_keys_by_path
                            .get(source_file.path().as_str())
                            .duped()
                    })?;
                (from_fk, module_reference)
            }
        };
        let resolved = lazy.provider.resolve_module(&from_fk, effective_spec);
        let (target_key_pair, rm) = match resolved {
            Some(target) => {
                let norm = normalize_tsrs_file_name(&target.file_name);
                let rm = Self::make_resolved_module(
                    effective_spec,
                    &target.file_name,
                    target.has_typed_sig,
                );
                (Some((norm, target.file_key)), Some(rm))
            }
            None => (None, None),
        };
        let mut guard = lazy.lock_cache();
        if let Some((norm, target_fk)) = target_key_pair {
            guard.file_keys_by_path.entry(norm).or_insert(target_fk);
        }
        *guard.resolved_modules.entry(key).or_insert(rm)
    }
}

impl OutputPathsHost for FlowTsrsProgram {
    fn common_source_directory(&self) -> String {
        self.current_directory.clone()
    }

    fn content_mapper_extension_for_file_name(&self, _file_name: &str) -> String {
        String::new()
    }

    fn get_current_directory(&self) -> &str {
        &self.current_directory
    }

    fn use_case_sensitive_file_names(&self) -> bool {
        self.use_case_sensitive_file_names
    }
}

impl ModuleSpecifierGenerationHost for FlowTsrsProgram {
    fn get_symlink_cache(&self) -> P<KnownSymlinks> {
        self.symlinks
    }

    fn get_global_typings_cache_location(&self) -> String {
        String::new()
    }

    fn get_project_reference_from_source(
        &self,
        _path: &Path,
    ) -> Option<P<SourceOutputAndProjectReference>> {
        None
    }

    fn get_redirect_targets(&self, _path: &Path) -> Vec<String> {
        Vec::new()
    }

    fn get_source_of_project_reference_if_output_included(&self, _file: P<SourceFile>) -> String {
        String::new()
    }

    fn file_exists(&self, path: &str) -> bool {
        self.lookup_file(path).is_some()
    }

    fn get_nearest_ancestor_directory_with_package_json(&self, _dirname: &str) -> String {
        String::new()
    }

    fn get_package_json_info(
        &self,
        _pkg_json_path: &str,
    ) -> Option<P<packagejson::InfoCacheEntry>> {
        None
    }

    fn get_default_resolution_mode_for_file(&self, file: P<SourceFile>) -> ResolutionMode {
        let lower = file.file_name().to_ascii_lowercase();
        if lower.ends_with(".mts") || lower.ends_with(".d.mts") || lower.ends_with(".mjs") {
            ModuleKind::ESM
        } else if lower.ends_with(".cts") || lower.ends_with(".d.cts") || lower.ends_with(".cjs") {
            ModuleKind::COMMON_JS
        } else {
            ModuleKind::NONE
        }
    }

    fn get_resolved_module_from_module_specifier(
        &self,
        file: P<SourceFile>,
        module_specifier: P<Node>,
    ) -> Option<P<ResolvedModule>> {
        if !ast::is_string_literal_like(module_specifier) {
            return None;
        }
        let mode = self.get_default_resolution_mode_for_file(file);
        self.lookup_resolved_module(file, module_specifier.text(), mode)
    }

    fn get_mode_for_usage_location(
        &self,
        file: P<SourceFile>,
        _module_specifier: P<Node>,
    ) -> ResolutionMode {
        self.get_default_resolution_mode_for_file(file)
    }
}

impl tsrs_checker::Program for FlowTsrsProgram {
    fn options(&self) -> P<CompilerOptions> {
        self.options
    }

    fn source_files(&self) -> &'static [P<SourceFile>] {
        self.source_files
    }

    fn bind_source_files(&self) {
        for &sf in self.source_files {
            tsrs_binder::bind_source_file(sf);
        }
    }

    fn file_exists(&self, file_name: &str) -> bool {
        self.lookup_file(file_name).is_some()
    }

    fn get_source_file(&self, file_name: &str) -> Option<P<SourceFile>> {
        self.lookup_file(file_name)
    }

    fn get_source_file_for_resolved_module(&self, file_name: &str) -> Option<P<SourceFile>> {
        self.lookup_file(file_name)
    }

    fn get_emit_module_format_of_file(&self, source_file: P<SourceFile>) -> ModuleKind {
        let lower = source_file.file_name().to_ascii_lowercase();
        if lower.ends_with(".mts") || lower.ends_with(".d.mts") || lower.ends_with(".mjs") {
            return ModuleKind::ES_NEXT;
        }
        if lower.ends_with(".cts") || lower.ends_with(".d.cts") || lower.ends_with(".cjs") {
            return ModuleKind::COMMON_JS;
        }
        let kind = self.options.get_emit_module_kind();
        if kind == ModuleKind::NONE {
            ModuleKind::ES_NEXT
        } else {
            kind
        }
    }

    fn get_emit_syntax_for_usage_location(
        &self,
        source_file: P<SourceFile>,
        _usage_location: P<Node>,
    ) -> ResolutionMode {
        ModuleSpecifierGenerationHost::get_default_resolution_mode_for_file(self, source_file)
    }

    fn get_implied_node_format_for_emit(&self, source_file: P<SourceFile>) -> ModuleKind {
        let lower = source_file.file_name().to_ascii_lowercase();
        if lower.ends_with(".mts") || lower.ends_with(".d.mts") || lower.ends_with(".mjs") {
            ModuleKind::ES_NEXT
        } else if lower.ends_with(".cts") || lower.ends_with(".d.cts") || lower.ends_with(".cjs") {
            ModuleKind::COMMON_JS
        } else {
            ModuleKind::NONE
        }
    }

    fn get_resolved_module(
        &self,
        current_source_file: P<SourceFile>,
        module_reference: &str,
        mode: ResolutionMode,
    ) -> Option<P<ResolvedModule>> {
        self.lookup_resolved_module(current_source_file, module_reference, mode)
    }

    fn get_resolved_modules(&self) -> &FxHashMap<Path, ModeAwareCache<P<ResolvedModule>>> {
        &self.resolved_modules
    }

    fn get_packages_map(&self) -> &FxHashMap<String, bool> {
        &self.packages_map
    }

    fn get_source_file_meta_data(&self, path: &Path) -> SourceFileMetaData {
        let lower = path.as_str().to_ascii_lowercase();
        let implied_node_format = if lower.ends_with(".mts") || lower.ends_with(".d.mts") {
            ModuleKind::ESM
        } else if lower.ends_with(".cts") || lower.ends_with(".d.cts") {
            ModuleKind::COMMON_JS
        } else {
            ModuleKind::NONE
        };
        SourceFileMetaData {
            package_json_type: String::new(),
            package_json_directory: String::new(),
            implied_node_format,
        }
    }

    fn get_jsx_runtime_import_specifier(&self, _path: &Path) -> (String, Option<P<Node>>) {
        let import_source = self.options.jsx_import_source.clone();
        if import_source.is_empty() {
            (String::new(), None)
        } else {
            (format!("{import_source}/jsx-runtime"), None)
        }
    }

    fn get_import_helpers_import_specifier(&self, path: &Path) -> Option<P<Node>> {
        if let Some(sf) = self.files_by_path.get(path.as_str()) {
            return Some(sf.as_node());
        }
        if let Some(lazy) = &self.lazy {
            let guard = lazy.lock_cache();
            if let Some((active_path, sf)) = &guard.active_target
                && active_path == path.as_str()
            {
                return Some(sf.as_node());
            }
            if let Some(Some(sf)) = guard.dep_files.get(path.as_str()) {
                return Some(sf.as_node());
            }
        }
        None
    }

    fn source_file_may_be_emitted(
        &self,
        source_file: P<SourceFile>,
        _force_dts_emit: bool,
    ) -> bool {
        !source_file.is_declaration_file()
    }

    fn is_source_file_default_library(&self, path: &Path) -> bool {
        self.default_lib_paths.contains(path)
    }

    fn get_project_reference_from_output_dts(
        &self,
        _path: &Path,
    ) -> Option<P<SourceOutputAndProjectReference>> {
        None
    }

    fn get_project_reference_from_source(
        &self,
        _path: &Path,
    ) -> Option<P<SourceOutputAndProjectReference>> {
        None
    }

    fn get_redirect_for_resolution(&self, _file: P<SourceFile>) -> Option<P<ParsedCommandLine>> {
        None
    }

    fn common_source_directory(&self) -> String {
        self.current_directory.clone()
    }

    fn use_case_sensitive_file_names(&self) -> bool {
        self.use_case_sensitive_file_names
    }

    fn get_current_directory(&self) -> String {
        self.current_directory.clone()
    }

    fn get_default_resolution_mode_for_file(&self, file: P<SourceFile>) -> ResolutionMode {
        ModuleSpecifierGenerationHost::get_default_resolution_mode_for_file(self, file)
    }

    fn get_mode_for_usage_location(
        &self,
        file: P<SourceFile>,
        module_specifier: P<Node>,
    ) -> ResolutionMode {
        ModuleSpecifierGenerationHost::get_mode_for_usage_location(self, file, module_specifier)
    }

    fn as_module_specifier_generation_host(&self) -> &dyn ModuleSpecifierGenerationHost {
        self
    }

    fn source_files_complete(&self) -> bool {
        self.lazy.is_none()
    }
}
