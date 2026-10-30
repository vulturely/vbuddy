use crate::{
    application::ports::SourceRepository,
    domain::{Issue, Result, Source},
};
use proc_macro2::{Delimiter, TokenStream, TokenTree};
use std::{collections::BTreeSet, path::Path};
use syn::{
    parse::Parser,
    punctuated::Punctuated,
    spanned::Spanned,
    visit::{self, Visit},
    Expr, Lit, Meta, Token, UseTree,
};

const SUPPRESSION: &str = "do not suppress dead_code or clippy::too_many_arguments";
const STORAGE: &str = "application/API code must use repository interfaces, not concrete storage";

fn nested(meta: &Meta) -> Vec<Meta> {
    match meta {
        Meta::List(list) => Punctuated::<Meta, Token![,]>::parse_terminated
            .parse2(list.tokens.clone())
            .map(|items| items.into_iter().collect())
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

fn forbidden(meta: &Meta) -> bool {
    let path: Vec<_> = meta
        .path()
        .segments
        .iter()
        .map(|part| part.ident.to_string())
        .collect();
    matches!(path.as_slice(), [name] if ["dead_code", "warnings", "unused"].contains(&name.as_str()))
        || path == ["clippy", "too_many_arguments"]
}

fn suppressed(meta: &Meta) -> bool {
    if meta.path().is_ident("allow") || meta.path().is_ident("expect") {
        return nested(meta).iter().any(forbidden);
    }
    meta.path().is_ident("cfg_attr") && nested(meta).iter().any(suppressed)
}

fn attributes(tokens: TokenStream, issues: &mut Vec<Issue>) {
    let tokens: Vec<_> = tokens.into_iter().collect();
    for (index, token) in tokens.iter().enumerate() {
        if let TokenTree::Punct(punctuation) = token {
            if punctuation.as_char() == '#' {
                let next = index
                    + 1
                    + usize::from(
                        matches!(tokens.get(index + 1), Some(TokenTree::Punct(p)) if p.as_char() == '!'),
                    );
                if let Some(TokenTree::Group(group)) = tokens.get(next) {
                    if group.delimiter() == Delimiter::Bracket
                        && syn::parse2::<Meta>(group.stream()).is_ok_and(|meta| suppressed(&meta))
                    {
                        issues.push(Issue {
                            line: punctuation.span().start().line,
                            message: SUPPRESSION,
                        });
                    }
                }
            }
        }
        if let TokenTree::Group(group) = token {
            attributes(group.stream(), issues);
        }
    }
}

fn storage_path(parts: &[String]) -> bool {
    parts
        .iter()
        .any(|part| ["storage", "rusqlite"].contains(&part.as_str()))
        || parts
            .windows(2)
            .any(|parts| ["std", "tokio"].contains(&parts[0].as_str()) && parts[1] == "fs")
}

fn use_paths(tree: &UseTree, prefix: &mut Vec<String>, paths: &mut Vec<Vec<String>>) {
    match tree {
        UseTree::Path(path) => {
            prefix.push(path.ident.to_string());
            use_paths(&path.tree, prefix, paths);
            prefix.pop();
        }
        UseTree::Name(name) => {
            let mut path = prefix.clone();
            path.push(name.ident.to_string());
            paths.push(path);
        }
        UseTree::Rename(rename) => {
            let mut path = prefix.clone();
            path.push(rename.ident.to_string());
            paths.push(path);
        }
        UseTree::Glob(_) => paths.push(prefix.clone()),
        UseTree::Group(group) => {
            for item in &group.items {
                use_paths(item, prefix, paths);
            }
        }
    }
}

fn cfg_values(meta: &Meta, values: &mut BTreeSet<(String, String)>) {
    if let Meta::NameValue(value) = meta {
        if let Expr::Lit(value_literal) = &value.value {
            if let Lit::Str(literal) = &value_literal.lit {
                if let Some(key) = value.path.get_ident() {
                    values.insert((key.to_string(), literal.value()));
                }
            }
        }
    } else if meta.path().is_ident("all") {
        for item in nested(meta) {
            cfg_values(&item, values);
        }
    }
}

struct Boundaries {
    storage: bool,
    native_device: bool,
    issues: Vec<Issue>,
}
impl Boundaries {
    fn platform_gate(&mut self, item: &syn::ItemMod, platform: &str) {
        let mut values = BTreeSet::new();
        for attribute in &item.attrs {
            if attribute.path().is_ident("cfg") {
                for meta in nested(&attribute.meta) {
                    cfg_values(&meta, &mut values);
                }
            }
        }
        let feature = if self.native_device {
            platform.into()
        } else {
            format!("device-{platform}")
        };
        if !values.contains(&("feature".into(), feature))
            || !values.contains(&("target_os".into(), platform.into()))
        {
            self.issues.push(Issue {
                line: item.span().start().line,
                message: "platform modules require matching OS and opt-in device feature gates",
            });
        }
    }
}
impl<'ast> Visit<'ast> for Boundaries {
    fn visit_path(&mut self, path: &'ast syn::Path) {
        if self.storage
            && storage_path(
                &path
                    .segments
                    .iter()
                    .map(|part| part.ident.to_string())
                    .collect::<Vec<_>>(),
            )
        {
            self.issues.push(Issue {
                line: path.span().start().line,
                message: STORAGE,
            });
        }
        visit::visit_path(self, path);
    }
    fn visit_item_use(&mut self, item: &'ast syn::ItemUse) {
        let mut paths = Vec::new();
        use_paths(&item.tree, &mut Vec::new(), &mut paths);
        if self.storage && paths.iter().any(|path| storage_path(path)) {
            self.issues.push(Issue {
                line: item.span().start().line,
                message: STORAGE,
            });
        }
        visit::visit_item_use(self, item);
    }
    fn visit_item_mod(&mut self, item: &'ast syn::ItemMod) {
        if self.native_device {
            for platform in ["android", "ios", "linux"] {
                if item.ident == platform {
                    self.platform_gate(item, platform);
                }
            }
        }
        for attribute in &item.attrs {
            if let Meta::NameValue(value) = &attribute.meta {
                if !value.path.is_ident("path") {
                    continue;
                }
                if let Expr::Lit(value) = &value.value {
                    if let Lit::Str(literal) = &value.lit {
                        for platform in ["android", "ios", "linux"] {
                            if literal
                                .value()
                                .ends_with(&format!("platform/{platform}.rs"))
                            {
                                self.platform_gate(item, platform);
                            }
                        }
                    }
                }
            }
        }
        visit::visit_item_mod(self, item);
    }
}

pub fn inspect(source: &Source) -> Vec<Issue> {
    let mut issues = Vec::new();
    let path = &source.path;
    if crate::domain::python_artifact(path) {
        return vec![Issue {
            line: 1,
            message: "Python implementation and tests are prohibited; use Rust",
        }];
    }
    let parent = path.parent().unwrap_or(Path::new(""));
    if parent == Path::new("scripts") && path.extension().is_some_and(|value| value == "sh") {
        issues.push(Issue {
            line: 1,
            message: "put scripts in purpose-owned modules",
        });
    }
    if path.extension().is_none_or(|value| value != "rs") {
        return issues;
    }
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("");
    if ([
        "crates/fambuddy/src/application",
        "crates/fambuddy/src/storage/sqlcipher",
    ]
    .iter()
    .any(|root| parent == Path::new(root))
        && name != "mod.rs")
        || (["crates/fambud-simulator/src", "crates/fambuddy-quality/src"]
            .iter()
            .any(|root| parent == Path::new(root))
            && !["main.rs", "lib.rs"].contains(&name))
    {
        issues.push(Issue {
            line: 1,
            message: "put implementation in responsibility-owned Rust modules",
        });
    }
    let Ok(tokens) = source.text.parse::<TokenStream>() else {
        issues.push(Issue {
            line: 1,
            message: "invalid Rust source",
        });
        return issues;
    };
    attributes(tokens, &mut issues);
    let is_test = path.components().any(|part| part.as_os_str() == "tests")
        || path
            .file_stem()
            .is_some_and(|name| name == "tests" || name.to_string_lossy().ends_with("_tests"));
    let layer = path.to_string_lossy();
    let mut visitor = Boundaries {
        storage: !is_test && (layer.contains("/src/application/") || layer.contains("/src/api/")),
        native_device: path.starts_with("crates/fambuddy-device"),
        issues: Vec::new(),
    };
    match syn::parse_file(&source.text) {
        Ok(file) => visitor.visit_file(&file),
        Err(_) => issues.push(Issue {
            line: 1,
            message: "invalid Rust syntax",
        }),
    }
    issues.extend(visitor.issues);
    issues.sort_by_key(|issue| (issue.line, issue.message));
    issues.dedup();
    issues
}

pub fn check(repository: &impl SourceRepository) -> Result<Vec<String>> {
    Ok(repository
        .sources()?
        .iter()
        .flat_map(|source| {
            inspect(source).into_iter().map(|issue| {
                format!(
                    "{}:{}: {}",
                    source.path.display(),
                    issue.line,
                    issue.message
                )
            })
        })
        .collect())
}
