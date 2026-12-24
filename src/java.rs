// Minimal Java source scanner: comment/string-aware, char-offset based.
//
// All internal offsets are *char* positions (not bytes) so Chinese comments
// never shift anything. Two views of one file:
//   code : comments blanked to spaces, strings intact  (extract string literals)
//   scan : comments AND string/char literal contents blanked (structural parsing)

#[derive(Debug, Clone)]
pub struct Comment {
    pub start: usize, // char offset of '/'
    pub end: usize,   // char offset just past the comment
    pub text: String, // raw text from the original source
    pub javadoc: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Javadoc {
    pub desc: String,
    /// @param name -> description
    pub params: Vec<(String, String)>,
    pub ret: String,
}

#[derive(Debug, Clone)]
pub struct Ann {
    pub name: String,
    /// Argument text between the parens (strings intact, comments gone). Empty when none.
    pub args: String,
}

#[derive(Debug, Clone)]
pub struct FieldRaw {
    pub name: String,
    pub java_type: String,
    pub anns: Vec<Ann>,
    pub javadoc: Option<Javadoc>,
    /// `static` fields are constants (e.g. serialVersionUID) and never part of a DTO payload.
    pub is_static: bool,
}

#[derive(Debug, Clone)]
pub struct MethodRaw {
    pub name: String,
    pub return_type: String,
    /// Full parameter list text (strings intact, comments gone).
    pub params_text: String,
    pub anns: Vec<Ann>,
    pub javadoc: Option<Javadoc>,
    /// 0-based inclusive line range covering Javadoc, annotations, signature and body.
    #[allow(dead_code)]
    pub start_line: u32,
    #[allow(dead_code)]
    pub end_line: u32,
}

#[derive(Debug, Clone)]
pub struct JavaClass {
    pub name: String,
    pub package: String,
    pub imports: Vec<String>,
    /// "class" | "interface" | "enum" | "record"
    pub kind: String,
    /// Generic type parameter names, e.g. `["T"]` for `class PageResult<T>`.
    pub type_params: Vec<String>,
    /// Superclass type expression, e.g. `Some("BaseEntity<Long>")`.
    pub superclass: Option<String>,
    /// Implemented (or extended, for interfaces) interface type expressions.
    pub interfaces: Vec<String>,
    /// For `enum`: `(CONSTANT_NAME, description)` pairs.
    pub enum_values: Vec<(String, String)>,
    pub anns: Vec<Ann>,
    pub javadoc: Option<Javadoc>,
    pub fields: Vec<FieldRaw>,
    pub methods: Vec<MethodRaw>,
    #[allow(dead_code)]
    pub start_line: u32,
    #[allow(dead_code)]
    pub end_line: u32,
}

#[derive(Debug, Clone, Default)]
pub struct JavaFile {
    pub package: String,
    pub imports: Vec<String>,
    pub code: Vec<char>,         // comments blanked
    pub scan: Vec<char>,         // comments + string contents blanked
    /// Char offset -> 0-based line number.
    pub line_of: Vec<u32>,
    pub comments: Vec<Comment>,
    pub classes: Vec<JavaClass>, // top-level and nested classes
}

impl JavaFile {
    pub fn parse(src: &str) -> JavaFile {
        let chars: Vec<char> = src.chars().collect();
        let mut f = JavaFile::default();

        // char idx -> byte offset & 0-based line number
        let mut byte_of: Vec<usize> = Vec::with_capacity(chars.len() + 1);
        let mut line_of: Vec<u32> = Vec::with_capacity(chars.len() + 1);
        {
            let mut b = 0usize;
            let mut line = 0u32;
            for c in &chars {
                byte_of.push(b);
                line_of.push(line);
                b += c.len_utf8();
                if *c == '\n' {
                    line += 1;
                }
            }
            byte_of.push(b);
            line_of.push(line);
        }
        f.line_of = line_of;

        // ---- pass 1: comment/string scan, build `code` ----
        let mut code: Vec<char> = Vec::with_capacity(chars.len());
        let n = chars.len();
        let mut i = 0usize;
        let mut state = 0u8; // 0 normal, 3 string, 4 char, 5 text block
        while i < n {
            let c = chars[i];
            match state {
                0 => {
                    if c == '/' && i + 1 < n && chars[i + 1] == '/' {
                        let start = i;
                        while i < n && chars[i] != '\n' {
                            code.push(' ');
                            i += 1;
                        }
                        f.comments.push(Comment { start, end: i, text: self_slice(&chars, &byte_of, start, i), javadoc: false });
                    } else if c == '/' && i + 1 < n && chars[i + 1] == '*' {
                        let start = i;
                        let jd = i + 2 < n && chars[i + 2] == '*';
                        code.push(' ');
                        code.push(' ');
                        i += 2;
                        while i < n {
                            if chars[i] == '*' && i + 1 < n && chars[i + 1] == '/' {
                                code.push(' ');
                                code.push(' ');
                                i += 2;
                                break;
                            }
                            code.push(if chars[i] == '\n' { '\n' } else { ' ' });
                            i += 1;
                        }
                        f.comments.push(Comment { start, end: i, text: self_slice(&chars, &byte_of, start, i), javadoc: jd });
                    } else if c == '"' && i + 2 < n && chars[i + 1] == '"' && chars[i + 2] == '"' {
                        code.push('"'); code.push('"'); code.push('"');
                        i += 3;
                        state = 5;
                    } else if c == '"' {
                        code.push('"');
                        i += 1;
                        state = 3;
                    } else if c == '\'' {
                        code.push('\'');
                        i += 1;
                        state = 4;
                    } else {
                        code.push(c);
                        i += 1;
                    }
                }
                3 => {
                    if c == '\\' && i + 1 < n {
                        code.push(c); code.push(chars[i + 1]); i += 2;
                    } else if c == '"' {
                        code.push('"'); i += 1; state = 0;
                    } else {
                        code.push(c); i += 1;
                    }
                }
                4 => {
                    if c == '\\' && i + 1 < n {
                        code.push(c); code.push(chars[i + 1]); i += 2;
                    } else if c == '\'' {
                        code.push('\''); i += 1; state = 0;
                    } else {
                        code.push(c); i += 1;
                    }
                }
                _ => {
                    // text block
                    if c == '"' && i + 2 < n && chars[i + 1] == '"' && chars[i + 2] == '"' {
                        code.push('"'); code.push('"'); code.push('"');
                        i += 3; state = 0;
                    } else if c == '\\' && i + 1 < n {
                        code.push(c); code.push(chars[i + 1]); i += 2;
                    } else {
                        code.push(c); i += 1;
                    }
                }
            }
        }

        // ---- pass 2: blank string/char contents for `scan` ----
        let mut scan: Vec<char> = Vec::with_capacity(code.len());
        {
            let mut i = 0usize;
            let mut state = 0u8;
            while i < code.len() {
                let c = code[i];
                match state {
                    0 => {
                        if c == '"' && i + 2 < code.len() && code[i + 1] == '"' && code[i + 2] == '"' {
                            scan.push('"'); scan.push('"'); scan.push('"');
                            i += 3; state = 5;
                        } else if c == '"' {
                            scan.push('"'); i += 1; state = 3;
                        } else if c == '\'' {
                            scan.push('\''); i += 1; state = 4;
                        } else {
                            scan.push(c); i += 1;
                        }
                    }
                    3 | 4 => {
                        if c == '\\' && i + 1 < code.len() {
                            scan.push(' '); scan.push(' '); i += 2;
                        } else if c == '"' || c == '\'' {
                            scan.push(c); i += 1; state = 0;
                        } else {
                            scan.push(' '); i += 1;
                        }
                    }
                    _ => {
                        if c == '"' && i + 2 < code.len() && code[i + 1] == '"' && code[i + 2] == '"' {
                            scan.push('"'); scan.push('"'); scan.push('"');
                            i += 3; state = 0;
                        } else if c == '\\' && i + 1 < code.len() {
                            scan.push(' '); scan.push(' '); i += 2;
                        } else {
                            scan.push(' '); i += 1;
                        }
                    }
                }
            }
        }

        f.code = code;
        f.scan = scan;
        f.parse_header();
        f.parse_classes();
        f
    }

    /// Parses top-level `package ...;` and `import ...;` declarations.
    fn parse_header(&mut self) {
        let s = &self.scan;
        let n = s.len();
        let mut i = 0usize;
        let mut paren = 0i32;
        while i < n {
            match s[i] {
                '(' => { paren += 1; i += 1; continue; }
                ')' => { paren = (paren - 1).max(0); i += 1; continue; }
                '{' if paren == 0 => break,
                _ => {}
            }
            if paren == 0 && (i == 0 || s[i - 1].is_whitespace() || s[i - 1] == ';') {
                if starts_word(s, i, "package") {
                    if let Some(semi) = find_char(s, i + 7, ';') {
                        let pkg: String = s[i + 7..semi]
                            .iter()
                            .filter(|c| !c.is_whitespace())
                            .collect();
                        if !pkg.is_empty() {
                            self.package = pkg;
                        }
                        i = semi + 1;
                        continue;
                    }
                } else if starts_word(s, i, "import") {
                    if let Some(semi) = find_char(s, i + 6, ';') {
                        let raw: String = s[i + 6..semi].iter().collect();
                        let trimmed = raw.trim();
                        if !trimmed.starts_with("static ") && !trimmed.starts_with("static\t") {
                            let imp: String = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
                            if !imp.is_empty() {
                                self.imports.push(imp);
                            }
                        }
                        i = semi + 1;
                        continue;
                    }
                }
            }
            i += 1;
        }
    }

    fn parse_classes(&mut self) {
        let s = self.scan.clone();
        let n = s.len();
        let mut i = 0usize;
        let mut decl_start = 0usize;
        let mut paren = 0i32;
        while i < n {
            match s[i] {
                '(' => {
                    paren += 1;
                    i += 1;
                    continue;
                }
                ')' => {
                    paren = (paren - 1).max(0);
                    i += 1;
                    continue;
                }
                ';' if paren == 0 => {
                    i += 1;
                    decl_start = i;
                    continue;
                }
                _ => {}
            }
            if paren == 0
                && (starts_word(&s, i, "class")
                    || starts_word(&s, i, "interface")
                    || starts_word(&s, i, "enum")
                    || starts_word(&s, i, "record"))
            {
                // must follow whitespace / block boundary — excludes `Foo.class`
                let ok_left = i == 0
                    || s[i - 1].is_whitespace()
                    || matches!(s[i - 1], '{' | '}' | ';' | ')' | ',');
                if ok_left {
                    if let Some(end) = self.parse_one_class(decl_start, i, &s) {
                        i = end;
                        decl_start = end;
                        continue;
                    }
                }
            }
            i += 1;
        }
    }

    /// Parses the class whose `class`/`interface`/`enum`/`record` keyword starts at `kw`,
    /// with its annotations/Javadoc contained in `[header_start, kw)`.
    /// `s` is the current scan view. Returns the char offset just past the class body.
    fn parse_one_class(&mut self, header_start: usize, kw: usize, s: &[char]) -> Option<usize> {
        let code = self.code.clone();
        let n = s.len();
        let kind = {
            if starts_word(s, kw, "interface") { "interface" }
            else if starts_word(s, kw, "enum") { "enum" }
            else if starts_word(s, kw, "record") { "record" }
            else { "class" }
        };

        // find first '{' outside parens (records have a header param list)
        let mut i = kw;
        let mut paren = 0i32;
        while i < n {
            match s[i] {
                '(' => paren += 1,
                ')' => paren -= 1,
                '{' if paren == 0 => break,
                ';' if paren == 0 => return Some(i), // e.g. `class A;` weirdness
                _ => {}
            }
            i += 1;
        }
        if i >= n {
            return Some(i);
        }
        let body_open = i;
        let body_close = match_forward(s, body_open, '{', '}')?;

        // Class name = first identifier right after the keyword. Never scan
        // backwards: `class Foo extends Model<Foo>` would yield `Model`.
        let (name, after_name) = {
            let mut k = kw;
            while k < body_open && is_id(s[k]) {
                k += 1; // skip the keyword itself
            }
            while k < body_open && !is_id(s[k]) {
                k += 1; // skip whitespace
            }
            let start = k;
            while k < body_open && is_id(s[k]) {
                k += 1;
            }
            (s[start..k].iter().collect::<String>(), k)
        };
        if name.is_empty() {
            return Some(body_close + 1);
        }

        let anns = collect_annotations_range(s, &code, header_start, kw);
        let javadoc = self.javadoc_in_span(header_start, kw);

        // Parse optional `<T, U>`, optional record `(components)`, and `extends`/`implements`.
        let mut cursor = after_name;
        while cursor < body_open && s[cursor].is_whitespace() {
            cursor += 1;
        }
        let mut type_params = Vec::new();
        if cursor < body_open && s[cursor] == '<' {
            if let Some(close) = match_forward(s, cursor, '<', '>') {
                if close < body_open {
                    let tp_text: String = s[cursor + 1..close].iter().collect();
                    type_params = parse_type_param_names(&tp_text);
                    cursor = close + 1;
                }
            }
        }
        while cursor < body_open && s[cursor].is_whitespace() {
            cursor += 1;
        }
        let mut fields = Vec::new();
        if kind == "record" && cursor < body_open && s[cursor] == '(' {
            if let Some(close) = match_forward(s, cursor, '(', ')') {
                if close < body_open {
                    fields = self.parse_record_components(
                        cursor + 1,
                        close,
                        s,
                        &code,
                        javadoc.as_ref(),
                    );
                    cursor = close + 1;
                }
            }
        }
        let header_tail: String = s[cursor..body_open].iter().collect();
        let (superclass, interfaces) = parse_inheritance(kind, &header_tail);

        let cls_start = self.decl_start_offset(header_start, kw, s);
        let mut cls = JavaClass {
            name,
            package: self.package.clone(),
            imports: self.imports.clone(),
            kind: kind.to_string(),
            type_params,
            superclass,
            interfaces,
            enum_values: Vec::new(),
            anns,
            javadoc,
            fields,
            methods: Vec::new(),
            start_line: self.line_at(cls_start),
            end_line: self.line_at(body_close),
        };

        // Walk the class body. For `enum`, parse leading constants up to `;` or `}` first.
        let mut j = body_open + 1;
        if kind == "enum" {
            j = self.parse_enum_constants(j, body_close, s, &mut cls);
        }
        let mut stmt_start = j;
        let mut depth = 0i32;
        let mut paren = 0i32;
        while j < body_close {
            let c = s[j];
            match c {
                '{' => {
                    if depth == 0 && paren == 0 {
                        let header: String = s[stmt_start..j].iter().collect();
                        let header_no_anns = strip_annotations(&header);
                        let header_t = header_no_anns.trim();
                        let is_type = is_type_header(header_t);
                        let has_paren = header_t.contains('(');
                        // An '=' before the first '(' marks a field initializer or
                        // lambda (`int[] a = {...}`, `Runnable r = () -> {...}`).
                        let init_before_paren = match (header_t.find('='), header_t.find('(')) {
                            (Some(eq), Some(paren)) => eq < paren,
                            (Some(_), None) => true,
                            _ => false,
                        };
                        if is_type && !init_before_paren {
                            // nested type (annotations may precede, including with parens)
                            if let Some(kw_off) = self.find_type_keyword(stmt_start, j) {
                                if let Some(end) = self.parse_one_class(stmt_start, kw_off, s) {
                                    j = end;
                                    stmt_start = j;
                                    continue;
                                }
                            }
                        } else if has_paren && !init_before_paren {
                            // method
                            let close = match_forward(s, j, '{', '}')?;
                            if let Some(mut m) = self.parse_method(stmt_start, j, s, &code) {
                                m.end_line = self.line_at(close);
                                cls.methods.push(m);
                            }
                            j = close + 1;
                            stmt_start = j;
                            continue;
                        } else {
                            // initializer block / array literal / lambda field — skip the block
                            let close = match_forward(s, j, '{', '}')?;
                            j = close + 1;
                            stmt_start = j;
                            continue;
                        }
                    }
                    depth += 1;
                    j += 1;
                }
                '}' => {
                    depth -= 1;
                    j += 1;
                }
                ';' => {
                    if depth == 0 && paren == 0 {
                        if cls.kind == "interface" {
                            let header: String = s[stmt_start..j].iter().collect();
                            let header_no_anns = strip_annotations(&header);
                            let header_t = header_no_anns.trim();
                            let has_paren = header_t.contains('(');
                            let init_before_paren = match (header_t.find('='), header_t.find('(')) {
                                (Some(eq), Some(paren)) => eq < paren,
                                (Some(_), None) => true,
                                _ => false,
                            };
                            if has_paren && !init_before_paren {
                                if let Some(m) = self.parse_method(stmt_start, j, s, &code) {
                                    cls.methods.push(m);
                                }
                            } else {
                                self.parse_field(stmt_start, j, s, &code, &mut cls);
                            }
                        } else {
                            self.parse_field(stmt_start, j, s, &code, &mut cls);
                        }
                        j += 1;
                        stmt_start = j;
                        continue;
                    }
                    j += 1;
                }
                '(' => { paren += 1; j += 1; }
                ')' => { paren -= 1; j += 1; }
                _ => j += 1,
            }
        }
        self.classes.push(cls);
        Some(body_close + 1)
    }

    /// Parses Java `record` header components `(Type a, @NotNull Type b)` into `FieldRaw`s.
    fn parse_record_components(
        &self,
        start: usize,
        end: usize,
        s: &[char],
        code: &[char],
        class_javadoc: Option<&Javadoc>,
    ) -> Vec<FieldRaw> {
        let mut fields = Vec::new();
        let mut seg_start = start;
        let (mut paren, mut angle, mut brace, mut bracket) = (0i32, 0i32, 0i32, 0i32);
        let mut i = start;
        while i <= end {
            let at_split = if i == end {
                true
            } else {
                match s[i] {
                    '(' => { paren += 1; false }
                    ')' => { paren = (paren - 1).max(0); false }
                    '<' => { angle += 1; false }
                    '>' => { angle = (angle - 1).max(0); false }
                    '{' => { brace += 1; false }
                    '}' => { brace = (brace - 1).max(0); false }
                    '[' => { bracket += 1; false }
                    ']' => { bracket = (bracket - 1).max(0); false }
                    ',' if paren == 0 && angle == 0 && brace == 0 && bracket == 0 => true,
                    _ => false,
                }
            };
            if at_split {
                let raw: String = s[seg_start..i].iter().collect();
                let stripped = strip_annotations(&raw);
                let t = stripped
                    .split_whitespace()
                    .filter(|w| *w != "final")
                    .collect::<Vec<_>>()
                    .join(" ");
                if let Some(name) = t.rsplit(' ').next().filter(|w| !w.is_empty() && !is_keyword(w)) {
                    let mut ty = t[..t.len().saturating_sub(name.len())].trim().to_string();
                    if ty.ends_with("...") {
                        ty = format!("{}[]", ty.trim_end_matches('.'));
                    }
                    if !ty.is_empty() {
                        let anns = collect_annotations_range(s, code, seg_start, i);
                        let javadoc = self.javadoc_in_span(seg_start, i).or_else(|| {
                            class_javadoc.and_then(|jd| {
                                jd.params
                                    .iter()
                                    .find(|(p, _)| p == name)
                                    .filter(|(_, d)| !d.trim().is_empty())
                                    .map(|(_, d)| Javadoc {
                                        desc: d.trim().to_string(),
                                        ..Default::default()
                                    })
                            })
                        });
                        fields.push(FieldRaw {
                            name: name.to_string(),
                            java_type: ty,
                            anns,
                            javadoc,
                            is_static: false,
                        });
                    }
                }
                seg_start = i + 1;
            }
            i += 1;
        }
        fields
    }

    /// Parses leading `enum` constants up to the first top-level `;` (or `body_close`).
    /// Returns the char offset where member declarations begin (past `;`, or `body_close`).
    fn parse_enum_constants(
        &self,
        start: usize,
        body_close: usize,
        s: &[char],
        cls: &mut JavaClass,
    ) -> usize {
        // Locate end of constant list (top-level `;` or `body_close`).
        let mut list_end = body_close;
        let (mut paren, mut brace) = (0i32, 0i32);
        let mut i = start;
        while i < body_close {
            match s[i] {
                '(' => paren += 1,
                ')' => paren = (paren - 1).max(0),
                '{' => brace += 1,
                '}' => brace = (brace - 1).max(0),
                ';' if paren == 0 && brace == 0 => {
                    list_end = i;
                    break;
                }
                _ => {}
            }
            i += 1;
        }

        // Split `[start, list_end)` on top-level commas.
        let mut seg_start = start;
        let (mut paren, mut brace) = (0i32, 0i32);
        let mut k = start;
        while k <= list_end {
            let at_split = if k == list_end {
                true
            } else {
                match s[k] {
                    '(' => { paren += 1; false }
                    ')' => { paren = (paren - 1).max(0); false }
                    '{' => { brace += 1; false }
                    '}' => { brace = (brace - 1).max(0); false }
                    ',' if paren == 0 && brace == 0 => true,
                    _ => false,
                }
            };
            if at_split {
                // Find first identifier outside annotations in `[seg_start, k)`.
                let mut p = seg_start;
                while p < k {
                    if s[p].is_whitespace() {
                        p += 1;
                        continue;
                    }
                    if s[p] == '@' {
                        p += 1;
                        while p < k && (is_id(s[p]) || s[p] == '.') {
                            p += 1;
                        }
                        while p < k && s[p].is_whitespace() {
                            p += 1;
                        }
                        if p < k && s[p] == '(' {
                            if let Some(close) = match_forward(s, p, '(', ')') {
                                p = close + 1;
                            }
                        }
                        continue;
                    }
                    break;
                }
                if p < k && is_id(s[p]) {
                    let name_start = p;
                    while p < k && is_id(s[p]) {
                        p += 1;
                    }
                    let name: String = s[name_start..p].iter().collect();
                    if !name.is_empty() && !is_keyword(&name) {
                        let desc = self
                            .javadoc_in_span(seg_start, name_start)
                            .map(|j| j.desc.lines().next().unwrap_or("").trim().to_string())
                            .filter(|d| !d.is_empty())
                            .or_else(|| self.inline_comment_after(p, body_close))
                            .unwrap_or_default();
                        cls.enum_values.push((name, desc));
                    }
                }
                seg_start = k + 1;
            }
            k += 1;
        }

        if list_end < body_close {
            list_end + 1
        } else {
            body_close
        }
    }

    /// Reads a same-line trailing `// ...` comment after `pos` (before the next newline).
    fn inline_comment_after(&self, pos: usize, limit: usize) -> Option<String> {
        let mut line_end = pos;
        while line_end < limit && self.scan[line_end] != '\n' {
            line_end += 1;
        }
        for c in &self.comments {
            if !c.javadoc && c.start >= pos && c.start <= line_end {
                let text = c.text.trim().trim_start_matches("//").trim();
                if !text.is_empty() {
                    return Some(text.to_string());
                }
            }
        }
        None
    }

    fn find_type_keyword(&self, stmt_start: usize, brace: usize) -> Option<usize> {
        let s = &self.scan;
        let mut i = stmt_start;
        while i < brace {
            if s[i] == '@' {
                i += 1;
                while i < brace && (is_id(s[i]) || s[i] == '.') {
                    i += 1;
                }
                while i < brace && s[i].is_whitespace() {
                    i += 1;
                }
                if i < brace && s[i] == '(' {
                    if let Some(close) = match_forward(s, i, '(', ')') {
                        i = close + 1;
                    }
                }
                continue;
            }
            for w in ["class", "interface", "enum", "record"] {
                if starts_word(s, i, w)
                    && (i == 0 || s[i - 1].is_whitespace() || matches!(s[i - 1], '{' | '}' | ';' | ')' | ','))
                {
                    return Some(i);
                }
            }
            i += 1;
        }
        None
    }

    /// Parses a field statement ending at `semi` (exclusive).
    fn parse_field(&self, stmt_start: usize, semi: usize, s: &[char], code: &[char], cls: &mut JavaClass) {
        let header = strip_annotations(&s[stmt_start..semi].iter().collect::<String>());
        let t = header.trim();
        if t.is_empty() || t.contains('(') {
            return;
        }
        // take text before '=' if present
        let decl = match t.find('=') {
            Some(p) => t[..p].trim_end(),
            None => t,
        };
        let name = match decl.rsplit(|c: char| !is_id_c(c)).next() {
            Some(w) if !w.is_empty() && w.chars().all(is_id_c) => w.to_string(),
            _ => return,
        };
        if is_keyword(&name) {
            return;
        }
        let before = decl[..decl.len() - name.len()].trim();
        // type must start with an identifier char (rejects garbage from skipped blocks)
        if before.is_empty() || !is_id_c(before.chars().next().unwrap()) {
            return;
        }
        let ty = before
            .split_whitespace()
            .filter(|w| {
                !matches!(*w, "public" | "private" | "protected" | "static" | "final" | "transient" | "volatile" | "abstract")
            })
            .collect::<Vec<_>>()
            .join(" ");
        if ty.is_empty() {
            return;
        }
        // Limit annotation/Javadoc lookup to the declaration before any top-level `=`.
        let decl_end = find_top_level_eq(s, stmt_start, semi).unwrap_or(semi);
        let anns = collect_annotations_range(s, code, stmt_start, decl_end);
        let javadoc = self.javadoc_in_span(stmt_start, decl_end);
        let is_static = decl[..decl.len() - name.len()]
            .split_whitespace()
            .any(|w| w == "static");
        cls.fields.push(FieldRaw { name, java_type: ty, anns, javadoc, is_static });
    }

    /// Parses a method whose header spans [header_start, brace) — `brace` is the body '{'.
    fn parse_method(&self, header_start: usize, brace: usize, s: &[char], code: &[char]) -> Option<MethodRaw> {
        // locate the real parameter '(' skipping annotation blocks like @Foo("x")
        let mut open_off = None;
        let mut i = header_start;
        while i < brace {
            if s[i] == '@' {
                i += 1;
                while i < brace && (is_id(s[i]) || s[i] == '.') {
                    i += 1;
                }
                while i < brace && s[i].is_whitespace() {
                    i += 1;
                }
                if i < brace && s[i] == '(' {
                    i = match_forward(s, i, '(', ')')? + 1;
                }
                continue;
            }
            if s[i] == '(' {
                open_off = Some(i);
                break;
            }
            i += 1;
        }
        let open_off = open_off?;
        let close_off = match_forward(s, open_off, '(', ')')?;
        let params_text: String = code[open_off + 1..close_off].iter().collect();

        // name = identifier right before the '('
        let mut j = open_off;
        while j > header_start && s[j - 1].is_whitespace() {
            j -= 1;
        }
        let mut k = j;
        while k > header_start && is_id(s[k - 1]) {
            k -= 1;
        }
        let name: String = s[k..j].iter().collect();
        if name.is_empty() || is_keyword(&name) {
            return None;
        }

        // return type = tokens between header_start and the name, minus
        // annotation blocks (their args are blanked in the scan view) and modifiers
        let mut ret_toks: Vec<String> = Vec::new();
        let mut i = header_start;
        while i < k {
            while i < k && s[i].is_whitespace() {
                i += 1;
            }
            if i >= k {
                break;
            }
            if s[i] == '@' {
                i += 1;
                while i < k && (is_id(s[i]) || s[i] == '.') {
                    i += 1;
                }
                while i < k && s[i].is_whitespace() {
                    i += 1;
                }
                if i < k && s[i] == '(' {
                    i = match_forward(s, i, '(', ')')? + 1;
                }
                continue;
            }
            let start = i;
            while i < k && !s[i].is_whitespace() {
                i += 1;
            }
            ret_toks.push(s[start..i].iter().collect());
        }
        let ret = ret_toks
            .into_iter()
            .filter(|w| {
                !matches!(
                    w.as_str(),
                    "public" | "private" | "protected" | "static" | "final" | "abstract"
                        | "synchronized" | "native" | "default" | "strictfp"
                )
            })
            .collect::<Vec<_>>()
            .join(" ");
        if ret.is_empty() {
            return None; // constructor
        }

        // Method annotations and Javadoc always precede the parameter list `(`.
        // Scanning up to `brace` would pull parameter annotations onto the method.
        let anns = collect_annotations_range(s, code, header_start, open_off);
        let javadoc = self.javadoc_in_span(header_start, open_off);
        let start_off = self.decl_start_offset(header_start, open_off, s);
        Some(MethodRaw {
            name,
            return_type: ret,
            params_text,
            anns,
            javadoc,
            start_line: self.line_at(start_off),
            end_line: self.line_at(brace),
        })
    }

    fn line_at(&self, offset: usize) -> u32 {
        self.line_of
            .get(offset)
            .copied()
            .or_else(|| self.line_of.last().copied())
            .unwrap_or(0)
    }

    /// Earliest meaningful offset of a declaration in `[a, b)`: its Javadoc (if any)
    /// or first non-whitespace token in `scan`.
    fn decl_start_offset(&self, a: usize, b: usize, s: &[char]) -> usize {
        let mut first_code = a;
        while first_code < b && s[first_code].is_whitespace() {
            first_code += 1;
        }
        let jd_start = self
            .comments
            .iter()
            .filter(|c| c.javadoc && c.start >= a && c.end <= b && paren_depth_at(s, a, c.start) == 0)
            .last()
            .map(|c| c.start);
        match jd_start {
            Some(js) if js < first_code => js,
            _ => first_code,
        }
    }

    /// Javadoc for a declaration spanning [a, b): the last `/** ... */` inside
    /// the span at top-level paren depth (so annotations with arbitrary args
    /// like `,`, `{...}`, `.`, `[]`, `-1` never break matching).
    fn javadoc_in_span(&self, a: usize, b: usize) -> Option<Javadoc> {
        let s = &self.scan;
        let mut best: Option<&Comment> = None;
        for c in &self.comments {
            if !c.javadoc || c.start < a || c.end > b {
                continue;
            }
            if paren_depth_at(s, a, c.start) != 0 {
                continue;
            }
            best = Some(c);
        }
        best.map(|c| parse_javadoc(&c.text))
    }
}

// ---------------------------------------------------------------------------
// free helpers
// ---------------------------------------------------------------------------

fn self_slice(chars: &[char], _byte_of: &[usize], a: usize, z: usize) -> String {
    chars[a..z].iter().collect()
}

pub fn is_id(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '$'
}

/// Remove annotation tokens `@Name` / `@pkg.Name(...)` (balanced) from a declaration header.
pub fn strip_annotations(t: &str) -> String {
    let c: Vec<char> = t.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < c.len() {
        if c[i] == '@' {
            i += 1;
            while i < c.len() && (is_id(c[i]) || c[i] == '.') {
                i += 1;
            }
            while i < c.len() && c[i].is_whitespace() {
                i += 1;
            }
            if i < c.len() && c[i] == '(' {
                let mut depth = 0i32;
                while i < c.len() {
                    if c[i] == '(' {
                        depth += 1;
                    } else if c[i] == ')' {
                        depth -= 1;
                        if depth == 0 {
                            i += 1;
                            break;
                        }
                    }
                    i += 1;
                }
            }
            out.push(' ');
        } else {
            out.push(c[i]);
            i += 1;
        }
    }
    out
}

/// True when an annotation-stripped declaration header before `{` introduces a
/// nested `class` / `interface` / `enum` / `record`.
fn is_type_header(header_t: &str) -> bool {
    if ["class", "interface", "enum"]
        .iter()
        .any(|w| find_word_in(header_t, w))
    {
        return true;
    }
    // `record` is a contextual keyword (`public void record(int x)` is a method,
    // `public static record Foo(int x)` is a record declaration).
    for tok in header_t.split_whitespace() {
        if matches!(
            tok,
            "public" | "private" | "protected" | "static" | "final" | "strictfp"
        ) {
            continue;
        }
        return tok == "record";
    }
    false
}

/// First top-level `=` (outside parens/braces/brackets) in `s[a..b]`.
fn find_top_level_eq(s: &[char], a: usize, b: usize) -> Option<usize> {
    let (mut paren, mut brace, mut bracket) = (0i32, 0i32, 0i32);
    for (idx, &ch) in s[a..b].iter().enumerate() {
        match ch {
            '(' => paren += 1,
            ')' => paren = (paren - 1).max(0),
            '{' => brace += 1,
            '}' => brace = (brace - 1).max(0),
            '[' => bracket += 1,
            ']' => bracket = (bracket - 1).max(0),
            '=' if paren == 0 && brace == 0 && bracket == 0 => return Some(a + idx),
            _ => {}
        }
    }
    None
}

/// Paren nesting depth in `s[a..pos]`.
fn paren_depth_at(s: &[char], a: usize, pos: usize) -> i32 {
    let mut depth = 0i32;
    for &ch in &s[a..pos.min(s.len())] {
        match ch {
            '(' => depth += 1,
            ')' => depth = (depth - 1).max(0),
            _ => {}
        }
    }
    depth
}
pub fn is_id_c(c: char) -> bool {
    is_id(c)
}

pub fn starts_word(s: &[char], i: usize, w: &str) -> bool {
    let wc: Vec<char> = w.chars().collect();
    if i + wc.len() > s.len() {
        return false;
    }
    s[i..i + wc.len()] == wc[..] && (i + wc.len() >= s.len() || !is_id(s[i + wc.len()]))
}

fn find_word_in(text: &str, w: &str) -> bool {
    let wc: Vec<char> = w.chars().collect();
    let tc: Vec<char> = text.chars().collect();
    if tc.len() < wc.len() {
        return false;
    }
    for i in 0..=tc.len() - wc.len() {
        if tc[i..i + wc.len()] == wc[..]
            && (i + wc.len() >= tc.len() || !is_id(tc[i + wc.len()]))
            && (i == 0 || !is_id(tc[i - 1]))
        {
            return true;
        }
    }
    false
}

/// Index of the matching close for the opener at `at` (1 level).
pub fn match_forward(s: &[char], at: usize, open: char, close: char) -> Option<usize> {
    let mut depth = 0i32;
    let mut i = at;
    while i < s.len() {
        if s[i] == open {
            depth += 1;
        } else if s[i] == close {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

/// All `@Name(...)`/`@pkg.Name(...)` annotations contained in [a, b).
pub fn collect_annotations_range(s: &[char], code: &[char], a: usize, b: usize) -> Vec<Ann> {
    let mut anns = Vec::new();
    let mut i = a;
    while i < b {
        if s[i] == '@' && i + 1 < b && is_id(s[i + 1]) {
            let mut j = i + 1;
            while j < b && (is_id(s[j]) || s[j] == '.') {
                j += 1;
            }
            let full_name: String = s[i + 1..j].iter().collect();
            let name = full_name
                .rsplit('.')
                .next()
                .unwrap_or(&full_name)
                .to_string();
            let mut k = j;
            while k < b && s[k].is_whitespace() {
                k += 1;
            }
            let args = if k < b && s[k] == '(' {
                if let Some(close) = match_forward(s, k, '(', ')') {
                    let text: String = code[k + 1..close].iter().collect();
                    i = close + 1;
                    text
                } else {
                    i = j;
                    String::new()
                }
            } else {
                i = j;
                String::new()
            };
            anns.push(Ann { name, args });
        } else {
            i += 1;
        }
    }
    anns
}

pub fn is_keyword(w: &str) -> bool {
    matches!(w, "if" | "else" | "for" | "while" | "switch" | "return" | "new" | "catch" | "do" | "try" | "throw" | "this" | "super")
}

/// Parses a `/** ... */` comment into description / @param / @return.
pub fn parse_javadoc(text: &str) -> Javadoc {
    let mut body = String::new();
    for line in text.lines() {
        let mut l = line.trim();
        if let Some(r) = l.strip_prefix("/**") {
            l = r;
        }
        if let Some(r) = l.strip_suffix("*/") {
            l = r;
        }
        let l = l.trim_start_matches('*').trim();
        body.push_str(l);
        body.push('\n');
    }
    let mut jd = Javadoc::default();
    let mut cur_tag: Option<String> = None;
    for line in body.lines() {
        let l = line.trim();
        if let Some(rest) = l.strip_prefix('@') {
            let mut parts = rest.splitn(2, char::is_whitespace);
            let tag = parts.next().unwrap_or("").to_string();
            let rest = parts.next().unwrap_or("").trim().to_string();
            match tag.as_str() {
                "param" => {
                    let mut it = rest.splitn(2, char::is_whitespace);
                    let pname = it.next().unwrap_or("").to_string();
                    let d = it.next().unwrap_or("").to_string();
                    jd.params.push((pname, d));
                    cur_tag = Some("param".into());
                }
                "return" | "returns" => {
                    jd.ret = rest;
                    cur_tag = Some("return".into());
                }
                _ => cur_tag = None,
            }
        } else if !l.is_empty() {
            match cur_tag.as_deref() {
                None => {
                    if !jd.desc.is_empty() {
                        jd.desc.push('\n');
                    }
                    jd.desc.push_str(l);
                }
                Some("param") => {
                    if let Some(last) = jd.params.last_mut() {
                        last.1.push(' ');
                        last.1.push_str(l);
                    }
                }
                Some("return") => {
                    jd.ret.push(' ');
                    jd.ret.push_str(l);
                }
                _ => {}
            }
        }
    }
    jd
}

// ---------------------------------------------------------------------------
// string literal extraction from `code` (strings intact, comments blanked)
// ---------------------------------------------------------------------------

/// First quoted string literal in `text`, unescaped.
pub fn first_string(text: &str) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i] == '"' {
            let mut out = String::new();
            let mut j = i + 1;
            while j < chars.len() {
                match chars[j] {
                    '\\' => {
                        if j + 1 < chars.len() {
                            out.push(chars[j + 1]);
                            j += 2;
                        } else {
                            j += 1;
                        }
                    }
                    '"' => return Some(out),
                    c => {
                        out.push(c);
                        j += 1;
                    }
                }
            }
            return None;
        }
        i += 1;
    }
    None
}

/// Splits annotation arguments on top-level commas. Commas inside strings,
/// `(...)`, `{...}`, `<...>` and `[...]` do not split.
pub fn split_args(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let (mut paren, mut brace, mut angle, mut bracket) = (0i32, 0i32, 0i32, 0i32);
    let mut in_str = false;
    let mut escaped = false;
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
        match c {
            '"' => {
                in_str = true;
                cur.push(c);
            }
            '(' => { paren += 1; cur.push(c); }
            ')' => { paren -= 1; cur.push(c); }
            '{' => { brace += 1; cur.push(c); }
            '}' => { brace -= 1; cur.push(c); }
            '<' => { angle += 1; cur.push(c); }
            '>' => { angle -= 1; cur.push(c); }
            '[' => { bracket += 1; cur.push(c); }
            ']' => { bracket -= 1; cur.push(c); }
            ',' if paren == 0 && brace == 0 && angle == 0 && bracket == 0 => {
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

/// Raw source text of `attr = <value>` in an annotation's argument list, cut
/// at the next top-level comma. Quotes and braces are preserved, so enum
/// constants such as `RequestMethod.POST` can be read back verbatim.
pub fn ann_attr_raw(ann: &Ann, attr: &str) -> Option<String> {
    for seg in split_args(&ann.args) {
        if let Some(rest) = seg.strip_prefix(attr) {
            let rest = rest.trim_start();
            if let Some(v) = rest.strip_prefix('=') {
                return Some(v.trim().to_string());
            }
        }
    }
    None
}

/// Annotation attribute's string value: `attr = "v"` or `attr = { "a", "b" }`.
pub fn ann_string(ann: &Ann, attr: &str) -> Option<String> {
    let raw = ann_attr_raw(ann, attr)?;
    let raw = raw.trim_start();
    let raw = raw.strip_prefix('{').map(str::trim_start).unwrap_or(raw);
    first_string(raw)
}

/// True when `seg` has an unquoted top-level `=` (i.e. `key = value`).
pub fn has_unquoted_eq(seg: &str) -> bool {
    let mut in_str = false;
    let mut in_char = false;
    let mut escaped = false;
    for c in seg.chars() {
        if in_str {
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
            '"' => in_str = true,
            '\'' => in_char = true,
            '=' => return true,
            _ => {}
        }
    }
    false
}

/// Shorthand positional string argument: `@Ann("v")` or `@Ann({"v1", "v2"})`.
/// Returns `None` when the annotation uses named attributes (`key = value`),
/// so unrelated attributes like `produces = "application/json"` are never mistaken
/// for the positional value.
pub fn ann_positional_string(ann: &Ann) -> Option<String> {
    let args = split_args(&ann.args);
    let first = args.first()?;
    if has_unquoted_eq(first) {
        return None;
    }
    let raw = first.trim_start();
    let raw = raw.strip_prefix('{').map(str::trim_start).unwrap_or(raw);
    first_string(raw)
}

/// Boolean attribute value: `attr = true` / `attr = false`.
pub fn ann_bool(ann: &Ann, attr: &str) -> Option<bool> {
    match ann_attr_raw(ann, attr)?.trim() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

/// Finds the next occurrence of `ch` in `s[from..]`.
fn find_char(s: &[char], from: usize, ch: char) -> Option<usize> {
    (from..s.len()).find(|&i| s[i] == ch)
}

/// Extracts generic parameter names from inside `<...>`, e.g. `"T extends Foo, U"` -> `["T", "U"]`.
fn parse_type_param_names(tp_text: &str) -> Vec<String> {
    split_top_level_angles(tp_text)
        .into_iter()
        .filter_map(|seg| {
            let ident = seg
                .split_whitespace()
                .next()?
                .trim_matches(|c: char| !is_id(c));
            if !ident.is_empty() {
                Some(ident.to_string())
            } else {
                None
            }
        })
        .collect()
}

/// Splits a comma-separated type list respecting `<...>` nesting.
fn split_top_level_angles(s: &str) -> Vec<String> {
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

/// Parses `extends ... implements ...` clauses from the class header tail (before `{`).
fn parse_inheritance(kind: &str, tail: &str) -> (Option<String>, Vec<String>) {
    let chars: Vec<char> = tail.chars().collect();
    let mut sections: Vec<(&str, usize, usize)> = Vec::new();
    let mut angle = 0i32;
    let mut i = 0usize;
    while i < chars.len() {
        match chars[i] {
            '<' => { angle += 1; i += 1; continue; }
            '>' => { angle = (angle - 1).max(0); i += 1; continue; }
            _ => {}
        }
        if angle == 0 && (i == 0 || !is_id(chars[i - 1])) {
            for kw in ["extends", "implements", "permits"] {
                if starts_word(&chars, i, kw) {
                    sections.push((kw, i, i + kw.len()));
                    i += kw.len();
                    continue;
                }
            }
        }
        i += 1;
    }

    let mut superclass = None;
    let mut interfaces = Vec::new();
    for idx in 0..sections.len() {
        let (kw, _, val_start) = sections[idx];
        let val_end = if idx + 1 < sections.len() {
            sections[idx + 1].1
        } else {
            chars.len()
        };
        let val: String = chars[val_start..val_end].iter().collect();
        let val = val.trim();
        if val.is_empty() {
            continue;
        }
        match kw {
            "extends" => {
                if kind == "interface" {
                    interfaces.extend(split_top_level_angles(val));
                } else {
                    superclass = Some(val.to_string());
                }
            }
            "implements" => {
                interfaces.extend(split_top_level_angles(val));
            }
            _ => {}
        }
    }
    (superclass, interfaces)
}

/// All quoted string literals in `text`, unescaped.
pub fn all_strings(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut res = Vec::new();
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i] == '"' {
            let mut out = String::new();
            let mut j = i + 1;
            let mut closed = false;
            while j < chars.len() {
                match chars[j] {
                    '\\' => {
                        if j + 1 < chars.len() {
                            out.push(chars[j + 1]);
                            j += 2;
                        } else {
                            j += 1;
                        }
                    }
                    '"' => {
                        closed = true;
                        j += 1;
                        break;
                    }
                    c => {
                        out.push(c);
                        j += 1;
                    }
                }
            }
            if closed {
                res.push(out);
            }
            i = j;
        } else {
            i += 1;
        }
    }
    res
}

/// All string values of an annotation attribute: `attr = "v"` or `attr = { "a", "b" }`.
pub fn ann_strings(ann: &Ann, attr: &str) -> Vec<String> {
    let Some(raw) = ann_attr_raw(ann, attr) else {
        return Vec::new();
    };
    all_strings(&raw)
}

/// All string values from a positional shorthand: `@Ann("v")` or `@Ann({ "a", "b" })`.
pub fn ann_positional_strings(ann: &Ann) -> Vec<String> {
    let args = split_args(&ann.args);
    let Some(first) = args.first() else {
        return Vec::new();
    };
    if has_unquoted_eq(first) {
        return Vec::new();
    }
    all_strings(first)
}

/// All path values of a mapping annotation: `path =` / `value =` or positional string(s).
pub fn ann_paths(ann: &Ann) -> Vec<String> {
    let p = ann_strings(ann, "path");
    if !p.is_empty() {
        return p;
    }
    let v = ann_strings(ann, "value");
    if !v.is_empty() {
        return v;
    }
    ann_positional_strings(ann)
}

/// Path value of a mapping annotation: `path =` / `value =` or the bare positional string.
pub fn ann_path(ann: &Ann) -> Option<String> {
    ann_string(ann, "path")
        .or_else(|| ann_string(ann, "value"))
        .or_else(|| ann_positional_string(ann))
}
