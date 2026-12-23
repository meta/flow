// @lint-ignore-every LICENSELINT
use flow_oxc_ast::ast::AccessorProperty;
use flow_oxc_ast::ast::ClassElement;
use flow_oxc_ast::ast::MethodDefinition;
use flow_oxc_ast::ast::PrivateIdentifier;
use flow_oxc_ast::ast::PropertyDefinition;
use flow_oxc_ast::ast::PropertyKey;

/// [`PrivateBoundIdentifiers`](https://tc39.es/ecma262/#sec-static-semantics-privateboundidentifiers)
pub trait PrivateBoundIdentifiers {
    fn private_bound_identifiers(&self) -> Option<PrivateIdentifier<'_>>;
}

impl PrivateBoundIdentifiers for ClassElement<'_> {
    fn private_bound_identifiers(&self) -> Option<PrivateIdentifier<'_>> {
        match self {
            ClassElement::StaticBlock(_)
            | ClassElement::TSIndexSignature(_)
            | ClassElement::FlowObjectTypeIndexer(_)
            | ClassElement::FlowObjectTypeCallProperty(_) => None,
            ClassElement::MethodDefinition(def) => def.private_bound_identifiers(),
            ClassElement::PropertyDefinition(def) => def.private_bound_identifiers(),
            ClassElement::AccessorProperty(def) => def.private_bound_identifiers(),
        }
    }
}

impl PrivateBoundIdentifiers for MethodDefinition<'_> {
    fn private_bound_identifiers(&self) -> Option<PrivateIdentifier<'_>> {
        self.value.body.as_ref()?;
        if let PropertyKey::PrivateIdentifier(ident) = &self.key {
            return Some((*ident).clone());
        }
        None
    }
}

impl PrivateBoundIdentifiers for PropertyDefinition<'_> {
    fn private_bound_identifiers(&self) -> Option<PrivateIdentifier<'_>> {
        if let PropertyKey::PrivateIdentifier(ident) = &self.key {
            return Some((*ident).clone());
        }
        None
    }
}

impl PrivateBoundIdentifiers for AccessorProperty<'_> {
    fn private_bound_identifiers(&self) -> Option<PrivateIdentifier<'_>> {
        if let PropertyKey::PrivateIdentifier(ident) = &self.key {
            return Some((*ident).clone());
        }
        None
    }
}
