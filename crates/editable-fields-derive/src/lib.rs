use proc_macro::TokenStream;
use quote::{quote, quote_spanned};
use serde_derive_internals::ast::{Container, Data, Style};
use serde_derive_internals::{Ctxt, Derive};
use syn::spanned::Spanned;
use syn::{Attribute, DeriveInput, LitStr, Meta, parse_macro_input, parse_quote};

/// Derives the field table used by the override editor.
#[proc_macro_derive(EditableFields, attributes(serde, editable))]
pub fn editable_fields(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    expand(&input).unwrap_or_else(syn::Error::into_compile_error).into()
}

fn expand(input: &DeriveInput) -> syn::Result<proc_macro2::TokenStream> {
    let context = Ctxt::new();
    let container =
        Container::from_ast(&context, input, Derive::Serialize, &parse_quote!(__private));
    context.check()?;
    let Some(Container { data: Data::Struct(Style::Struct, fields), .. }) = container else {
        return Err(syn::Error::new_spanned(input, "EditableFields requires named struct fields"));
    };
    let support = quote!(crate::store::manage::editable_fields);
    let mut descriptors = Vec::new();
    for field in fields {
        let mut attributes =
            field.original.attrs.iter().filter(|attr| attr.path().is_ident("editable"));
        let Some(attribute) = attributes.next() else { continue };
        if let Some(duplicate) = attributes.next() {
            return Err(syn::Error::new_spanned(duplicate, "duplicate editable attribute"));
        }
        if field.attrs.flatten() {
            return Err(syn::Error::new_spanned(
                attribute,
                "editable requires a single Serde key and cannot be used with serde(flatten)",
            ));
        }
        if field.attrs.skip_serializing() || field.attrs.skip_deserializing() {
            return Err(syn::Error::new_spanned(
                attribute,
                "editable requires a field that Serde can both serialize and deserialize",
            ));
        }

        let key = field.attrs.name().serialize_name();
        let member = &field.member;
        let ty = field.ty;
        let (text, error_key) = parse_editable(attribute)?;
        let span = attribute.span();
        let edit = if text {
            let error_key = error_key.map_or_else(|| quote!(None), |key| quote!(Some(#key)));
            quote_spanned! {span=>
                #support::FieldEdit::Text {
                    error_key: #error_key,
                    set_text: |config, text| {
                        <#ty as #support::TextValue>::set_text(&mut config.#member, text)
                    },
                }
            }
        } else {
            quote_spanned! {span=>
                #support::FieldEdit::Toggle(|config| {
                    <#ty as #support::ToggleValue>::toggle(&mut config.#member)
                })
            }
        };
        descriptors.push(quote_spanned! {span=>
            #support::EditableField {
                key: #key,
                display: |config| <#ty as #support::EditableValue>::display(&config.#member),
                edit: #edit,
            }
        });
    }
    let name = &input.ident;
    let (impl_generics, type_generics, where_clause) = input.generics.split_for_impl();
    Ok(quote! {
        impl #impl_generics #name #type_generics #where_clause {
            pub const EDITABLE_FIELDS: &'static [#support::EditableField<Self>] =
                &[#(#descriptors),*];
        }
    })
}

fn parse_editable(attribute: &Attribute) -> syn::Result<(bool, Option<LitStr>)> {
    if matches!(attribute.meta, Meta::Path(_)) {
        return Ok((false, None));
    }
    let mut text = false;
    let mut error_key = None;
    attribute.parse_nested_meta(|meta| {
        if meta.path.is_ident("text") {
            if text {
                return Err(meta.error("duplicate text"));
            }
            text = true;
        } else if meta.path.is_ident("error_key") {
            if error_key.is_some() {
                return Err(meta.error("duplicate error_key"));
            }
            error_key = Some(meta.value()?.parse()?);
        } else {
            return Err(meta.error("expected text or error_key"));
        }
        Ok(())
    })?;
    if let Some(key) = &error_key
        && !text
    {
        return Err(syn::Error::new_spanned(key, "error_key requires editable(text)"));
    }
    Ok((text, error_key))
}
