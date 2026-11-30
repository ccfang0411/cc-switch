# Kimi Code 搜索代理（DeepSeek 搜索）

## 背景

Kimi Code 的内置 WebSearch 请求 `[services.moonshot_search]` 的 `base_url`
（默认 `https://api.kimi.com/coding/v1/search`），用 Kimi 订阅的 OAuth 凭据鉴权。
订阅失效或没有订阅时返回 HTTP 403，`WebSearch` 工具直接失败：

```
Moonshot search request failed: HTTP 403
{"error":{"type":"permission_denied_error","message":"Your current subscription does not have access to Kimi Code right now."}}
```

CC Switch 提供一个仅监听本机的搜索代理，复刻 Kimi 的搜索服务契约，把请求转给
DeepSeek Search（或 SearXNG / Tavily），再把结果映射回 Kimi 期望的格式。这样
Kimi Code 不需要 Moonshot 订阅也能继续搜索。

## 已确认的 Kimi 契约（来自 Kimi Code 二进制）

搜索（`packages/agent-core-v2/src/app/auth/webSearch/providers/moonshot-web-search.ts`）：

```
POST <services.moonshot_search.base_url>
Authorization: Bearer <api_key>
Content-Type: application/json

{"text_query":"<query>","search_mode":"links"}
```

响应：

```json
{"search_results":[
  {"title":"...","url":"https://...","snippet":"...","date":"...","site_name":"..."}
]}
```

`date`、`site_name` 可选。服务配置同时存在 `oauth` 时，Kimi 会优先使用 OAuth token；
因此指向本地代理时必须删除该节点的 `oauth`，只保留 `api_key`。

抓取（`services.moonshot_fetch`）不在本方案内：Kimi 的
`MoonshotFetchURLProvider` 在远端失败后会调用本地 Readability 回退，订阅失效不影响抓取。

Kimi 也支持用环境变量覆盖（便于排查）：
`KIMI_WEB_SEARCH_BASE_URL`、`KIMI_WEB_SEARCH_API_KEY`、
`KIMI_WEB_FETCH_BASE_URL`、`KIMI_WEB_FETCH_API_KEY`。

## 架构

```
Kimi Code ──POST /search──▶ CC Switch 本地代理 127.0.0.1:15723
                              │  Bearer 本地令牌校验
                              ▼
                     DeepSeek /v1/tools/search
                     （或 SearXNG / Tavily）
                              │
                              ▼
              {"search_results":[...]} 返回给 Kimi
```

- 代理只在 CC Switch 运行时可用，仅监听 `127.0.0.1`，请求体上限 16 KiB。
- 启用时生成 32 位本地令牌，保存在 `~/.cc-switch/kimi-search.json`（0600，
  不进云同步）；Kimi 配置里写入同一个令牌。
- 应用配置只改 `[services.moonshot_search]`，沿用 `toml_edit` 写入，保留注释、
  其它服务、供应商和模型；应用前把原节点快照到本地状态文件，恢复时原样写回。
- 启动时按已保存设置自动拉起代理；端口被占用时保留官方配置并在设置页报错。

## 后端

### DeepSeek（默认）

`POST {base}/v1/tools/search`

```json
{"query":"...","count":10,"need_content":false}
```

鉴权 `Authorization: Bearer <DeepSeek API Key>`。响应
`results[].{title,url,snippet,summary,date,site_name}`；`snippet` 为空时用 `summary`。
按成功请求计费（$0.75 / 1000 次），与模型 token 分开。

密钥来源：

- **使用已配置的 DeepSeek 供应商**（默认）：每次请求从数据库读取
  `providers(app_type='kimi', id='deepseek').settings_config.provider.api_key`，
  不在本地另存；`base_url` 取同节点的 base 并归一到 origin
  （`https://api.deepseek.com/anthropic` → `https://api.deepseek.com/v1/tools/search`）。
- **手动填写**：适合单独申请 Key 或使用中转；Base URL 可覆盖。

### SearXNG

`GET {base}/search?q=...&format=json`，映射 `results[].{title,url,content,publishedDate}`。
需要可访问的实例（自建或公共实例）。

### Tavily

`POST https://api.tavily.com/search`，映射 `results[].{title,url,content,published_date}`。

### 错误处理

后端非 2xx 时，代理返回 `502 {"error":{"message":"..."}}`，消息里带 HTTP 状态和
DeepSeek 错误说明（401 Key 无效、402 余额不足、429 限流）。Kimi 会把这句作为工具错误
展示；设置页「测试搜索」同样直接显示。不把失败伪装成空结果。

## 设置与本地状态

设置页（设置 → 网络 → Kimi 搜索代理）提供：

- 启用开关、端口（默认 15723）、后端选择、结果数上限（1–50）
- DeepSeek 密钥来源与「使用已配置的 DeepSeek 供应商」、手动 Key、Base URL
- 「测试搜索」、「写入 Kimi 配置」、「恢复官方配置」
- 运行状态与最近错误

`~/.cc-switch/kimi-search.json`：

```json
{
  "enabled": true,
  "port": 15723,
  "backend": "deepseek",
  "maxResults": 10,
  "deepseek": {"keySource":"provider","providerId":"deepseek","apiKey":"","baseUrl":""},
  "searxng": {"baseUrl":""},
  "tavily": {"apiKey":""},
  "token": "<32 hex>",
  "originalSearch": {"base_url":"https://api.kimi.com/coding/v1/search","oauth":{...}},
  "applied": true,
  "appliedBaseUrl": "http://127.0.0.1:15723/search"
}
```

`originalSearch` 为 `null` 表示应用前该节点不存在，恢复时删除节点。

## 测试

- 契约回放：真实请求体 `{"text_query","search_mode"}`，断言
  `search_results` 字段名与 Kimi 解析一致。
- 鉴权：错误/缺失 Bearer 返回 401。
- DeepSeek 映射：请求体 `query/count`、响应字段、`snippet` 回退 `summary`、401/402/429
  错误透传；Base URL 归一化（`/anthropic`、`/v1/tools/search`、自定义 origin）。
- 配置往返：带注释、自定义搜索服务、多供应商的 `config.toml` 应用后仅该节点变化、
  `oauth` 被删除；恢复后逐字节等于原文；切换供应商/重新登录后自定义服务仍在。
- 前端：设置面板、i18n 8 语言对齐、typecheck、Prettier、Knip。
- 端到端（隔离 HOME）：复制真实 `config.toml` 到临时目录，应用后用真实 DeepSeek Key
  触发一次 Kimi WebSearch，确认命中本地代理且不再 403。

## 限制

- 代理只在 CC Switch 运行时可用；改动配置后需要重启 Kimi Code（配置在启动时读取）。
- DeepSeek 搜索需要 Key 有余额；额度耗尽时 Kimi 会看到 402 的说明。
- 令牌与原服务快照只存本机；换机需要重新应用。
- 若 Kimi 未来修改搜索契约，只需调整代理的请求解析与响应映射。