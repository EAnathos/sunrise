//! What a test target's functions reach, by name resolution over its source: the check that keeps prepared test
//! data behind one boundary (`tools/ci/check_ignored_test_rows.py`) reads this.
//!
//! The check seeds three things: the one required acquisition function (the boundary), a string literal read in
//! full (an environment variable) and a string literal that contains a checkout path. A function that spells one
//! of the literals, or that is the boundary, is a seed. Every function, constant and `macro_rules!` of the target
//! that refers to a seed, directly or through others, reaches it. Nothing is listed by hand: a wrapper is a wrapper
//! because of what it refers to.
//!
//! Resolved, as rustc resolves names inside one crate: items of the module (including those of `include!`d
//! fragments and inline modules); `use` items, plain, renamed (`as`), grouped, nested and `self`, in any module,
//! followed through chains of re-exports; glob imports of the crate's own modules (`use super::*`); the `crate`,
//! `self`, `super` and `Self` prefixes; paths through modules; associated functions of `impl` blocks and of trait
//! default bodies (`Type::function`, `Self::function`, `self.method()` on the impl's own type); constants and
//! statics; `macro_rules!` macros by name, with the paths in their bodies and in the tokens of every macro call;
//! functions passed as values.
//!
//! Not resolved, and refused when a seed is involved: a path that enters the crate's own names (a module, a type,
//! a glob that may come from outside) and does not end at a definition, spelled like a function that reaches a seed
//! (a function from a glob of another crate, a module that does not hold it, a generated or trait-provided
//! associated function); and a method call on an unknown receiver whose name is shared by a function that reaches a
//! seed and one that does not. Those come out as `unresolved` records, never as silence. A path that leaves the
//! crate by its first segment (`std::`, another crate's name) is not followed: a fixture helper in another crate is
//! that crate's own target. Methods on other receivers are matched by name among the crate's impl blocks: a call
//! reaches a seed only when every method of that name does.
//!
//! The records, one JSON object per line:
//! * `reaches`: `seed` (`boundary` or `legacy`), `package`, `target`, `path`, `line`, `name` (the module path and
//!   name, as the test inventory writes a test's), `test`, `chain` (the names from this function to the seed).
//! * `unresolved`: the same identity, `seed` the kind of function the reference is spelled like, and `reference`.
//!
//! Not control-flow analysis: whether a call runs is not asked, only whether the source names it.

use proc_macro2::{Delimiter, TokenStream, TokenTree};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use syn::{
    Attribute, Block, Expr, ExprMethodCall, ExprPath, FnArg, ImplItem, Item, ItemUse, LitStr,
    Macro, PatIdent, Signature, TraitItem, Type, UseTree, visit::Visit,
};

/// What a search starts from.
#[derive(Clone, Default)]
pub struct Seeds {
    /// The file (a path suffix) and name of the required acquisition function.
    pub boundary_file: String,
    pub boundary_name: String,
    /// String literals that are an acquisition when spelled in full (an environment variable).
    pub exact_literals: Vec<String>,
    /// String literals that are an acquisition when they contain this (a path into the checkout).
    pub literal_fragments: Vec<String>,
}

impl Seeds {
    /// Whether `source` spells anything a search starts from. A target none of whose files does reaches nothing.
    pub fn mentions(&self, source: &str) -> bool {
        source.contains(&self.boundary_name)
            || self
                .exact_literals
                .iter()
                .any(|exact| source.contains(exact.as_str()))
            || self
                .literal_fragments
                .iter()
                .any(|part| source.contains(part.as_str()))
    }
}

/// Whether the attributes make a function a test, as the test inventory counts one.
pub fn is_test(attributes: &[Attribute]) -> bool {
    attributes
        .iter()
        .any(|a| a.path().segments.last().is_some_and(|s| s.ident == "test"))
}

const CRATE: usize = 0;
const THIS: usize = 1;
const SUPER: usize = 2;
const SELF_TYPE: usize = 3;
const NONE: usize = usize::MAX;

#[derive(Default)]
struct Interner {
    ids: HashMap<String, usize>,
    names: Vec<String>,
}

impl Interner {
    fn id(&mut self, name: &str) -> usize {
        if let Some(&id) = self.ids.get(name) {
            return id;
        }
        self.names.push(name.to_owned());
        self.ids.insert(name.to_owned(), self.names.len() - 1);
        self.names.len() - 1
    }

    fn name(&self, id: usize) -> &str {
        &self.names[id]
    }
}

/// A reference as a body spells it.
#[derive(Clone, PartialEq, Eq, Hash)]
enum Raw {
    Path(Vec<String>),
    /// A method call; whether its receiver is `self`.
    Method(String, bool),
    Macro(String),
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum Key {
    Path(Vec<usize>),
    Method(usize),
    SelfMethod(usize),
    Macro(usize),
}

/// What one body refers to, as written.
struct Body {
    refs: HashSet<Raw>,
    locals: HashSet<String>,
    literal: bool,
    /// `use` items inside the body: bound in its module, which can only add to what a name may mean.
    uses: Vec<UseTree>,
}

struct Scan<'a> {
    seeds: &'a Seeds,
    body: Body,
}

impl<'a> Scan<'a> {
    fn new(seeds: &'a Seeds) -> Self {
        Self {
            seeds,
            body: Body {
                refs: HashSet::new(),
                locals: HashSet::new(),
                literal: false,
                uses: Vec::new(),
            },
        }
    }

    fn literal(&mut self, value: &str) {
        self.body.literal |= self.seeds.exact_literals.iter().any(|exact| exact == value)
            || self
                .seeds
                .literal_fragments
                .iter()
                .any(|part| value.contains(part.as_str()));
    }

    /// The names and literals of a macro's tokens, which no syntax tree holds: every chain of identifiers is a
    /// path (a call, or a value), `name!` a macro call, `.name(` a method call.
    fn tokens(&mut self, stream: TokenStream) {
        let trees: Vec<TokenTree> = stream.into_iter().collect();
        let mut at = 0;
        while at < trees.len() {
            match &trees[at] {
                TokenTree::Group(group) => self.tokens(group.stream()),
                TokenTree::Literal(literal) => {
                    let text = literal.to_string();
                    let inner = text
                        .strip_prefix('"')
                        .and_then(|rest| rest.strip_suffix('"'))
                        .unwrap_or(&text);
                    self.literal(inner);
                }
                TokenTree::Punct(_) => {}
                TokenTree::Ident(first) => {
                    let after_dot = at > 0
                        && matches!(&trees[at - 1], TokenTree::Punct(p) if p.as_char() == '.');
                    let mut segments = vec![first.to_string()];
                    let mut end = at + 1;
                    while let (
                        Some(TokenTree::Punct(a)),
                        Some(TokenTree::Punct(b)),
                        Some(TokenTree::Ident(next)),
                    ) = (trees.get(end), trees.get(end + 1), trees.get(end + 2))
                    {
                        if a.as_char() != ':' || b.as_char() != ':' {
                            break;
                        }
                        segments.push(next.to_string());
                        end += 3;
                    }
                    let called = matches!(trees.get(end), Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Parenthesis);
                    let bang = matches!(trees.get(end), Some(TokenTree::Punct(p)) if p.as_char() == '!')
                        && matches!(trees.get(end + 1), Some(TokenTree::Group(_)));
                    if after_dot {
                        if called && segments.len() == 1 {
                            self.body
                                .refs
                                .insert(Raw::Method(segments.remove(0), false));
                        }
                    } else if bang {
                        if let Some(last) = segments.pop() {
                            self.body.refs.insert(Raw::Macro(last));
                        }
                    } else {
                        self.body.refs.insert(Raw::Path(segments));
                    }
                    at = end;
                    continue;
                }
            }
            at += 1;
        }
    }
}

impl<'ast> Visit<'ast> for Scan<'_> {
    // `#[ignore = "..."]` and doc comments are not what a body reads.
    fn visit_attribute(&mut self, _: &'ast Attribute) {}

    fn visit_expr_path(&mut self, node: &'ast ExprPath) {
        let segments: Vec<String> = node
            .path
            .segments
            .iter()
            .map(|s| s.ident.to_string())
            .collect();
        if segments != ["self"] {
            self.body.refs.insert(Raw::Path(segments));
        }
        syn::visit::visit_expr_path(self, node);
    }

    fn visit_expr_method_call(&mut self, node: &'ast ExprMethodCall) {
        let on_self = matches!(&*node.receiver, Expr::Path(p) if p.qself.is_none() && p.path.is_ident("self"));
        self.body
            .refs
            .insert(Raw::Method(node.method.to_string(), on_self));
        syn::visit::visit_expr_method_call(self, node);
    }

    fn visit_macro(&mut self, node: &'ast Macro) {
        if let Some(last) = node.path.segments.last() {
            self.body.refs.insert(Raw::Macro(last.ident.to_string()));
        }
        self.tokens(node.tokens.clone());
    }

    fn visit_item_use(&mut self, node: &'ast ItemUse) {
        self.body.uses.push(node.tree.clone());
    }

    fn visit_pat_ident(&mut self, node: &'ast PatIdent) {
        self.body.locals.insert(node.ident.to_string());
        syn::visit::visit_pat_ident(self, node);
    }

    fn visit_lit_str(&mut self, node: &'ast LitStr) {
        self.literal(&node.value());
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Function,
    Constant,
    Macro,
}

struct Node {
    name: usize,
    module: usize,
    file: usize,
    line: usize,
    kind: Kind,
    test: bool,
    imp: Option<usize>,
    refs: Vec<usize>,
    locals: Vec<usize>,
    literal: bool,
}

/// The identity of a node before it is added.
struct Head {
    module: usize,
    file: usize,
    line: usize,
    name: String,
    kind: Kind,
    test: bool,
    imp: Option<usize>,
}

/// An `impl` block, or a trait with default bodies, whose functions attach to the type it names.
struct Imp {
    module: usize,
    owner: Option<usize>,
    self_path: Option<Vec<usize>>,
    nodes: Vec<usize>,
}

#[derive(Default)]
struct Module {
    path: String,
    parent: Option<usize>,
    values: HashMap<usize, Vec<usize>>,
    types: HashMap<usize, usize>,
    children: HashMap<usize, usize>,
    bindings: Vec<(usize, Vec<usize>)>,
    globs: Vec<Vec<usize>>,
}

/// Where a path leads.
#[derive(Clone)]
enum Found {
    Nodes(Vec<usize>),
    Module(usize),
    Type(usize),
    /// Out of the crate by its first segment, or a name nothing in the crate could supply.
    Foreign,
    /// Into the crate's own names and not to a definition: the last segment asked for, and whether it was
    /// looked up on a type (a method) rather than in a module.
    Unknown(usize, bool),
    /// Not bound here; whether a glob that may come from outside could have supplied it.
    Missing(bool),
}

#[derive(Clone, Default)]
struct Outcome {
    nodes: Vec<usize>,
    unknown: Option<(usize, bool)>,
}

type Memo = HashMap<(usize, Option<usize>, usize), Outcome>;

/// A target's source, added file by file, then searched.
pub struct Analysis {
    seeds: Seeds,
    names: Interner,
    keys: Vec<Key>,
    key_ids: HashMap<Key, usize>,
    modules: Vec<Module>,
    module_ids: HashMap<String, usize>,
    /// The associated functions of each type, by name.
    types: Vec<HashMap<usize, Vec<usize>>>,
    type_ids: HashMap<(usize, usize), usize>,
    nodes: Vec<Node>,
    imps: Vec<Imp>,
    files: Vec<String>,
    macros: HashMap<usize, Vec<usize>>,
    methods: HashMap<usize, Vec<usize>>,
}

struct Edges {
    direct: Vec<Vec<usize>>,
    methods: Vec<Vec<usize>>,
}

impl Analysis {
    pub fn new(seeds: Seeds) -> Self {
        let mut names = Interner::default();
        for fixed in ["crate", "self", "super", "Self"] {
            names.id(fixed);
        }
        let mut analysis = Self {
            seeds,
            names,
            keys: Vec::new(),
            key_ids: HashMap::new(),
            modules: vec![Module::default()],
            module_ids: HashMap::new(),
            types: Vec::new(),
            type_ids: HashMap::new(),
            nodes: Vec::new(),
            imps: Vec::new(),
            files: Vec::new(),
            macros: HashMap::new(),
            methods: HashMap::new(),
        };
        analysis.module_ids.insert(String::new(), 0);
        analysis
    }

    /// Adds one source file as a part of `module` (`a::b`, empty for the crate root); `file` is how its records
    /// name it.
    pub fn add(&mut self, module: &str, file: &str, source: &str) -> Result<(), String> {
        let parsed = syn::parse_file(source).map_err(|e| format!("{file}: {e}"))?;
        let module = self.module(module);
        self.files.push(file.to_owned());
        self.items(module, self.files.len() - 1, &parsed.items);
        Ok(())
    }

    fn module(&mut self, path: &str) -> usize {
        if let Some(&id) = self.module_ids.get(path) {
            return id;
        }
        let (parent_path, name) = path.rsplit_once("::").unwrap_or(("", path));
        let parent = self.module(parent_path);
        let id = self.modules.len();
        self.modules.push(Module {
            path: path.to_owned(),
            parent: Some(parent),
            ..Module::default()
        });
        self.module_ids.insert(path.to_owned(), id);
        let name = self.names.id(name);
        self.modules[parent].children.insert(name, id);
        id
    }

    fn key(&mut self, raw: Raw) -> usize {
        let key = match raw {
            Raw::Path(segments) => {
                let mut ids = Vec::with_capacity(segments.len());
                for segment in &segments {
                    ids.push(self.names.id(segment));
                }
                Key::Path(ids)
            }
            Raw::Method(name, on_self) => {
                let id = self.names.id(&name);
                if on_self {
                    Key::SelfMethod(id)
                } else {
                    Key::Method(id)
                }
            }
            Raw::Macro(name) => Key::Macro(self.names.id(&name)),
        };
        if let Some(&id) = self.key_ids.get(&key) {
            return id;
        }
        self.keys.push(key.clone());
        self.key_ids.insert(key, self.keys.len() - 1);
        self.keys.len() - 1
    }

    fn node(&mut self, head: Head, body: Body) -> usize {
        for tree in &body.uses {
            self.uses(head.module, tree, &mut Vec::new());
        }
        let name = self.names.id(&head.name);
        let mut refs = Vec::with_capacity(body.refs.len());
        for raw in body.refs {
            refs.push(self.key(raw));
        }
        refs.sort_unstable();
        let mut locals = Vec::with_capacity(body.locals.len());
        for local in &body.locals {
            locals.push(self.names.id(local));
        }
        let id = self.nodes.len();
        self.nodes.push(Node {
            name,
            module: head.module,
            file: head.file,
            line: head.line,
            kind: head.kind,
            test: head.test,
            imp: head.imp,
            refs,
            locals,
            literal: body.literal,
        });
        if head.kind == Kind::Macro {
            self.macros.entry(name).or_default().push(id);
        }
        id
    }

    fn function(
        &mut self,
        (module, file, imp): (usize, usize, Option<usize>),
        attributes: &[Attribute],
        signature: &Signature,
        block: &Block,
    ) -> usize {
        let mut scan = Scan::new(&self.seeds);
        for input in &signature.inputs {
            if let FnArg::Typed(typed) = input {
                scan.visit_pat(&typed.pat);
            }
        }
        scan.visit_block(block);
        let body = scan.body;
        let head = Head {
            module,
            file,
            line: signature.ident.span().start().line,
            name: signature.ident.to_string(),
            kind: Kind::Function,
            test: is_test(attributes),
            imp,
        };
        self.node(head, body)
    }

    fn define(&mut self, module: usize, ident: &syn::Ident) -> usize {
        let name = self.names.id(&ident.to_string());
        if let Some(&id) = self.type_ids.get(&(module, name)) {
            return id;
        }
        self.types.push(HashMap::new());
        let id = self.types.len() - 1;
        self.type_ids.insert((module, name), id);
        self.modules[module].types.insert(name, id);
        id
    }

    fn uses(&mut self, module: usize, tree: &UseTree, prefix: &mut Vec<usize>) {
        match tree {
            UseTree::Path(path) => {
                prefix.push(self.names.id(&path.ident.to_string()));
                self.uses(module, &path.tree, prefix);
                prefix.pop();
            }
            UseTree::Name(name) => {
                let ident = name.ident.to_string();
                if ident == "self" {
                    if let Some(&last) = prefix.last() {
                        self.modules[module].bindings.push((last, prefix.clone()));
                    }
                } else {
                    let id = self.names.id(&ident);
                    let mut path = prefix.clone();
                    path.push(id);
                    self.modules[module].bindings.push((id, path));
                }
            }
            UseTree::Rename(rename) => {
                let alias = rename.rename.to_string();
                if alias == "_" {
                    return;
                }
                let alias = self.names.id(&alias);
                let mut path = prefix.clone();
                let target = rename.ident.to_string();
                if target != "self" {
                    path.push(self.names.id(&target));
                }
                self.modules[module].bindings.push((alias, path));
            }
            UseTree::Glob(_) => self.modules[module].globs.push(prefix.clone()),
            UseTree::Group(group) => {
                for item in &group.items {
                    self.uses(module, item, prefix);
                }
            }
        }
    }

    fn items(&mut self, module: usize, file: usize, items: &[Item]) {
        for item in items {
            match item {
                Item::Fn(function) => {
                    let node = self.function(
                        (module, file, None),
                        &function.attrs,
                        &function.sig,
                        &function.block,
                    );
                    let name = self.nodes[node].name;
                    self.modules[module]
                        .values
                        .entry(name)
                        .or_default()
                        .push(node);
                }
                Item::Const(constant) => {
                    let mut scan = Scan::new(&self.seeds);
                    scan.visit_expr(&constant.expr);
                    let body = scan.body;
                    self.value(module, file, &constant.ident, body);
                }
                Item::Static(constant) => {
                    let mut scan = Scan::new(&self.seeds);
                    scan.visit_expr(&constant.expr);
                    let body = scan.body;
                    self.value(module, file, &constant.ident, body);
                }
                Item::Macro(defined) if defined.mac.path.is_ident("macro_rules") => {
                    if let Some(ident) = &defined.ident {
                        let mut scan = Scan::new(&self.seeds);
                        scan.tokens(defined.mac.tokens.clone());
                        let body = scan.body;
                        let head = Head {
                            module,
                            file,
                            line: ident.span().start().line,
                            name: ident.to_string(),
                            kind: Kind::Macro,
                            test: false,
                            imp: None,
                        };
                        self.node(head, body);
                    }
                }
                Item::Use(used) => self.uses(module, &used.tree, &mut Vec::new()),
                Item::Mod(declared) => {
                    let path = if self.modules[module].path.is_empty() {
                        declared.ident.to_string()
                    } else {
                        format!("{}::{}", self.modules[module].path, declared.ident)
                    };
                    let child = self.module(&path);
                    if let Some((_, inner)) = &declared.content {
                        self.items(child, file, inner);
                    }
                }
                Item::Struct(defined) => {
                    self.define(module, &defined.ident);
                }
                Item::Enum(defined) => {
                    self.define(module, &defined.ident);
                }
                Item::Union(defined) => {
                    self.define(module, &defined.ident);
                }
                Item::Type(defined) => {
                    self.define(module, &defined.ident);
                }
                Item::Trait(defined) => {
                    self.define(module, &defined.ident);
                    let owner = self.names.id(&defined.ident.to_string());
                    let imp = self.imps.len();
                    self.imps.push(Imp {
                        module,
                        owner: Some(owner),
                        self_path: Some(vec![owner]),
                        nodes: Vec::new(),
                    });
                    for entry in &defined.items {
                        if let TraitItem::Fn(function) = entry
                            && let Some(block) = &function.default
                        {
                            let node = self.function(
                                (module, file, Some(imp)),
                                &function.attrs,
                                &function.sig,
                                block,
                            );
                            self.method(imp, node);
                        }
                    }
                }
                Item::Impl(implementation) => {
                    let self_path = match &*implementation.self_ty {
                        Type::Path(path) => Some(
                            path.path
                                .segments
                                .iter()
                                .map(|segment| self.names.id(&segment.ident.to_string()))
                                .collect::<Vec<_>>(),
                        ),
                        _ => None,
                    };
                    let imp = self.imps.len();
                    self.imps.push(Imp {
                        module,
                        owner: self_path.as_ref().and_then(|path| path.last().copied()),
                        self_path,
                        nodes: Vec::new(),
                    });
                    for entry in &implementation.items {
                        if let ImplItem::Fn(function) = entry {
                            let node = self.function(
                                (module, file, Some(imp)),
                                &function.attrs,
                                &function.sig,
                                &function.block,
                            );
                            self.method(imp, node);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn value(&mut self, module: usize, file: usize, ident: &syn::Ident, body: Body) {
        let head = Head {
            module,
            file,
            line: ident.span().start().line,
            name: ident.to_string(),
            kind: Kind::Constant,
            test: false,
            imp: None,
        };
        let node = self.node(head, body);
        let name = self.nodes[node].name;
        self.modules[module]
            .values
            .entry(name)
            .or_default()
            .push(node);
    }

    fn method(&mut self, imp: usize, node: usize) {
        self.imps[imp].nodes.push(node);
        self.methods
            .entry(self.nodes[node].name)
            .or_default()
            .push(node);
    }

    fn lookup(&self, module: usize, name: usize, seen: &mut Vec<(usize, usize)>) -> Found {
        if seen.contains(&(module, name)) {
            return Found::Missing(false);
        }
        seen.push((module, name));
        let found = self.lookup_here(module, name, seen);
        seen.pop();
        found
    }

    fn lookup_here(&self, module: usize, name: usize, seen: &mut Vec<(usize, usize)>) -> Found {
        let data = &self.modules[module];
        if let Some(nodes) = data.values.get(&name) {
            return Found::Nodes(nodes.clone());
        }
        if let Some(&id) = data.types.get(&name) {
            return Found::Type(id);
        }
        if let Some(&id) = data.children.get(&name) {
            return Found::Module(id);
        }
        if let Some((_, path)) = data.bindings.iter().find(|(bound, _)| *bound == name) {
            return self.resolve(module, None, path, seen);
        }
        let mut outside = false;
        for glob in &data.globs {
            match self.resolve(module, None, glob, seen) {
                Found::Module(target) => match self.lookup(target, name, seen) {
                    Found::Missing(inner) => outside |= inner,
                    found => return found,
                },
                _ => outside = true,
            }
        }
        Found::Missing(outside)
    }

    /// `path` as written in `module`; `self_type` is what `Self` means there.
    fn resolve(
        &self,
        module: usize,
        self_type: Option<usize>,
        path: &[usize],
        seen: &mut Vec<(usize, usize)>,
    ) -> Found {
        let Some((&first, rest)) = path.split_first() else {
            return Found::Foreign;
        };
        let last = path[path.len() - 1];
        let mut found = match first {
            CRATE => Found::Module(0),
            THIS => Found::Module(module),
            SUPER => match self.modules[module].parent {
                Some(parent) => Found::Module(parent),
                None => Found::Unknown(last, false),
            },
            SELF_TYPE => match self_type {
                Some(id) => Found::Type(id),
                None => Found::Unknown(last, true),
            },
            _ => match self.lookup(module, first, seen) {
                // A glob of another crate may hold a bare name; a path that starts with an unbound name is
                // that crate's own (or the standard library's).
                Found::Missing(true) if rest.is_empty() => return Found::Unknown(last, false),
                Found::Missing(_) => return Found::Foreign,
                found => found,
            },
        };
        for &segment in rest {
            found = match found {
                Found::Module(inside) => match segment {
                    THIS => Found::Module(inside),
                    SUPER => match self.modules[inside].parent {
                        Some(parent) => Found::Module(parent),
                        None => Found::Unknown(segment, false),
                    },
                    _ => match self.lookup(inside, segment, seen) {
                        Found::Missing(_) => Found::Unknown(segment, false),
                        found => found,
                    },
                },
                Found::Type(id) => match self.types[id].get(&segment) {
                    Some(nodes) => Found::Nodes(nodes.clone()),
                    None => Found::Unknown(segment, true),
                },
                Found::Foreign => return Found::Foreign,
                Found::Unknown(name, typed) => return Found::Unknown(name, typed),
                Found::Nodes(_) | Found::Missing(_) => return Found::Unknown(segment, false),
            };
        }
        found
    }

    fn outcome<'m>(
        &self,
        memo: &'m mut Memo,
        at: (usize, Option<usize>, usize),
        path: &[usize],
    ) -> &'m Outcome {
        memo.entry(at)
            .or_insert_with(|| match self.resolve(at.0, at.1, path, &mut Vec::new()) {
                Found::Nodes(nodes) => Outcome {
                    nodes,
                    unknown: None,
                },
                Found::Unknown(name, typed) => Outcome {
                    nodes: Vec::new(),
                    unknown: Some((name, typed)),
                },
                _ => Outcome::default(),
            })
    }

    /// The type each impl block is for, once every module is known; then each function attached to its type.
    fn link(&mut self) -> Vec<Option<usize>> {
        let mut types = vec![None; self.imps.len()];
        let mut attach = Vec::new();
        for (index, imp) in self.imps.iter().enumerate() {
            let Some(path) = &imp.self_path else { continue };
            if let Found::Type(id) = self.resolve(imp.module, None, path, &mut Vec::new()) {
                types[index] = Some(id);
                for &node in &imp.nodes {
                    attach.push((id, self.nodes[node].name, node));
                }
            }
        }
        for (id, name, node) in attach {
            self.types[id].entry(name).or_default().push(node);
        }
        types
    }

    /// Everything that reaches a seed; a `blocked` node is never reached through (the boundary is not itself an
    /// acquisition a test must be refused for).
    fn reach(&self, edges: &Edges, seeds: Vec<bool>, blocked: &[bool]) -> (Vec<bool>, Vec<usize>) {
        let mut hit = seeds;
        let mut via = vec![NONE; self.nodes.len()];
        loop {
            let mut changed = false;
            for node in 0..self.nodes.len() {
                if hit[node] || blocked[node] {
                    continue;
                }
                let step = edges.direct[node]
                    .iter()
                    .copied()
                    .find(|&callee| hit[callee])
                    .or_else(|| {
                        edges.methods[node].iter().find_map(|name| {
                            let all = &self.methods[name];
                            all.iter().all(|&callee| hit[callee]).then(|| all[0])
                        })
                    });
                if let Some(callee) = step {
                    hit[node] = true;
                    via[node] = callee;
                    changed = true;
                }
            }
            if !changed {
                return (hit, via);
            }
        }
    }

    fn qualified(&self, node: usize) -> String {
        let node = &self.nodes[node];
        let mut parts = Vec::new();
        if !self.modules[node.module].path.is_empty() {
            parts.push(self.modules[node.module].path.clone());
        }
        if let Some(owner) = node.imp.and_then(|imp| self.imps[imp].owner) {
            parts.push(self.names.name(owner).to_owned());
        }
        parts.push(self.names.name(node.name).to_owned());
        let qualified = parts.join("::");
        if node.kind == Kind::Macro {
            format!("{qualified}!")
        } else {
            qualified
        }
    }

    /// The names from the function `start` calls to the seed, then `tail` if the seed reads a literal.
    fn chain(&self, via: &[usize], start: usize, tail: Option<&str>) -> String {
        let mut parts = Vec::new();
        let mut at = start;
        while via[at] != NONE && parts.len() < 32 {
            at = via[at];
            parts.push(self.names.name(self.nodes[at].name).to_owned());
        }
        parts.extend(tail.map(str::to_owned));
        parts.join(" -> ")
    }

    fn spelled(&self, key: &Key) -> String {
        let join = |path: &[usize]| {
            path.iter()
                .map(|&segment| self.names.name(segment))
                .collect::<Vec<_>>()
                .join("::")
        };
        match key {
            Key::Path(path) => join(path),
            Key::Method(name) | Key::SelfMethod(name) => format!(".{}()", self.names.name(*name)),
            Key::Macro(name) => format!("{}!", self.names.name(*name)),
        }
    }

    /// Every function, constant and macro that reaches a seed, and every reference that spells one and does not
    /// resolve, for `package`'s `target`.
    pub fn finish(mut self, package: &str, target: &str) -> Vec<Value> {
        let impl_types = self.link();
        let count = self.nodes.len();
        let mut memo = Memo::new();
        let mut edges = Edges {
            direct: vec![Vec::new(); count],
            methods: vec![Vec::new(); count],
        };
        for index in 0..count {
            let node = &self.nodes[index];
            let own_type = node.imp.and_then(|imp| impl_types[imp]);
            for &id in &node.refs {
                match &self.keys[id] {
                    Key::Path(path) => {
                        let on = if path[0] == SELF_TYPE { own_type } else { None };
                        let outcome = self.outcome(&mut memo, (node.module, on, id), path);
                        edges.direct[index].extend(outcome.nodes.iter().copied());
                    }
                    Key::Method(name) => {
                        if self.methods.contains_key(name) {
                            edges.methods[index].push(*name);
                        }
                    }
                    Key::SelfMethod(name) => {
                        match own_type.and_then(|id| self.types[id].get(name)) {
                            Some(nodes) => edges.direct[index].extend(nodes.iter().copied()),
                            None if self.methods.contains_key(name) => {
                                edges.methods[index].push(*name)
                            }
                            None => {}
                        }
                    }
                    Key::Macro(name) => {
                        if let Some(nodes) = self.macros.get(name) {
                            edges.direct[index].extend(nodes.iter().copied());
                        }
                    }
                }
            }
        }
        let boundary: Vec<bool> = self
            .nodes
            .iter()
            .map(|node| {
                node.kind == Kind::Function
                    && node.imp.is_none()
                    && self.names.name(node.name) == self.seeds.boundary_name
                    && self.files[node.file].ends_with(&self.seeds.boundary_file)
            })
            .collect();
        let literal: Vec<bool> = self
            .nodes
            .iter()
            .zip(&boundary)
            .map(|(node, boundary)| node.literal && !boundary)
            .collect();
        let (boundary_hit, boundary_via) =
            self.reach(&edges, boundary.clone(), &vec![false; count]);
        let (legacy_hit, legacy_via) = self.reach(&edges, literal.clone(), &boundary);
        let mut records = Vec::new();
        let put = |records: &mut Vec<Value>, node: usize, mut record: Value| {
            let object = record.as_object_mut().expect("a record is an object");
            object.insert("package".into(), json!(package));
            object.insert("target".into(), json!(target));
            object.insert("path".into(), json!(self.files[self.nodes[node].file]));
            object.insert("line".into(), json!(self.nodes[node].line));
            object.insert("name".into(), json!(self.qualified(node)));
            object.insert("test".into(), json!(self.nodes[node].test));
            records.push(record);
        };
        for node in 0..count {
            if boundary_hit[node] && !boundary[node] {
                let chain = self.chain(&boundary_via, node, None);
                put(
                    &mut records,
                    node,
                    json!({"kind": "reaches", "seed": "boundary", "chain": chain}),
                );
            }
            if legacy_hit[node] {
                let chain = self.chain(&legacy_via, node, Some("reads the prepared root"));
                put(
                    &mut records,
                    node,
                    json!({"kind": "reaches", "seed": "legacy", "chain": chain}),
                );
            }
        }
        // What spells a function that reaches a seed and does not resolve to a definition. Functions of impl
        // blocks are named apart from the rest: a module path never leads to one, a type does.
        let names_of = |hit: &[bool], methods: bool| -> HashSet<usize> {
            (0..count)
                .filter(|&node| hit[node] && self.nodes[node].imp.is_some() == methods)
                .map(|node| self.nodes[node].name)
                .collect()
        };
        let classes = [
            (
                "boundary",
                &boundary_hit,
                names_of(&boundary_hit, false),
                names_of(&boundary_hit, true),
            ),
            (
                "legacy",
                &legacy_hit,
                names_of(&legacy_hit, false),
                names_of(&legacy_hit, true),
            ),
        ];
        for node in 0..count {
            let data = &self.nodes[node];
            let own_type = data.imp.and_then(|imp| impl_types[imp]);
            for &id in &data.refs {
                for (seed, hit, free, associated) in &classes {
                    let refused = match &self.keys[id] {
                        Key::Path(path) => {
                            let on = if path[0] == SELF_TYPE { own_type } else { None };
                            let unknown = memo
                                .get(&(data.module, on, id))
                                .and_then(|outcome| outcome.unknown);
                            // A name the body binds itself is not an import.
                            let local = path.len() == 1 && data.locals.contains(&path[0]);
                            unknown.is_some_and(|(name, typed)| {
                                let names = if typed { associated } else { free };
                                !local && names.contains(&name)
                            })
                        }
                        Key::Method(name) | Key::SelfMethod(name) => {
                            let exact = matches!(&self.keys[id], Key::SelfMethod(_))
                                && own_type.is_some_and(|id| self.types[id].contains_key(name));
                            !exact
                                && self.methods.get(name).is_some_and(|all| {
                                    let reaching =
                                        all.iter().filter(|&&callee| hit[callee]).count();
                                    reaching > 0 && reaching < all.len()
                                })
                        }
                        Key::Macro(_) => false,
                    };
                    if refused {
                        let reference = self.spelled(&self.keys[id]);
                        put(
                            &mut records,
                            node,
                            json!({"kind": "unresolved", "seed": seed, "reference": reference}),
                        );
                    }
                }
            }
        }
        records
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seeds() -> Seeds {
        Seeds {
            boundary_file: "fixtures.rs".into(),
            boundary_name: "prepared_root".into(),
            exact_literals: vec!["PREPARED_ROOT".into()],
            literal_fragments: vec![".prepared/checkout".into()],
        }
    }

    /// Records of a crate given as (module, file, source).
    fn run(sources: &[(&str, &str, &str)]) -> Vec<Value> {
        let mut analysis = Analysis::new(seeds());
        for (module, file, source) in sources {
            analysis.add(module, file, source).unwrap();
        }
        analysis.finish("pkg", "lib")
    }

    fn names(records: &[Value], kind: &str, seed: &str) -> Vec<String> {
        let mut found: Vec<String> = records
            .iter()
            .filter(|r| r["kind"] == kind && r["seed"] == seed)
            .map(|r| r["name"].as_str().unwrap().to_owned())
            .collect();
        found.sort();
        found
    }

    fn chain(records: &[Value], name: &str, seed: &str) -> String {
        records
            .iter()
            .find(|r| r["kind"] == "reaches" && r["seed"] == seed && r["name"] == name)
            .unwrap_or_else(|| panic!("{name} does not reach the {seed} seed"))["chain"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    const FIXTURES: &str =
        "pub fn prepared_root() -> std::path::PathBuf { std::path::PathBuf::new() }";

    #[test]
    fn a_test_reaches_the_boundary_through_helpers_of_other_modules() {
        let records = run(&[
            ("", "lib.rs", "mod fixtures; mod helper; mod tests;"),
            ("fixtures", "fixtures.rs", FIXTURES),
            (
                "helper",
                "helper.rs",
                "pub fn with_root<R>(run: impl FnOnce(&std::path::Path) -> R) -> R {
                     run(&crate::fixtures::prepared_root())
                 }",
            ),
            (
                "tests",
                "tests.rs",
                "use crate::helper::with_root;
                 #[test] fn routed() { with_root(|root| drop(root)); }
                 #[test] fn synthetic() { let root = std::path::Path::new(\"prepared_root\"); drop(root); }",
            ),
        ]);
        assert_eq!(
            names(&records, "reaches", "boundary"),
            ["helper::with_root", "tests::routed"]
        );
        assert_eq!(
            chain(&records, "tests::routed", "boundary"),
            "with_root -> prepared_root"
        );
        assert!(names(&records, "reaches", "legacy").is_empty());
        assert!(names(&records, "unresolved", "boundary").is_empty());
    }

    #[test]
    fn an_alias_of_a_legacy_wrapper_across_modules_is_followed() {
        // The shape of `native_menu_places`: a wrapper imported under another name and called by a local
        // wrapper of the same name as the first, beside a decoy of that name that reads nothing.
        let records = run(&[
            ("", "lib.rs", "mod refs; mod menu; mod decoy; mod other;"),
            (
                "refs",
                "refs.rs",
                "pub mod tests {
                     fn fixture_root() -> Option<std::ffi::OsString> { std::env::var_os(\"PREPARED_ROOT\") }
                     pub fn with_game(run: impl FnOnce()) { fixture_root(); run() }
                 }",
            ),
            (
                "menu",
                "menu.rs",
                "use crate::refs::tests::with_game as with_base_game;
                 fn with_game(run: impl FnOnce()) { with_base_game(|| run()) }
                 #[test] fn a_new_menu_test() { with_game(|| ()) }",
            ),
            ("decoy", "decoy.rs", "fn with_game(run: impl FnOnce()) { run() }\n#[test] fn synthetic() { with_game(|| ()) }"),
            ("other", "other.rs", "use crate::decoy::*;\n#[test] fn also_synthetic() { with_game(|| ()) }"),
        ]);
        assert_eq!(
            names(&records, "reaches", "legacy"),
            [
                "menu::a_new_menu_test",
                "menu::with_game",
                "refs::tests::fixture_root",
                "refs::tests::with_game"
            ]
        );
        // The alias is the name the source gives; the chain is of the functions it leads to.
        assert_eq!(
            chain(&records, "menu::a_new_menu_test", "legacy"),
            "with_game -> with_game -> fixture_root -> reads the prepared root"
        );
    }

    #[test]
    fn constants_statics_and_macros_carry_what_they_name() {
        let records = run(&[(
            "",
            "lib.rs",
            "const ROOT: &str = \".prepared/checkout/26.3\";
             static ALSO: &str = ROOT;
             macro_rules! rooted { () => { std::path::Path::new(ROOT) }; }
             fn through_const() { let _ = ALSO; }
             fn through_macro() { let _ = rooted!(); }
             fn through_call_tokens() { assert_eq!(rooted!(), rooted!()); }
             fn unrelated() { assert_eq!(1, 1); }
             fn passed_as_a_value() { let wrapper = through_const; wrapper(); }",
        )]);
        assert_eq!(
            names(&records, "reaches", "legacy"),
            [
                "ALSO",
                "ROOT",
                "passed_as_a_value",
                "rooted!",
                "through_call_tokens",
                "through_const",
                "through_macro"
            ]
        );
    }

    #[test]
    fn methods_resolve_on_self_exactly_and_elsewhere_by_name() {
        let records = run(&[(
            "",
            "lib.rs",
            "struct Fixture; struct Plain;
             impl Fixture {
                 fn root(&self) -> std::ffi::OsString { std::env::var_os(\"PREPARED_ROOT\").unwrap() }
                 fn open(&self) { self.root(); }
                 fn open_with(&self) { Self::root(self); }
                 fn mixed_receiver(&self) { self.plain(); }
                 fn plain(&self) {}
             }
             impl Plain { fn plain(&self) {} fn root(&self) {} }
             fn through_unknown_receiver(x: &Fixture) { x.open(); }
             fn through_ambiguous_receiver(x: &Plain) { x.root(); }",
        )]);
        assert_eq!(
            names(&records, "reaches", "legacy"),
            [
                "Fixture::open",
                "Fixture::open_with",
                "Fixture::root",
                "through_unknown_receiver"
            ]
        );
        // `.root()` could be either `root`: one reaches the prepared root, the other does not.
        assert_eq!(
            names(&records, "unresolved", "legacy"),
            ["through_ambiguous_receiver"]
        );
    }

    #[test]
    fn indirection_it_cannot_resolve_is_refused_when_a_wrapper_is_spelled() {
        let records = run(&[
            ("", "lib.rs", "mod real; mod gap; mod missing_home;"),
            (
                "real",
                "real.rs",
                "pub fn with_game() { std::env::var_os(\"PREPARED_ROOT\"); }",
            ),
            (
                "gap",
                "gap.rs",
                "use outside::fixtures::*;
                 use crate::missing_home;
                 #[test] fn from_a_glob_of_another_crate() { with_game(); }
                 #[test] fn through_a_module_without_it() { missing_home::with_game(); }
                 #[test] fn a_name_nothing_spells() { unrelated(); }
                 #[test] fn a_local_of_the_same_name() { let with_game = 1; assert_eq!(with_game, 1); }
                 #[test] fn leaves_the_crate() { outside::with_game(); }",
            ),
            ("missing_home", "missing_home.rs", "pub fn other() {}"),
        ]);
        assert_eq!(
            names(&records, "unresolved", "legacy"),
            [
                "gap::from_a_glob_of_another_crate",
                "gap::through_a_module_without_it"
            ]
        );
        assert!(names(&records, "reaches", "legacy").contains(&"real::with_game".to_owned()));
        assert!(
            names(&records, "unresolved", "boundary").is_empty(),
            "no boundary function is spelled"
        );
    }

    #[test]
    fn a_boundary_function_spelled_through_an_unresolved_path_is_refused() {
        let records = run(&[
            ("", "lib.rs", "mod fixtures; mod gap;"),
            ("fixtures", "fixtures.rs", FIXTURES),
            (
                "gap",
                "gap.rs",
                "use outside::*;
                 #[test] fn glob() { prepared_root(); }
                 #[test] fn typed() { Harness::prepared_root(); }",
            ),
        ]);
        assert_eq!(names(&records, "unresolved", "boundary"), ["gap::glob"]);
    }

    #[test]
    fn a_test_that_names_no_fixture_has_no_record() {
        let records = run(&[(
            "",
            "lib.rs",
            "use std::collections::*;
             fn double(x: i32) -> i32 { x * 2 }
             #[test] fn arithmetic() { assert_eq!(double(2), 4); }
             #[test] fn strings() { let root = \"prepared_root and PREPARED_ROOT\"; assert!(root.len() > 3); }
             #[test] fn collections() { let mut m = HashMap::new(); m.insert(1, 2); assert_eq!(m.len(), 1); }",
        )]);
        assert!(records.is_empty(), "{records:?}");
    }

    #[test]
    fn the_boundary_is_not_a_legacy_accessor_and_legacy_does_not_pass_through_it() {
        let records = run(&[
            ("", "lib.rs", "mod fixtures; mod tests;"),
            (
                "fixtures",
                "fixtures.rs",
                "pub fn prepared_root() { std::env::var_os(\"PREPARED_ROOT\"); }",
            ),
            (
                "tests",
                "tests.rs",
                "#[test] fn routed() { crate::fixtures::prepared_root(); }",
            ),
        ]);
        assert_eq!(names(&records, "reaches", "boundary"), ["tests::routed"]);
        assert!(names(&records, "reaches", "legacy").is_empty());
    }
}
