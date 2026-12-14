//! Derive named scalar field descriptors for non-generic records.
use proc_macro::{Delimiter, TokenStream, TokenTree};
fn error(message:&str)->TokenStream{format!("compile_error!({message:?});").parse().unwrap()}
#[proc_macro_derive(CalamusRecord,attributes(calamus))]
pub fn derive_record(input:TokenStream)->TokenStream{
    let mut tokens=input.into_iter();
    while let Some(token)=tokens.next(){
        if !matches!(token,TokenTree::Ident(ref id) if id.to_string()=="struct"){continue;}
        let Some(TokenTree::Ident(name))=tokens.next() else{return error("expected struct name")};
        let name=name.to_string();
        let record_name=name.strip_prefix("r#").unwrap_or(&name);
        let mut fields=Vec::new();
        match tokens.next(){
            Some(TokenTree::Group(group)) if group.delimiter()==Delimiter::Brace=>{
                let mut part=Vec::new(); let mut depth=0i32;
                for t in group.stream(){
                    if let TokenTree::Punct(p)=&t {
                        match p.as_char(){ '<'=>depth+=1,'>'=>depth-=1,',' if depth==0=>{if !part.is_empty(){fields.push(std::mem::take(&mut part));}continue;},_=>{}}
                    }
                    part.push(t);
                }
                if !part.is_empty(){fields.push(part);}
            }
            Some(TokenTree::Group(group)) if group.delimiter()==Delimiter::Parenthesis=>{},
            Some(TokenTree::Punct(p)) if p.as_char()==';'=>{},
            _=>return error("CalamusRecord supports non-generic structs"),
        }
        let mut descriptors=String::new();let mut arms=String::new();let mut methods=String::new();let mut nested=String::new();let mut nested_get=String::new();
        for part in fields {
            let Some(colon)=part.iter().position(|t|matches!(t,TokenTree::Punct(p) if p.as_char()==':')) else{return error("expected named field")};
            let Some(TokenTree::Ident(field))=part.get(colon.wrapping_sub(1)) else{return error("expected field name")};
            let field=field.to_string();let literal=field.strip_prefix("r#").unwrap_or(&field);
            let ty:TokenStream=part[colon+1..].iter().cloned().collect();let ty=ty.to_string();
            let mut mode=None;
            for token in &part[..colon] {
                if let TokenTree::Group(group)=token && group.delimiter()==Delimiter::Bracket {
                    let mut attr=group.stream().into_iter();
                    if matches!(attr.next(),Some(TokenTree::Ident(id)) if id.to_string()=="calamus"){
                        let Some(TokenTree::Group(args))=attr.next() else{return error("expected #[calamus(nested)] or #[calamus(skip)]")};
                        let arg=args.stream().to_string();
                        if arg!="nested"&&arg!="optional_nested"&&arg!="skip"{return error("unknown calamus attribute")}
                        mode=Some(arg);
                    }
                }
            }
            if mode.as_deref()==Some("skip"){continue}
            if mode.as_deref()==Some("optional_nested"){
                let prefix=format!("{literal}.");
                let inner=format!("<{ty} as ::calamus::schema::OptionalRecord>::Inner");
                nested.push_str(&format!("fields.extend(<{inner} as ::calamus::schema::Record>::fields().into_iter().map(|mut f|{{f.name=format!(\"{{}}{{}}\",{prefix:?},f.name);f.nullable=true;f}}));"));
                nested_get.push_str(&format!("if let Some(child)=name.strip_prefix({prefix:?}){{return ::calamus::schema::OptionalRecord::optional_field(&self.{field},child);}}"));
                methods.push_str(&format!("pub fn field_{literal}<T: ::calamus::schema::FieldValue>(child: ::calamus::schema::FieldRef<{inner},T>)->::calamus::schema::FieldRef<Self,Option<T>>{{::calamus::schema::FieldRef::path(format!(\"{{}}{{}}\",{prefix:?},child.name()))}}"));
                continue;
            }
            if mode.as_deref()==Some("nested"){
                let prefix=format!("{literal}.");
                nested.push_str(&format!("fields.extend(<{ty} as ::calamus::schema::Record>::fields().into_iter().map(|mut f|{{f.name=format!(\"{{}}{{}}\",{prefix:?},f.name);f}}));"));
                nested_get.push_str(&format!("if let Some(child)=name.strip_prefix({prefix:?}){{return ::calamus::schema::Record::field(&self.{field},child);}}"));
                methods.push_str(&format!("pub fn field_{literal}<T: ::calamus::schema::FieldValue>(child: ::calamus::schema::FieldRef<{ty},T>)->::calamus::schema::FieldRef<Self,T>{{::calamus::schema::FieldRef::path(format!(\"{{}}{{}}\",{prefix:?},child.name()))}}"));
                continue;
            }
            descriptors.push_str(&format!("::calamus::schema::Field{{name:{literal:?}.into(),kind:<{ty} as ::calamus::schema::FieldValue>::KIND,nullable:<{ty} as ::calamus::schema::FieldValue>::NULLABLE}},"));
            arms.push_str(&format!("{literal:?}=>Some(::calamus::schema::FieldValue::scalar(&self.{field})),"));
            methods.push_str(&format!("pub fn field_{literal}()->::calamus::schema::FieldRef<Self,{ty}>{{::calamus::schema::FieldRef::new({literal:?})}}"));
        }
        return format!("impl ::calamus::schema::Record for {name}{{const NAME:&'static str={record_name:?}; fn fields()->Vec<::calamus::schema::Field>{{#[allow(unused_mut)] let mut fields=vec![{descriptors}];{nested}fields}} fn field(&self,name:&str)->Option<::calamus::schema::Scalar>{{{nested_get}match name{{{arms}_=>None}}}}}} impl {name}{{{methods}}}").parse().unwrap_or_else(|_|error("could not generate record"));
    }
    error("CalamusRecord supports structs only")
}
