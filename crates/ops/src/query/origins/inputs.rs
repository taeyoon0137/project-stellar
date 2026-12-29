//! Follow the references declared by the winning binding. These are inputs,
//! not a claim that every branch of a conditional was executed.
use super::{typed, Sources, ValueOrigin};
use crate::core_types::ids::StableId;
use crate::node_values::TokenValues;
use std::collections::{BTreeMap, BTreeSet};
use stellar_document::component::final_values::{BindingValues, ValueSource};
use stellar_document::context::resolve::{ContextOrigin, ContextResolver, ContextSite};
use stellar_document::expressions::ast::{ExpressionAst, ReferenceTarget};
use stellar_document::view_variant::resolver::PatchKey;
use stellar_project::document_io::source_v4::token::TokenSetSource;

struct Token<'a> {
    set: StableId,
    name: &'a str,
    expression: Option<&'a ExpressionAst>,
}

pub(super) struct Inputs<'a> {
    tokens: BTreeMap<StableId, Option<Token<'a>>>,
    values: &'a TokenValues,
    pub(super) bindings: &'a BindingValues,
}

impl<'a> Inputs<'a> {
    pub(super) fn new(
        sets: &'a [TokenSetSource],
        values: &'a TokenValues,
        bindings: &'a BindingValues,
    ) -> Self {
        let mut tokens = BTreeMap::new();
        for set in sets {
            let literal = set.tokens.iter().map(|t| (t.id, t.name.as_str(), None));
            let computed = set
                .computed
                .iter()
                .map(|t| (t.id, t.name.as_str(), Some(&t.default)));
            for (id, name, expression) in literal.chain(computed) {
                tokens
                    .entry(id)
                    .and_modify(|prior| *prior = None)
                    .or_insert(Some(Token {
                        set: set.id,
                        name,
                        expression,
                    }));
            }
        }
        Self {
            tokens,
            values,
            bindings,
        }
    }

    pub(super) fn trace(
        &self,
        sources: &Sources<'_>,
        field: &ValueOrigin,
        out: &mut Vec<ValueOrigin>,
    ) {
        let Some(binding) = sources.model.binding(field.origin) else {
            return;
        };
        let resolver = ContextResolver::new(sources.model, sources.library);
        let context = sources.model.context();
        let mut pending = vec![(
            binding.id,
            &binding.source,
            ContextSite::scene(binding.target.root()),
        )];
        let mut visited = BTreeSet::new();
        while let Some((via, expression, site)) = pending.pop() {
            if !visited.insert((via, site.instances.clone(), site.node)) {
                continue;
            }
            for input in expression.referenced_targets() {
                let mut row = sources.row(field.target, &field.chain, None, ValueSource::Stored);
                row.kind = "input";
                row.path.clone_from(&field.path);
                row.key.clone_from(&field.key);
                row.via = Some(via);
                match input {
                    ReferenceTarget::Token(token) => {
                        row.origin = token.id();
                        row.source = "token";
                        row.value = self.values.get(input).and_then(Option::as_ref).map(typed);
                        match self.tokens.get(&token.id()) {
                            Some(Some(t)) => {
                                row.owner = Some(t.set);
                                row.detail = Some(t.name.to_owned());
                                if row.value.is_none() {
                                    row.issue = Some("token-evaluation-failed");
                                }
                                if let Some(ast) = t.expression {
                                    pending.push((row.origin, ast, site.clone()));
                                }
                            }
                            Some(None) => row.issue = Some("ambiguous-token"),
                            None => row.issue = Some("missing-token"),
                        }
                    }
                    ReferenceTarget::Property(path) => {
                        row.origin = path.root();
                        row.source = "property";
                        row.detail = Some(format!(
                            "{} ({})",
                            super::name(path),
                            super::property_key_label(path)
                        ));
                        if let Some(link) = self
                            .bindings
                            .get(path)
                            .and_then(|outcome| sources.model.binding(outcome.binding))
                        {
                            row.owner = Some(link.id);
                            pending.push((link.id, &link.source, ContextSite::scene(path.root())));
                        }
                    }
                    ReferenceTarget::Context(key) => {
                        row.origin = *key;
                        row.source = "context";
                        let resolved = if let Some(provision) = context.provision(via) {
                            resolver.resolve_provision_read(provision, &site, *key)
                        } else {
                            resolver.resolve(*key, &site)
                        };
                        match resolved.map(|result| result.origin) {
                            Ok(ContextOrigin::Provision {
                                provision,
                                provider,
                                instances,
                            }) => {
                                row.origin = provision;
                                row.owner = Some(provider);
                                if let Some(record) = context.provision(provision) {
                                    if let Some(winner) =
                                        sources.winner(&PatchKey::Property(record.value_path()))
                                    {
                                        row.source = "variant";
                                        row.origin = winner;
                                        row.owner = Some(provision);
                                    }
                                    pending.push((
                                        provision,
                                        record.value(),
                                        ContextSite {
                                            node: provider,
                                            instances,
                                        },
                                    ));
                                }
                            }
                            Ok(ContextOrigin::Default) => {
                                row.source = "context-default";
                                if let Some(record) = context.key(*key) {
                                    pending.push((
                                        *key,
                                        record.default_expression().ast(),
                                        site.clone(),
                                    ));
                                }
                            }
                            Err(_) => row.issue = Some("unresolved-context"),
                        }
                        row.detail = context.key(*key).map(|record| record.name().to_owned());
                    }
                    ReferenceTarget::ComponentProperty(id) => {
                        row.source = "component-property";
                        row.origin = *id;
                    }
                    ReferenceTarget::Environment(_) => {
                        row.source = "environment";
                        row.origin = via;
                        row.detail = Some(input.to_string());
                    }
                }
                out.push(row);
            }
        }
    }
}
