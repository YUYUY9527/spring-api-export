// OpenAPI 3.0 JSON writer, backed by serde_json (correctness over bundle size).

use crate::model::{Endpoint, Schema};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

pub struct OpenApiWriter {
    pub title: String,
}

pub struct SchemaSet {
    /// DTO / enum schemas to embed in components, keyed by unique OpenAPI schema name.
    pub schemas: BTreeMap<String, Schema>,
    /// Context-aware aliases `(context_pkg, raw_type_expr)` -> schema key in `schemas`,
    /// used for instantiated generic DTOs (e.g. `PageResult<UserDto>`) and disambiguated
    /// same-name DTOs from different packages.
    pub aliases: BTreeMap<(String, String), String>,
}

impl SchemaSet {
    /// Exact alias match for a full type expression (including generic instantiations).
    pub fn lookup_alias(&self, ctx_pkg: &str, type_expr: &str) -> Option<&str> {
        let t = type_expr.trim();
        self.aliases
            .get(&(ctx_pkg.to_string(), t.to_string()))
            .or_else(|| self.aliases.get(&(String::new(), t.to_string())))
            .map(String::as_str)
    }

    /// Resolves a type expression or simple class name to a key in `self.schemas`.
    pub fn lookup_key(&self, ctx_pkg: &str, type_expr: &str) -> Option<&str> {
        if let Some(k) = self.lookup_alias(ctx_pkg, type_expr) {
            if self.schemas.contains_key(k) {
                return Some(k);
            }
        }
        let simple = crate::spring::simple_type_name(type_expr);
        if let Some(k) = self.lookup_alias(ctx_pkg, &simple) {
            if self.schemas.contains_key(k) {
                return Some(k);
            }
        }
        self.schemas.get_key_value(&simple).map(|(k, _)| k.as_str())
    }
}

impl OpenApiWriter {
    pub fn render(&self, endpoints: &[Endpoint], refs: &SchemaSet) -> String {
        let mut paths: Map<String, Value> = Map::new();
        // group by path, preserving order
        let mut order: Vec<String> = Vec::new();
        let mut grouped: BTreeMap<String, Vec<&Endpoint>> = BTreeMap::new();
        for e in endpoints {
            if !grouped.contains_key(&e.path) {
                order.push(e.path.clone());
            }
            grouped.entry(e.path.clone()).or_default().push(e);
        }

        // `@RequestMapping(method = {GET, POST})` or multi-path mappings yield multiple
        // endpoints from the same handler; guarantee every operationId is unique.
        let mut handler_counts: BTreeMap<(String, String), usize> = BTreeMap::new();
        for e in endpoints {
            *handler_counts
                .entry((e.controller.clone(), e.handler.clone()))
                .or_insert(0) += 1;
        }
        let mut used_op_ids: BTreeSet<String> = BTreeSet::new();

        for path in &order {
            let mut ops = Map::new();
            for ep in &grouped[path] {
                let mut op = Map::new();
                op.insert("summary".into(), json!(ep.summary));
                if !ep.description.is_empty() {
                    op.insert("description".into(), json!(ep.description));
                }
                let mut base_op_id = format!("{}_{}", snake(&ep.controller), snake(&ep.handler));
                if handler_counts
                    .get(&(ep.controller.clone(), ep.handler.clone()))
                    .copied()
                    .unwrap_or(1)
                    > 1
                {
                    base_op_id = format!("{}_{}", base_op_id, ep.method.to_lowercase());
                }
                let mut op_id = base_op_id.clone();
                let mut suffix = 2usize;
                while !used_op_ids.insert(op_id.clone()) {
                    op_id = format!("{base_op_id}_{suffix}");
                    suffix += 1;
                }
                op.insert("operationId".into(), json!(op_id));
                let folder = folder_name_for(ep);
                op.insert("tags".into(), json!([folder]));
                op.insert("x-apifox-folder".into(), json!(folder));

                let params: Vec<Value> = ep
                    .params
                    .iter()
                    .filter(|p| p.location != "object" && p.location != "formData")
                    .map(|p| {
                        let mut m = Map::new();
                        m.insert("name".into(), json!(p.name));
                        m.insert("in".into(), json!(p.location));
                        m.insert("required".into(), json!(p.required || p.location == "path"));
                        if !p.desc.is_empty() {
                            m.insert("description".into(), json!(p.desc));
                        }
                        let mut schema_val = schema_value_in_ctx(&p.java_type, refs, &ep.package, &ep.imports);
                        if let Value::Object(o) = &mut schema_val {
                            if let Some(d) = &p.default {
                                o.insert("default".into(), json!(d));
                            }
                            if p.java_type == "object" {
                                o.entry("type").or_insert_with(|| json!("object"));
                            }
                            if !o.contains_key("$ref") {
                                let hint = p.example.as_deref().or(p.default.as_deref());
                                if let Some(ex) = example_for_schema_obj(&p.name, o, hint) {
                                    o.insert("example".into(), ex);
                                }
                            }
                        }
                        if p.java_type == "object" {
                            m.insert("style".into(), json!("deepObject"));
                            m.insert("explode".into(), json!(true));
                        }
                        m.insert("schema".into(), schema_val);
                        Value::Object(m)
                    })
                    .collect();
                if !params.is_empty() {
                    op.insert("parameters".into(), Value::Array(params));
                }

                let form_params: Vec<_> = ep
                    .params
                    .iter()
                    .filter(|p| p.location == "formData")
                    .collect();
                if let Some(body) = &ep.request_body {
                    let mut rb = Map::new();
                    if !ep.request_desc.is_empty() {
                        rb.insert("description".into(), json!(ep.request_desc));
                    }
                    rb.insert("required".into(), json!(ep.request_body_required));
                    rb.insert(
                        "content".into(),
                        json!({
                            "application/json": {
                                "schema": schema_value_in_ctx(body, refs, &ep.package, &ep.imports)
                            }
                        }),
                    );
                    op.insert("requestBody".into(), Value::Object(rb));
                } else if !form_params.is_empty() {
                    let mut props = Map::new();
                    let mut req_fields: Vec<Value> = Vec::new();
                    for p in &form_params {
                        let mut sv = schema_value_in_ctx(&p.java_type, refs, &ep.package, &ep.imports);
                        if let Value::Object(o) = &mut sv {
                            if !p.desc.is_empty() {
                                o.insert("description".into(), json!(p.desc));
                            }
                        }
                        props.insert(p.name.clone(), sv);
                        if p.required {
                            req_fields.push(json!(p.name));
                        }
                    }
                    let mut form_schema = Map::new();
                    form_schema.insert("type".into(), json!("object"));
                    form_schema.insert("properties".into(), Value::Object(props));
                    if !req_fields.is_empty() {
                        form_schema.insert("required".into(), Value::Array(req_fields.clone()));
                    }
                    let mut rb = Map::new();
                    rb.insert("required".into(), json!(!req_fields.is_empty()));
                    rb.insert(
                        "content".into(),
                        json!({ "multipart/form-data": { "schema": Value::Object(form_schema) } }),
                    );
                    op.insert("requestBody".into(), Value::Object(rb));
                }

                let mut resp = Map::new();
                resp.insert(
                    "description".into(),
                    json!(if ep.return_desc.is_empty() { "成功".to_string() } else { ep.return_desc.clone() }),
                );
                if let Some(sv) = response_schema(ep, refs) {
                    resp.insert("content".into(), json!({ "application/json": { "schema": sv } }));
                }
                op.insert("responses".into(), json!({ "200": Value::Object(resp) }));
                ops.insert(ep.method.to_lowercase(), Value::Object(op));
            }
            paths.insert(path.clone(), Value::Object(ops));
        }

        let mut doc = Map::new();
        doc.insert("openapi".into(), json!("3.0.3"));
        doc.insert(
            "info".into(),
            json!({
                "title": self.title,
                "version": "1.0.0",
                "description": "Generated by Spring Api Export plugin for OpenIDEA",
            }),
        );
        let mut tag_list: Vec<Value> = Vec::new();
        let mut seen_tags: BTreeSet<String> = BTreeSet::new();
        for e in endpoints {
            let folder = folder_name_for(e);
            if seen_tags.insert(folder.clone()) {
                let mut t = Map::new();
                t.insert("name".into(), json!(folder));
                if folder != e.controller {
                    t.insert("description".into(), json!(e.controller));
                }
                tag_list.push(Value::Object(t));
            }
        }
        if !tag_list.is_empty() {
            doc.insert("tags".into(), Value::Array(tag_list));
        }
        doc.insert("paths".into(), Value::Object(paths));

        if !refs.schemas.is_empty() {
            let mut comps = Map::new();
            for (name, sc) in &refs.schemas {
                comps.insert(name.clone(), object_schema(sc, refs));
            }
            doc.insert("components".into(), json!({ "schemas": Value::Object(comps) }));
        }
        serde_json::to_string_pretty(&Value::Object(doc)).unwrap_or_else(|_| "{}".into())
    }
}

/// Response schema: the result envelope (with its payload field replaced by the
/// real payload) when the method wraps its return value, otherwise the payload.
fn response_schema(ep: &Endpoint, refs: &SchemaSet) -> Option<Value> {
    let payload = ep
        .response
        .as_deref()
        .map(|t| schema_value_in_ctx(t, refs, &ep.package, &ep.imports));
    match &ep.response_envelope {
        Some(w) => {
            let env_schema = refs
                .lookup_key(&ep.package, w)
                .and_then(|k| refs.schemas.get(k))
                .cloned()
                .or_else(|| crate::spring::envelope_shape(w));
            let payload_field = env_schema
                .as_ref()
                .and_then(|s| s.payload_field.clone())
                .unwrap_or_else(|| "data".to_string());
            let mut base = match &env_schema {
                Some(sc) => object_schema(sc, refs),
                None => json!({ "type": "object" }),
            };
            if let Some(props) = base.get_mut("properties").and_then(|v| v.as_object_mut()) {
                props.insert(payload_field, payload.unwrap_or_else(|| json!({ "type": "object" })));
            }
            Some(base)
        }
        None => payload,
    }
}

/// Paging wrapper flavour when source code is not in the project.
enum PageKind {
    MyBatisPlus(String),
    SpringData(String),
    PageHelper(String),
}

fn inferred_page(t: &str, ctx_imports: &[String]) -> Option<PageKind> {
    let t = t.trim();
    if !t.ends_with('>') {
        return None;
    }
    let o = t.find('<')?;
    let base = crate::spring::simple_type_name(&t[..o]);
    let inner = t[o + 1..t.len() - 1].trim().to_string();
    match base.as_str() {
        "IPage" => Some(PageKind::MyBatisPlus(inner)),
        "PageInfo" => Some(PageKind::PageHelper(inner)),
        "Page" => {
            let is_spring_data = t.starts_with("org.springframework.data.domain.Page")
                || ctx_imports.iter().any(|imp| {
                    imp == "org.springframework.data.domain.Page"
                        || imp == "org.springframework.data.domain.*"
                });
            if is_spring_data {
                Some(PageKind::SpringData(inner))
            } else {
                Some(PageKind::MyBatisPlus(inner))
            }
        }
        _ => None,
    }
}

/// `Map<String, UserVo>` -> `Some("UserVo")` when the value type is concrete.
fn map_value_type(t: &str) -> Option<String> {
    let t = t.trim();
    if !t.ends_with('>') {
        return None;
    }
    let o = t.find('<')?;
    let base = crate::spring::simple_type_name(&t[..o]);
    if !matches!(
        base.as_str(),
        "Map" | "HashMap" | "LinkedHashMap" | "TreeMap" | "ConcurrentHashMap"
    ) {
        return None;
    }
    let args = crate::spring::split_type_args(&t[o + 1..t.len() - 1]);
    if args.len() != 2 {
        return None;
    }
    let v = args[1].trim();
    if matches!(v, "" | "?" | "Object" | "java.lang.Object") {
        None
    } else {
        Some(v.to_string())
    }
}

/// `{ "$ref": ... }` or primitive, recursing through arrays/maps/paging wrappers.
#[allow(dead_code)]
pub fn schema_value(type_name: &str, refs: &SchemaSet) -> Value {
    schema_value_in_ctx(type_name, refs, "", &[])
}

pub fn schema_value_in_ctx(
    type_name: &str,
    refs: &SchemaSet,
    ctx_pkg: &str,
    ctx_imports: &[String],
) -> Value {
    let t = type_name.trim();
    if let Some(alias_key) = refs.lookup_alias(ctx_pkg, t) {
        if refs.schemas.contains_key(alias_key) {
            return json!({ "$ref": format!("#/components/schemas/{}", alias_key) });
        }
    }
    if let Some(inner) = array_inner(t) {
        return json!({ "type": "array", "items": schema_value_in_ctx(inner, refs, ctx_pkg, ctx_imports) });
    }
    if let Some(val_ty) = map_value_type(t) {
        return json!({
            "type": "object",
            "additionalProperties": schema_value_in_ctx(&val_ty, refs, ctx_pkg, ctx_imports)
        });
    }
    if let Some(page) = inferred_page(t, ctx_imports) {
        return match page {
            PageKind::MyBatisPlus(inner) => json!({
                "type": "object",
                "description": "分页结果（IPage 结构，插件按约定推断）",
                "properties": {
                    "records": { "type": "array", "items": schema_value_in_ctx(&inner, refs, ctx_pkg, ctx_imports) },
                    "total": { "type": "integer", "format": "int64" },
                    "size": { "type": "integer", "format": "int64" },
                    "current": { "type": "integer", "format": "int64" },
                    "pages": { "type": "integer", "format": "int64" }
                }
            }),
            PageKind::SpringData(inner) => json!({
                "type": "object",
                "description": "分页结果（Spring Data Page 结构，插件按约定推断）",
                "properties": {
                    "content": { "type": "array", "items": schema_value_in_ctx(&inner, refs, ctx_pkg, ctx_imports) },
                    "totalElements": { "type": "integer", "format": "int64" },
                    "totalPages": { "type": "integer", "format": "int32" },
                    "size": { "type": "integer", "format": "int32" },
                    "number": { "type": "integer", "format": "int32" }
                }
            }),
            PageKind::PageHelper(inner) => json!({
                "type": "object",
                "description": "分页结果（PageHelper PageInfo 结构，插件按约定推断）",
                "properties": {
                    "list": { "type": "array", "items": schema_value_in_ctx(&inner, refs, ctx_pkg, ctx_imports) },
                    "total": { "type": "integer", "format": "int64" },
                    "pageNum": { "type": "integer", "format": "int32" },
                    "pageSize": { "type": "integer", "format": "int32" },
                    "pages": { "type": "integer", "format": "int32" }
                }
            }),
        };
    }
    let (ty, fmt) = openapi_type(t);
    if ty == "ref" {
        if let Some(key) = refs.lookup_key(ctx_pkg, t) {
            return json!({ "$ref": format!("#/components/schemas/{}", key) });
        }
        let name = crate::spring::simple_type_name(t);
        // Source of this DTO is outside the project: keep the shape usable
        // instead of emitting a dangling $ref that many importers reject.
        return json!({ "type": "object", "description": format!("{}（未找到源码）", name) });
    }
    let mut m = Map::new();
    m.insert("type".into(), json!(ty));
    if let Some(f) = fmt {
        m.insert("format".into(), json!(f));
    }
    Value::Object(m)
}

/// Full object or enum schema for a DTO, with per-field comments; nested DTOs become $refs.
pub fn object_schema(schema: &Schema, refs: &SchemaSet) -> Value {
    if !schema.enum_values.is_empty() {
        let mut m = Map::new();
        m.insert("type".into(), json!("string"));
        let vals: Vec<Value> = schema
            .enum_values
            .iter()
            .map(|(name, _)| json!(name))
            .collect();
        m.insert("enum".into(), Value::Array(vals));
        let item_notes: Vec<String> = schema
            .enum_values
            .iter()
            .filter(|(_, d)| !d.is_empty())
            .map(|(n, d)| format!("{n}: {d}"))
            .collect();
        let desc = match (schema.desc.is_empty(), item_notes.is_empty()) {
            (false, false) => format!("{}（{}）", schema.desc, item_notes.join("，")),
            (false, true) => schema.desc.clone(),
            (true, false) => item_notes.join("，"),
            (true, true) => String::new(),
        };
        if !desc.is_empty() {
            m.insert("description".into(), json!(desc));
        }
        return Value::Object(m);
    }

    let mut m = Map::new();
    m.insert("type".into(), json!("object"));
    if !schema.desc.is_empty() {
        m.insert("description".into(), json!(schema.desc));
    }
    let mut props = Map::new();
    let mut required: Vec<Value> = Vec::new();
    for f in &schema.fields {
        let mut fm = schema_value_in_ctx(&f.java_type, refs, &schema.package, &[]);
        if let Value::Object(o) = &mut fm {
            if !f.desc.is_empty() {
                o.insert("description".into(), json!(f.desc));
            }
            if !o.contains_key("$ref") {
                if let Some(ex) = example_for_schema_obj(&f.name, o, f.example.as_deref()) {
                    o.insert("example".into(), ex);
                }
            }
        }
        props.insert(f.name.clone(), fm);
        if f.required {
            required.push(json!(f.name));
        }
    }
    m.insert("properties".into(), Value::Object(props));
    if !required.is_empty() {
        m.insert("required".into(), Value::Array(required));
    }
    Value::Object(m)
}

fn array_inner(t: &str) -> Option<&str> {
    for w in [
        "List",
        "Set",
        "Collection",
        "ArrayList",
        "LinkedList",
        "HashSet",
        "TreeSet",
        "LinkedHashSet",
        "Iterable",
    ] {
        let prefix = format!("{}<", w);
        if t.starts_with(&prefix) && t.ends_with('>') {
            return Some(t[prefix.len()..t.len() - 1].trim());
        }
    }
    if let Some(base) = t.strip_suffix("[]") {
        let base = base.trim();
        if !base.is_empty() {
            return Some(base);
        }
    }
    None
}

/// Java type -> (OpenAPI type, format). "ref" means a $ref to a DTO.
pub fn openapi_type(java_type: &str) -> (String, Option<String>) {
    let t = java_type.trim();
    let base = t.split('<').next().unwrap_or(t).trim_end_matches("[]");
    let base = base.rsplit('.').next().unwrap_or(base);
    match base {
        "int" | "Integer" => ("integer".into(), Some("int32".into())),
        "long" | "Long" | "BigInteger" => ("integer".into(), Some("int64".into())),
        "short" | "Short" => ("integer".into(), None),
        "double" | "Double" | "float" | "Float" | "BigDecimal" | "Number" => {
            ("number".into(), Some("double".into()))
        }
        "boolean" | "Boolean" => ("boolean".into(), None),
        "char" | "Character" | "String" | "CharSequence" | "YearMonth" | "Year" | "Duration" => {
            ("string".into(), None)
        }
        "Date" | "LocalDateTime" | "OffsetDateTime" | "ZonedDateTime" | "Instant" | "Timestamp" => {
            ("string".into(), Some("date-time".into()))
        }
        "LocalDate" => ("string".into(), Some("date".into())),
        "LocalTime" => ("string".into(), None),
        "UUID" => ("string".into(), Some("uuid".into())),
        "URI" | "URL" => ("string".into(), Some("uri".into())),
        "byte" | "Byte" => ("string".into(), Some("byte".into())),
        "Object" | "object" | "Map" | "HashMap" | "LinkedHashMap" | "TreeMap"
        | "ConcurrentHashMap" | "JSONObject" | "Void" | "void" => ("object".into(), None),
        "JSONArray" => ("array".into(), None),
        "MultipartFile" => ("string".into(), Some("binary".into())),
        _ => ("ref".into(), None),
    }
}

/// Human-friendly Apifox folder / OpenAPI tag name for an endpoint's controller.
pub fn folder_name_for(ep: &Endpoint) -> String {
    let desc = ep.controller_desc.trim();
    if !desc.is_empty() {
        desc.replace('/', " - ")
    } else {
        ep.controller.clone()
    }
}

/// Coerces an explicit string example or derives a realistic default example
/// for a primitive OpenAPI schema object.
fn example_for_schema_obj(
    name: &str,
    schema_obj: &Map<String, Value>,
    explicit: Option<&str>,
) -> Option<Value> {
    let ty = schema_obj.get("type").and_then(|v| v.as_str())?;
    let fmt = schema_obj.get("format").and_then(|v| v.as_str());
    if let Some(raw) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        return Some(parse_example_for_type(raw, ty));
    }
    if matches!(fmt, Some("binary")) {
        return None;
    }
    example_for_primitive(name, ty, fmt)
}

fn parse_example_for_type(raw: &str, ty: &str) -> Value {
    match ty {
        "integer" => raw
            .parse::<i64>()
            .map(|n| json!(n))
            .unwrap_or_else(|_| json!(raw)),
        "number" => raw
            .parse::<f64>()
            .map(|n| json!(n))
            .unwrap_or_else(|_| json!(raw)),
        "boolean" => match raw.to_ascii_lowercase().as_str() {
            "true" | "1" => json!(true),
            "false" | "0" => json!(false),
            _ => json!(raw),
        },
        _ => json!(raw),
    }
}

/// Generates a realistic primitive example from field/parameter name and OpenAPI type/format.
pub fn example_for_primitive(name: &str, ty: &str, fmt: Option<&str>) -> Option<Value> {
    let lower = name.to_ascii_lowercase();
    match ty {
        "integer" => {
            if lower == "page" || lower == "pagenum" || lower == "current" {
                Some(json!(1))
            } else if lower == "size" || lower == "pagesize" || lower == "limit" {
                Some(json!(10))
            } else if lower == "total" || lower == "totalelements" || lower == "count" {
                Some(json!(100))
            } else if lower == "code" {
                Some(json!(0))
            } else if lower == "age" {
                Some(json!(25))
            } else if lower == "id" || lower.ends_with("id") || lower == "status" || lower == "state" || lower == "type" {
                Some(json!(1))
            } else {
                Some(json!(0))
            }
        }
        "number" => {
            if lower.contains("price") || lower.contains("amount") || lower.contains("money") || lower.contains("fee") {
                Some(json!(99.9))
            } else if lower.contains("rate") || lower.contains("ratio") {
                Some(json!(0.5))
            } else {
                Some(json!(0.0))
            }
        }
        "boolean" => Some(json!(true)),
        "string" => match fmt {
            Some("date-time") => Some(json!("2026-01-01T00:00:00Z")),
            Some("date") => Some(json!("2026-01-01")),
            Some("uuid") => Some(json!("550e8400-e29b-41d4-a716-446655440000")),
            Some("uri") => Some(json!("https://example.com")),
            Some("binary") => None,
            _ => {
                if lower.contains("email") || lower.contains("mail") {
                    Some(json!("user@example.com"))
                } else if lower.contains("phone") || lower.contains("mobile") || lower == "tel" {
                    Some(json!("13800138000"))
                } else if lower.contains("url") || lower.contains("avatar") || lower.contains("link") {
                    Some(json!("https://example.com"))
                } else if lower.contains("username") || lower == "user" {
                    Some(json!("alice"))
                } else if lower == "msg" || lower == "message" {
                    Some(json!("ok"))
                } else if lower == "id" || lower.ends_with("id") {
                    Some(json!("1"))
                } else if lower.contains("name") || lower.contains("title") {
                    Some(json!("示例名称"))
                } else {
                    Some(json!("string"))
                }
            }
        },
        _ => None,
    }
}

/// Builds a concrete sample JSON value for a Java type expression (with cycle protection),
/// reused by Markdown, cURL, and `.http` exporters.
pub fn sample_json_for_type(
    type_name: &str,
    refs: &SchemaSet,
    ctx_pkg: &str,
    ctx_imports: &[String],
    field_name: &str,
    explicit: Option<&str>,
) -> Value {
    let mut visited = BTreeSet::new();
    sample_json_inner(type_name, refs, ctx_pkg, ctx_imports, field_name, explicit, &mut visited)
}

fn sample_json_inner(
    type_name: &str,
    refs: &SchemaSet,
    ctx_pkg: &str,
    ctx_imports: &[String],
    field_name: &str,
    explicit: Option<&str>,
    visited: &mut BTreeSet<String>,
) -> Value {
    let t = type_name.trim();
    if let Some(alias_key) = refs.lookup_alias(ctx_pkg, t) {
        if let Some(sc) = refs.schemas.get(alias_key) {
            return sample_json_for_schema(sc, refs, visited);
        }
    }
    if let Some(inner) = array_inner(t) {
        return Value::Array(vec![sample_json_inner(
            inner,
            refs,
            ctx_pkg,
            ctx_imports,
            field_name,
            None,
            visited,
        )]);
    }
    if let Some(val_ty) = map_value_type(t) {
        let mut m = Map::new();
        m.insert(
            "key".into(),
            sample_json_inner(&val_ty, refs, ctx_pkg, ctx_imports, "key", None, visited),
        );
        return Value::Object(m);
    }
    if let Some(page) = inferred_page(t, ctx_imports) {
        return match page {
            PageKind::MyBatisPlus(inner) => json!({
                "records": [sample_json_inner(&inner, refs, ctx_pkg, ctx_imports, "records", None, visited)],
                "total": 100,
                "size": 10,
                "current": 1,
                "pages": 10
            }),
            PageKind::SpringData(inner) => json!({
                "content": [sample_json_inner(&inner, refs, ctx_pkg, ctx_imports, "content", None, visited)],
                "totalElements": 100,
                "totalPages": 10,
                "size": 10,
                "number": 0
            }),
            PageKind::PageHelper(inner) => json!({
                "list": [sample_json_inner(&inner, refs, ctx_pkg, ctx_imports, "list", None, visited)],
                "total": 100,
                "pageNum": 1,
                "pageSize": 10,
                "pages": 10
            }),
        };
    }
    let (ty, fmt) = openapi_type(t);
    if ty == "ref" {
        if let Some(key) = refs.lookup_key(ctx_pkg, t) {
            if let Some(sc) = refs.schemas.get(key) {
                return sample_json_for_schema(sc, refs, visited);
            }
        }
        return json!({});
    }
    if let Some(raw) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        return parse_example_for_type(raw, &ty);
    }
    example_for_primitive(field_name, &ty, fmt.as_deref()).unwrap_or_else(|| json!({}))
}

fn sample_json_for_schema(
    sc: &Schema,
    refs: &SchemaSet,
    visited: &mut BTreeSet<String>,
) -> Value {
    if !sc.enum_values.is_empty() {
        return json!(sc.enum_values[0].0);
    }
    if !visited.insert(sc.name.clone()) {
        return json!({});
    }
    let mut m = Map::new();
    for f in &sc.fields {
        let v = sample_json_inner(
            &f.java_type,
            refs,
            &sc.package,
            &[],
            &f.name,
            f.example.as_deref(),
            visited,
        );
        m.insert(f.name.clone(), v);
    }
    visited.remove(&sc.name);
    Value::Object(m)
}

/// Builds a concrete sample JSON value for an endpoint's response (including envelope).
pub fn sample_json_for_response(ep: &Endpoint, refs: &SchemaSet) -> Option<Value> {
    let payload = ep.response.as_deref().map(|t| {
        sample_json_for_type(t, refs, &ep.package, &ep.imports, "data", None)
    });
    match &ep.response_envelope {
        Some(w) => {
            let env_schema = refs
                .lookup_key(&ep.package, w)
                .and_then(|k| refs.schemas.get(k))
                .cloned()
                .or_else(|| crate::spring::envelope_shape(w));
            let payload_field = env_schema
                .as_ref()
                .and_then(|s| s.payload_field.clone())
                .unwrap_or_else(|| "data".to_string());
            let mut visited = BTreeSet::new();
            let mut obj = match &env_schema {
                Some(sc) => sample_json_for_schema(sc, refs, &mut visited),
                None => json!({}),
            };
            if let Value::Object(m) = &mut obj {
                m.insert(payload_field, payload.unwrap_or(Value::Null));
            }
            Some(obj)
        }
        None => payload,
    }
}

fn snake(name: &str) -> String {
    let mut out = String::new();
    for (i, c) in name.chars().enumerate() {
        if c.is_ascii_uppercase() {
            if i > 0 {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}
