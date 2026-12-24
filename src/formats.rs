// Additional export formats: cURL commands, `.http` HTTP Client files, and TypeScript definitions.

use crate::model::{Endpoint, Param, Schema};
use crate::openapi::{
    openapi_type, sample_json_for_response, sample_json_for_type, SchemaSet,
};
use serde_json::Value;
use std::collections::BTreeMap;

pub const DEFAULT_BASE_URL: &str = "http://localhost:8080";

/// Renders a single endpoint as a ready-to-run `curl` command.
pub fn render_curl(ep: &Endpoint, refs: &SchemaSet, base_url: &str) -> String {
    let url = build_sample_url(ep, refs, base_url);
    let mut lines: Vec<String> = Vec::new();
    lines.push(format!("curl -X {} '{}'", ep.method, shell_escape_single(&url)));

    for p in ep.params.iter().filter(|p| p.location == "header") {
        let val = param_sample_string(p, refs, ep);
        lines.push(format!("  -H '{}: {}'", p.name, shell_escape_single(&val)));
    }

    let cookies: Vec<String> = ep
        .params
        .iter()
        .filter(|p| p.location == "cookie")
        .map(|p| format!("{}={}", p.name, param_sample_string(p, refs, ep)))
        .collect();
    if !cookies.is_empty() {
        lines.push(format!(
            "  -b '{}'",
            shell_escape_single(&cookies.join("; "))
        ));
    }

    let form_params: Vec<&Param> = ep
        .params
        .iter()
        .filter(|p| p.location == "formData")
        .collect();

    if let Some(body) = &ep.request_body {
        lines.push("  -H 'Content-Type: application/json'".into());
        let sample = sample_json_for_type(body, refs, &ep.package, &ep.imports, "body", None);
        let pretty = serde_json::to_string_pretty(&sample).unwrap_or_else(|_| "{}".into());
        lines.push(format!("  -d '{}'", shell_escape_single(&pretty)));
    } else if !form_params.is_empty() {
        for p in form_params {
            if is_binary_param(p) {
                lines.push(format!("  -F '{}=@/path/to/{}'", p.name, p.name));
            } else {
                let sample = sample_json_for_type(
                    &p.java_type,
                    refs,
                    &ep.package,
                    &ep.imports,
                    &p.name,
                    p.example.as_deref().or(p.default.as_deref()),
                );
                let val = json_to_inline_string(&sample);
                if matches!(sample, Value::Object(_) | Value::Array(_)) {
                    lines.push(format!(
                        "  -F '{}={};type=application/json'",
                        p.name,
                        shell_escape_single(&val)
                    ));
                } else {
                    lines.push(format!(
                        "  -F '{}={}'",
                        p.name,
                        shell_escape_single(&val)
                    ));
                }
            }
        }
    }

    lines.join(" \\\n")
}

/// Renders one or more endpoints into an IntelliJ / OpenIDEA `.http` HTTP Client file.
pub fn render_http(endpoints: &[Endpoint], refs: &SchemaSet, base_url: &str) -> String {
    let mut out = String::new();
    out.push_str("# 由 OpenIDEA 插件 Spring Api Export 自动生成\n");
    out.push_str(&format!("@baseUrl = {}\n\n", base_url.trim_end_matches('/')));

    for ep in endpoints {
        let title = if ep.summary.is_empty() {
            format!("{}#{}", ep.controller, ep.handler)
        } else {
            format!("{} ({}#{})", ep.summary, ep.controller, ep.handler)
        };
        out.push_str(&format!("### {title}\n"));
        let rel_url = build_sample_url(ep, refs, "{{baseUrl}}");
        out.push_str(&format!("{} {}\n", ep.method, rel_url));

        for p in ep.params.iter().filter(|p| p.location == "header") {
            let val = param_sample_string(p, refs, ep);
            out.push_str(&format!("{}: {}\n", p.name, val));
        }

        let cookies: Vec<String> = ep
            .params
            .iter()
            .filter(|p| p.location == "cookie")
            .map(|p| format!("{}={}", p.name, param_sample_string(p, refs, ep)))
            .collect();
        if !cookies.is_empty() {
            out.push_str(&format!("Cookie: {}\n", cookies.join("; ")));
        }

        let form_params: Vec<&Param> = ep
            .params
            .iter()
            .filter(|p| p.location == "formData")
            .collect();

        if let Some(body) = &ep.request_body {
            out.push_str("Content-Type: application/json\n\n");
            let sample = sample_json_for_type(body, refs, &ep.package, &ep.imports, "body", None);
            let pretty = serde_json::to_string_pretty(&sample).unwrap_or_else(|_| "{}".into());
            out.push_str(&pretty);
            out.push('\n');
        } else if !form_params.is_empty() {
            let boundary = "WebAppBoundary";
            out.push_str(&format!(
                "Content-Type: multipart/form-data; boundary={boundary}\n\n"
            ));
            for p in form_params {
                out.push_str(&format!("--{boundary}\n"));
                if is_binary_param(p) {
                    out.push_str(&format!(
                        "Content-Disposition: form-data; name=\"{}\"; filename=\"{}.bin\"\n\n< ./path/to/{}.bin\n",
                        p.name, p.name, p.name
                    ));
                } else {
                    let sample = sample_json_for_type(
                        &p.java_type,
                        refs,
                        &ep.package,
                        &ep.imports,
                        &p.name,
                        p.example.as_deref().or(p.default.as_deref()),
                    );
                    if matches!(sample, Value::Object(_) | Value::Array(_)) {
                        let pretty = serde_json::to_string_pretty(&sample).unwrap_or_else(|_| "{}".into());
                        out.push_str(&format!(
                            "Content-Disposition: form-data; name=\"{}\"\nContent-Type: application/json\n\n{}\n",
                            p.name, pretty
                        ));
                    } else {
                        out.push_str(&format!(
                            "Content-Disposition: form-data; name=\"{}\"\n\n{}\n",
                            p.name,
                            json_to_inline_string(&sample)
                        ));
                    }
                }
            }
            out.push_str(&format!("--{boundary}--\n"));
        }

        out.push('\n');
    }
    out
}

/// Renders TypeScript DTO interfaces, enum union types, and endpoint signatures (`docs/api.d.ts`).
pub fn render_typescript(endpoints: &[Endpoint], refs: &SchemaSet) -> String {
    let mut out = String::new();
    out.push_str("// 由 OpenIDEA 插件 Spring Api Export 自动生成\n\n");

    // 1. Schemas (interfaces & enums)
    for (name, sc) in &refs.schemas {
        if !sc.desc.is_empty() {
            out.push_str(&format!("/** {} */\n", sanitize_jsdoc(&sc.desc)));
        }
        if !sc.enum_values.is_empty() {
            for (val, desc) in &sc.enum_values {
                if !desc.is_empty() {
                    out.push_str(&format!("// {}: {}\n", val, desc));
                }
            }
            let union: Vec<String> = sc
                .enum_values
                .iter()
                .map(|(v, _)| format!("'{v}'"))
                .collect();
            out.push_str(&format!("export type {name} = {};\n\n", union.join(" | ")));
            continue;
        }
        out.push_str(&format!("export interface {name} {{\n"));
        for f in &sc.fields {
            if !f.desc.is_empty() {
                out.push_str(&format!("  /** {} */\n", sanitize_jsdoc(&f.desc)));
            }
            let opt = if f.required { "" } else { "?" };
            let ts_ty = java_to_ts_type(&f.java_type, refs, &sc.package, &[]);
            out.push_str(&format!("  {}{}: {};\n", ts_prop_name(&f.name), opt, ts_ty));
        }
        out.push_str("}\n\n");
    }

    // 2. Endpoint summary grouped by controller
    let mut order: Vec<String> = Vec::new();
    let mut grouped: BTreeMap<String, Vec<&Endpoint>> = BTreeMap::new();
    for e in endpoints {
        if !grouped.contains_key(&e.controller) {
            order.push(e.controller.clone());
        }
        grouped.entry(e.controller.clone()).or_default().push(e);
    }

    for ctrl in &order {
        let eps = &grouped[ctrl];
        if !eps[0].controller_desc.is_empty() {
            out.push_str(&format!("/** {} */\n", sanitize_jsdoc(&eps[0].controller_desc)));
        }
        out.push_str(&format!("export interface {ctrl}Api {{\n"));
        let mut used_names: BTreeMap<String, usize> = BTreeMap::new();
        for ep in eps {
            let count = used_names.entry(ep.handler.clone()).or_insert(0);
            *count += 1;
            let method_name = if *count == 1 {
                ep.handler.clone()
            } else {
                format!("{}_{}", ep.handler, ep.method.to_lowercase())
            };

            let mut doc = format!("{} {}", ep.method, ep.path);
            if !ep.summary.is_empty() {
                doc.push_str(" — ");
                doc.push_str(&sanitize_jsdoc(&ep.summary));
            }
            out.push_str(&format!("  /** {doc} */\n"));

            let mut args: Vec<String> = Vec::new();
            let query_or_path: Vec<&Param> = ep
                .params
                .iter()
                .filter(|p| matches!(p.location.as_str(), "path" | "query"))
                .collect();
            if !query_or_path.is_empty() {
                let fields: Vec<String> = query_or_path
                    .iter()
                    .map(|p| {
                        let opt = if p.required || p.location == "path" { "" } else { "?" };
                        let ty = java_to_ts_type(&p.java_type, refs, &ep.package, &ep.imports);
                        format!("{}{}: {}", ts_prop_name(&p.name), opt, ty)
                    })
                    .collect();
                args.push(format!("params: {{ {} }}", fields.join("; ")));
            }
            if let Some(body) = &ep.request_body {
                let opt = if ep.request_body_required { "" } else { "?" };
                let ty = java_to_ts_type(body, refs, &ep.package, &ep.imports);
                args.push(format!("body{opt}: {ty}"));
            } else if ep.params.iter().any(|p| p.location == "formData") {
                args.push("formData: FormData".into());
            }

            let ret_ts = ts_response_type(ep, refs);
            out.push_str(&format!(
                "  {}({}): Promise<{}>;\n",
                method_name,
                args.join(", "),
                ret_ts
            ));
        }
        out.push_str("}\n\n");
    }

    // Keep unused warning away if sample_json_for_response is needed elsewhere
    let _ = sample_json_for_response;
    out
}

fn ts_response_type(ep: &Endpoint, refs: &SchemaSet) -> String {
    let payload = ep
        .response
        .as_deref()
        .map(|t| java_to_ts_type(t, refs, &ep.package, &ep.imports));
    match (&ep.response_envelope, payload) {
        (Some(w), Some(p)) => {
            if let Some(key) = refs.lookup_key(&ep.package, w) {
                let pf = refs
                    .schemas
                    .get(key)
                    .and_then(|s| s.payload_field.as_deref())
                    .unwrap_or("data");
                format!("Omit<{key}, '{pf}'> & {{ {pf}: {p} }}")
            } else {
                format!("{{ code: number; msg?: string; data: {p} }}")
            }
        }
        (Some(w), None) => {
            if let Some(key) = refs.lookup_key(&ep.package, w) {
                key.to_string()
            } else {
                "{ code: number; msg?: string; data?: unknown }".to_string()
            }
        }
        (None, Some(p)) => p,
        (None, None) => "void".to_string(),
    }
}

fn java_to_ts_type(
    java_type: &str,
    refs: &SchemaSet,
    ctx_pkg: &str,
    ctx_imports: &[String],
) -> String {
    let t = java_type.trim();
    if t.is_empty() || t == "?" {
        return "unknown".to_string();
    }
    if let Some(alias_key) = refs.lookup_alias(ctx_pkg, t) {
        if refs.schemas.contains_key(alias_key) {
            return alias_key.to_string();
        }
    }
    if let Some(base) = t.strip_suffix("[]") {
        let inner = java_to_ts_type(base, refs, ctx_pkg, ctx_imports);
        return format!("{inner}[]");
    }
    if let Some(o) = t.find('<') {
        if t.ends_with('>') {
            let base = crate::spring::simple_type_name(&t[..o]);
            let inner = &t[o + 1..t.len() - 1];
            match base.as_str() {
                "List" | "Set" | "Collection" | "ArrayList" | "LinkedList" | "HashSet"
                | "TreeSet" | "LinkedHashSet" | "Iterable" => {
                    let elem = java_to_ts_type(inner, refs, ctx_pkg, ctx_imports);
                    return format!("{elem}[]");
                }
                "Map" | "HashMap" | "LinkedHashMap" | "TreeMap" | "ConcurrentHashMap" => {
                    let args = crate::spring::split_type_args(inner);
                    let val = args
                        .get(1)
                        .map(|v| java_to_ts_type(v, refs, ctx_pkg, ctx_imports))
                        .unwrap_or_else(|| "unknown".into());
                    return format!("Record<string, {val}>");
                }
                "IPage" => {
                    let elem = java_to_ts_type(inner, refs, ctx_pkg, ctx_imports);
                    return format!(
                        "{{ records: {elem}[]; total: number; size: number; current: number; pages: number }}"
                    );
                }
                "PageInfo" => {
                    let elem = java_to_ts_type(inner, refs, ctx_pkg, ctx_imports);
                    return format!(
                        "{{ list: {elem}[]; total: number; pageNum: number; pageSize: number; pages: number }}"
                    );
                }
                "Page" => {
                    let elem = java_to_ts_type(inner, refs, ctx_pkg, ctx_imports);
                    let is_spring_data = ctx_imports.iter().any(|imp| {
                        imp == "org.springframework.data.domain.Page"
                            || imp == "org.springframework.data.domain.*"
                    });
                    if is_spring_data {
                        return format!(
                            "{{ content: {elem}[]; totalElements: number; totalPages: number; size: number; number: number }}"
                        );
                    }
                    return format!(
                        "{{ records: {elem}[]; total: number; size: number; current: number; pages: number }}"
                    );
                }
                _ => {}
            }
        }
    }

    let (ty, fmt) = openapi_type(t);
    match ty.as_str() {
        "integer" | "number" => "number".into(),
        "boolean" => "boolean".into(),
        "string" => {
            if fmt.as_deref() == Some("binary") {
                "File | Blob".into()
            } else {
                "string".into()
            }
        }
        "array" => "unknown[]".into(),
        "object" => "Record<string, unknown>".into(),
        _ => refs
            .lookup_key(ctx_pkg, t)
            .map(str::to_string)
            .unwrap_or_else(|| "Record<string, unknown>".into()),
    }
}

fn build_sample_url(ep: &Endpoint, refs: &SchemaSet, base_url: &str) -> String {
    let mut path = ep.path.clone();
    for p in ep.params.iter().filter(|p| p.location == "path") {
        let val = param_sample_string(p, refs, ep);
        path = replace_path_placeholder(&path, &p.name, &val);
    }
    let mut url = format!("{}{}", base_url.trim_end_matches('/'), path);
    let query_pairs: Vec<String> = ep
        .params
        .iter()
        .filter(|p| p.location == "query")
        .map(|p| {
            let val = param_sample_string(p, refs, ep);
            format!("{}={}", p.name, url_encode_query(&val))
        })
        .collect();
    if !query_pairs.is_empty() {
        url.push('?');
        url.push_str(&query_pairs.join("&"));
    }
    url
}

fn replace_path_placeholder(path: &str, name: &str, value: &str) -> String {
    let mut out = String::new();
    let chars: Vec<char> = path.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '{' {
            let mut j = i + 1;
            while j < chars.len() && chars[j] != '}' {
                j += 1;
            }
            if j < chars.len() {
                let inner: String = chars[i + 1..j].iter().collect();
                let key = inner.split(':').next().unwrap_or("").trim();
                if key == name {
                    out.push_str(value);
                } else {
                    out.push('{');
                    out.push_str(&inner);
                    out.push('}');
                }
                i = j + 1;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

fn param_sample_string(p: &Param, refs: &SchemaSet, ep: &Endpoint) -> String {
    if let Some(ex) = p.example.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        return ex.to_string();
    }
    if let Some(d) = p.default.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        return d.to_string();
    }
    let val = sample_json_for_type(&p.java_type, refs, &ep.package, &ep.imports, &p.name, None);
    json_to_inline_string(&val)
}

fn is_binary_param(p: &Param) -> bool {
    let base = crate::spring::simple_type_name(&p.java_type);
    base == "MultipartFile" || p.java_type.contains("MultipartFile")
}

fn json_to_inline_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Null => String::new(),
        Value::Array(arr) => arr
            .first()
            .map(json_to_inline_string)
            .unwrap_or_default(),
        Value::Object(_) => serde_json::to_string(v).unwrap_or_else(|_| "{}".into()),
    }
}

fn shell_escape_single(s: &str) -> String {
    s.replace('\'', "'\\''")
}

fn url_encode_query(s: &str) -> String {
    let mut out = String::new();
    for b in s.as_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char);
            }
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

fn sanitize_jsdoc(s: &str) -> String {
    s.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .replace("*/", "* /")
}

fn ts_prop_name(name: &str) -> String {
    let valid_ident = !name.is_empty()
        && name
            .chars()
            .enumerate()
            .all(|(i, c)| (i > 0 && c.is_ascii_digit()) || c.is_ascii_alphabetic() || c == '_' || c == '$');
    if valid_ident {
        name.to_string()
    } else {
        format!("'{}'", name.replace('\'', "\\'"))
    }
}

#[allow(dead_code)]
fn _keep_schema_import(_: &Schema) {}
