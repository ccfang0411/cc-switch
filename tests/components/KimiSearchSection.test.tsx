import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { KimiSearchSection } from "@/components/settings/KimiSearchSection";

vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}));

const toast = vi.hoisted(() => ({
  success: vi.fn(),
  error: vi.fn(),
}));
vi.mock("@/lib/toast", () => ({ toast }));

const api = vi.hoisted(() => ({
  get: vi.fn(),
  status: vi.fn(),
  save: vi.fn(),
  test: vi.fn(),
  apply: vi.fn(),
  restore: vi.fn(),
}));
vi.mock("@/lib/api/kimiSearch", () => ({ kimiSearchApi: api }));

const VIEW = {
  enabled: true,
  port: 15723,
  backend: "deepseek" as const,
  maxResults: 10,
  deepseekKeySource: "provider" as const,
  deepseekProviderId: "deepseek",
  deepseekApiKeySet: false,
  deepseekBaseUrl: "",
  searxngBaseUrl: "",
  tavilyApiKeySet: false,
  running: true,
  runningPort: 15723,
  configApplied: false,
  configPath: "/tmp/.kimi-code/config.toml",
  error: null,
};

function renderSection() {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  return render(
    <QueryClientProvider client={client}>
      <KimiSearchSection />
    </QueryClientProvider>,
  );
}

describe("KimiSearchSection", () => {
  beforeEach(() => {
    for (const mock of Object.values(api)) mock.mockReset();
    api.get.mockResolvedValue(VIEW);
    api.save.mockResolvedValue(VIEW);
    api.test.mockResolvedValue({
      ok: true,
      elapsedMs: 12,
      results: [{ title: "t", url: "https://example.com", snippet: "s" }],
    });
    api.apply.mockResolvedValue({ ...VIEW, configApplied: true });
    toast.success.mockReset();
    toast.error.mockReset();
  });

  it("shows the running status from the saved view", async () => {
    renderSection();
    expect(
      await screen.findByText("settings.kimiSearch.running"),
    ).toBeInTheDocument();
  });

  it("saves without clearing an untouched API key", async () => {
    renderSection();
    await screen.findByText("settings.kimiSearch.running");
    fireEvent.click(
      screen.getByRole("button", { name: "settings.kimiSearch.save" }),
    );
    await waitFor(() => expect(api.save).toHaveBeenCalledTimes(1));
    const input = api.save.mock.calls[0][0];
    expect(input.port).toBe(15723);
    expect(input.deepseekKeySource).toBe("provider");
    expect(input).not.toHaveProperty("deepseekApiKey");
    expect(input).not.toHaveProperty("tavilyApiKey");
  });

  it("writes the current draft to Kimi config", async () => {
    renderSection();
    await screen.findByText("settings.kimiSearch.running");
    fireEvent.click(
      screen.getByRole("button", { name: "settings.kimiSearch.apply" }),
    );
    await waitFor(() => expect(api.apply).toHaveBeenCalledTimes(1));
    expect(api.save).toHaveBeenCalledTimes(1);
    await screen.findByText("settings.kimiSearch.appliedBadge");
  });

  it("passes a manually entered DeepSeek key", async () => {
    renderSection();
    await screen.findByText("settings.kimiSearch.running");
    fireEvent.click(
      screen.getByRole("button", {
        name: "settings.kimiSearch.keySourceManual",
      }),
    );
    const keyInput = document.querySelector<HTMLInputElement>(
      'input[type="password"]',
    );
    expect(keyInput).not.toBeNull();
    fireEvent.change(keyInput!, { target: { value: "sk-test" } });
    fireEvent.click(
      screen.getByRole("button", { name: "settings.kimiSearch.save" }),
    );
    await waitFor(() => expect(api.save).toHaveBeenCalledTimes(1));
    expect(api.save.mock.calls[0][0].deepseekApiKey).toBe("sk-test");
    expect(api.save.mock.calls[0][0].deepseekKeySource).toBe("manual");
  });
});
