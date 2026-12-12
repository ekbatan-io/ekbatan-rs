//! ekbatan's macros. Rust has no inheritance, so what Java's `Model` / `Entity` superclasses and
//! `@AutoBuilder` give a class, these write for a struct:
//!
//! - `#[model(id = Id, state = State)]`: adds the `base` field (id, state, version, dates,
//!   events), derives `Clone`, `Debug`, `PartialEq`, writes `<Name>Builder`, and implements
//!   `Persistable` and `Model`.
//! - `#[entity(id = Id, state = State)]`: the same for an entity (id, state, version; no
//!   events), implementing `Persistable` and `Entity`.
//! - `#[model_event(Model)]`: Java's `extends ModelEvent<Model>`; derives `Clone`, `Debug` and
//!   serde's `Serialize` / `Deserialize` with Java's camelCase names.
//! - `#[action_params]`: an action's input; the same derives and camelCase names, as Java's
//!   params record is written. Both `Action` traits require it of their params.
//! - `#[repository]` / `#[repository(sharding = EmbeddedBits)]`: what Java's repositories pass
//!   to the `AbstractRepository` constructor. Adds the `database_registry` field and `new()`,
//!   and implements `RepositoryDatabases`; the mapping (`impl AbstractRepository`) stays yours.
//!
//! The struct's own fields become private, each read through a getter of the field's
//! visibility (`wallet.balance()`), so a value can't be changed in place: Java's `final`
//! fields. A change goes through `copy()...build()`.
//!
//! An optional `validate = path` names a `fn(&Self) -> Result<(), ekbatan::Error>` that `build()`
//! runs last, as Java's constructors run `Validate.notBlank(...)` and the like.

use proc_macro::TokenStream;
use quote::{format_ident, quote};
use syn::parse::Parser;
use syn::{Data, DeriveInput, Field, Fields, Path, Type, parse_macro_input};

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Model,
    Entity,
}

#[proc_macro_attribute]
pub fn model(args: TokenStream, item: TokenStream) -> TokenStream {
    persistable(Kind::Model, args, item)
}

#[proc_macro_attribute]
pub fn entity(args: TokenStream, item: TokenStream) -> TokenStream {
    persistable(Kind::Entity, args, item)
}

fn persistable(kind: Kind, args: TokenStream, item: TokenStream) -> TokenStream {
    let mut id_type: Option<Type> = None;
    let mut state_type: Option<Type> = None;
    let mut validate: Option<Path> = None;
    let parser = syn::meta::parser(|meta| {
        if meta.path.is_ident("id") {
            id_type = Some(meta.value()?.parse()?);
        } else if meta.path.is_ident("state") {
            state_type = Some(meta.value()?.parse()?);
        } else if meta.path.is_ident("validate") {
            validate = Some(meta.value()?.parse()?);
        } else {
            return Err(meta.error("expected `id = ...`, `state = ...` or `validate = ...`"));
        }
        Ok(())
    });
    parse_macro_input!(args with parser);
    let input = parse_macro_input!(item as DeriveInput);
    expand_persistable(kind, input, id_type, state_type, validate)
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

fn expand_persistable(
    kind: Kind,
    mut input: DeriveInput,
    id_type: Option<Type>,
    state_type: Option<Type>,
    validate: Option<Path>,
) -> syn::Result<proc_macro2::TokenStream> {
    let name = input.ident.clone();
    let vis = input.vis.clone();
    let builder = format_ident!("{name}Builder");
    let what = if kind == Kind::Model {
        "#[model]"
    } else {
        "#[entity]"
    };
    let need = |thing: &str| syn::Error::new_spanned(&name, format!("{what} needs {thing}"));
    let id_type = id_type.ok_or_else(|| need("`id = ...`"))?;
    let state_type = state_type.ok_or_else(|| need("`state = ...`"))?;
    if !input.generics.params.is_empty() {
        return Err(need("a struct without generic parameters"));
    }
    let Data::Struct(data) = &mut input.data else {
        return Err(need("a struct"));
    };
    let Fields::Named(fields) = &mut data.fields else {
        return Err(need("named fields"));
    };

    let mut names = Vec::new();
    let mut types = Vec::new();
    let mut getter_vis = Vec::new();
    let mut getter_docs = Vec::new();
    for field in &mut fields.named {
        let ident = field.ident.clone().expect("a named field has a name");
        if ident == "base" {
            return Err(syn::Error::new_spanned(
                ident,
                format!("{what} adds a field called `base`; rename this one"),
            ));
        }
        // Java's `public final`: the field becomes private, and a getter with the field's own
        // visibility reads it. A value then changes only through `copy()...build()`.
        getter_vis.push(std::mem::replace(
            &mut field.vis,
            syn::Visibility::Inherited,
        ));
        getter_docs.push(
            field
                .attrs
                .iter()
                .filter(|a| a.path().is_ident("doc"))
                .cloned()
                .collect::<Vec<_>>(),
        );
        names.push(ident);
        types.push(field.ty.clone());
    }

    let (base_type, builder_base, trait_name) = match kind {
        Kind::Model => (
            quote!(::ekbatan::ModelBase<#name>),
            quote!(::ekbatan::ModelBuilderBase<#name>),
            quote!(::ekbatan::Model),
        ),
        Kind::Entity => (
            quote!(::ekbatan::EntityBase<#name>),
            quote!(::ekbatan::EntityBuilderBase<#name>),
            quote!(::ekbatan::Entity),
        ),
    };
    fields
        .named
        .insert(0, Field::parse_named.parse2(quote! { base: #base_type })?);
    input.attrs.push(syn::parse_quote! {
        #[derive(::core::clone::Clone, ::core::fmt::Debug, ::core::cmp::PartialEq)]
    });

    let missing: Vec<String> = names
        .iter()
        .map(|field| format!("{field} cannot be null"))
        .collect();
    let doc = format!("Builds a [`{name}`]: Java's `@AutoBuilder` builder. Written by `{what}`.");
    let validation = validate.map(|path| quote!(#path(&built)?;));
    let is_model = kind == Kind::Model;
    let model_name = name.to_string();
    let emitted_events = (kind == Kind::Model).then(|| {
        quote! {
            fn emitted_events(&self) -> ::std::vec::Vec<&dyn ::ekbatan::AnyModelEvent> {
                ::ekbatan::Model::events(self)
                    .iter()
                    .map(|event| &**event as &dyn ::ekbatan::AnyModelEvent)
                    .collect()
            }
        }
    });
    let model_setters = (kind == Kind::Model).then(|| {
        quote! {
            pub fn created_date(mut self, created_date: ::ekbatan::Instant) -> Self {
                self.base.created_date = ::core::option::Option::Some(created_date);
                self
            }

            pub fn updated_date(mut self, updated_date: ::ekbatan::Instant) -> Self {
                self.base.updated_date = ::core::option::Option::Some(updated_date);
                self
            }

            /// Attaches an event: written to the event log when the action commits.
            pub fn with_event(mut self, event: impl ::ekbatan::ModelEvent<#name>) -> Self {
                self.base.events.push(::std::sync::Arc::new(event));
                self
            }

            /// Replaces the events wholesale.
            pub fn events(
                mut self,
                events: ::std::vec::Vec<::std::sync::Arc<dyn ::ekbatan::ModelEvent<#name>>>,
            ) -> Self {
                self.base.events = events;
                self
            }
        }
    });

    Ok(quote! {
        #input

        impl ::ekbatan::Persistable for #name {
            type Id = #id_type;

            fn id(&self) -> &#id_type {
                self.base.id()
            }

            fn version(&self) -> i64 {
                self.base.version()
            }

            fn next_version(&self) -> Self {
                #name {
                    base: self.base.next_version(),
                    ..::core::clone::Clone::clone(self)
                }
            }

            fn is_model() -> bool {
                #is_model
            }

            fn model_name() -> &'static str {
                #model_name
            }

            #emitted_events
        }

        impl #trait_name for #name {
            type State = #state_type;
            type Builder = #builder;

            fn base(&self) -> &#base_type {
                &self.base
            }

            fn copy(&self) -> #builder {
                #builder::new()
                    .copy_base(self)
                    #(.#names(::core::clone::Clone::clone(&self.#names)))*
            }
        }

        #[allow(dead_code)]
        impl #name {
            #(
                #(#getter_docs)*
                #getter_vis fn #names(&self) -> &#types {
                    &self.#names
                }
            )*
        }

        #[doc = #doc]
        #vis struct #builder {
            base: #builder_base,
            #(#names: ::core::option::Option<#types>,)*
        }

        impl ::core::default::Default for #builder {
            fn default() -> Self {
                Self::new()
            }
        }

        #[allow(dead_code)]
        impl #builder {
            pub fn new() -> Self {
                #builder {
                    base: ::core::default::Default::default(),
                    #(#names: ::core::option::Option::None,)*
                }
            }

            pub fn id(mut self, id: #id_type) -> Self {
                self.base.id = ::core::option::Option::Some(id);
                self
            }

            pub fn state(mut self, state: #state_type) -> Self {
                self.base.state = ::core::option::Option::Some(state);
                self
            }

            /// Version 1: for something new, about to be added.
            pub fn with_initial_version(mut self) -> Self {
                self.base.version = ::core::option::Option::Some(1);
                self
            }

            pub fn version(mut self, version: i64) -> Self {
                self.base.version = ::core::option::Option::Some(version);
                self
            }

            pub fn increase_version(mut self) -> Self {
                self.base.version = self.base.version.map(|version| version + 1);
                self
            }

            #model_setters

            /// The base fields of an existing one: Java's `copyBase(...)`.
            pub fn copy_base(mut self, existing: &#name) -> Self {
                self.base = <#builder_base>::copy_of(&existing.base);
                self
            }

            #(
                pub fn #names(mut self, #names: #types) -> Self {
                    self.#names = ::core::option::Option::Some(#names);
                    self
                }
            )*

            /// Checks every field is set, as Java's constructor does, then any `validate`.
            pub fn build(self) -> ::core::result::Result<#name, ::ekbatan::Error> {
                let built = #name {
                    base: self.base.build()?,
                    #(#names: self.#names.ok_or_else(|| ::ekbatan::Error::Invalid(#missing.to_owned()))?,)*
                };
                #validation
                ::core::result::Result::Ok(built)
            }
        }
    })
}

#[proc_macro_attribute]
pub fn model_event(args: TokenStream, item: TokenStream) -> TokenStream {
    let model = parse_macro_input!(args as Type);
    let mut input = parse_macro_input!(item as DeriveInput);
    let name = input.ident.clone();
    if !matches!(input.data, Data::Struct(_)) || !input.generics.params.is_empty() {
        return syn::Error::new_spanned(
            &name,
            "#[model_event] needs a struct without generic parameters",
        )
        .into_compile_error()
        .into();
    }
    let Data::Struct(data) = &input.data else {
        unreachable!("checked above");
    };
    let Fields::Named(fields) = &data.fields else {
        return syn::Error::new_spanned(
            &name,
            "#[model_event] needs named fields: the event log writes an event as a JSON object \
             of them, as Java's. For an event with none, write `pub struct ... {}`",
        )
        .into_compile_error()
        .into();
    };
    for field in &fields.named {
        if let Some(key) = serialized_name(field)
            && (key == "modelId" || key == "modelName")
        {
            return syn::Error::new_spanned(
                field,
                format!(
                    "#[model_event]: this field would be written as `{key}`, which the event log \
                     writes itself, from the model the event is attached to; rename the field"
                ),
            )
            .into_compile_error()
            .into();
        }
    }
    input.attrs.push(syn::parse_quote! {
        #[derive(
            ::core::clone::Clone,
            ::core::fmt::Debug,
            ::ekbatan::__private::serde::Serialize,
            ::ekbatan::__private::serde::Deserialize,
        )]
    });
    input.attrs.push(syn::parse_quote! {
        #[serde(crate = "::ekbatan::__private::serde", rename_all = "camelCase")]
    });
    quote! {
        #input

        impl ::ekbatan::AnyModelEvent for #name {
            fn to_json(&self) -> ::core::result::Result<::std::string::String, ::ekbatan::Error> {
                ::ekbatan::json::to_string(self)
            }

            fn as_any(&self) -> &dyn ::core::any::Any {
                self
            }
        }

        impl ::ekbatan::ModelEvent<#model> for #name {}
    }
    .into()
}

/// `#[action_params]`: an action's input, written to the event log as Java's Jackson writes a
/// params record - a JSON object with camelCase keys. Derives `Clone`, `Debug` and serde's
/// `Serialize` / `Deserialize` with `rename_all = "camelCase"`, so the params are written and read
/// back by one rule, and implements `ekbatan::action::ActionParams`, which both `Action` traits
/// require of their params.
///
/// Refused: anything but a struct with named fields (`{}` for an action with no input), a
/// `rename_all` of the struct's own, serde's `transparent` / `into` / `from` / `try_from` (which
/// write or read another type's JSON in place of the fields), and a `#[derive]` of what this
/// derives itself. A struct nested in the params keeps its own serde rules.
#[proc_macro_attribute]
pub fn action_params(args: TokenStream, item: TokenStream) -> TokenStream {
    let mut input = parse_macro_input!(item as DeriveInput);
    let name = input.ident.clone();
    let refuse = |spanned: &dyn quote::ToTokens, message: &str| -> TokenStream {
        syn::Error::new_spanned(spanned, message)
            .into_compile_error()
            .into()
    };
    if !args.is_empty() {
        return refuse(
            &proc_macro2::TokenStream::from(args),
            "#[action_params] takes no arguments",
        );
    }
    let Data::Struct(data) = &input.data else {
        return refuse(
            &name,
            "#[action_params] needs a struct with named fields: the event log writes params as a \
             JSON object of them, as Java's params record",
        );
    };
    if !matches!(data.fields, Fields::Named(_)) {
        return refuse(
            &name,
            "#[action_params] needs named fields: the event log writes params as a JSON object of \
             them, as Java's params record. For an action with no input, write `pub struct ... {}`",
        );
    }
    for attr in &input.attrs {
        if attr.path().is_ident("derive") {
            let mut derived = Vec::new();
            let _ = attr.parse_nested_meta(|meta| {
                if let Some(last) = meta.path.segments.last() {
                    derived.push(last.ident.to_string());
                }
                Ok(())
            });
            if let Some(twice) = derived
                .iter()
                .find(|d| ["Clone", "Debug", "Serialize", "Deserialize"].contains(&d.as_str()))
            {
                return refuse(
                    attr,
                    &format!(
                        "#[action_params] derives `{twice}` itself (with `Clone`, `Debug`, \
                         `Serialize` and `Deserialize`); take it out of this #[derive]"
                    ),
                );
            }
        }
        if !attr.path().is_ident("serde") {
            continue;
        }
        let syn::Meta::List(list) = &attr.meta else {
            continue;
        };
        for token in list.tokens.clone() {
            let proc_macro2::TokenTree::Ident(word) = token else {
                continue;
            };
            let why = match word.to_string().as_str() {
                "rename_all" | "rename_all_fields" => {
                    "#[action_params] writes the params' keys in camelCase, as Java's; a \
                     `rename_all` of their own would take that away"
                }
                "transparent" | "into" | "from" | "try_from" => {
                    "#[action_params]: serde's `transparent`, `into`, `from` and `try_from` write or \
                     read the params as another type's JSON; the event log needs them written and \
                     read as their own fields, in camelCase"
                }
                _ => continue,
            };
            return refuse(attr, why);
        }
    }
    // First, so a `#[serde(..)]` of the app's below the macro (`deny_unknown_fields`) comes after
    // the derive that introduces it.
    input.attrs.insert(
        0,
        syn::parse_quote! {
            #[derive(
                ::core::clone::Clone,
                ::core::fmt::Debug,
                ::ekbatan::__private::serde::Serialize,
                ::ekbatan::__private::serde::Deserialize,
            )]
        },
    );
    input.attrs.insert(
        1,
        syn::parse_quote! {
            #[serde(crate = "::ekbatan::__private::serde", rename_all = "camelCase")]
        },
    );
    let (impl_generics, type_generics, where_clause) = input.generics.split_for_impl();
    quote! {
        #input

        impl #impl_generics ::ekbatan::action::ActionParams for #name #type_generics #where_clause {}
    }
    .into()
}

/// The JSON key serde writes an event's field under, given the `rename_all = "camelCase"` the
/// event gets: the field's `#[serde(rename = "..")]` (or `rename(serialize = "..")`) if it has
/// one, else its name in camelCase. `None` if serde skips writing it.
fn serialized_name(field: &Field) -> Option<String> {
    use proc_macro2::TokenTree;

    let ident = field.ident.as_ref()?.to_string();
    let mut name = camel_case(ident.trim_start_matches("r#"));
    let unquote = |literal: &proc_macro2::Literal| {
        syn::parse_str::<syn::LitStr>(&literal.to_string())
            .ok()
            .map(|text| text.value())
    };
    for attr in &field.attrs {
        if !attr.path().is_ident("serde") {
            continue;
        }
        let syn::Meta::List(list) = &attr.meta else {
            continue;
        };
        let tokens: Vec<TokenTree> = list.tokens.clone().into_iter().collect();
        for (i, token) in tokens.iter().enumerate() {
            let TokenTree::Ident(word) = token else {
                continue;
            };
            if word == "skip" || word == "skip_serializing" {
                return None;
            }
            if word != "rename" {
                continue;
            }
            match (tokens.get(i + 1), tokens.get(i + 2)) {
                (Some(TokenTree::Punct(eq)), Some(TokenTree::Literal(literal)))
                    if eq.as_char() == '=' =>
                {
                    name = unquote(literal).unwrap_or(name);
                }
                (Some(TokenTree::Group(group)), _) => {
                    let inner: Vec<TokenTree> = group.stream().into_iter().collect();
                    for (j, token) in inner.iter().enumerate() {
                        if let (
                            TokenTree::Ident(key),
                            Some(TokenTree::Punct(eq)),
                            Some(TokenTree::Literal(literal)),
                        ) = (token, inner.get(j + 1), inner.get(j + 2))
                            && key == "serialize"
                            && eq.as_char() == '='
                        {
                            name = unquote(literal).unwrap_or(name);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    Some(name)
}

/// serde's `camelCase` for a field: `model_id` -> `modelId`.
fn camel_case(field: &str) -> String {
    let mut out = String::with_capacity(field.len());
    let mut capitalize = false;
    for ch in field.chars() {
        if ch == '_' {
            capitalize = !out.is_empty();
        } else if capitalize {
            out.push(ch.to_ascii_uppercase());
            capitalize = false;
        } else if out.is_empty() {
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

/// `embed_migrations!("migrations/postgres")`: the folder's migration files (`*.sql`, and
/// Flyway's `*.sql.conf`) built into the binary, as a `MigrationLocation`. The path is relative
/// to the crate's `Cargo.toml`.
///
/// A file changed is picked up on the next build; a file **added** only if the crate's build
/// script tells Cargo to watch the folder - a macro can't - or the binary is built without it,
/// and starts as if it weren't there:
///
/// ```ignore
/// // build.rs
/// fn main() {
///     println!("cargo:rerun-if-changed=migrations/postgres");
/// }
/// ```
///
/// (`ekbatan_schemagen`'s `write_for_build` prints that line for its migrations folder.)
#[proc_macro]
pub fn embed_migrations(input: TokenStream) -> TokenStream {
    let path = parse_macro_input!(input as syn::LitStr);
    let root = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| ".".to_owned());
    let dir = std::path::Path::new(&root).join(path.value());
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(error) => {
            return syn::Error::new_spanned(
                &path,
                format!("can't read the migration folder {}: {error}", dir.display()),
            )
            .into_compile_error()
            .into();
        }
    };
    let mut files: Vec<(String, String)> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter_map(|file| {
            let name = file.file_name()?.to_str()?.to_owned();
            (name.ends_with(".sql") || name.ends_with(".sql.conf"))
                .then(|| (name, file.display().to_string()))
        })
        .collect();
    files.sort();
    let names = files.iter().map(|(name, _)| name);
    let paths = files.iter().map(|(_, path)| path);
    quote! {
        ::ekbatan::migration::MigrationLocation::Embedded(&[
            #((#names, ::core::include_str!(#paths)),)*
        ])
    }
    .into()
}

/// `#[repository]` / `#[repository(sharding = EmbeddedBits)]` on a repository struct: the
/// plumbing Java's repositories get from `super(..., databaseRegistry, shardingStrategy)`.
///
/// - adds a `database_registry: AsyncDatabaseRegistry` field, first;
/// - writes `new(database_registry, <the struct's own fields, in order>)`, as visible as the
///   struct; `database_registry` is either registry, `AsyncDatabaseRegistry` or
///   `DatabaseRegistry` (they share the pools; the async one is kept, see `RepositoryDatabases`);
/// - implements `RepositoryDatabases`: `database_registry()`, and `sharding_strategy()` as
///   given (`EmbeddedBits` or `NoSharding`; `NoSharding` when left out, as in Java).
///
/// The struct may be a unit struct or have named fields of its own; the row mapping
/// (`impl AbstractRepository`) is written by hand, next to it.
#[proc_macro_attribute]
pub fn repository(args: TokenStream, item: TokenStream) -> TokenStream {
    let mut sharding: Option<syn::Ident> = None;
    let parser = syn::meta::parser(|meta| {
        if meta.path.is_ident("sharding") {
            let value: syn::Ident = meta.value()?.parse()?;
            if value != "EmbeddedBits" && value != "NoSharding" {
                return Err(syn::Error::new(
                    value.span(),
                    "sharding is EmbeddedBits or NoSharding",
                ));
            }
            sharding = Some(value);
            Ok(())
        } else {
            Err(meta.error("unknown option: #[repository] takes `sharding = EmbeddedBits` or `sharding = NoSharding`"))
        }
    });
    if let Err(error) = parser.parse(args) {
        return error.to_compile_error().into();
    }
    let input = parse_macro_input!(item as DeriveInput);
    match repository_impl(input, sharding) {
        Ok(tokens) => tokens.into(),
        Err(error) => error.to_compile_error().into(),
    }
}

fn repository_impl(
    input: DeriveInput,
    sharding: Option<syn::Ident>,
) -> syn::Result<proc_macro2::TokenStream> {
    if !input.generics.params.is_empty() {
        return Err(syn::Error::new_spanned(
            &input.generics,
            "#[repository] doesn't take a generic struct",
        ));
    }
    let Data::Struct(data) = &input.data else {
        return Err(syn::Error::new_spanned(
            &input.ident,
            "#[repository] goes on a struct",
        ));
    };
    let own_fields: Vec<Field> = match &data.fields {
        Fields::Unit => Vec::new(),
        Fields::Named(named) => named.named.iter().cloned().collect(),
        Fields::Unnamed(_) => {
            return Err(syn::Error::new_spanned(
                &data.fields,
                "#[repository] needs a unit struct or named fields",
            ));
        }
    };
    if let Some(clash) = own_fields
        .iter()
        .find(|f| f.ident.as_ref().is_some_and(|i| i == "database_registry"))
    {
        return Err(syn::Error::new_spanned(
            clash,
            "#[repository] adds the `database_registry` field itself",
        ));
    }
    let attrs = &input.attrs;
    let vis = &input.vis;
    let name = &input.ident;
    let field_names: Vec<_> = own_fields.iter().map(|f| f.ident.clone()).collect();
    let field_types: Vec<_> = own_fields.iter().map(|f| f.ty.clone()).collect();
    let sharding = sharding.unwrap_or_else(|| format_ident!("NoSharding"));
    Ok(quote! {
        #(#attrs)*
        #vis struct #name {
            database_registry: ::ekbatan::aio::AsyncDatabaseRegistry,
            #(#own_fields),*
        }

        impl #name {
            /// The repository, on `database_registry`'s databases: the async registry or the
            /// blocking one, as the app holds it.
            #vis fn new(
                database_registry: impl ::core::convert::Into<::ekbatan::aio::AsyncDatabaseRegistry>,
                #(#field_names: #field_types),*
            ) -> Self {
                #name { database_registry: database_registry.into(), #(#field_names),* }
            }
        }

        impl ::ekbatan::RepositoryDatabases for #name {
            fn database_registry(&self) -> &::ekbatan::aio::AsyncDatabaseRegistry {
                &self.database_registry
            }

            fn sharding_strategy(&self) -> ::ekbatan::ShardingStrategy {
                ::ekbatan::ShardingStrategy::#sharding
            }
        }
    })
}
