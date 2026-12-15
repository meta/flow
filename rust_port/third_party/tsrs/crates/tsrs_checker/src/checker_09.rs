use crate::*;
use smallvec::SmallVec;
use tsrs_ast::*;
use tsrs_core::*;
use tsrs_diagnostics as diagnostics;
use tsrs_diagnostics::Message;

// Non-function declarations in checker.go:17433-19607 (hand-ported by checker-foundation):
//   type CacheHashKey (checker.go:17701)
//   type keyBuilder (checker.go:17707)
//   type thisAssignmentDeclarationKind (checker.go:18394)
//   const (checker.go:18396): thisAssignmentDeclarationNone, thisAssignmentDeclarationTyped,
//     thisAssignmentDeclarationConstructor, thisAssignmentDeclarationMethod

impl Checker {
    // checker.go:17433
    pub(crate) fn get_constraint_or_unknown_from_type_parameter(&mut self, t: P<Type>) -> P<Type> {
        let result = self.get_constraint_from_type_parameter(t);
        result.unwrap_or(self.unknown_type)
    }

    // checker.go:17438
    pub(crate) fn get_inferred_type_parameter_constraint(
        &mut self,
        t: P<Type>,
        omit_type_references: bool,
    ) -> Option<P<Type>> {
        let mut inferences: Vec<P<Type>> = Vec::new();
        if let Some(symbol) = t.symbol()
            && !symbol.declarations().is_empty()
        {
            let declarations = symbol.declarations();
            for declaration in declarations {
                let declaration_parent = declaration.parent().unwrap();
                if is_infer_type_node(declaration_parent) {
                    // When an 'infer T' declaration is immediately contained in a type reference node
                    // (such as 'Foo<infer T>'), T's constraint is inferred from the constraint of the
                    // corresponding type parameter in 'Foo'. When multiple 'infer T' declarations are
                    // present, we form an intersection of the inferred constraint types.
                    let mut child = declaration_parent;
                    let mut parent = child.parent();
                    while let Some(p) = parent {
                        if !is_parenthesized_type_node(p) {
                            break;
                        }
                        child = p;
                        parent = child.parent();
                    }
                    let parent = parent.unwrap();
                    if is_type_reference_node(parent) && !omit_type_references {
                        let type_parameters =
                            self.get_type_parameters_for_type_reference_or_import(parent);
                        if !type_parameters.is_empty() {
                            let index = parent.type_arguments().iter().position(|&n| n == child);
                            if let Some(index) = index
                                && index < type_parameters.len()
                            {
                                let declared_constraint =
                                    self.get_constraint_of_type_parameter(type_parameters[index]);
                                if let Some(declared_constraint) = declared_constraint {
                                    // Type parameter constraints can reference other type parameters so
                                    // constraints need to be instantiated. If instantiation produces the
                                    // type parameter itself, we discard that inference. For example, in
                                    //   type Foo<T extends string, U extends T> = [T, U];
                                    //   type Bar<T> = T extends Foo<infer X, infer X> ? Foo<X, X> : T;
                                    // the instantiated constraint for U is X, so we discard that inference.
                                    let type_parameters: &'static [P<Type>] =
                                        alloc_vec(type_parameters);
                                    let targets: Vec<Box<dyn Fn(&mut Checker) -> P<Type>>> = (0
                                        ..type_parameters.len())
                                        .map(|index| {
                                            let f: Box<dyn Fn(&mut Checker) -> P<Type>> =
                                                Box::new(move |c: &mut Checker| {
                                                    c.get_effective_type_argument_at_index(
                                                        parent,
                                                        type_parameters,
                                                        index,
                                                    )
                                                });
                                            f
                                        })
                                        .collect();
                                    let mapper = new_deferred_type_mapper(type_parameters, targets);
                                    let constraint =
                                        self.instantiate_type(declared_constraint, Some(mapper));
                                    if constraint != t {
                                        inferences.push(constraint);
                                    }
                                }
                            }
                        }
                    } else if is_parameter_declaration(parent)
                        && parent.as_parameter_declaration().dot_dot_dot_token().is_some()
                        || is_rest_type_node(parent)
                        || is_named_tuple_member(parent)
                            && parent.as_named_tuple_member().dot_dot_dot_token.is_some()
                    {
                        let t = self.create_array_type(self.unknown_type);
                        inferences.push(t);
                    } else if is_template_literal_type_span(parent) {
                        inferences.push(self.string_type);
                    } else if is_type_parameter_declaration(parent)
                        && is_mapped_type_node(parent.parent().unwrap())
                    {
                        inferences.push(self.string_number_symbol_type);
                    } else if is_mapped_type_node(parent)
                        && parent.type_node().is_some()
                        && skip_parentheses(parent.type_node().unwrap()) == declaration_parent
                        && is_conditional_type_node(parent.parent().unwrap())
                        && parent.parent().unwrap().as_conditional_type_node().extends_type
                            == parent
                        && is_mapped_type_node(
                            parent.parent().unwrap().as_conditional_type_node().check_type,
                        )
                        && parent
                            .parent()
                            .unwrap()
                            .as_conditional_type_node()
                            .check_type
                            .type_node()
                            .is_some()
                    {
                        let check_mapped_type =
                            parent.parent().unwrap().as_conditional_type_node().check_type;
                        let node_type =
                            self.get_type_from_type_node(check_mapped_type.type_node().unwrap());
                        let check_mapped_type_parameter =
                            check_mapped_type.as_mapped_type_node().type_parameter;
                        let tp_symbol =
                            self.get_symbol_of_declaration(check_mapped_type_parameter).unwrap();
                        let source = self.get_declared_type_of_type_parameter(tp_symbol);
                        let target = match check_mapped_type_parameter
                            .as_type_parameter_declaration()
                            .constraint
                        {
                            Some(constraint) => self.get_type_from_type_node(constraint),
                            None => self.string_number_symbol_type,
                        };
                        let mapper = new_simple_type_mapper(source, target);
                        let t = self.instantiate_type(node_type, Some(mapper));
                        inferences.push(t);
                    }
                }
            }
        }
        if !inferences.is_empty() {
            return Some(self.get_intersection_type(&inferences));
        }
        None
    }

    // checker.go:17511
    pub(crate) fn get_type_parameters_for_type_reference_or_import(
        &mut self,
        node: P<Node>,
    ) -> Vec<P<Type>> {
        let t = self.get_type_from_type_node(node);
        if !self.is_error_type(t) {
            let symbol = self.get_resolved_symbol_or_nil(node);
            if let Some(symbol) = symbol {
                return self.get_type_parameters_for_type_and_symbol(t, symbol);
            }
        }
        Vec::new()
    }

    // checker.go:17522
    fn get_type_parameters_for_type_and_symbol(
        &mut self,
        t: P<Type>,
        symbol: P<Symbol>,
    ) -> Vec<P<Type>> {
        if !self.is_error_type(t) {
            if symbol.flags().intersects(SymbolFlags::TypeAlias) {
                let type_parameters = self.type_alias_links.get(symbol).type_parameters.get();
                if !type_parameters.is_empty() {
                    return type_parameters.to_vec();
                }
            }
            if t.object_flags().intersects(ObjectFlags::Reference) {
                return t.target().unwrap().as_interface_type().local_type_parameters().to_vec();
            }
        }
        Vec::new()
    }

    // checker.go:17536
    fn get_effective_type_argument_at_index(
        &mut self,
        node: P<Node>,
        type_parameters: &[P<Type>],
        index: usize,
    ) -> P<Type> {
        let type_arguments = node.type_arguments();
        if index < type_arguments.len() {
            return self.get_type_from_type_node(type_arguments[index]);
        }
        self.get_effective_type_arguments(node, type_parameters)[index]
    }

    // checker.go:17544
    pub(crate) fn get_constraint_of_indexed_access(&mut self, t: P<Type>) -> Option<P<Type>> {
        if self.has_non_circular_base_constraint(t) {
            return self.get_constraint_from_indexed_access(t);
        }
        None
    }

    // checker.go:17729
    fn get_constraint_from_indexed_access(&mut self, t: P<Type>) -> Option<P<Type>> {
        let d = t.as_indexed_access_type();
        if d.resolved_constraint.get().is_none() {
            // The constraint is cached because it can be expensive to compute (e.g. when the index type is constrained
            // to a large union) and type relations may request it many times, such as once per constituent of a target
            // union.
            let constraint = self.compute_constraint_from_indexed_access(t);
            d.resolved_constraint.set(Some(constraint.unwrap_or(self.no_constraint_type)));
            self.log_window_constraint(WindowConstraint::IndexedAccess(t));
        }
        let resolved = d.resolved_constraint.get().unwrap();
        if resolved != self.no_constraint_type {
            return Some(resolved);
        }
        None
    }

    // checker.go:17742
    fn compute_constraint_from_indexed_access(&mut self, t: P<Type>) -> Option<P<Type>> {
        let d = t.as_indexed_access_type();
        let object_type = d.object_type.get().unwrap();
        let index_type = d.index_type.get().unwrap();
        let access_flags = d.access_flags.get();
        if self.is_mapped_type_generic_indexed_access(t) {
            // For indexed access types of the form { [P in K]: E }[X], where K is non-generic and X is generic,
            // we substitute an instantiation of E where P is replaced with X.
            return Some(self.substitute_indexed_mapped_type(object_type, index_type));
        }
        let index_constraint = self.get_simplified_type_or_constraint(index_type);
        if let Some(index_constraint) = index_constraint
            && index_constraint != index_type
        {
            let indexed_access = self.get_indexed_access_type_or_undefined(
                object_type,
                index_constraint,
                access_flags,
                None,
                AliasArg::None,
            );
            if indexed_access.is_some() {
                return indexed_access;
            }
        }
        let object_constraint = self.get_simplified_type_or_constraint(object_type);
        if let Some(object_constraint) = object_constraint
            && object_constraint != object_type
        {
            return self.get_indexed_access_type_or_undefined(
                object_constraint,
                index_type,
                access_flags,
                None,
                AliasArg::None,
            );
        }
        None
    }

    // checker.go:17572
    pub(crate) fn get_constraint_of_conditional_type(&mut self, t: P<Type>) -> Option<P<Type>> {
        if self.has_non_circular_base_constraint(t) {
            return Some(self.get_constraint_from_conditional_type(t));
        }
        None
    }

    // checker.go:17579
    pub(crate) fn get_constraint_from_conditional_type(&mut self, t: P<Type>) -> P<Type> {
        let constraint = self.get_constraint_of_distributive_conditional_type(t);
        if let Some(constraint) = constraint {
            return constraint;
        }
        self.get_default_constraint_of_conditional_type(t)
    }

    // checker.go:17587
    pub(crate) fn get_default_constraint_of_conditional_type(&mut self, t: P<Type>) -> P<Type> {
        let d = t.as_conditional_type();
        if d.resolved_default_constraint.get().is_none() {
            // An `any` branch of a conditional type would normally be viral - specifically, without special handling here,
            // a conditional type with a single branch of type `any` would be assignable to anything, since it's constraint would simplify to
            // just `any`. This result is _usually_ unwanted - so instead here we elide an `any` branch from the constraint type,
            // in effect treating `any` like `never` rather than `unknown` in this location.
            let true_constraint = self.get_inferred_true_type_from_conditional_type(t);
            let false_constraint = self.get_false_type_from_conditional_type(t);
            if is_type_any(Some(true_constraint)) {
                d.resolved_default_constraint.set(Some(false_constraint));
            } else if is_type_any(Some(false_constraint)) {
                d.resolved_default_constraint.set(Some(true_constraint));
            } else {
                let u = self.get_union_type(&[true_constraint, false_constraint]);
                d.resolved_default_constraint.set(Some(u));
            }
        }
        d.resolved_default_constraint.get().unwrap()
    }

    // checker.go:17608
    pub(crate) fn get_constraint_of_distributive_conditional_type(
        &mut self,
        t: P<Type>,
    ) -> Option<P<Type>> {
        let d = t.as_conditional_type();
        if d.resolved_constraint_of_distributive.get().is_none() {
            // Check if we have a conditional type of the form 'T extends U ? X : Y', where T is a constrained
            // type parameter. If so, create an instantiation of the conditional type where T is replaced
            // with its constraint. We do this because if the constraint is a union type it will be distributed
            // over the conditional type and possibly reduced. For example, 'T extends undefined ? never : T'
            // removes 'undefined' from T.
            // We skip returning a distributive constraint for a restrictive instantiation of a conditional type
            // as the constraint for all type params (check type included) have been replace with `unknown`, which
            // is going to produce even more false positive/negative results than the distribute constraint already does.
            // Please note: the distributive constraint is a kludge for emulating what a negated type could to do filter
            // a union - once negated types exist and are applied to the conditional false branch, this "constraint"
            // likely doesn't need to exist.
            let root = d.root.get().unwrap();
            if root.is_distributive.get()
                && self
                    .cached_types
                    .get(&CachedTypeKey {
                        kind: CachedTypeKind::RestrictiveInstantiation,
                        type_id: t.id,
                    })
                    .copied()
                    != Some(t)
            {
                let check_type = d.check_type.get().unwrap();
                let mut constraint = Some(self.get_simplified_type(check_type, false /*writing*/));
                if constraint == Some(check_type) {
                    constraint = self.get_constraint_of_type(constraint.unwrap());
                }
                if let Some(constraint) = constraint
                    && constraint != check_type
                {
                    let mapper = prepend_type_mapping(
                        root.check_type.get().unwrap(),
                        constraint,
                        d.mapper.get(),
                    );
                    let instantiated = self.get_conditional_type_instantiation(
                        t, mapper, true, /*forConstraint*/
                        None,
                    );
                    // SAFETY: made here for this one instantiation; kept if the result stored it.
                    unsafe { recycle_mapping(mapper, false) };
                    if !instantiated.flags().intersects(TypeFlags::Never) {
                        d.resolved_constraint_of_distributive.set(Some(instantiated));
                        return Some(instantiated);
                    }
                }
            }
            d.resolved_constraint_of_distributive.set(Some(self.no_constraint_type));
        }
        if d.resolved_constraint_of_distributive.get() != Some(self.no_constraint_type) {
            return d.resolved_constraint_of_distributive.get();
        }
        None
    }

    // checker.go:17643
    pub(crate) fn get_declared_type_of_class_or_interface(&mut self, symbol: P<Symbol>) -> P<Type> {
        let links = self.declared_type_links.get(symbol);
        if links.declared_type.get().is_none() {
            let kind = if symbol.flags().intersects(SymbolFlags::Class) {
                ObjectFlags::Class
            } else {
                ObjectFlags::Interface
            };
            let t = self.new_object_type(kind, Some(symbol));
            links.declared_type.set(Some(t));
            let outer_type_parameters =
                self.get_outer_type_parameters_of_class_or_interface(symbol);
            let outer_type_parameter_count = outer_type_parameters.len();
            let mut type_parameters = self
                .append_local_type_parameters_of_class_or_interface_or_type_alias(
                    &outer_type_parameters,
                    symbol,
                );
            // A class or interface is generic if it has type parameters or a "this" type. We always give classes a "this" type
            // because it is not feasible to analyze all members to determine if the "this" type escapes the class (in particular,
            // property types inferred from initializers and method return types inferred from return statements are very hard
            // to exhaustively analyze). We give interfaces a "this" type if we can't definitely determine that they are free of
            // "this" references.
            if !type_parameters.is_empty()
                || kind == ObjectFlags::Class
                || !self.is_thisless_interface(symbol)
            {
                t.object_flags.set(t.object_flags.get_lazy() | ObjectFlags::Reference);
                let d = t.as_interface_type();
                let this_type = self.new_type_parameter(Some(symbol));
                d.this_type.set(Some(this_type));
                this_type.as_type_parameter().is_this_type.set(true);
                this_type.as_type_parameter().constraint.set(Some(t));
                type_parameters.push(this_type);
                d.all_type_parameters.set(alloc_vec(type_parameters));
                d.outer_type_parameter_count.set(outer_type_parameter_count);
                d.resolved_type_arguments.set(Some(d.type_parameters()));
                d.instantiations.make();
                d.instantiations.add(t);
                d.target.set(Some(t));
            }
        }
        links.declared_type.get().unwrap()
    }

    // Returns true if the interface given by the symbol is free of "this" references.
    //
    // Specifically, the result is true if the interface itself contains no references
    // to "this" in its body, if all base types are interfaces,
    // and if none of the base interfaces have a "this" type.
    // checker.go:17680
    fn is_thisless_interface(&mut self, symbol: P<Symbol>) -> bool {
        let declarations = symbol.declarations();
        for &declaration in declarations {
            if is_interface_declaration(declaration) {
                if declaration.flags().intersects(NodeFlags::ContainsThis) {
                    return false;
                }
                let base_type_nodes = get_extends_heritage_clause_elements(declaration);
                if base_type_nodes.iter().any(|&node| {
                    let name = get_heritage_clause_element_name(node);
                    if is_entity_name(name) || is_entity_name_expression(name) {
                        let base_symbol = self.resolve_entity_name(
                            name,
                            SymbolFlags::Type,
                            true, /*ignoreErrors*/
                            false,
                            None,
                        );
                        match base_symbol {
                            None => return true,
                            Some(base_symbol) => {
                                if !base_symbol.flags().intersects(SymbolFlags::Interface)
                                    || self
                                        .get_declared_type_of_class_or_interface(base_symbol)
                                        .as_interface_type()
                                        .this_type
                                        .get()
                                        .is_some()
                                {
                                    return true;
                                }
                            }
                        }
                    }

                    false
                }) {
                    return false;
                }
            }
        }
        true
    }
}

impl CacheHashKey {
    // checker.go:17703
    pub(crate) fn is_zero(self) -> bool {
        self == CacheHashKey::default()
    }
}

impl KeyBuilder {
    // checker.go:17713
    #[inline]
    pub fn hash(&mut self) -> CacheHashKey {
        if self.overflow_buffer.is_none() {
            return CacheHashKey::hash_128(&self.inline_buffer[..self.inline_length]);
        }
        self.hash_spilled()
    }

    /// `hash` of a key longer than the inline buffer (rare).
    #[cold]
    #[inline(never)]
    fn hash_spilled(&mut self) -> CacheHashKey {
        let overflow = self.overflow_buffer.as_mut().unwrap();
        overflow.extend_from_slice(&self.inline_buffer[..self.inline_length]);
        self.inline_length = 0;
        CacheHashKey::hash_128(overflow)
    }

    // spill moves the buffered bytes onto the end of overflowBuffer, so the key's byte
    // stream stays overflowBuffer followed by inlineBuffer.
    // checker.go:17722
    #[cold]
    #[inline(never)]
    fn spill(&mut self) {
        let n = self.inline_length;
        let inline = self.inline_buffer;
        self.overflow_buffer.get_or_insert_with(Vec::new).extend_from_slice(&inline[..n]);
        self.inline_length = 0;
    }

    // checker.go:17829
    #[inline]
    fn reserve(&mut self, size: usize) {
        if self.overflow_buffer.is_some() || self.inline_length + size > self.inline_buffer.len() {
            self.overflow_buffer.get_or_insert_with(Vec::new).reserve(self.inline_length + size);
        }
    }

    // checker.go:17727
    #[inline]
    pub fn write_byte(&mut self, c: u8) {
        if self.inline_length == self.inline_buffer.len() {
            self.spill();
        }
        self.inline_buffer[self.inline_length] = c;
        self.inline_length += 1;
    }

    // checker.go:17735
    #[inline]
    pub fn write_string(&mut self, s: &str) {
        if self.inline_length + s.len() > self.inline_buffer.len() {
            self.spill();
            if s.len() > self.inline_buffer.len() {
                self.overflow_buffer.get_or_insert_with(Vec::new).extend_from_slice(s.as_bytes());
                return;
            }
        }
        let start = self.inline_length;
        self.inline_buffer[start..start + s.len()].copy_from_slice(s.as_bytes());
        self.inline_length += s.len();
    }

    // checker.go:17746
    #[inline]
    pub fn write_uint32(&mut self, v: u32) {
        if self.inline_length + 4 > self.inline_buffer.len() {
            self.spill();
        }
        let start = self.inline_length;
        self.inline_buffer[start..start + 4].copy_from_slice(&v.to_le_bytes());
        self.inline_length += 4;
    }

    // checker.go:17754
    #[inline]
    fn write_uint64(&mut self, v: u64) {
        if self.inline_length + 8 > self.inline_buffer.len() {
            self.spill();
        }
        let start = self.inline_length;
        self.inline_buffer[start..start + 8].copy_from_slice(&v.to_le_bytes());
        self.inline_length += 8;
    }

    // checker.go:17762
    #[inline]
    fn write_usize(&mut self, value: usize) {
        self.write_uint64(value as u64);
    }

    // checker.go:17766
    #[inline]
    pub(crate) fn write_symbol(&mut self, s: P<Symbol>) {
        self.write_uint64(get_symbol_id(s).0);
    }

    // checker.go:17770
    #[inline]
    pub(crate) fn write_type(&mut self, t: P<Type>) {
        self.write_uint32(t.id.0);
    }

    // checker.go:17774
    #[inline]
    pub fn write_types(&mut self, types: &[P<Type>]) {
        let start = self.inline_length;
        let size = 8 + 4 * types.len();
        if self.overflow_buffer.is_none() && start + size <= self.inline_buffer.len() {
            // The bytes below in one bounds check (the list fits the inline buffer).
            let (length, ids) = self.inline_buffer[start..start + size].split_at_mut(8);
            length.copy_from_slice(&(types.len() as u64).to_le_bytes());
            for (bytes, t) in ids.as_chunks_mut::<4>().0.iter_mut().zip(types) {
                *bytes = t.id.0.to_le_bytes();
            }
            self.inline_length = start + size;
            return;
        }
        self.reserve(size);
        self.write_usize(types.len());
        for &t in types {
            self.write_type(t);
        }
    }

    // checker.go:17781
    #[inline]
    pub(crate) fn write_alias(&mut self, alias: Option<P<TypeAlias>>) {
        self.write_alias_arg(alias.into());
    }

    /// `write_alias` of an `AliasArg` (a pending alias writes the same bytes as the alias it stands for). Most keys
    /// have no alias; that byte is written inline.
    #[inline]
    fn write_alias_arg(&mut self, alias: AliasArg<'_>) {
        match alias {
            AliasArg::None => self.write_byte(0),
            _ => self.write_some_alias_arg(alias),
        }
    }

    #[inline(never)]
    fn write_some_alias_arg(&mut self, alias: AliasArg<'_>) {
        let (symbol, type_arguments) = match alias {
            AliasArg::None => unreachable!("write_alias_arg writes a missing alias"),
            AliasArg::Some(alias) => (alias.symbol.get(), alias.type_arguments.get()),
            AliasArg::Pending(pending) => (pending.symbol, pending.type_arguments.as_slice()),
        };
        self.write_byte(1);
        self.write_symbol(symbol.unwrap());
        self.write_types(type_arguments);
    }

    // checker.go:17791
    fn write_generic_type_references(
        &mut self,
        c: &mut Checker,
        source: P<Type>,
        target: P<Type>,
        ignore_constraints: bool,
    ) -> bool {
        fn write_type_reference(
            b: &mut KeyBuilder,
            c: &mut Checker,
            ref_: P<Type>,
            depth: u32,
            ignore_constraints: bool,
            type_parameters: &mut Vec<P<Type>>,
            constrained: &mut bool,
        ) {
            b.write_type(ref_.target().unwrap());
            for &t in ref_.as_type_reference().resolved_type_arguments.get().unwrap_or(&[]) {
                if t.flags().intersects(TypeFlags::TypeParameter) {
                    if ignore_constraints || c.get_constraint_of_type_parameter(t).is_none() {
                        let index =
                            if let Some(index) = type_parameters.iter().position(|&tp| tp == t) {
                                index
                            } else {
                                let index = type_parameters.len();
                                type_parameters.push(t);
                                index
                            };
                        b.write_byte(b'=');
                        b.write_usize(index);
                        continue;
                    }
                    *constrained = true;
                } else if depth < 4 && is_type_reference_with_generic_arguments(c, t) {
                    b.write_byte(b'<');
                    write_type_reference(
                        b,
                        c,
                        t,
                        depth + 1,
                        ignore_constraints,
                        type_parameters,
                        constrained,
                    );
                    b.write_byte(b'>');
                    continue;
                }
                b.write_byte(b'-');
                b.write_type(t);
            }
        }

        let mut constrained = false;
        let mut type_parameters: Vec<P<Type>> = Vec::with_capacity(8);
        write_type_reference(
            self,
            c,
            source,
            0,
            ignore_constraints,
            &mut type_parameters,
            &mut constrained,
        );
        self.write_byte(b',');
        write_type_reference(
            self,
            c,
            target,
            0,
            ignore_constraints,
            &mut type_parameters,
            &mut constrained,
        );
        constrained
    }

    // checker.go:17826
    #[inline]
    fn write_node_id(&mut self, id: NodeId) {
        self.write_uint64(id.0);
    }

    // checker.go:17830
    #[inline]
    pub(crate) fn write_node(&mut self, node: Option<P<Node>>) {
        if let Some(node) = node {
            self.write_node_id(get_node_id(node));
        }
    }
}

// checker.go:17836
pub fn get_type_list_key(types: &[P<Type>]) -> CacheHashKey {
    let mut b = KeyBuilder::default();
    b.write_types(types);
    b.hash()
}

// checker.go:17842
pub(crate) fn get_alias_key(alias: AliasArg<'_>) -> CacheHashKey {
    let mut b = KeyBuilder::default();
    b.write_alias_arg(alias);
    b.hash()
}

// checker.go:17848
pub(crate) fn get_union_key(
    types: &[P<Type>],
    origin: Option<P<Type>>,
    alias: AliasArg<'_>,
) -> CacheHashKey {
    if origin.is_none()
        && matches!(alias, AliasArg::None)
        && let Some(key) = packed_type_list_key(PACKED_UNION_KEY_TAG, types, false)
    {
        return key;
    }
    let mut b = KeyBuilder::default();
    match origin {
        None => b.write_types(types),
        Some(origin) if origin.flags().intersects(TypeFlags::Union) => {
            b.write_byte(b'|');
            b.write_types(origin.types());
        }
        Some(origin) if origin.flags().intersects(TypeFlags::Intersection) => {
            b.write_byte(b'&');
            b.write_types(origin.types());
        }
        Some(origin) if origin.flags().intersects(TypeFlags::Index) => {
            // origin type id alone is insufficient, as `keyof x` may resolve to multiple WIP values while `x` is still resolving
            b.write_byte(b'#');
            b.write_type(origin);
            b.write_byte(b'|');
            b.write_types(types);
        }
        _ => panic!("Unhandled case in getUnionKey"),
    }
    b.write_alias_arg(alias);
    b.hash()
}

// checker.go:17872
pub(crate) fn get_intersection_key(
    types: &[P<Type>],
    flags: IntersectionFlags,
    alias: AliasArg<'_>,
) -> CacheHashKey {
    // Go's key ignores the alias under NoConstraintReduction.
    let no_constraint_reduction = flags.intersects(IntersectionFlags::NoConstraintReduction);
    if (no_constraint_reduction || matches!(alias, AliasArg::None))
        && let Some(key) =
            packed_type_list_key(PACKED_INTERSECTION_KEY_TAG, types, no_constraint_reduction)
    {
        return key;
    }
    let mut b = KeyBuilder::default();
    b.write_types(types);
    if no_constraint_reduction {
        b.write_byte(b'*');
    } else {
        b.write_alias_arg(alias);
    }
    b.hash()
}

// checker.go:17883
pub(crate) fn get_tuple_key(element_infos: &[TupleElementInfo], readonly: bool) -> CacheHashKey {
    let mut b = KeyBuilder::default();
    for e in element_infos {
        if e.flags.intersects(ElementFlags::Required) {
            b.write_byte(b'#');
        } else if e.flags.intersects(ElementFlags::Optional) {
            b.write_byte(b'?');
        } else if e.flags.intersects(ElementFlags::Rest) {
            b.write_byte(b'.');
        } else {
            b.write_byte(b'*');
        }
        if e.labeled_declaration.is_some() {
            b.write_node(e.labeled_declaration);
        }
    }
    if readonly {
        b.write_byte(b'!');
    }
    b.hash()
}

// checker.go:17906
pub(crate) fn get_type_alias_instantiation_key(
    type_arguments: &[P<Type>],
    alias: Option<P<TypeAlias>>,
) -> CacheHashKey {
    get_type_instantiation_key(type_arguments, alias.into(), false)
}

/// The tags of `packed_type_list_key`'s families (each family keys its own caches).
const PACKED_INSTANTIATION_KEY_TAG: u64 = 0x1a5e;
const PACKED_CONDITIONAL_KEY_TAG: u64 = 0xc0d7;
const PACKED_UNION_KEY_TAG: u64 = 0x0b1a;
const PACKED_INTERSECTION_KEY_TAG: u64 = 0x1a7e;

/// A key for a list of at most three types without an alias, computed without the key builder.
///
/// Go hashes the key bytes with xxh3-128 and only compares keys for equality, in caches private to one key family.
/// This encoding is injective: the high word holds the family tag, `flag`, the length and the third type id; the low
/// word is a bijective mix of the first two ids xored with a function of the high word. So two packed keys are equal
/// exactly when their inputs are, and a packed key equals an xxh3 key of a longer or aliased list with the same
/// 2^-128 odds as two xxh3 keys equal each other. The mix spreads every input bit over the low word, which
/// `PackedMap` uses as the hash.
#[inline]
fn packed_type_list_key(tag: u64, types: &[P<Type>], flag: bool) -> Option<CacheHashKey> {
    if types.len() > 3 {
        return None;
    }
    let id = |i: usize| types.get(i).map_or(0, |t| u64::from(t.id.0));
    let hi = (tag << 48) | (u64::from(flag) << 34) | ((types.len() as u64) << 32) | id(2);
    let y = ((id(0) | (id(1) << 32)) ^ hi.wrapping_mul(0x9e37_79b9_7f4a_7c15))
        .wrapping_mul(0xbf58_476d_1ce4_e5b9);
    Some(CacheHashKey { hi, lo: y ^ (y >> 32) })
}

// checker.go:17910
#[inline]
pub(crate) fn get_type_instantiation_key(
    type_arguments: &[P<Type>],
    alias: AliasArg<'_>,
    single_signature: bool,
) -> CacheHashKey {
    if matches!(alias, AliasArg::None)
        && let Some(key) =
            packed_type_list_key(PACKED_INSTANTIATION_KEY_TAG, type_arguments, single_signature)
    {
        return key;
    }
    get_type_instantiation_key_hashed(type_arguments, alias, single_signature)
}

#[inline(never)]
fn get_type_instantiation_key_hashed(
    type_arguments: &[P<Type>],
    alias: AliasArg<'_>,
    single_signature: bool,
) -> CacheHashKey {
    let mut b = KeyBuilder::default();
    b.write_types(type_arguments);
    b.write_alias_arg(alias);
    if single_signature {
        b.write_byte(b'!');
    }
    b.hash()
}

// checker.go:17920
pub(crate) fn get_indexed_access_key(
    object_type: P<Type>,
    index_type: P<Type>,
    access_flags: AccessFlags,
    alias: AliasArg<'_>,
) -> CacheHashKey {
    let mut b = KeyBuilder::default();
    b.write_type(object_type);
    b.write_type(index_type);
    b.write_uint32(access_flags.bits());
    b.write_alias_arg(alias);
    b.hash()
}

// checker.go:17929
pub(crate) fn get_template_type_key(texts: &[&str], types: &[P<Type>]) -> CacheHashKey {
    let mut b = KeyBuilder::default();
    b.write_types(types);
    b.write_byte(b'|');
    for s in texts {
        b.write_usize(s.len());
    }
    b.write_byte(b'|');
    for s in texts {
        b.write_string(s);
    }
    b.hash()
}

// checker.go:17943
#[inline]
pub(crate) fn get_conditional_type_key(
    type_arguments: &[P<Type>],
    alias: Option<P<TypeAlias>>,
    for_constraint: bool,
) -> CacheHashKey {
    if alias.is_none()
        && let Some(key) =
            packed_type_list_key(PACKED_CONDITIONAL_KEY_TAG, type_arguments, for_constraint)
    {
        return key;
    }
    get_conditional_type_key_hashed(type_arguments, alias, for_constraint)
}

#[inline(never)]
fn get_conditional_type_key_hashed(
    type_arguments: &[P<Type>],
    alias: Option<P<TypeAlias>>,
    for_constraint: bool,
) -> CacheHashKey {
    let mut b = KeyBuilder::default();
    b.write_types(type_arguments);
    b.write_alias(alias);
    if for_constraint {
        b.write_byte(b'!');
    }
    b.hash()
}

// checker.go:17953
pub(crate) fn get_relation_key(
    c: &mut Checker,
    source: P<Type>,
    target: P<Type>,
    intersection_state: IntersectionState,
    is_identity: bool,
    ignore_constraints: bool,
) -> (RelationKey, bool) {
    let (mut source, mut target) = (source, target);
    if is_identity && source.id > target.id {
        std::mem::swap(&mut source, &mut target);
    }
    // Only type references can have generic arguments: the rest (most calls) need no registers for the key builder.
    if (!is_non_deferred_type_reference(source) || !is_non_deferred_type_reference(target))
        && let Some(key) = RelationKey::pair(source.id, target.id, intersection_state)
    {
        return (key, false);
    }
    get_relation_key_worker(c, source, target, intersection_state, ignore_constraints)
}

#[inline(never)]
fn get_relation_key_worker(
    c: &mut Checker,
    source: P<Type>,
    target: P<Type>,
    intersection_state: IntersectionState,
    ignore_constraints: bool,
) -> (RelationKey, bool) {
    let mut b = KeyBuilder::default();

    let constrained = if is_type_reference_with_generic_arguments(c, source)
        && is_type_reference_with_generic_arguments(c, target)
    {
        b.write_byte(b'g');
        b.write_generic_type_references(c, source, target, ignore_constraints)
    } else {
        // The simple key `'s', source id, target id, intersection state`, packed when it fits (`RelationKey`).
        if let Some(key) = RelationKey::pair(source.id, target.id, intersection_state) {
            return (key, false);
        }
        b.write_byte(b's');
        b.write_type(source);
        b.write_type(target);
        false
    };
    b.write_uint32(intersection_state.bits());
    (RelationKey::Hashed(b.hash()), constrained)
}

// checker.go:17980
fn is_type_reference_with_generic_arguments(c: &mut Checker, t: P<Type>) -> bool {
    is_non_deferred_type_reference(t)
        && c.get_type_arguments(t).iter().any(|&t| {
            t.flags().intersects(TypeFlags::TypeParameter)
                || is_type_reference_with_generic_arguments(c, t)
        })
}

// checker.go:17986
pub fn is_non_deferred_type_reference(t: P<Type>) -> bool {
    t.object_flags().intersects(ObjectFlags::Reference)
        && t.as_type_reference().node.get().is_none()
}

impl Checker {
    // checker.go:18007
    pub(crate) fn is_null_or_undefined(&mut self, node: P<Node>) -> bool {
        let expr = skip_parentheses(node);
        match expr.kind() {
            Kind::NullKeyword => return true,
            Kind::Identifier => return self.get_resolved_symbol(expr) == self.undefined_symbol,
            _ => {}
        }
        false
    }

    // checker.go:18018
    pub(crate) fn check_right_hand_side_of_for_of(&mut self, statement: P<Node>) -> P<Type> {
        let use_ = if statement.as_for_in_or_of_statement().await_modifier.is_some() {
            IterationUse::ForAwaitOf
        } else {
            IterationUse::ForOf
        };
        let expression = statement.expression().unwrap();
        let t = self.check_non_null_expression(expression);
        self.check_iterated_type_or_element_type(use_, t, self.undefined_type, Some(expression))
    }

    // Return the inferred type for a binding element
    // checker.go:18024
    pub(crate) fn get_type_for_binding_element(&mut self, declaration: P<Node>) -> Option<P<Type>> {
        let check_mode = if has_dot_dot_dot_token(declaration) {
            CheckMode::RestBindingElement
        } else {
            CheckMode::Normal
        };
        let parent_type = self.get_type_for_binding_element_parent(
            declaration.parent().unwrap().parent().unwrap(),
            check_mode,
        );
        if let Some(parent_type) = parent_type {
            return Some(self.get_binding_element_type_from_parent_type(
                declaration,
                parent_type,
                false, /*noTupleBoundsCheck*/
            ));
        }
        None
    }

    // Return the type of a binding element parent. We check SymbolLinks first to see if a type has been
    // assigned by contextual typing.
    // checker.go:18035
    pub(crate) fn get_type_for_binding_element_parent(
        &mut self,
        node: P<Node>,
        check_mode: CheckMode,
    ) -> Option<P<Type>> {
        if check_mode == CheckMode::Normal {
            // We can use a cached resolved type if no optionality was included in that type.
            if let Some(symbol) = self.get_symbol_of_declaration(node)
                && let Some(resolved_type) = self.value_symbol_links.get(symbol).resolved_type.get()
                && !(self.strict_null_checks && is_optional_declaration(node))
            {
                return Some(resolved_type);
            }
        }
        self.get_type_for_variable_like_declaration(
            node, false, /*includeOptionality*/
            check_mode,
        )
    }

    // checker.go:18047
    pub(crate) fn get_binding_element_type_from_parent_type(
        &mut self,
        declaration: P<Node>,
        parent_type: P<Type>,
        no_tuple_bounds_check: bool,
    ) -> P<Type> {
        let mut parent_type = parent_type;
        // If an any type was inferred for parent, infer that for the binding element
        if is_type_any(Some(parent_type)) {
            return parent_type;
        }
        let pattern = declaration.parent().unwrap();
        // Relax null check on ambient destructuring parameters, since the parameters have no implementation and are just documentation
        if self.strict_null_checks
            && declaration.flags().intersects(NodeFlags::Ambient)
            && is_part_of_parameter_declaration(declaration)
        {
            parent_type = self.get_non_nullable_type(parent_type);
        } else if self.strict_null_checks && pattern.parent().unwrap().initializer().is_some() && {
            let init_type =
                self.get_type_of_initializer(pattern.parent().unwrap().initializer().unwrap());
            !self.has_type_facts(init_type, TypeFacts::EQUndefined)
        } {
            parent_type = self.get_type_with_facts(parent_type, TypeFacts::NEUndefined);
        }
        let access_flags = AccessFlags::ExpressionPosition
            | if no_tuple_bounds_check || Self::has_default_value(declaration) {
                AccessFlags::AllowMissing
            } else {
                AccessFlags::None
            };
        let t: P<Type>;
        match pattern.kind() {
            Kind::ObjectBindingPattern => {
                if has_dot_dot_dot_token(declaration) {
                    parent_type = self.get_reduced_type(parent_type);
                    if parent_type.flags().intersects(TypeFlags::Unknown)
                        || !self.is_valid_spread_type(parent_type)
                    {
                        self.error(
                            Some(declaration),
                            &diagnostics::REST_TYPES_MAY_ONLY_BE_CREATED_FROM_OBJECT_TYPES,
                            &[],
                        );
                        return self.error_type;
                    }
                    let elements = pattern.elements();
                    let mut literal_members: Vec<P<Node>> = Vec::with_capacity(elements.len());
                    literal_members.extend(elements.iter().filter_map(|&element| {
                        if has_dot_dot_dot_token(element) {
                            None
                        } else {
                            let name = element.property_name_or_name().unwrap();
                            Some(name)
                        }
                    }));
                    t = self.get_rest_type(parent_type, &literal_members, declaration.symbol());
                } else {
                    // Use explicitly specified property name ({ p: xxx } form), or otherwise the implied name ({ p } form)
                    let name = declaration.property_name_or_name().unwrap();
                    let index_type = self.get_literal_type_from_property_name(name);
                    let declared_type = self.get_indexed_access_type_ex(
                        parent_type,
                        index_type,
                        access_flags,
                        Some(name),
                        AliasArg::None,
                    );
                    t = self.get_flow_type_of_destructuring(declaration, declared_type);
                }
            }
            Kind::ArrayBindingPattern => {
                // This elementType will be used if the specific property corresponding to this index is not
                // present (aka the tuple element property). This call also checks that the parentType is in
                // fact an iterable or array (depending on target language).
                let element_type = self.check_iterated_type_or_element_type(
                    IterationUse::Destructuring
                        | if has_dot_dot_dot_token(declaration) {
                            IterationUse::empty()
                        } else {
                            IterationUse::PossiblyOutOfBounds
                        },
                    parent_type,
                    self.undefined_type,
                    Some(pattern),
                );
                let index = pattern
                    .elements()
                    .iter()
                    .position(|&e| e == declaration)
                    .expect("binding element belongs to its pattern");
                if has_dot_dot_dot_token(declaration) {
                    // If the parent is a tuple type, the rest element has a tuple type of the
                    // remaining tuple element types. Otherwise, the rest element has an array type with same
                    // element type as the parent type.
                    let base_constraint = self
                        .map_type(parent_type, |c, t| {
                            if t.flags().intersects(TypeFlags::InstantiableNonPrimitive) {
                                return Some(c.get_base_constraint_or_type(t));
                            }
                            Some(t)
                        })
                        .unwrap();
                    if every_type(self, base_constraint, |_, t| is_tuple_type(t)) {
                        t = self
                            .map_type(base_constraint, |c, t| Some(c.slice_tuple_type(t, index, 0)))
                            .unwrap();
                    } else {
                        t = self.create_array_type(element_type);
                    }
                } else if self.is_array_like_type(parent_type) {
                    let index_type = self.get_number_literal_type(Number(index as f64));
                    let declared_type = self
                        .get_indexed_access_type_or_undefined(
                            parent_type,
                            index_type,
                            access_flags,
                            declaration.name(),
                            AliasArg::None,
                        )
                        .unwrap_or(self.error_type);
                    t = self.get_flow_type_of_destructuring(declaration, declared_type);
                } else {
                    t = element_type;
                }
            }
            _ => panic!("Unhandled case in getBindingElementTypeFromParentType"),
        }
        if declaration.initializer().is_none() {
            return t;
        }
        if walk_up_binding_elements_and_patterns(declaration).type_node().is_some() {
            // In strict null checking mode, if a default value of a non-undefined type is specified, remove
            // undefined from the final type.
            if self.strict_null_checks && {
                let init_type =
                    self.check_declaration_initializer(declaration, CheckMode::Normal, None);
                !self.has_type_facts(init_type, TypeFacts::IsUndefined)
            } {
                return self.get_non_undefined_type(t);
            }
            return t;
        }
        let non_undefined = self.get_non_undefined_type(t);
        let init_type = self.check_declaration_initializer(declaration, CheckMode::Normal, None);
        let u = self.get_union_type_ex(
            &[non_undefined, init_type],
            UnionReduction::Subtype,
            AliasArg::None,
            None,
        );
        self.widen_type_inferred_from_initializer(declaration, u)
    }

    // checker.go:18132
    pub(crate) fn get_rest_type(
        &mut self,
        source: P<Type>,
        properties: &[P<Node>],
        symbol: Option<P<Symbol>>,
    ) -> P<Type> {
        let source = self.filter_type(source, |_, t| !t.flags().intersects(TypeFlags::Nullable));
        if source.flags().intersects(TypeFlags::Never) {
            return self.empty_object_type;
        }
        if source.flags().intersects(TypeFlags::Union) {
            return self
                .map_type(source, |c, t| Some(c.get_rest_type(t, properties, symbol)))
                .unwrap();
        }
        let key_types: Vec<P<Type>> =
            properties.iter().map(|&p| self.get_literal_type_from_property_name(p)).collect();
        let mut omit_key_type = self.get_union_type(&key_types);
        let mut spreadable_properties: Vec<P<Symbol>> = Vec::new();
        let mut unspreadable_to_rest_keys: Vec<P<Type>> = Vec::new();
        for prop in self.get_properties_of_type(source).iter().copied() {
            let literal_type_from_property = self.get_literal_type_from_property(
                prop,
                TypeFlags::StringOrNumberLiteralOrUnique,
                false,
            );
            if !self.is_type_assignable_to(literal_type_from_property, omit_key_type)
                && !get_declaration_modifier_flags_from_symbol(prop)
                    .intersects(ModifierFlags::Private | ModifierFlags::Protected)
                && Self::is_spreadable_property(prop)
            {
                spreadable_properties.push(prop);
            } else {
                unspreadable_to_rest_keys.push(literal_type_from_property);
            }
        }
        if self.is_generic_object_type(source) || self.is_generic_index_type(omit_key_type) {
            if !unspreadable_to_rest_keys.is_empty() {
                // If the type we're spreading from has properties that cannot
                // be spread into the rest type (e.g. getters, methods), ensure
                // they are explicitly omitted, as they would in the non-generic case.
                let mut types = vec![omit_key_type];
                types.extend(unspreadable_to_rest_keys);
                omit_key_type = self.get_union_type(&types);
            }
            if omit_key_type.flags().intersects(TypeFlags::Never) {
                return source;
            }
            let omit_type_alias = self.get_global_omit_symbol();
            let Some(omit_type_alias) = omit_type_alias else {
                return self.error_type;
            };
            return self.get_type_alias_instantiation(
                omit_type_alias,
                &[source, omit_key_type],
                None,
            );
        }
        let members = SymbolTable::new();
        for prop in spreadable_properties {
            let s = self.get_spread_symbol(prop, false /*readonly*/);
            members.set(prop.name(), s);
        }
        let index_infos = self.get_index_infos_of_type(source);
        let result = self.new_anonymous_type(symbol, Some(members), &[], &[], index_infos);
        result.object_flags.set(result.object_flags.get_lazy() | ObjectFlags::ObjectRestType);
        result
    }

    // Determine the control flow type associated with a destructuring declaration or assignment. The following
    // forms of destructuring are possible:
    //
    //	let { x } = obj;  // BindingElement
    //	let [ x ] = obj;  // BindingElement
    //	{ x } = obj;      // ShorthandPropertyAssignment
    //	{ x: v } = obj;   // PropertyAssignment
    //	[ x ] = obj;      // Expression
    //
    // We construct a synthetic element access expression corresponding to 'obj.x' such that the control
    // flow analyzer doesn't have to handle all the different syntactic forms.
    // checker.go:18189
    pub(crate) fn get_flow_type_of_destructuring(
        &mut self,
        node: P<Node>,
        declared_type: P<Type>,
    ) -> P<Type> {
        let reference = self.get_synthetic_element_access(node);
        if let Some(reference) = reference {
            return self.get_flow_type_of_reference(reference, declared_type);
        }
        declared_type
    }

    // checker.go:18197
    fn get_synthetic_element_access(&mut self, node: P<Node>) -> Option<P<Node>> {
        let parent_access = self.get_parent_element_access(node);
        if let Some(parent_access) = parent_access
            && get_flow_node_of_node(parent_access).is_some()
        {
            let (prop_name, ok) = self.get_destructuring_property_name(node);
            if ok {
                let literal =
                    self.factory.new_string_literal(alloc_str(&prop_name), TokenFlags::None);
                literal.set_loc(node.loc());
                let mut lhs_expr = parent_access;
                if !is_left_hand_side_expression(parent_access) {
                    lhs_expr = self.factory.new_parenthesized_expression(parent_access);
                    lhs_expr.set_loc(node.loc());
                }
                let result = self.factory.new_element_access_expression(
                    lhs_expr,
                    None,
                    literal,
                    NodeFlags::None,
                );
                result.set_loc(node.loc());
                literal.set_parent(Some(result));
                result.set_parent(Some(node));
                if lhs_expr != parent_access {
                    lhs_expr.set_parent(Some(result));
                }
                result.set_flow_node(get_flow_node_of_node(parent_access));
                return Some(result);
            }
        }
        None
    }

    // checker.go:18222
    fn get_parent_element_access(&mut self, node: P<Node>) -> Option<P<Node>> {
        let ancestor = node.parent().unwrap().parent().unwrap();
        match ancestor.kind() {
            Kind::BindingElement | Kind::PropertyAssignment => {
                return self.get_synthetic_element_access(ancestor);
            }
            Kind::ArrayLiteralExpression => {
                return self.get_synthetic_element_access(node.parent().unwrap());
            }
            Kind::VariableDeclaration => return ancestor.initializer(),
            Kind::BinaryExpression => return Some(ancestor.as_binary_expression().right()),
            _ => {}
        }
        None
    }

    // Return the type implied by a binding pattern. This is the type implied purely by the binding pattern itself
    // and without regard to its context (i.e. without regard any type annotation or initializer associated with the
    // declaration in which the binding pattern is contained). For example, the implied type of [x, y] is [any, any]
    // and the implied type of { x, y: z = 1 } is { x: any; y: number; }. The type implied by a binding pattern is
    // used as the contextual type of an initializer associated with the binding pattern. Also, for a destructuring
    // parameter with no type annotation or initializer, the type implied by the binding pattern becomes the type of
    // the parameter.
    // checker.go:18244
    pub(crate) fn get_type_from_binding_pattern(
        &mut self,
        pattern: P<Node>,
        include_pattern_in_type: bool,
        report_errors: bool,
    ) -> P<Type> {
        if include_pattern_in_type {
            self.contextual_binding_patterns.push(pattern);
        }
        let result = if is_object_binding_pattern(pattern) {
            self.get_type_from_object_binding_pattern(
                pattern,
                include_pattern_in_type,
                report_errors,
            )
        } else {
            self.get_type_from_array_binding_pattern(
                pattern,
                include_pattern_in_type,
                report_errors,
            )
        };
        if include_pattern_in_type {
            self.contextual_binding_patterns.pop();
        }
        result
    }

    // Return the type implied by an object binding pattern
    // checker.go:18261
    fn get_type_from_object_binding_pattern(
        &mut self,
        pattern: P<Node>,
        include_pattern_in_type: bool,
        report_errors: bool,
    ) -> P<Type> {
        let members = SymbolTable::new();
        let mut string_index_info: Option<P<IndexInfo>> = None;
        let mut object_flags =
            ObjectFlags::ObjectLiteral | ObjectFlags::ContainsObjectOrArrayLiteral;
        for &e in pattern.elements() {
            let name = e.property_name_or_name();
            if has_dot_dot_dot_token(e) {
                string_index_info = Some(Self::new_index_info(
                    self.string_type,
                    self.any_type,
                    false, /*isReadonly*/
                    None,
                    &[],
                ));
                continue;
            }
            let expr_type = self.get_literal_type_from_property_name(name.unwrap());
            if !is_type_usable_as_property_name(expr_type) {
                // do not include computed properties in the implied type
                object_flags |= ObjectFlags::ObjectLiteralPatternWithComputedProperties;
                continue;
            }
            let text = get_property_name_from_type(expr_type);
            let flags = SymbolFlags::Property
                | if e.initializer().is_some() { SymbolFlags::Optional } else { SymbolFlags::None };
            let symbol = self.new_symbol(flags, alloc_str(&text));
            let t = self.get_type_from_binding_element(e, include_pattern_in_type, report_errors);
            self.value_symbol_links.get(symbol).resolved_type.set(Some(t));
            members.set(symbol.name(), symbol);
        }
        let index_infos: Vec<P<IndexInfo>> = match string_index_info {
            Some(info) => vec![info],
            None => Vec::new(),
        };
        let result = self.new_anonymous_type(None, Some(members), &[], &[], &index_infos);
        result.object_flags.set(result.object_flags.get_lazy() | object_flags);
        if include_pattern_in_type {
            self.pattern_for_type.insert(result, pattern);
            result
                .object_flags
                .set(result.object_flags.get_lazy() | ObjectFlags::ContainsObjectOrArrayLiteral);
        }
        result
    }

    // Return the type implied by an array binding pattern
    // checker.go:18297
    fn get_type_from_array_binding_pattern(
        &mut self,
        pattern: P<Node>,
        include_pattern_in_type: bool,
        report_errors: bool,
    ) -> P<Type> {
        let elements = pattern.elements();
        let last_element = elements.last().copied();
        let mut rest_element: Option<P<Node>> = None;
        if let Some(last_element) = last_element
            && is_binding_element(last_element)
            && has_dot_dot_dot_token(last_element)
        {
            rest_element = Some(last_element);
        }
        if elements.is_empty() || elements.len() == 1 && rest_element.is_some() {
            // TODO: remove ScriptTargetES2015
            if self.language_version >= ScriptTarget::ES2015 {
                return self.create_iterable_type(self.any_type);
            }
            return self.any_array_type;
        }
        let mut min_length: usize = 0;
        for (i, element) in elements.iter().enumerate().rev() {
            let e = *element;
            if !(Some(e) == rest_element || e.name().is_none() || Self::has_default_value(e)) {
                min_length = i + 1;
                break;
            }
        }
        let mut element_types: Vec<P<Type>> = Vec::with_capacity(elements.len());
        let mut element_infos: Vec<TupleElementInfo> = Vec::with_capacity(elements.len());
        (element_infos, element_types) = elements.iter().enumerate().fold(
            (element_infos, element_types),
            |(mut element_infos, mut element_types), (i, &e)| {
                let t = if e.name().is_none() {
                    self.any_type
                } else {
                    self.get_type_from_binding_element(e, include_pattern_in_type, report_errors)
                };
                let flags = if Some(e) == rest_element {
                    ElementFlags::Rest
                } else if i >= min_length {
                    ElementFlags::Optional
                } else {
                    ElementFlags::Required
                };
                element_types.push(t);
                element_infos.push(TupleElementInfo { flags, labeled_declaration: None });

                (element_infos, element_types)
            },
        );
        let mut result = self.create_tuple_type_ex(&element_types, &element_infos, false);
        if include_pattern_in_type {
            result = self.clone_type_reference(result);
            self.pattern_for_type.insert(result, pattern);
            result
                .object_flags
                .set(result.object_flags.get_lazy() | ObjectFlags::ContainsObjectOrArrayLiteral);
        }
        result
    }

    // Return the type implied by a binding pattern element. This is the type of the initializer of the element if
    // one is present. Otherwise, if the element is itself a binding pattern, it is the type implied by the binding
    // pattern. Otherwise, it is the type any.
    // checker.go:18346
    pub(crate) fn get_type_from_binding_element(
        &mut self,
        element: P<Node>,
        include_pattern_in_type: bool,
        report_errors: bool,
    ) -> P<Type> {
        if element.initializer().is_some() {
            // The type implied by a binding pattern is independent of context, so we check the initializer with no
            // contextual type or, if the element itself is a binding pattern, with the type implied by that binding
            // pattern.
            let mut contextual_type = self.unknown_type;
            if is_binding_pattern(element.name().unwrap()) {
                contextual_type = self.get_type_from_binding_pattern(
                    element.name().unwrap(),
                    true,  /*includePatternInType*/
                    false, /*reportErrors*/
                );
            }
            let init_type = self.check_declaration_initializer(
                element,
                CheckMode::Normal,
                Some(contextual_type),
            );
            let widened = self.get_widened_literal_type_for_initializer(element, init_type);
            return self.add_optionality(widened);
        }
        if is_binding_pattern(element.name().unwrap()) {
            return self.get_type_from_binding_pattern(
                element.name().unwrap(),
                include_pattern_in_type,
                report_errors,
            );
        }
        if report_errors && !Self::declaration_belongs_to_private_ambient_member(element) {
            self.report_implicit_any(element, self.any_type, WideningKind::Normal);
        }
        // When we're including the pattern in the type (an indication we're obtaining a contextual type), we
        // use a non-inferrable any type. Inference will never directly infer this type, but it is possible
        // to infer a type that contains it, e.g. for a binding pattern like [foo] or { foo }. In such cases,
        // widening of the binding pattern type substitutes a regular any for the non-inferrable any.
        if include_pattern_in_type {
            return self.non_inferrable_any_type;
        }
        self.any_type
    }

    // checker.go:18373
    fn declaration_belongs_to_private_ambient_member(declaration: P<Node>) -> bool {
        let mut member_declaration = get_root_declaration(declaration);
        if is_parameter_declaration(member_declaration) {
            member_declaration = member_declaration.parent().unwrap();
        }
        is_private_within_ambient(member_declaration)
    }

    // checker.go:18381
    pub(crate) fn get_type_of_prototype_property(&mut self, prototype: P<Symbol>) -> P<Type> {
        // TypeScript 1.0 spec (April 2014): 8.4
        // Every class automatically contains a static property member named 'prototype',
        // the type of which is an instantiation of the class type with type Any supplied as a type argument for each type parameter.
        // It is an error to explicitly declare a static property member with the name 'prototype'.
        let parent = self.get_parent_of_symbol(prototype).unwrap();
        let class_type = self.get_declared_type_of_symbol(parent);
        let type_parameters = class_type.as_interface_type().type_parameters();
        if !type_parameters.is_empty() {
            let any_types: Vec<P<Type>> = type_parameters.iter().map(|_| self.any_type).collect();
            return self.create_type_reference(class_type, &any_types);
        }
        class_type
    }

    // checker.go:18403
    pub(crate) fn get_widened_type_for_assignment_declaration(
        &mut self,
        symbol: P<Symbol>,
    ) -> P<Type> {
        let mut t: Option<P<Type>> = None;
        let (kind, location) = self.is_constructor_declared_this_property(symbol);
        match kind {
            ThisAssignmentDeclarationKind::Typed => {
                let Some(location) = location else {
                    panic!("location should not be nil when this assignment has a type.");
                };
                t = Some(self.get_type_from_type_node(location));
            }
            ThisAssignmentDeclarationKind::Constructor => {
                let Some(location) = location else {
                    panic!(
                        "constructor should not be nil when this assignment is in a constructor."
                    );
                };
                t = self.get_flow_type_in_constructor(symbol, location);
            }
            ThisAssignmentDeclarationKind::Method => {
                t = self.get_type_of_property_in_base_class(symbol);
            }
            ThisAssignmentDeclarationKind::None => {}
        }
        if t.is_none() {
            let mut types: Vec<P<Type>> = Vec::new();
            let declarations = symbol.declarations();
            for (i, &declaration) in declarations.iter().enumerate() {
                if is_binary_expression(declaration) && declaration.type_node().is_some() {
                    t = Some(self.get_type_from_type_node(declaration.type_node().unwrap()));
                    break;
                }
                if let Some(assigned_type) =
                    self.get_assignment_declaration_initializer_type(declaration)
                {
                    // We ignore initial assignments of undefined to CommonJS exports when there are multiple assignment declarations
                    if get_assignment_declaration_kind(declaration)
                        != JSDeclarationKind::ExportsProperty
                        || i != 0
                        || declarations.len() == 1
                        || !assigned_type.flags().intersects(TypeFlags::Undefined)
                    {
                        append_if_unique(&mut types, assigned_type);
                    }
                }
            }
            if kind == ThisAssignmentDeclarationKind::Method
                && !types.is_empty()
                && self.strict_null_checks
            {
                append_if_unique(&mut types, self.undefined_or_missing_type);
            }
            if t.is_none() {
                let mut u = self.any_type;
                if !types.is_empty() {
                    u = self.get_union_type(&types);
                }
                t = Some(u);
            }
        }
        let t = self.get_widened_type(t.unwrap());
        // report an all-nullable or empty union as an implicit any in JS files
        if let Some(value_declaration) = symbol.value_declaration()
            && is_in_js_file(value_declaration)
            && self.filter_type(t, |_, c| !(c.flags() & !TypeFlags::Nullable).is_empty())
                == self.never_type
        {
            self.report_implicit_any(value_declaration, self.any_type, WideningKind::Normal);
            return self.any_type;
        }
        t
    }

    // checker.go:18456
    fn get_assignment_declaration_initializer_type(&mut self, node: P<Node>) -> Option<P<Type>> {
        if is_binary_expression(node) {
            let t: P<Type> = match get_assignment_declaration_kind(node) {
                JSDeclarationKind::ModuleExports | JSDeclarationKind::ExportsProperty => {
                    let e = self.check_expression_cached(get_right_most_assigned_expression(node));
                    self.get_regular_type_of_literal_type(e)
                }
                kind => {
                    if kind == JSDeclarationKind::ThisProperty {
                        let bin = node.as_binary_expression();
                        if self.contains_same_named_this_property(bin.left(), bin.right()) {
                            return None;
                        }
                    }
                    // fallthrough
                    self.check_expression_for_mutable_location(
                        node.as_binary_expression().right(),
                        CheckMode::Normal,
                    )
                }
            };
            if self.is_empty_array_literal_type(t)
                && !self.has_parent_with_type_annotation(node.symbol().unwrap())
            {
                self.report_implicit_any(node, self.any_array_type, WideningKind::Normal);
                return Some(self.any_array_type);
            }
            return Some(t);
        }
        if is_call_expression(node) {
            return Some(self.get_type_from_property_descriptor(node.arguments()[2]));
        }
        None
    }

    // Return true if the parent symbol of the given assignment declaration symbol has declaration with a type
    // annotation. For example, returns true for the symbol associated with `f.a` below:
    //
    //	const f: { (): void, a: string[] } = () => {};
    //	f.a = [];
    // checker.go:18487
    fn has_parent_with_type_annotation(&mut self, symbol: P<Symbol>) -> bool {
        if let Some(parent) = symbol.parent()
            && let Some(parent_value_declaration) = parent.value_declaration()
            && is_function_expression_or_arrow_function(parent_value_declaration)
            && let Some(possibly_annotated_symbol) =
                self.get_symbol_of_node(parent_value_declaration.parent().unwrap())
            && let Some(value_declaration) = possibly_annotated_symbol.value_declaration()
        {
            return value_declaration.type_node().is_some();
        }
        false
    }

    // checker.go:18496
    fn contains_same_named_this_property(
        &mut self,
        this_property: P<Node>,
        expression: P<Node>,
    ) -> bool {
        fn visit(c: &mut Checker, this_property: P<Node>, node: P<Node>) -> bool {
            if c.is_matching_reference(this_property, node) {
                return true;
            }
            if is_function_like(node) {
                return false;
            }
            node.for_each_child(&mut |child| visit(c, this_property, child))
        }
        visit(self, this_property, expression)
    }

    // checker.go:18510
    fn get_type_from_property_descriptor(&mut self, node: P<Node>) -> P<Type> {
        let object_literal_type = self.check_expression_cached(node);
        if let Some(value_type) = self.get_type_of_property_of_type(object_literal_type, "value") {
            return value_type;
        }
        if let Some(get_func) = self.get_type_of_property_of_type(object_literal_type, "get")
            && let Some(get_sig) = self.get_single_call_signature(get_func)
        {
            return self.get_return_type_of_signature(get_sig);
        }
        if let Some(set_func) = self.get_type_of_property_of_type(object_literal_type, "set")
            && let Some(set_sig) = self.get_single_call_signature(set_func)
        {
            return self.get_type_of_first_parameter_of_signature(set_sig);
        }
        self.any_type
    }

    // A property is considered a constructor declared property when all declaration sites are this.xxx assignments,
    // when no declaration sites have JSDoc type annotations, and when at least one declaration site is in the body of
    // a class constructor.
    // checker.go:18531
    pub(crate) fn is_constructor_declared_this_property(
        &mut self,
        symbol: P<Symbol>,
    ) -> (ThisAssignmentDeclarationKind, Option<P<Node>>) {
        match symbol.value_declaration() {
            Some(value_declaration) if is_binary_expression(value_declaration) => {}
            _ => return (ThisAssignmentDeclarationKind::None, None),
        }
        if let Some(&kind) = self.this_expando_kinds.get(&symbol) {
            let Some(&location) = self.this_expando_locations.get(&symbol) else {
                panic!("location should be cached whenever this expando symbol is cached");
            };
            return (kind, location);
        }
        let mut all_this = true;
        let mut type_annotation: Option<P<Node>> = None;
        let declarations = symbol.declarations();
        for &declaration in declarations {
            if !is_binary_expression(declaration) {
                all_this = false;
                break;
            }
            let bin = declaration.as_binary_expression();
            if get_assignment_declaration_kind(declaration) == JSDeclarationKind::ThisProperty
                && (bin.left().kind() != Kind::ElementAccessExpression
                    || is_string_or_numeric_literal_like(
                        bin.left().as_element_access_expression().argument_expression,
                    ))
            {
                if bin.type_().is_some() {
                    type_annotation = bin.type_();
                }
            } else {
                all_this = false;
                break;
            }
        }
        let mut location: Option<P<Node>> = None;
        let mut kind = ThisAssignmentDeclarationKind::None;
        if all_this {
            if type_annotation.is_some() {
                location = type_annotation;
                kind = ThisAssignmentDeclarationKind::Typed;
            } else {
                location = Self::get_declaring_constructor(symbol);
                kind = if location.is_none() {
                    ThisAssignmentDeclarationKind::Method
                } else {
                    ThisAssignmentDeclarationKind::Constructor
                };
            }
        }
        self.this_expando_kinds.insert(symbol, kind);
        self.this_expando_locations.insert(symbol, location);
        (kind, location)
    }

    // checker.go:18576
    fn is_global_symbol_constructor(&mut self, node: P<Node>) -> bool {
        let symbol = self.get_symbol_of_node(node);
        let global_symbol = self.get_global_es_symbol_constructor_type_symbol_or_nil();
        global_symbol.is_some() && symbol == global_symbol
    }

    // checker.go:18582
    pub(crate) fn widen_type_for_variable_like_declaration(
        &mut self,
        t: Option<P<Type>>,
        declaration: P<Node>,
        report_errors: bool,
    ) -> P<Type> {
        if let Some(mut t) = t {
            // This special case is required for backwards compatibility with libraries that merge a `symbol` property into `SymbolConstructor`.
            // See https://github.com/microsoft/TypeScript/tsc/issues/1212
            if t.flags().intersects(TypeFlags::ESSymbol)
                && self.is_global_symbol_constructor(declaration.parent().unwrap())
            {
                t = self.get_es_symbol_like_type_for_node(declaration);
            }

            if report_errors {
                self.report_errors_from_widening(declaration, t, WideningKind::Normal);
            }

            // always widen a 'unique symbol' type if the type was created for a different declaration.
            if t.flags().intersects(TypeFlags::UniqueESSymbol)
                && (is_binding_element(declaration) || declaration.type_node().is_none())
                && t.symbol() != self.get_symbol_of_declaration(declaration)
            {
                t = self.es_symbol_type;
            }
            return self.get_widened_type(t);
        }
        // Rest parameters default to type any[], other parameters default to type any
        let t = if is_parameter_declaration(declaration)
            && declaration.as_parameter_declaration().dot_dot_dot_token().is_some()
        {
            self.any_array_type
        } else {
            self.any_type
        };
        // Report implicit any errors unless this is a private property within an ambient declaration
        if report_errors && !declaration_belongs_to_private_ambient_member(declaration) {
            self.report_implicit_any(declaration, t, WideningKind::Normal);
        }
        t
    }

    // checker.go:18615
    pub(crate) fn report_implicit_any(
        &mut self,
        declaration: P<Node>,
        t: P<Type>,
        widening_kind: WideningKind,
    ) {
        if is_in_js_file(declaration)
            && !is_check_js_enabled_for_file(
                get_source_file_of_node(declaration).unwrap(),
                &self.compiler_options,
            )
        {
            // Only report implicit any errors/suggestions in TS and ts-check JS files
            return;
        }
        let widened = self.get_widened_type(t);
        let type_as_string = self.type_to_string(widened, None);
        let diagnostic: &'static Message;
        match declaration.kind() {
            Kind::BinaryExpression | Kind::PropertyDeclaration | Kind::PropertySignature => {
                diagnostic = if self.no_implicit_any {
                    &diagnostics::MEMBER_0_IMPLICITLY_HAS_AN_1_TYPE
                } else {
                    &diagnostics::MEMBER_0_IMPLICITLY_HAS_AN_1_TYPE_BUT_A_BETTER_TYPE_MAY_BE_INFERRED_FROM_USAGE
                };
            }
            Kind::Parameter => {
                let param = declaration.as_parameter_declaration();
                if is_identifier(param.name()) {
                    let name = param.name();
                    let original_keyword_kind = tsrs_scanner::identifier_to_keyword_kind(name);
                    let parent = declaration.parent().unwrap();
                    if (is_call_signature_declaration(parent)
                        || is_method_signature_declaration(parent)
                        || is_function_type_node(parent))
                        && parent.parameters().contains(&declaration)
                        && (is_type_node_kind(original_keyword_kind)
                            || self
                                .resolve_name(
                                    Some(declaration),
                                    name.text(),
                                    SymbolFlags::Type,
                                    None,  /*nameNotFoundMessage*/
                                    true,  /*isUse*/
                                    false, /*excludeGlobals*/
                                )
                                .is_some())
                    {
                        let index = parent
                            .parameters()
                            .iter()
                            .position(|&p| p == declaration)
                            .expect("parameter belongs to its declaration");
                        let new_name = format!("arg{index}");
                        let type_name =
                            tsrs_scanner::declaration_name_to_string(Some(param.name()))
                                + if param.dot_dot_dot_token().is_some() { "[]" } else { "" };
                        self.error_or_suggestion(
                            self.no_implicit_any,
                            Some(declaration),
                            &diagnostics::PARAMETER_HAS_A_NAME_BUT_NO_TYPE_DID_YOU_MEAN_0_COLON_1,
                            &[&new_name, &type_name],
                        );
                        return;
                    }
                }
                if param.dot_dot_dot_token().is_some() {
                    if self.no_implicit_any {
                        diagnostic = &diagnostics::REST_PARAMETER_0_IMPLICITLY_HAS_AN_ANY_TYPE;
                    } else {
                        diagnostic = &diagnostics::REST_PARAMETER_0_IMPLICITLY_HAS_AN_ANY_TYPE_BUT_A_BETTER_TYPE_MAY_BE_INFERRED_FROM_USAGE;
                    }
                } else if self.no_implicit_any {
                    diagnostic = &diagnostics::PARAMETER_0_IMPLICITLY_HAS_AN_1_TYPE;
                } else {
                    diagnostic = &diagnostics::PARAMETER_0_IMPLICITLY_HAS_AN_1_TYPE_BUT_A_BETTER_TYPE_MAY_BE_INFERRED_FROM_USAGE;
                }
            }
            Kind::BindingElement => {
                diagnostic = &diagnostics::BINDING_ELEMENT_0_IMPLICITLY_HAS_AN_1_TYPE;
                if !self.no_implicit_any {
                    // Don't issue a suggestion for binding elements since the codefix doesn't yet support them.
                    return;
                }
            }
            Kind::FunctionDeclaration
            | Kind::MethodDeclaration
            | Kind::MethodSignature
            | Kind::GetAccessor
            | Kind::SetAccessor
            | Kind::FunctionExpression
            | Kind::ArrowFunction => {
                if self.no_implicit_any && declaration.name().is_none() {
                    if widening_kind == WideningKind::GeneratorYield {
                        self.error(
                            Some(declaration),
                            &diagnostics::GENERATOR_IMPLICITLY_HAS_YIELD_TYPE_0_CONSIDER_SUPPLYING_A_RETURN_TYPE_ANNOTATION,
                            &[&type_as_string],
                        );
                    } else {
                        self.error(
                            Some(declaration),
                            &diagnostics::FUNCTION_EXPRESSION_WHICH_LACKS_RETURN_TYPE_ANNOTATION_IMPLICITLY_HAS_AN_0_RETURN_TYPE,
                            &[&type_as_string],
                        );
                    }
                    return;
                }
                if !self.no_implicit_any {
                    diagnostic = &diagnostics::X_0_IMPLICITLY_HAS_AN_1_RETURN_TYPE_BUT_A_BETTER_TYPE_MAY_BE_INFERRED_FROM_USAGE;
                } else if declaration.flags().intersects(NodeFlags::Reparsed) {
                    let name = tsrs_scanner::declaration_name_to_string(get_name_of_declaration(
                        declaration,
                    ));
                    if name.is_empty() {
                        self.error(
                            Some(declaration),
                            &diagnostics::THIS_OVERLOAD_IMPLICITLY_RETURNS_THE_TYPE_0_BECAUSE_IT_LACKS_A_RETURN_TYPE_ANNOTATION,
                            &[&type_as_string],
                        );
                    } else {
                        self.error(
                            Some(declaration),
                            &diagnostics::X_0_WHICH_LACKS_RETURN_TYPE_ANNOTATION_IMPLICITLY_HAS_AN_1_RETURN_TYPE,
                            &[&name, &type_as_string],
                        );
                    }
                    return;
                } else if widening_kind == WideningKind::GeneratorYield {
                    diagnostic = &diagnostics::X_0_WHICH_LACKS_RETURN_TYPE_ANNOTATION_IMPLICITLY_HAS_AN_1_YIELD_TYPE;
                } else {
                    diagnostic = &diagnostics::X_0_WHICH_LACKS_RETURN_TYPE_ANNOTATION_IMPLICITLY_HAS_AN_1_RETURN_TYPE;
                }
            }
            Kind::MappedType => {
                if self.no_implicit_any {
                    self.error(
                        Some(declaration),
                        &diagnostics::MAPPED_OBJECT_TYPE_IMPLICITLY_HAS_AN_ANY_TEMPLATE_TYPE,
                        &[],
                    );
                }
                return;
            }
            _ => {
                if self.no_implicit_any {
                    diagnostic = &diagnostics::VARIABLE_0_IMPLICITLY_HAS_AN_1_TYPE;
                } else {
                    diagnostic = &diagnostics::VARIABLE_0_IMPLICITLY_HAS_AN_1_TYPE_BUT_A_BETTER_TYPE_MAY_BE_INFERRED_FROM_USAGE;
                }
            }
        }
        let name = tsrs_scanner::declaration_name_to_string(get_name_of_declaration(declaration));
        self.error_or_suggestion(
            self.no_implicit_any,
            Some(declaration),
            diagnostic,
            &[&name, &type_as_string],
        );
    }

    // checker.go:18699
    pub fn get_widened_type(&mut self, t: P<Type>) -> P<Type> {
        self.get_widened_type_with_context(t, None /*context*/)
    }

    // checker.go:18703
    fn get_widened_type_with_context(
        &mut self,
        t: P<Type>,
        context: Option<P<WideningContext>>,
    ) -> P<Type> {
        if t.object_flags().intersects(ObjectFlags::RequiresWidening) {
            if context.is_none()
                && let Some(&cached) = self
                    .cached_types
                    .get(&CachedTypeKey { kind: CachedTypeKind::Widened, type_id: t.id })
            {
                return cached;
            }
            let mut result: Option<P<Type>> = None;
            if t.flags().intersects(TypeFlags::Any | TypeFlags::Nullable) {
                result = Some(self.any_type);
            } else if is_object_literal_type(t) {
                result = Some(self.get_widened_type_of_object_literal(t, context));
            } else if t.flags().intersects(TypeFlags::Union) {
                let union_context = match context {
                    Some(context) => context,
                    None => P::new(WideningContext {
                        siblings: Cell::new(Some(t.types())),
                        ..Default::default()
                    }),
                };
                let widened_types: Vec<P<Type>> = t
                    .types()
                    .iter()
                    .map(|&t| {
                        if t.flags().intersects(TypeFlags::Nullable) {
                            return t;
                        }
                        self.get_widened_type_with_context(t, Some(union_context))
                    })
                    .collect();
                // Widening an empty object literal transitions from a highly restrictive type to
                // a highly inclusive one. For that reason we perform subtype reduction here if the
                // union includes empty object types (e.g. reducing {} | string to just {}).
                let reduction = if widened_types.iter().any(|&t| self.is_empty_object_type(t)) {
                    UnionReduction::Subtype
                } else {
                    UnionReduction::Literal
                };
                result =
                    Some(self.get_union_type_ex(&widened_types, reduction, AliasArg::None, None));
            } else if t.flags().intersects(TypeFlags::Intersection) {
                let types: Vec<P<Type>> =
                    t.types().iter().map(|&t| self.get_widened_type(t)).collect();
                result = Some(self.get_intersection_type(&types));
            } else if self.is_array_or_tuple_type(t) {
                let type_arguments: Vec<P<Type>> =
                    self.get_type_arguments(t).iter().map(|&t| self.get_widened_type(t)).collect();
                result = Some(self.create_type_reference(t.target().unwrap(), &type_arguments));
            }
            if let Some(result) = result
                && context.is_none()
            {
                self.cached_types
                    .insert(CachedTypeKey { kind: CachedTypeKind::Widened, type_id: t.id }, result);
            }
            return result.unwrap_or(t);
        }
        t
    }

    // checker.go:18744
    fn get_widened_type_of_object_literal(
        &mut self,
        t: P<Type>,
        context: Option<P<WideningContext>>,
    ) -> P<Type> {
        if let Some(context) = context
            && let Some(cached) = context.widened_types.get(&t)
        {
            return cached;
        }
        let members = SymbolTable::new();
        for prop in self.get_properties_of_object_type(t).iter().copied() {
            let widened = self.get_widened_property(prop, context);
            members.set(prop.name(), widened);
        }
        if let Some(context) = context {
            for prop in self.get_properties_of_context(context) {
                if !members.has(prop.name()) {
                    let undefined_prop = self.get_undefined_property(prop);
                    members.set(prop.name(), undefined_prop);
                }
            }
        }
        let index_infos: Vec<P<IndexInfo>> = self
            .get_index_infos_of_type(t)
            .iter()
            .map(|info| {
                let value_type = self.get_widened_type(info.value_type());
                Self::new_index_info(
                    info.key_type(),
                    value_type,
                    info.is_readonly(),
                    info.declaration(),
                    info.components.get(),
                )
            })
            .collect();
        let result = self.new_anonymous_type(t.symbol(), Some(members), &[], &[], &index_infos);
        // Retain js literal flag through widening
        result.object_flags.set(
            result.object_flags.get_lazy()
                | (t.object_flags_lazy()
                    & (ObjectFlags::JSLiteral | ObjectFlags::NonInferrableType)),
        );
        // Only cache in child contexts since the root context never widens a particular object literal type more than once
        if let Some(context) = context
            && context.parent.get().is_some()
        {
            if context.widened_types.is_nil() {
                context.widened_types.make();
            }
            context.widened_types.set(t, result);
        }
        result
    }

    // checker.go:18776
    fn get_widened_property(
        &mut self,
        prop: P<Symbol>,
        context: Option<P<WideningContext>>,
    ) -> P<Symbol> {
        if !prop.flags().intersects(SymbolFlags::Property) {
            // Since get accessors already widen their return value there is no need to
            // widen accessor based properties here.
            return prop;
        }
        let original = self.get_type_of_symbol(prop);
        let mut prop_context: Option<P<WideningContext>> = None;
        if let Some(context) = context {
            prop_context = Some(WideningContext::get_child_context(context, prop.name()));
        }
        let widened = self.get_widened_type_with_context(original, prop_context);
        if widened == original {
            return prop;
        }
        self.create_symbol_with_type(prop, Some(widened))
    }
}

impl WideningContext {
    // Go method on *WideningContext; takes the arena handle explicitly because the new child
    // context stores a pointer to its parent.
    // checker.go:18794
    fn get_child_context(w: P<WideningContext>, property_name: &str) -> P<WideningContext> {
        if let Some(cached) = w.child_contexts.get(&property_name.to_string()) {
            return cached;
        }
        let result = P::new(WideningContext {
            parent: Cell::new(Some(w)),
            property_name: Cell::new(alloc_str(property_name)),
            ..Default::default()
        });
        if w.child_contexts.is_nil() {
            w.child_contexts.make();
        }
        w.child_contexts.set(property_name.to_string(), result);
        result
    }
}

impl Checker {
    // checker.go:18806
    fn get_properties_of_context(&mut self, context: P<WideningContext>) -> Vec<P<Symbol>> {
        if context.resolved_properties.get().is_none() {
            let mut names: OrderedMap<&'static str, P<Symbol>> = OrderedMap::default();
            for t in self.get_siblings_of_context(context) {
                if is_object_literal_type(t)
                    && !t.object_flags().intersects(ObjectFlags::ContainsSpread)
                {
                    names.extend(
                        self.get_properties_of_type(t)
                            .iter()
                            .copied()
                            .map(|prop| (prop.name(), prop)),
                    );
                }
            }
            let values: Vec<P<Symbol>> = names.values().copied().collect();
            context.resolved_properties.set(Some(alloc_vec(values)));
        }
        context.resolved_properties.get().unwrap().to_vec()
    }

    // checker.go:18821
    fn get_siblings_of_context(&mut self, context: P<WideningContext>) -> Vec<P<Type>> {
        if context.siblings.get().is_none() {
            let mut siblings: Vec<P<Type>> = Vec::new();
            siblings.extend(
                self.get_siblings_of_context(context.parent.get().unwrap())
                    .into_iter()
                    .filter_map(|t| {
                        if is_object_literal_type(t) {
                            let prop =
                                self.get_property_of_object_type(t, context.property_name.get());
                            if let Some(prop) = prop {
                                let prop_type = self.get_type_of_symbol(prop);
                                Some(prop_type.distributed_iter())
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    })
                    .flatten(),
            );
            context.siblings.set(Some(alloc_vec(siblings)));
        }
        context.siblings.get().unwrap().to_vec()
    }

    // checker.go:18929
    fn get_undefined_property(&mut self, prop: P<Symbol>) -> P<Symbol> {
        if let Some(&cached) = self.undefined_properties.get(&prop) {
            return cached;
        }
        let result = self.create_symbol_with_type(prop, Some(self.undefined_or_missing_type));
        result.flags.set(result.flags.get() | SymbolFlags::Optional);
        self.undefined_properties.insert(prop, result);
        result
    }

    // checker.go:18847
    pub(crate) fn get_type_of_enum_member(&mut self, symbol: P<Symbol>) -> P<Type> {
        let links = self.value_symbol_links.get(symbol);
        if links.resolved_type.get().is_none() {
            let t = self.get_declared_type_of_enum_member(symbol);
            links.resolved_type.set(Some(t));
        }
        links.resolved_type.get().unwrap()
    }

    // checker.go:18855
    pub(crate) fn get_type_of_accessors(&mut self, symbol: P<Symbol>) -> P<Type> {
        let links = self.value_symbol_links.get(symbol);
        if links.resolved_type.get().is_none() {
            if !self.push_type_resolution(symbol.into(), TypeSystemPropertyName::Type) {
                return self.error_type;
            }
            let getter = get_declaration_of_kind(symbol, Kind::GetAccessor);
            let setter = get_declaration_of_kind(symbol, Kind::SetAccessor);
            let accessor = symbol
                .declarations()
                .iter()
                .copied()
                .find(|&d| is_auto_accessor_property_declaration(d));
            // We try to resolve a getter type annotation, a setter type annotation, or a getter function
            // body return type inference, in that order.
            let mut t = self.get_annotated_accessor_type(getter);
            if t.is_none() {
                t = self.get_annotated_accessor_type(setter);
            }
            if t.is_none() {
                t = self.get_annotated_accessor_type(accessor);
            }
            if t.is_none()
                && let Some(getter) = getter
                && getter.body().is_some()
            {
                t = Some(self.get_return_type_from_body(getter, CheckMode::Normal));
            }
            if t.is_none()
                && let Some(accessor) = accessor
            {
                t = Some(self.get_widened_type_for_variable_like_declaration(
                    accessor, true, /*reportErrors*/
                ));
            }
            if t.is_none() {
                if setter.is_some() && !is_private_within_ambient(setter.unwrap()) {
                    let s = self.symbol_to_string(symbol);
                    self.error_or_suggestion(
                        self.no_implicit_any,
                        setter,
                        &diagnostics::PROPERTY_0_IMPLICITLY_HAS_TYPE_ANY_BECAUSE_ITS_SET_ACCESSOR_LACKS_A_PARAMETER_TYPE_ANNOTATION,
                        &[&s],
                    );
                } else if getter.is_some() && !is_private_within_ambient(getter.unwrap()) {
                    let s = self.symbol_to_string(symbol);
                    self.error_or_suggestion(
                        self.no_implicit_any,
                        getter,
                        &diagnostics::PROPERTY_0_IMPLICITLY_HAS_TYPE_ANY_BECAUSE_ITS_GET_ACCESSOR_LACKS_A_RETURN_TYPE_ANNOTATION,
                        &[&s],
                    );
                } else if accessor.is_some() && !is_private_within_ambient(accessor.unwrap()) {
                    let s = self.symbol_to_string(symbol);
                    self.error_or_suggestion(
                        self.no_implicit_any,
                        accessor,
                        &diagnostics::MEMBER_0_IMPLICITLY_HAS_AN_1_TYPE,
                        &[&s, &"any"],
                    );
                }
                t = Some(self.any_type);
            }
            if !self.pop_type_resolution() {
                if Self::get_annotated_accessor_type_node(getter).is_some() {
                    let s = self.symbol_to_string(symbol);
                    self.error(getter, &diagnostics::X_0_IS_REFERENCED_DIRECTLY_OR_INDIRECTLY_IN_ITS_OWN_TYPE_ANNOTATION, &[&s]);
                } else if (Self::get_annotated_accessor_type_node(setter).is_some())
                    || (Self::get_annotated_accessor_type_node(accessor).is_some())
                {
                    let s = self.symbol_to_string(symbol);
                    self.error(setter, &diagnostics::X_0_IS_REFERENCED_DIRECTLY_OR_INDIRECTLY_IN_ITS_OWN_TYPE_ANNOTATION, &[&s]);
                } else if getter.is_some() && self.no_implicit_any {
                    let s = self.symbol_to_string(symbol);
                    self.error(
                        getter,
                        &diagnostics::X_0_IMPLICITLY_HAS_RETURN_TYPE_ANY_BECAUSE_IT_DOES_NOT_HAVE_A_RETURN_TYPE_ANNOTATION_AND_IS_REFERENCED_DIRECTLY_OR_INDIRECTLY_IN_ONE_OF_ITS_RETURN_EXPRESSIONS,
                        &[&s],
                    );
                }
                t = Some(self.any_type);
            }
            if links.resolved_type.get().is_none() {
                links.resolved_type.set(t);
            }
        }
        links.resolved_type.get().unwrap()
    }

    // checker.go:18910
    pub(crate) fn get_write_type_of_accessors(&mut self, symbol: P<Symbol>) -> P<Type> {
        let links = self.value_symbol_links.get(symbol);
        if links.write_type().is_none() {
            if !self.push_type_resolution(symbol.into(), TypeSystemPropertyName::WriteType) {
                return self.error_type;
            }
            let mut setter = get_declaration_of_kind(symbol, Kind::SetAccessor);
            if setter.is_none() {
                let prop_declaration = get_declaration_of_kind(symbol, Kind::PropertyDeclaration);
                if let Some(prop_declaration) = prop_declaration
                    && is_auto_accessor_property_declaration(prop_declaration)
                {
                    setter = Some(prop_declaration);
                }
            }
            let mut write_type = self.get_annotated_accessor_type(setter);
            if !self.pop_type_resolution() {
                if Self::get_annotated_accessor_type_node(setter).is_some() {
                    let s = self.symbol_to_string(symbol);
                    self.error(setter, &diagnostics::X_0_IS_REFERENCED_DIRECTLY_OR_INDIRECTLY_IN_ITS_OWN_TYPE_ANNOTATION, &[&s]);
                }
                write_type = Some(self.any_type);
            }
            // Absent an explicit setter type annotation we use the read type of the accessor.
            if links.write_type().is_none() {
                if write_type.is_some() {
                    links.set_write_type(write_type);
                } else {
                    let t = self.get_type_of_accessors(symbol);
                    links.set_write_type(Some(t));
                }
            }
        }
        links.write_type().unwrap()
    }

    // checker.go:18942
    pub(crate) fn get_type_of_alias(&mut self, symbol: P<Symbol>) -> P<Type> {
        let links = self.value_symbol_links.get(symbol);
        if links.resolved_type.get().is_none() {
            if !self.push_type_resolution(symbol.into(), TypeSystemPropertyName::Type) {
                return self.error_type;
            }
            let target_symbol = self.resolve_alias(symbol);
            let alias_declaration = Self::get_declaration_of_alias_symbol(symbol);
            let export_symbol = self.get_target_of_alias_declaration(
                alias_declaration,
                false, /*dontRecursivelyResolve*/
            );
            // It only makes sense to get the type of a value symbol. If the result of resolving
            // the alias is not a value, then it has no type. To get the type associated with a
            // type symbol, call getDeclaredTypeOfSymbol.
            // This check is important because without it, a call to getTypeOfSymbol could end
            // up recursively calling getTypeOfAlias, causing a stack overflow.
            if links.resolved_type.get().is_none() {
                if self.get_symbol_flags(target_symbol).intersects(SymbolFlags::Value) {
                    let t = self.get_type_of_symbol(target_symbol);
                    links.resolved_type.set(Some(t));
                } else {
                    links.resolved_type.set(Some(self.error_type));
                }
            }
            if !self.pop_type_resolution() {
                self.report_circularity_error(export_symbol.unwrap_or(symbol));
                if links.resolved_type.get().is_none() {
                    links.resolved_type.set(Some(self.error_type));
                }
                return links.resolved_type.get().unwrap();
            }
        }
        links.resolved_type.get().unwrap()
    }

    // checker.go:18973
    pub(crate) fn add_optionality(&mut self, t: P<Type>) -> P<Type> {
        self.add_optionality_ex(t, false /*isProperty*/, true /*isOptional*/)
    }

    // checker.go:18977
    pub(crate) fn add_optionality_ex(
        &mut self,
        t: P<Type>,
        is_property: bool,
        is_optional: bool,
    ) -> P<Type> {
        if self.strict_null_checks && is_optional {
            return self.get_optional_type(t, is_property);
        }
        t
    }

    // checker.go:18984
    pub(crate) fn get_optional_type(&mut self, t: P<Type>, is_property: bool) -> P<Type> {
        assert!(self.strict_null_checks);
        let missing_or_undefined =
            if is_property { self.undefined_or_missing_type } else { self.undefined_type };
        if t == missing_or_undefined
            || t.flags().intersects(TypeFlags::Union) && t.types()[0] == missing_or_undefined
        {
            return t;
        }
        self.get_union_type(&[t, missing_or_undefined])
    }

    // Add undefined or null or both to a type if they are missing.
    // checker.go:18994
    pub(crate) fn get_nullable_type(&mut self, t: P<Type>, flags: TypeFlags) -> P<Type> {
        let missing = (flags & !t.flags()) & (TypeFlags::Undefined | TypeFlags::Null);
        if missing.is_empty() {
            t
        } else if missing == TypeFlags::Undefined {
            self.get_union_type(&[t, self.undefined_type])
        } else if missing == TypeFlags::Null {
            self.get_union_type(&[t, self.null_type])
        } else {
            self.get_union_type(&[t, self.undefined_type, self.null_type])
        }
    }

    // checker.go:19007
    pub fn get_non_nullable_type(&mut self, t: P<Type>) -> P<Type> {
        if self.strict_null_checks {
            return self.get_adjusted_type_with_facts(t, TypeFacts::NEUndefinedOrNull);
        }
        t
    }

    // checker.go:19014
    pub fn is_nullable_type(&mut self, t: P<Type>) -> bool {
        self.has_type_facts(t, TypeFacts::IsUndefinedOrNull)
    }

    // checker.go:19018
    pub(crate) fn get_non_nullable_type_if_needed(&mut self, t: P<Type>) -> P<Type> {
        if self.is_nullable_type(t) {
            return self.get_non_nullable_type(t);
        }
        t
    }

    // checker.go:19025
    pub(crate) fn get_declaration_node_flags_from_symbol(&mut self, s: P<Symbol>) -> NodeFlags {
        if let Some(value_declaration) = s.value_declaration() {
            return self.get_combined_node_flags_cached(value_declaration);
        }
        NodeFlags::None
    }

    // checker.go:19032
    pub(crate) fn get_combined_node_flags_cached(&mut self, node: P<Node>) -> NodeFlags {
        // we hold onto the last node and result to speed up repeated lookups against the same node.
        if self.last_get_combined_node_flags_node == Some(node) {
            return self.last_get_combined_node_flags_result;
        }
        self.last_get_combined_node_flags_node = Some(node);
        self.last_get_combined_node_flags_result = get_combined_node_flags(node);
        self.last_get_combined_node_flags_result
    }

    // checker.go:19042
    pub(crate) fn is_var_const_like(&mut self, node: P<Node>) -> bool {
        let block_scope_kind = self.get_combined_node_flags_cached(node) & NodeFlags::BlockScoped;
        block_scope_kind == NodeFlags::Const
            || block_scope_kind == NodeFlags::Using
            || block_scope_kind == NodeFlags::AwaitUsing
    }

    // checker.go:19047
    pub(crate) fn get_effective_property_name_for_property_name_node(
        &mut self,
        node: P<Node>,
    ) -> (String, bool) {
        let name = get_property_name_for_property_name_node(node);
        if name != INTERNAL_SYMBOL_NAME_MISSING {
            return (name.into_owned(), true);
        }
        if is_computed_property_name(node) {
            // This is cached so `getTypeOfExpression` isn't constantly reinvoked for every property name lookup
            let links = self.computed_name_links.get(node);
            if !links.has_name.get().is_unknown() {
                return (links.name.get().to_string(), links.has_name.get().is_true());
            }
            let expr_type = self.get_type_of_expression(node.expression().unwrap());
            let (name, exists) = Self::try_get_name_from_type(expr_type);
            links.name.set(alloc_str(&name));
            links.has_name.set(bool_to_tristate(exists));
            return (name, exists);
        }
        (String::new(), false)
    }

    // checker.go:19066
    fn try_get_name_from_type(t: P<Type>) -> (String, bool) {
        if t.flags().intersects(TypeFlags::UniqueESSymbol) {
            (t.as_unique_es_symbol_type().name.get().to_string(), true)
        } else if t.flags().intersects(TypeFlags::StringLiteral) {
            let s = get_string_literal_value(t).to_string();
            (s, true)
        } else if t.flags().intersects(TypeFlags::NumberLiteral) {
            let s = get_number_literal_value(t).to_string();
            (s, true)
        } else {
            (String::new(), false)
        }
    }

    // checker.go:19081
    pub(crate) fn get_combined_modifier_flags_cached(&mut self, node: P<Node>) -> ModifierFlags {
        // we hold onto the last node and result to speed up repeated lookups against the same node.
        if self.last_get_combined_modifier_flags_node == Some(node) {
            return self.last_get_combined_modifier_flags_result;
        }
        self.last_get_combined_modifier_flags_node = Some(node);
        self.last_get_combined_modifier_flags_result = get_combined_modifier_flags(node);
        self.last_get_combined_modifier_flags_result
    }

    // Push an entry on the type resolution stack. If an entry with the given target and the given property name
    // is already on the stack, and no entries in between already have a type, then a circularity has occurred.
    // In this case, the result values of the existing entry and all entries pushed after it are changed to false,
    // and the value false is returned. Otherwise, the new entry is just pushed onto the stack, and true is returned.
    // In order to see if the same query has already been done before, the target object and the propertyName both
    // must match the one passed in.
    //
    // @param target The symbol, type, or signature whose type is being queried
    // @param propertyName The property name that should be used to query the target for its type
    // checker.go:19102
    pub(crate) fn push_type_resolution(
        &mut self,
        target: TypeSystemEntity,
        property_name: TypeSystemPropertyName,
    ) -> bool {
        if let Some(resolution_cycle_start_index) =
            self.find_resolution_cycle_start_index(target, property_name)
        {
            // A cycle was found
            for element in self.type_resolutions.iter_mut().skip(resolution_cycle_start_index) {
                element.result = false;
            }
            return false;
        }
        let serial = self.flow_memo.source_now();
        self.type_resolutions.push(TypeResolution { target, property_name, result: true, serial });
        true
    }

    // Pop an entry from the type resolution stack and return its associated result value. The result value will
    // be true if no circularities were detected, or false if a circularity was found.
    // checker.go:19119
    pub(crate) fn pop_type_resolution(&mut self) -> bool {
        self.type_resolutions.pop().unwrap().result
    }

    // checker.go:19127
    pub(crate) fn find_resolution_cycle_start_index(
        &mut self,
        target: TypeSystemEntity,
        property_name: TypeSystemPropertyName,
    ) -> Option<usize> {
        for i in (self.resolution_start..self.type_resolutions.len()).rev() {
            let resolution = self.type_resolutions[i];
            if self.type_resolution_has_property(&resolution) {
                return None;
            }
            if resolution.target == target && resolution.property_name == property_name {
                // A circular or in-progress resolution: what the caller does next is not final until this
                // resolution is done (flow memo).
                self.flow_memo.taint(resolution.serial);
                self.shared_track.events |= 128; // sharedresults.rs
                self.resolution_cycles = self.resolution_cycles.wrapping_add(1);
                return Some(i);
            }
        }
        None
    }

    // `r: P<TypeResolution>` -> `r: &TypeResolution` (TypeResolution is a plain value struct stored in
    // `type_resolutions`, not an arena object).
    // checker.go:19140
    fn type_resolution_has_property(&mut self, r: &TypeResolution) -> bool {
        match (r.property_name, r.target) {
            (TypeSystemPropertyName::Type, TypeSystemEntity::Symbol(s)) => {
                self.value_symbol_links.get(s).resolved_type.get().is_some()
            }
            (TypeSystemPropertyName::DeclaredType, TypeSystemEntity::Symbol(s)) => {
                self.type_alias_links.get(s).declared_type.get().is_some()
            }
            (TypeSystemPropertyName::ResolvedTypeArguments, TypeSystemEntity::Type(t)) => {
                t.as_type_reference().resolved_type_arguments.get().is_some()
            }
            (TypeSystemPropertyName::ResolvedBaseTypes, TypeSystemEntity::Type(t)) => {
                t.as_interface_type().base_types_resolved.get()
            }
            (TypeSystemPropertyName::ResolvedBaseConstructorType, TypeSystemEntity::Type(t)) => {
                t.as_interface_type().resolved_base_constructor_type.get().is_some()
            }
            (TypeSystemPropertyName::ResolvedReturnType, TypeSystemEntity::Signature(s)) => {
                s.resolved_return_type.get().is_some()
            }
            (TypeSystemPropertyName::ResolvedBaseConstraint, TypeSystemEntity::Type(t)) => {
                self.resolved_base_constraint_of(t).is_some()
            }
            (TypeSystemPropertyName::InitializerIsUndefined, TypeSystemEntity::Node(n)) => self
                .node_links
                .get(n)
                .flags
                .get()
                .intersects(NodeCheckFlags::InitializerIsUndefinedComputed),
            (TypeSystemPropertyName::WriteType, TypeSystemEntity::Symbol(s)) => {
                self.value_symbol_links.get(s).write_type().is_some()
            }
            (TypeSystemPropertyName::AliasTarget, TypeSystemEntity::Symbol(s)) => {
                self.alias_symbol_links.get(s).alias_target.get().is_some()
            }
            // Go: a failed type assertion on r.target
            _ => panic!(
                "interface conversion: unexpected TypeSystemEntity in typeResolutionHasProperty"
            ),
        }
    }

    // checker.go:19166
    pub(crate) fn report_circularity_error(&mut self, symbol: P<Symbol>) -> P<Type> {
        let declaration = symbol.value_declaration();
        // Check if variable has type annotation that circularly references the variable itself
        if let Some(declaration) = declaration {
            if declaration.type_node().is_some() {
                let s = self.symbol_to_string(symbol);
                self.error(symbol.value_declaration(), &diagnostics::X_0_IS_REFERENCED_DIRECTLY_OR_INDIRECTLY_IN_ITS_OWN_TYPE_ANNOTATION, &[&s]);
                return self.error_type;
            }
            // Check if variable has initializer that circularly references the variable itself
            if self.no_implicit_any
                && (!is_parameter_declaration(declaration) || declaration.initializer().is_some())
            {
                let s = self.symbol_to_string(symbol);
                self.error(
                    symbol.value_declaration(),
                    &diagnostics::X_0_IMPLICITLY_HAS_TYPE_ANY_BECAUSE_IT_DOES_NOT_HAVE_A_TYPE_ANNOTATION_AND_IS_REFERENCED_DIRECTLY_OR_INDIRECTLY_IN_ITS_OWN_INITIALIZER,
                    &[&s],
                );
            }
        } else if symbol.flags().intersects(SymbolFlags::Alias) {
            let node = Self::get_declaration_of_alias_symbol(symbol);
            if node.is_some() {
                let s = self.symbol_to_string(symbol);
                self.error(node, &diagnostics::CIRCULAR_DEFINITION_OF_IMPORT_ALIAS_0, &[&s]);
            }
        }
        // Circularities could also result from parameters in function expressions that end up
        // having themselves as contextual types following type argument inference. In those cases
        // we have already reported an implicit any error so we don't report anything here.
        self.any_type
    }

    // checker.go:19190
    #[cfg_attr(feature = "site-counts", track_caller)]
    pub fn get_properties_of_type(&mut self, t: P<Type>) -> &'static [P<Symbol>] {
        let t = self.get_reduced_apparent_type(t);
        if t.flags().intersects(TypeFlags::UnionOrIntersection) {
            return self.get_properties_of_union_or_intersection_type(t);
        }
        self.get_properties_of_object_type(t)
    }

    // checker.go:19198
    #[cfg_attr(feature = "site-counts", track_caller)]
    pub(crate) fn get_properties_of_object_type(&mut self, t: P<Type>) -> &'static [P<Symbol>] {
        if t.flags().intersects(TypeFlags::Object) {
            self.resolve_structured_type_members(t);
            return self.get_properties(t);
        }
        &[]
    }

    // For classes and interfaces, the layout properties of the type are uninstantiated symbols from
    // the shared member layout. When operations only process the declaration, flags, and/or name
    // of members (and not their type), using the layout properties helps defer instantiation of
    // the members. For example, `keyof T` can be computed entirely from layout properties.
    // checker.go:19306
    pub(crate) fn get_layout_properties_of_type(&mut self, t: P<Type>) -> &'static [P<Symbol>] {
        let t = self.get_reduced_apparent_type(t);
        self.get_layout_properties_of_reduced_type(t)
    }

    /// `get_layout_properties_of_type` of `t`'s reduced apparent type `t`.
    pub(crate) fn get_layout_properties_of_reduced_type(
        &mut self,
        t: P<Type>,
    ) -> &'static [P<Symbol>] {
        let Some(lazy) = self.get_lazy_state_of_type(t) else {
            return self.get_properties_of_type(t);
        };
        let layout = lazy.layout;
        if layout.layout_properties.get().is_none() {
            layout.layout_properties.set(Some(alloc_vec(layout.members.values())));
        }
        layout.layout_properties.get().unwrap()
    }

    // checker.go:19402
    pub(crate) fn get_property_count_of_type(&mut self, t: P<Type>) -> usize {
        let t = self.get_reduced_apparent_type(t);
        if let Some(lazy) = self.get_lazy_state_of_type(t) {
            return lazy.layout.members.len();
        }
        self.get_properties_of_type(t).len()
    }

    // checker.go:19322
    pub(crate) fn get_lazy_state_of_type(&mut self, t: P<Type>) -> Option<P<LazyState>> {
        if t.flags().intersects(TypeFlags::Object) {
            self.resolve_structured_type_members(t);
            return get_lazy_state(t);
        }
        None
    }

    // checker.go:19205
    pub(crate) fn get_properties_of_union_or_intersection_type(
        &mut self,
        t: P<Type>,
    ) -> &'static [P<Symbol>] {
        let d = t.as_union_or_intersection_type();
        if d.resolved_properties().is_none() {
            let mut checked: FxHashSet<&'static str> = FxHashSet::default();
            let mut props: Vec<P<Symbol>> = Vec::new();
            let mut types = d.types.get();
            if t.flags().intersects(TypeFlags::Union) {
                // Find the constituent type of the union with the fewest properties and no index signature. This type
                // will be used as the representative for checking properties of the union, as all properties must be
                // present in all constituent types.
                let mut smallest_type: Option<&'static P<Type>> = None;
                let mut smallest_property_count = 0;
                for current in d.types.get() {
                    if self.get_index_infos_of_type(*current).is_empty() {
                        let count = self.get_property_count_of_type(*current);
                        if smallest_type.is_none() || count < smallest_property_count {
                            smallest_type = Some(current);
                            smallest_property_count = count;
                            if count == 0 {
                                break;
                            }
                        }
                    }
                }
                if let Some(smallest_type) = smallest_type {
                    types = std::slice::from_ref(smallest_type);
                }
            }
            for &current in types {
                props.extend(self.get_properties_of_type(current).iter().filter_map(|&prop| {
                    if checked.insert(prop.name()) {
                        self.get_property_of_union_or_intersection_type(
                            t,
                            prop.name(),
                            t.flags().intersects(TypeFlags::Intersection), /*skipObjectFunctionPropertyAugment*/
                        )
                    } else {
                        None
                    }
                }));
            }
            d.set_resolved_properties(Some(alloc_vec(props)));
        }
        d.resolved_properties().unwrap()
    }

    // checker.go:19231
    #[cfg_attr(feature = "site-counts", track_caller)]
    pub fn get_property_of_type(&mut self, t: P<Type>, name: &str) -> Option<P<Symbol>> {
        self.get_property_of_type_ex(
            t, name, false, /*skipObjectFunctionPropertyAugment*/
            false, /*includeTypeOnlyMembers*/
        )
    }

    // Return the symbol for the property with the given name in the given type. Creates synthetic union properties when
    // necessary, maps primitive types and type parameters are to their apparent types, and augments with properties from
    // Object and Function as appropriate.
    //
    // @param type a type to look up property from
    // @param name a name of property to look up in a given type
    // checker.go:19243
    #[cfg_attr(feature = "site-counts", track_caller)]
    pub(crate) fn get_property_of_type_ex(
        &mut self,
        t: P<Type>,
        name: &str,
        skip_object_function_property_augment: bool,
        include_type_only_members: bool,
    ) -> Option<P<Symbol>> {
        let t = self.get_reduced_apparent_type(t);
        if t.flags().intersects(TypeFlags::Object) {
            let key = HashedName::new(name);
            let symbol = if t.object_flags_lazy().intersects(ObjectFlags::MembersResolved) {
                self.get_member_hashed(t, key)
            } else {
                if !self.resolving_object_type_stack.is_empty()
                    && let Some(symbol) = self.get_declared_property_of_resolving_type(t, name)
                {
                    return Some(symbol);
                }
                self.get_member_of_unresolved_structured_type(t, name)
            };
            if let Some(symbol) = symbol {
                if !include_type_only_members
                    && t.symbol().is_some_and(|s| s.flags().intersects(SymbolFlags::ValueModule))
                    && self
                        .module_symbol_links
                        .get(t.symbol().unwrap())
                        .type_only_export_star_map
                        .get(name)
                        .is_some()
                {
                    // If this is the type of a module, `resolved.members.get(name)` might have effectively skipped over
                    // an `export type * from './foo'`, leaving `symbolIsValue` unable to see that the symbol is being
                    // viewed through a type-only export.
                    return None;
                }
                if self.symbol_is_value_ex(symbol, include_type_only_members) {
                    return Some(symbol);
                }
            }
            if skip_object_function_property_augment {
                return None;
            }
            // A name that no member of `Function`, `CallableFunction`, `NewableFunction` or `Object` has is not found
            // below; with `t` resolved, the signature tests below have no side effects to keep.
            if t.object_flags_lazy().intersects(ObjectFlags::MembersResolved)
                && !self.may_be_augment_member(key)
            {
                return None;
            }
            return self.get_augmenting_property_of_object_type(t, key);
        } else if t.flags().intersects(TypeFlags::Intersection) {
            let prop = self.get_property_of_union_or_intersection_type(
                t, name, true, /*skipObjectFunctionPropertyAugment*/
            );
            if prop.is_some() {
                return prop;
            }
            if !skip_object_function_property_augment {
                return self.get_property_of_union_or_intersection_type(
                    t,
                    name,
                    skip_object_function_property_augment,
                );
            }
            return None;
        } else if t.flags().intersects(TypeFlags::Union) {
            return self.get_property_of_union_or_intersection_type(
                t,
                name,
                skip_object_function_property_augment,
            );
        }
        None
    }

    /// tsrs: Go's `getPropertyOfType(baseType, symbol.Name)` in `getPropertyAt` for member `index` of `lazy`'s layout,
    /// `symbol`, inherited from base type `base_index`. The layout records the slot the member had in that base's
    /// layout when it was made. While that slot of the base's layout still holds `symbol` (layout keys are unique, so
    /// the slot is where a search for the name ends), and the base is resolved and has no member table, the lookup is
    /// `get_property_at(base, slot)` and the value test after it: read the slot directly instead of hashing the name
    /// and searching the base's members. Every class of a chain of N classes instantiates the whole chain below it
    /// with its own `this`, and each level looks its inherited members up in the level below, so the searches grow
    /// with the square of N (a project with a chain of about 100 classes spent a fifth of its check in them). Anything
    /// else takes the full lookup. Out of line, so that `get_property_at`, which is inlined into hot member lookups,
    /// stays small.
    #[inline(never)]
    pub(crate) fn get_inherited_layout_member(
        &mut self,
        lazy: P<LazyState>,
        index: usize,
        base_index: usize,
        symbol: P<Symbol>,
    ) -> Option<P<Symbol>> {
        let base = lazy.base_types.get()[base_index];
        let base_slot = lazy.layout.base_slots.get().get(index).map(|&slot| usize::from(slot));
        let name = symbol.name();
        // A type with a lazy state is an object type that is not mapped, so it is its own reduced apparent type.
        if let Some(base_slot) = base_slot
            && base.object_flags_lazy().intersects(ObjectFlags::MembersResolved)
            && let Some(lazy) = get_lazy_state(base)
            && base_slot < lazy.layout.members.len()
            && lazy.layout.members.symbol_at(base_slot) == symbol
            && base.as_structured_type().members().is_none()
            && !base.symbol().is_some_and(|s| s.flags().intersects(SymbolFlags::ValueModule))
        {
            match self.get_property_at(base, base_slot) {
                Some(symbol) if self.symbol_is_value(symbol) => return Some(symbol),
                // The slot is filled now, so the full lookup below reads it without instantiating anything again.
                Some(_) => {}
                None => {
                    let key = HashedName::new(name);
                    if !self.may_be_augment_member(key) {
                        return None;
                    }
                    return self.get_augmenting_property_of_object_type(base, key);
                }
            }
        }
        self.get_property_of_type(base, name)
    }

    /// The end of `get_property_of_type_ex` for an object type `t` (a reduced apparent type) with no value member
    /// named `key`: the property of `Function`, `CallableFunction`, `NewableFunction` or `Object` that augments `t`.
    fn get_augmenting_property_of_object_type(
        &mut self,
        t: P<Type>,
        key: HashedName<'_>,
    ) -> Option<P<Symbol>> {
        let function_type = if t == self.any_function_type {
            Some(self.global_function_type)
        } else if !self.signatures_of_structured_type(t, SignatureKind::Call).is_empty() {
            Some(self.global_callable_function_type)
        } else if !self.signatures_of_structured_type(t, SignatureKind::Construct).is_empty() {
            Some(self.global_newable_function_type)
        } else {
            None
        };
        if let Some(function_type) = function_type {
            let symbol = self.get_property_of_object_type_hashed(function_type, key);
            if symbol.is_some() {
                return symbol;
            }
        }
        self.get_property_of_object_type_hashed(self.global_object_type, key)
    }

    // We allow accessing declared members of a class or interface while building its member layout. This
    // means that base classes of a class or interface can access members declared in the class or interface
    // during its resolution without causing a circularity error. Members resolved by this function are
    // eventually propagated into the resolved members of the class or interface.
    // checker.go:19449
    fn get_declared_property_of_resolving_type(
        &mut self,
        t: P<Type>,
        name: &str,
    ) -> Option<P<Symbol>> {
        // Nested resolutions push and pop their own entries, so `i` stays valid across the calls below.
        for i in (0..self.resolving_object_type_stack.len()).rev() {
            if self.resolving_object_type_stack[i].t == t {
                let mut resolved = self.resolving_object_type_stack[i]
                    .resolved_members
                    .as_ref()
                    .and_then(|members| members.get(name));
                if resolved.is_none() {
                    let declared_members = self
                        .resolve_declared_members(get_target_type(t).unwrap())
                        .declared_members
                        .get();
                    if let Some(symbol) = declared_members.and_then(|members| members.lookup(name))
                        && self.is_named_member(symbol, name)
                    {
                        let mapper = self.resolving_object_type_stack[i].mapper;
                        resolved = Some(self.instantiate_symbol(symbol, mapper));
                    } else {
                        for &base_type in self.resolving_object_type_stack[i].base_types {
                            if let Some(symbol) = self.get_property_of_type_ex(
                                base_type, name, true,  /*skipObjectFunctionPropertyAugment*/
                                false, /*includeTypeOnlyMembers*/
                            ) && !is_static_private_identifier_property(symbol)
                            {
                                resolved = Some(symbol);
                                break;
                            }
                        }
                    }
                    if let Some(resolved) = resolved {
                        self.resolving_object_type_stack[i]
                            .resolved_members
                            .get_or_insert_with(|| SymbolTable::with_capacity_value(1))
                            .set(alloc_str(name), resolved);
                    }
                }
                return resolved;
            }
        }
        None
    }

    /// `t` with resolved members, for a loop that looks up many names in `t` with `get_resolved_property` (the
    /// relater's walks over a target's properties): `t` must be a plain object type (its own reduced apparent type)
    /// with resolved members and no module symbol, so that `get_property_of_type` answers from its members alone.
    pub(crate) fn resolved_property_source(&self, t: P<Type>) -> Option<ResolvedPropertySource> {
        if t.flags() != TypeFlags::Object
            || t.object_flags().intersects(ObjectFlags::Mapped)
            || !t.object_flags_lazy().intersects(ObjectFlags::MembersResolved)
            || t.symbol().is_some_and(|s| s.flags().intersects(SymbolFlags::ValueModule))
        {
            return None;
        }
        Some(ResolvedPropertySource { t, epoch: self.members_reset_epoch })
    }

    /// `resolved_property_source` for a `t` that is known to be its own reduced apparent type, which a mapped type
    /// can be too.
    pub(crate) fn resolved_property_source_of_reduced(
        &self,
        t: P<Type>,
    ) -> Option<ResolvedPropertySource> {
        if t.flags() != TypeFlags::Object
            || !t.object_flags_lazy().intersects(ObjectFlags::MembersResolved)
            || t.symbol().is_some_and(|s| s.flags().intersects(SymbolFlags::ValueModule))
        {
            return None;
        }
        Some(ResolvedPropertySource { t, epoch: self.members_reset_epoch })
    }

    /// `get_property_of_type(source.t, name)`: a value member is answered from the members, and no member from the
    /// `Object` and `Function` members alone; anything else (and any lookup after a type's members were reset) takes
    /// the full path.
    #[inline]
    pub(crate) fn get_resolved_property(
        &mut self,
        source: &ResolvedPropertySource,
        name: &str,
    ) -> Option<P<Symbol>> {
        if source.epoch == self.members_reset_epoch {
            let key = HashedName::new(name);
            match self.get_member_hashed(source.t, key) {
                Some(symbol) if symbol.flags().intersects(SymbolFlags::Value) => {
                    return Some(symbol);
                }
                None if !self.may_be_augment_member(key) => return None,
                None => return self.get_augmenting_property_of_object_type(source.t, key),
                Some(_) => {}
            }
        }
        self.get_property_of_type(source.t, name)
    }

    /// `get_property_of_type(target.t, layout_prop.name())`, where `layout_prop` is at `index` in
    /// `get_layout_properties_of_type(target.t)`: that position is the member's layout slot when `target.t` is lazy,
    /// and otherwise `layout_prop` is the member itself (the properties of a plain object type are its members). As in
    /// `get_resolved_property`, a value member is the answer, and no member (an inherited slot whose base has no such
    /// property) leaves only the `Object` and `Function` members to look in, without visiting the slot again.
    #[inline]
    pub(crate) fn get_resolved_property_at(
        &mut self,
        target: &ResolvedPropertySource,
        index: usize,
        layout_prop: P<Symbol>,
    ) -> Option<P<Symbol>> {
        if target.epoch == self.members_reset_epoch {
            let member = if get_lazy_state(target.t).is_some() {
                self.get_property_at(target.t, index)
            } else {
                Some(layout_prop)
            };
            match member {
                Some(member) if member.flags().intersects(SymbolFlags::Value) => {
                    return Some(member);
                }
                None => {
                    let key = HashedName::new(layout_prop.name());
                    if !self.may_be_augment_member(key) {
                        return None;
                    }
                    return self.get_augmenting_property_of_object_type(target.t, key);
                }
                Some(_) => {}
            }
        }
        self.get_property_of_type(target.t, layout_prop.name())
    }

    // Looks up a value member on a non-mapped object type whose members are already resolved,
    // matching getPropertyOfTypeEx(t, name, skipObjectFunctionPropertyAugment, false).
    // Reports false when full lookup is needed (unresolved, mapped, or value-module types,
    // symbols without SymbolFlagsValue, or missing members when Object/Function augmentation applies).
    // checker.go:19567
    /// tsrs: Go's `(symbol, ok)` is `Option<Option<..>>`, the name comes hashed, and a missing member is also answered
    /// when no augment type has the name (`may_be_augment_member`), where the full lookup finds nothing either.
    #[inline]
    #[expect(
        clippy::option_option,
        reason = "The outer option records whether a result is available; the inner option records an absent value."
    )]
    pub(crate) fn get_value_member_of_resolved_object_type(
        &mut self,
        t: P<Type>,
        key: HashedName<'_>,
        skip_object_function_property_augment: bool,
    ) -> Option<Option<P<Symbol>>> {
        if t.flags() != TypeFlags::Object
            || t.object_flags().intersects(ObjectFlags::Mapped)
            || !t.object_flags_lazy().intersects(ObjectFlags::MembersResolved)
            || t.symbol().is_some_and(|s| s.flags().intersects(SymbolFlags::ValueModule))
        {
            return None;
        }
        match self.get_member_hashed(t, key) {
            Some(symbol) if symbol.flags().intersects(SymbolFlags::Value) => Some(Some(symbol)),
            None if skip_object_function_property_augment || !self.may_be_augment_member(key) => {
                Some(None)
            }
            Some(_) | None => None,
        }
    }

    /// `program.get_emit_module_format_of_file(file)`, remembered for the last file: the checker asks it for the
    /// file being checked, per import, export and declaration, and the program answers by hashing the file's path.
    #[inline]
    pub(crate) fn emit_module_format_of_file(&mut self, file: P<SourceFile>) -> ModuleKind {
        if let Some((last, kind)) = self.last_emit_module_format
            && last == file
        {
            return kind;
        }
        let kind = self.program.get_emit_module_format_of_file(file);
        self.last_emit_module_format = Some((file, kind));
        kind
    }

    /// False if `key` is a member of none of the global types `get_property_of_type_worker` looks up a missing
    /// property in (most lookups that miss a type's own members). True until all four are resolved: the filter is
    /// built from their member tables, which do not change after resolution, and asking must not resolve them early.
    /// The base-type cycle resets that make a type resolve its members again drop the filter.
    #[inline]
    pub(crate) fn may_be_augment_member(&mut self, key: HashedName<'_>) -> bool {
        match &self.augment_filter {
            Some(filter) => filter.may_contain(key),
            None => self.build_augment_filter(key),
        }
    }

    #[cold]
    #[inline(never)]
    fn build_augment_filter(&mut self, key: HashedName<'_>) -> bool {
        let types = [
            self.global_function_type,
            self.global_callable_function_type,
            self.global_newable_function_type,
            self.global_object_type,
        ];
        // Until all four are resolved every miss comes back here: test that before reading any of their tables.
        if types.iter().any(|t| {
            t.flags().intersects(TypeFlags::Object)
                && !t.object_flags_lazy().intersects(ObjectFlags::MembersResolved)
        }) {
            return true;
        }
        let mut filter = NameFilter::default();
        for t in types {
            if !t.flags().intersects(TypeFlags::Object) {
                continue; // get_property_of_object_type finds nothing in it
            }
            // A type with a member layout has the names of its layout (all `get_member` can find).
            if let Some(members) = self.resolve_structured_type_members(t).members() {
                filter.add_keys(&members);
            } else if let Some(lazy) = get_lazy_state(t) {
                filter.add_keys(&lazy.layout.members);
            }
        }
        self.augment_filter = Some(filter);
        filter.may_contain(key)
    }

    // Return the type of the given property in the given type, or nil if no such property exists
    // checker.go:19295
    pub fn get_type_of_property_of_type(&mut self, t: P<Type>, name: &str) -> Option<P<Type>> {
        let prop = self.get_property_of_type(t, name);
        if let Some(prop) = prop {
            return Some(self.get_type_of_symbol(prop));
        }
        None
    }

    // checker.go:19303
    #[cfg_attr(feature = "site-counts", track_caller)]
    pub fn get_signatures_of_type(
        &mut self,
        t: P<Type>,
        kind: SignatureKind,
    ) -> &'static [P<Signature>] {
        let t = self.get_reduced_apparent_type(t);
        self.get_signatures_of_structured_type(t, kind)
    }

    // checker.go:19307
    #[cfg_attr(feature = "site-counts", track_caller)]
    pub(crate) fn get_signatures_of_structured_type(
        &mut self,
        t: P<Type>,
        kind: SignatureKind,
    ) -> &'static [P<Signature>] {
        self.signatures_of_structured_type(t, kind)
    }

    // Go's getSignaturesOfStructuredType returns the stored slice; this is it without the copy.
    /// A type with resolved members that is not a mapped or reverse mapped type answers with its resolved
    /// signatures; that path makes no call and saves no registers.
    #[cfg_attr(feature = "site-counts", track_caller)]
    pub(crate) fn signatures_of_structured_type(
        &mut self,
        t: P<Type>,
        kind: SignatureKind,
    ) -> &'static [P<Signature>] {
        if t.flags().intersects(TypeFlags::StructuredType)
            && t.object_flags_lazy().intersects(ObjectFlags::MembersResolved)
            && !t.object_flags().intersects(ObjectFlags::Mapped | ObjectFlags::ReverseMapped)
        {
            let resolved = t.as_structured_type();
            return if kind == SignatureKind::Call {
                resolved.call_signatures()
            } else {
                resolved.construct_signatures()
            };
        }
        self.signatures_of_unresolved_structured_type(t, kind)
    }

    #[cfg_attr(feature = "site-counts", track_caller)]
    #[inline(never)]
    fn signatures_of_unresolved_structured_type(
        &mut self,
        t: P<Type>,
        kind: SignatureKind,
    ) -> &'static [P<Signature>] {
        if !t.flags().intersects(TypeFlags::StructuredType)
            || t.object_flags().intersects(ObjectFlags::Mapped | ObjectFlags::ReverseMapped)
        {
            return &[];
        }
        let resolved = self.resolve_structured_type_members(t);
        if kind == SignatureKind::Call {
            return resolved.call_signatures();
        }
        resolved.construct_signatures()
    }

    // checker.go:19318
    pub fn get_index_infos_of_type(&mut self, t: P<Type>) -> &'static [P<IndexInfo>] {
        let t = self.get_reduced_apparent_type(t);
        self.get_index_infos_of_structured_type(t)
    }

    // checker.go:19322
    pub(crate) fn get_index_infos_of_structured_type(
        &mut self,
        t: P<Type>,
    ) -> &'static [P<IndexInfo>] {
        self.index_infos_of_structured_type(t)
    }

    // Go's getIndexInfosOfStructuredType returns the stored slice; this is it without the copy.
    /// As `signatures_of_structured_type`: resolved members answer without a call.
    pub(crate) fn index_infos_of_structured_type(&mut self, t: P<Type>) -> &'static [P<IndexInfo>] {
        if t.flags().intersects(TypeFlags::StructuredType)
            && t.object_flags_lazy().intersects(ObjectFlags::MembersResolved)
        {
            return t.as_structured_type().index_infos();
        }
        self.index_infos_of_unresolved_structured_type(t)
    }

    #[inline(never)]
    fn index_infos_of_unresolved_structured_type(&mut self, t: P<Type>) -> &'static [P<IndexInfo>] {
        if t.flags().intersects(TypeFlags::StructuredType) {
            if t.object_flags().intersects(ObjectFlags::Mapped)
                && self.mapped_types_without_index_infos.contains(&t)
            {
                return &[];
            }
            if let Some(lazy) = self.get_lazy_mapped_table(t) {
                return self.get_lazy_mapped_type_index_infos(t, &lazy);
            }
            return self.resolve_structured_type_members(t).index_infos();
        }
        &[]
    }

    // Return the indexing info of the given kind in the given type. Creates synthetic union index types when necessary and
    // maps primitive types and type parameters are to their apparent types.
    // checker.go:19331
    pub(crate) fn get_index_info_of_type(
        &mut self,
        t: P<Type>,
        key_type: P<Type>,
    ) -> Option<P<IndexInfo>> {
        let index_infos = self.get_index_infos_of_type(t);
        find_index_info(index_infos, key_type)
    }

    // Return the index type of the given kind in the given type. Creates synthetic union index types when necessary and
    // maps primitive types and type parameters are to their apparent types.
    // checker.go:19337
    pub fn get_index_type_of_type(&mut self, t: P<Type>, key_type: P<Type>) -> Option<P<Type>> {
        let info = self.get_index_info_of_type(t, key_type);
        if let Some(info) = info {
            return info.value_type.get();
        }
        None
    }

    // checker.go:19345
    pub(crate) fn get_index_type_of_type_ex(
        &mut self,
        t: P<Type>,
        key_type: P<Type>,
        default_type: P<Type>,
    ) -> P<Type> {
        if let Some(result) = self.get_index_type_of_type(t, key_type) {
            return result;
        }
        default_type
    }

    // checker.go:19352
    pub(crate) fn get_applicable_index_info(
        &mut self,
        t: P<Type>,
        key_type: P<Type>,
    ) -> Option<P<IndexInfo>> {
        let index_infos = self.get_index_infos_of_type(t);
        self.find_applicable_index_info(index_infos, key_type)
    }

    // checker.go:19356
    pub fn get_applicable_index_info_for_name(
        &mut self,
        t: P<Type>,
        name: &str,
    ) -> Option<P<IndexInfo>> {
        let index_infos = self.get_index_infos_of_type(t);
        // Most types have no index signatures, so avoid creating a literal type for the name.
        if index_infos.is_empty() {
            return None;
        }
        if is_late_bound_name(name) {
            return self.find_applicable_index_info(index_infos, self.es_symbol_type);
        }
        let key_type = self.get_string_literal_type(name);
        self.find_applicable_index_info(index_infos, key_type)
    }

    // checker.go:19363
    pub(crate) fn find_applicable_index_info(
        &mut self,
        index_infos: &[P<IndexInfo>],
        key_type: P<Type>,
    ) -> Option<P<IndexInfo>> {
        // Index signatures for type 'string' are considered only when no other index signatures apply.
        let mut string_index_info: Option<P<IndexInfo>> = None;
        let mut applicable_info: Option<P<IndexInfo>> = None;
        // Value types of all applicable index signatures, collected only when there is more than one.
        // tsrs: Go's nil slice is an empty `SmallVec`, which also leaves up to four on the stack.
        let mut applicable_types: SmallVec<[P<Type>; 4]> = SmallVec::new();
        let mut is_readonly = true;
        for &info in index_infos {
            if info.key_type.get() == Some(self.string_type) {
                string_index_info = Some(info);
            } else if self.is_applicable_index_type(key_type, info.key_type()) {
                match applicable_info {
                    None => applicable_info = Some(info),
                    Some(applicable_info) => {
                        if applicable_types.is_empty() {
                            applicable_types.push(applicable_info.value_type());
                        }
                        applicable_types.push(info.value_type());
                    }
                }
                if !info.is_readonly() {
                    is_readonly = false;
                }
            }
        }
        let Some(applicable_info) = applicable_info else {
            if let Some(string_index_info) = string_index_info
                && self.is_applicable_index_type(key_type, self.string_type)
            {
                return Some(string_index_info);
            }
            return None;
        };
        if applicable_types.is_empty() {
            return Some(applicable_info);
        }
        // When more than one index signature is applicable we create a synthetic IndexInfo. Instead of computing
        // the intersected key type, we just use unknownType for the key type as nothing actually depends on the
        // keyType property of the returned IndexInfo.
        let value_type = self.get_intersection_type(&applicable_types);
        Some(Self::new_index_info(self.unknown_type, value_type, is_readonly, None, &[]))
    }

    // checker.go:19398
    pub(crate) fn is_applicable_index_type(&mut self, source: P<Type>, target: P<Type>) -> bool {
        // A 'string' index signature applies to types assignable to 'string' or 'number', and a 'number' index
        // signature applies to types assignable to 'number', `${number}` and numeric string literal types.
        self.is_type_assignable_to(source, target)
            || target == self.string_type && self.is_type_assignable_to(source, self.number_type)
            || target == self.number_type
                && (source == self.numeric_string_type
                    || source.flags().intersects(TypeFlags::StringLiteral)
                        && jsnum::is_numeric_literal_name(get_string_literal_value(source)))
    }

    // checker.go:19406
    #[cfg_attr(feature = "site-counts", track_caller)]
    #[inline]
    pub(crate) fn resolve_structured_type_members(
        &mut self,
        t: P<Type>,
    ) -> &'static StructuredType {
        #[cfg(feature = "site-counts")]
        if !t.object_flags_lazy().intersects(ObjectFlags::MembersResolved) {
            // Exclusive symbol/signature counts created by this resolution, attributed to the code that asked for it.
            thread_local! { static NESTED: std::cell::RefCell<Vec<u64>> = const { std::cell::RefCell::new(Vec::new()) }; }
            let label = if t.object_flags().intersects(ObjectFlags::Reference)
                && t.target().is_some_and(|s| s.object_flags().intersects(ObjectFlags::Tuple))
            {
                "tuple"
            } else if t.object_flags().intersects(ObjectFlags::Mapped) {
                if Self::is_mapped_type_with_keyof_constraint_declaration(t) {
                    if self.lazy_mapped_tables.get(&t).is_some() {
                        "mapped:keyof-lazy"
                    } else {
                        let mapped_type = t.as_mapped_type().target.get().unwrap_or(t);
                        let modifiers = self.get_modifiers_type_from_mapped_type(t);
                        let modifiers = self.get_apparent_type(modifiers);
                        if self.get_name_type_from_mapped_type(mapped_type).is_some() {
                            "mapped:keyof-as"
                        } else if modifiers.flags().intersects(TypeFlags::Intersection) {
                            "mapped:keyof-intersection"
                        } else if modifiers.flags().intersects(TypeFlags::Object) {
                            "mapped:keyof-object"
                        } else {
                            "mapped:keyof-other"
                        }
                    }
                } else {
                    "mapped:other"
                }
            } else {
                type_kind_label(t.flags(), t.object_flags())
            };
            let before = self.symbol_count as u64 + self.signature_count as u64;
            NESTED.with(|n| n.borrow_mut().push(0));
            let r = self.resolve_structured_type_members_worker(t);
            let inner = NESTED.with(|n| n.borrow_mut().pop().unwrap());
            let delta = self.symbol_count as u64 + self.signature_count as u64 - before;
            NESTED.with(|n| {
                if let Some(parent) = n.borrow_mut().last_mut() {
                    *parent += delta;
                }
            });
            crate::sitecount::hit("first-resolve", label);
            for _ in 0..(delta - inner) {
                crate::sitecount::hit("first-resolve-created", label);
            }
            return r;
        }
        if t.object_flags_lazy().intersects(ObjectFlags::MembersResolved) {
            return t.as_structured_type();
        }
        self.resolve_structured_type_members_worker(t)
    }

    #[cfg_attr(feature = "site-counts", track_caller)]
    #[inline(never)]
    fn resolve_structured_type_members_worker(&mut self, t: P<Type>) -> &'static StructuredType {
        if !t.object_flags_lazy().intersects(ObjectFlags::MembersResolved) {
            self.note_layout_part_resolution(t);
            self.members_resolving += 1;
            if t.flags().intersects(TypeFlags::Object) {
                if t.object_flags()
                    .intersects(ObjectFlags::ClassOrInterface | ObjectFlags::Reference)
                {
                    self.resolve_object_type_members(t);
                } else if t.object_flags().intersects(ObjectFlags::ReverseMapped) {
                    self.resolve_reverse_mapped_type_members(t);
                } else if t.object_flags().intersects(ObjectFlags::Anonymous) {
                    self.resolve_anonymous_type_members(t);
                } else if t.object_flags().intersects(ObjectFlags::Mapped) {
                    self.resolve_mapped_type_members(t);
                } else {
                    panic!("Unhandled case in resolveStructuredTypeMembers");
                }
            } else if t.flags().intersects(TypeFlags::Union) {
                self.resolve_union_type_members(t);
            } else if t.flags().intersects(TypeFlags::Intersection) {
                self.resolve_intersection_type_members(t);
            } else {
                panic!("Unhandled case in resolveStructuredTypeMembers");
            }
            self.end_members_resolving();
        }
        t.as_structured_type()
    }

    // checker.go:19450
    fn resolve_object_type_members(&mut self, t: P<Type>) {
        let mut mapper: Option<P<TypeMapper>> = None;
        let mut type_parameters: &'static [P<Type>] = &[];
        let mut type_arguments: &'static [P<Type>] = &[];
        let mut call_signatures: Vec<P<Signature>>;
        let mut construct_signatures: Vec<P<Signature>>;
        let mut index_infos: Vec<P<IndexInfo>>;
        let source = get_target_type(t).unwrap();
        if t.object_flags().intersects(ObjectFlags::Reference) {
            type_parameters = source.as_interface_type().all_type_parameters.get();
            type_arguments = self.get_type_arguments(t);
            if type_arguments.len() + 1 == type_parameters.len() {
                type_arguments = alloc_vec([type_arguments, &[t]].concat());
            }
        }
        let resolved = self.resolve_declared_members(source);
        if type_parameters == type_arguments {
            call_signatures = resolved.declared_call_signatures.get().to_vec();
            construct_signatures = resolved.declared_construct_signatures.get().to_vec();
            index_infos = resolved.declared_index_infos.get().to_vec();
        } else {
            let m = new_type_mapper(type_parameters, type_arguments);
            mapper = Some(m);
            call_signatures =
                self.instantiate_signatures(resolved.declared_call_signatures.get(), m);
            construct_signatures =
                self.instantiate_signatures(resolved.declared_construct_signatures.get(), m);
            index_infos = self.instantiate_index_infos(resolved.declared_index_infos.get(), m);
        }
        let base_types = self.get_base_types(source);
        // Declared members are available while the base types are instantiated,
        // as their type arguments can refer back to this type.
        self.resolving_object_type_stack.push(ResolvingObjectType {
            t,
            mapper,
            base_types: &[],
            resolved_members: None,
        });
        let mut instantiated_base_types = base_types;
        let this_argument = type_arguments.last().copied();
        if !base_types.is_empty() && this_argument.is_some() {
            let mut instantiated = Vec::with_capacity(base_types.len());
            for &base_type in base_types {
                let base_type = self.instantiate_type(base_type, mapper);
                instantiated.push(self.get_type_with_this_argument(
                    base_type,
                    this_argument,
                    false, /*needsApparentType*/
                ));
            }
            instantiated_base_types = alloc_vec(instantiated);
        }
        self.resolving_object_type_stack.last_mut().unwrap().base_types = instantiated_base_types;
        // Member layout must be computed before inherited signatures, which may circularly depend on it
        let layout = self.get_member_layout(t, instantiated_base_types);
        for &instantiated_base_type in instantiated_base_types {
            call_signatures.extend_from_slice(
                self.get_signatures_of_type(instantiated_base_type, SignatureKind::Call),
            );
            construct_signatures.extend_from_slice(
                self.get_signatures_of_type(instantiated_base_type, SignatureKind::Construct),
            );
            let inherited_index_infos: &[P<IndexInfo>] = if instantiated_base_type == self.any_type
            {
                std::slice::from_ref(&self.any_base_type_index_info)
            } else {
                self.get_index_infos_of_type(instantiated_base_type)
            };
            let filtered: Vec<P<IndexInfo>> = inherited_index_infos
                .iter()
                .copied()
                .filter(|info| find_index_info(&index_infos, info.key_type()).is_none())
                .collect();
            index_infos.extend(filtered);
        }
        self.set_structured_type_members(
            t,
            None,
            &call_signatures,
            &construct_signatures,
            &index_infos,
        );
        let lazy_state = P::new(LazyState {
            layout,
            mapper: MapperCell::new(mapper),
            base_types: ThinSlice::new(instantiated_base_types),
            properties_resolved: tsrs_core::sharedgraph::OvCell::default(),
            slots: tsrs_core::sharedgraph::OvOptionThinSliceCell::default(),
        });
        t.as_type_reference().lazy.set(Some(lazy_state));
        self.propagate_resolved_declared_members();
        self.resolving_object_type_stack.pop();
    }

    // Propagate members resolved by getDeclaredPropertyOfResolvingType
    // checker.go:19681
    fn propagate_resolved_declared_members(&mut self) {
        let r = self.resolving_object_type_stack.last_mut().unwrap();
        let Some(resolved_members) = r.resolved_members.take() else {
            return;
        };
        let lazy = get_lazy_state(r.t).unwrap();
        for symbol in resolved_members.values() {
            if let Some(index) = lazy.layout.members.index_of_hashed(HashedName::new(symbol.name()))
            {
                lazy.get_slots()[index].set(Some(symbol));
            }
        }
    }

    // checker.go:19619
    fn get_member_layout(&mut self, t: P<Type>, base_types: &[P<Type>]) -> P<MemberLayout> {
        if !t.object_flags().intersects(ObjectFlags::Reference) {
            return self.create_member_layout(t, base_types);
        }
        let source = get_target_type(t).unwrap();
        let key = self.get_member_layout_key(source, base_types);
        if let Some(layout) = self.member_layout_cache.get(&key) {
            return layout;
        }
        let layout = if base_types.iter().any(|&b| Self::get_layout_base_mapped_type(b).is_some())
            && self.members_resolving == 1
            && self.member_tables_resolving == 0
        {
            self.create_member_layout_of_layout_bases(source, base_types)
        } else {
            self.create_member_layout(source, base_types)
        };
        self.member_layout_cache.insert(key, layout);
        layout
    }

    /// tsrs: `create_member_layout(source, base_types)` with each base that repeats the shape of a base listed earlier
    /// replaced by that one (`get_layout_base_types`), shared by the layouts with the same replacements. The caller
    /// also keeps it under its own key, so a later lookup with these bases finds it as Go would, without listing them.
    /// The shared layouts are kept apart from `member_layout_cache`, where the key of a type whose base is an exemplar
    /// itself can hold a layout created from the exemplar's members before they were final (its template can read
    /// such a type while the exemplar is listed).
    fn create_member_layout_of_layout_bases(
        &mut self,
        source: P<Type>,
        base_types: &[P<Type>],
    ) -> P<MemberLayout> {
        let substituted = self.get_layout_base_types(base_types);
        if substituted[..] == *base_types {
            return self.create_member_layout(source, base_types);
        }
        let key = self.get_member_layout_key(source, &substituted);
        if let Some(&layout) = self.layout_base_exemplar_layouts.get(&key) {
            return layout;
        }
        let layout = self.create_member_layout(source, &substituted);
        self.layout_base_exemplar_layouts.insert(key, layout);
        layout
    }

    // tsrs: an interface that extends an alias of a mapped type, or of an intersection led by one (vitest's
    // `interface Assertion<T> extends VitestAssertion<Chai.Assertion, T>`, where `VitestAssertion<A, T> =
    // { [K in keyof A]: ... } & ((type: string) => Assertion)`), gets a new base type, and in Go a new member layout,
    // for every type argument: the layout key holds the base's type id, and creating the layout lists the base's
    // properties, which builds every member of the mapped type. When the mapped type's keys come from the same
    // object type as those of a base listed before, the two bases have the same property names, flags,
    // declarations and order, and the earlier base stands in for this one in the layout (whose members are only
    // read for those; a member of this type is still looked up in its own base, `get_property_at`).
    //
    // Checking is order-dependent, so the reuse path computes nothing of its own. The exemplar is found from facts
    // already known (`find_layout_base_exemplar`, which only reads); a base without one is listed exactly as Go lists
    // it. With one, the listing starts as Go's does and the base is checked as it goes (`match_layout_base_exemplar`):
    // Go's listing first computes the modifiers type, apparent type and constraint (they count instantiations), then
    // creates symbols and nothing else, since the key literal types, the template type and the modifiers type's
    // members all exist once the exemplar was listed. The first three are computed, in Go's order, and the symbols
    // only when something reads this base's properties. If a step shows the base differs, its listing continues from
    // there as in Go.
    //
    // That holds only when both bases are listed from member tables that are final. So nothing happens here unless
    // this type's own member resolution is the only work on members in progress: no other type's members are being
    // resolved, nor a lazy mapped-type member (`members_resolving` is one), nor base types, declared members or a
    // symbol's member table (`member_tables_resolving`). While one is, a table can be read before it is final:
    // members resolved during base types are reset at its end, an anonymous or mapped type shows empty members first,
    // declared members show before their index infos, a symbol's early-bound members before its late-bound ones. A
    // base listed meanwhile can read such a table (through a type literal whose index signature reads the interface,
    // or a computed property name): Go lists it then and keeps what it listed, but an exemplar listed then would stand
    // for bases listed once the table is final, and a base replaced then would resolve its members later, from the
    // final table. (The properties and reduction of a union or intersection are stored once, complete.)
    //
    // The parts of a base that the exemplar key names by identity are the same types in both bases, read in the same
    // state. The parts it names by declaration (its mapped type, its instantiated type literals) are resolved from
    // final tables in a replaced base, so they must have been in the exemplar too. A base is neither replaced nor
    // recorded when one of them was resolved before its listing or the exemplar check (`is_layout_base_unresolved`),
    // and the listing watches them from its first step (`note_layout_part_resolution`): it can open windows of its
    // own, and a part resolved in one keeps what it read, as a type literal instantiated while its declared type is
    // being resolved keeps no members. A base is recorded only when its listing resolved each part outside any.
    fn get_layout_base_types(&mut self, base_types: &[P<Type>]) -> Vec<P<Type>> {
        // createMemberLayout's order; `get_member_layout_key` has resolved the reference bases.
        let mut result = Vec::with_capacity(base_types.len());
        for &base_type in base_types {
            if base_type
                .object_flags()
                .intersects(ObjectFlags::Reference | ObjectFlags::ClassOrInterface)
            {
                self.resolve_structured_type_members(base_type);
                result.push(base_type);
                continue;
            }
            if !self.is_layout_base_unresolved(base_type) {
                self.get_properties_of_type(base_type);
                result.push(base_type);
                continue;
            }
            self.set_layout_listing_parts(base_type);
            self.layout_listing_tainted = false;
            if let Some(exemplar) = self.find_layout_base_exemplar(base_type)
                && self.match_layout_base_exemplar(base_type, exemplar)
            {
                self.layout_listing_parts.clear();
                result.push(exemplar);
                continue;
            }
            self.get_properties_of_type(base_type);
            self.layout_listing_parts.clear();
            if !self.layout_listing_tainted {
                self.add_layout_base_exemplar(base_type);
            }
            result.push(base_type);
        }
        result
    }

    /// The parts of `base_type` that `get_layout_base_exemplar_key` names by declaration: its mapped type and its
    /// instantiated type literal constituents (`note_layout_part_resolution` watches them while it is listed).
    fn set_layout_listing_parts(&mut self, base_type: P<Type>) {
        self.layout_listing_parts.clear();
        self.layout_listing_parts.push(Self::get_layout_base_mapped_type(base_type).unwrap());
        if base_type.flags().intersects(TypeFlags::Intersection) {
            for &t in &base_type.types()[1..] {
                if Self::get_layout_base_type_literal_target(t).is_some_and(|target| target != t) {
                    self.layout_listing_parts.push(t);
                }
            }
        }
    }

    /// tsrs: called as the members of `t` start to be resolved, or one of them or its index infos to be looked up
    /// lazily (`--fast`). While `get_layout_base_types` lists a base, this marks the listing when `t` is one of the
    /// base's parts it watches and other work on members is in progress (the listing itself runs with
    /// `members_resolving` at one): the part may read a table that is not final, and the base is not recorded.
    #[inline]
    pub(crate) fn note_layout_part_resolution(&mut self, t: P<Type>) {
        if !self.layout_listing_parts.is_empty()
            && (self.members_resolving != 1 || self.member_tables_resolving != 0)
            && self.layout_listing_parts.contains(&t)
        {
            self.layout_listing_tainted = true;
        }
    }

    /// The mapped type of a base `get_layout_base_types` may replace: the base itself or the first constituent of an
    /// intersection with no other mapped constituent, an instantiated `{ [P in keyof T]: X }` without an `as` clause.
    fn get_layout_base_mapped_type(base_type: P<Type>) -> Option<P<Type>> {
        let mapped = if base_type.flags().intersects(TypeFlags::Intersection) {
            let types = base_type.types();
            if types[1..].iter().any(|t| t.object_flags().intersects(ObjectFlags::Mapped)) {
                return None;
            }
            types[0]
        } else {
            base_type
        };
        if !mapped.flags().intersects(TypeFlags::Object)
            || !mapped.object_flags().intersects(ObjectFlags::Mapped)
            || mapped.as_mapped_type().target.get().is_none()
            || mapped
                .as_mapped_type()
                .declaration
                .get()
                .unwrap()
                .as_mapped_type_node()
                .name_type
                .is_some()
            || !Self::is_mapped_type_with_keyof_constraint_declaration(mapped)
        {
            return None;
        }
        Some(mapped)
    }

    fn get_layout_base_exemplar_key(
        base_type: P<Type>,
        mapped: P<Type>,
        modifiers_type: P<Type>,
    ) -> CacheHashKey {
        let mut b = KeyBuilder::default();
        b.write_type(mapped.as_mapped_type().target.get().unwrap());
        b.write_type(modifiers_type);
        if base_type.flags().intersects(TypeFlags::Intersection) {
            let types = base_type.types();
            b.write_byte(b'&');
            b.write_usize(types.len());
            for &t in &types[1..] {
                if let Some(target) = Self::get_layout_base_type_literal_target(t) {
                    b.write_byte(b'~');
                    b.write_type(target);
                } else {
                    b.write_type(t);
                }
            }
        }
        b.hash()
    }

    /// The declared type of a type literal (vitest 5's `(type: string) => Assertion<R, T>`), instantiated or not:
    /// all its instantiations have the declared type's properties, and the exemplar test makes sure resolving them
    /// creates no types.
    fn get_layout_base_type_literal_target(t: P<Type>) -> Option<P<Type>> {
        if !t.flags().intersects(TypeFlags::Object)
            || t.object_flags() & (ObjectFlags::Anonymous | ObjectFlags::ReverseMapped)
                != ObjectFlags::Anonymous
            || !t.symbol().is_some_and(|s| s.flags().intersects(SymbolFlags::TypeLiteral))
        {
            return None;
        }
        Some(t.as_object_type().target.get().unwrap_or(t))
    }

    /// The base recorded for `base_type`'s shape (`get_layout_base_exemplar_key`), found without computing anything
    /// (this only reads, hence `&self`): the modifiers type must be known already (`get_known_modifiers_type`), and an
    /// intersection must not have been reduced (its listing would start with its apparent type). It is a candidate
    /// until `match_layout_base_exemplar` confirms it.
    fn find_layout_base_exemplar(&self, base_type: P<Type>) -> Option<P<Type>> {
        if self.layout_base_exemplars.is_empty() {
            return None;
        }
        let mapped = Self::get_layout_base_mapped_type(base_type)?;
        if base_type.flags().intersects(TypeFlags::Intersection)
            && base_type.object_flags_lazy().intersects(ObjectFlags::IsNeverIntersectionComputed)
        {
            return None;
        }
        let modifiers_type = self.get_known_modifiers_type(mapped)?;
        let key = Self::get_layout_base_exemplar_key(base_type, mapped, modifiers_type);
        self.layout_base_exemplars.get(&key).copied()
    }

    /// The modifiers type of `mapped` if it is known without computing anything: computed before, or else what its
    /// `keyof` operand's type maps to, when that type was resolved before (for another instantiation of the same
    /// declaration) and is a type parameter the mapper maps by lookup alone (vitest's `A`, mapped to the same
    /// `Chai.Assertion` in every `Assertion<T>`) or a type without type variables. `get_modifiers_type_from_mapped_type`
    /// instantiates that type with the mapper, which for these does the same lookup.
    fn get_known_modifiers_type(&self, mapped: P<Type>) -> Option<P<Type>> {
        let m = mapped.as_mapped_type();
        if let Some(modifiers_type) = m.modifiers_type.get() {
            return Some(modifiers_type);
        }
        let node = Self::get_constraint_declaration_for_mapped_type(mapped)?.type_node()?;
        if node.kind() != Kind::TypeReference {
            return None;
        }
        let operand = self.type_node_links.try_get(node)?.resolved_type.get()?;
        if operand.flags().intersects(TypeFlags::TypeParameter) {
            return m.mapper.get()?.map_known(get_non_distributed_type_parameter(operand)?);
        }
        let flags = operand.object_flags_lazy();
        (operand.flags().intersects(TypeFlags::Object)
            && flags.intersects(ObjectFlags::CouldContainTypeVariablesComputed)
            && !flags.intersects(ObjectFlags::CouldContainTypeVariables)
            && operand.alias().is_none())
        .then_some(operand)
    }

    /// Whether `exemplar` stands for `base_type`, checked while doing what Go's listing of the base does first, in its
    /// order: for an intersection, `getReducedType` marks it reduced and reads its first constituent's modifiers type
    /// (`isMappingOfSameObjectType`), then `somePropertyReducesToNever`, like the listing of a mapped base, gets the
    /// mapped type's reduced apparent type, and resolving it starts with its constraint. The match needs the exemplar's
    /// modifiers type (whose members its listing read in full, so its `keyof` reads nothing more), the mapped type as
    /// its own apparent type, the exemplar's constraint, and none of the base's parts resolved meanwhile or resolved
    /// while other work on members was in progress. On a mismatch the intersection's reduction is finished and the
    /// caller lists the base: both continue where Go's listing is.
    fn match_layout_base_exemplar(&mut self, base_type: P<Type>, exemplar: P<Type>) -> bool {
        let mapped = Self::get_layout_base_mapped_type(base_type).unwrap();
        let exemplar_mapped = Self::get_layout_base_mapped_type(exemplar).unwrap();
        let exemplar_modifiers_type = exemplar_mapped.as_mapped_type().modifiers_type.get();
        let same_modifiers_type = |mapped: P<Type>| {
            mapped.as_mapped_type().modifiers_type.get() == exemplar_modifiers_type
        };
        if base_type.flags().intersects(TypeFlags::Intersection) {
            let mapping_of_same_object_type = self.start_never_intersection_reduction(base_type);
            let matched = !mapping_of_same_object_type
                && same_modifiers_type(mapped)
                && self.is_layout_listing_clean(base_type)
                && self.match_layout_base_mapped_type(base_type, mapped, exemplar_mapped);
            if !matched {
                self.finish_never_intersection_reduction(base_type, mapping_of_same_object_type);
                return false;
            }
        } else if !self.match_layout_base_mapped_type(base_type, mapped, exemplar_mapped) {
            return false;
        }
        // Go has resolved the mapped type's members by now: its index infos are those of the exemplar's. Go has
        // also reduced the intersection, finding no name in two constituents, as in the exemplar.
        self.mapped_types_without_index_infos.insert(mapped);
        true
    }

    /// `match_layout_base_exemplar`'s steps on the mapped type: its reduced apparent type (which reads the modifiers
    /// type of a homomorphic one), then its constraint.
    fn match_layout_base_mapped_type(
        &mut self,
        base_type: P<Type>,
        mapped: P<Type>,
        exemplar_mapped: P<Type>,
    ) -> bool {
        self.get_reduced_apparent_type(mapped) == mapped
            && mapped.as_mapped_type().modifiers_type.get()
                == exemplar_mapped.as_mapped_type().modifiers_type.get()
            && self.is_layout_listing_clean(base_type)
            && exemplar_mapped.as_mapped_type().constraint_type.get()
                == Some(self.get_constraint_type_from_mapped_type(mapped))
            && self.is_layout_listing_clean(base_type)
    }

    /// No part of the base being listed was resolved before (`is_layout_base_unresolved`), nor while other work on
    /// members was in progress (`note_layout_part_resolution`).
    fn is_layout_listing_clean(&self, base_type: P<Type>) -> bool {
        !self.layout_listing_tainted && self.is_layout_base_unresolved(base_type)
    }

    /// Records a base whose properties were just listed as the exemplar for its shape, if it has one: the mapped
    /// type's members were resolved in full from an object modifiers type without type variables, with no index
    /// infos, and the base's properties are its constituents' own (no name occurs in two of them).
    fn add_layout_base_exemplar(&mut self, base_type: P<Type>) {
        let Some(mapped) = Self::get_layout_base_mapped_type(base_type) else {
            return;
        };
        let resolved = mapped.as_structured_type();
        if !mapped.object_flags_lazy().intersects(ObjectFlags::MembersResolved)
            || resolved.members().is_none()
            || !resolved.index_infos().is_empty()
            || self.get_reduced_apparent_type(mapped) != mapped
            || self.get_reduced_apparent_type(base_type) != base_type
        {
            return;
        }
        let modifiers_type = self.get_modifiers_type_from_mapped_type(mapped);
        if !modifiers_type.flags().intersects(TypeFlags::Object)
            || self.could_contain_type_variables(modifiers_type)
            || !self.get_index_infos_of_type(modifiers_type).is_empty()
        {
            return;
        }
        if base_type.flags().intersects(TypeFlags::Intersection) {
            // `somePropertyReducesToNever` (checker.go:22669) only combines a name found in more than one constituent,
            // so an intersection where no name is does not reduce to never, nor do its replacements, whose constituents
            // have the same names. The flags of the listed properties cannot tell: a property merged from instantiations
            // of one declaration with identical types, or from methods, is not a `SyntheticProperty`. The listing has
            // each name once, so it is as long as the constituents' own listings together exactly when none repeats.
            let Some(props) = base_type.as_union_or_intersection_type().resolved_properties()
            else {
                return;
            };
            let mut constituent_props = 0;
            for &t in base_type.types() {
                constituent_props += self.get_properties_of_type(t).len();
            }
            if constituent_props != props.len() {
                return;
            }
            // A type literal stands for its other instantiations, which this base's replacements resolve later than
            // Go would (for their signatures): only when that instantiates and creates nothing, i.e. its declared
            // type has no index infos and no generic signatures. This instantiation must also have all of the
            // declared type's members (one resolved while its declared type was being resolved has none).
            for &t in &base_type.types()[1..] {
                let Some(target) = Self::get_layout_base_type_literal_target(t) else {
                    continue;
                };
                if !target.object_flags_lazy().intersects(ObjectFlags::MembersResolved)
                    || !t.object_flags_lazy().intersects(ObjectFlags::MembersResolved)
                {
                    return;
                }
                let resolved = target.as_structured_type();
                if !resolved.index_infos().is_empty()
                    || resolved.signatures().iter().any(|s| !s.type_parameters().is_empty())
                    || t.as_structured_type().properties().len() != resolved.properties().len()
                    || t.as_structured_type().signatures().len() != resolved.signatures().len()
                {
                    return;
                }
            }
        }
        let key = Self::get_layout_base_exemplar_key(base_type, mapped, modifiers_type);
        self.layout_base_exemplars.entry(key).or_insert(base_type);
    }

    /// Whether nothing has been read yet of the parts of `base_type` that `get_layout_base_exemplar_key` names by
    /// declaration (`get_layout_base_types`): its mapped type's members are not resolved, nor looked up lazily
    /// (`--fast`; the table keeps the index infos it read), and no instantiated type literal constituent's members are
    /// resolved (under `--fast`, reducing the intersection resolves those and can leave the mapped type untouched).
    fn is_layout_base_unresolved(&self, base_type: P<Type>) -> bool {
        let Some(mapped) = Self::get_layout_base_mapped_type(base_type) else {
            return false;
        };
        if mapped.object_flags_lazy().intersects(ObjectFlags::MembersResolved)
            || self.lazy_mapped_tables.get(&mapped).is_some()
        {
            return false;
        }
        !base_type.flags().intersects(TypeFlags::Intersection)
            || base_type.types()[1..].iter().all(|&t| {
                Self::get_layout_base_type_literal_target(t).is_none_or(|target| target == t)
                    || !t.object_flags_lazy().intersects(ObjectFlags::MembersResolved)
            })
    }

    /// Members were reset: the exemplars and what they told of the mapped types they replaced are dropped, as the
    /// other memos over members are. None was listed from members a reset can change (`get_layout_base_types` does
    /// nothing while base types are being resolved); this keeps a stale one from outliving the reset if that changes.
    fn forget_layout_base_exemplars(&mut self) {
        self.layout_base_exemplars.clear();
        self.layout_base_exemplar_layouts.clear();
        self.mapped_types_without_index_infos.clear();
    }

    // checker.go:19636
    fn get_member_layout_key(&mut self, t: P<Type>, base_types: &[P<Type>]) -> CacheHashKey {
        let mut b = KeyBuilder::default();
        b.reserve(20 + 5 * base_types.len());
        b.write_type(t);
        // Late binding may add new declared members, so include the declared member count in the key
        b.write_usize(t.as_interface_type().declared_members.get().map_or(0, |m| m.len()));
        b.write_usize(base_types.len());
        for &base_type in base_types {
            if base_type.object_flags().intersects(ObjectFlags::Reference) {
                self.resolve_structured_type_members(base_type);
                b.write_byte(b'+');
                b.write_uint32(base_type.as_type_reference().lazy.get().unwrap().layout.id);
            } else {
                b.write_byte(b'-');
                b.write_type(base_type);
            }
        }
        b.hash()
    }

    // checker.go:19656
    fn create_member_layout(&mut self, t: P<Type>, base_types: &[P<Type>]) -> P<MemberLayout> {
        // Reuse self.layout_members, self.layout_base_indices and self.layout_base_slots to avoid repeated allocations
        let layout_members = std::mem::take(&mut self.layout_members);
        let mut layout_base_indices = std::mem::take(&mut self.layout_base_indices);
        let mut base_slots = std::mem::take(&mut self.layout_base_slots);
        let mut has_layout_base = false;
        let mut add_member = |symbol: P<Symbol>, base_index: i32, base_slot: u16| {
            if layout_members.insert_if_absent(symbol.name(), symbol).is_ok() {
                layout_base_indices.push(base_index);
                base_slots.push(base_slot);
            }
        };
        // Add declared members
        if let Some(declared_members) = t.as_interface_type().declared_members.get() {
            for (id, symbol) in declared_members.entries() {
                if self.is_named_member(symbol, id) {
                    add_member(symbol, -1, u16::MAX);
                }
            }
        }
        // Add inherited members
        for (base_index, &base_type) in base_types.iter().enumerate() {
            if base_type
                .object_flags()
                .intersects(ObjectFlags::Reference | ObjectFlags::ClassOrInterface)
            {
                self.resolve_structured_type_members(base_type);
                has_layout_base = true;
                let base_members =
                    &base_type.as_type_reference().lazy.get().unwrap().layout.members;
                for i in 0..base_members.len() {
                    let symbol = base_members.symbol_at(i);
                    if !is_static_private_identifier_property(symbol) {
                        add_member(symbol, base_index as i32, u16::try_from(i).unwrap_or(u16::MAX));
                    }
                }
            } else {
                for &symbol in self.get_properties_of_type(base_type) {
                    if !is_static_private_identifier_property(symbol) {
                        add_member(symbol, base_index as i32, u16::MAX);
                    }
                }
            }
        }
        let layout = P::new(MemberLayout {
            id: self.member_layout_count,
            members: layout_members.clone_value(),
            base_indices: ThinSlice::new(alloc_slice(&layout_base_indices)),
            base_slots: if has_layout_base {
                ThinSlice::new(alloc_slice(&base_slots))
            } else {
                ThinSlice::default()
            },
            layout_properties: tsrs_core::sharedgraph::OvOptionThinSliceCell::default(),
        });
        self.member_layout_count += 1;
        layout_members.clear();
        layout_base_indices.clear();
        base_slots.clear();
        self.layout_members = layout_members;
        self.layout_base_indices = layout_base_indices;
        self.layout_base_slots = base_slots;
        layout
    }
}

// checker.go:19499
pub(crate) fn find_index_info(
    index_infos: &[P<IndexInfo>],
    key_type: P<Type>,
) -> Option<P<IndexInfo>> {
    if let Some(result) = index_infos.iter().find_map(|&info| {
        if info.key_type.get() == Some(key_type) { Some(Some(info)) } else { None }
    }) {
        return result;
    }
    None
}

// #64526 (behind `Checker::lazy_members`): member lookups on a `{ [P in keyof T]: X }` mapped type that has not been
// resolved go through its lazy mapped table.
impl Checker {
    #[cfg_attr(feature = "site-counts", track_caller)]
    pub(crate) fn get_member_of_structured_type(
        &mut self,
        t: P<Type>,
        name: &str,
    ) -> Option<P<Symbol>> {
        if t.object_flags_lazy().intersects(ObjectFlags::MembersResolved) {
            return self.get_member(t, name);
        }
        self.get_member_of_unresolved_structured_type(t, name)
    }

    #[cfg_attr(feature = "site-counts", track_caller)]
    fn get_member_of_unresolved_structured_type(
        &mut self,
        t: P<Type>,
        name: &str,
    ) -> Option<P<Symbol>> {
        if t.object_flags().intersects(ObjectFlags::Mapped)
            && !is_reserved_member_name(name)
            && let Some(lazy) = self.get_lazy_mapped_table(t)
            && let Some(member) = self.get_lazy_mapped_type_member(t, &lazy, name)
        {
            return member;
        }
        self.resolve_structured_type_members(t);
        self.get_member(t, name)
    }
}

impl Checker {
    // checker.go:19508
    pub fn get_base_types(&mut self, t: P<Type>) -> &'static [P<Type>] {
        if !t.object_flags().intersects(ObjectFlags::ClassOrInterface | ObjectFlags::Tuple) {
            return &[];
        }
        let data = t.as_interface_type();
        if !data.base_types_resolved.get() {
            if !self.push_type_resolution(t.into(), TypeSystemPropertyName::ResolvedBaseTypes) {
                return data.resolved_base_types.get();
            }
            self.member_tables_resolving += 1;
            let canonical = !tsrs_core::compat::go_compatible_history();
            if canonical {
                self.base_types_depth += 1;
                self.base_types_resolved_log.push(t);
            }
            let symbol = t.symbol();
            if t.object_flags().intersects(ObjectFlags::Tuple) {
                let base = self.get_tuple_base_type(t);
                data.resolved_base_types.set(alloc_vec(vec![base]));
            } else if symbol
                .unwrap()
                .flags()
                .intersects(SymbolFlags::Class | SymbolFlags::Interface)
            {
                let symbol = symbol.unwrap();
                if symbol.flags().intersects(SymbolFlags::Class) {
                    self.resolve_base_types_of_class(t);
                }
                if symbol.flags().intersects(SymbolFlags::Interface) {
                    self.resolve_base_types_of_interface(t);
                }
            } else {
                panic!("Unhandled case in getBaseTypes");
            }
            // Go: `t.symbol.Declarations != nil`; a nil and an empty declaration list both iterate nothing.
            self.member_tables_resolving -= 1;
            if !self.pop_type_resolution() {
                if canonical {
                    self.base_types_circular.push(t);
                }
                let declarations = t.symbol().unwrap().declarations();
                for &declaration in declarations {
                    if is_class_declaration(declaration) || is_interface_declaration(declaration) {
                        self.report_circular_base_type(declaration, t);
                    }
                }
            }
            // In general, base type resolution always precedes member resolution. However, it is possible
            // for resolution of type parameter defaults to cause circularity errors, possibly leaving
            // members partially resolved. Here we ensure any such partial resolution is reset.
            // See https://github.com/microsoft/TypeScript/issues/16861 for an example.
            let flags = t.object_flags.get_lazy();
            t.object_flags.set(flags & !(ObjectFlags::MembersResolved | ObjectFlags::WeakTypeMemo));
            // Nearly always the members are not resolved yet, and nothing is reset.
            if flags.intersects(ObjectFlags::MembersResolved) {
                self.forget_indexed_access_memo();
                self.forget_layout_base_exemplars();
                self.members_reset_epoch += 1;
                self.augment_filter = None; // t may be one of the filter's four types: its members are resolved again
            }
            data.base_types_resolved.set(true);
            if canonical {
                self.base_types_depth -= 1;
                if self.base_types_depth == 0 {
                    self.canonicalize_base_type_cycles(t);
                }
            }
        }
        data.resolved_base_types.get()
    }

    // Go resolves a cycle of base types (`interface A extends B`, `interface B extends A`) from whichever member a
    // checker asks about first: that member drops its edge into the cycle (TS2310) and the others keep theirs, so the
    // inherited members, and the diagnostics that follow from them, depend on what the checker resolved before
    // (notes/fix-history-dependent-diagnostics.md). By default tsrs enters every cycle of interfaces at the member
    // declared first in program order (`earliest_declaration`): when the outermost resolution `t` found a cycle entered
    // elsewhere, the base types it resolved are reset and resolved again from that member. If any circular type that
    // resolution found is a class or has no symbol, nothing is reset (Go's result stands for all of its cycles).
    // `go_compatible_history()` keeps Go's result.
    fn canonicalize_base_type_cycles(&mut self, t: P<Type>) {
        let constraints = std::mem::take(&mut self.base_types_constraint_log);
        if self.base_types_circular.is_empty() {
            self.base_types_resolved_log.clear();
            return;
        }
        let resolved = std::mem::take(&mut self.base_types_resolved_log);
        let circular = std::mem::take(&mut self.base_types_circular);
        // The cycle was entered at the circular type resolved outermost, the last one to finish. Class cycles also
        // go through the base constructor type, which is not reset here.
        let Some(&entry) = circular.last() else {
            return;
        };
        if circular
            .iter()
            .any(|c| c.symbol().is_none_or(|s| s.flags().intersects(SymbolFlags::Class)))
        {
            return;
        }
        let mut first = entry;
        let mut first_declaration = self.earliest_declaration(entry);
        for &c in &circular {
            let declaration = self.earliest_declaration(c);
            if self.compare_nodes(declaration, first_declaration).is_lt() {
                first = c;
                first_declaration = declaration;
            }
        }
        if first == entry {
            return;
        }
        for &r in &resolved {
            let data = r.as_interface_type();
            data.base_types_resolved.set(false);
            data.resolved_base_types.set(&[]);
            r.object_flags.set(
                r.object_flags.get_lazy()
                    & !(ObjectFlags::MembersResolved | ObjectFlags::WeakTypeMemo),
            );
        }
        self.members_reset_epoch += 1;
        self.augment_filter = None; // as in get_base_types
        // Accesses resolved during the first pass (a heritage clause's `B["a" | "b"]`) read the base types and members
        // reset here, and so may the constraints cached then.
        self.forget_indexed_access_memo();
        self.forget_layout_base_exemplars();
        for constraint in constraints {
            match constraint {
                WindowConstraint::IndexedAccess(c) => {
                    c.as_indexed_access_type().resolved_constraint.set(None);
                }
                WindowConstraint::Base(c) => match c.try_as_constrained_type() {
                    Some(constrained) => constrained.resolved_base_constraint.set(None),
                    None if c.flags().intersects(TypeFlags::Intersection) => {
                        c.as_intersection_type().set_resolved_base_constraint(None);
                    }
                    None => {
                        self.structured_type_base_constraints.remove(&c);
                    }
                },
            }
        }
        // Each pass resolves `first` for good, so a later reset (another cycle) covers fewer types and this ends.
        self.get_base_types(first);
        self.get_base_types(t);
    }

    // tsrs-only: notes a constraint cached while base types are being resolved, for `canonicalize_base_type_cycles`.
    #[inline]
    pub(crate) fn log_window_constraint(&mut self, constraint: WindowConstraint) {
        if self.base_types_depth != 0 {
            self.base_types_constraint_log.push(constraint);
        }
    }

    // The declaration of `t`'s symbol that comes first in program order (`compareNodes`). The symbol's first
    // declaration is not always that one: global augmentations are merged after the files' globals.
    fn earliest_declaration(&mut self, t: P<Type>) -> Option<P<Node>> {
        let mut earliest = None;
        earliest = t.symbol().unwrap().declarations().iter().fold(earliest, |mut earliest, &d| {
            if earliest.is_none() || self.compare_nodes(Some(d), earliest).is_lt() {
                earliest = Some(d);
            }

            earliest
        });
        earliest
    }

    // checker.go:19547
    fn get_tuple_base_type(&mut self, t: P<Type>) -> P<Type> {
        let type_parameters = t.as_tuple_type().type_parameters();
        let element_infos = t.as_tuple_type().element_infos.get();
        let mut element_types: Vec<P<Type>> = Vec::with_capacity(type_parameters.len());
        element_types.extend(type_parameters.iter().enumerate().map(|(i, &tp)| {
            if element_infos[i].flags.intersects(ElementFlags::Variadic) {
                self.get_indexed_access_type(tp, self.number_type)
            } else {
                tp
            }
        }));
        let u = self.get_union_type(&element_types);
        self.create_array_type_ex(u, t.as_tuple_type().readonly.get())
    }

    // checker.go:19561
    fn resolve_base_types_of_class(&mut self, t: P<Type>) {
        let base_constructor = self.get_base_constructor_type_of_class(t);
        let base_constructor_type = self.get_apparent_type(base_constructor);
        if !base_constructor_type
            .flags()
            .intersects(TypeFlags::Object | TypeFlags::Intersection | TypeFlags::Any)
        {
            return;
        }
        let base_type_node = get_base_type_node_of_class(t).unwrap();

        let mut original_base_type: Option<P<Type>> = None;
        if let Some(symbol) = base_constructor_type.symbol() {
            original_base_type = Some(self.get_declared_type_of_symbol(symbol));
        }
        let base_type: P<Type> = if base_constructor_type
            .symbol()
            .is_some_and(|s| s.flags().intersects(SymbolFlags::Class))
            && self.are_all_outer_type_parameters_applied(original_base_type.unwrap())
        {
            // When base constructor type is a class with no captured type arguments we know that the constructors all have the same type parameters as the
            // class and all return the instance type of the class. There is no need for further checks and we can apply the
            // type arguments in the same manner as a type reference to get the same error reporting experience.
            self.get_type_from_class_or_interface_reference(
                base_type_node,
                base_constructor_type.symbol().unwrap(),
            )
        } else if base_constructor_type.flags().intersects(TypeFlags::Any) {
            base_constructor_type
        } else {
            // The class derives from a "class-like" constructor function, check that we have at least one construct signature
            // with a matching number of type parameters and use the return type of the first instantiated signature. Elsewhere
            // we check that all instantiated signatures return the same type.
            let constructors = self.get_instantiated_constructors_for_type_arguments(
                base_constructor_type,
                base_type_node.type_arguments(),
                base_type_node,
            );
            if constructors.is_empty() {
                self.error(
                    base_type_node.expression(),
                    &diagnostics::NO_BASE_CONSTRUCTOR_HAS_THE_SPECIFIED_NUMBER_OF_TYPE_ARGUMENTS,
                    &[],
                );
                return;
            }
            self.get_return_type_of_signature(constructors[0])
        };
        if self.is_error_type(base_type) {
            return;
        }
        let reduced_base_type = self.get_reduced_type(base_type);
        if !self.is_valid_base_type(reduced_base_type) {
            let error_node = base_type_node.expression().unwrap();
            let diagnostic = self.elaborate_never_intersection(None, error_node, base_type);
            let type_string = self.type_to_string(reduced_base_type, None);
            let diagnostic = new_diagnostic_chain_for_node(
                diagnostic,
                error_node,
                Some(&diagnostics::BASE_CONSTRUCTOR_RETURN_TYPE_0_IS_NOT_AN_OBJECT_TYPE_OR_INTERSECTION_OF_OBJECT_TYPES_WITH_STATICALLY_KNOWN_MEMBERS),
                &[&type_string],
            );
            self.add_diagnostic(diagnostic);
            return;
        }
        if t == reduced_base_type || self.has_base_type(reduced_base_type, Some(t)) {
            let type_string = self.type_to_string(t, None);
            self.error(
                t.symbol().unwrap().value_declaration(),
                &diagnostics::TYPE_0_RECURSIVELY_REFERENCES_ITSELF_AS_A_BASE_TYPE,
                &[&type_string],
            );
            return;
        }
        t.as_interface_type().resolved_base_types.set(alloc_vec(vec![reduced_base_type]));
    }
}

/// See `Checker::resolved_property_source`.
pub(crate) struct ResolvedPropertySource {
    t: P<Type>,
    epoch: u32,
}
