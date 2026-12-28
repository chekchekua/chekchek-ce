//! The step of `engine::receipt!` before the derives of `serde`. `#[serde(crate = "…")]` takes the
//! path as a string, where `$crate` does not work, so this attribute writes it with the root of the
//! crate being compiled ([`crate::root`]).

use proc_macro2::{Span, TokenStream};
use quote::{ToTokens, quote};
use syn::{ItemStruct, LitStr, parse_quote};

use crate::root;

pub fn expand(mut receipt: ItemStruct) -> syn::Result<TokenStream> {
    let serde = root::resolve(quote! { __engine::usecase::receipt_serde })?;
    let serde = LitStr::new(&serde.to_string().replace(' ', ""), Span::call_site());

    // After `#[derive(…)]`: a helper attribute may not come before its derive
    receipt.attrs.push(parse_quote! {
        #[serde(rename_all = "camelCase", crate = #serde)]
    });
    Ok(receipt.into_token_stream())
}
