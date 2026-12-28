//! Derive support for custom-serializer.
use proc_macro::TokenStream;
use proc_macro2::TokenStream as Tokens;
use quote::quote;
use syn::ext::IdentExt;
use syn::{parse_macro_input, Data, DeriveInput, Error, Fields, LitInt, Result};

/// Derive a record from a named struct with explicit schema and field IDs.
#[proc_macro_derive(Record, attributes(record, field))]
pub fn derive_record(input: TokenStream) -> TokenStream {
    expand(parse_macro_input!(input as DeriveInput))
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

fn expand(input: DeriveInput) -> Result<Tokens> {
    let name = input.ident;
    let mut id = None;
    let mut version = None;
    let mut preferred = None;
    for attr in input.attrs.iter().filter(|a| a.path().is_ident("record")) {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("layout") {
                if preferred.is_some() {
                    return Err(meta.error("duplicate layout"));
                }
                let name = meta.value()?.parse::<syn::LitStr>()?;
                preferred = Some(match name.value().as_str() {
                    "general" => quote!(General),
                    "fixed" => quote!(Fixed),
                    "compact" => quote!(Compact),
                    "columnar" => quote!(Columnar),
                    _ => return Err(meta.error("unknown record layout")),
                });
                return Ok(());
            }
            let slot = if meta.path.is_ident("id") {
                &mut id
            } else if meta.path.is_ident("version") {
                &mut version
            } else {
                return Err(meta.error("expected id, version or layout"));
            };
            let n = meta.value()?.parse::<LitInt>()?.base10_parse::<u32>()?;
            if n == 0 || slot.replace(n).is_some() {
                return Err(meta.error("use one nonzero value"));
            }
            Ok(())
        })?;
    }
    let (Some(id), Some(version)) = (id, version) else {
        return Err(Error::new_spanned(
            &name,
            "expected #[record(id = ..., version = ...)]",
        ));
    };
    let lt = match input.generics.params.first() {
        None => syn::Lifetime::new("'__cs", proc_macro2::Span::call_site()),
        Some(syn::GenericParam::Lifetime(p))
            if input.generics.params.len() == 1 && p.bounds.is_empty() =>
        {
            p.lifetime.clone()
        }
        _ => {
            return Err(Error::new_spanned(
                input.generics,
                "records support one borrow lifetime",
            ))
        }
    };
    let (_, ty_params, _) = input.generics.split_for_impl();
    let Data::Struct(data) = input.data else {
        return Err(Error::new_spanned(name, "expected a named struct"));
    };
    let Fields::Named(fields) = data.fields else {
        return Err(Error::new_spanned(name, "expected named fields"));
    };
    let mut sorted = std::collections::BTreeMap::new();
    for f in fields.named {
        let key = f.ident.expect("named field");
        let mut fid = None;
        let mut width = None;
        let mut tag = None;
        let mut custom = None;
        let mut client_name = None;
        for a in f.attrs.iter().filter(|a| a.path().is_ident("field")) {
            a.parse_nested_meta(|meta| {
                if meta.path.is_ident("client_name") {
                    let value = meta.value()?.parse::<syn::LitStr>()?;
                    if client_name.replace(value.value()).is_some() {
                        return Err(meta.error("duplicate client_name"));
                    }
                    return Ok(());
                }
                if meta.path.is_ident("with") {
                    if custom.is_some() {
                        return Err(meta.error("duplicate adapter"));
                    }
                    custom = Some(meta.value()?.parse::<syn::Path>()?);
                    return Ok(());
                }
                if meta.path.is_ident("max_len") || meta.path.is_ident("tag") {
                    let slot = if meta.path.is_ident("max_len") {
                        &mut width
                    } else {
                        &mut tag
                    };
                    let n = meta.value()?.parse::<LitInt>()?.base10_parse::<u32>()?;
                    if n == 0 || slot.replace(n).is_some() {
                        return Err(meta.error("use one nonzero value"));
                    }
                    return Ok(());
                }
                if !meta.path.is_ident("id") {
                    return Err(meta.error("expected id, max_len, tag, client_name or with"));
                }
                let v = meta.value()?.parse::<LitInt>()?.base10_parse::<u16>()?;
                if v == 0 || fid.replace(v).is_some() {
                    return Err(meta.error("use one nonzero field id"));
                }
                Ok(())
            })?;
        }
        let fid = fid.ok_or_else(|| Error::new_spanned(&key, "missing #[field(id = ...)]"))?;
        if sorted.contains_key(&fid) {
            return Err(Error::new_spanned(key, "duplicate field id"));
        }
        let client_name = client_name.unwrap_or_else(|| key.unraw().to_string());
        sorted.insert(fid, (key, f.ty, width, tag, custom, client_name));
    }
    if sorted.is_empty() {
        return Err(Error::new_spanned(name, "record must have a field"));
    }
    let mut descriptors = Vec::new();
    let mut names = Vec::new();
    let mut cached = Vec::new();
    let mut access = Vec::new();
    let mut comparisons = Vec::new();
    let mut build = Vec::new();
    let mut writes = Vec::new();
    // Bound the extra expansion. The Wire constants below decide eligibility
    // even when a primitive name is shadowed, or is spelled through an alias.
    let candidate = (2..=32).contains(&sorted.len())
        && sorted
            .values()
            .all(|(_, _, _, _, adapter, _)| adapter.is_none());
    let mut builtins = Vec::new();
    let mut block = Vec::new();
    let mut updates = Vec::new();
    let mut cols = Vec::new();
    for (i, (fid, (key, ty, width, tag, custom, client_name))) in sorted.into_iter().enumerate() {
        names.push(client_name);
        let adapter = match custom {
            None => quote!(<#ty as ::custom_serializer::Wire<#lt>>),
            Some(path) => quote!(<#path as ::custom_serializer::Adapter<#lt,#ty>>),
        };
        let max_len = width.map_or_else(
            || quote!(#adapter::MAX_LEN),
            |n| quote!({
                let capacity = #adapter::MAX_LEN;
                assert!(matches!(#adapter::KIND, ::custom_serializer::Kind::Text | ::custom_serializer::Kind::Bytes),
                    "max_len requires a text or byte field");
                assert!(capacity == 0 || #n <= capacity, "max_len exceeds the field type's capacity");
                #n
            }),
        );
        let tag = tag.map_or_else(|| quote!(#adapter::TAG), |n| quote!(#n));
        let field = quote!(<Self as ::custom_serializer::Record<#lt>>::SCHEMA.fields[#i]);
        cached.push(quote!(#field.descriptor()));
        descriptors.push(quote!(::custom_serializer::Field {
            id: #fid, kind: #adapter::KIND, mode: #adapter::MODE, max_len: #max_len, tag: #tag
        }));
        writes.push(quote!(#adapter::write_cell(&self.#key, #field, writer)?;));
        if candidate {
            builtins.push(quote!(#adapter::BUILTIN_SCALAR));
            block.push(quote!(out.cell(#field, #adapter::as_value(&self.#key)?)?;));
        }
        cols.push(quote!(#i => {
            for row in rows {
                #adapter::write_cell(&row.#key, #field, writer)?;
            }
        }));
        access.push(quote!(#i => #adapter::as_value(&self.#key)));
        comparisons.push(quote! {
            if !#adapter::as_value(&self.#key)?.wire_eq(#adapter::as_value(&other.#key)?) {
                return ::core::result::Result::Ok(false);
            }
        });
        updates.push(quote!(#adapter::update(&mut self.#key, reader.cell(#field)?)?;));
        build.push(quote!(#key: #adapter::from_value(reader.cell(#field)?)?));
    }
    let bulk = candidate.then(|| quote! {
        #[cfg_attr(not(debug_assertions), inline(always))]
        fn try_visit_slice<const __L: u8>(
            rows: &[Self],
            writer: &mut ::custom_serializer::RowWriter<'_, __L>,
        ) -> ::custom_serializer::Result<bool> {
            if !(#(#builtins)&&*) {
                return ::core::result::Result::Ok(false);
            }
            let width = const { <Self as ::custom_serializer::Record<#lt>>::SCHEMA.fixed_width() }?;
            writer.try_blocks(width, rows)
        }

        // Call the generated method directly in the row loop. Passing a
        // closure hides the fixed width from the optimizer in wide records.
        #[cfg_attr(not(debug_assertions), inline(always))]
        fn fill_block(&self, out: &mut ::custom_serializer::ScalarBlock<'_>)
            -> ::custom_serializer::Result<()>
        {
            #(#block)*
            ::core::result::Result::Ok(())
        }
    });
    let hint = preferred.map(|layout| {
        quote!(
            const PREFERRED: ::custom_serializer::Layout = ::custom_serializer::Layout::#layout;
        )
    });
    Ok(quote! {
        impl<#lt> ::custom_serializer::Record<#lt> for #name #ty_params {
            #hint
            const SCHEMA: ::custom_serializer::Schema = ::custom_serializer::Schema {
                id: #id, version: #version, fields: &[#(#descriptors),*]
            };

            const FIELD_BYTES: &'static [[u8; 12]] = &[#(#cached),*];
            const FIELD_NAMES: &'static [&'static str] = &[#(#names),*];

            #[inline]
            fn field(&self, index: usize) -> ::custom_serializer::Result<::custom_serializer::Value<'_>> {
                match index {
                    #(#access,)*
                    _ => ::core::result::Result::Err(::custom_serializer::Error::SchemaMismatch)
                }
            }

            #[inline]
            fn wire_eq(&self, other: &Self) -> ::custom_serializer::Result<bool> {
                #(#comparisons)*
                ::core::result::Result::Ok(true)
            }

            // Keep row projections next to writes so a mapped iterator can
            // feed the output buffer without moving an intermediate record.
            #[cfg_attr(not(debug_assertions), inline(always))]
            fn visit<const __L: u8>(
                &self,
                writer: &mut ::custom_serializer::RowWriter<'_, __L>,
            ) -> ::custom_serializer::Result<()> {
                if <Self as ::custom_serializer::Record<#lt>>::try_visit_slice(
                    ::core::slice::from_ref(self), writer,
                )? {
                    return ::core::result::Result::Ok(());
                }
                #(#writes)*
                ::core::result::Result::Ok(())
            }

            #bulk

            #[inline]
            fn visit_column<const __L: u8>(
                rows: &[Self], index: usize,
                writer: &mut ::custom_serializer::RowWriter<'_, __L>,
            ) -> ::custom_serializer::Result<()> {
                match index {
                    #(#cols,)*
                    _ => return ::core::result::Result::Err(::custom_serializer::Error::SchemaMismatch),
                }
                ::core::result::Result::Ok(())
            }

            #[inline]
            fn read_into<const __L: u8>(
                &mut self, reader: &mut ::custom_serializer::RowReader<'_, #lt, __L>,
            ) -> ::custom_serializer::Result<()> {
                #(#updates)*
                ::core::result::Result::Ok(())
            }

            // Construct a fresh record directly inside the destination loop.
            // A separate call would move the entire record on every row.
            #[cfg_attr(not(debug_assertions), inline(always))]
            fn read<const __L: u8>(
                reader: &mut ::custom_serializer::RowReader<'_, #lt, __L>,
            ) -> ::custom_serializer::Result<Self> {
                ::core::result::Result::Ok(Self { #(#build),* })
            }
        }
    })
}
