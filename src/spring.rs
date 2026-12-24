// Spring-specific mapping: JavaClass -> Endpoint / Schema.

use crate::java::{ann_path, ann_paths, is_keyword, Ann, JavaClass, MethodRaw};
use crate::markdown::DtoResolver;
use crate::model::{Endpoint, FieldDoc, Param, Schema};
use std::collections::BTreeMap;

/// True when the class looks like a Spring controller and is not hidden.
pub fn is_controller(cls: &JavaClass) -> bool {
    if is_hidden_anns(&cls.anns) {
        return false;
    }
    cls.anns.iter().any(|a| {
        matches!(
            a.name.as_str(),
            "RestController" | "Controller" | "RequestMapping" // RequestMapping alone is rare but valid
        )
    })
}

/// True when `@Hidden` / `@ApiIgnore` / `@Operation(hidden = true)` / `@ApiOperation(hidden = true)` marks an element hidden.
pub fn is_hidden_anns(anns: &[Ann]) -> bool {
    anns.iter().any(|a| match a.name.as_str() {
        "Hidden" | "ApiIgnore" => true,
        "Operation" | "ApiOperation" => crate::java::ann_bool(a, "hidden") == Some(true),
        _ => false,
    })
}

/// Base paths from class-level `@RequestMapping` (supports multi-path arrays).
/// Always returns at least one entry (`vec![""]` when no class-level path is declared).
pub fn base_paths(cls: &JavaClass) -> Vec<String> {
    for a in &cls.anns {
        if a.name == "RequestMapping" {
            let ps = ann_paths(a);
            if !ps.is_empty() {
                return ps;
            }
        }
    }
    vec![String::new()]
}

/// First base path from class-level @RequestMapping("/api/user").
#[allow(dead_code)]
pub fn base_path(cls: &JavaClass) -> String {
    base_paths(cls).into_iter().next().unwrap_or_default()
}

/// Extract the path variable names, in order, from a path template.
fn path_variables(path: &str) -> Vec<String> {
    let mut out = Vec::new();
    let chars: Vec<char> = path.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '{' {
            let mut j = i + 1;
            while j < chars.len() && chars[j] != '}' {
                j += 1;
            }
            let inner: String = chars[i + 1..j.min(chars.len())].iter().collect();
            // `id` or `id:regex`
            let name = inner.split(':').next().unwrap_or("").trim().to_string();
            if !name.is_empty() {
                out.push(name);
            }
            i = j + 1;
        } else {
            i += 1;
        }
    }
    out
}

fn join_path(base: &str, sub: &str) -> String {
    let base = base.trim().trim_matches('/');
    let sub = sub.trim().trim_matches('/');
    match (base.is_empty(), sub.is_empty()) {
        (true, true) => "/".to_string(),
        (false, true) => format!("/{base}"),
        (true, false) => format!("/{sub}"),
        (false, false) => format!("/{base}/{sub}"),
    }
}

/// HTTP verbs Spring accepts in `RequestMethod`.
const HTTP_VERBS: &[&str] = &["GET", "POST", "PUT", "DELETE", "PATCH", "HEAD", "OPTIONS", "TRACE"];

/// `@RequestMapping(method = RequestMethod.POST)` — Spring declares `method` as
/// `RequestMethod[]`, so `{GET, POST}` maps the handler to several endpoints.
/// Returns every recognised verb, in declaration order, in either attribute order.
fn explicit_methods(anns: &[crate::java::Ann]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for a in anns {
        if a.name != "RequestMapping" {
            continue;
        }
        let raw = match crate::java::ann_attr_raw(a, "method") {
            Some(r) => r,
            None => continue,
        };
        let inner = raw.trim().trim_start_matches('{').trim_end_matches('}').to_string();
        for part in crate::java::split_args(&inner) {
            let verb = part.trim().rsplit('.').next().unwrap_or("").trim().to_uppercase();
            if HTTP_VERBS.contains(&verb.as_str()) && !out.contains(&verb) {
                out.push(verb);
            }
        }
    }
    out
}

const MAPPING_ANNOS: &[(&str, &str)] = &[
    ("GetMapping", "GET"),
    ("PostMapping", "POST"),
    ("PutMapping", "PUT"),
    ("DeleteMapping", "DELETE"),
    ("PatchMapping", "PATCH"),
];

/// Splits a parameter list on top-level commas (respecting <>/() nesting and quotes).
fn split_params(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth_angle = 0i32;
    let mut depth_paren = 0i32;
    let mut in_str = false;
    let mut in_char = false;
    let mut escaped = false;
    let mut cur = String::new();
    for c in text.chars() {
        if in_str {
            cur.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_str = false;
            }
            continue;
        }
        if in_char {
            cur.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '\'' {
                in_char = false;
            }
            continue;
        }
        match c {
            '"' => {
                in_str = true;
                cur.push(c);
            }
            '\'' => {
                in_char = true;
                cur.push(c);
            }
            '<' => { depth_angle += 1; cur.push(c); }
            '>' => { depth_angle -= 1; cur.push(c); }
            '(' => { depth_paren += 1; cur.push(c); }
            ')' => { depth_paren -= 1; cur.push(c); }
            ',' if depth_angle == 0 && depth_paren == 0 => {
                out.push(cur.trim().to_string());
                cur.clear();
            }
            _ => cur.push(c),
        }
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim().to_string());
    }
    out
}

/// Skips a balanced `(...)` starting at `chars[start] == '('`, respecting string
/// and char literals. Returns the index just past the matching `)`.
fn skip_balanced_parens(chars: &[char], start: usize) -> usize {
    let mut i = start;
    let mut d = 0i32;
    let mut in_str = false;
    let mut in_char = false;
    let mut escaped = false;
    while i < chars.len() {
        let c = chars[i];
        if in_str {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if in_char {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '\'' {
                in_char = false;
            }
            i += 1;
            continue;
        }
        match c {
            '"' => in_str = true,
            '\'' => in_char = true,
            '(' => d += 1,
            ')' => {
                d -= 1;
                if d == 0 {
                    return i + 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    i
}

/// The parameter's declared name = last identifier after annotations and generics.
fn param_name_decl(decl: &str) -> Option<(String, String)> {
    // Strip annotations `@Foo("x")` / `@pkg.Foo(...)` respecting string literals.
    let mut cleaned = String::new();
    let chars: Vec<char> = decl.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '@' {
            i += 1;
            while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_' || chars[i] == '$' || chars[i] == '.') {
                i += 1;
            }
            while i < chars.len() && chars[i].is_whitespace() {
                i += 1;
            }
            if i < chars.len() && chars[i] == '(' {
                i = skip_balanced_parens(&chars, i);
            }
            cleaned.push(' ');
        } else {
            cleaned.push(chars[i]);
            i += 1;
        }
    }
    let t = cleaned.trim();
    // remove `final`
    let t = t.split_whitespace().filter(|w| *w != "final").collect::<Vec<_>>().join(" ");
    // name = last identifier token
    let name = t.rsplit(' ').next()?.trim().to_string();
    if name.is_empty() || is_keyword(&name) {
        return None;
    }
    let mut ty = t[..t.len().saturating_sub(name.len())].trim().to_string();
    // `String... args` == `String[] args`
    if ty.ends_with("...") {
        ty = format!("{}[]", ty.trim_end_matches('.'));
    }
    if ty.is_empty() {
        return None;
    }
    Some((name, ty))
}

/// Reads `attr = "v"` from a param annotation's args (raw Java text with strings).
fn ann_attr_string(args: &str, attr: &str) -> Option<String> {
    crate::java::ann_string(&crate::java::Ann { name: String::new(), args: args.to_string() }, attr)
}

/// Reads `attr = true/false` from a param annotation's args.
fn ann_attr_bool(args: &str, attr: &str) -> Option<bool> {
    crate::java::ann_bool(&crate::java::Ann { name: String::new(), args: args.to_string() }, attr)
}

/// The wire name of `@RequestParam` / `@PathVariable` / `@RequestHeader`:
/// `value = "x"`, `name = "x"`, or the shorthand `@RequestParam("x")`.
/// `None` means "use the Java variable name".
fn param_alias(args: &str) -> Option<String> {
    let ann = crate::java::Ann { name: String::new(), args: args.to_string() };
    crate::java::ann_string(&ann, "value")
        .or_else(|| crate::java::ann_string(&ann, "name"))
        .or_else(|| crate::java::ann_positional_string(&ann))
}

/// Summary and description from `@Operation` (SpringDoc / Swagger 3) or
/// `@ApiOperation` (Swagger 2).
fn operation_doc(anns: &[crate::java::Ann]) -> (Option<String>, Option<String>) {
    for a in anns {
        if a.name == "Operation" {
            let summary = crate::java::ann_string(a, "summary")
                .or_else(|| crate::java::ann_positional_string(a));
            let desc = crate::java::ann_string(a, "description");
            if summary.is_some() || desc.is_some() {
                return (summary, desc);
            }
        }
        if a.name == "ApiOperation" {
            let summary = crate::java::ann_string(a, "value")
                .or_else(|| crate::java::ann_positional_string(a));
            let desc = crate::java::ann_string(a, "notes");
            if summary.is_some() || desc.is_some() {
                return (summary, desc);
            }
        }
    }
    (None, None)
}

/// Controller description fallback from `@Tag` (Swagger 3) or `@Api` (Swagger 2).
fn controller_ann_desc(anns: &[crate::java::Ann]) -> Option<String> {
    for a in anns {
        if a.name == "Tag" {
            if let Some(v) = crate::java::ann_string(a, "name")
                .or_else(|| crate::java::ann_string(a, "description"))
                .or_else(|| crate::java::ann_positional_string(a))
            {
                return Some(v);
            }
        }
        if a.name == "Api" {
            if let Some(v) = crate::java::ann_string(a, "tags")
                .or_else(|| crate::java::ann_string(a, "value"))
                .or_else(|| crate::java::ann_positional_string(a))
            {
                return Some(v);
            }
        }
    }
    None
}

/// Parses all endpoints on a controller class, inheriting mapping annotations,
/// class base paths, and Javadoc from implemented API interfaces when present.
pub fn parse_controller_endpoints(cls: &JavaClass, resolver: &DtoResolver) -> Vec<Endpoint> {
    if !is_controller(cls) {
        return Vec::new();
    }
    let ifaces = collect_interfaces(cls, resolver);

    let mut cls_bases = base_paths(cls);
    if cls_bases.len() == 1 && cls_bases[0].is_empty() {
        for iface in &ifaces {
            let ib = base_paths(iface);
            if !(ib.len() == 1 && ib[0].is_empty()) {
                cls_bases = ib;
                break;
            }
        }
    }

    let controller_desc = cls
        .javadoc
        .as_ref()
        .map(|j| j.desc.lines().next().unwrap_or("").trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| controller_ann_desc(&cls.anns))
        .or_else(|| {
            ifaces.iter().find_map(|iface| {
                iface
                    .javadoc
                    .as_ref()
                    .map(|j| j.desc.lines().next().unwrap_or("").trim().to_string())
                    .filter(|s| !s.is_empty())
                    .or_else(|| controller_ann_desc(&iface.anns))
            })
        })
        .unwrap_or_default();

    let mut out = Vec::new();
    for m in &cls.methods {
        if has_mapping_ann(&m.anns) {
            out.extend(parse_endpoints_with_context(cls, m, &cls_bases, &controller_desc));
            continue;
        }
        // Fallback: inherit mapping + param annotations + Javadoc from an implemented API interface.
        let m_arity = split_params(&m.params_text).len();
        if let Some(iface_m) = ifaces.iter().find_map(|iface| {
            iface
                .methods
                .iter()
                .find(|im| im.name == m.name && split_params(&im.params_text).len() == m_arity && has_mapping_ann(&im.anns))
        }) {
            let mut merged = m.clone();
            merged.anns.extend(iface_m.anns.clone());
            if merged.javadoc.is_none() {
                merged.javadoc = iface_m.javadoc.clone();
            }
            if !merged.params_text.contains('@') && iface_m.params_text.contains('@') {
                merged.params_text = iface_m.params_text.clone();
            }
            out.extend(parse_endpoints_with_context(cls, &merged, &cls_bases, &controller_desc));
        }
    }
    out
}

fn has_mapping_ann(anns: &[Ann]) -> bool {
    anns.iter().any(|a| {
        a.name == "RequestMapping" || MAPPING_ANNOS.iter().any(|(name, _)| *name == a.name)
    })
}

fn collect_interfaces<'a>(cls: &'a JavaClass, resolver: &'a DtoResolver) -> Vec<&'a JavaClass> {
    let mut out = Vec::new();
    let mut visited = std::collections::BTreeSet::new();
    let mut stack: Vec<(String, String, Vec<String>)> = cls
        .interfaces
        .iter()
        .map(|i| (i.clone(), cls.package.clone(), cls.imports.clone()))
        .collect();
    while let Some((iface_expr, pkg, imports)) = stack.pop() {
        if let Some(ic) = resolver.resolve_class(&iface_expr, &pkg, &imports) {
            let fqn = DtoResolver::fqn_of(ic);
            if visited.insert(fqn) {
                for parent in &ic.interfaces {
                    stack.push((parent.clone(), ic.package.clone(), ic.imports.clone()));
                }
                out.push(ic);
            }
        }
    }
    out
}

/// Parses one controller method into one endpoint per declared (HTTP method, path).
/// Empty when the method carries no mapping or is marked hidden.
#[allow(dead_code)]
pub fn parse_endpoints(cls: &JavaClass, m: &MethodRaw) -> Vec<Endpoint> {
    let controller_desc = cls
        .javadoc
        .as_ref()
        .map(|j| j.desc.lines().next().unwrap_or("").trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| controller_ann_desc(&cls.anns))
        .unwrap_or_default();
    parse_endpoints_with_context(cls, m, &base_paths(cls), &controller_desc)
}

fn parse_endpoints_with_context(
    cls: &JavaClass,
    m: &MethodRaw,
    cls_bases: &[String],
    controller_desc: &str,
) -> Vec<Endpoint> {
    if is_hidden_anns(&m.anns) {
        return Vec::new();
    }
    let mut methods: Vec<String> = Vec::new();
    let mut sub_paths: Vec<String> = Vec::new();
    let mut has_request_mapping = false;
    for a in &m.anns {
        for (name, verb) in MAPPING_ANNOS {
            if &a.name == name {
                if methods.is_empty() {
                    methods.push(verb.to_string());
                }
                let ps = ann_paths(a);
                if !ps.is_empty() {
                    sub_paths = ps;
                }
            }
        }
        if a.name == "RequestMapping" {
            has_request_mapping = true;
            if sub_paths.is_empty() {
                sub_paths = ann_paths(a);
            }
            if methods.is_empty() {
                methods = explicit_methods(&m.anns);
            }
        }
    }
    if methods.is_empty() {
        if has_request_mapping {
            // Bare `@RequestMapping("/foo")` without `method = ...` accepts any verb;
            // default to GET so the endpoint is not silently dropped.
            methods.push("GET".to_string());
        } else {
            return Vec::new();
        }
    }
    if sub_paths.is_empty() {
        sub_paths.push(String::new());
    }

    let mut full_paths: Vec<String> = Vec::new();
    for b in cls_bases {
        for s in &sub_paths {
            let p = join_path(b, s);
            if !full_paths.contains(&p) {
                full_paths.push(p);
            }
        }
    }

    let jd = m.javadoc.as_ref();
    let (op_summary, op_desc) = operation_doc(&m.anns);
    let summary = jd
        .map(|j| j.desc.lines().next().unwrap_or("").trim().to_string())
        .filter(|s| !s.is_empty())
        .or(op_summary)
        .unwrap_or_else(|| m.name.clone());
    let description = jd
        .map(|j| {
            j.desc
                .lines()
                .skip(1)
                .collect::<Vec<_>>()
                .join("\n")
                .trim()
                .to_string()
        })
        .filter(|s| !s.is_empty())
        .or(op_desc)
        .unwrap_or_default();

    let mut base_ep = Endpoint {
        method: methods[0].clone(),
        path: full_paths[0].clone(),
        controller: cls.name.clone(),
        package: cls.package.clone(),
        imports: cls.imports.clone(),
        controller_desc: controller_desc.to_string(),
        handler: m.name.clone(),
        summary,
        description,
        start_line: m.start_line,
        end_line: m.end_line,
        ..Default::default()
    };

    // ---- parameters ----
    let jd_params = jd.map(|j| &j.params).cloned().unwrap_or_default();
    let jd_get = |name: &str| -> String {
        jd_params
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, d)| d.trim().to_string())
            .unwrap_or_default()
    };

    let pieces = split_params(&m.params_text);
    for piece in &pieces {
        let piece_anns = collect_param_anns(piece);
        let (name, ty) = match param_name_decl(piece) {
            Some(x) => x,
            None => continue,
        };

        // Skip internal/injected or explicitly hidden parameters.
        let skip_param = piece_anns.iter().any(|(an, args)| match an.as_str() {
            "AuthenticationPrincipal"
            | "SessionAttribute"
            | "RequestAttribute"
            | "CurrentUser"
            | "ApiIgnore"
            | "Hidden" => true,
            "Parameter" | "ApiParam" => ann_attr_bool(args, "hidden") == Some(true),
            _ => false,
        });
        if skip_param {
            continue;
        }

        let mut location: Option<String> = None;
        let mut required: Option<bool> = None;
        let mut default: Option<String> = None;
        let mut example: Option<String> = None;
        let mut body_type: Option<String> = None;
        let mut alias: Option<String> = None;

        for (an, args) in &piece_anns {
            match an.as_str() {
                "RequestParam" => {
                    location = Some("query".into());
                    alias = param_alias(args);
                    if let Some(req) = ann_attr_bool(args, "required") {
                        required = Some(req);
                    }
                    if let Some(d) = ann_attr_string(args, "defaultValue") {
                        default = Some(d);
                        required = Some(false);
                    }
                }
                "RequestPart" => {
                    location = Some("formData".into());
                    alias = param_alias(args);
                    if let Some(req) = ann_attr_bool(args, "required") {
                        required = Some(req);
                    }
                }
                "PathVariable" => {
                    location = Some("path".into());
                    alias = param_alias(args);
                }
                "RequestHeader" => {
                    location = Some("header".into());
                    alias = param_alias(args);
                    if let Some(req) = ann_attr_bool(args, "required") {
                        required = Some(req);
                    }
                    if let Some(d) = ann_attr_string(args, "defaultValue") {
                        default = Some(d);
                        required = Some(false);
                    }
                }
                "CookieValue" => {
                    location = Some("cookie".into());
                    alias = param_alias(args);
                    if let Some(req) = ann_attr_bool(args, "required") {
                        required = Some(req);
                    }
                    if let Some(d) = ann_attr_string(args, "defaultValue") {
                        default = Some(d);
                        required = Some(false);
                    }
                }
                "Parameter" | "ApiParam" | "Schema" => {
                    if example.is_none() {
                        example = ann_attr_string(args, "example");
                    }
                }
                "RequestBody" => {
                    body_type = Some(ty.clone());
                    if let Some(req) = ann_attr_bool(args, "required") {
                        required = Some(req);
                    }
                }
                "ModelAttribute" | "ParameterObject" => {
                    // binds query params from DTO fields; expanded later
                    location = Some("object".into());
                }
                _ => {}
            }
        }

        if let Some(bt) = body_type {
            base_ep.request_body = Some(bt);
            base_ep.request_body_required = required.unwrap_or(true);
            base_ep.request_desc = jd_get(&name);
            continue;
        }

        // File uploads (`MultipartFile`, `MultipartFile[]`, `List<MultipartFile>`) belong
        // in `multipart/form-data`, even when annotated with `@RequestParam` or unannotated.
        let loc = if is_multipart_type(&ty) {
            "formData".to_string()
        } else {
            location.unwrap_or_else(|| {
                // Spring binds simple unannotated params from the query string
                if is_simple_type(&ty) { "query".to_string() } else { "object".to_string() }
            })
        };

        // Spring binds by the annotation alias when one is given; the Java
        // variable name is only a fallback. Javadoc @param always documents
        // the variable name, so the description is looked up with `name`.
        let wire_name = alias.clone().unwrap_or_else(|| name.clone());
        let mut p = Param {
            name: wire_name,
            location: loc,
            java_type: ty.clone(),
            required: required.unwrap_or(true),
            default,
            example,
            desc: jd_get(&name),
        };
        if p.location == "query" && p.java_type.contains("Map") && p.java_type.contains('<') {
            // Map params are untyped query bags
            p.java_type = "object".into();
        }
        base_ep.params.push(p);
    }

    // ---- response ----
    let (envelope, payload) = response_shape(&m.return_type);
    base_ep.response_envelope = envelope;
    base_ep.response = payload;
    base_ep.return_desc = jd.map(|j| j.ret.clone()).unwrap_or_default();

    // Expand cartesian product of (path x HTTP verb); apply path-variable sync per path.
    let mut out = Vec::new();
    for path in &full_paths {
        for verb in &methods {
            let mut ep = base_ep.clone();
            ep.method = verb.clone();
            ep.path = path.clone();
            for v in path_variables(&ep.path) {
                if !ep.params.iter().any(|p| p.name == v) {
                    ep.params.push(Param {
                        name: v.clone(),
                        location: "path".into(),
                        java_type: "String".into(),
                        required: true,
                        default: None,
                        example: None,
                        desc: jd_get(&v),
                    });
                } else {
                    for p in ep.params.iter_mut() {
                        if p.name == v {
                            p.location = "path".into();
                            p.required = true;
                        }
                    }
                }
            }
            out.push(ep);
        }
    }
    out
}

/// First endpoint of `parse_endpoints`; None when the method has no mapping.
#[allow(dead_code)]
pub fn parse_endpoint(cls: &JavaClass, m: &MethodRaw) -> Option<Endpoint> {
    parse_endpoints(cls, m).into_iter().next()
}

fn collect_param_anns(piece: &str) -> Vec<(String, String)> {
    // Find `@Name(...)` / `@pkg.Name(...)` at top level, respecting string/char literals.
    let mut out = Vec::new();
    let chars: Vec<char> = piece.chars().collect();
    let mut i = 0;
    let mut in_str = false;
    let mut in_char = false;
    let mut escaped = false;
    while i < chars.len() {
        let c = chars[i];
        if in_str {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if in_char {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '\'' {
                in_char = false;
            }
            i += 1;
            continue;
        }
        match c {
            '"' => {
                in_str = true;
                i += 1;
            }
            '\'' => {
                in_char = true;
                i += 1;
            }
            '@' => {
                let start = i;
                i += 1;
                while i < chars.len()
                    && (chars[i].is_alphanumeric() || chars[i] == '_' || chars[i] == '$' || chars[i] == '.')
                {
                    i += 1;
                }
                let full_name: String = chars[start + 1..i].iter().collect();
                let name = full_name
                    .rsplit('.')
                    .next()
                    .unwrap_or(&full_name)
                    .to_string();
                while i < chars.len() && chars[i].is_whitespace() {
                    i += 1;
                }
                let mut args = String::new();
                if i < chars.len() && chars[i] == '(' {
                    let arg_start = i + 1;
                    let after_close = skip_balanced_parens(&chars, i);
                    let arg_end = after_close.saturating_sub(1).max(arg_start);
                    args = chars[arg_start..arg_end].iter().collect();
                    i = after_close;
                }
                if !name.is_empty() {
                    out.push((name, args));
                }
            }
            _ => {
                i += 1;
            }
        }
    }
    out
}

/// Java type -> simple class name (drops package, generics, array suffix).
pub fn simple_type_name(t: &str) -> String {
    let base = t.split('<').next().unwrap_or(t).trim();
    let base = base.trim_end_matches("[]").trim();
    base.rsplit('.').next().unwrap_or(base).trim().to_string()
}

fn is_simple_type(t: &str) -> bool {
    let base = simple_type_name(t);
    matches!(
        base.as_str(),
        "String" | "int" | "Integer" | "long" | "Long" | "short" | "Short"
            | "double" | "Double" | "float" | "Float" | "boolean" | "Boolean"
            | "BigDecimal" | "BigInteger" | "Date" | "LocalDate" | "LocalDateTime"
            | "LocalTime" | "OffsetDateTime" | "ZonedDateTime" | "Instant"
            | "UUID" | "char" | "Character" | "byte" | "Byte"
    )
}

/// True for `MultipartFile`, `MultipartFile[]`, or `List<MultipartFile>` / `Set<MultipartFile>` / `Collection<MultipartFile>`.
fn is_multipart_type(t: &str) -> bool {
    let t = t.trim();
    if simple_type_name(t) == "MultipartFile" {
        return true;
    }
    for w in ["List", "Set", "Collection", "ArrayList", "LinkedList"] {
        if let Some(inner) = generic_inner(t, w) {
            if simple_type_name(&inner) == "MultipartFile" {
                return true;
            }
        }
    }
    false
}

/// Servlet / Spring Security / reactive framework parameters that carry no API meaning.
const FRAMEWORK_TYPES: &[&str] = &[
    "HttpServletRequest", "HttpServletResponse", "ServletRequest", "ServletResponse",
    "BindingResult", "Errors", "Model", "ModelMap", "BindingAwareModelMap",
    "HttpSession", "Principal", "Locale", "TimeZone", "SessionStatus",
    "RedirectAttributes", "UriComponentsBuilder", "HttpHeaders", "WebRequest",
    "NativeWebRequest", "MultipartHttpServletRequest", "MultipartRequest",
    "InputStream", "OutputStream", "Reader", "Writer", "HttpMethod",
    "Authentication", "UserDetails", "OAuth2User", "Jwt", "Sort",
    "ServerHttpRequest", "ServerHttpResponse", "ServerWebExchange",
    "ReactiveHttpOutputMessage", "WebSession", "ModelAndView", "RedirectView",
];

pub fn is_framework_type(t: &str) -> bool {
    FRAMEWORK_TYPES.contains(&simple_type_name(t).as_str())
}

/// True for `List<...>` / `Set<...>` / `Collection<...>` / `Map<...>`.
fn is_collection_type(t: &str) -> bool {
    matches!(
        simple_type_name(t).as_str(),
        "List" | "Set" | "Collection" | "Map" | "ArrayList" | "LinkedList"
            | "HashSet" | "TreeSet" | "LinkedHashSet" | "HashMap" | "LinkedHashMap"
            | "TreeMap" | "ConcurrentHashMap" | "Iterable"
    )
}

/// Transport wrappers that unwrap directly to their inner payload type `T`.
const TRANSPORT_WRAPPERS: &[&str] = &[
    "ResponseEntity",
    "HttpEntity",
    "Mono",
    "CompletableFuture",
    "DeferredResult",
    "Callable",
    "WebAsyncTask",
    "Optional",
];

/// Result envelopes: bare `<Name>` or `<Name><T>`.
pub const ENVELOPES: &[&str] = &[
    "R",
    "Result",
    "AjaxResult",
    "CommonResult",
    "BaseResponse",
    "ApiResponse",
    "ApiResult",
    "WebResult",
    "JsonResult",
    "RestResponse",
    "RestResult",
    "HttpResult",
    "ResponseResult",
    "RespResult",
    "ResultData",
    "TableDataInfo",
];

/// `t<args>` when `t` is exactly `name<...>`; returns the inner text.
pub fn generic_inner(t: &str, name: &str) -> Option<String> {
    let t = t.trim();
    if !t.ends_with('>') {
        return None;
    }
    let open = t.find('<')?;
    if simple_type_name(&t[..open]) != name {
        return None;
    }
    let mut depth = 0i32;
    for (off, c) in t[open..].char_indices() {
        match c {
            '<' => depth += 1,
            '>' => {
                depth -= 1;
                if depth == 0 {
                    // the outermost generic must close at the very end
                    return if open + off + c.len_utf8() == t.len() {
                        Some(t[open + 1..t.len() - 1].trim().to_string())
                    } else {
                        None
                    };
                }
            }
            _ => {}
        }
    }
    None
}

fn is_void(t: &str) -> bool {
    matches!(simple_type_name(t).as_str(), "" | "void" | "Void")
}

/// Splits a return type into (envelope, payload).
/// `ResponseEntity<R<IPage<UserVo>>>` -> (Some("R"), Some("IPage<UserVo>"))
/// `Mono<Result<UserVo>>` -> (Some("Result"), Some("UserVo"))
/// `Flux<UserVo>` -> (None, Some("List<UserVo>"))
/// `List<UserVo>` -> (None, Some("List<UserVo>"))
/// `R` -> (Some("R"), None); `void` -> (None, None)
pub fn response_shape(return_type: &str) -> (Option<String>, Option<String>) {
    let mut t = return_type.trim().to_string();
    loop {
        let mut stripped = false;
        if let Some(inner) = generic_inner(&t, "Flux") {
            t = format!("List<{inner}>");
            stripped = true;
        }
        if !stripped {
            for w in TRANSPORT_WRAPPERS {
                if let Some(inner) = generic_inner(&t, w) {
                    t = inner;
                    stripped = true;
                    break;
                }
            }
        }
        if !stripped {
            break;
        }
    }
    for w in ENVELOPES {
        if let Some(inner) = generic_inner(&t, w) {
            let payload = if is_void(&inner) { None } else { Some(inner) };
            return (Some((*w).to_string()), payload);
        }
    }
    let b = simple_type_name(&t);
    if ENVELOPES.contains(&b.as_str()) {
        return (Some(b), None);
    }
    if is_void(&t) {
        return (None, None);
    }
    (None, Some(t))
}

/// Conventional shape of a result envelope when its source is not available.
pub fn envelope_shape(name: &str) -> Option<Schema> {
    if !ENVELOPES.contains(&name) {
        return None;
    }
    Some(Schema {
        name: name.to_string(),
        package: String::new(),
        desc: format!("统一响应结构 {}（未找到类源码，按约定推断）", name),
        fields: vec![
            FieldDoc { name: "code".into(), java_type: "int".into(), desc: "状态码（0 表示成功）".into(), required: true, example: Some("0".into()) },
            FieldDoc { name: "msg".into(), java_type: "String".into(), desc: "提示信息".into(), required: false, example: Some("ok".into()) },
            FieldDoc { name: "data".into(), java_type: "Object".into(), desc: "业务数据".into(), required: false, example: None },
        ],
        enum_values: Vec::new(),
        payload_field: Some("data".into()),
    })
}

/// Expands object-bound parameters (`@ParameterObject`, `@ModelAttribute`,
/// unannotated DTO args, Spring Data `Pageable`) into individual query parameters
/// using full package/import disambiguation and superclass inheritance.
pub fn expand_object_params_with_resolver(endpoints: &mut [Endpoint], resolver: &DtoResolver) {
    for ep in endpoints.iter_mut() {
        let objects: Vec<Param> = ep
            .params
            .iter()
            .filter(|p| p.location == "object")
            .cloned()
            .collect();
        if objects.is_empty() {
            continue;
        }
        ep.params.retain(|p| p.location != "object");
        for p in objects {
            let base = simple_type_name(&p.java_type);
            if base == "Pageable" {
                for (pname, pty, pdesc) in [
                    ("page", "Integer", "页码（从 0 开始）"),
                    ("size", "Integer", "每页条数"),
                    ("sort", "String[]", "排序条件，如 id,desc"),
                ] {
                    if !ep.params.iter().any(|q| q.name == pname) {
                        ep.params.push(Param {
                            name: pname.into(),
                            location: "query".into(),
                            java_type: pty.into(),
                            required: false,
                            default: None,
                            example: None,
                            desc: pdesc.into(),
                        });
                    }
                }
                continue;
            }
            if is_framework_type(&p.java_type) {
                continue;
            }
            if is_collection_type(&p.java_type) {
                if matches!(base.as_str(), "Map" | "HashMap" | "LinkedHashMap") {
                    ep.params.push(Param {
                        name: p.name.clone(),
                        location: "query".into(),
                        java_type: "object".into(),
                        required: p.required,
                        default: p.default.clone(),
                        example: p.example.clone(),
                        desc: p.desc.clone(),
                    });
                }
                continue;
            }
            match resolver.resolve_class(&p.java_type, &ep.package, &ep.imports) {
                Some(cls) if cls.kind == "enum" => {
                    // Enum query param stays a single query parameter (not expanded into fields).
                    ep.params.push(Param {
                        name: p.name.clone(),
                        location: "query".into(),
                        java_type: p.java_type.clone(),
                        required: p.required,
                        default: p.default.clone(),
                        example: p.example.clone(),
                        desc: p.desc.clone(),
                    });
                }
                Some(cls) => {
                    let subst = resolver.build_subst_for(cls, &p.java_type);
                    let sc = resolver.schema_with_inheritance(cls, &subst);
                    for f in sc.fields {
                        if ep.params.iter().any(|q| q.name == f.name) {
                            continue; // an explicit @RequestParam already covers it
                        }
                        ep.params.push(Param {
                            name: f.name,
                            location: "query".into(),
                            java_type: if f.java_type.is_empty() { "String".into() } else { f.java_type },
                            required: f.required,
                            default: None,
                            example: f.example,
                            desc: f.desc,
                        });
                    }
                }
                None => {
                    let note = format!("（未找到类型 {} 的源码，按对象参数展示）", base);
                    let desc = if p.desc.is_empty() { note } else { format!("{}{}", p.desc, note) };
                    ep.params.push(Param {
                        name: p.name.clone(),
                        location: "query".into(),
                        java_type: "object".into(),
                        required: p.required,
                        default: p.default.clone(),
                        example: p.example.clone(),
                        desc,
                    });
                }
            }
        }
    }
}

/// Convenience wrapper for expanding object params from a simple-name class map.
#[allow(dead_code)]
pub fn expand_object_params(
    endpoints: &mut [Endpoint],
    lookup: &std::collections::BTreeMap<String, JavaClass>,
) {
    let mut resolver = DtoResolver::new();
    for cls in lookup.values() {
        resolver.add_class(cls.clone());
    }
    expand_object_params_with_resolver(endpoints, &resolver);
}

/// Substitutes generic type variables in a Java type expression (e.g. `List<T>` with `T -> UserDto`).
pub fn subst_type(ty: &str, subst: &BTreeMap<String, String>) -> String {
    let t = ty.trim();
    if t.is_empty() {
        return String::new();
    }
    if t == "?" {
        return "Object".to_string();
    }
    if let Some(rest) = t.strip_prefix("? extends ").or_else(|| t.strip_prefix("? super ")) {
        return subst_type(rest, subst);
    }
    if let Some(base) = t.strip_suffix("[]") {
        return format!("{}[]", subst_type(base, subst));
    }
    if let Some(open) = t.find('<') {
        if t.ends_with('>') {
            let base = t[..open].trim();
            let inner = &t[open + 1..t.len() - 1];
            let args: Vec<String> = split_type_args(inner)
                .into_iter()
                .map(|a| subst_type(&a, subst))
                .collect();
            let mapped_base = subst.get(base).map(String::as_str).unwrap_or(base);
            return format!("{}<{}>", mapped_base, args.join(", "));
        }
    }
    subst.get(t).cloned().unwrap_or_else(|| t.to_string())
}

/// Splits top-level generic arguments inside `<...>`.
pub fn split_type_args(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut cur = String::new();
    for c in s.chars() {
        match c {
            '<' => { depth += 1; cur.push(c); }
            '>' => { depth -= 1; cur.push(c); }
            ',' if depth == 0 => {
                let t = cur.trim();
                if !t.is_empty() {
                    out.push(t.to_string());
                }
                cur.clear();
            }
            _ => cur.push(c),
        }
    }
    let t = cur.trim();
    if !t.is_empty() {
        out.push(t.to_string());
    }
    out
}

/// Builds a Schema from a parsed DTO / enum class (own fields only; see `DtoResolver::schema_with_inheritance`
/// for superclass merging), optionally substituting generic type parameters.
pub fn schema_for_class_with_subst(cls: &JavaClass, subst: &BTreeMap<String, String>) -> Schema {
    let desc = cls
        .javadoc
        .as_ref()
        .map(|j| j.desc.lines().next().unwrap_or("").trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            cls.anns.iter().find_map(|a| {
                if a.name == "Schema" {
                    crate::java::ann_string(a, "description")
                        .or_else(|| crate::java::ann_string(a, "title"))
                } else if a.name == "ApiModel" {
                    crate::java::ann_string(a, "description")
                        .or_else(|| crate::java::ann_string(a, "value"))
                        .or_else(|| crate::java::ann_positional_string(a))
                } else {
                    None
                }
            })
        })
        .unwrap_or_default();

    let mut s = Schema {
        name: cls.name.clone(),
        package: cls.package.clone(),
        desc,
        fields: Vec::new(),
        enum_values: cls.enum_values.clone(),
        payload_field: None,
    };

    if cls.kind == "enum" {
        return s;
    }

    let first_tp = cls.type_params.first().map(String::as_str);

    for f in &cls.fields {
        // constants such as `serialVersionUID` are not part of the payload
        if f.is_static || f.name == "serialVersionUID" {
            continue;
        }
        // Skip ignored / hidden fields (`@JsonIgnore`, `@Schema(hidden = true)`, `@ApiModelProperty(hidden = true)`).
        let hidden = f.anns.iter().any(|a| match a.name.as_str() {
            "JsonIgnore" | "Hidden" => true,
            "Schema" | "ApiModelProperty" => crate::java::ann_bool(a, "hidden") == Some(true),
            _ => false,
        });
        if hidden {
            continue;
        }
        let mut desc = f
            .javadoc
            .as_ref()
            .map(|j| j.desc.trim().to_string())
            .unwrap_or_default();
        if desc.is_empty() {
            for a in &f.anns {
                match a.name.as_str() {
                    "Schema" => {
                        if let Some(v) = crate::java::ann_string(a, "description")
                            .or_else(|| crate::java::ann_string(a, "title"))
                            .or_else(|| crate::java::ann_string(a, "value"))
                            .or_else(|| crate::java::ann_positional_string(a))
                        {
                            desc = v;
                            break;
                        }
                    }
                    "ApiModelProperty" => {
                        if let Some(v) = crate::java::ann_string(a, "value")
                            .or_else(|| crate::java::ann_string(a, "notes"))
                            .or_else(|| crate::java::ann_positional_string(a))
                        {
                            desc = v;
                            break;
                        }
                    }
                    "ExcelProperty" => {
                        if let Some(v) = ann_path(a) {
                            if desc.is_empty() {
                                desc = v;
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        let resolved_type = if subst.is_empty() {
            f.java_type.clone()
        } else {
            subst_type(&f.java_type, subst)
        };
        let primitive = matches!(
            simple_type_name(&resolved_type).as_str(),
            "int" | "long" | "short" | "double" | "float" | "boolean" | "byte" | "char"
        );
        let required = primitive
            || f.anns.iter().any(|a| {
                matches!(a.name.as_str(), "NotNull" | "NotEmpty" | "NotBlank")
                    || (a.name == "ApiModelProperty"
                        && crate::java::ann_bool(a, "required") == Some(true))
                    || (a.name == "Schema"
                        && (crate::java::ann_bool(a, "required") == Some(true)
                            || crate::java::ann_attr_raw(a, "requiredMode")
                                .map(|r| r.rsplit('.').next() == Some("REQUIRED"))
                                .unwrap_or(false)))
            });
        // @JsonProperty rename (only from `value = "..."` or bare `@JsonProperty("...")`)
        let mut name = f.name.clone();
        for a in &f.anns {
            if a.name == "JsonProperty" {
                if let Some(v) = crate::java::ann_string(a, "value")
                    .or_else(|| crate::java::ann_positional_string(a))
                {
                    name = v;
                }
            }
        }
        if s.payload_field.is_none() {
            if let Some(tp) = first_tp {
                if f.java_type.trim() == tp {
                    s.payload_field = Some(name.clone());
                }
            }
        }
        let mut example: Option<String> = None;
        for a in &f.anns {
            if a.name == "Schema" || a.name == "ApiModelProperty" {
                if let Some(ex) = crate::java::ann_string(a, "example") {
                    example = Some(ex);
                    break;
                }
            }
        }
        s.fields.push(FieldDoc { name, java_type: resolved_type, desc, required, example });
    }
    if s.payload_field.is_none() && s.fields.iter().any(|f| f.name == "data") {
        s.payload_field = Some("data".into());
    }
    s
}

/// Builds a Schema from a parsed DTO class (fields + Javadoc + validation annotations).
#[allow(dead_code)]
pub fn schema_for_class(cls: &JavaClass) -> Schema {
    schema_for_class_with_subst(cls, &BTreeMap::new())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::JavaFile;

    #[test]
    fn parses_controller_endpoints() {
        let src = r#"
        /** 用户管理 */
        @RestController
        @RequestMapping("/api/user")
        public class UserController {
            /** 分页查询用户 */
            @GetMapping("/list")
            public Result<List<UserVo>> list(UserQuery q) { return null; }

            /**
             * 创建用户
             * 创建一个新用户并返回ID
             * @param dto 用户信息
             * @return 用户ID
             */
            @PostMapping("/create")
            public Result<Long> create(@RequestBody UserDto dto) { return null; }

            @GetMapping("/detail/{id}")
            public Result<UserVo> detail(@PathVariable("id") Long id) { return null; }
        }
        "#;
        let f = JavaFile::parse(src);
        let cls = &f.classes[0];
        assert_eq!(cls.name, "UserController");
        let eps: Vec<Endpoint> = cls.methods.iter().filter_map(|m| parse_endpoint(cls, m)).collect();
        assert_eq!(eps.len(), 3);
        assert_eq!(eps[0].method, "GET");
        assert_eq!(eps[0].path, "/api/user/list");
        assert_eq!(eps[0].summary, "分页查询用户");
        assert_eq!(eps[1].method, "POST");
        assert_eq!(eps[1].request_body.as_deref(), Some("UserDto"));
        assert_eq!(eps[1].request_desc, "用户信息");
        assert_eq!(eps[1].return_desc, "用户ID");
        assert_eq!(eps[2].path, "/api/user/detail/{id}");
        assert_eq!(eps[2].params[0].location, "path");
    }

    #[test]
    fn dto_schema_has_comments() {
        let src = r#"
        /** 用户传输对象 */
        @Data
        public class UserDto {
            /** 用户名 */
            @NotNull
            private String username;
            /** 年龄 */
            private Integer age;
            /** 手机号 */
            private String mobile;
        }
        "#;
        let f = JavaFile::parse(src);
        let s = schema_for_class(&f.classes[0]);
        assert_eq!(s.desc, "用户传输对象");
        assert_eq!(s.fields[0].desc, "用户名");
        assert!(s.fields[0].required);
        assert_eq!(s.fields[1].java_type, "Integer");
    }

    #[test]
    fn response_unwraps_generics() {
        assert_eq!(
            response_shape("ResponseEntity<List<UserVo>>"),
            (None, Some("List<UserVo>".to_string()))
        );
        assert_eq!(
            response_shape("R<IPage<UserVo>>"),
            (Some("R".to_string()), Some("IPage<UserVo>".to_string()))
        );
        assert_eq!(response_shape("R<Boolean>"), (Some("R".to_string()), Some("Boolean".to_string())));
        assert_eq!(response_shape("R"), (Some("R".to_string()), None));
        assert_eq!(response_shape("void"), (None, None));
        assert_eq!(response_shape("UserVo"), (None, Some("UserVo".to_string())));
    }

    #[test]
    fn class_name_ignores_generic_superclass() {
        let src = r#"
        @Data
        public class SysAreaEntity extends Model<SysAreaEntity> {
            /** 名称 */
            private String name;
        }
        "#;
        let f = JavaFile::parse(src);
        assert_eq!(f.classes[0].name, "SysAreaEntity");
        assert_eq!(f.classes[0].fields[0].name, "name");
    }

    #[test]
    fn array_and_varargs_params_are_query() {
        let src = r#"
        @RestController
        public class C {
            @PostMapping("/export")
            public void export(String[] ids, Long... more) {}
        }
        "#;
        let f = JavaFile::parse(src);
        let cls = &f.classes[0];
        let ep = parse_endpoint(cls, &cls.methods[0]).unwrap();
        assert_eq!(ep.params[0].location, "query");
        assert_eq!(ep.params[0].java_type, "String[]");
        assert_eq!(ep.params[1].java_type, "Long[]");
    }

    #[test]
    fn object_params_expand_to_dto_fields() {
        let src = r#"
        @RestController
        public class C {
            @GetMapping("/page")
            public R page(@ParameterObject SysAreaEntity sysArea, HttpServletResponse resp) {}
        }
        /** 行政区划表 */
        @Data
        public class SysAreaEntity {
            /** 名称 */
            @NotBlank
            private String name;
            /** 层级 */
            private Integer level;
        }
        "#;
        let f = JavaFile::parse(src);
        let mut eps: Vec<Endpoint> = vec![parse_endpoint(&f.classes[0], &f.classes[0].methods[0]).unwrap()];
        let mut lookup = std::collections::BTreeMap::new();
        for c in &f.classes {
            lookup.insert(c.name.clone(), c.clone());
        }
        expand_object_params(&mut eps, &lookup);
        let names: Vec<&str> = eps[0].params.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, vec!["name", "level"]);
        assert_eq!(eps[0].params[0].desc, "名称");
        assert!(eps[0].params[0].required);
    }

    #[test]
    fn request_mapping_enum_method_in_both_orders() {
        let src = r#"
        @RestController
        public class C {
            @RequestMapping(value = "/users", method = RequestMethod.POST)
            public String create() { return "ok"; }

            @RequestMapping(method = RequestMethod.POST, value = "/users")
            public String createAgain() { return "ok"; }

            @RequestMapping(value = "/multi", method = {RequestMethod.GET, RequestMethod.POST})
            public String multi() { return "ok"; }
        }
        "#;
        let f = JavaFile::parse(src);
        let cls = &f.classes[0];
        let eps: Vec<Endpoint> = cls.methods.iter().flat_map(|m| parse_endpoints(cls, m)).collect();
        assert_eq!(eps.len(), 4);
        assert_eq!((eps[0].method.as_str(), eps[0].path.as_str()), ("POST", "/users"));
        assert_eq!((eps[1].method.as_str(), eps[1].path.as_str()), ("POST", "/users"));
        assert_eq!((eps[2].method.as_str(), eps[2].path.as_str()), ("GET", "/multi"));
        assert_eq!((eps[3].method.as_str(), eps[3].path.as_str()), ("POST", "/multi"));
    }

    #[test]
    fn explicit_param_names_are_honored() {
        let src = r#"
        @RestController
        public class C {
            @GetMapping("/users/{id}")
            public String detail(
                @PathVariable("id") Long userId,
                @RequestParam(name = "q") String keyword,
                @RequestHeader("X-Trace-Id") String traceId,
                @RequestParam(value = "page", defaultValue = "1") int pageNo) { return "ok"; }
        }
        "#;
        let f = JavaFile::parse(src);
        let cls = &f.classes[0];
        let ep = parse_endpoint(cls, &cls.methods[0]).unwrap();
        let got: Vec<(&str, &str, &str)> = ep
            .params
            .iter()
            .map(|p| (p.name.as_str(), p.location.as_str(), p.java_type.as_str()))
            .collect();
        assert_eq!(
            got,
            vec![
                ("id", "path", "Long"),
                ("q", "query", "String"),
                ("X-Trace-Id", "header", "String"),
                ("page", "query", "int"),
            ]
        );
        assert_eq!(ep.params[3].default.as_deref(), Some("1"));
    }

    #[test]
    fn nested_and_sibling_classes_do_not_inherit_outer_annotations() {
        let src = r#"
        package com.example;

        /** 外层控制器 */
        @RestController
        @RequestMapping("/api/outer")
        public class OuterController {
            @GetMapping("/ping")
            public InnerDto ping() { return null; }

            /** 内部 DTO */
            @Schema(description = "内部响应对象")
            public static class InnerDto {
                /** 名称 */
                private String name;
            }
        }

        /** 同文件兄弟类 */
        class SiblingDto {
            private Integer code;
        }
        "#;
        let f = JavaFile::parse(src);
        let outer = f.classes.iter().find(|c| c.name == "OuterController").expect("outer");
        let inner = f.classes.iter().find(|c| c.name == "InnerDto").expect("inner");
        let sibling = f.classes.iter().find(|c| c.name == "SiblingDto").expect("sibling");
        assert!(is_controller(outer));
        assert!(!is_controller(inner), "nested DTO must not inherit @RestController");
        assert!(!is_controller(sibling), "sibling class must not inherit @RestController");
        assert_eq!(inner.fields.len(), 1);
        assert_eq!(inner.fields[0].name, "name");
        assert_eq!(
            inner.javadoc.as_ref().map(|j| j.desc.as_str()),
            Some("内部 DTO")
        );
        assert_eq!(sibling.fields.len(), 1);
        assert_eq!(sibling.fields[0].name, "code");
    }

    #[test]
    fn javadoc_survives_complex_annotations_and_preserves_multiline_desc() {
        let src = r#"
        package com.example;
        import org.springframework.http.MediaType;

        /** 用户管理接口 */
        @Tag(name = "用户", description = "用户模块")
        @RestController
        @RequestMapping(value = {"/api/users/"}, produces = MediaType.APPLICATION_JSON_VALUE)
        public class UserController {
            /**
             * 导出用户
             * 按条件批量导出
             * @param ids 用户ID列表
             */
            @RequestMapping(value = "/export/", method = RequestMethod.POST)
            public String[] export(@RequestParam String[] ids) {
                return null;
            }
        }

        public class ExportDto {
            /**
             * 数量
             * 默认 -1 表示不限
             */
            @ExcelProperty({"导出数量"})
            @jakarta.validation.constraints.NotNull
            private int count = -1;
        }
        "#;
        let f = JavaFile::parse(src);
        let ctrl = f.classes.iter().find(|c| c.name == "UserController").expect("ctrl");
        let ep = parse_endpoint(ctrl, &ctrl.methods[0]).expect("endpoint");
        assert_eq!(ep.controller_desc, "用户管理接口");
        assert_eq!(ep.path, "/api/users/export");
        assert_eq!(ep.summary, "导出用户");
        assert_eq!(ep.description, "按条件批量导出");
        assert_eq!(ep.params[0].desc, "用户ID列表");

        let dto = f.classes.iter().find(|c| c.name == "ExportDto").expect("dto");
        let sc = schema_for_class(dto);
        assert_eq!(sc.fields.len(), 1);
        assert_eq!(sc.fields[0].name, "count");
        assert_eq!(sc.fields[0].desc, "数量\n默认 -1 表示不限");
        assert!(sc.fields[0].required);
    }

    #[test]
    fn springdoc_annotations_produces_and_bare_request_mapping() {
        let src = r#"
        @Tag(name = "订单管理")
        @RestController
        @RequestMapping("/api/orders")
        public class OrderController {
            @Operation(tags = "order", summary = "查询订单", description = "根据条件查询")
            @GetMapping(produces = "application/json")
            public OrderDto list() { return null; }

            @RequestMapping("/ping")
            public String ping() { return "pong"; }
        }

        public class OrderDto {
            @Schema(name = "orderNo", example = "NO-1", description = "订单编号", requiredMode = Schema.RequiredMode.REQUIRED)
            private String orderNo;

            @ApiModelProperty(value = "备注", required = true)
            @JsonProperty(access = JsonProperty.Access.READ_ONLY)
            private String remark;

            @JsonProperty("mobile_no")
            private String mobile;
        }
        "#;
        let f = JavaFile::parse(src);
        let ctrl = f.classes.iter().find(|c| c.name == "OrderController").expect("ctrl");
        let eps: Vec<Endpoint> = ctrl.methods.iter().flat_map(|m| parse_endpoints(ctrl, m)).collect();
        assert_eq!(eps.len(), 2);
        assert_eq!(eps[0].controller_desc, "订单管理");
        assert_eq!(eps[0].path, "/api/orders");
        assert_eq!(eps[0].summary, "查询订单");
        assert_eq!(eps[0].description, "根据条件查询");
        assert_eq!(eps[1].method, "GET");
        assert_eq!(eps[1].path, "/api/orders/ping");

        let dto = f.classes.iter().find(|c| c.name == "OrderDto").expect("dto");
        let sc = schema_for_class(dto);
        assert_eq!(sc.fields[0].desc, "订单编号");
        assert!(sc.fields[0].required);
        assert_eq!(sc.fields[1].name, "remark");
        assert_eq!(sc.fields[1].desc, "备注");
        assert!(sc.fields[1].required);
        assert_eq!(sc.fields[2].name, "mobile_no");
    }

    #[test]
    fn param_quoted_commas_parens_at_headers_and_optional_body() {
        let src = r#"
        @RestController
        @RequestMapping("/api/test")
        public class TestController {
            @PostMapping("/submit")
            public void submit(
                @RequestParam(defaultValue = "a,b") String tags,
                @RequestParam(defaultValue = "user@example.com") String email,
                @RequestParam(defaultValue = "x)y") String expr,
                @org.springframework.web.bind.annotation.RequestHeader(name = "X-Tenant", required = false, defaultValue = "t1") String tenant,
                @RequestBody(required = false) PayloadDto body
            ) {}
        }
        "#;
        let f = JavaFile::parse(src);
        let ctrl = &f.classes[0];
        let ep = parse_endpoint(ctrl, &ctrl.methods[0]).expect("endpoint");
        assert_eq!(ep.params.len(), 4);
        assert_eq!((ep.params[0].name.as_str(), ep.params[0].default.as_deref()), ("tags", Some("a,b")));
        assert_eq!((ep.params[1].name.as_str(), ep.params[1].default.as_deref()), ("email", Some("user@example.com")));
        assert_eq!((ep.params[2].name.as_str(), ep.params[2].default.as_deref()), ("expr", Some("x)y")));
        assert_eq!(ep.params[3].name, "X-Tenant");
        assert_eq!(ep.params[3].location, "header");
        assert!(!ep.params[3].required);
        assert_eq!(ep.params[3].default.as_deref(), Some("t1"));
        assert_eq!(ep.request_body.as_deref(), Some("PayloadDto"));
        assert!(!ep.request_body_required);
    }
}
