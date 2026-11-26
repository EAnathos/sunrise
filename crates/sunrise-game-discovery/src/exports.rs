//! The source-only module fragments of the API vocabulary, shared with its generator.
use quote::ToTokens;
use std::{collections::BTreeMap, fs, path::Path};
use syn::{Expr, Item, Lit, LitStr, Macro, Token, parse::Parser, punctuated::Punctuated};

/// Generated export fragment filenames share this prefix.
pub const PREFIX: &str = "mod_api_exports_";

/// Return the basename of a literal `include!(concat!(env!("OUT_DIR"), "/file.rs"))`.
/// Callers decide which generated fragments they own.
pub fn out_dir_include(mac: &Macro) -> Option<String> {
    if !mac.path.is_ident("include") {
        return None;
    }
    let Expr::Macro(concat) = mac
        .parse_body_with(|input: syn::parse::ParseStream<'_>| {
            let expr = input.parse::<Expr>()?;
            input.parse::<Option<Token![,]>>()?;
            Ok(expr)
        })
        .ok()?
    else {
        return None;
    };
    if !concat.mac.path.is_ident("concat") {
        return None;
    }
    let args = Punctuated::<Expr, Token![,]>::parse_terminated
        .parse2(concat.mac.tokens)
        .ok()?;
    let mut args = args.into_iter();
    let (Some(Expr::Macro(env)), Some(Expr::Lit(path)), None) =
        (args.next(), args.next(), args.next())
    else {
        return None;
    };
    if !env.mac.path.is_ident("env") || env.mac.parse_body::<LitStr>().ok()?.value() != "OUT_DIR" {
        return None;
    }
    let Lit::Str(path) = path.lit else {
        return None;
    };
    let path = path.value();
    let name = path.strip_prefix('/')?;
    (!name.is_empty() && !name.contains(['/', '\\', ':'])).then(|| name.to_owned())
}

fn collect(
    root: &Path,
    scope: &str,
    items: Vec<Item>,
    out: &mut BTreeMap<String, String>,
) -> Result<(), String> {
    for mut item in items {
        if let Item::Mod(module) = &mut item {
            if let Some((_, items)) = module.content.take() {
                let next = match (scope, module.ident.to_string().as_str()) {
                    ("root", "__private") => "private".to_owned(),
                    ("private", name @ ("built" | "game" | "reload")) => format!("private_{name}"),
                    _ => {
                        return Err(format!(
                            "unsupported export scope {scope}::{}",
                            module.ident
                        ));
                    }
                };
                if !module.attrs.is_empty() {
                    return Err("export scope containers must not carry attributes".into());
                }
                collect(root, &next, items, out)?;
                continue;
            }
            if scope != "root" {
                return Err("out-of-line export modules belong at the API root".into());
            }
            let path = root
                .join("crates/sunrise-mod-vocab/src")
                .join(format!("{}.rs", module.ident));
            let path = if path.is_file() {
                path
            } else {
                path.with_extension("").join("mod.rs")
            };
            let path = path.to_string_lossy();
            module.attrs.push(syn::parse_quote!(#[path = #path]));
        } else if !matches!(item, Item::Use(_)) {
            return Err("export fragments contain only uses and module declarations".into());
        }
        let code = out.entry(scope.to_owned()).or_default();
        code.push_str(&item.to_token_stream().to_string());
        code.push('\n');
    }
    Ok(())
}

/// Collect lexical scope fragments and whether the real generator must append Parts/Host exports.
/// `areas` preserves the caller's catalog ordering; source inventories use the shared sorted enumerator.
pub fn fragments(
    root: &Path,
    areas: Vec<String>,
) -> Result<(BTreeMap<String, String>, bool, bool), String> {
    let directory = root.join("crates/sunrise-mod-vocab/src/exports");
    let mut out = [
        "root",
        "private",
        "private_built",
        "private_game",
        "private_reload",
    ]
    .map(|scope| (scope.to_owned(), String::new()))
    .into_iter()
    .collect();
    let mut has_parts = false;
    let mut has_host = false;
    for area in areas {
        let path = directory.join(format!("{area}.rs"));
        let source = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let file = syn::parse_file(&source).map_err(|e| format!("{}: {e}", path.display()))?;
        has_host |= file.items.iter().any(|item| matches!(item, Item::Mod(module) if module.ident == "host" && module.content.is_none()));
        has_parts |= file.items.iter().any(|item| matches!(item, Item::Mod(module) if module.ident == "parts" && module.content.is_none()));
        collect(root, "root", file.items, &mut out)?;
    }
    Ok((out, has_parts, has_host))
}
