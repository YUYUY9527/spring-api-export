# Spring Api Export

An [OpenIDEA](https://github.com/l0ng-ai/openidea) plugin that reads Spring Boot
controllers directly from Java source and turns them into API documentation —
Markdown, OpenAPI 3.0 JSON, `.http` requests, TypeScript definitions, or
clipboard-ready `cURL` — and imports selected (or cursor-targeted) endpoints
straight into [Apifox](https://apifox.com).

It parses Java source statically (no build needed, no Spring context started):
`@RestController` / `@Controller` (including controllers implementing an API
interface), `@GetMapping` / `@PostMapping` / `@RequestMapping` (multi-verb &
multi-path), `@RequestParam` / `@PathVariable` / `@RequestHeader` /
`@CookieValue` / `@RequestPart` / `MultipartFile` / `@RequestBody` / `Pageable`,
Javadoc (multi-line summary, `@param`, `@return`), SpringDoc / Swagger
annotations (`@Operation`, `@ApiOperation`, `@Tag`, `@Api`, `@Schema`,
`@ApiModelProperty`), Java `record` / `enum` DTOs, DTO inheritance (`extends`),
generic DTO instantiation (`PageResult<UserVo>`), package/import disambiguation,
and `@JsonIgnore` / `@Hidden` filtering.

## Usage

### From the Java Editor (Right-click inside a Controller)

Right-click anywhere in a Java controller and pick **Spring Api Export ▸**:

| Menu entry | What it does |
| --- | --- |
| Push Current Endpoint to Apifox | Immediately pushes the endpoint under the cursor to Apifox (uses live unsaved buffer text; falls back to a picker when outside a method) |
| Copy Endpoint as cURL | Copies a runnable `curl` command with sample params/body to the clipboard |
| Copy Endpoint as Markdown | Copies the endpoint's Markdown doc (tables + JSON examples) to the clipboard |
| Export to Apifox | Pick endpoints from the current controller to import into Apifox |
| Export HTTP Client (.http) | Writes runnable requests to `docs/api.http` |
| Export TypeScript Types (.d.ts) | Writes DTO interfaces, enums, and API signatures to `docs/api.d.ts` |
| Configure Apifox | Updates project ID, token, target folder ID, overwrite strategy, and `context-path` |

### From the Project View (Right-click a file or folder)

| Menu entry | What it does |
| --- | --- |
| Export to Apifox | Scans, shows the endpoint list (with select-all), imports picked endpoints grouped by folder (`x-apifox-folder`) |
| Export Markdown API Doc | Writes `docs/api.md` (with table of contents and JSON request/response examples) |
| Export OpenAPI JSON | Writes `docs/openapi.json` (with `x-apifox-folder`, `tags`, and field/param `example` values) |
| Export HTTP Client (.http) | Writes `docs/api.http` |
| Export TypeScript Types (.d.ts) | Writes `docs/api.d.ts` |
| Copy Endpoint as cURL / Markdown | Picks an endpoint and copies it to the clipboard |
| Configure Apifox | Configures Apifox settings for this project |

The same commands are in **Find Action** (`Spring Api Export: …`). Without a
project-view selection or open controller editor, they scan the whole project
(automatically excluding `src/test/`, `target/`, `build/`, etc.).

## Configuration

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

## Capabilities, and why

| Capability | Why it is needed |
| --- | --- |
| `project.read` | Read the project's `.java` sources and `application.yml`/`.properties`. Read-only. |
| `project.write` | Write generated documentation files (`docs/api.md`, `docs/openapi.json`, `docs/api.http`, `docs/api.d.ts`). |
| `editor.read` | Read the active Java editor's cursor line and unsaved text for single-endpoint push / copy. |
| `clipboard` | Copy generated `cURL` or Markdown snippets to the system clipboard. |
| `storage` | Remember per-project Apifox settings (project ID, folder ID, overwrite strategy, context-path). |
| `secrets` | Keep the Apifox access token in the OS keychain (`{{secret:apifox_token}}`). |
| `net:api.apifox.com` | Send the generated OpenAPI document to Apifox (`POST https://api.apifox.com/v1/projects/{id}/import-openapi`). No other network access, no telemetry. |

## Build

```sh
cargo install --locked --git https://github.com/l0ng-ai/openidea ide-host --bin openidea-plugin
openidea-plugin build          # -> dist/plugin.wasm
openidea-plugin link           # load this folder into a running OpenIDEA
cargo test                     # unit tests against the SDK's mock host
```

Requires plugin API 1.4+ (`engines.openidea = "^1.4"`).

## License

MIT — see [LICENSE](LICENSE).
