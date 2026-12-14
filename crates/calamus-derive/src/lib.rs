//! Minimal derive for the Record name contract. Supports non-generic structs.
//! No field metadata generation or generic support yet.

use proc_macro::{Delimiter, TokenStream, TokenTree};

fn error(message: &str) -> TokenStream {
    format!("compile_error!({message:?});").parse().expect("valid diagnostic")
}

#[proc_macro_derive(CalamusRecord)]
pub fn derive_record(input: TokenStream) -> TokenStream {
    let mut tokens = input.into_iter();
    while let Some(token) = tokens.next() {
        if matches!(token, TokenTree::Ident(ref id) if id.to_string() == "struct") {
            let Some(TokenTree::Ident(name)) = tokens.next() else {
                return error("expected a struct name");
            };
            match tokens.next() {
                Some(TokenTree::Group(group)) if matches!(group.delimiter(), Delimiter::Brace | Delimiter::Parenthesis) => {}
                Some(TokenTree::Punct(p)) if p.as_char() == ';' => {}
                _ => return error("CalamusRecord currently supports non-generic structs only"),
            }
            let name = name.to_string();
            let record_name = name.strip_prefix("r#").unwrap_or(&name);
            return format!(
                "impl ::calamus::schema::Record for {name} {{ const NAME: &'static str = {record_name:?}; }}"
            ).parse().unwrap_or_else(|_| error("could not generate Record implementation"));
        }
    }
    error("CalamusRecord currently supports structs only")
}
