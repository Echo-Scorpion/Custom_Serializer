//! Derive support for custom-serializer.
use proc_macro::TokenStream;
use proc_macro2::TokenStream as Tokens;
use quote::quote;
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
    for attr in input.attrs.iter().filter(|a| a.path().is_ident("record")) {
        attr.parse_nested_meta(|meta| {
            let slot = if meta.path.is_ident("id") {
                &mut id
            } else if meta.path.is_ident("version") {
                &mut version
            } else {
                return Err(meta.error("expected id or version"));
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
        for a in f.attrs.iter().filter(|a| a.path().is_ident("field")) {
            a.parse_nested_meta(|meta| {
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
                    return Err(meta.error("expected id, max_len or tag"));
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
        sorted.insert(fid, (key, f.ty, width, tag));
    }
    if sorted.is_empty() {
        return Err(Error::new_spanned(name, "record must have a field"));
    }
    let mut descriptors = Vec::new();
    let mut access = Vec::new();
    let mut build = Vec::new();
    for (i, (fid, (key, ty, width, tag))) in sorted.into_iter().enumerate() {
        let adapter = quote!(<#ty as ::custom_serializer::Wire<#lt>>);
        let max_len = width.map_or_else(|| quote!(#adapter::MAX_LEN), |n| quote!(#n));
        let tag = tag.map_or_else(|| quote!(#adapter::TAG), |n| quote!(#n));
        descriptors.push(quote!(::custom_serializer::Field{id:#fid,kind:#adapter::KIND,mode:#adapter::MODE,max_len:#max_len,tag:#tag}));
        access.push(quote!(#i=>#adapter::as_value(&self.#key)));
        build.push(quote!(#key:#adapter::from_value(next()?)?));
    }
    Ok(quote!(
        impl<#lt> ::custom_serializer::Record<#lt> for #name #ty_params {
            const SCHEMA: ::custom_serializer::Schema=::custom_serializer::Schema{
                id:#id,version:#version,fields:&[#(#descriptors),*]
            };
            #[inline]
            fn field(&self,index:usize)->::custom_serializer::Result<::custom_serializer::Value<'_>>{
                match index {#(#access,)* _=>Err(::custom_serializer::Error::SchemaMismatch)}
            }
            #[inline]
            fn read(mut next:impl FnMut()->::custom_serializer::Result<::custom_serializer::Value<#lt>>)->::custom_serializer::Result<Self>{
                Ok(Self{#(#build),*})
            }
        }
    ))
}
