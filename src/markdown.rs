// Markdown exporter: human-readable API doc with Java comments inline.

use crate::java::JavaClass;
use crate::model::{Endpoint, Schema};
use crate::openapi::{
    openapi_type, sample_json_for_response, sample_json_for_type, SchemaSet,
};
use std::collections::{BTreeMap, BTreeSet};

pub fn render(endpoints: &[Endpoint], refs: &SchemaSet) -> String {
    let mut out = String::new();
    out.push_str("# 接口文档\n\n");
    out.push_str(&format!(
        "> 由 OpenIDEA 插件 Spring Api Export 自动生成，共 {} 个接口\n\n",
        endpoints.len()
    ));

    // group by controller, keep file order
    let mut order: Vec<String> = Vec::new();
    let mut grouped: BTreeMap<String, Vec<&Endpoint>> = BTreeMap::new();
    for e in endpoints {
        if !grouped.contains_key(&e.controller) {
            order.push(e.controller.clone());
        }
        grouped.entry(e.controller.clone()).or_default().push(e);
    }

    // Table of contents when there are multiple endpoints
    if endpoints.len() > 1 {
        out.push_str("## 目录\n\n");
        for ctrl in &order {
            let eps = &grouped[ctrl];
            let cd = eps[0].controller_desc.trim();
            if cd.is_empty() {
                out.push_str(&format!("- **{}**\n", ctrl));
            } else {
                out.push_str(&format!("- **{}**（{}）\n", ctrl, cd));
            }
            for ep in eps {
                let label = if ep.summary.is_empty() {
                    format!("`{} {}`", ep.method, ep.path)
                } else {
                    format!("`{} {}` — {}", ep.method, ep.path, ep.summary)
                };
                out.push_str(&format!("  - {}\n", label));
            }
        }
        out.push('\n');
    }

    for ctrl in &order {
        out.push_str(&format!("## {}\n\n", ctrl));
        let cd = grouped[ctrl][0].controller_desc.clone();
        if !cd.is_empty() {
            out.push_str(&format!("{cd}\n\n"));
        }
        for ep in &grouped[ctrl] {
            out.push_str(&format!("### {} {}\n\n", ep.method, ep.path));
            if !ep.summary.is_empty() {
                out.push_str(&format!("**{}**\n\n", ep.summary));
            }
            if !ep.description.is_empty() {
                for line in ep.description.lines() {
                    out.push_str(&format!("{}\n", line));
                }
                out.push('\n');
            }
            out.push_str(&format!("- 处理方法: `{}#{}`\n", ctrl, ep.handler));

            let params: Vec<_> = ep.params.iter().filter(|p| p.location != "object").collect();
            if !params.is_empty() {
                out.push_str("\n**请求参数**\n\n");
                out.push_str("| 参数 | 位置 | 类型 | 必填 | 默认值 | 说明 |\n");
                out.push_str("| --- | --- | --- | --- | --- | --- |\n");
                for p in &params {
                    let loc_label = if p.location == "formData" {
                        "form-data"
                    } else {
                        p.location.as_str()
                    };
                    out.push_str(&format!(
                        "| `{}` | {} | `{}` | {} | {} | {} |\n",
                        p.name,
                        loc_label,
                        p.java_type,
                        if p.required || p.location == "path" { "是" } else { "否" },
                        md_cell(&p.default.clone().unwrap_or_else(|| "-".into())),
                        md_cell(&p.desc)
                    ));
                }
                for p in params.iter().filter(|p| p.location == "formData") {
                    if let Some(sc) = lookup_schema_for_type(&p.java_type, &ep.package, refs) {
                        push_field_table(&mut out, sc, refs, 0, &mut BTreeSet::new());
                    }
                }
            }

            if let Some(body) = &ep.request_body {
                out.push_str("\n**请求体**");
                if !ep.request_desc.is_empty() {
                    out.push_str(&format!("（{}）", ep.request_desc));
                }
                out.push_str(&format!(": `{}`\n", body));
                if let Some(sc) = lookup_schema_for_type(body, &ep.package, refs) {
                    push_field_table(&mut out, sc, refs, 0, &mut BTreeSet::new());
                }
                let sample = sample_json_for_type(body, refs, &ep.package, &ep.imports, "body", None);
                if let Ok(pretty) = serde_json::to_string_pretty(&sample) {
                    out.push_str("\n**请求示例**\n\n```json\n");
                    out.push_str(&pretty);
                    out.push_str("\n```\n");
                }
            }

            out.push_str("\n**响应**");
            match (&ep.response_envelope, &ep.response) {
                (Some(w), Some(p)) => out.push_str(&format!(": `{}<{}>`", w, p)),
                (Some(w), None) => out.push_str(&format!(": `{}`", w)),
                (None, Some(p)) => out.push_str(&format!(": `{}`", p)),
                (None, None) => out.push_str(": 无"),
            }
            if !ep.return_desc.is_empty() {
                out.push_str(&format!("（{}）", ep.return_desc));
            }
            out.push('\n');
            if let Some(w) = &ep.response_envelope {
                let mut sc = refs
                    .lookup_key(&ep.package, w)
                    .and_then(|k| refs.schemas.get(k))
                    .cloned()
                    .or_else(|| crate::spring::envelope_shape(w));
                if let Some(s) = &mut sc {
                    // show the real payload type on the envelope's payload field (default `data`)
                    let pf = s.payload_field.clone().unwrap_or_else(|| "data".into());
                    if let Some(f) = s.fields.iter_mut().find(|f| f.name == pf) {
                        f.java_type = ep.response.clone().unwrap_or_else(|| "object".into());
                    }
                }
                if let Some(s) = sc {
                    push_field_table(&mut out, &s, refs, 0, &mut BTreeSet::new());
                }
            } else if let Some(p) = &ep.response {
                if let Some(sc) = lookup_schema_for_type(p, &ep.package, refs) {
                    push_field_table(&mut out, sc, refs, 0, &mut BTreeSet::new());
                }
            }
            if let Some(sample) = sample_json_for_response(ep, refs) {
                if let Ok(pretty) = serde_json::to_string_pretty(&sample) {
                    out.push_str("\n**响应示例**\n\n```json\n");
                    out.push_str(&pretty);
                    out.push_str("\n```\n");
                }
            }
            out.push_str("\n---\n\n");
        }
    }
    out
}

fn lookup_schema_for_type<'a>(t: &str, ctx_pkg: &str, refs: &'a SchemaSet) -> Option<&'a Schema> {
    if let Some(k) = refs.lookup_alias(ctx_pkg, t) {
        if let Some(sc) = refs.schemas.get(k) {
            return Some(sc);
        }
    }
    if let Some(inner) = unwrap_collection_or_page(t) {
        if let Some(sc) = lookup_schema_for_type(&inner, ctx_pkg, refs) {
            return Some(sc);
        }
    }
    let key = inner_dto_name(t)?;
    refs.lookup_key(ctx_pkg, &key).and_then(|k| refs.schemas.get(k))
}

fn unwrap_collection_or_page(t: &str) -> Option<String> {
    let cur = t.trim();
    if let Some(b) = cur.strip_suffix("[]") {
        return Some(b.trim().to_string());
    }
    if cur.ends_with('>') {
        if let Some(o) = cur.find('<') {
            let base = crate::spring::simple_type_name(&cur[..o]);
            let inner = cur[o + 1..cur.len() - 1].trim();
            if matches!(
                base.as_str(),
                "List" | "Set" | "Collection" | "ArrayList" | "LinkedList"
                    | "HashSet" | "TreeSet" | "LinkedHashSet" | "Iterable"
                    | "IPage" | "Page" | "PageInfo"
            ) && !inner.is_empty()
            {
                return Some(inner.to_string());
            }
        }
    }
    None
}

fn push_field_table(
    out: &mut String,
    sc: &Schema,
    refs: &SchemaSet,
    depth: usize,
    ancestors: &mut BTreeSet<String>,
) {
    if !ancestors.insert(sc.name.clone()) {
        return;
    }
    let pad = "  ".repeat(depth);
    if !sc.enum_values.is_empty() {
        out.push_str(&format!("\n{}**{} 枚举**", pad, sc.name));
        if !sc.desc.is_empty() {
            out.push_str(&format!("（{}）", sc.desc));
        }
        out.push_str("\n\n");
        out.push_str(&format!("{}| 枚举值 | 说明 |\n", pad));
        out.push_str(&format!("{}| --- | --- |\n", pad));
        for (val, desc) in &sc.enum_values {
            out.push_str(&format!("{}| `{}` | {} |\n", pad, val, md_cell(desc)));
        }
        ancestors.remove(&sc.name);
        return;
    }
    if sc.fields.is_empty() {
        ancestors.remove(&sc.name);
        return;
    }
    out.push_str(&format!("\n{}**{} 字段**", pad, sc.name));
    if !sc.desc.is_empty() {
        out.push_str(&format!("（{}）", sc.desc));
    }
    out.push_str("\n\n");
    out.push_str(&format!("{}| 字段 | 类型 | 必填 | 说明 |\n", pad));
    out.push_str(&format!("{}| --- | --- | --- | --- |\n", pad));
    for f in &sc.fields {
        out.push_str(&format!(
            "{}| `{}` | `{}` | {} | {} |\n",
            pad,
            f.name,
            f.java_type,
            if f.required { "是" } else { "否" },
            md_cell(&f.desc)
        ));
    }
    // Nested DTOs inline (up to depth 2, guarded against cyclic references)
    if depth < 2 {
        let mut seen = Vec::new();
        for f in &sc.fields {
            if let Some(nested) = lookup_schema_for_type(&f.java_type, &sc.package, refs) {
                if !seen.contains(&nested.name) {
                    seen.push(nested.name.clone());
                    push_field_table(out, nested, refs, depth + 1, ancestors);
                }
            }
        }
    }
    ancestors.remove(&sc.name);
}

fn md_cell(s: &str) -> String {
    let lines: Vec<&str> = s.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    lines.join("<br>").replace('|', "\\|")
}

const BUILTIN: &[&str] = &[
    "String", "CharSequence", "int", "Integer", "long", "Long", "short", "Short",
    "double", "Double", "float", "Float", "boolean", "Boolean", "BigDecimal",
    "BigInteger", "Date", "LocalDate", "LocalDateTime", "LocalTime", "UUID",
    "Object", "void", "Void", "byte", "Byte", "char", "Character", "MultipartFile",
];

/// Extracts the DTO class name from a type expression, looking through
/// collections (`List<UserVo>`), arrays and paging wrappers (`IPage<UserVo>`).
fn inner_dto_name(t: &str) -> Option<String> {
    let mut cur = t.trim().to_string();
    for _ in 0..8 {
        if cur.ends_with('>') {
            if let Some(o) = cur.find('<') {
                let base = crate::spring::simple_type_name(&cur[..o]);
                let inner = cur[o + 1..cur.len() - 1].trim().to_string();
                if matches!(
                    base.as_str(),
                    "List" | "Set" | "Collection" | "ArrayList" | "LinkedList" | "IPage" | "Page"
                ) && !inner.is_empty()
                {
                    cur = inner;
                    continue;
                }
                return if BUILTIN.contains(&base.as_str()) { None } else { Some(base) };
            }
        }
        if let Some(b) = cur.strip_suffix("[]") {
            cur = b.trim().to_string();
            continue;
        }
        let n = crate::spring::simple_type_name(&cur);
        return if n.is_empty() || BUILTIN.contains(&n.as_str()) { None } else { Some(n) };
    }
    None
}

fn split_commas(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut cur = String::new();
    for c in s.chars() {
        match c {
            '<' => { depth += 1; cur.push(c); }
            '>' => { depth -= 1; cur.push(c); }
            ',' if depth == 0 => { out.push(cur.trim().to_string()); cur.clear(); }
            _ => cur.push(c),
        }
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim().to_string());
    }
    out
}

/// Collects every non-builtin simple class name mentioned by a type expression (recursively).
/// Used by lazy scanning to know which `.java` files might need to be loaded.
pub fn collect_type_names(t: &str, out: &mut Vec<String>) {
    let s = t.trim();
    if s.is_empty() || s == "?" {
        return;
    }
    if let Some(rest) = s.strip_prefix("? extends ").or_else(|| s.strip_prefix("? super ")) {
        collect_type_names(rest, out);
        return;
    }
    if let Some(o) = s.find('<') {
        let base = crate::spring::simple_type_name(&s[..o]);
        let inner = s[o + 1..s.len().saturating_sub(1)].trim();
        let transparent = matches!(
            base.as_str(),
            "List" | "Set" | "Collection" | "ArrayList" | "LinkedList"
                | "HashSet" | "TreeSet" | "LinkedHashSet" | "Iterable"
                | "Map" | "HashMap" | "LinkedHashMap" | "TreeMap" | "ConcurrentHashMap"
        );
        if !transparent && !base.is_empty() && !BUILTIN.contains(&base.as_str()) {
            out.push(base);
        }
        for part in split_commas(inner) {
            collect_type_names(&part, out);
        }
        return;
    }
    if let Some(b) = s.strip_suffix("[]") {
        collect_type_names(b, out);
        return;
    }
    let (ty, _) = openapi_type(s);
    if ty == "ref" {
        // For `Outer.Inner` (where `Outer` starts uppercase), also enqueue `Outer`
        // so `Outer.java` can be lazy-loaded.
        if let Some((prefix, _)) = s.rsplit_once('.') {
            let outer = prefix.rsplit('.').next().unwrap_or(prefix).trim();
            if outer.chars().next().map(|c| c.is_ascii_uppercase()).unwrap_or(false) {
                out.push(outer.to_string());
            }
        }
        let n = crate::spring::simple_type_name(s);
        if !n.is_empty() {
            out.push(n);
        }
    }
}

/// Builds the SchemaSet needed for the given endpoints by resolving DTO / enum
/// classes with package/import disambiguation, inheritance merging, and generic
/// DTO instantiation (`PageResult<UserDto>` -> `PageResult_UserDto`).
pub struct DtoResolver {
    /// FQN (e.g. `com.example.order.CreateReq`, or `CreateReq` in default package) -> parsed class.
    pub by_fqn: BTreeMap<String, JavaClass>,
    /// Simple class name -> FQNs in insertion order.
    pub by_name: BTreeMap<String, Vec<String>>,
    /// Simple-name lookup kept for direct callers.
    pub lookup: BTreeMap<String, JavaClass>,
}

impl DtoResolver {
    pub fn new() -> Self {
        DtoResolver {
            by_fqn: BTreeMap::new(),
            by_name: BTreeMap::new(),
            lookup: BTreeMap::new(),
        }
    }

    pub fn fqn_of(cls: &JavaClass) -> String {
        if cls.package.is_empty() {
            cls.name.clone()
        } else {
            format!("{}.{}", cls.package, cls.name)
        }
    }

    pub fn add_class(&mut self, cls: JavaClass) {
        let fqn = Self::fqn_of(&cls);
        let name = cls.name.clone();
        self.by_fqn.entry(fqn.clone()).or_insert_with(|| cls.clone());
        let list = self.by_name.entry(name.clone()).or_default();
        if !list.contains(&fqn) {
            list.push(fqn);
        }
        self.lookup.entry(name).or_insert(cls);
    }

    /// Resolves a Java type expression (e.g. `CreateReq`, `com.a.CreateReq`, `PageResult<UserDto>`)
    /// to its `JavaClass` using explicit imports, same package, wildcard imports, then fallback.
    pub fn resolve_class(
        &self,
        type_expr: &str,
        pkg: &str,
        imports: &[String],
    ) -> Option<&JavaClass> {
        let base_raw = type_expr
            .split('<')
            .next()
            .unwrap_or(type_expr)
            .trim()
            .trim_end_matches("[]")
            .trim();
        if base_raw.is_empty() {
            return None;
        }
        // 1. Direct FQN match (`com.example.CreateReq`)
        if base_raw.contains('.') {
            if let Some(c) = self.by_fqn.get(base_raw) {
                return Some(c);
            }
        }
        let simple = crate::spring::simple_type_name(base_raw);
        if simple.is_empty() {
            return None;
        }
        // 2. Explicit import (`import com.example.order.CreateReq;` or nested `import com.example.Outer.Inner;`)
        for imp in imports {
            if imp.ends_with(".*") {
                continue;
            }
            if imp.rsplit('.').next() == Some(simple.as_str()) {
                if let Some(c) = self.by_fqn.get(imp) {
                    return Some(c);
                }
                // Nested classes are stored under `<file_package>.<InnerName>`
                if let Some(parent_fqn) = imp.rsplit_once('.').map(|(p, _)| p) {
                    if let Some(grand_pkg) = parent_fqn.rsplit_once('.').map(|(p, _)| p) {
                        if let Some(c) = self.by_fqn.get(&format!("{grand_pkg}.{simple}")) {
                            return Some(c);
                        }
                    }
                }
            }
        }
        // 3. Same package
        if !pkg.is_empty() {
            if let Some(c) = self.by_fqn.get(&format!("{pkg}.{simple}")) {
                return Some(c);
            }
        }
        // 4. Wildcard imports (`import com.example.dto.*;`)
        for imp in imports {
            if let Some(wpkg) = imp.strip_suffix(".*") {
                if let Some(c) = self.by_fqn.get(&format!("{wpkg}.{simple}")) {
                    return Some(c);
                }
            }
        }
        // 5. Fallback: first known class with that simple name
        self.by_name
            .get(&simple)
            .and_then(|v| v.first())
            .and_then(|fqn| self.by_fqn.get(fqn))
    }

    /// Zips `cls.type_params` with the concrete generic arguments in `type_expr`.
    pub fn build_subst_for(
        &self,
        cls: &JavaClass,
        type_expr: &str,
    ) -> BTreeMap<String, String> {
        let mut subst = BTreeMap::new();
        if cls.type_params.is_empty() {
            return subst;
        }
        let t = type_expr.trim();
        if let Some(o) = t.find('<') {
            if t.ends_with('>') {
                let args = crate::spring::split_type_args(&t[o + 1..t.len() - 1]);
                for (tp, arg) in cls.type_params.iter().zip(args.into_iter()) {
                    subst.insert(tp.clone(), arg);
                }
            }
        }
        subst
    }

    /// Builds a `Schema` for `cls`, merging inherited fields from `extends` superclasses
    /// (with generic superclass type substitution and cycle protection).
    pub fn schema_with_inheritance(
        &self,
        cls: &JavaClass,
        subst: &BTreeMap<String, String>,
    ) -> Schema {
        let mut visited = BTreeSet::new();
        self.schema_with_inheritance_inner(cls, subst, &mut visited)
    }

    fn schema_with_inheritance_inner(
        &self,
        cls: &JavaClass,
        subst: &BTreeMap<String, String>,
        visited: &mut BTreeSet<String>,
    ) -> Schema {
        let mut sc = crate::spring::schema_for_class_with_subst(cls, subst);
        let fqn = Self::fqn_of(cls);
        if !visited.insert(fqn) || cls.kind == "enum" {
            return sc;
        }
        if let Some(super_raw) = &cls.superclass {
            let super_expr = if subst.is_empty() {
                super_raw.clone()
            } else {
                crate::spring::subst_type(super_raw, subst)
            };
            if let Some(super_cls) = self.resolve_class(&super_expr, &cls.package, &cls.imports) {
                let super_subst = self.build_subst_for(super_cls, &super_expr);
                let parent_sc = self.schema_with_inheritance_inner(super_cls, &super_subst, visited);
                if sc.payload_field.is_none() {
                    sc.payload_field = parent_sc.payload_field;
                }
                for pf in parent_sc.fields {
                    if !sc.fields.iter().any(|f| f.name == pf.name) {
                        sc.fields.push(pf);
                    }
                }
            }
        }
        sc
    }

    /// Resolves schemas for all DTOs / enums referenced by `endpoints`, transitively.
    pub fn resolve(&self, endpoints: &[Endpoint]) -> SchemaSet {
        let mut state = ResolveState {
            resolver: self,
            schemas: BTreeMap::new(),
            aliases: BTreeMap::new(),
            fqn_to_key: BTreeMap::new(),
            used_keys: BTreeSet::new(),
            in_progress: BTreeSet::new(),
        };

        for e in endpoints {
            if let Some(b) = &e.request_body {
                state.resolve_type(b, &e.package, &e.imports);
            }
            if let Some(w) = &e.response_envelope {
                state.resolve_type(w, &e.package, &e.imports);
            }
            if let Some(r) = &e.response {
                state.resolve_type(r, &e.package, &e.imports);
            }
            for p in &e.params {
                if p.location != "object" {
                    state.resolve_type(&p.java_type, &e.package, &e.imports);
                }
            }
        }

        SchemaSet {
            schemas: state.schemas,
            aliases: state.aliases,
        }
    }
}

struct ResolveState<'a> {
    resolver: &'a DtoResolver,
    schemas: BTreeMap<String, Schema>,
    aliases: BTreeMap<(String, String), String>,
    fqn_to_key: BTreeMap<String, String>,
    used_keys: BTreeSet<String>,
    in_progress: BTreeSet<String>,
}

impl<'a> ResolveState<'a> {
    /// Allocates a stable unique schema key for a non-generic class FQN.
    fn key_for_class(&mut self, cls: &JavaClass) -> String {
        let fqn = DtoResolver::fqn_of(cls);
        if let Some(existing) = self.fqn_to_key.get(&fqn) {
            return existing.clone();
        }
        let key = if !self.used_keys.contains(&cls.name) {
            cls.name.clone()
        } else {
            let short_pkg = cls
                .package
                .rsplit('.')
                .next()
                .filter(|s| !s.is_empty())
                .unwrap_or("pkg");
            let candidate = format!("{short_pkg}_{}", cls.name);
            if !self.used_keys.contains(&candidate) {
                candidate
            } else {
                let full_pkg = cls.package.replace('.', "_");
                let mut k = format!("{full_pkg}_{}", cls.name);
                let mut n = 2usize;
                while self.used_keys.contains(&k) {
                    k = format!("{full_pkg}_{}_{n}", cls.name);
                    n += 1;
                }
                k
            }
        };
        self.used_keys.insert(key.clone());
        self.fqn_to_key.insert(fqn, key.clone());
        key
    }

    /// Resolves any type expression in `(pkg, imports)` context, returning the
    /// resolved type string (with disambiguated or instantiated schema names).
    fn resolve_type(&mut self, raw: &str, pkg: &str, imports: &[String]) -> String {
        let s = raw.trim();
        if s.is_empty() || s == "?" {
            return "Object".to_string();
        }
        if let Some(rest) = s.strip_prefix("? extends ").or_else(|| s.strip_prefix("? super ")) {
            return self.resolve_type(rest, pkg, imports);
        }
        if let Some(b) = s.strip_suffix("[]") {
            let inner = self.resolve_type(b, pkg, imports);
            return format!("{inner}[]");
        }

        // Generic expression: `Base<Arg1, Arg2>`
        if let Some(o) = s.find('<') {
            if s.ends_with('>') {
                let base_expr = s[..o].trim();
                let base_simple = crate::spring::simple_type_name(base_expr);
                let inner = &s[o + 1..s.len() - 1];
                let raw_args = crate::spring::split_type_args(inner);

                let transparent = matches!(
                    base_simple.as_str(),
                    "List" | "Set" | "Collection" | "ArrayList" | "LinkedList"
                        | "HashSet" | "TreeSet" | "LinkedHashSet" | "Iterable"
                        | "Map" | "HashMap" | "LinkedHashMap" | "TreeMap" | "ConcurrentHashMap"
                );
                if transparent {
                    let resolved_args: Vec<String> = raw_args
                        .iter()
                        .map(|a| self.resolve_type(a, pkg, imports))
                        .collect();
                    return format!("{}<{}>", base_simple, resolved_args.join(", "));
                }

                // Resolve generic arguments first so their concrete schemas exist.
                let resolved_args: Vec<String> = raw_args
                    .iter()
                    .map(|a| self.resolve_type(a, pkg, imports))
                    .collect();

                if let Some(cls) = self.resolver.resolve_class(base_expr, pkg, imports) {
                    if !cls.type_params.is_empty() && !resolved_args.is_empty() {
                        let base_key = self.key_for_class(cls);
                        let suffix: Vec<String> = resolved_args
                            .iter()
                            .map(|a| sanitize_schema_part(a))
                            .collect();
                        let inst_key = format!("{}_{}", base_key, suffix.join("_"));
                        self.aliases
                            .insert((pkg.to_string(), s.to_string()), inst_key.clone());
                        if !self.schemas.contains_key(&inst_key) && self.in_progress.insert(inst_key.clone()) {
                            let mut subst = BTreeMap::new();
                            for (tp, arg) in cls.type_params.iter().zip(resolved_args.iter()) {
                                subst.insert(tp.clone(), arg.clone());
                            }
                            let mut sc = self.resolver.schema_with_inheritance(cls, &subst);
                            sc.name = inst_key.clone();
                            let field_types: Vec<String> =
                                sc.fields.iter().map(|f| f.java_type.clone()).collect();
                            for ft in &field_types {
                                self.resolve_type(ft, &cls.package, &cls.imports);
                            }
                            self.schemas.insert(inst_key.clone(), sc);
                            self.in_progress.remove(&inst_key);
                        }
                        return inst_key;
                    }
                    // Non-generic class written with type args (or raw match)
                    let key = self.ensure_plain_class(cls);
                    self.aliases
                        .insert((pkg.to_string(), s.to_string()), key.clone());
                    return key;
                }

                // Unknown generic (e.g. external `IPage<UserVo>` / `Page<UserVo>` / `PageInfo<UserVo>`):
                // inner DTOs are already resolved above.
                return format!("{}<{}>", base_simple, resolved_args.join(", "));
            }
        }

        // Plain type (primitive, builtin, or DTO / enum)
        let (ty, _) = openapi_type(s);
        if ty != "ref" {
            return s.to_string();
        }
        if let Some(cls) = self.resolver.resolve_class(s, pkg, imports) {
            let key = self.ensure_plain_class(cls);
            if key != s || key != cls.name {
                self.aliases
                    .insert((pkg.to_string(), s.to_string()), key.clone());
                self.aliases
                    .insert((pkg.to_string(), cls.name.clone()), key.clone());
            }
            return key;
        }
        s.to_string()
    }

    fn ensure_plain_class(&mut self, cls: &JavaClass) -> String {
        let key = self.key_for_class(cls);
        if self.schemas.contains_key(&key) || !self.in_progress.insert(key.clone()) {
            return key;
        }
        let mut sc = self.resolver.schema_with_inheritance(cls, &BTreeMap::new());
        sc.name = key.clone();
        let field_types: Vec<String> = sc.fields.iter().map(|f| f.java_type.clone()).collect();
        for ft in &field_types {
            self.resolve_type(ft, &cls.package, &cls.imports);
        }
        self.schemas.insert(key.clone(), sc);
        self.in_progress.remove(&key);
        key
    }
}

fn sanitize_schema_part(ty: &str) -> String {
    let mut out = String::new();
    let mut prev_us = false;
    for c in ty.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
            prev_us = false;
        } else if !prev_us && !out.is_empty() {
            out.push('_');
            prev_us = true;
        }
    }
    out.trim_end_matches('_').to_string()
}
