//! Spring Api Export: exports Spring Boot controller API docs
//! (Markdown / OpenAPI JSON), including Javadoc and DTO field comments,
//! and imports selected endpoints into an Apifox project.

use openidea_plugin::{
    host, Error, Invocation, NotificationLevel, PickItem, Plugin, Project, register_plugin,
};
use std::collections::{BTreeMap, BTreeSet};

#[cfg(debug_assertions)]
pub mod formats;
#[cfg(debug_assertions)]
pub mod java;
#[cfg(debug_assertions)]
pub mod markdown;
#[cfg(debug_assertions)]
pub mod model;
#[cfg(debug_assertions)]
pub mod openapi;
#[cfg(debug_assertions)]
pub mod spring;

#[cfg(not(debug_assertions))]
mod formats;
#[cfg(not(debug_assertions))]
mod java;
#[cfg(not(debug_assertions))]
mod markdown;
#[cfg(not(debug_assertions))]
mod model;
#[cfg(not(debug_assertions))]
mod openapi;
#[cfg(not(debug_assertions))]
mod spring;

mod apifox;

const TITLE: &str = "Spring Api Export";
/// Hard cap on scanned .java files (enough for any sane service project).
const MAX_FILES: u32 = 20000;
const MARKDOWN_PATH: &str = "docs/api.md";
const OPENAPI_PATH: &str = "docs/openapi.json";
const HTTP_PATH: &str = "docs/api.http";
const TS_PATH: &str = "docs/api.d.ts";
/// Declared in `[[contributes.secrets]]`; the host fills it into requests.
const APIFOX_SECRET: &str = "apifox_token";
/// Storage key prefixes; the project root is appended so each IDE project keeps
/// its own settings.
const APIFOX_PROJECT_KEY_PREFIX: &str = "apifox.project_id:";
const APIFOX_FOLDER_KEY_PREFIX: &str = "apifox.folder_id:";
const APIFOX_OVERWRITE_KEY_PREFIX: &str = "apifox.overwrite:";
const CONTEXT_PATH_KEY_PREFIX: &str = "spring.context_path:";

enum CopyKind {
    Curl,
    Markdown,
}

#[derive(Default)]
pub struct Main;

impl Plugin for Main {
    fn run_command(&mut self, id: &str, ctx: &Invocation, _arg: Option<&str>) -> Result<Option<String>, Error> {
        match id {
            "export-markdown" | "export-openapi" | "export-http" | "export-typescript" => {
                self.export(id, ctx)
            }
            "export-apifox" => self.export_apifox(ctx),
            "export-current-apifox" => self.export_current_apifox(ctx),
            "copy-curl" => self.copy_endpoint(ctx, CopyKind::Curl),
            "copy-markdown" => self.copy_endpoint(ctx, CopyKind::Markdown),
            "configure-apifox" => self.configure_apifox(ctx),
            _ => Err(format!("unknown command {id}").into()),
        }
    }
}

impl Main {
    fn export(&self, id: &str, ctx: &Invocation) -> Result<Option<String>, Error> {
        let project = ctx.project().ok_or("请先打开一个 Spring Boot 项目再运行该命令")?;
        let selected = ctx.selected_paths();
        let (mut endpoints, resolver) = if !selected.is_empty() {
            scan_selected(&project, &selected)?
        } else if let Some(ed) = ctx.editor() {
            if ed.path().to_ascii_lowercase().ends_with(".java") {
                let (eps, res) = scan_editor_file(&project, &ed)?;
                if !eps.is_empty() {
                    (eps, res)
                } else {
                    scan(&project)?
                }
            } else {
                scan(&project)?
            }
        } else {
            scan(&project)?
        };
        if endpoints.is_empty() {
            return Err(if selected.is_empty() {
                "未找到 Spring Controller（已扫描项目中所有 .java 文件的 @RestController/@Controller）".into()
            } else {
                "选中的文件/目录里没有找到 Spring Controller（@RestController/@Controller）".into()
            });
        }
        apply_project_context_path(&project, &mut endpoints);
        spring::expand_object_params_with_resolver(&mut endpoints, &resolver);
        let refs = resolver.resolve(&endpoints);
        let (path, content, label) = match id {
            "export-markdown" => (MARKDOWN_PATH, markdown::render(&endpoints, &refs), "Markdown"),
            "export-http" => (
                HTTP_PATH,
                formats::render_http(&endpoints, &refs, formats::DEFAULT_BASE_URL),
                "HTTP Client",
            ),
            "export-typescript" => (
                TS_PATH,
                formats::render_typescript(&endpoints, &refs),
                "TypeScript",
            ),
            _ => {
                let writer = openapi::OpenApiWriter { title: "API 文档".into() };
                (OPENAPI_PATH, writer.render(&endpoints, &refs), "OpenAPI JSON")
            }
        };
        project.write_file(path, &content)?;
        let summary = format!("已导出 {} 个接口到 {path}", endpoints.len());
        host::notify(NotificationLevel::Info, TITLE, &summary);
        Ok(Some(format!("{label}: {summary}")))
    }

    /// Project-view / editor context menu: parse the selected controller file(s)
    /// or folder (active editor file or whole project when nothing is selected),
    /// let the user tick the endpoints to publish, then import them into Apifox.
    fn export_apifox(&self, ctx: &Invocation) -> Result<Option<String>, Error> {
        let project = ctx.project().ok_or("请先打开一个 Spring Boot 项目再运行该命令")?;
        let selected = ctx.selected_paths();
        let (mut endpoints, resolver) = if !selected.is_empty() {
            scan_selected(&project, &selected)?
        } else if let Some(ed) = ctx.editor() {
            if ed.path().to_ascii_lowercase().ends_with(".java") {
                let (eps, res) = scan_editor_file(&project, &ed)?;
                if !eps.is_empty() {
                    (eps, res)
                } else {
                    scan(&project)?
                }
            } else {
                scan(&project)?
            }
        } else {
            scan(&project)?
        };
        if endpoints.is_empty() {
            return Err(if selected.is_empty() {
                "未找到 Spring Controller（已扫描项目中所有 .java 文件）".into()
            } else {
                "选中的文件/目录里没有找到 Spring Controller（@RestController/@Controller）".into()
            });
        }
        apply_project_context_path(&project, &mut endpoints);
        spring::expand_object_params_with_resolver(&mut endpoints, &resolver);

        let Some(picked) = pick_endpoints_many("选择要导出到 Apifox 的接口", &endpoints)? else {
            return Ok(None);
        };
        if picked.is_empty() {
            return Ok(Some("未选择任何接口，未导出".into()));
        }

        publish_to_apifox(&project, &picked, &resolver)
    }

    /// Editor context menu: push the endpoint under the cursor directly to Apifox
    /// without showing the endpoint picker. Falls back to picking from the current
    /// file when the cursor is outside any handler method.
    fn export_current_apifox(&self, ctx: &Invocation) -> Result<Option<String>, Error> {
        let project = ctx.project().ok_or("请先打开一个 Spring Boot 项目再运行该命令")?;
        let Some(ed) = ctx.editor() else {
            return self.export_apifox(ctx);
        };
        let (mut endpoints, resolver) = scan_editor_file(&project, &ed)?;
        if endpoints.is_empty() {
            return Err("当前编辑的 Java 文件中没有找到 Spring Controller 接口".into());
        }
        apply_project_context_path(&project, &mut endpoints);
        spring::expand_object_params_with_resolver(&mut endpoints, &resolver);

        let cursor_line = ed
            .selections()
            .ok()
            .and_then(|sels| sels.first().map(|r| r.start.line));
        let picked = if let Some(line) = cursor_line {
            let at_cursor: Vec<model::Endpoint> = endpoints
                .iter()
                .filter(|ep| ep.start_line <= line && line <= ep.end_line)
                .cloned()
                .collect();
            if !at_cursor.is_empty() {
                at_cursor
            } else if endpoints.len() == 1 {
                endpoints.clone()
            } else {
                let Some(chosen) = pick_endpoints_many("选择要推送到 Apifox 的接口", &endpoints)? else {
                    return Ok(None);
                };
                if chosen.is_empty() {
                    return Ok(Some("未选择任何接口，未导出".into()));
                }
                chosen
            }
        } else if endpoints.len() == 1 {
            endpoints.clone()
        } else {
            let Some(chosen) = pick_endpoints_many("选择要推送到 Apifox 的接口", &endpoints)? else {
                return Ok(None);
            };
            if chosen.is_empty() {
                return Ok(Some("未选择任何接口，未导出".into()));
            }
            chosen
        };

        publish_to_apifox(&project, &picked, &resolver)
    }

    /// Copies a single endpoint's cURL command or Markdown documentation to the clipboard.
    /// When triggered from an editor with the cursor inside a controller method, copies immediately.
    fn copy_endpoint(&self, ctx: &Invocation, kind: CopyKind) -> Result<Option<String>, Error> {
        let project = ctx.project().ok_or("请先打开一个 Spring Boot 项目再运行该命令")?;
        let selected = ctx.selected_paths();
        let mut cursor_line: Option<u32> = None;
        let (mut endpoints, resolver) = if selected.is_empty() {
            if let Some(ed) = ctx.editor() {
                cursor_line = ed
                    .selections()
                    .ok()
                    .and_then(|sels| sels.first().map(|r| r.start.line));
                if ed.path().to_ascii_lowercase().ends_with(".java") {
                    let (eps, res) = scan_editor_file(&project, &ed)?;
                    if !eps.is_empty() {
                        (eps, res)
                    } else {
                        cursor_line = None;
                        scan(&project)?
                    }
                } else {
                    cursor_line = None;
                    scan(&project)?
                }
            } else {
                scan(&project)?
            }
        } else {
            scan_selected(&project, &selected)?
        };
        if endpoints.is_empty() {
            return Err("未找到 Spring Controller 接口".into());
        }
        apply_project_context_path(&project, &mut endpoints);
        spring::expand_object_params_with_resolver(&mut endpoints, &resolver);

        let target = if let Some(line) = cursor_line {
            let at_cursor: Vec<model::Endpoint> = endpoints
                .iter()
                .filter(|ep| ep.start_line <= line && line <= ep.end_line)
                .cloned()
                .collect();
            if at_cursor.len() == 1 {
                at_cursor[0].clone()
            } else {
                let pool = if !at_cursor.is_empty() { &at_cursor } else { &endpoints };
                let Some(ep) = pick_single_endpoint(pool)? else {
                    return Ok(None);
                };
                ep
            }
        } else if endpoints.len() == 1 {
            endpoints[0].clone()
        } else {
            let Some(ep) = pick_single_endpoint(&endpoints)? else {
                return Ok(None);
            };
            ep
        };

        let refs = resolver.resolve(std::slice::from_ref(&target));
        let (text, kind_label) = match kind {
            CopyKind::Curl => (
                formats::render_curl(&target, &refs, formats::DEFAULT_BASE_URL),
                "cURL",
            ),
            CopyKind::Markdown => (
                markdown::render(std::slice::from_ref(&target), &refs),
                "Markdown",
            ),
        };
        host::copy_to_clipboard(&text)?;
        let summary = format!("已复制 {} {} 的 {} 到剪贴板", target.method, target.path, kind_label);
        host::notify(NotificationLevel::Info, TITLE, &summary);
        Ok(Some(summary))
    }

    /// Lets the user configure Apifox & export settings without leaving the editor:
    /// project id, access token, target folder id, overwrite strategy, and context-path override.
    fn configure_apifox(&self, ctx: &Invocation) -> Result<Option<String>, Error> {
        let project = ctx.project().ok_or("请先打开一个 Spring Boot 项目再运行该命令")?;
        let root = project.root().unwrap_or_default();
        let key = storage_key(APIFOX_PROJECT_KEY_PREFIX, &root);
        let current = store_get(&key).unwrap_or_default().trim().to_string();
        let prompt = if current.is_empty() {
            "Apifox 项目 ID（数字，可在 Apifox 项目设置中查看；留空跳过）".to_string()
        } else {
            format!("Apifox 项目 ID（当前 {current}；改成新数字即覆盖，清空后确定即删除）")
        };
        let mut notes: Vec<String> = Vec::new();
        let mut storage_warn: Option<String> = None;
        let default = if current.is_empty() { None } else { Some(current.as_str()) };
        if let Some(raw) = host::input(&prompt, default)? {
            let value = raw.trim();
            if value.is_empty() {
                if !current.is_empty() {
                    if let Err(e) = store_delete(&key) {
                        storage_warn.get_or_insert_with(|| e.to_string());
                    }
                    notes.push(format!("已删除项目 ID（原 {current}），下次导出会重新询问"));
                }
            } else if !value.chars().all(|c| c.is_ascii_digit()) {
                return Err("Apifox 项目 ID 必须是数字".into());
            } else if value != current {
                if let Err(e) = store_set(&key, value) {
                    storage_warn.get_or_insert_with(|| e.to_string());
                }
                notes.push(format!("项目 ID 已设为 {value}"));
            }
        }

        let has_token = host::secret_is_set(APIFOX_SECRET);
        let body = if has_token {
            "选「是」可以替换或清除已保存的令牌，选「否」保持不变"
        } else {
            "选「是」现在填写令牌，选「否」跳过（下次导出时再问）"
        };
        if host::confirm("是否重新设置 Apifox 访问令牌？", body)? {
            let token_prompt = if has_token {
                "输入新的 Apifox 访问令牌（留空并确定 = 删除已保存的令牌）"
            } else {
                "输入 Apifox 访问令牌（留空跳过）"
            };
            if let Some(raw) = host::input(token_prompt, None)? {
                let raw = raw.trim();
                let token = raw.strip_prefix("Bearer ").unwrap_or(raw).trim();
                if token.is_empty() {
                    if has_token {
                        host::secret_delete(APIFOX_SECRET)?;
                        notes.push("已删除访问令牌，下次导出会重新询问".into());
                    }
                } else {
                    host::secret_set(APIFOX_SECRET, token)?;
                    notes.push("访问令牌已更新".into());
                }
            }
        }

        // Optional: target Apifox folder id
        let folder_key = storage_key(APIFOX_FOLDER_KEY_PREFIX, &root);
        let cur_folder = store_get(&folder_key).unwrap_or_default().trim().to_string();
        let folder_prompt = if cur_folder.is_empty() {
            "Apifox 目标目录 ID（可选数字，留空或 Esc 跳过则按 Controller 自动建根目录）".to_string()
        } else {
            format!("Apifox 目标目录 ID（当前 {cur_folder}；清空确定即清除，Esc 保持不变）")
        };
        let folder_default = if cur_folder.is_empty() { None } else { Some(cur_folder.as_str()) };
        if let Some(raw) = host::input(&folder_prompt, folder_default)? {
            let value = raw.trim();
            if value.is_empty() {
                if !cur_folder.is_empty() {
                    if let Err(e) = store_delete(&folder_key) {
                        storage_warn.get_or_insert_with(|| e.to_string());
                    }
                    notes.push("已清除目标目录 ID".into());
                }
            } else if !value.chars().all(|c| c.is_ascii_digit()) {
                return Err("Apifox 目标目录 ID 必须是数字".into());
            } else if value != cur_folder {
                if let Err(e) = store_set(&folder_key, value) {
                    storage_warn.get_or_insert_with(|| e.to_string());
                }
                notes.push(format!("目标目录 ID 已设为 {value}"));
            }
        }

        // Optional: overwrite behavior
        let ow_key = storage_key(APIFOX_OVERWRITE_KEY_PREFIX, &root);
        let cur_ow = store_get(&ow_key).unwrap_or_else(|| apifox::OVERWRITE_BEHAVIOUR.to_string());
        let ow_items = vec![
            PickItem::new("AUTO_MERGE", "智能合并（AUTO_MERGE）")
                .description("保留在 Apifox 中的手动修改，仅合并变更（推荐）"),
            PickItem::new("OVERWRITE_EXISTING", "覆盖已有接口（OVERWRITE_EXISTING）")
                .description("用最新代码完全覆盖 Apifox 中同路径接口"),
            PickItem::new("KEEP_EXISTING", "跳过已有接口（KEEP_EXISTING）")
                .description("已存在的接口保持不动，只导入新增接口"),
            PickItem::new("CREATE_NEW", "始终新建副本（CREATE_NEW）")
                .description("不覆盖也不合并，每次导入都新建接口"),
        ];
        let ow_title = format!(
            "选择 Apifox 导入覆盖策略（当前：{}，Esc 跳过）",
            apifox::overwrite_label(&cur_ow)
        );
        if let Some(chosen) = host::pick(&ow_title, &ow_items)? {
            if chosen != cur_ow {
                if let Err(e) = store_set(&ow_key, &chosen) {
                    storage_warn.get_or_insert_with(|| e.to_string());
                }
                notes.push(format!("覆盖策略已设为 {}", apifox::overwrite_label(&chosen)));
            }
        }

        // Optional: context-path override
        let cp_key = storage_key(CONTEXT_PATH_KEY_PREFIX, &root);
        let cur_cp = store_get(&cp_key).unwrap_or_default().trim().to_string();
        let detected = detect_context_path(&project).unwrap_or_default();
        let cp_prompt = if !cur_cp.is_empty() {
            format!("统一路径前缀 context-path（当前覆盖：{cur_cp}；填 none 禁用，留空恢复自动检测，Esc 跳过）")
        } else if !detected.is_empty() {
            format!("统一路径前缀 context-path（已自动检测到 {detected}；填新前缀覆盖，填 none 禁用，Esc 跳过）")
        } else {
            "统一路径前缀 context-path（可选，如 /api/v1；留空或 Esc 跳过）".to_string()
        };
        let cp_default = if cur_cp.is_empty() { None } else { Some(cur_cp.as_str()) };
        if let Some(raw) = host::input(&cp_prompt, cp_default)? {
            let value = raw.trim();
            if value.is_empty() {
                if !cur_cp.is_empty() {
                    if let Err(e) = store_delete(&cp_key) {
                        storage_warn.get_or_insert_with(|| e.to_string());
                    }
                    notes.push("路径前缀已恢复自动检测".into());
                }
            } else if value != cur_cp {
                if let Err(e) = store_set(&cp_key, value) {
                    storage_warn.get_or_insert_with(|| e.to_string());
                }
                if value.eq_ignore_ascii_case("none") || value == "-" {
                    notes.push("已禁用 context-path 自动前缀".into());
                } else {
                    notes.push(format!("路径前缀已设为 {value}"));
                }
            }
        }

        let mut message = if notes.is_empty() {
            "Apifox 设置未改动".to_string()
        } else {
            notes.join("；")
        };
        if let Some(warn) = storage_warn {
            message.push_str(&format!("（注意：无法持久化到磁盘：{warn}，本次会话内已暂存）"));
            host::notify(NotificationLevel::Warning, TITLE, &message);
        } else {
            host::notify(NotificationLevel::Info, TITLE, &message);
        }
        Ok(Some(message))
    }
}

fn pick_endpoints_many(
    title: &str,
    endpoints: &[model::Endpoint],
) -> Result<Option<Vec<model::Endpoint>>, Error> {
    const ALL_KEY: &str = "all";
    let single_controller = endpoints
        .iter()
        .all(|ep| ep.controller == endpoints[0].controller);
    let mut items: Vec<PickItem> = Vec::with_capacity(endpoints.len() + 1);
    items.push(
        PickItem::new(ALL_KEY, &format!("全选 · 导出全部 {} 个接口", endpoints.len()))
            .description("勾选这一项即可导出全部接口，不必再逐个勾选"),
    );
    for (i, ep) in endpoints.iter().enumerate() {
        let mut label = format!("{:<6} {}", ep.method, ep.path);
        if !ep.summary.is_empty() {
            label.push_str(" · ");
            label.push_str(&ep.summary);
        }
        let desc = if single_controller {
            ep.handler.clone()
        } else {
            format!("{}#{}", ep.controller, ep.handler)
        };
        items.push(PickItem::new(&i.to_string(), &label).description(&desc));
    }
    let Some(chosen) = host::pick_many(title, &items)? else {
        return Ok(None);
    };
    let mut picked = Vec::new();
    if chosen.iter().any(|key| key == ALL_KEY) {
        picked = endpoints.to_vec();
    } else {
        for key in &chosen {
            if let Ok(i) = key.parse::<usize>() {
                if let Some(ep) = endpoints.get(i) {
                    picked.push(ep.clone());
                }
            }
        }
    }
    Ok(Some(picked))
}

fn pick_single_endpoint(endpoints: &[model::Endpoint]) -> Result<Option<model::Endpoint>, Error> {
    let single_controller = endpoints
        .iter()
        .all(|ep| ep.controller == endpoints[0].controller);
    let items: Vec<PickItem> = endpoints
        .iter()
        .enumerate()
        .map(|(i, ep)| {
            let mut label = format!("{:<6} {}", ep.method, ep.path);
            if !ep.summary.is_empty() {
                label.push_str(" · ");
                label.push_str(&ep.summary);
            }
            let desc = if single_controller {
                ep.handler.clone()
            } else {
                format!("{}#{}", ep.controller, ep.handler)
            };
            PickItem::new(&i.to_string(), &label).description(&desc)
        })
        .collect();
    let Some(chosen) = host::pick("选择接口", &items)? else {
        return Ok(None);
    };
    let ep = chosen
        .parse::<usize>()
        .ok()
        .and_then(|i| endpoints.get(i))
        .cloned();
    Ok(ep)
}

fn load_apifox_options(project: &Project) -> apifox::ImportOptions {
    let root = project.root().unwrap_or_default();
    let ow_key = storage_key(APIFOX_OVERWRITE_KEY_PREFIX, &root);
    let folder_key = storage_key(APIFOX_FOLDER_KEY_PREFIX, &root);
    let overwrite_behavior = store_get(&ow_key)
        .map(|s| s.trim().to_string())
        .filter(|s| {
            matches!(
                s.as_str(),
                "AUTO_MERGE" | "OVERWRITE_EXISTING" | "KEEP_EXISTING" | "CREATE_NEW"
            )
        })
        .unwrap_or_else(|| apifox::OVERWRITE_BEHAVIOUR.to_string());
    let target_folder_id = store_get(&folder_key).and_then(|s| s.trim().parse::<u64>().ok());
    apifox::ImportOptions {
        overwrite_behavior,
        target_folder_id,
    }
}

fn publish_to_apifox(
    project: &Project,
    picked: &[model::Endpoint],
    resolver: &markdown::DtoResolver,
) -> Result<Option<String>, Error> {
    let refs = resolver.resolve(picked);
    let json = openapi::OpenApiWriter { title: "API 文档".into() }.render(picked, &refs);

    let Some(project_id) = resolve_project_id(project)? else {
        return Ok(None);
    };
    if !ensure_token()? {
        return Ok(None);
    }

    let opts = load_apifox_options(project);
    let outcome = apifox::import(&project_id, &json, &opts)?;
    let mut message = format!("已导出 {} 个接口到 Apifox：{}", picked.len(), outcome.summary());
    if !outcome.errors.is_empty() {
        message.push_str("；Apifox 提示：");
        message.push_str(&outcome.errors.join("；"));
        host::notify(NotificationLevel::Warning, TITLE, &message);
    } else {
        host::notify(NotificationLevel::Info, TITLE, &message);
    }
    Ok(Some(message))
}

/// Applies either the user-configured context-path override or the auto-detected
/// `server.servlet.context-path` from `application.yml` / `application.properties`.
fn apply_project_context_path(project: &Project, endpoints: &mut [model::Endpoint]) {
    let root = project.root().unwrap_or_default();
    let cp_key = storage_key(CONTEXT_PATH_KEY_PREFIX, &root);
    let prefix = match store_get(&cp_key) {
        Some(raw) => {
            let v = raw.trim();
            if v.eq_ignore_ascii_case("none") || v == "-" {
                None
            } else if !v.is_empty() {
                normalize_context_path(v)
            } else {
                detect_context_path(project)
            }
        }
        None => detect_context_path(project),
    };
    let Some(prefix) = prefix else {
        return;
    };
    for ep in endpoints.iter_mut() {
        if ep.path == prefix || ep.path.starts_with(&format!("{prefix}/")) {
            continue;
        }
        if ep.path == "/" {
            ep.path = prefix.clone();
        } else {
            ep.path = format!("{prefix}/{}", ep.path.trim_start_matches('/'));
        }
    }
}

fn normalize_context_path(raw: &str) -> Option<String> {
    let cleaned = raw
        .trim()
        .trim_matches('"')
        .trim_matches('\'')
        .trim();
    if cleaned.is_empty() || cleaned == "/" || cleaned.contains("${") {
        return None;
    }
    let trimmed = cleaned.trim_matches('/');
    if trimmed.is_empty() {
        None
    } else {
        Some(format!("/{trimmed}"))
    }
}

fn read_project_rel(project: &Project, root: &str, rel: &str) -> Option<String> {
    if let Ok(text) = project.read_file(rel) {
        return Some(text);
    }
    let trimmed_root = root.trim_end_matches(&['/', '\\'][..]);
    if !trimmed_root.is_empty() {
        let abs = format!("{trimmed_root}/{rel}");
        if let Ok(text) = project.read_file(&abs) {
            return Some(text);
        }
    }
    None
}

fn detect_context_path(project: &Project) -> Option<String> {
    let root = project.root().unwrap_or_default();
    const YAML_FILES: &[&str] = &[
        "src/main/resources/application.yml",
        "src/main/resources/application.yaml",
        "application.yml",
        "application.yaml",
    ];
    for path in YAML_FILES {
        if let Some(text) = read_project_rel(project, &root, path) {
            if let Some(cp) = parse_context_path_yaml(&text) {
                return Some(cp);
            }
        }
    }
    const PROP_FILES: &[&str] = &[
        "src/main/resources/application.properties",
        "application.properties",
    ];
    for path in PROP_FILES {
        if let Some(text) = read_project_rel(project, &root, path) {
            if let Some(cp) = parse_context_path_properties(&text) {
                return Some(cp);
            }
        }
    }
    // Multi-module fallback: look for any non-test, non-build application config.
    for (glob, is_yaml) in [
        ("**/application.yml", true),
        ("**/application.yaml", true),
        ("**/application.properties", false),
    ] {
        if let Ok(found) = project.find_files(glob, 20) {
            for p in found {
                let rel = normalize_path(&relative_to_root(&root, &p));
                if is_excluded_path(&rel) {
                    continue;
                }
                if let Ok(text) = project.read_file(&p) {
                    let cp = if is_yaml {
                        parse_context_path_yaml(&text)
                    } else {
                        parse_context_path_properties(&text)
                    };
                    if cp.is_some() {
                        return cp;
                    }
                }
            }
        }
    }
    None
}

fn parse_context_path_properties(text: &str) -> Option<String> {
    for line in text.lines() {
        let l = line.trim();
        if l.is_empty() || l.starts_with('#') || l.starts_with('!') {
            continue;
        }
        if let Some((k, v)) = l.split_once('=').or_else(|| l.split_once(':')) {
            if k.trim() == "server.servlet.context-path" {
                return normalize_context_path(v);
            }
        }
    }
    None
}

fn parse_context_path_yaml(text: &str) -> Option<String> {
    // Track (indent, key) stack to match nested `server -> servlet -> context-path`
    // as well as dotted keys like `server.servlet.context-path: /api`.
    let mut stack: Vec<(usize, String)> = Vec::new();
    for line in text.lines() {
        let stripped = strip_yaml_comment(line);
        let trimmed = stripped.trim();
        if trimmed.is_empty() || trimmed == "---" || trimmed.starts_with('-') {
            continue;
        }
        let indent = line.chars().take_while(|c| *c == ' ' || *c == '\t').count();
        let Some((k, v)) = trimmed.split_once(':') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();
        while stack.last().map(|(ind, _)| *ind >= indent).unwrap_or(false) {
            stack.pop();
        }
        let full_key = if stack.is_empty() {
            key.to_string()
        } else {
            let prefix: Vec<&str> = stack.iter().map(|(_, s)| s.as_str()).collect();
            format!("{}.{key}", prefix.join("."))
        };
        if !val.is_empty() {
            if full_key == "server.servlet.context-path" {
                return normalize_context_path(val);
            }
        } else {
            stack.push((indent, key.to_string()));
        }
    }
    None
}

fn strip_yaml_comment(line: &str) -> &str {
    let mut in_single = false;
    let mut in_double = false;
    for (idx, c) in line.char_indices() {
        match c {
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            '#' if !in_single && !in_double => return &line[..idx],
            _ => {}
        }
    }
    line
}

std::thread_local! {
    /// Session-scoped fallback cache used only when the host's persistent storage
    /// returns an error (for example Windows UAC ACL errors on `plugins/.data/<id>`).
    static SESSION_STORAGE_FALLBACK: std::cell::RefCell<std::collections::HashMap<String, String>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

/// Builds a storage key within OpenIDEA's 256-byte key limit.
/// Keeps the legacy `{prefix}{root}` format whenever it fits so existing saved
/// settings remain readable, and hashes overly long project roots.
fn storage_key(prefix: &str, root: &str) -> String {
    const SAFE_MAX_BYTES: usize = 240;
    if prefix.len() + root.len() <= SAFE_MAX_BYTES {
        return format!("{prefix}{root}");
    }
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in root.as_bytes() {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{prefix}h:{hash:016x}")
}

fn store_get(key: &str) -> Option<String> {
    match host::storage::get(key) {
        Ok(Some(v)) => {
            SESSION_STORAGE_FALLBACK.with(|c| c.borrow_mut().remove(key));
            Some(v)
        }
        Ok(None) => None,
        Err(_) => SESSION_STORAGE_FALLBACK.with(|c| c.borrow().get(key).cloned()),
    }
}

fn store_set(key: &str, value: &str) -> Result<(), Error> {
    match host::storage::set(key, value) {
        Ok(()) => {
            SESSION_STORAGE_FALLBACK.with(|c| c.borrow_mut().remove(key));
            Ok(())
        }
        Err(e) => {
            SESSION_STORAGE_FALLBACK.with(|c| {
                c.borrow_mut().insert(key.to_string(), value.to_string());
            });
            Err(e)
        }
    }
}

fn store_delete(key: &str) -> Result<(), Error> {
    SESSION_STORAGE_FALLBACK.with(|c| c.borrow_mut().remove(key));
    host::storage::delete(key)
}

/// Reads the per-project Apifox project id from storage, asking once and
/// validating it as a number. `None` means the user dismissed the prompt.
/// If persistent storage fails (e.g. host storage permission error), warns the
/// user, caches the id for the current session, and still proceeds with export.
fn resolve_project_id(project: &Project) -> Result<Option<String>, Error> {
    let root = project.root().unwrap_or_default();
    let key = storage_key(APIFOX_PROJECT_KEY_PREFIX, &root);
    if let Some(saved) = store_get(&key) {
        let saved = saved.trim().to_string();
        if !saved.is_empty() {
            return Ok(Some(saved));
        }
    }
    let Some(answer) = host::input("Apifox 项目 ID（数字，可在 Apifox 项目设置中查看）", None)? else {
        return Ok(None);
    };
    let answer = answer.trim().to_string();
    if answer.is_empty() {
        return Ok(None);
    }
    if !answer.chars().all(|c| c.is_ascii_digit()) {
        return Err("Apifox 项目 ID 必须是数字".into());
    }
    if let Err(e) = store_set(&key, &answer) {
        host::notify(
            NotificationLevel::Warning,
            TITLE,
            &format!("无法持久化保存 Apifox 项目 ID（{e}），本次会话已暂存并将继续导出"),
        );
    }
    Ok(Some(answer))
}

/// Makes sure the access token is in the keychain; asks for it once.
/// Returns `false` when the user dismissed the prompt.
fn ensure_token() -> Result<bool, Error> {
    if host::secret_is_set(APIFOX_SECRET) {
        return Ok(true);
    }
    let Some(answer) = host::input(
        "Apifox 访问令牌（Apifox › 个人设置 › 开放 API 中生成的令牌）",
        None,
    )?
    else {
        return Ok(false);
    };
    let token = answer.trim();
    let token = token.strip_prefix("Bearer ").unwrap_or(token).trim();
    if token.is_empty() {
        return Ok(false);
    }
    host::secret_set(APIFOX_SECRET, token)?;
    Ok(true)
}

/// Scans every .java file: collects controller endpoints and transitively loads
/// referenced DTOs.
fn scan(project: &Project) -> Result<(Vec<model::Endpoint>, markdown::DtoResolver), Error> {
    let root = project.root().unwrap_or_default();
    let files = project.find_files("**/*.java", MAX_FILES)?;
    parse_files(project, &root, &files, None, None)
}

/// Scans only the given project-view selection for controllers, then lazily loads
/// referenced DTOs and API interfaces from the project.
fn scan_selected(
    project: &Project,
    selected: &[String],
) -> Result<(Vec<model::Endpoint>, markdown::DtoResolver), Error> {
    let root = project.root().unwrap_or_default();
    let files = project.find_files("**/*.java", MAX_FILES)?;
    let sels: Vec<String> = selected
        .iter()
        .map(|p| normalize_path(&relative_to_root(&root, p)))
        .filter(|p| !p.is_empty())
        .collect();
    parse_files(project, &root, &files, Some(&sels), None)
}

/// Scans the currently focused editor file (using unsaved live buffer text when
/// `editor.read` is granted) and lazily resolves referenced DTOs from the project.
fn scan_editor_file(
    project: &Project,
    editor: &openidea_plugin::TextEditor,
) -> Result<(Vec<model::Endpoint>, markdown::DtoResolver), Error> {
    let root = project.root().unwrap_or_default();
    let ed_path = editor.path();
    let live_src = editor
        .document()
        .map(|d| d.text)
        .or_else(|_| project.read_file(&ed_path))?;
    let files = project.find_files("**/*.java", MAX_FILES)?;
    let rel = normalize_path(&relative_to_root(&root, &ed_path));
    parse_files(
        project,
        &root,
        &files,
        Some(&[rel]),
        Some((ed_path.as_str(), live_src.as_str())),
    )
}

/// Forward-slash, no leading slash.
fn normalize_path(path: &str) -> String {
    path.replace('\\', "/").trim_start_matches('/').to_string()
}

/// True when `rel` (root-relative .java path) is the selected file or inside
/// the selected folder.
fn matches_selection(rel: &str, sel: &str) -> bool {
    let sel = sel.trim_end_matches('/');
    if sel.to_ascii_lowercase().ends_with(".java") {
        return rel.eq_ignore_ascii_case(sel);
    }
    rel.eq_ignore_ascii_case(sel)
        || rel
            .to_ascii_lowercase()
            .starts_with(&format!("{}/", sel.to_ascii_lowercase()))
}

/// Turns an absolute project path into a root-relative, forward-slash path.
fn relative_to_root(root: &str, path: &str) -> String {
    let root = root.replace('\\', "/");
    let path = path.replace('\\', "/");
    let trimmed_root = root.trim_end_matches('/');
    if !trimmed_root.is_empty() {
        if let Some(rest) = path.strip_prefix(trimmed_root) {
            return rest.trim_start_matches('/').to_string();
        }
    }
    path.trim_start_matches('/').to_string()
}

/// True when a root-relative path belongs to a build output, VCS, or test directory.
fn is_excluded_path(rel: &str) -> bool {
    let lower = rel.to_ascii_lowercase();
    if lower.starts_with("src/test/") || lower.contains("/src/test/") {
        return true;
    }
    for seg in lower.split('/') {
        if matches!(
            seg,
            "target" | "build" | "out" | ".git" | ".gradle" | ".idea" | "node_modules"
        ) {
            return true;
        }
    }
    false
}

/// Fast substring pre-check before full parsing during whole-project scans:
/// every controller recognized by `spring::is_controller` carries `@RestController`,
/// `@Controller`, or `@RequestMapping`.
fn might_be_controller(src: &str) -> bool {
    src.contains("Controller") || src.contains("RequestMapping")
}

/// File stem (without `.java`) for a path, e.g. `.../UserDto.java` -> `"UserDto"`.
fn file_stem(path: &str) -> Option<String> {
    let file = path.replace('\\', "/");
    let base = file.rsplit('/').next()?;
    let stem = base.strip_suffix(".java")?;
    if stem.is_empty() {
        None
    } else {
        Some(stem.to_string())
    }
}

/// Picks the best candidate file paths from `stem_to_paths` for `(type_name, pkg, imports)`.
fn candidate_paths_for_type<'a>(
    stem_to_paths: &'a BTreeMap<String, Vec<String>>,
    type_name: &str,
    pkg: &str,
    imports: &[String],
) -> Vec<&'a String> {
    let mut suffixes: Vec<String> = Vec::new();
    // 1. Explicit import (`import com.example.dto.UserDto;` or nested `Outer.Inner`)
    for imp in imports {
        if imp.ends_with(".*") {
            continue;
        }
        if imp.rsplit('.').next() == Some(type_name) {
            suffixes.push(format!("{}.java", imp.replace('.', "/")));
            if let Some((parent, _)) = imp.rsplit_once('.') {
                suffixes.push(format!("{}.java", parent.replace('.', "/")));
            }
        }
    }
    // 2. Same package
    if !pkg.is_empty() {
        suffixes.push(format!("{}/{}.java", pkg.replace('.', "/"), type_name));
    }
    // 3. Wildcard imports
    for imp in imports {
        if let Some(wpkg) = imp.strip_suffix(".*") {
            suffixes.push(format!("{}/{}.java", wpkg.replace('.', "/"), type_name));
        }
    }

    let mut matched: Vec<&'a String> = Vec::new();
    // Check direct stem first
    if let Some(paths) = stem_to_paths.get(type_name) {
        if paths.len() == 1 {
            return vec![&paths[0]];
        }
        for suf in &suffixes {
            for p in paths {
                let norm = p.replace('\\', "/");
                if norm.ends_with(suf.as_str()) && !matched.contains(&p) {
                    matched.push(p);
                }
            }
        }
        if !matched.is_empty() {
            return matched;
        }
        return paths.iter().collect();
    }

    // Nested class import fallback (`import com.example.Outer.Inner;` -> load `Outer.java`)
    for imp in imports {
        if !imp.ends_with(".*") && imp.rsplit('.').next() == Some(type_name) {
            if let Some((parent, _)) = imp.rsplit_once('.') {
                if let Some(outer_name) = parent.rsplit('.').next() {
                    if let Some(paths) = stem_to_paths.get(outer_name) {
                        for p in paths {
                            if !matched.contains(&p) {
                                matched.push(p);
                            }
                        }
                    }
                }
            }
        }
    }
    matched
}

fn parse_files(
    project: &Project,
    root: &str,
    files: &[String],
    only: Option<&[String]>,
    live_override: Option<(&str, &str)>,
) -> Result<(Vec<model::Endpoint>, markdown::DtoResolver), Error> {
    let task = host::begin_task("扫描 Spring Controller", false);
    let mut resolver = markdown::DtoResolver::new();
    let mut controllers: Vec<java::JavaClass> = Vec::new();
    let mut loaded_paths: BTreeSet<String> = BTreeSet::new();

    // Index all eligible `.java` files by stem without reading their contents.
    let mut stem_to_paths: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut controller_candidates: Vec<String> = Vec::new();
    for path in files {
        let rel = normalize_path(&relative_to_root(root, path));
        let selected_match = only
            .map(|sels| sels.iter().any(|s| matches_selection(&rel, s)))
            .unwrap_or(false);
        if !selected_match && is_excluded_path(&rel) {
            continue;
        }
        if let Some(stem) = file_stem(&rel) {
            stem_to_paths.entry(stem).or_default().push(path.clone());
        }
        if only.is_none() || selected_match {
            controller_candidates.push(path.clone());
        }
    }
    // If an active editor buffer is not yet present in `find_files`, still parse it directly.
    if let Some((override_path, _)) = live_override {
        let ov_rel = normalize_path(&relative_to_root(root, override_path));
        let already = controller_candidates
            .iter()
            .any(|p| normalize_path(&relative_to_root(root, p)).eq_ignore_ascii_case(&ov_rel));
        if !already {
            controller_candidates.push(override_path.to_string());
        }
    }

    // Phase 1: parse candidate controller files (only selected files when right-clicked,
    // or fast-filtered files when scanning the whole project).
    let total = controller_candidates.len() as u32;
    let ov_rel = live_override.map(|(p, _)| normalize_path(&relative_to_root(root, p)));
    for (i, path) in controller_candidates.iter().enumerate() {
        if task.is_cancelled() {
            return Err(Error::Cancelled);
        }
        if i % 50 == 0 {
            task.report(i as u32, Some(total), Some(path.as_str()));
        }
        let src = if let (Some(target_rel), Some((_, live_text))) = (&ov_rel, live_override) {
            if normalize_path(&relative_to_root(root, path)).eq_ignore_ascii_case(target_rel) {
                live_text.to_string()
            } else {
                match project.read_file(path) {
                    Ok(s) => s,
                    Err(_) => continue,
                }
            }
        } else {
            match project.read_file(path) {
                Ok(s) => s,
                Err(_) => continue,
            }
        };
        if only.is_none() && !might_be_controller(&src) {
            continue;
        }
        loaded_paths.insert(path.clone());
        let parsed = java::JavaFile::parse(&src);
        for cls in parsed.classes {
            if spring::is_controller(&cls) {
                controllers.push(cls.clone());
            }
            resolver.add_class(cls);
        }
    }

    if controllers.is_empty() {
        return Ok((Vec::new(), resolver));
    }

    // Phase 1.5: lazily load interfaces implemented by controllers (for `implements XxxApi`).
    let mut iface_queue: Vec<(String, String, Vec<String>)> = Vec::new();
    for cls in &controllers {
        for iface in &cls.interfaces {
            let mut names = Vec::new();
            markdown::collect_type_names(iface, &mut names);
            for n in names {
                iface_queue.push((n, cls.package.clone(), cls.imports.clone()));
            }
        }
    }
    let mut iface_seen: BTreeSet<(String, String)> = BTreeSet::new();
    while let Some((name, pkg, imports)) = iface_queue.pop() {
        if !iface_seen.insert((pkg.clone(), name.clone())) {
            continue;
        }
        for p in candidate_paths_for_type(&stem_to_paths, &name, &pkg, &imports) {
            if !loaded_paths.insert(p.clone()) {
                continue;
            }
            if let Ok(src) = project.read_file(p) {
                let parsed = java::JavaFile::parse(&src);
                for cls in parsed.classes {
                    for parent in &cls.interfaces {
                        let mut names = Vec::new();
                        markdown::collect_type_names(parent, &mut names);
                        for pn in names {
                            iface_queue.push((pn, cls.package.clone(), cls.imports.clone()));
                        }
                    }
                    resolver.add_class(cls);
                }
            }
        }
    }

    let mut endpoints = Vec::new();
    for cls in &controllers {
        endpoints.extend(spring::parse_controller_endpoints(cls, &resolver));
    }

    // Phase 2: transitively lazy-load only the DTO / enum / superclass files referenced
    // by the discovered endpoints.
    let mut type_queue: Vec<(String, String, Vec<String>)> = Vec::new();
    for ep in &endpoints {
        let mut names = Vec::new();
        if let Some(b) = &ep.request_body {
            markdown::collect_type_names(b, &mut names);
        }
        if let Some(w) = &ep.response_envelope {
            names.push(w.clone());
        }
        if let Some(r) = &ep.response {
            markdown::collect_type_names(r, &mut names);
        }
        for p in &ep.params {
            if !spring::is_framework_type(&p.java_type) {
                markdown::collect_type_names(&p.java_type, &mut names);
            }
        }
        for n in names {
            type_queue.push((n, ep.package.clone(), ep.imports.clone()));
        }
    }

    let mut visited_types: BTreeSet<(String, String)> = BTreeSet::new();
    while let Some((name, pkg, imports)) = type_queue.pop() {
        if task.is_cancelled() {
            return Err(Error::Cancelled);
        }
        if !visited_types.insert((pkg.clone(), name.clone())) {
            continue;
        }
        for p in candidate_paths_for_type(&stem_to_paths, &name, &pkg, &imports) {
            if !loaded_paths.insert(p.clone()) {
                continue;
            }
            if let Ok(src) = project.read_file(p) {
                let parsed = java::JavaFile::parse(&src);
                for cls in parsed.classes {
                    enqueue_class_deps(&cls, &mut type_queue);
                    resolver.add_class(cls);
                }
            }
        }
        if let Some(cls) = resolver.resolve_class(&name, &pkg, &imports).cloned() {
            enqueue_class_deps(&cls, &mut type_queue);
        }
    }

    Ok((endpoints, resolver))
}

fn enqueue_class_deps(cls: &java::JavaClass, queue: &mut Vec<(String, String, Vec<String>)>) {
    let mut names = Vec::new();
    if let Some(sup) = &cls.superclass {
        markdown::collect_type_names(sup, &mut names);
    }
    for f in &cls.fields {
        if !f.is_static {
            markdown::collect_type_names(&f.java_type, &mut names);
        }
    }
    for n in names {
        queue.push((n, cls.package.clone(), cls.imports.clone()));
    }
}

register_plugin!(Main);

#[cfg(test)]
mod tests {
    use super::*;
    use openidea_plugin::mock::MockHost;
    use openidea_plugin::HttpResponse;

    const CONTROLLER: &str = r#"
package com.example.web;

/** 用户管理接口 */
@RestController
@RequestMapping("/api/users")
public class UserController {
    /** 分页查询用户 */
    @GetMapping("/page")
    public Result<PageResult<UserDto>> page(@RequestParam String keyword,
                                            @RequestParam(defaultValue = "1") int page) {
        return null;
    }

    /** 按 ID 查询用户 */
    @GetMapping("/{id}")
    public Result<UserDto> detail(@PathVariable Long id) {
        return null;
    }
}
"#;

    const DTO: &str = r#"
package com.example.web;

/** 用户传输对象 */
public class UserDto {
    /** 用户名 */
    private String username;
    /** 年龄 */
    private Integer age;
}
"#;

    const CAPS: &[&str] = &[
        "project.read",
        "project.write",
        "editor.read",
        "clipboard",
        "storage",
        "secrets",
        "net:api.apifox.com",
    ];

    fn project_host() -> MockHost {
        let host = MockHost::install().with_capabilities(CAPS);
        host.declare_secret(APIFOX_SECRET);
        host.add_file("/project/src/main/java/com/example/web/UserController.java", CONTROLLER);
        host.add_file("/project/src/main/java/com/example/web/UserDto.java", DTO);
        host
    }

    #[test]
    fn exports_markdown_and_openapi() {
        let host = project_host();
        let mut plugin = Main;

        let msg = plugin
            .run_command("export-openapi", &host.invocation(), None)
            .expect("openapi export should succeed")
            .expect("should report what it wrote");
        assert!(msg.contains("2"), "unexpected message: {msg}");
        let json = written(OPENAPI_PATH);
        let doc: serde_json::Value = serde_json::from_str(&json).expect("valid JSON");
        assert_eq!(doc["openapi"], "3.0.3");
        assert!(doc["paths"].get("/api/users/page").is_some());
        assert!(doc["paths"].get("/api/users/{id}").is_some());
        assert!(doc["components"]["schemas"]["UserDto"].is_object());

        let md = plugin
            .run_command("export-markdown", &host.invocation(), None)
            .expect("markdown export should succeed");
        assert!(md.is_some());
        let text = written(MARKDOWN_PATH);
        assert!(text.contains("分页查询用户"), "javadoc summary missing:\n{text}");
        assert!(text.contains("用户名"), "DTO field comment missing:\n{text}");
    }

    #[test]
    fn optional_request_body_and_multiline_markdown_cells() {
        let host = MockHost::install().with_capabilities(CAPS);
        host.add_file(
            "/project/src/main/java/com/example/web/OptController.java",
            r#"
package com.example.web;

@RestController
@RequestMapping("/api/opt/")
public class OptController {
    /**
     * 更新配置
     * 传空表示重置
     */
    @PostMapping("/update")
    public void update(@RequestBody(required = false) OptDto dto) {}
}

public class OptDto {
    /**
     * 状态
     * 0|禁用 1|启用
     */
    private Integer status;
}
"#,
        );
        Main.run_command("export-openapi", &host.invocation(), None)
            .expect("openapi export should succeed");
        let doc: serde_json::Value =
            serde_json::from_str(&written(OPENAPI_PATH)).expect("valid JSON");
        let op = &doc["paths"]["/api/opt/update"]["post"];
        assert_eq!(op["summary"], "更新配置");
        assert_eq!(op["description"], "传空表示重置");
        assert_eq!(op["requestBody"]["required"], false);

        Main.run_command("export-markdown", &host.invocation(), None)
            .expect("markdown export should succeed");
        let md = written(MARKDOWN_PATH);
        assert!(
            md.contains("状态<br>0\\|禁用 1\\|启用"),
            "multiline / pipe cell should be escaped:\n{md}"
        );
    }

    #[test]
    fn dto_inheritance_generic_instantiation_custom_envelope_and_reactive() {
        let host = MockHost::install().with_capabilities(CAPS);
        host.add_file(
            "/project/src/main/java/com/example/common/BaseEntity.java",
            r#"
package com.example.common;

public class BaseEntity {
    /** 主键ID */
    private Long id;
    /** 创建时间 */
    private LocalDateTime createTime;
}
"#,
        );
        host.add_file(
            "/project/src/main/java/com/example/common/PageResult.java",
            r#"
package com.example.common;

import java.util.List;

/** 分页包装 */
public class PageResult<T> {
    /** 总数 */
    private Long total;
    /** 数据列表 */
    private List<T> records;
}
"#,
        );
        host.add_file(
            "/project/src/main/java/com/example/common/ApiResult.java",
            r#"
package com.example.common;

public class ApiResult<T> {
    /** 状态码 */
    private int code;
    /** 业务数据 */
    private T result;
}
"#,
        );
        host.add_file(
            "/project/src/main/java/com/example/user/UserVo.java",
            r#"
package com.example.user;

import com.example.common.BaseEntity;

/** 用户视图 */
public class UserVo extends BaseEntity {
    /** 用户名 */
    private String username;
    @JsonIgnore
    private String password;
    @Schema(hidden = true)
    private String internalSecret;
}
"#,
        );
        host.add_file(
            "/project/src/main/java/com/example/user/UserController.java",
            r#"
package com.example.user;

import com.example.common.ApiResult;
import com.example.common.PageResult;

@RestController
@RequestMapping("/api/users")
public class UserController {
    /** 分页查询 */
    @GetMapping("/page")
    public Mono<ApiResult<PageResult<UserVo>>> page() { return null; }

    /** 流式列表 */
    @GetMapping("/stream")
    public Flux<UserVo> stream() { return null; }
}
"#,
        );

        Main.run_command("export-openapi", &host.invocation(), None)
            .expect("openapi export should succeed");
        let doc: serde_json::Value =
            serde_json::from_str(&written(OPENAPI_PATH)).expect("valid JSON");

        // Custom envelope uses `result` (its T field), not hardcoded `data`.
        let page_resp = &doc["paths"]["/api/users/page"]["get"]["responses"]["200"]["content"]
            ["application/json"]["schema"];
        assert_eq!(
            page_resp["properties"]["result"]["$ref"],
            "#/components/schemas/PageResult_UserVo"
        );
        assert!(page_resp["properties"].get("data").is_none());

        // Generic DTO instantiated with concrete `UserVo`.
        let pr = &doc["components"]["schemas"]["PageResult_UserVo"];
        assert_eq!(
            pr["properties"]["records"]["items"]["$ref"],
            "#/components/schemas/UserVo"
        );

        // Inherited fields present; @JsonIgnore and @Schema(hidden=true) excluded.
        let user_props = doc["components"]["schemas"]["UserVo"]["properties"]
            .as_object()
            .expect("UserVo props");
        assert!(user_props.contains_key("username"));
        assert!(user_props.contains_key("id"));
        assert!(user_props.contains_key("createTime"));
        assert!(!user_props.contains_key("password"));
        assert!(!user_props.contains_key("internalSecret"));

        // Flux<UserVo> unwraps to array of UserVo.
        let stream_resp = &doc["paths"]["/api/users/stream"]["get"]["responses"]["200"]["content"]
            ["application/json"]["schema"];
        assert_eq!(stream_resp["type"], "array");
        assert_eq!(stream_resp["items"]["$ref"], "#/components/schemas/UserVo");
    }

    #[test]
    fn record_enum_and_typed_map_schemas() {
        let host = MockHost::install().with_capabilities(CAPS);
        host.add_file(
            "/project/src/main/java/com/example/UserStatus.java",
            r#"
package com.example;

/** 用户状态 */
public enum UserStatus {
    /** 启用 */
    ACTIVE(1),
    DISABLED(0); // 禁用
    private final int code;
}
"#,
        );
        host.add_file(
            "/project/src/main/java/com/example/CreateUserReq.java",
            r#"
package com.example;

import java.util.Map;

/**
 * 创建用户请求
 * @param username 用户名
 */
public record CreateUserReq(
    @NotBlank String username,
    /** 状态 */ UserStatus status,
    Map<String, Integer> scores
) {}
"#,
        );
        host.add_file(
            "/project/src/main/java/com/example/UserController.java",
            r#"
package com.example;

@RestController
@RequestMapping("/api/users")
public class UserController {
    @PostMapping
    public void create(@RequestBody CreateUserReq req) {}
}
"#,
        );

        Main.run_command("export-openapi", &host.invocation(), None)
            .expect("openapi export should succeed");
        let doc: serde_json::Value =
            serde_json::from_str(&written(OPENAPI_PATH)).expect("valid JSON");

        let req_sc = &doc["components"]["schemas"]["CreateUserReq"];
        assert_eq!(req_sc["properties"]["username"]["description"], "用户名");
        assert_eq!(req_sc["required"], serde_json::json!(["username"]));
        assert_eq!(
            req_sc["properties"]["status"]["$ref"],
            "#/components/schemas/UserStatus"
        );
        assert_eq!(
            req_sc["properties"]["scores"]["additionalProperties"]["type"],
            "integer"
        );

        let enum_sc = &doc["components"]["schemas"]["UserStatus"];
        assert_eq!(enum_sc["type"], "string");
        assert_eq!(enum_sc["enum"], serde_json::json!(["ACTIVE", "DISABLED"]));
        let edesc = enum_sc["description"].as_str().unwrap_or("");
        assert!(edesc.contains("ACTIVE: 启用"), "enum desc: {edesc}");
        assert!(edesc.contains("DISABLED: 禁用"), "enum desc: {edesc}");

        Main.run_command("export-markdown", &host.invocation(), None)
            .expect("markdown export should succeed");
        let md = written(MARKDOWN_PATH);
        assert!(md.contains("**UserStatus 枚举**"), "enum table missing:\n{md}");
    }

    #[test]
    fn multipart_cookie_pageable_multipath_and_hidden_filtering() {
        let host = MockHost::install().with_capabilities(CAPS);
        host.add_file(
            "/project/src/main/java/com/example/UploadMeta.java",
            r#"
package com.example;
public class UploadMeta {
    /** 标签 */
    private String tag;
}
"#,
        );
        host.add_file(
            "/project/src/main/java/com/example/FileController.java",
            r#"
package com.example;

@RestController
@RequestMapping("/api/files")
public class FileController {
    /** 上传文件 */
    @PostMapping("/upload")
    public void upload(
        @RequestPart("file") MultipartFile file,
        @RequestPart(value = "meta", required = false) UploadMeta meta,
        @CookieValue("SESSION") String session,
        @AuthenticationPrincipal UserDetails currentUser,
        Authentication auth
    ) {}

    /** 查询文件 */
    @GetMapping({"/list", "/search"})
    public void list(Pageable pageable) {}

    @Hidden
    @GetMapping("/internal")
    public void secret() {}
}

@Hidden
@RestController
@RequestMapping("/api/hidden")
class HiddenController {
    @GetMapping("/ping")
    public String ping() { return "no"; }
}
"#,
        );

        Main.run_command("export-openapi", &host.invocation(), None)
            .expect("openapi export should succeed");
        let doc: serde_json::Value =
            serde_json::from_str(&written(OPENAPI_PATH)).expect("valid JSON");

        // Hidden method and hidden controller are excluded.
        assert!(doc["paths"].get("/api/files/internal").is_none());
        assert!(doc["paths"].get("/api/hidden/ping").is_none());

        // Multipart upload becomes multipart/form-data requestBody; Cookie is in: cookie; auth params filtered.
        let upload = &doc["paths"]["/api/files/upload"]["post"];
        let mp = &upload["requestBody"]["content"]["multipart/form-data"]["schema"];
        assert_eq!(mp["properties"]["file"]["format"], "binary");
        assert_eq!(
            mp["properties"]["meta"]["$ref"],
            "#/components/schemas/UploadMeta"
        );
        assert_eq!(mp["required"], serde_json::json!(["file"]));
        let params = upload["parameters"].as_array().expect("params");
        assert_eq!(params.len(), 1);
        assert_eq!(params[0]["name"], "SESSION");
        assert_eq!(params[0]["in"], "cookie");

        // Multi-path produces both paths with distinct operationIds and expanded Pageable query params.
        let list_op = &doc["paths"]["/api/files/list"]["get"];
        let search_op = &doc["paths"]["/api/files/search"]["get"];
        assert_ne!(list_op["operationId"], search_op["operationId"]);
        let pnames: Vec<&str> = list_op["parameters"]
            .as_array()
            .expect("pageable params")
            .iter()
            .filter_map(|p| p["name"].as_str())
            .collect();
        assert_eq!(pnames, vec!["page", "size", "sort"]);
    }

    #[test]
    fn same_name_dtos_disambiguated_by_package_and_imports() {
        let host = MockHost::install().with_capabilities(CAPS);
        host.add_file(
            "/project/src/main/java/com/example/order/CreateReq.java",
            r#"
package com.example.order;
public class CreateReq {
    /** 订单号 */
    private String orderNo;
}
"#,
        );
        host.add_file(
            "/project/src/main/java/com/example/user/CreateReq.java",
            r#"
package com.example.user;
public class CreateReq {
    /** 用户名 */
    private String username;
}
"#,
        );
        host.add_file(
            "/project/src/main/java/com/example/order/OrderController.java",
            r#"
package com.example.order;
@RestController
@RequestMapping("/api/orders")
public class OrderController {
    @PostMapping
    public void create(@RequestBody CreateReq req) {}
}
"#,
        );
        host.add_file(
            "/project/src/main/java/com/example/user/UserController.java",
            r#"
package com.example.user;
@RestController
@RequestMapping("/api/users")
public class UserController {
    @PostMapping
    public void create(@RequestBody CreateReq req) {}
}
"#,
        );

        Main.run_command("export-openapi", &host.invocation(), None)
            .expect("openapi export should succeed");
        let doc: serde_json::Value =
            serde_json::from_str(&written(OPENAPI_PATH)).expect("valid JSON");

        let order_ref = doc["paths"]["/api/orders"]["post"]["requestBody"]["content"]
            ["application/json"]["schema"]["$ref"]
            .as_str()
            .expect("order ref");
        let user_ref = doc["paths"]["/api/users"]["post"]["requestBody"]["content"]
            ["application/json"]["schema"]["$ref"]
            .as_str()
            .expect("user ref");
        assert_ne!(order_ref, user_ref, "same-name DTOs in different packages must not collide");

        let order_key = order_ref.rsplit('/').next().unwrap();
        let user_key = user_ref.rsplit('/').next().unwrap();
        assert!(doc["components"]["schemas"][order_key]["properties"].get("orderNo").is_some());
        assert!(doc["components"]["schemas"][user_key]["properties"].get("username").is_some());
    }

    #[test]
    fn controller_implements_api_interface_and_spring_data_page() {
        let host = MockHost::install().with_capabilities(CAPS);
        host.add_file(
            "/project/src/main/java/com/example/ItemVo.java",
            r#"
package com.example;
public class ItemVo {
    private String title;
}
"#,
        );
        host.add_file(
            "/project/src/main/java/com/example/ItemApi.java",
            r#"
package com.example;

import org.springframework.data.domain.Page;

/** 商品接口 */
@RequestMapping("/api/items")
public interface ItemApi {
    /** 分页查询商品 */
    @GetMapping("/list")
    Page<ItemVo> list(@RequestParam("kw") String keyword);
}
"#,
        );
        host.add_file(
            "/project/src/main/java/com/example/ItemController.java",
            r#"
package com.example;

import org.springframework.data.domain.Page;

@RestController
public class ItemController implements ItemApi {
    @Override
    public Page<ItemVo> list(String keyword) {
        return null;
    }
}
"#,
        );

        Main.run_command("export-openapi", &host.invocation(), None)
            .expect("openapi export should succeed");
        let doc: serde_json::Value =
            serde_json::from_str(&written(OPENAPI_PATH)).expect("valid JSON");

        let op = &doc["paths"]["/api/items/list"]["get"];
        assert_eq!(op["summary"], "分页查询商品");
        assert_eq!(op["parameters"][0]["name"], "kw");
        let resp = &op["responses"]["200"]["content"]["application/json"]["schema"];
        assert!(resp["properties"].get("content").is_some());
        assert!(resp["properties"].get("totalElements").is_some());
        assert_eq!(
            resp["properties"]["content"]["items"]["$ref"],
            "#/components/schemas/ItemVo"
        );
    }

    #[test]
    fn excludes_test_and_build_directories_from_scan() {
        let host = MockHost::install().with_capabilities(CAPS);
        host.add_file(
            "/project/src/main/java/com/example/RealController.java",
            r#"
package com.example;
@RestController
public class RealController {
    @GetMapping("/real")
    public String real() { return "ok"; }
}
"#,
        );
        host.add_file(
            "/project/src/test/java/com/example/TestController.java",
            r#"
package com.example;
@RestController
public class TestController {
    @GetMapping("/from-test")
    public String testOnly() { return "no"; }
}
"#,
        );
        host.add_file(
            "/project/target/generated-sources/com/example/GenController.java",
            r#"
package com.example;
@RestController
public class GenController {
    @GetMapping("/from-target")
    public String gen() { return "no"; }
}
"#,
        );

        Main.run_command("export-openapi", &host.invocation(), None)
            .expect("openapi export should succeed");
        let doc: serde_json::Value =
            serde_json::from_str(&written(OPENAPI_PATH)).expect("valid JSON");
        let paths = doc["paths"].as_object().expect("paths");
        assert_eq!(paths.len(), 1);
        assert!(paths.contains_key("/real"));
    }

    #[test]
    fn multi_verb_mapping_exports_every_http_method() {
        let host = MockHost::install().with_capabilities(CAPS);
        host.add_file(
            "/project/src/main/java/com/example/web/BothController.java",
            r#"
package com.example.web;

@RestController
public class BothController {
    /** 同时支持 GET 和 POST */
    @RequestMapping(value = "/users", method = {RequestMethod.GET, RequestMethod.POST})
    public String both() { return "ok"; }
}
"#,
        );
        Main.run_command("export-openapi", &host.invocation(), None)
            .expect("openapi export should succeed");

        let doc: serde_json::Value =
            serde_json::from_str(&written(OPENAPI_PATH)).expect("valid JSON");
        let users = doc["paths"].get("/users").expect("/users should be present");
        assert!(users.get("get").is_some(), "GET /users missing: {users}");
        assert!(users.get("post").is_some(), "POST /users missing: {users}");
        assert_ne!(
            users["get"]["operationId"], users["post"]["operationId"],
            "operationId must stay unique per operation: {users}"
        );

        Main.run_command("export-markdown", &host.invocation(), None)
            .expect("markdown export should succeed");
        let md = written(MARKDOWN_PATH);
        assert!(md.contains("GET /users"), "GET /users missing from markdown:\n{md}");
        assert!(md.contains("POST /users"), "POST /users missing from markdown:\n{md}");
    }

    #[test]
    fn no_project_is_a_friendly_error() {
        let host = MockHost::install().with_capabilities(CAPS);
        host.set_project_root(None);
        let err = Main
            .run_command("export-openapi", &host.invocation(), None)
            .expect_err("no project should fail");
        assert!(format!("{err}").contains("请先打开"), "unexpected error: {err}");
    }

    #[test]
    fn export_apifox_imports_only_selected_endpoints() {
        let host = project_host();
        host.add_file("/project/src/main/java/com/example/web/OtherController.java", "");
        // pick_many -> project id -> token, in call order.
        host.answer_next_prompt(Some(&["1"]));
        host.answer_next_prompt(Some(&["12345"]));
        host.answer_next_prompt(Some(&["tok-abc"]));
        host.on_fetch(|_req| {
            Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: r#"{"data":{"counters":{"endpointCreated":1,"endpointUpdated":0,"endpointFailed":0,"endpointIgnored":0},"errors":[]}}"#.as_bytes().to_vec(),
            })
        });

        let msg = Main
            .run_command("export-apifox", &host.invocation(), None)
            .expect("apifox export should succeed")
            .expect("should report a summary");
        assert!(msg.contains("已导出 1 个接口"), "unexpected message: {msg}");
        assert!(msg.contains("新增 1 个接口"), "unexpected message: {msg}");

        let requests = host.requests();
        assert_eq!(requests.len(), 1);
        let req = &requests[0];
        assert_eq!(
            req.url,
            "https://api.apifox.com/v1/projects/12345/import-openapi?locale=zh-CN"
        );
        let header = |name: &str| {
            req.headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.as_str())
        };
        assert_eq!(header("X-Apifox-Api-Version"), Some("2024-03-28"));
        assert_eq!(header("Authorization"), Some("Bearer tok-abc"));

        let body: serde_json::Value =
            serde_json::from_slice(req.body.as_ref().expect("body")).expect("valid body JSON");
        assert_eq!(body["options"]["endpointOverwriteBehavior"], "AUTO_MERGE");
        // `input` is the OpenAPI document as a string: only the ticked endpoint.
        let input: serde_json::Value =
            serde_json::from_str(body["input"].as_str().expect("input is a string")).expect("input JSON");
        let paths = input["paths"].as_object().expect("paths object");
        assert_eq!(paths.len(), 1, "only the selected endpoint should be exported");
        assert!(paths.contains_key("/api/users/{id}"));

        // Choices are remembered for next time.
        assert_eq!(
            host.storage().get("apifox.project_id:/project").map(String::as_str),
            Some("12345")
        );
    }

    #[test]
    fn export_apifox_select_all_exports_every_endpoint() {
        let host = project_host();
        host.answer_next_prompt(Some(&["all"])); // 全选
        host.answer_next_prompt(Some(&["777"]));
        host.answer_next_prompt(Some(&["tok-all"]));
        host.on_fetch(|_req| {
            Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: r#"{"data":{"counters":{"endpointCreated":2,"endpointUpdated":0,"endpointFailed":0,"endpointIgnored":0},"errors":[]}}"#.as_bytes().to_vec(),
            })
        });

        let msg = Main
            .run_command("export-apifox", &host.invocation(), None)
            .expect("should succeed")
            .expect("summary");
        assert!(msg.contains("已导出 2 个接口"), "unexpected message: {msg}");

        let requests = host.requests();
        let body: serde_json::Value =
            serde_json::from_slice(requests[0].body.as_ref().expect("body")).expect("valid JSON");
        let input: serde_json::Value =
            serde_json::from_str(body["input"].as_str().expect("input")).expect("input JSON");
        assert_eq!(input["paths"].as_object().expect("paths").len(), 2);
    }

    #[test]
    fn export_apifox_reuses_saved_settings_and_cancel_stops_it() {
        let host = project_host();
        host.set_secret(APIFOX_SECRET, "saved-token");
        host::storage::set("apifox.project_id:/project", "999").unwrap();
        host.answer_next_prompt(Some(&["0"]));
        host.on_fetch(|_req| {
            Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: r#"{"data":{"counters":{"endpointCreated":1,"endpointUpdated":0,"endpointFailed":0,"endpointIgnored":0},"errors":[]}}"#.as_bytes().to_vec(),
            })
        });
        Main
            .run_command("export-apifox", &host.invocation(), None)
            .expect("should succeed")
            .expect("summary");
        let requests = host.requests();
        assert_eq!(requests[0].url, "https://api.apifox.com/v1/projects/999/import-openapi?locale=zh-CN");

        // Dismissing the endpoint picker must not send anything.
        let host = project_host();
        host.answer_next_prompt(None);
        let result = Main
            .run_command("export-apifox", &host.invocation(), None)
            .expect("dismiss is not an error");
        assert!(result.is_none());
        assert!(host.requests().is_empty());
    }

    #[test]
    fn export_apifox_reports_apifox_errors_as_warning() {
        let host = project_host();
        host.set_secret(APIFOX_SECRET, "tok");
        host::storage::set("apifox.project_id:/project", "1").unwrap();
        host.answer_next_prompt(Some(&["0"]));
        host.on_fetch(|_req| {
            Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: r#"{"data":{"counters":{"endpointCreated":0,"endpointUpdated":0,"endpointFailed":1,"endpointIgnored":0},"errors":[{"message":"路径无效","code":"422"}]}}"#.as_bytes().to_vec(),
            })
        });
        let msg = Main
            .run_command("export-apifox", &host.invocation(), None)
            .expect("partial failure is still Ok")
            .expect("summary");
        assert!(msg.contains("失败 1 个"), "unexpected message: {msg}");
        assert!(msg.contains("路径无效"), "unexpected message: {msg}");
    }

    #[test]
    fn configure_apifox_updates_project_id_and_token() {
        let host = project_host();
        host::storage::set("apifox.project_id:/project", "111").unwrap();
        host.set_secret(APIFOX_SECRET, "old-token");
        host.answer_next_prompt(Some(&["222"])); // project id
        host.answer_next_prompt(Some(&["yes"])); // replace token?
        host.answer_next_prompt(Some(&["tok-new"])); // token

        let msg = Main
            .run_command("configure-apifox", &host.invocation(), None)
            .expect("configure should succeed")
            .expect("should report what changed");
        assert!(msg.contains("项目 ID 已设为 222"), "unexpected message: {msg}");
        assert!(msg.contains("访问令牌已更新"), "unexpected message: {msg}");
        assert_eq!(
            host.storage().get("apifox.project_id:/project").map(String::as_str),
            Some("222")
        );
    }

    #[test]
    fn configure_apifox_can_clear_saved_project_id() {
        let host = project_host();
        host::storage::set("apifox.project_id:/project", "111").unwrap();
        host.set_secret(APIFOX_SECRET, "keep-me");
        host.answer_next_prompt(Some(&[""])); // clear the id
        host.answer_next_prompt(None); // do not touch the token

        let msg = Main
            .run_command("configure-apifox", &host.invocation(), None)
            .expect("configure should succeed")
            .expect("should report what changed");
        assert!(msg.contains("已删除项目 ID"), "unexpected message: {msg}");
        assert!(!host.storage().contains_key("apifox.project_id:/project"));
        assert!(host::secret_is_set(APIFOX_SECRET), "token must be left alone");
    }

    #[test]
    fn configure_apifox_can_delete_the_token() {
        let host = project_host();
        host::storage::set("apifox.project_id:/project", "111").unwrap();
        host.set_secret(APIFOX_SECRET, "old-token");
        host.answer_next_prompt(Some(&["111"])); // unchanged id
        host.answer_next_prompt(Some(&["yes"]));
        host.answer_next_prompt(Some(&[""])); // empty token = delete

        let msg = Main
            .run_command("configure-apifox", &host.invocation(), None)
            .expect("configure should succeed")
            .expect("should report what changed");
        assert!(msg.contains("已删除访问令牌"), "unexpected message: {msg}");
        assert!(!host::secret_is_set(APIFOX_SECRET), "token should be gone");
    }

    #[test]
    fn manifest_declares_the_project_view_menu() {
        let toml = include_str!("../plugin.toml");
        assert!(toml.contains("menu = \"projectView.context\""));
        assert!(toml.contains("menu = \"editor.context\""));
        assert!(toml.contains("when = \"editorLang == java\""));
        assert!(toml.contains("\"editor.read\""));
        assert!(toml.contains("\"clipboard\""));
        assert!(toml.contains("net:api.apifox.com"));
        assert!(toml.contains("name = \"apifox_token\""));
        // Every menu entry lives under the single "Spring Api Export" submenu.
        assert_eq!(toml.matches("submenu = \"Spring Api Export\"").count(), 15);
        for command in [
            "export-current-apifox",
            "export-apifox",
            "copy-curl",
            "copy-markdown",
            "export-markdown",
            "export-openapi",
            "export-http",
            "export-typescript",
            "configure-apifox",
        ] {
            assert!(
                toml.contains(&format!("command = \"{command}\"\nsubmenu")),
                "menu entry for {command} should be in the submenu"
            );
        }
        // Identity: id / name / author / icon.
        assert!(toml.contains("id = \"yuyuy.spring-api-export\""));
        assert!(toml.contains("name = \"Spring Api Export\""));
        assert!(toml.contains("authors = [\"yuyuy\"]"));
        assert!(toml.contains("icon = \"icon.svg\""));
    }

    #[test]
    fn apifox_folder_overwrite_strategy_examples_and_context_path() {
        let host = project_host();
        host.add_file(
            "/project/src/main/resources/application.yml",
            "server:\n  port: 8080\n  servlet:\n    context-path: /mall # service prefix\n",
        );
        host.set_secret(APIFOX_SECRET, "tok-opts");
        host::storage::set("apifox.project_id:/project", "42").unwrap();
        // Configure folder id + overwrite strategy via configure-apifox
        host.answer_next_prompt(Some(&["42"])); // project id unchanged
        host.answer_next_prompt(None); // skip token confirm
        host.answer_next_prompt(Some(&["8888"])); // target folder id
        host.answer_next_prompt(Some(&["OVERWRITE_EXISTING"])); // overwrite strategy
        host.answer_next_prompt(None); // keep auto-detected context-path
        let cfg_msg = Main
            .run_command("configure-apifox", &host.invocation(), None)
            .expect("configure should succeed")
            .expect("msg");
        assert!(cfg_msg.contains("目标目录 ID 已设为 8888"), "{cfg_msg}");
        assert!(cfg_msg.contains("覆盖已有接口"), "{cfg_msg}");

        // Export second endpoint to Apifox
        host.answer_next_prompt(Some(&["1"]));
        host.on_fetch(|_req| {
            Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: r#"{"data":{"counters":{"endpointCreated":0,"endpointUpdated":1,"endpointFailed":0,"endpointIgnored":0},"errors":[]}}"#.as_bytes().to_vec(),
            })
        });
        Main.run_command("export-apifox", &host.invocation(), None)
            .expect("export should succeed");

        let reqs = host.requests();
        assert_eq!(reqs.len(), 1);
        let body: serde_json::Value =
            serde_json::from_slice(reqs[0].body.as_ref().expect("body")).expect("json");
        assert_eq!(body["options"]["endpointOverwriteBehavior"], "OVERWRITE_EXISTING");
        assert_eq!(body["options"]["schemaOverwriteBehavior"], "OVERWRITE_EXISTING");
        assert_eq!(body["options"]["targetEndpointFolderId"], 8888);
        assert_eq!(body["options"]["updateFolderOfChangedEndpoint"], true);

        let input: serde_json::Value =
            serde_json::from_str(body["input"].as_str().unwrap()).expect("openapi");
        let detail = input["paths"]
            .get("/mall/api/users/{id}")
            .and_then(|p| p.get("get"))
            .unwrap_or_else(|| panic!("missing /mall/api/users/{{id}} in paths: {}", input["paths"]));
        assert_eq!(detail["x-apifox-folder"], "用户管理接口");
        assert_eq!(detail["tags"], serde_json::json!(["用户管理接口"]));
        assert_eq!(
            input["components"]["schemas"]["UserDto"]["properties"]["username"]["example"],
            "alice"
        );
        assert_eq!(
            input["components"]["schemas"]["UserDto"]["properties"]["age"]["example"],
            25
        );
    }

    #[test]
    fn context_path_parses_properties_and_ignores_placeholders() {
        assert_eq!(
            parse_context_path_properties("server.servlet.context-path = /svc-b/\n"),
            Some("/svc-b".to_string())
        );
        assert_eq!(
            parse_context_path_yaml("server:\n  servlet:\n    context-path: ${APP_CTX:/a}\n"),
            None
        );
        assert_eq!(
            parse_context_path_yaml("server.servlet.context-path: \"/flat\"\n"),
            Some("/flat".to_string())
        );
    }

    #[test]
    fn editor_cursor_pushes_current_endpoint_without_picker() {
        let host = project_host();
        host.set_secret(APIFOX_SECRET, "tok-cur");
        host::storage::set("apifox.project_id:/project", "555").unwrap();
        // Place cursor on line 16 (inside `detail(@PathVariable Long id)`) with live unsaved summary edit.
        let edited = CONTROLLER.replace("按 ID 查询用户", "实时未保存的详情接口");
        let detail_line = edited
            .lines()
            .position(|l| l.contains("public Result<UserDto> detail"))
            .expect("detail line") as u32;
        host.open_editor(
            "/project/src/main/java/com/example/web/UserController.java",
            "java",
            &edited,
            &[(detail_line, 4, detail_line, 4)],
        );
        host.on_fetch(|_req| {
            Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: r#"{"data":{"counters":{"endpointCreated":1,"endpointUpdated":0,"endpointFailed":0,"endpointIgnored":0},"errors":[]}}"#.as_bytes().to_vec(),
            })
        });

        // Notice: NO prompt answers queued — cursor match skips the picker completely!
        let msg = Main
            .run_command("export-current-apifox", &host.invocation(), None)
            .expect("push current endpoint should succeed")
            .expect("summary");
        assert!(msg.contains("已导出 1 个接口"), "{msg}");

        let reqs = host.requests();
        assert_eq!(reqs.len(), 1);
        let body: serde_json::Value =
            serde_json::from_slice(reqs[0].body.as_ref().unwrap()).unwrap();
        let input: serde_json::Value =
            serde_json::from_str(body["input"].as_str().unwrap()).unwrap();
        let paths = input["paths"].as_object().unwrap();
        assert_eq!(paths.len(), 1);
        assert_eq!(paths["/api/users/{id}"]["get"]["summary"], "实时未保存的详情接口");
    }

    #[test]
    fn copy_curl_and_copy_markdown_from_editor_cursor() {
        let host = MockHost::install().with_capabilities(CAPS);
        let ctrl_src = r#"package com.example.web;

@RestController
@RequestMapping("/api/orders")
public class OrderController {
    /** 创建订单 */
    @PostMapping("/{shopId}")
    public Result<Long> create(
        @PathVariable Long shopId,
        @RequestParam(defaultValue = "false") boolean dryRun,
        @RequestHeader("X-Token") String token,
        @CookieValue("SESSION") String session,
        @RequestBody CreateOrderDto dto
    ) {
        return null;
    }
}
"#;
        host.add_file("/project/src/main/java/com/example/web/OrderController.java", ctrl_src);
        host.add_file(
            "/project/src/main/java/com/example/web/CreateOrderDto.java",
            r#"package com.example.web;
public class CreateOrderDto {
    /** 订单金额 */
    @Schema(example = "199.5")
    private BigDecimal amount;
}
"#,
        );
        let line = ctrl_src
            .lines()
            .position(|l| l.contains("@PostMapping"))
            .unwrap() as u32;
        host.open_editor(
            "/project/src/main/java/com/example/web/OrderController.java",
            "java",
            ctrl_src,
            &[(line, 0, line, 0)],
        );

        Main.run_command("copy-curl", &host.invocation(), None)
            .expect("copy-curl should succeed");
        let curl = host.clipboard().expect("clipboard should have cURL");
        assert!(curl.contains("curl -X POST 'http://localhost:8080/api/orders/1?dryRun=false'"), "{curl}");
        assert!(curl.contains("-H 'X-Token:"), "{curl}");
        assert!(curl.contains("-b 'SESSION="), "{curl}");
        assert!(curl.contains("-H 'Content-Type: application/json'"), "{curl}");
        assert!(curl.contains("\"amount\": 199.5"), "{curl}");

        Main.run_command("copy-markdown", &host.invocation(), None)
            .expect("copy-markdown should succeed");
        let md = host.clipboard().expect("clipboard should have Markdown");
        assert!(md.contains("### POST /api/orders/{shopId}"), "{md}");
        assert!(md.contains("**请求示例**"), "{md}");
        assert!(md.contains("\"amount\": 199.5"), "{md}");
    }

    #[test]
    fn exports_http_client_and_typescript_and_markdown_toc() {
        let host = project_host();
        Main.run_command("export-http", &host.invocation(), None)
            .expect("export-http should succeed");
        let http = written(HTTP_PATH);
        assert!(http.contains("@baseUrl = http://localhost:8080"), "{http}");
        assert!(http.contains("### 分页查询用户 (UserController#page)"), "{http}");
        assert!(http.contains("GET {{baseUrl}}/api/users/page?keyword=string&page=1"), "{http}");
        assert!(http.contains("GET {{baseUrl}}/api/users/1"), "{http}");

        Main.run_command("export-typescript", &host.invocation(), None)
            .expect("export-typescript should succeed");
        let ts = written(TS_PATH);
        assert!(ts.contains("export interface UserDto"), "{ts}");
        assert!(ts.contains("/** 用户名 */"), "{ts}");
        assert!(ts.contains("username?: string;"), "{ts}");
        assert!(ts.contains("export interface UserControllerApi"), "{ts}");
        assert!(ts.contains("detail(params: { id: number }): Promise<"), "{ts}");

        Main.run_command("export-markdown", &host.invocation(), None)
            .expect("export-markdown should succeed");
        let md = written(MARKDOWN_PATH);
        assert!(md.contains("## 目录"), "TOC should appear for multi-endpoint doc:\n{md}");
        assert!(md.contains("**响应示例**"), "response JSON example should appear:\n{md}");
    }

    #[test]
    fn storage_key_preserves_short_paths_and_hashes_overlong_paths() {
        assert_eq!(
            storage_key(APIFOX_PROJECT_KEY_PREFIX, "/project"),
            "apifox.project_id:/project"
        );
        let long_root = format!("/workspace/{}", "中文项目目录/".repeat(25));
        assert!(long_root.len() > 256);
        let hashed = storage_key(APIFOX_PROJECT_KEY_PREFIX, &long_root);
        assert!(hashed.len() <= 256, "key too long: {}", hashed.len());
        assert!(hashed.starts_with("apifox.project_id:h:"), "{hashed}");
        assert_eq!(hashed, storage_key(APIFOX_PROJECT_KEY_PREFIX, &long_root));
    }

    /// Reads a file the plugin wrote through the public project API.
    fn written(rel: &str) -> String {
        let abs = format!("/project/{rel}");
        let project = host::project_of(&abs).expect("file should belong to the mock project");
        project.read_file(rel).expect("written file should be readable")
    }
}
