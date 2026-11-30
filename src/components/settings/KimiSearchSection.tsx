/**
 * Kimi Code 搜索代理设置。
 *
 * Kimi 的 WebSearch 从 `[services.moonshot_search]` 读取地址；这里把该服务指向
 * CC Switch 的本机代理，由代理转给 DeepSeek / SearXNG / Tavily，避免依赖
 * Moonshot 订阅。
 */

import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Loader2 } from "lucide-react";
import { toast } from "@/lib/toast";
import { Input } from "@/components/ui/input";
import { Button } from "@/components/ui/button";
import { SegmentedControl } from "@/components/ui/segmented-control";
import { SettingsRow, SettingsSwitchRow } from "./SettingsLayout";
import { kimiSearchApi } from "@/lib/api/kimiSearch";
import type {
  KimiSearchBackend,
  KimiSearchInput,
  KimiSearchKeySource,
  KimiSearchView,
} from "@/lib/api/kimiSearch";

interface FormState {
  enabled: boolean;
  port: string;
  backend: KimiSearchBackend;
  maxResults: string;
  keySource: KimiSearchKeySource;
  providerId: string;
  deepseekApiKey: string;
  deepseekKeyTouched: boolean;
  deepseekBaseUrl: string;
  searxngBaseUrl: string;
  tavilyApiKey: string;
  tavilyKeyTouched: boolean;
}

function toForm(view: KimiSearchView): FormState {
  return {
    enabled: view.enabled,
    port: String(view.port),
    backend: view.backend,
    maxResults: String(view.maxResults),
    keySource: view.deepseekKeySource,
    providerId: view.deepseekProviderId,
    deepseekApiKey: "",
    deepseekKeyTouched: false,
    deepseekBaseUrl: view.deepseekBaseUrl,
    searxngBaseUrl: view.searxngBaseUrl,
    tavilyApiKey: "",
    tavilyKeyTouched: false,
  };
}

function errorMessage(error: unknown): string {
  if (error instanceof Error) return error.message;
  if (typeof error === "string") return error;
  return String(error);
}

export function KimiSearchSection() {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const query = useQuery({
    queryKey: ["kimiSearchSettings"],
    queryFn: kimiSearchApi.get,
  });
  const [form, setForm] = useState<FormState | null>(null);
  const view = query.data;

  useEffect(() => {
    if (query.data && form === null) setForm(toForm(query.data));
  }, [query.data, form]);

  const patch = (updates: Partial<FormState>) =>
    setForm((current) => (current ? { ...current, ...updates } : current));

  const persist = async (current: FormState) => {
    const input: KimiSearchInput = {
      enabled: current.enabled,
      port: Number(current.port),
      backend: current.backend,
      maxResults: Number(current.maxResults),
      deepseekKeySource: current.keySource,
      deepseekProviderId: current.providerId.trim(),
      deepseekBaseUrl: current.deepseekBaseUrl.trim(),
      searxngBaseUrl: current.searxngBaseUrl.trim(),
      ...(current.deepseekKeyTouched
        ? { deepseekApiKey: current.deepseekApiKey.trim() }
        : {}),
      ...(current.tavilyKeyTouched
        ? { tavilyApiKey: current.tavilyApiKey.trim() }
        : {}),
    };
    const saved = await kimiSearchApi.save(input);
    queryClient.setQueryData(["kimiSearchSettings"], saved);
    setForm(toForm(saved));
    return saved;
  };

  const saveMutation = useMutation({
    mutationFn: persist,
    onSuccess: (saved) => {
      toast.success(t("settings.kimiSearch.saved"));
      if (saved.error) toast.error(saved.error);
    },
    onError: (error) => toast.error(errorMessage(error)),
  });

  const testMutation = useMutation({
    mutationFn: async (current: FormState) => {
      await persist(current);
      return kimiSearchApi.test();
    },
    onSuccess: (result) => {
      if (result.ok) {
        toast.success(
          t("settings.kimiSearch.testOk", {
            count: result.results?.length ?? 0,
          }),
        );
      } else {
        toast.error(
          `${t("settings.kimiSearch.testFailed")}: ${result.error ?? ""}`,
        );
      }
    },
    onError: (error) => toast.error(errorMessage(error)),
  });

  const applyMutation = useMutation({
    mutationFn: async (current: FormState) => {
      await persist(current);
      return kimiSearchApi.apply();
    },
    onSuccess: (saved) => {
      queryClient.setQueryData(["kimiSearchSettings"], saved);
      setForm(toForm(saved));
      toast.success(t("settings.kimiSearch.applied"));
    },
    onError: (error) => toast.error(errorMessage(error)),
  });

  const restoreMutation = useMutation({
    mutationFn: () => kimiSearchApi.restore(),
    onSuccess: (saved) => {
      queryClient.setQueryData(["kimiSearchSettings"], saved);
      setForm(toForm(saved));
      toast.success(t("settings.kimiSearch.restored"));
    },
    onError: (error) => toast.error(errorMessage(error)),
  });

  if (query.isLoading || !form) {
    return (
      <div className="flex items-center gap-2 text-caption text-fg-2">
        <Loader2 className="h-4 w-4 animate-spin" />
        {t("settings.kimiSearch.loading")}
      </div>
    );
  }

  const port = Number(form.port);
  const maxResults = Number(form.maxResults);
  const portValid = Number.isInteger(port) && port >= 1024 && port <= 65535;
  const maxValid =
    Number.isInteger(maxResults) && maxResults >= 1 && maxResults <= 50;
  const busy =
    saveMutation.isPending ||
    testMutation.isPending ||
    applyMutation.isPending ||
    restoreMutation.isPending;

  return (
    <div className="space-y-3">
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-caption text-fg-2">
        <span className="inline-flex items-center gap-1.5">
          <span
            className={`h-1.5 w-1.5 rounded-full ${
              view?.running ? "bg-success" : "bg-fg-3"
            }`}
          />
          {view?.running
            ? t("settings.kimiSearch.running", { port: view.runningPort })
            : t("settings.kimiSearch.stopped")}
        </span>
        {view?.configApplied && (
          <span className="text-route-text">
            {t("settings.kimiSearch.appliedBadge")}
          </span>
        )}
        {view?.error && (
          <span className="break-all text-danger">
            {t("settings.kimiSearch.errorPrefix")}: {view.error}
          </span>
        )}
      </div>

      <div className="divide-y divide-border rounded-panel border border-border bg-surface">
        <SettingsSwitchRow
          label={t("settings.kimiSearch.enabled")}
          description={t("settings.kimiSearch.enabledHint")}
          checked={form.enabled}
          onCheckedChange={(enabled) => patch({ enabled })}
        />

        <SettingsRow
          label={t("settings.kimiSearch.backend")}
          control={
            <SegmentedControl<KimiSearchBackend>
              items={[
                {
                  value: "deepseek",
                  label: t("settings.kimiSearch.backendDeepseek"),
                },
                {
                  value: "searxng",
                  label: t("settings.kimiSearch.backendSearxng"),
                },
                {
                  value: "tavily",
                  label: t("settings.kimiSearch.backendTavily"),
                },
              ]}
              value={form.backend}
              onValueChange={(backend) => patch({ backend })}
              aria-label={t("settings.kimiSearch.backend")}
              size="sm"
            />
          }
        />

        <SettingsRow
          label={t("settings.kimiSearch.port")}
          control={
            <Input
              className="w-28"
              inputMode="numeric"
              value={form.port}
              onChange={(event) => patch({ port: event.target.value })}
            />
          }
        />
        {!portValid && (
          <p className="px-4 pb-2 text-caption text-danger">
            {t("settings.kimiSearch.invalidPort")}
          </p>
        )}

        <SettingsRow
          label={t("settings.kimiSearch.maxResults")}
          control={
            <Input
              className="w-20"
              inputMode="numeric"
              value={form.maxResults}
              onChange={(event) => patch({ maxResults: event.target.value })}
            />
          }
        />
        {!maxValid && (
          <p className="px-4 pb-2 text-caption text-danger">
            {t("settings.kimiSearch.invalidMax")}
          </p>
        )}

        {form.backend === "deepseek" && (
          <>
            <SettingsRow
              label={t("settings.kimiSearch.keySource")}
              control={
                <SegmentedControl<KimiSearchKeySource>
                  items={[
                    {
                      value: "provider",
                      label: t("settings.kimiSearch.keySourceProvider"),
                    },
                    {
                      value: "manual",
                      label: t("settings.kimiSearch.keySourceManual"),
                    },
                  ]}
                  value={form.keySource}
                  onValueChange={(keySource) => patch({ keySource })}
                  aria-label={t("settings.kimiSearch.keySource")}
                  size="sm"
                />
              }
            />
            {form.keySource === "provider" ? (
              <SettingsRow
                label={t("settings.kimiSearch.providerId")}
                description={t("settings.kimiSearch.providerIdHint")}
                control={
                  <Input
                    className="w-44"
                    value={form.providerId}
                    onChange={(event) =>
                      patch({ providerId: event.target.value })
                    }
                  />
                }
              />
            ) : (
              <>
                <SettingsRow
                  label={t("settings.kimiSearch.apiKey")}
                  control={
                    <Input
                      className="w-64"
                      type="password"
                      placeholder={
                        view?.deepseekApiKeySet
                          ? t("settings.kimiSearch.apiKeySaved")
                          : ""
                      }
                      value={form.deepseekApiKey}
                      onChange={(event) =>
                        patch({
                          deepseekApiKey: event.target.value,
                          deepseekKeyTouched: true,
                        })
                      }
                    />
                  }
                />
                <SettingsRow
                  label={t("settings.kimiSearch.baseUrl")}
                  description={t("settings.kimiSearch.baseUrlHint")}
                  control={
                    <Input
                      className="w-64"
                      placeholder="https://api.deepseek.com"
                      value={form.deepseekBaseUrl}
                      onChange={(event) =>
                        patch({ deepseekBaseUrl: event.target.value })
                      }
                    />
                  }
                />
              </>
            )}
          </>
        )}

        {form.backend === "searxng" && (
          <SettingsRow
            label={t("settings.kimiSearch.searxngBaseUrl")}
            description={t("settings.kimiSearch.searxngHint")}
            control={
              <Input
                className="w-64"
                placeholder="https://searx.example.com"
                value={form.searxngBaseUrl}
                onChange={(event) =>
                  patch({ searxngBaseUrl: event.target.value })
                }
              />
            }
          />
        )}

        {form.backend === "tavily" && (
          <SettingsRow
            label={t("settings.kimiSearch.tavilyApiKey")}
            control={
              <Input
                className="w-64"
                type="password"
                placeholder={
                  view?.tavilyApiKeySet
                    ? t("settings.kimiSearch.apiKeySaved")
                    : ""
                }
                value={form.tavilyApiKey}
                onChange={(event) =>
                  patch({
                    tavilyApiKey: event.target.value,
                    tavilyKeyTouched: true,
                  })
                }
              />
            }
          />
        )}
      </div>

      <p className="text-caption text-fg-2">
        {t("settings.kimiSearch.restartHint")}
      </p>

      <div className="flex flex-wrap gap-2">
        <Button
          size="sm"
          disabled={busy || !portValid || !maxValid}
          onClick={() => saveMutation.mutate(form)}
        >
          {saveMutation.isPending && (
            <Loader2 className="me-1.5 h-3.5 w-3.5 animate-spin" />
          )}
          {t("settings.kimiSearch.save")}
        </Button>
        <Button
          size="sm"
          variant="neutral"
          disabled={busy || !portValid || !maxValid}
          onClick={() => testMutation.mutate(form)}
        >
          {testMutation.isPending && (
            <Loader2 className="me-1.5 h-3.5 w-3.5 animate-spin" />
          )}
          {t("settings.kimiSearch.test")}
        </Button>
        <Button
          size="sm"
          variant="neutral"
          disabled={busy || !portValid || !maxValid}
          onClick={() => applyMutation.mutate(form)}
        >
          {applyMutation.isPending && (
            <Loader2 className="me-1.5 h-3.5 w-3.5 animate-spin" />
          )}
          {t("settings.kimiSearch.apply")}
        </Button>
        {view?.configApplied && (
          <Button
            size="sm"
            variant="quiet"
            disabled={busy}
            onClick={() => restoreMutation.mutate()}
          >
            {restoreMutation.isPending && (
              <Loader2 className="me-1.5 h-3.5 w-3.5 animate-spin" />
            )}
            {t("settings.kimiSearch.restore")}
          </Button>
        )}
      </div>
    </div>
  );
}
