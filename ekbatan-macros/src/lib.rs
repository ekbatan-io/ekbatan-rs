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
//! - `#[action]`: on an action's `impl` block holding `perform`, writes `impl Action` (or
//!   `impl AsyncAction` for an `async fn perform`), its `Params` and `Result` read from
//!   `perform`'s signature, which may leave out the principal.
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

            // A type with no fields of its own has nothing for `..` to fill, which clippy calls
            // a needless update in the app's code.
            #[allow(clippy::needless_update)]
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
                // As Java's `version++`: past the largest it wraps, and `build()` refuses it.
                self.base.version = self.base.version.map(|version| version.wrapping_add(1));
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
    if let Data::Struct(syn::DataStruct {
        fields: Fields::Named(fields),
        ..
    }) = &mut input.data
    {
        java_shapes(fields);
    }
    // First, so a `#[serde(..)]` of the app's below the macro comes after the derive that
    // introduces it.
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
    quote! {
        #input

        impl ::ekbatan::AnyModelEvent for #name {
            fn to_json(&self) -> ::core::result::Result<::std::string::String, ::ekbatan::Error> {
                ::ekbatan::json::to_string(self)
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
    if let Data::Struct(syn::DataStruct {
        fields: Fields::Named(fields),
        ..
    }) = &mut input.data
    {
        java_shapes(fields);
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

/// `#[action]` on an action's `impl` block that holds `perform`: writes `impl Action` for the
/// action, or `impl AsyncAction` when `perform` is an `async fn`. `type Params` is read from the
/// `params: &Params` parameter and `type Result` from the return type, `Result<Wallet, Error>`.
///
/// ```ignore
/// #[action]
/// impl WalletCloseAction {
///     fn perform(&self, plan: &mut ActionPlan, params: &Params) -> Result<Wallet, Error> {
///         let wallet = self.wallet_repository.get_by_id(&params.wallet_id)?;
///         plan.update(wallet.close()?)
///     }
/// }
/// ```
///
/// `perform` takes `&self`, the plan and the params, in that order. The principal (who runs the
/// action) is optional: an action that uses it takes `principal: Option<&str>` between the plan
/// and the params; one that leaves it out is handed it and ignores it. Other methods in the block
/// stay the action's own. The traits themselves stay public, so `impl Action for ...` written by
/// hand works as before.
#[proc_macro_attribute]
pub fn action(args: TokenStream, item: TokenStream) -> TokenStream {
    if !args.is_empty() {
        return syn::Error::new_spanned(
            proc_macro2::TokenStream::from(args),
            "#[action] takes no arguments",
        )
        .into_compile_error()
        .into();
    }
    let input = parse_macro_input!(item as syn::ItemImpl);
    match action_impl(input) {
        Ok(tokens) => tokens.into(),
        Err(error) => error.to_compile_error().into(),
    }
}

/// What `perform` looks like, for the messages.
const PERFORM: &str =
    "fn perform(&self, plan: &mut ActionPlan, params: &Params) -> Result<..., Error>";

fn action_impl(mut input: syn::ItemImpl) -> syn::Result<proc_macro2::TokenStream> {
    let refuse = |spanned: &dyn quote::ToTokens, message: String| {
        Err(syn::Error::new_spanned(spanned, message))
    };
    if let Some((_, path, _)) = &input.trait_ {
        return refuse(
            path,
            "#[action] goes on the action's own impl block (`#[action] impl WalletCloseAction { .. \
             }`) and writes the `impl Action` itself; leave it off a hand-written `impl Action \
             for ..`"
                .to_owned(),
        );
    }
    if let Some(unsafety) = &input.unsafety {
        return refuse(
            unsafety,
            "#[action] goes on a plain impl block, not an `unsafe impl`".to_owned(),
        );
    }
    let Some(at) = input
        .items
        .iter()
        .position(|item| matches!(item, syn::ImplItem::Fn(f) if f.sig.ident == "perform"))
    else {
        return refuse(
            &input.self_ty,
            format!("#[action] needs `{PERFORM}` in this impl block"),
        );
    };
    let syn::ImplItem::Fn(perform) = input.items.remove(at) else {
        unreachable!("found as a fn above")
    };
    let sig = &perform.sig;
    if let Some(constness) = &sig.constness {
        return refuse(constness, "`perform` can't be a `const fn`".to_owned());
    }
    if let Some(unsafety) = &sig.unsafety {
        return refuse(unsafety, "`perform` can't be `unsafe`".to_owned());
    }
    if let Some(abi) = &sig.abi {
        return refuse(abi, "`perform` can't name an ABI".to_owned());
    }
    if !sig.generics.params.is_empty() || sig.generics.where_clause.is_some() {
        return refuse(
            &sig.generics,
            "`perform` takes no generic parameters of its own: put them on the impl block \
             (`impl<T> Echo<T>`)"
                .to_owned(),
        );
    }
    if let Some(variadic) = &sig.variadic {
        return refuse(variadic, format!("`perform` is `{PERFORM}`"));
    }

    // `&self`, then the plan, the principal if it is wanted, and the params.
    let mut inputs = sig.inputs.iter();
    let receiver = match inputs.next() {
        Some(syn::FnArg::Receiver(receiver))
            if receiver.reference.is_some()
                && receiver.mutability.is_none()
                && receiver.colon_token.is_none() =>
        {
            receiver
        }
        Some(other) => {
            return refuse(
                other,
                "`perform` takes `&self`: one action serves every call, so it only borrows \
                 itself; what one call stages goes on the plan"
                    .to_owned(),
            );
        }
        None => {
            return refuse(
                &sig.ident,
                format!("`perform` takes `&self` first: `{PERFORM}`"),
            );
        }
    };
    let mut typed = Vec::new();
    for arg in inputs {
        match arg {
            syn::FnArg::Typed(pat_type) => typed.push(pat_type),
            syn::FnArg::Receiver(receiver) => {
                return refuse(receiver, "`self` comes first, once".to_owned());
            }
        }
    }
    let is_option = |ty: &syn::Type| {
        matches!(ty, syn::Type::Path(path)
            if path.qself.is_none()
                && path.path.segments.last().is_some_and(|last| last.ident == "Option"))
    };
    let (plan, principal, params) = match typed.as_slice() {
        [plan, params] => (*plan, None, *params),
        [plan, principal, params] => (*plan, Some(*principal), *params),
        _ => {
            return refuse(
                &sig.inputs,
                format!(
                    "`perform` takes the plan and the params: `{PERFORM}`; an action that uses \
                     who runs it takes `principal: Option<&str>` between the two"
                ),
            );
        }
    };
    if !matches!(&*plan.ty, syn::Type::Reference(reference) if reference.mutability.is_some()) {
        return refuse(
            &plan.ty,
            "the plan comes first after `&self`: `plan: &mut ActionPlan`".to_owned(),
        );
    }
    if let Some(principal) = principal
        && !is_option(&principal.ty)
    {
        return refuse(
            &principal.ty,
            "the principal goes between the plan and the params: `principal: Option<&str>`"
                .to_owned(),
        );
    }
    let params_ty = match &*params.ty {
        syn::Type::Reference(reference) if reference.mutability.is_none() => &*reference.elem,
        syn::Type::Reference(reference) => {
            return refuse(
                reference,
                "the params are only read: `params: &Params`, not `&mut`".to_owned(),
            );
        }
        other if is_option(other) && principal.is_none() => {
            return refuse(
                other,
                "the params come last: `params: &Params`, with the principal before them"
                    .to_owned(),
            );
        }
        other => {
            return refuse(
                other,
                "the params are borrowed: `params: &Params`; #[action] writes `type Params` from \
                 it"
                .to_owned(),
            );
        }
    };
    if names_self(params_ty) {
        return refuse(
            params_ty,
            "name the params type itself (`params: &Params`): #[action] writes `type Params` from \
             it"
            .to_owned(),
        );
    }

    // `Result<Wallet, Error>`: `Wallet` is the action's result.
    let result_ty = match &sig.output {
        syn::ReturnType::Type(_, ty) => match &**ty {
            syn::Type::Path(path) if path.qself.is_none() => path
                .path
                .segments
                .last()
                .filter(|last| last.ident == "Result")
                .and_then(|last| match &last.arguments {
                    // `Result<Wallet, Error>`, or an alias's `Result<Wallet>`.
                    syn::PathArguments::AngleBracketed(args)
                        if matches!(args.args.len(), 1 | 2) =>
                    {
                        match args.args.first() {
                            Some(syn::GenericArgument::Type(result)) => Some(result),
                            _ => None,
                        }
                    }
                    _ => None,
                }),
            _ => None,
        },
        syn::ReturnType::Default => None,
    };
    let Some(result_ty) = result_ty else {
        let spanned: &dyn quote::ToTokens = match &sig.output {
            syn::ReturnType::Type(_, ty) => ty,
            syn::ReturnType::Default => &sig.ident,
        };
        return refuse(
            spanned,
            "`perform` returns `Result<..., Error>`: #[action] writes `type Result` from its \
             first type (`Result<Wallet, Error>` makes the action's result a `Wallet`)"
                .to_owned(),
        );
    };
    if names_self(result_ty) {
        return refuse(
            result_ty,
            "name the result type itself (`Result<Wallet, Error>`): #[action] writes `type \
             Result` from it"
                .to_owned(),
        );
    }

    let trait_path = if sig.asyncness.is_some() {
        quote!(::ekbatan::aio::AsyncAction)
    } else {
        quote!(::ekbatan::blocking::Action)
    };
    let principal = match principal {
        Some(principal) => quote!(#principal),
        None => quote!(_: ::core::option::Option<&str>),
    };
    let impl_attrs = &input.attrs;
    let (impl_generics, _, where_clause) = input.generics.split_for_impl();
    let self_ty = &input.self_ty;
    let own = (!input.items.is_empty()).then(|| {
        let items = &input.items;
        quote! {
            #(#impl_attrs)*
            impl #impl_generics #self_ty #where_clause {
                #(#items)*
            }
        }
    });
    let fn_attrs = &perform.attrs;
    let asyncness = &sig.asyncness;
    let fn_token = &sig.fn_token;
    let ident = &sig.ident;
    let output = &sig.output;
    let body = &perform.block;
    Ok(quote! {
        #own

        #(#impl_attrs)*
        impl #impl_generics #trait_path for #self_ty #where_clause {
            type Params = #params_ty;
            type Result = #result_ty;

            #(#fn_attrs)*
            #asyncness #fn_token #ident(#receiver, #plan, #principal, #params) #output #body
        }
    })
}

/// Whether `ty` names `Self` (`Self::Params`): `type Params = Self::Params` would name itself.
fn names_self(ty: &syn::Type) -> bool {
    quote!(#ty)
        .into_iter()
        .any(|token| matches!(token, proc_macro2::TokenTree::Ident(ident) if ident == "Self"))
}

/// The JSON key serde writes an event's field under, given the `rename_all = "camelCase"` the
/// event gets: the field's `#[serde(rename = "..")]` (or `rename(serialize = "..")`) if it has
/// one, else its name in camelCase. `None` if serde skips writing it.
/// Puts Ekbatan's serde `with` module on each field whose type serde writes otherwise than Java's
/// Jackson (`ekbatan::json`): `Vec<u8>` (base64), `NaiveDateTime`, `NaiveTime` and
/// `DateTime<FixedOffset>` (fractions with no trailing zeros), `TimeDelta` and `Duration` (Java's
/// `PT1.5S`), every number type (read as Jackson reads the matching Java type, text included;
/// NaN and the infinities as Java's `"NaN"` text, not `null`), `BigInt`, `BigUint` and
/// `BigDecimal` (a JSON number holding every digit, as Java's `BigInteger` and `BigDecimal`), and
/// their `Option`s, which also get `default` so a missing key reads as `None`, as serde's own
/// `Option` does. A field with a
/// `with`, `serialize_with` or `deserialize_with` of its own, or skipped, is left alone. Seen by
/// the type's written name: an alias of one of these types is not.
fn java_shapes(fields: &mut syn::FieldsNamed) {
    for field in &mut fields.named {
        let (inner, optional) = match option_inner(&field.ty) {
            Some(inner) => (inner, true),
            None => (&field.ty, false),
        };
        let Some(module) = java_module(inner) else {
            continue;
        };
        if serde_words(field).iter().any(|word| {
            [
                "with",
                "serialize_with",
                "deserialize_with",
                "skip",
                "skip_serializing",
                "skip_deserializing",
            ]
            .contains(&word.as_str())
        }) {
            continue;
        }
        // `big_number` takes any type that reads and prints itself as a number, so its `Option`
        // has a module of its own.
        let module = match (module, optional) {
            ("big_number", true) => "big_number::option",
            (module, _) => module,
        };
        let path = syn::LitStr::new(
            &format!("::ekbatan::json::{module}"),
            proc_macro2::Span::call_site(),
        );
        let default = optional && !serde_words(field).iter().any(|word| word == "default");
        field.attrs.push(syn::parse_quote!(#[serde(with = #path)]));
        if default {
            field.attrs.push(syn::parse_quote!(#[serde(default)]));
        }
    }
}

/// A type as written: a type a `macro_rules!` passed in (`$ty:ty`) comes wrapped in an invisible
/// group, and `(T)` in parentheses.
fn unwrapped(ty: &Type) -> &Type {
    match ty {
        Type::Group(group) => unwrapped(&group.elem),
        Type::Paren(paren) => unwrapped(&paren.elem),
        other => other,
    }
}

/// `T` of an `Option<T>`.
fn option_inner(ty: &Type) -> Option<&Type> {
    let Type::Path(path) = unwrapped(ty) else {
        return None;
    };
    let last = path.path.segments.last()?;
    if last.ident != "Option" {
        return None;
    }
    single_type_argument(last)
}

fn single_type_argument(segment: &syn::PathSegment) -> Option<&Type> {
    let syn::PathArguments::AngleBracketed(args) = &segment.arguments else {
        return None;
    };
    match args.args.first()? {
        syn::GenericArgument::Type(ty) if args.args.len() == 1 => Some(ty),
        _ => None,
    }
}

/// The `ekbatan::json` module for a type serde writes otherwise than Jackson.
fn java_module(ty: &Type) -> Option<&'static str> {
    let Type::Path(path) = unwrapped(ty) else {
        return None;
    };
    if path.qself.is_some() {
        return None;
    }
    let last = path.path.segments.last()?;
    let argument_is = |name: &str| {
        matches!(single_type_argument(last), Some(Type::Path(p))
            if p.path.segments.last().is_some_and(|s| s.ident == name))
    };
    match last.ident.to_string().as_str() {
        "Vec" if argument_is("u8") => Some("bytes"),
        "NaiveDateTime" => Some("local_date_time"),
        "NaiveTime" => Some("local_time"),
        "DateTime" if argument_is("FixedOffset") => Some("offset_date_time"),
        // chrono's `TimeDelta` (and its alias `chrono::Duration`) and `std::time::Duration`; any
        // other type named `Duration` fails to compile, saying so, rather than being written in
        // serde's shape.
        "TimeDelta" | "Duration" => Some("duration"),
        // Every number: read as Jackson reads the matching Java type, text included, and NaN and
        // the infinities written as Java's text, where serde would write `null`. Any other type
        // named `Decimal` fails to compile, saying so.
        "i8" | "i16" | "i32" | "i64" | "i128" | "u8" | "u16" | "u32" | "u64" | "u128" | "f32"
        | "f64" | "Decimal" => Some("number"),
        // A number of any size, as Java's `BigInteger` and `BigDecimal`: num-bigint's and
        // bigdecimal's types, written as a JSON number where their own serde writes text or a
        // list of digits. Any type with one of these names that doesn't read and print itself as a
        // number fails to compile, saying so.
        "BigInt" | "BigUint" | "BigDecimal" => Some("big_number"),
        _ => None,
    }
}

/// The words in a field's `#[serde(..)]` attributes: `rename`, `with`, `default`, ...
fn serde_words(field: &Field) -> Vec<String> {
    let mut words = Vec::new();
    for attr in &field.attrs {
        if !attr.path().is_ident("serde") {
            continue;
        }
        let syn::Meta::List(list) = &attr.meta else {
            continue;
        };
        for token in list.tokens.clone() {
            if let proc_macro2::TokenTree::Ident(word) = token {
                words.push(word.to_string());
            }
        }
    }
    words
}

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
/// Flyway's `*.sql.conf`, in any case) built into the binary, as a `MigrationLocation`, with its
/// subfolders as Flyway reads them (hidden ones, `.name`, skipped), each file under its path
/// inside the folder (`sub/V2__x.sql`). The path is relative to the crate's `Cargo.toml`.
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
    let mut files: Vec<(String, String)> = Vec::new();
    if let Err(error) = migration_files(&dir, "", &mut files) {
        return syn::Error::new_spanned(
            &path,
            format!("can't read the migration folder {}: {error}", dir.display()),
        )
        .into_compile_error()
        .into();
    }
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

/// The migration files under `dir`, each as (its path inside the top folder with `/`, its path
/// on disk); hidden subfolders skipped, as Flyway's scanner skips them.
fn migration_files(
    dir: &std::path::Path,
    prefix: &str,
    into: &mut Vec<(String, String)>,
) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()).map(str::to_owned) else {
            continue;
        };
        let inside = format!("{prefix}{name}");
        if path.is_dir() {
            if !name.starts_with('.') {
                migration_files(&path, &format!("{inside}/"), into)?;
            }
            continue;
        }
        let lower = name.to_lowercase();
        if lower.ends_with(".sql") || lower.ends_with(".sql.conf") {
            into.push((inside, path.display().to_string()));
        }
    }
    Ok(())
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

#[cfg(test)]
mod tests {
    use super::action_impl;

    /// The message `#[action]` refuses `block` with.
    fn refusal(block: syn::ItemImpl) -> String {
        match action_impl(block) {
            Ok(tokens) => panic!("not refused; wrote: {tokens}"),
            Err(error) => error.to_string(),
        }
    }

    /// What `#[action]` writes for `block`, as one line of tokens.
    fn written(block: syn::ItemImpl) -> String {
        action_impl(block).expect("accepted").to_string()
    }

    #[test]
    fn a_plain_fn_writes_the_blocking_action_with_its_params_and_result() {
        let out = written(syn::parse_quote! {
            impl Close {
                fn perform(&self, plan: &mut ActionPlan, params: &Params) -> Result<Wallet, Error> {
                    plan.update(params.wallet)
                }
            }
        });
        assert!(
            out.starts_with("impl :: ekbatan :: blocking :: Action for Close"),
            "{out}"
        );
        assert!(out.contains("type Params = Params ;"), "{out}");
        assert!(out.contains("type Result = Wallet ;"), "{out}");
        // Without a principal of its own, `perform` is handed one and ignores it.
        assert!(
            out.contains(
                "fn perform (& self , plan : & mut ActionPlan , _ : :: core :: option :: Option < \
                 & str > , params : & Params)"
            ),
            "{out}"
        );
    }

    #[test]
    fn an_async_fn_writes_the_async_action_and_keeps_a_principal_it_takes() {
        let out = written(syn::parse_quote! {
            impl Close {
                async fn perform(
                    &self,
                    plan: &mut ActionPlan,
                    principal: Option<&str>,
                    params: &Params,
                ) -> ekbatan::Result<()> {
                    Ok(())
                }
            }
        });
        assert!(
            out.starts_with("impl :: ekbatan :: aio :: AsyncAction for Close"),
            "{out}"
        );
        assert!(out.contains("type Result = () ;"), "{out}");
        assert!(
            out.contains(
                "async fn perform (& self , plan : & mut ActionPlan , principal : Option < & str \
                 > , params : & Params)"
            ),
            "{out}"
        );
    }

    #[test]
    fn other_methods_stay_the_actions_own_and_generics_carry_over() {
        let out = written(syn::parse_quote! {
            impl<T: Send + 'static> Echo<T> where T: Sync {
                fn perform(&self, _: &mut ActionPlan, params: &P<T>) -> Result<T, Error> {
                    todo!()
                }

                fn helper(&self) {}
            }
        });
        assert!(
            out.contains("impl < T : Send + 'static > Echo < T > where T : Sync { fn helper"),
            "{out}"
        );
        assert!(
            out.contains(
                "impl < T : Send + 'static > :: ekbatan :: blocking :: Action for Echo < T > \
                 where T : Sync { type Params = P < T > ; type Result = T ;"
            ),
            "{out}"
        );
    }

    #[test]
    fn a_block_without_perform_is_refused() {
        let message = refusal(syn::parse_quote! { impl Close { fn close(&self) {} } });
        assert!(
            message.starts_with("#[action] needs `fn perform("),
            "{message}"
        );
    }

    #[test]
    fn a_hand_written_trait_impl_is_refused() {
        let message = refusal(syn::parse_quote! {
            impl Action for Close {
                fn perform(&self, _: &mut ActionPlan, _: Option<&str>, _: &P) -> Result<(), E> {
                    Ok(())
                }
            }
        });
        assert!(
            message.contains("leave it off a hand-written `impl Action for ..`"),
            "{message}"
        );
    }

    #[test]
    fn perform_without_the_plan_or_with_too_many_parameters_is_refused() {
        for block in [
            syn::parse_quote! {
                impl Close { fn perform(&self, params: &P) -> Result<(), E> { Ok(()) } }
            },
            syn::parse_quote! {
                impl Close {
                    fn perform(&self, plan: &mut Plan, who: Option<&str>, p: &P, q: &P)
                        -> Result<(), E> { Ok(()) }
                }
            },
        ] {
            let message = refusal(block);
            assert!(
                message.starts_with("`perform` takes the plan and the params"),
                "{message}"
            );
        }
    }

    #[test]
    fn the_plan_principal_and_params_in_another_order_are_refused() {
        let message = refusal(syn::parse_quote! {
            impl Close { fn perform(&self, params: &P, plan: &mut Plan) -> Result<(), E> { Ok(()) } }
        });
        assert!(
            message.starts_with("the plan comes first after `&self`"),
            "{message}"
        );
        let message = refusal(syn::parse_quote! {
            impl Close {
                fn perform(&self, plan: &mut Plan, params: &P, who: Option<&str>) -> Result<(), E> {
                    Ok(())
                }
            }
        });
        assert!(
            message.starts_with("the principal goes between the plan and the params"),
            "{message}"
        );
        let message = refusal(syn::parse_quote! {
            impl Close {
                fn perform(&self, plan: &mut Plan, who: Option<&str>) -> Result<(), E> { Ok(()) }
            }
        });
        assert!(message.starts_with("the params come last"), "{message}");
    }

    #[test]
    fn self_other_than_borrowed_is_refused() {
        for block in [
            syn::parse_quote! {
                impl Close { fn perform(self, plan: &mut Plan, params: &P) -> Result<(), E> { Ok(()) } }
            },
            syn::parse_quote! {
                impl Close {
                    fn perform(&mut self, plan: &mut Plan, params: &P) -> Result<(), E> { Ok(()) }
                }
            },
            syn::parse_quote! {
                impl Close { fn perform(plan: &mut Plan, params: &P) -> Result<(), E> { Ok(()) } }
            },
        ] {
            let message = refusal(block);
            assert!(message.starts_with("`perform` takes `&self`"), "{message}");
        }
    }

    #[test]
    fn params_other_than_borrowed_are_refused() {
        let message = refusal(syn::parse_quote! {
            impl Close { fn perform(&self, plan: &mut Plan, params: P) -> Result<(), E> { Ok(()) } }
        });
        assert!(
            message.starts_with("the params are borrowed: `params: &Params`"),
            "{message}"
        );
        let message = refusal(syn::parse_quote! {
            impl Close {
                fn perform(&self, plan: &mut Plan, params: &mut P) -> Result<(), E> { Ok(()) }
            }
        });
        assert!(message.starts_with("the params are only read"), "{message}");
    }

    #[test]
    fn a_return_type_other_than_result_is_refused() {
        for block in [
            syn::parse_quote! {
                impl Close { fn perform(&self, plan: &mut Plan, params: &P) -> Option<()> { None } }
            },
            syn::parse_quote! {
                impl Close { fn perform(&self, plan: &mut Plan, params: &P) {} }
            },
        ] {
            let message = refusal(block);
            assert!(
                message.starts_with("`perform` returns `Result<..., Error>`"),
                "{message}"
            );
        }
    }

    #[test]
    fn params_or_result_named_through_self_are_refused() {
        let message = refusal(syn::parse_quote! {
            impl Close {
                fn perform(&self, plan: &mut Plan, params: &Self::Params) -> Result<(), E> {
                    Ok(())
                }
            }
        });
        assert!(
            message.starts_with("name the params type itself"),
            "{message}"
        );
        let message = refusal(syn::parse_quote! {
            impl Close {
                fn perform(&self, plan: &mut Plan, params: &P) -> Result<Self::Result, E> {
                    Ok(())
                }
            }
        });
        assert!(
            message.starts_with("name the result type itself"),
            "{message}"
        );
    }
}

/// Java's `AutoBuilderProcessorTest`, ported where `#[model]` has the case: the annotation
/// processor's cases, through what `#[model]` writes or refuses.
#[cfg(test)]
mod auto_builder_processor_test {
    use super::{Kind, expand_persistable};

    /// The message `#[model]` refuses `item` with, given `id` and `state` or not.
    fn refusal(item: syn::DeriveInput, with_id_and_state: bool) -> String {
        let (id, state) = if with_id_and_state {
            (
                Some(syn::parse_quote!(Id<Thing>)),
                Some(syn::parse_quote!(BoxState)),
            )
        } else {
            (None, None)
        };
        match expand_persistable(Kind::Model, item, id, state, None) {
            Ok(tokens) => panic!("not refused; wrote: {tokens}"),
            Err(error) => error.to_string(),
        }
    }

    /// A struct that isn't a model, with none of what makes one: a reported error naming what
    /// is missing, at the struct's name, not a panic.
    #[test]
    fn annotating_a_class_that_does_not_extend_model_reports_an_error_instead_of_crashing() {
        let message = refusal(
            syn::parse_quote! { pub struct NotAModel { name: String } },
            false,
        );
        assert_eq!(message, "#[model] needs `id = ...`");
    }

    /// Differs: Java writes `BoxBuilder<T>`; `#[model]` refuses a generic struct.
    #[test]
    fn a_generic_domain_class_gets_its_type_variables_on_the_generated_builder() {
        let message = refusal(
            syn::parse_quote! { pub struct Box<T> { contents: T } },
            true,
        );
        assert_eq!(
            message,
            "#[model] needs a struct without generic parameters"
        );
    }
}
