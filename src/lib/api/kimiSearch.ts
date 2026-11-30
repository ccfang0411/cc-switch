/**
 * Kimi Code 搜索代理 API。
 *
 * CC Switch 在本机 127.0.0.1 上提供 Kimi 的 `moonshot_search` 契约，默认把搜索
 * 转给 DeepSeek Search；设置页负责配置与把地址写进 Kimi 的 config.toml。
 */

import { invoke } from "@tauri-apps/api/core";

export type KimiSearchBackend = "deepseek" | "searxng" | "tavily";
export type KimiSearchKeySource = "provider" | "manual";

export interface KimiSearchView {
  enabled: boolean;
  port: number;
  backend: KimiSearchBackend;
  maxResults: number;
  deepseekKeySource: KimiSearchKeySource;
  deepseekProviderId: string;
  deepseekApiKeySet: boolean;
  deepseekBaseUrl: string;
  searxngBaseUrl: string;
  tavilyApiKeySet: boolean;
  running: boolean;
  runningPort: number | null;
  configApplied: boolean;
  configPath: string;
  error: string | null;
}

export interface KimiSearchInput {
  enabled: boolean;
  port: number;
  backend: KimiSearchBackend;
  maxResults: number;
  deepseekKeySource: KimiSearchKeySource;
  deepseekProviderId: string;
  /** 不传表示保留已保存的 Key；空串表示清空。 */
  deepseekApiKey?: string;
  deepseekBaseUrl: string;
  searxngBaseUrl: string;
  /** 不传表示保留已保存的 Key；空串表示清空。 */
  tavilyApiKey?: string;
}

export interface KimiSearchResult {
  title: string;
  url: string;
  snippet: string;
  date?: string;
  site_name?: string;
}

export interface KimiSearchTestResult {
  ok: boolean;
  elapsedMs: number;
  results: KimiSearchResult[];
  error?: string;
}

export const kimiSearchApi = {
  get(): Promise<KimiSearchView> {
    return invoke("get_kimi_search_settings");
  },

  save(input: KimiSearchInput): Promise<KimiSearchView> {
    return invoke("save_kimi_search_settings", { input });
  },

  test(query?: string): Promise<KimiSearchTestResult> {
    return invoke("test_kimi_search", { query });
  },

  apply(): Promise<KimiSearchView> {
    return invoke("apply_kimi_search_config");
  },

  restore(): Promise<KimiSearchView> {
    return invoke("restore_kimi_search_config");
  },
};
