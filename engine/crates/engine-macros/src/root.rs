//! The crate that the generated code names.
//!
//! The templates write `__engine::typed::FieldSet`. [`resolve`] turns `__engine` into the module
//! `__macro` of the crate that gives the derives to the crate being compiled: the first of
//! [`ROOTS`] among its dependencies. An accounting module on the contract therefore needs neither
//! `engine` nor `rusqlite` for the sake of the derives. Everything the templates may name is
//! listed in `engine::__macro`.

use proc_macro_crate::{Error, FoundCrate, crate_name};
use proc_macro2::{Group, Ident, Span, TokenStream, TokenTree};
use quote::quote_spanned;

/// The identifier the templates write where the crate goes.
const PLACEHOLDER: &str = "__engine";

/// The packages that may give the derives, in the order of preference: the contract of an
/// accounting module, the engine, the contract of an extension. A crate with the engine and the
/// contract of an extension (`module-host`) is a crate of the engine.
const ROOTS: &[&str] = &["module-sdk-ledger", "engine", "module-sdk"];

/// The generated code with every [`PLACEHOLDER`] replaced by the path of the crate.
pub fn resolve(tokens: TokenStream) -> syn::Result<TokenStream> {
    let krate = root(crate_name)?;
    Ok(replace(tokens, &krate))
}

/// The name of the first of [`ROOTS`] that `find` finds. A manifest that cannot be read is an
/// error of its own: it would otherwise look like a missing dependency.
fn root(find: impl Fn(&str) -> Result<FoundCrate, Error>) -> syn::Result<String> {
    for package in ROOTS {
        match find(package) {
            // The crate names itself by its own name (`extern crate self as engine`): `crate` would
            // be wrong in its doctests and examples.
            Ok(FoundCrate::Itself) => return Ok(package.replace('-', "_")),
            Ok(FoundCrate::Name(name)) => return Ok(name),
            Err(Error::CrateNotFound { .. }) => {}
            Err(e) => return Err(syn::Error::new(Span::call_site(), e)),
        }
    }
    Err(syn::Error::new(
        Span::call_site(),
        format!(
            "the derives need one of the dependencies: {}",
            ROOTS.join(", ")
        ),
    ))
}

fn replace(tokens: TokenStream, krate: &str) -> TokenStream {
    let mut out = TokenStream::new();
    for token in tokens {
        match token {
            TokenTree::Ident(i) if i == PLACEHOLDER => {
                let krate = Ident::new(krate, i.span());
                out.extend(quote_spanned! { i.span() => ::#krate::__macro });
            }
            TokenTree::Group(g) => {
                let mut group = Group::new(g.delimiter(), replace(g.stream(), krate));
                group.set_span(g.span());
                out.extend([TokenTree::Group(group)]);
            }
            other => out.extend([other]),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use quote::quote;

    #[test]
    fn every_placeholder_becomes_the_module_of_the_crate() {
        let code = quote! {
            impl __engine::typed::FieldSet for Row {
                fn write(&self) { __engine::typed::__private::cell(base64::engine::get()) }
            }
        };
        let expected = quote! {
            impl ::module_sdk_ledger::__macro::typed::FieldSet for Row {
                fn write(&self) {
                    ::module_sdk_ledger::__macro::typed::__private::cell(base64::engine::get())
                }
            }
        };
        assert_eq!(
            replace(code, "module_sdk_ledger").to_string(),
            expected.to_string()
        );
    }

    /// The root of a crate with the dependencies `found`.
    fn root_with(found: &[(&str, FoundCrate)]) -> syn::Result<String> {
        root(|package| {
            found
                .iter()
                .find(|(name, _)| *name == package)
                .map(|(_, krate)| krate.clone())
                .ok_or_else(|| Error::CrateNotFound {
                    crate_name: package.to_string(),
                    path: "Cargo.toml".into(),
                })
        })
    }

    #[test]
    fn the_root_is_the_first_of_the_list_among_the_dependencies() {
        let named = |name: &str| FoundCrate::Name(name.to_string());
        let (ledger, engine, sdk) = (
            ("module-sdk-ledger", named("ledger")),
            ("engine", named("engine")),
            ("module-sdk", named("module_sdk")),
        );

        let all = [sdk.clone(), engine.clone(), ledger];
        assert_eq!(root_with(&all).unwrap(), "ledger", "renamed by the crate");
        assert_eq!(root_with(&[sdk.clone(), engine]).unwrap(), "engine");
        assert_eq!(root_with(&[sdk]).unwrap(), "module_sdk");
        assert_eq!(
            root_with(&[("module-sdk-ledger", FoundCrate::Itself)]).unwrap(),
            "module_sdk_ledger"
        );
        assert!(root_with(&[]).is_err());
        assert!(root(|_| Err(Error::CargoManifestDirNotSet)).is_err());
    }
}
