use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    path::{Path, PathBuf},
    process::Command,
};

use serde::Deserialize;
use syn::{
    visit::Visit, Attribute, Expr, ExprCall, ExprIf, ExprMethodCall, ItemFn, ItemImpl, ItemMacro,
    ItemMod, Pat,
};

const SCHEMA_REVISION: &str = "v0.20.0-m5-process-allowlist-v1";
const PROCESS_DEPENDENCIES: &[&str] = &["portable-pty", "command-group", "duct", "subprocess"];
const PROCESS_FFI: &[&str] = &[
    "CreateProcessA",
    "CreateProcessW",
    "ShellExecuteA",
    "ShellExecuteW",
    "NtCreateUserProcess",
    "posix_spawn",
    "fork",
    "execv",
    "execve",
    "execvp",
    "execl",
];
const PTY_APIS: &[&str] = &["openpty", "forkpty", "ConPty", "CreatePseudoConsole"];

#[derive(Debug, Clone)]
pub struct FixtureFile {
    path: String,
    contents: String,
}

impl FixtureFile {
    pub fn new(path: impl Into<String>, contents: impl Into<String>) -> Self {
        Self {
            path: normalize_path(&path.into()),
            contents: contents.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanError(String);

impl ScanError {
    fn new(code: &str, detail: impl AsRef<str>) -> Self {
        Self(format!("source_closure.{code}: {}", detail.as_ref()))
    }
}

impl fmt::Display for ScanError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for ScanError {}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Allowlist {
    schema_revision: String,
    entries: Vec<AllowlistEntry>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct AllowlistEntry {
    path: String,
    owner_type: String,
    enclosing_function: String,
    constructor: String,
    callsite_anchor: String,
    expected_cardinality: usize,
    boundary_kind: String,
    operation_or_control_kind: String,
    contract_revision: String,
    dynamic_test: String,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Callsite {
    path: String,
    owner_type: String,
    enclosing_function: String,
    constructor: String,
    callsite_anchor: String,
}

type GroupKey = (String, String, String);

pub fn scan_fixture(files: &[FixtureFile], allowlist_json: &str) -> Result<(), ScanError> {
    scan_files(files, allowlist_json)
}

pub fn scan_repository(root: &Path, allowlist_path: &Path) -> Result<(), ScanError> {
    let output = Command::new("git")
        .args(["ls-files", "--cached", "--others", "--exclude-standard"])
        .current_dir(root)
        .output()
        .map_err(|error| ScanError::new("discovery_failed", error.to_string()))?;
    if !output.status.success() {
        return Err(ScanError::new("discovery_failed", "git ls-files failed"));
    }
    let discovered = String::from_utf8(output.stdout)
        .map_err(|error| ScanError::new("discovery_failed", error.to_string()))?;
    let mut files = Vec::new();
    for relative in discovered
        .lines()
        .map(normalize_path)
        .filter(is_scanned_path)
    {
        let contents = std::fs::read_to_string(root.join(PathBuf::from(&relative)))
            .map_err(|error| ScanError::new("discovery_failed", error.to_string()))?;
        files.push(FixtureFile::new(relative, contents));
    }
    if files.is_empty() {
        return Err(ScanError::new(
            "zero_file_discovery",
            "no production source or manifest",
        ));
    }
    let allowlist_json = std::fs::read_to_string(allowlist_path)
        .map_err(|error| ScanError::new("allowlist_schema_invalid", error.to_string()))?;
    scan_files(&files, &allowlist_json)
}

fn scan_files(files: &[FixtureFile], allowlist_json: &str) -> Result<(), ScanError> {
    let allowlist: Allowlist = serde_json::from_str(allowlist_json)
        .map_err(|error| ScanError::new("allowlist_schema_invalid", error.to_string()))?;
    validate_allowlist(&allowlist)?;

    let test_only = test_only_source_files(files)?;
    let mut callsites = Vec::new();
    for file in files {
        if file.path.ends_with("Cargo.toml") {
            scan_manifest(file)?;
        } else if file.path.ends_with(".rs") && !test_only.contains(&file.path) {
            callsites.extend(scan_rust(file)?);
        }
    }
    compare_allowlist(&callsites, &allowlist.entries)
}

fn validate_allowlist(allowlist: &Allowlist) -> Result<(), ScanError> {
    if allowlist.schema_revision != SCHEMA_REVISION {
        return Err(ScanError::new(
            "allowlist_schema_invalid",
            "unexpected schema_revision",
        ));
    }
    let mut identities = BTreeSet::new();
    for entry in &allowlist.entries {
        if entry.expected_cardinality == 0
            || [
                entry.path.as_str(),
                entry.owner_type.as_str(),
                entry.enclosing_function.as_str(),
                entry.constructor.as_str(),
                entry.callsite_anchor.as_str(),
                entry.boundary_kind.as_str(),
                entry.operation_or_control_kind.as_str(),
                entry.contract_revision.as_str(),
                entry.dynamic_test.as_str(),
            ]
            .iter()
            .any(|value| value.trim().is_empty())
        {
            return Err(ScanError::new(
                "allowlist_schema_invalid",
                "empty field or cardinality",
            ));
        }
        let identity = (normalize_path(&entry.path), entry.callsite_anchor.clone());
        if !identities.insert(identity) {
            return Err(ScanError::new(
                "duplicate_allowlist_entry",
                &entry.callsite_anchor,
            ));
        }
    }
    Ok(())
}

fn scan_manifest(file: &FixtureFile) -> Result<(), ScanError> {
    let mut production_dependency_section = false;
    for line in file.contents.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            production_dependency_section = trimmed == "[dependencies]"
                || (trimmed.starts_with("[target.") && trimmed.ends_with(".dependencies]"));
            continue;
        }
        if !production_dependency_section || trimmed.starts_with('#') {
            continue;
        }
        let dependency = trimmed
            .split_once('=')
            .map(|(name, _)| name.trim().trim_matches('"'));
        if dependency.is_some_and(|name| PROCESS_DEPENDENCIES.contains(&name)) {
            return Err(ScanError::new("forbidden_process_dependency", &file.path));
        }
    }
    Ok(())
}

fn scan_rust(file: &FixtureFile) -> Result<Vec<Callsite>, ScanError> {
    let syntax = syn::parse_file(&file.contents)
        .map_err(|error| ScanError::new("source_parse_failed", error.to_string()))?;
    let aliases = AliasCollector::collect(&syntax);
    let mut visitor = ProcessVisitor::new(&file.path, aliases);
    visitor.visit_file(&syntax);
    if let Some(error) = visitor.error {
        return Err(error);
    }
    Ok(visitor.callsites)
}

struct AliasCollector {
    aliases: BTreeMap<String, String>,
}

impl AliasCollector {
    fn collect(file: &syn::File) -> BTreeMap<String, String> {
        let mut collector = Self {
            aliases: BTreeMap::new(),
        };
        collector.visit_file(file);
        collector.aliases
    }
}

impl<'ast> Visit<'ast> for AliasCollector {
    fn visit_item_use(&mut self, item: &'ast syn::ItemUse) {
        collect_use_tree(String::new(), &item.tree, &mut self.aliases);
    }

    fn visit_item_type(&mut self, item: &'ast syn::ItemType) {
        if let syn::Type::Path(path) = item.ty.as_ref() {
            let normalized = path_to_string(&path.path);
            if is_command_type(&normalized) {
                self.aliases.insert(item.ident.to_string(), normalized);
            }
        }
    }

    fn visit_item_mod(&mut self, item: &'ast ItemMod) {
        if !is_cfg_test(&item.attrs) {
            syn::visit::visit_item_mod(self, item);
        }
    }
}

fn collect_use_tree(prefix: String, tree: &syn::UseTree, aliases: &mut BTreeMap<String, String>) {
    match tree {
        syn::UseTree::Path(path) => collect_use_tree(
            join_path(&prefix, &path.ident.to_string()),
            &path.tree,
            aliases,
        ),
        syn::UseTree::Name(name) => {
            let full = join_path(&prefix, &name.ident.to_string());
            if is_command_type(&full) {
                aliases.insert(name.ident.to_string(), full);
            }
        }
        syn::UseTree::Rename(rename) => {
            let full = join_path(&prefix, &rename.ident.to_string());
            if is_command_type(&full) {
                aliases.insert(rename.rename.to_string(), full);
            }
        }
        syn::UseTree::Group(group) => {
            for item in &group.items {
                collect_use_tree(prefix.clone(), item, aliases);
            }
        }
        syn::UseTree::Glob(_) => {}
    }
}

struct ProcessVisitor {
    path: String,
    aliases: BTreeMap<String, String>,
    owner_type: Vec<String>,
    impl_namespace: Vec<String>,
    functions: Vec<String>,
    task_spawners: Vec<BTreeSet<String>>,
    ordinals: BTreeMap<(String, String), usize>,
    callsites: Vec<Callsite>,
    error: Option<ScanError>,
}

impl ProcessVisitor {
    fn new(path: &str, aliases: BTreeMap<String, String>) -> Self {
        Self {
            path: path.to_owned(),
            aliases,
            owner_type: Vec::new(),
            impl_namespace: Vec::new(),
            functions: Vec::new(),
            task_spawners: Vec::new(),
            ordinals: BTreeMap::new(),
            callsites: Vec::new(),
            error: None,
        }
    }

    fn enclosing(&self) -> String {
        let function = self
            .functions
            .last()
            .map(String::as_str)
            .unwrap_or("<module>");
        match self.impl_namespace.last() {
            Some(namespace) => format!("{namespace}::{function}"),
            None => function.to_owned(),
        }
    }

    fn owner(&self) -> String {
        self.owner_type
            .last()
            .cloned()
            .unwrap_or_else(|| "module".to_owned())
    }

    fn record(&mut self, constructor: String) {
        let enclosing = self.enclosing();
        let ordinal = *self
            .ordinals
            .entry((enclosing.clone(), constructor.clone()))
            .and_modify(|value| *value += 1)
            .or_insert(1);
        let callsite_anchor = format!("{enclosing}::{constructor}::new#{ordinal}");
        self.callsites.push(Callsite {
            path: self.path.clone(),
            owner_type: self.owner(),
            enclosing_function: enclosing,
            constructor,
            callsite_anchor,
        });
    }

    fn record_spawn(&mut self) {
        // Preserve an explicit std Command import instead of labelling every
        // process method as Tokio. This remains a conservative source rule;
        // unresolved method calls are still recorded and require an exact entry.
        let command = self.aliases.get("Command").map(String::as_str);
        let constructor = if command == Some("std::process::Command") {
            "std::process::Command::spawn"
        } else {
            "tokio::process::Command::spawn"
        }.to_owned();
        let enclosing = self.enclosing();
        let ordinal = *self
            .ordinals
            .entry((enclosing.clone(), constructor.clone()))
            .and_modify(|value| *value += 1)
            .or_insert(1);
        self.callsites.push(Callsite {
            path: self.path.clone(),
            owner_type: self.owner(),
            enclosing_function: enclosing.clone(),
            constructor: constructor.clone(),
            callsite_anchor: format!("{enclosing}::{constructor}#{ordinal}"),
        });
    }

    fn reject(&mut self, code: &str, detail: &str) {
        if self.error.is_none() {
            self.error = Some(ScanError::new(code, detail));
        }
    }

    fn is_known_task_spawner(&self, expression: &Expr) -> bool {
        let Expr::Path(path) = expression else {
            return false;
        };
        let Some(identifier) = path.path.get_ident() else {
            return false;
        };
        self.task_spawners
            .iter()
            .rev()
            .any(|scope| scope.contains(&identifier.to_string()))
    }
}

impl<'ast> Visit<'ast> for ProcessVisitor {
    fn visit_item_mod(&mut self, item: &'ast ItemMod) {
        if !is_cfg_test(&item.attrs) {
            syn::visit::visit_item_mod(self, item);
        }
    }

    fn visit_item_impl(&mut self, item: &'ast ItemImpl) {
        if is_cfg_test(&item.attrs) {
            return;
        }
        let owner = type_name(item.self_ty.as_ref());
        let namespace = item
            .trait_
            .as_ref()
            .and_then(|(_, path, _)| path.segments.last())
            .map(|segment| segment.ident.to_string())
            .unwrap_or_else(|| owner.clone());
        self.owner_type.push(owner);
        self.impl_namespace.push(namespace);
        syn::visit::visit_item_impl(self, item);
        self.impl_namespace.pop();
        self.owner_type.pop();
    }

    fn visit_item_fn(&mut self, item: &'ast ItemFn) {
        if is_cfg_test(&item.attrs) {
            return;
        }
        self.functions.push(item.sig.ident.to_string());
        self.task_spawners.push(BTreeSet::new());
        syn::visit::visit_item_fn(self, item);
        self.task_spawners.pop();
        self.functions.pop();
    }

    fn visit_impl_item_fn(&mut self, item: &'ast syn::ImplItemFn) {
        if is_cfg_test(&item.attrs) {
            return;
        }
        self.functions.push(item.sig.ident.to_string());
        self.task_spawners.push(BTreeSet::new());
        syn::visit::visit_impl_item_fn(self, item);
        self.task_spawners.pop();
        self.functions.pop();
    }

    fn visit_expr_if(&mut self, expression: &'ast ExprIf) {
        if let Expr::Let(condition) = expression.cond.as_ref() {
            if is_tokio_runtime_handle_factory(condition.expr.as_ref()) {
                let mut bindings = BTreeSet::new();
                collect_pattern_identifiers(condition.pat.as_ref(), &mut bindings);
                syn::visit::visit_expr(self, condition.expr.as_ref());
                self.task_spawners.push(bindings);
                self.visit_block(&expression.then_branch);
                self.task_spawners.pop();
                if let Some((_, alternative)) = &expression.else_branch {
                    self.visit_expr(alternative);
                }
                return;
            }
        }
        syn::visit::visit_expr_if(self, expression);
    }

    fn visit_item_macro(&mut self, item: &'ast ItemMacro) {
        let tokens = item.mac.tokens.to_string();
        if contains_process_macro_tokens(&tokens) {
            self.reject("unresolved_process_macro", &self.path.clone());
        }
    }

    fn visit_expr_call(&mut self, expression: &'ast ExprCall) {
        if let Expr::Path(path) = expression.func.as_ref() {
            let segments = path
                .path
                .segments
                .iter()
                .map(|segment| segment.ident.to_string())
                .collect::<Vec<_>>();
            if segments.last().map(String::as_str) == Some("new") && segments.len() >= 2 {
                let candidate = segments[..segments.len() - 1].join("::");
                let resolved = self.aliases.get(&candidate).cloned().unwrap_or(candidate);
                if is_command_type(&resolved) {
                    self.record(resolved);
                }
            }
            if let Some(identifier) = segments.last().map(String::as_str) {
                if PROCESS_FFI.contains(&identifier) {
                    self.reject("forbidden_process_ffi", identifier);
                }
                if PTY_APIS.contains(&identifier) {
                    self.reject("forbidden_pty_api", identifier);
                }
            }
        }
        syn::visit::visit_expr_call(self, expression);
    }

    fn visit_expr_method_call(&mut self, expression: &'ast ExprMethodCall) {
        let method = expression.method.to_string();
        if method == "spawn" {
            if expression.args.is_empty()
                && !self.is_known_task_spawner(expression.receiver.as_ref())
            {
                self.record_spawn();
            }
        } else if PTY_APIS.contains(&method.as_str()) {
            self.reject("forbidden_pty_api", &method);
        }
        syn::visit::visit_expr_method_call(self, expression);
    }
}

fn is_tokio_runtime_handle_factory(expression: &Expr) -> bool {
    let Expr::Call(call) = expression else {
        return false;
    };
    let Expr::Path(function) = call.func.as_ref() else {
        return false;
    };
    matches!(
        path_to_string(&function.path).as_str(),
        "tokio::runtime::Handle::current" | "tokio::runtime::Handle::try_current"
    )
}

fn collect_pattern_identifiers(pattern: &Pat, identifiers: &mut BTreeSet<String>) {
    match pattern {
        Pat::Ident(identifier) => {
            identifiers.insert(identifier.ident.to_string());
        }
        Pat::Tuple(tuple) => {
            for element in &tuple.elems {
                collect_pattern_identifiers(element, identifiers);
            }
        }
        Pat::TupleStruct(tuple) => {
            for element in &tuple.elems {
                collect_pattern_identifiers(element, identifiers);
            }
        }
        Pat::Reference(reference) => {
            collect_pattern_identifiers(reference.pat.as_ref(), identifiers)
        }
        Pat::Type(typed) => collect_pattern_identifiers(typed.pat.as_ref(), identifiers),
        Pat::Paren(parenthesized) => {
            collect_pattern_identifiers(parenthesized.pat.as_ref(), identifiers)
        }
        _ => {}
    }
}

fn compare_allowlist(callsites: &[Callsite], entries: &[AllowlistEntry]) -> Result<(), ScanError> {
    let mut discovered = BTreeMap::<GroupKey, Vec<&Callsite>>::new();
    for callsite in callsites {
        discovered
            .entry((
                callsite.path.clone(),
                callsite.enclosing_function.clone(),
                callsite.constructor.clone(),
            ))
            .or_default()
            .push(callsite);
    }
    let mut allowed = BTreeMap::<GroupKey, &AllowlistEntry>::new();
    for entry in entries {
        allowed.insert(
            (
                normalize_path(&entry.path),
                entry.enclosing_function.clone(),
                entry.constructor.clone(),
            ),
            entry,
        );
    }

    for (key, sites) in &discovered {
        let Some(entry) = allowed.get(key) else {
            let code = if entries.is_empty() && sites[0].constructor.ends_with("::spawn") {
                "unresolved_spawn_call"
            } else if entries.is_empty() {
                "unregistered_callsite"
            } else {
                "allowlist_drift"
            };
            return Err(ScanError::new(code, &sites[0].callsite_anchor));
        };
        if sites.len() != entry.expected_cardinality {
            return Err(ScanError::new(
                "cardinality_mismatch",
                &entry.callsite_anchor,
            ));
        }
        if sites[0].owner_type != entry.owner_type
            || !sites
                .iter()
                .any(|site| site.callsite_anchor == entry.callsite_anchor)
        {
            return Err(ScanError::new("allowlist_drift", &entry.callsite_anchor));
        }
    }
    for (key, entry) in &allowed {
        if !discovered.contains_key(key) {
            return Err(ScanError::new("allowlist_drift", &entry.callsite_anchor));
        }
    }
    Ok(())
}

fn is_scanned_path(path: &String) -> bool {
    (path.ends_with(".rs")
        && (path.contains("/src/") || path.ends_with("/build.rs") || path == "build.rs"))
        || path.ends_with("Cargo.toml")
}

fn is_cfg_test(attributes: &[Attribute]) -> bool {
    attributes.iter().any(|attribute| {
        attribute.path().is_ident("cfg")
            && attribute.parse_args::<syn::Meta>().is_ok_and(|meta| requires_test(&meta))
    })
}

fn requires_test(meta: &syn::Meta) -> bool {
    match meta {
        syn::Meta::Path(path) => path.is_ident("test"),
        syn::Meta::List(list) => {
            let Ok(values) = list.parse_args_with(
                syn::punctuated::Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated,
            ) else { return false; };
            if list.path.is_ident("all") {
                values.iter().any(requires_test)
            } else if list.path.is_ident("any") {
                !values.is_empty() && values.iter().all(requires_test)
            } else {
                false
            }
        }
        _ => false,
    }
}

// Only exclude a separately parsed file when every discovered incoming module
// edge requires test. A production module or include! edge overrides that proof.
fn test_only_source_files(files: &[FixtureFile]) -> Result<BTreeSet<String>, ScanError> {
    let paths: BTreeSet<_> = files.iter().filter(|f| f.path.ends_with(".rs"))
        .map(|f| f.path.clone()).collect();
    let mut test_only = BTreeSet::new();
    let mut edges = Vec::new();
    for file in files.iter().filter(|f| f.path.ends_with(".rs")) {
        let syntax = syn::parse_file(&file.contents)
            .map_err(|error| ScanError::new("source_parse_failed", error.to_string()))?;
        if is_cfg_test(&syntax.attrs) { test_only.insert(file.path.clone()); }
        let path = Path::new(&file.path);
        let file_dir = path.parent().unwrap_or(Path::new("")).to_path_buf();
        let module_dir = if matches!(path.file_stem().and_then(|s| s.to_str()), Some("lib" | "main" | "mod")) {
            file_dir.clone()
        } else { path.with_extension("") };
        let mut visitor = ModuleEdges {
            paths: &paths, parent: &file.path, file_dir, module_dir,
            gated: false, edges: &mut edges, error: None,
        };
        visitor.visit_file(&syntax);
        if let Some(error) = visitor.error { return Err(error); }
    }
    loop {
        let additions: Vec<_> = paths.iter().filter(|path| !test_only.contains(*path))
            .filter(|path| {
                let incoming: Vec<_> = edges.iter().filter(|(_, child, _)| child == *path).collect();
                !incoming.is_empty() && incoming.iter().all(|(parent, _, gated)| *gated || test_only.contains(parent))
            }).cloned().collect();
        if additions.is_empty() { return Ok(test_only); }
        test_only.extend(additions);
    }
}

struct ModuleEdges<'a> {
    paths: &'a BTreeSet<String>,
    parent: &'a str,
    file_dir: PathBuf,
    module_dir: PathBuf,
    gated: bool,
    edges: &'a mut Vec<(String, String, bool)>,
    error: Option<ScanError>,
}

fn lexical_module_path(path: &Path) -> String {
    let raw = normalize_path(&path.to_string_lossy());
    let mut parts = Vec::new();
    for part in raw.split('/') {
        match part { "" | "." => {}, ".." => { if parts.pop().is_none() { return String::new(); } }, _ => parts.push(part) }
    }
    parts.join("/")
}

fn module_path_attributes(attributes: &[Attribute]) -> Option<Vec<String>> {
    fn collect(meta: &syn::Meta, result: &mut Vec<String>) -> Option<()> {
        if let syn::Meta::NameValue(value) = meta {
            if value.path.is_ident("path") {
                if let Expr::Lit(value) = &value.value {
                    if let syn::Lit::Str(value) = &value.lit { result.push(value.value()); return Some(()); }
                }
                return None;
            }
        } else if let syn::Meta::List(list) = meta {
            if list.path.is_ident("cfg_attr") {
                if let Ok(values) = list.parse_args_with(syn::punctuated::Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated) {
                    for value in values.iter().skip(1) { collect(value, result)?; }
                } else { return None; }
            }
        }
        Some(())
    }
    let mut result = Vec::new();
    for attribute in attributes { collect(&attribute.meta, &mut result)?; }
    Some(result)
}

impl ModuleEdges<'_> {
    fn edge(&mut self, path: PathBuf, gated: bool) {
        if path.has_root() {
            self.error = Some(ScanError::new("unresolved_module_source", self.parent));
            return;
        }
        let path = lexical_module_path(&path);
        if path.is_empty() {
            self.error = Some(ScanError::new("unresolved_module_source", self.parent));
            return;
        }
        if self.paths.contains(&path) { self.edges.push((self.parent.to_owned(), path, gated)); }
    }
    fn include_value(&self, expression: &Expr) -> Option<(String, bool)> {
        match expression {
            Expr::Lit(value) => if let syn::Lit::Str(value) = &value.lit { Some((value.value(), false)) } else { None },
            Expr::Macro(value) if value.mac.path.is_ident("concat") => {
                let values = value.mac.parse_body_with(syn::punctuated::Punctuated::<Expr, syn::Token![,]>::parse_terminated).ok()?;
                let values = values.iter().map(|v| self.include_value(v)).collect::<Option<Vec<_>>>()?;
                if values.iter().skip(1).any(|(_, rooted)| *rooted) { return None; }
                let rooted = values.first().is_some_and(|(_, rooted)| *rooted);
                Some((values.into_iter().map(|(value, _)| value).collect(), rooted))
            }
            Expr::Macro(value) if value.mac.path.is_ident("env") => {
                let name = value.mac.parse_body::<syn::LitStr>().ok()?;
                if name.value() != "CARGO_MANIFEST_DIR" { return None; }
                self.parent.split_once("/src/").map(|(root, _)| (root.to_owned(), true))
            }
            _ => None,
        }
    }
}

impl<'ast> Visit<'ast> for ModuleEdges<'_> {
    fn visit_item_mod(&mut self, item: &'ast ItemMod) {
        let gated = self.gated || is_cfg_test(&item.attrs);
        if item.content.is_none() {
            let Some(explicit) = module_path_attributes(&item.attrs) else {
                self.error = Some(ScanError::new("unresolved_module_source", self.parent));
                return;
            };
            // cfg_attr(path=...) is conditional, so keep the default candidates too.
            if !item.attrs.iter().any(|a| a.path().is_ident("path")) {
                self.edge(self.module_dir.join(format!("{}.rs", item.ident)), gated);
                self.edge(self.module_dir.join(item.ident.to_string()).join("mod.rs"), gated);
            }
            for path in explicit {
                self.edge(self.file_dir.join(&path), gated);
            }
        } else {
            let old_dir = self.module_dir.clone();
            let old_file_dir = self.file_dir.clone();
            let old_gated = self.gated;
            self.module_dir.push(item.ident.to_string());
            self.file_dir = self.module_dir.clone();
            self.gated = gated;
            syn::visit::visit_item_mod(self, item);
            self.module_dir = old_dir;
            self.file_dir = old_file_dir;
            self.gated = old_gated;
        }
    }
    fn visit_macro(&mut self, item: &'ast syn::Macro) {
        if item.path.is_ident("include") {
            let value = item.parse_body::<Expr>().ok().and_then(|v| self.include_value(&v));
            if let Some((value, rooted)) = value {
                let path = if rooted { PathBuf::from(value) } else { self.file_dir.join(value) };
                // Local test blocks do not exempt includes; only an independently
                // proven test-only enclosing file can pass that proof to them.
                self.edge(path, false);
            } else {
                self.error = Some(ScanError::new("unresolved_module_source", self.parent));
            }
        }
        syn::visit::visit_macro(self, item);
    }
}

fn contains_process_macro_tokens(tokens: &str) -> bool {
    (tokens.contains("Command") && (tokens.contains("new") || tokens.contains("spawn")))
        || PROCESS_FFI.iter().any(|token| tokens.contains(token))
        || PTY_APIS.iter().any(|token| tokens.contains(token))
}

fn is_command_type(value: &str) -> bool {
    matches!(
        value,
        "std::process::Command" | "tokio::process::Command" | "Command"
    )
}

fn type_name(value: &syn::Type) -> String {
    match value {
        syn::Type::Path(path) => path
            .path
            .segments
            .last()
            .map(|segment| segment.ident.to_string())
            .unwrap_or_else(|| "module".to_owned()),
        _ => "module".to_owned(),
    }
}

fn path_to_string(path: &syn::Path) -> String {
    path.segments
        .iter()
        .map(|segment| segment.ident.to_string())
        .collect::<Vec<_>>()
        .join("::")
}

fn join_path(prefix: &str, suffix: &str) -> String {
    if prefix.is_empty() {
        suffix.to_owned()
    } else {
        format!("{prefix}::{suffix}")
    }
}

fn normalize_path(path: &str) -> String {
    path.replace('\\', "/").trim_start_matches("./").to_owned()
}
