# Spring Api Export

<p align="center">
  <a href="#简体中文">简体中文</a> · <a href="#english">English</a>
</p>

---

<a id="简体中文"></a>

## 简体中文

一款用于 [OpenIDEA](https://github.com/l0ng-ai/openidea) 的 Spring Boot 接口文档与 [Apifox](https://apifox.com) 导出插件。直接静态解析 Java 源码（无需编译、无需启动 Spring 容器），即可生成 **Markdown**、**OpenAPI 3.0 JSON**、**`.http` 请求文件**、**TypeScript 类型定义（`.d.ts`）**、一键复制 **`cURL`**，并支持将选定接口或当前光标所在接口直接导入 **Apifox**。

### 解析能力

- **控制器与路由**：`@RestController` / `@Controller`（含 `Controller implements Api` 接口继承）、`@GetMapping` / `@PostMapping` / `@PutMapping` / `@DeleteMapping` / `@PatchMapping` / `@RequestMapping`（支持多 HTTP Method 与多路径）、自动读取 `application.yml` / `.yaml` / `.properties` 中的 `server.servlet.context-path`。
- **参数与请求体**：`@RequestParam`、`@PathVariable`、`@RequestHeader`、`@CookieValue`、`@RequestPart`、`MultipartFile`、`@RequestBody`、表单对象展开与 Spring Data `Pageable`。
- **注释与文档注解**：多行 Javadoc（摘要 / 详细描述 / `@param` / `@return`）、SpringDoc / OpenAPI 3（`@Operation`、`@Tag`、`@Schema`、`@Parameter`、`@Hidden`）与 Swagger 2（`@ApiOperation`、`@Api`、`@ApiModelProperty`、`@ApiIgnore`）。
- **DTO 与响应包装**：Java `record`、`enum`（含枚举值注释）、`extends` 父类字段继承、泛型 DTO 实例化（如 `PageResult<UserVo>`）、同名 DTO 按包/导入消歧、响应式与异步返回解包（`Mono` / `Flux` / `CompletableFuture` / `Optional`）、`@JsonProperty` 重命名与 `@JsonIgnore` 过滤，以及智能字段示例值生成。

### 使用方式

#### 1. Java 编辑器右键（在 Controller 内任意位置右键 › **Spring Api Export ▸**）

| 菜单项 | 功能说明 |
| --- | --- |
| Push Current Endpoint to Apifox | 一键将当前光标所在方法直接推送到 Apifox（支持未保存的实时编辑内容；光标不在方法内时自动弹窗选择） |
| Copy Endpoint as cURL | 复制当前接口可直接运行的 `curl` 命令（含示例参数与 JSON 请求体）到剪贴板 |
| Copy Endpoint as Markdown | 复制当前接口的 Markdown 文档（参数表 + 请求/响应 JSON 示例）到剪贴板 |
| Export to Apifox | 勾选当前 Controller 中的一个或多个接口导入到 Apifox |
| Export HTTP Client (.http) | 导出可运行的 HTTP 请求脚本到 `docs/api.http` |
| Export TypeScript Types (.d.ts) | 导出 DTO 接口、枚举与 Controller API 类型声明到 `docs/api.d.ts` |
| Configure Apifox | 配置项目 ID、访问令牌、目标目录 ID、覆盖策略与 `context-path` |

#### 2. 项目视图右键（右键 Controller 文件或目录 › **Spring Api Export ▸**）

| 菜单项 | 功能说明 |
| --- | --- |
| Export to Apifox | 扫描选中文件/目录，勾选接口（支持全选）并按目录分组（`x-apifox-folder`）导入 Apifox |
| Export Markdown API Doc | 导出 Markdown 接口文档到 `docs/api.md`（多接口自动带目录与 JSON 示例） |
| Export OpenAPI JSON | 导出 OpenAPI 3.0 JSON 到 `docs/openapi.json`（含 `x-apifox-folder`、`tags` 与字段 `example`） |
| Export HTTP Client (.http) | 导出 HTTP Client 文件到 `docs/api.http` |
| Export TypeScript Types (.d.ts) | 导出 TypeScript 类型文件到 `docs/api.d.ts` |
| Copy Endpoint as cURL / Markdown | 选择接口并复制 `cURL` 或 Markdown 到剪贴板 |
| Configure Apifox | 配置当前项目的 Apifox 导出选项 |

所有命令同样可在 **Find Action** 中搜索 `Spring Api Export:` 触发。未选中文件/目录且未打开 Controller 编辑器时，将自动扫描整个项目（默认排除 `src/test/`、`target/`、`build/` 等目录）。

### 配置说明

- **访问令牌（Access Token）**：保存在系统钥匙串（OS Keychain）中，插件代码无法读取明文。请在 **Apifox › 个人设置 › 开放 API** 创建令牌，请求时由 OpenIDEA 宿主通过 `{{secret:apifox_token}}` 自动注入。
- **项目 ID（Project ID）**：按 IDE 项目分别记住（首次导出时询问，也可在 *Configure Apifox* 中修改或清除）。
- **目标目录 ID（可选）**：设置后接口将导入到指定 Apifox 目录（`targetEndpointFolderId`），同时保留按类 Javadoc / `@Tag` / `@Api` 自动生成的 `x-apifox-folder` 子目录分组。
- **覆盖策略**：支持 `AUTO_MERGE`（默认，智能合并并保留 Apifox 中的手动修改）、`OVERWRITE_EXISTING`（覆盖已有）、`KEEP_EXISTING`（跳过已有）、`CREATE_NEW`（始终新建）。
- **统一路径前缀（context-path）**：自动检测 `application.yml` / `.yaml` / `.properties` 中的 `server.servlet.context-path`，并可在 *Configure Apifox* 中手动覆盖或填 `none` 禁用。

### 权限声明与用途

| 权限 | 用途说明 |
| --- | --- |
| `project.read` | 只读方式读取项目 `.java` 源码与 `application.yml`/`.properties` 配置文件。 |
| `project.write` | 写入生成的文档文件（`docs/api.md`、`docs/openapi.json`、`docs/api.http`、`docs/api.d.ts`）。 |
| `editor.read` | 读取当前 Java 编辑器的光标行号与未保存文本，用于单接口推送与快捷复制。 |
| `clipboard` | 将生成的 `cURL` 或 Markdown 复制到系统剪贴板。 |
| `storage` | 按项目保存 Apifox 配置（项目 ID、目录 ID、覆盖策略、context-path）。 |
| `secrets` | 在系统钥匙串中安全存储 Apifox 访问令牌（`{{secret:apifox_token}}`）。 |
| `net:api.apifox.com` | 仅用于向 Apifox 发送 OpenAPI 导入请求（`POST https://api.apifox.com/v1/projects/{id}/import-openapi`），无其他网络访问与埋点。 |

---

<a id="english"></a>

## English

An [OpenIDEA](https://github.com/l0ng-ai/openidea) plugin that reads Spring Boot
controllers directly from Java source and turns them into API documentation —
Markdown, OpenAPI 3.0 JSON, `.http` requests, TypeScript definitions (`.d.ts`),
or clipboard-ready `cURL` — and imports selected (or cursor-targeted) endpoints
straight into [Apifox](https://apifox.com).

It parses Java source statically (no build needed, no Spring context started):
`@RestController` / `@Controller` (including controllers implementing an API
interface), `@GetMapping` / `@PostMapping` / `@PutMapping` / `@DeleteMapping` /
`@PatchMapping` / `@RequestMapping` (multi-verb & multi-path), `@RequestParam` /
`@PathVariable` / `@RequestHeader` / `@CookieValue` / `@RequestPart` /
`MultipartFile` / `@RequestBody` / `Pageable`, Javadoc (multi-line summary,
`@param`, `@return`), SpringDoc / Swagger annotations (`@Operation`,
`@ApiOperation`, `@Tag`, `@Api`, `@Schema`, `@ApiModelProperty`), Java `record` /
`enum` DTOs, DTO inheritance (`extends`), generic DTO instantiation
(`PageResult<UserVo>`), package/import disambiguation, reactive/async wrappers
(`Mono` / `Flux` / `CompletableFuture` / `Optional`), and `@JsonProperty` /
`@JsonIgnore` / `@Hidden` handling.

### Usage

#### From the Java Editor (Right-click inside a Controller › **Spring Api Export ▸**)

| Menu entry | What it does |
| --- | --- |
| Push Current Endpoint to Apifox | Immediately pushes the endpoint under the cursor to Apifox (uses live unsaved buffer text; falls back to a picker when outside a method) |
| Copy Endpoint as cURL | Copies a runnable `curl` command with sample params/body to the clipboard |
| Copy Endpoint as Markdown | Copies the endpoint's Markdown doc (tables + JSON examples) to the clipboard |
| Export to Apifox | Pick endpoints from the current controller to import into Apifox |
| Export HTTP Client (.http) | Writes runnable requests to `docs/api.http` |
| Export TypeScript Types (.d.ts) | Writes DTO interfaces, enums, and API signatures to `docs/api.d.ts` |
| Configure Apifox | Updates project ID, token, target folder ID, overwrite strategy, and `context-path` |

#### From the Project View (Right-click a file or folder › **Spring Api Export ▸**)

| Menu entry | What it does |
| --- | --- |
| Export to Apifox | Scans, shows the endpoint list (with select-all), imports picked endpoints grouped by folder (`x-apifox-folder`) |
| Export Markdown API Doc | Writes `docs/api.md` (with table of contents and JSON request/response examples) |
| Export OpenAPI JSON | Writes `docs/openapi.json` (with `x-apifox-folder`, `tags`, and field/param `example` values) |
| Export HTTP Client (.http) | Writes `docs/api.http` |
| Export TypeScript Types (.d.ts) | Writes `docs/api.d.ts` |
| Copy Endpoint as cURL / Markdown | Picks an endpoint and copies it to the clipboard |
| Configure Apifox | Configures Apifox settings for this project |

The same commands are available in **Find Action** (`Spring Api Export: …`).
Without a project-view selection or open controller editor, they scan the whole
project (automatically excluding `src/test/`, `target/`, `build/`, etc.).

### Configuration

- **Access token** — stored in the OS keychain and never readable by the plugin
  code. Create it in Apifox › Account Settings › Open API. Requests carry
  `{{secret:apifox_token}}` and the host injects it on the way out.
- **Project ID** — remembered per IDE project.
- **Target Folder ID** (optional) — imports endpoints into a specific Apifox
  folder (`targetEndpointFolderId`); controllers are still organized using
  `x-apifox-folder` based on class Javadoc / `@Tag` / `@Api`.
- **Overwrite strategy** — choose between `AUTO_MERGE` (default, keeps manual
  edits), `OVERWRITE_EXISTING`, `KEEP_EXISTING`, or `CREATE_NEW`.
- **Context path** — automatically detects `server.servlet.context-path` from
  `application.yml` / `application.yaml` / `application.properties`, and can be
  overridden or disabled (`none`) per project in *Configure Apifox*.

### Capabilities, and why

| Capability | Why it is needed |
| --- | --- |
| `project.read` | Read the project's `.java` sources and `application.yml`/`.properties`. Read-only. |
| `project.write` | Write generated documentation files (`docs/api.md`, `docs/openapi.json`, `docs/api.http`, `docs/api.d.ts`). |
| `editor.read` | Read the active Java editor's cursor line and unsaved text for single-endpoint push / copy. |
| `clipboard` | Copy generated `cURL` or Markdown snippets to the system clipboard. |
| `storage` | Remember per-project Apifox settings (project ID, folder ID, overwrite strategy, context-path). |
| `secrets` | Keep the Apifox access token in the OS keychain (`{{secret:apifox_token}}`). |
| `net:api.apifox.com` | Send the generated OpenAPI document to Apifox (`POST https://api.apifox.com/v1/projects/{id}/import-openapi`). No other network access, no telemetry. |

---

## Build / 构建开发

```sh
cargo install --locked --git https://github.com/l0ng-ai/openidea ide-host --bin openidea-plugin
openidea-plugin build          # -> dist/plugin.wasm
openidea-plugin link           # load this folder into a running OpenIDEA
cargo test                     # unit tests against the SDK's mock host
```

Requires plugin API 1.4+ (`engines.openidea = "^1.4"`).

## License

MIT — see [LICENSE](LICENSE).
