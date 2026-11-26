//! Source-only test identities for CI. Input: PACKAGE<TAB>TARGET<TAB>crate-root<TAB>manifest-directory.
//! Output: JSONL records with package, target, path, line, name, ignored and reason.
use std::{
    collections::BTreeMap,
    fs,
    io::{self, BufRead},
    path::{Component, Path, PathBuf},
};
use sunrise_game_discovery::exports::{PREFIX, out_dir_include};
use syn::{Attribute, Expr, Item, Lit, Meta, parse::Parser};

fn literal(attribute: &Attribute) -> Option<String> {
    let Meta::NameValue(value) = &attribute.meta else {
        return None;
    };
    let Expr::Lit(value) = &value.value else {
        return None;
    };
    let Lit::Str(value) = &value.lit else {
        return None;
    };
    Some(value.value())
}

fn parse(
    manifest: &Path,
    exports: Option<&BTreeMap<String, String>>,
    path: &Path,
    source: &str,
) -> Result<syn::File, String> {
    let mut parsed = syn::parse_file(source).map_err(|e| format!("{}: {e}", path.display()))?;
    parsed.items = expand_items(manifest, exports, parsed.items)?;
    Ok(parsed)
}

fn expand_items(
    manifest: &Path,
    exports: Option<&BTreeMap<String, String>>,
    original: Vec<Item>,
) -> Result<Vec<Item>, String> {
    let mut items = Vec::new();
    for mut item in original {
        if let Item::Mod(child) = &mut item
            && let Some((_, inner)) = &mut child.content
        {
            *inner = expand_items(manifest, exports, std::mem::take(inner))?;
        }
        if let Item::Macro(included) = &mut item
            && included.mac.path.is_ident("include")
        {
            if let Some(name) = out_dir_include(&included.mac)
                && name.starts_with(PREFIX)
            {
                let sources =
                    exports.ok_or("vocabulary exports include without its source fragments")?;
                let source = sources
                    .get(&name)
                    .ok_or_else(|| format!("unknown vocabulary export include: {name}"))?;
                items.extend(syn::parse_file(source).map_err(|e| e.to_string())?.items);
                continue;
            }
            if let Some(path) = manifest_include(included.mac.tokens.clone(), manifest)? {
                let path = syn::LitStr::new(&path, included.mac.path.segments[0].ident.span());
                included.mac.tokens = quote::quote!(#path);
            }
        }
        items.push(item);
    }
    Ok(items)
}

// Evaluate only the compiler's literal concat!(env!("CARGO_MANIFEST_DIR"), "...") form.
// Other build-time includes are not arbitrary code for this source-only tool to execute.
fn manifest_include(
    tokens: proc_macro2::TokenStream,
    manifest: &Path,
) -> Result<Option<String>, String> {
    let Ok(Expr::Macro(expression)) = syn::parse2::<Expr>(tokens) else {
        return Ok(None);
    };
    if !expression.mac.path.is_ident("concat") {
        return Ok(None);
    }
    let arguments = syn::punctuated::Punctuated::<Expr, syn::Token![,]>::parse_terminated
        .parse2(expression.mac.tokens)
        .map_err(|e| e.to_string())?;
    let mut path = String::new();
    let mut manifest_end = None;
    for (index, argument) in arguments.into_iter().enumerate() {
        match argument {
            Expr::Lit(syn::ExprLit {
                lit: Lit::Str(value),
                ..
            }) => {
                path.push_str(&value.value());
            }
            Expr::Macro(value) if value.mac.path.is_ident("env") => {
                let name =
                    syn::parse2::<syn::LitStr>(value.mac.tokens).map_err(|e| e.to_string())?;
                if name.value() != "CARGO_MANIFEST_DIR" {
                    return Ok(None);
                }
                path.push_str(manifest.to_str().ok_or("manifest directory is not UTF-8")?);
                manifest_end = (index == 0).then_some(path.len());
            }
            _ => return Ok(None),
        }
    }
    if cfg!(windows)
        && let Some(end) = manifest_end
        && let Some(suffix) = path[end..].strip_prefix(['/', '\\'])
    {
        // Joining a relative path lets the verbatim base normalize separators and `..`.
        let relative = Path::new(suffix.trim_start_matches(['/', '\\']));
        if matches!(
            relative.components().next(),
            Some(Component::Normal(_) | Component::CurDir | Component::ParentDir)
        ) {
            // Both the manifest and the suffix are already UTF-8.
            return Ok(Some(manifest.join(relative).to_string_lossy().into_owned()));
        }
    }
    Ok(Some(path))
}

fn emit(
    package: &str,
    target: &str,
    root: &Path,
    file: &Path,
    module: &str,
    items: &[Item],
) -> Result<(), String> {
    for item in items {
        match item {
            Item::Mod(child) => {
                if let Some((_, items)) = &child.content {
                    let name = if module.is_empty() {
                        child.ident.to_string()
                    } else {
                        format!("{module}::{}", child.ident)
                    };
                    emit(package, target, root, file, &name, items)?;
                }
            }
            Item::Fn(function)
                if function
                    .attrs
                    .iter()
                    .any(|a| a.path().segments.last().is_some_and(|s| s.ident == "test")) =>
            {
                let name = if module.is_empty() {
                    function.sig.ident.to_string()
                } else {
                    format!("{module}::{}", function.sig.ident)
                };
                let attribute = function.attrs.iter().find(|a| a.path().is_ident("ignore"));
                let reason = match attribute {
                    None => None,
                    Some(attribute) if matches!(attribute.meta, Meta::Path(_)) => None,
                    Some(attribute) => Some(literal(attribute).ok_or_else(|| {
                        format!("{}: {name}: ignore reason must be a string", file.display())
                    })?),
                };
                let relative = file
                    .strip_prefix(root)
                    .map_err(|e| format!("{}: {e}", file.display()))?;
                println!(
                    "{}",
                    serde_json::json!({
                        "package": package, "target": target, "path": relative,
                        "line": function.sig.fn_token.span.start().line, "name": name,
                        "ignored": attribute.is_some(), "reason": reason,
                    })
                );
            }
            _ => {}
        }
    }
    Ok(())
}

fn run() -> Result<(), String> {
    let root = std::env::args_os()
        .nth(1)
        .ok_or("usage: sunrise-game-discovery ROOT [--files] < targets.tsv")?;
    let list_files = std::env::args()
        .nth(2)
        .is_some_and(|flag| flag == "--files");
    let root = PathBuf::from(root)
        .canonicalize()
        .map_err(|e| e.to_string())?;
    let export_directory = root.join("crates/sunrise-mod-vocab/src/exports");
    let exports = if export_directory.is_dir() {
        let (scopes, _, _) = sunrise_game_discovery::exports::fragments(
            &root,
            sunrise_game_discovery::module_files(&export_directory)?,
        )?;
        Some(
            scopes
                .into_iter()
                .map(|(scope, source)| (format!("{PREFIX}{scope}.rs"), source))
                .collect::<BTreeMap<_, _>>(),
        )
    } else {
        None
    };
    for line in io::stdin().lock().lines() {
        let line = line.map_err(|e| e.to_string())?;
        let fields: Vec<_> = line.split('\t').collect();
        let [package, target, path, manifest] = fields.as_slice() else {
            return Err("expected PACKAGE<TAB>TARGET<TAB>crate-root<TAB>manifest-directory".into());
        };
        let manifest = root.join(manifest);
        let file = root.join(path);
        let directory = file
            .parent()
            .ok_or("crate root has no parent")?
            .to_path_buf();
        let files = mod_source::modules::walk_module_files(
            "root".into(),
            file,
            directory,
            false,
            true,
            |path, source| parse(&manifest, exports.as_ref(), path, source),
        )?;
        for file in files {
            let path = file
                .path
                .canonicalize()
                .map_err(|e| format!("{}: {e}", file.path.display()))?;
            if list_files {
                let relative = path
                    .strip_prefix(&root)
                    .map_err(|e| format!("{}: {e}", path.display()))?;
                println!("{}", relative.display());
                continue;
            }
            let source =
                fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let parsed =
                syn::parse_file(&source).map_err(|e| format!("{}: {e}", path.display()))?;
            let module = if file.module == "root" {
                ""
            } else {
                file.module
                    .strip_prefix("root::")
                    .ok_or("module walker returned an unexpected root")?
            };
            emit(package, target, &root, &path, module, &parsed.items)?;
        }
    }
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

#[test]
fn unknown_generated_vocabulary_basename_is_not_a_substring_match() {
    let exports = BTreeMap::from([("mod_api_exports_root.rs".into(), "mod generated;".into())]);
    let path = Path::new("lib.rs");
    let error = parse(
        Path::new("crate"),
        Some(&exports),
        path,
        r#"include!(concat!(env!("OUT_DIR"), "/mod_api_exports_root.rs.bak"));"#,
    )
    .err()
    .unwrap();
    assert_eq!(
        error,
        "unknown vocabulary export include: mod_api_exports_root.rs.bak"
    );
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn manifest_include_joins_relative_suffix_on_verbatim_base() {
        let manifest = Path::new(r"\\?\C:\workspace\crate");
        let includes = [
            quote::quote!(concat!(env!("CARGO_MANIFEST_DIR"), "/../shared/fixture.rs")),
            quote::quote!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                r"\\..\",
                "sha",
                r"red\fixture.rs"
            )),
        ];
        for include in includes {
            assert_eq!(
                manifest_include(include, manifest).unwrap().as_deref(),
                Some(r"\\?\C:\workspace\shared\fixture.rs"),
            );
        }
    }
}
