import { useCallback, useEffect, useState, type ReactNode } from "react";
import { Loader2 } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { Input } from "@/components/ui/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { useToast } from "@/components/ui/toast";
import { useI18n } from "@/i18n";
import {
  setWebExtensionConfig,
  type ExtensionSettings,
  type WebFetchSettings,
  type WebSearchSettings,
} from "@/api/commands";
import { errorText } from "@/lib/errors";

const SEARCH_PROVIDERS = ["auto", "searxng", "deepseek", "ollama"] as const;
const FETCH_PROVIDERS = ["auto", "crawl4ai", "deepseek", "ollama"] as const;
const CRAWL4AI_ENDPOINTS = ["md", "crawl"] as const;
const CRAWL4AI_FILTERS = ["fit", "raw", "bm25", "llm"] as const;

const PROVIDER_LABELS: Record<string, string> = {
  auto: "Auto",
  searxng: "SearXNG",
  deepseek: "DeepSeek",
  crawl4ai: "Crawl4AI",
  ollama: "Ollama",
};

function providerLabel(provider: string) {
  return PROVIDER_LABELS[provider] ?? provider;
}

/** Backend `web_search` actually resolves to, mirroring pi-rs `auto` order. */
export function searchBackendLabel(settings: WebSearchSettings) {
  if (settings.provider !== "auto") return providerLabel(settings.provider);
  if (settings.searxngBaseUrl) return "SearXNG";
  if (settings.hasDeepSeekKey) return "DeepSeek";
  return "Ollama";
}

/** Backend `web_fetch` actually resolves to, mirroring pi-rs `auto` order. */
export function fetchBackendLabel(
  settings: WebSearchSettings,
  fetch: WebFetchSettings,
) {
  if (fetch.provider !== "auto") return providerLabel(fetch.provider);
  if (fetch.crawl4aiBaseUrl) return "Crawl4AI";
  const search = searchBackendLabel(settings);
  if (search === "SearXNG") return settings.hasDeepSeekKey ? "DeepSeek" : "—";
  return search;
}

interface FormState {
  searchProvider: string;
  deepseekBaseUrl: string;
  deepseekApiKey: string;
  clearDeepseekKey: boolean;
  searxngBaseUrl: string;
  searxngApiKey: string;
  clearSearxngKey: boolean;
  searxngLanguage: string;
  searxngCategories: string;
  safeSearch: string;
  ollamaHost: string;
  fetchProvider: string;
  crawl4aiBaseUrl: string;
  crawl4aiApiKey: string;
  clearCrawl4aiKey: boolean;
  crawl4aiEndpoint: string;
  crawl4aiFilter: string;
  crawl4aiQuery: string;
}

function formFrom(settings: ExtensionSettings): FormState {
  const { webSearch, webFetch } = settings;
  return {
    searchProvider: webSearch.provider || "auto",
    deepseekBaseUrl: webSearch.deepseekBaseUrl,
    deepseekApiKey: "",
    clearDeepseekKey: false,
    searxngBaseUrl: webSearch.searxngBaseUrl,
    searxngApiKey: "",
    clearSearxngKey: false,
    searxngLanguage: webSearch.searxngLanguage,
    searxngCategories: webSearch.searxngCategories,
    safeSearch:
      webSearch.searxngSafeSearch === null
        ? "default"
        : String(webSearch.searxngSafeSearch),
    ollamaHost: webSearch.ollamaHost,
    fetchProvider: webFetch.provider || "auto",
    crawl4aiBaseUrl: webFetch.crawl4aiBaseUrl,
    crawl4aiApiKey: "",
    clearCrawl4aiKey: false,
    crawl4aiEndpoint: webFetch.crawl4aiEndpoint || "md",
    crawl4aiFilter: webFetch.crawl4aiFilter || "fit",
    crawl4aiQuery: webFetch.crawl4aiQuery,
  };
}

function Field({
  label,
  hint,
  className,
  children,
}: {
  label: string;
  hint?: string;
  className?: string;
  children: ReactNode;
}) {
  return (
    <label className={`flex flex-col gap-1 ${className ?? ""}`}>
      <span className="text-muted-foreground text-[11px]">{label}</span>
      {children}
      {hint && (
        <span className="text-subtle-foreground text-[10px] leading-relaxed">
          {hint}
        </span>
      )}
    </label>
  );
}

function SecretField({
  label,
  value,
  onChange,
  stored,
  clear,
  onClear,
  storedLabel,
  placeholder,
  hint,
  className,
}: {
  label: string;
  value: string;
  onChange: (value: string) => void;
  stored: boolean;
  clear: boolean;
  onClear: (clear: boolean) => void;
  storedLabel: string;
  placeholder: string;
  hint: string;
  className?: string;
}) {
  const { t } = useI18n();
  return (
    <div className={`flex flex-col gap-1 ${className ?? ""}`}>
      <span className="text-muted-foreground text-[11px]">{label}</span>
      <div className="flex items-center gap-2">
        <Input
          type="password"
          value={value}
          onChange={(e) => onChange(e.target.value)}
          placeholder={stored ? storedLabel : placeholder}
          className="h-8 flex-1 text-xs"
        />
        {stored && (
          <label className="text-muted-foreground flex shrink-0 items-center gap-1.5 text-[11px] select-none">
            <Checkbox
              checked={clear}
              onCheckedChange={(checked) => onClear(checked === true)}
            />
            {t("extensions.clearKey")}
          </label>
        )}
      </div>
      <span className="text-subtle-foreground text-[10px]">{hint}</span>
    </div>
  );
}

export default function WebBackendSettings({
  settings,
  onSaved,
}: {
  settings: ExtensionSettings;
  onSaved: (settings: ExtensionSettings) => void;
}) {
  const { t } = useI18n();
  const { toast } = useToast();
  const [form, setForm] = useState<FormState>(() => formFrom(settings));
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    setForm(formFrom(settings));
  }, [settings]);

  const patch = useCallback(
    <K extends keyof FormState>(key: K, value: FormState[K]) => {
      setForm((prev) => ({ ...prev, [key]: value }));
    },
    [],
  );

  const save = useCallback(async () => {
    setSaving(true);
    try {
      const result = await setWebExtensionConfig({
        search: {
          provider: form.searchProvider,
          deepseekBaseUrl: form.deepseekBaseUrl.trim() || null,
          deepseekApiKey: form.deepseekApiKey.trim() || null,
          clearDeepseekApiKey: form.clearDeepseekKey,
          searxngBaseUrl: form.searxngBaseUrl.trim() || null,
          searxngApiKey: form.searxngApiKey.trim() || null,
          clearSearxngApiKey: form.clearSearxngKey,
          searxngLanguage: form.searxngLanguage.trim() || null,
          searxngCategories: form.searxngCategories.trim() || null,
          searxngSafeSearch:
            form.safeSearch === "default" ? null : Number(form.safeSearch),
          ollamaHost: form.ollamaHost.trim() || null,
        },
        fetch: {
          provider: form.fetchProvider,
          crawl4aiBaseUrl: form.crawl4aiBaseUrl.trim() || null,
          crawl4aiApiKey: form.crawl4aiApiKey.trim() || null,
          clearCrawl4aiApiKey: form.clearCrawl4aiKey,
          crawl4aiEndpoint: form.crawl4aiEndpoint,
          crawl4aiFilter: form.crawl4aiFilter,
          crawl4aiQuery: form.crawl4aiQuery.trim() || null,
        },
      });
      onSaved(result);
      if (result.applied === false && result.warning) {
        toast({
          variant: "error",
          title: t("extensions.saveFailed"),
          description: result.warning,
        });
      } else {
        toast({ variant: "success", title: t("extensions.saved") });
      }
    } catch (e) {
      toast({
        variant: "error",
        title: t("extensions.saveFailed"),
        description: errorText(e),
      });
    } finally {
      setSaving(false);
    }
  }, [form, onSaved, t, toast]);

  const usesSearxng =
    form.searchProvider === "auto" || form.searchProvider === "searxng";
  const usesDeepseek =
    form.searchProvider === "auto" || form.searchProvider === "deepseek";
  const usesOllama =
    form.searchProvider === "auto" || form.searchProvider === "ollama";
  const usesCrawl4ai =
    form.fetchProvider === "auto" || form.fetchProvider === "crawl4ai";

  return (
    <div className="border-hairline flex flex-col gap-3 border-t pt-3">
      <div className="grid gap-2 sm:grid-cols-2">
        <Field label={t("extensions.searchProvider")}>
          <Select
            value={form.searchProvider}
            onValueChange={(value) => patch("searchProvider", value)}
          >
            <SelectTrigger className="h-8 text-xs">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {SEARCH_PROVIDERS.map((provider) => (
                <SelectItem key={provider} value={provider}>
                  {provider === "auto"
                    ? t("extensions.providerAuto")
                    : providerLabel(provider)}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </Field>

        {usesSearxng && (
          <>
            <Field
              label={t("extensions.searxngBaseUrl")}
              hint={t("extensions.searxngHint")}
            >
              <Input
                value={form.searxngBaseUrl}
                onChange={(e) => patch("searxngBaseUrl", e.target.value)}
                placeholder="http://localhost:8080"
                className="h-8 text-xs"
              />
            </Field>
            <Field label={t("extensions.searxngLanguage")}>
              <Input
                value={form.searxngLanguage}
                onChange={(e) => patch("searxngLanguage", e.target.value)}
                placeholder="zh-CN"
                className="h-8 text-xs"
              />
            </Field>
            <Field label={t("extensions.searxngCategories")}>
              <Input
                value={form.searxngCategories}
                onChange={(e) => patch("searxngCategories", e.target.value)}
                placeholder="general"
                className="h-8 text-xs"
              />
            </Field>
            <Field label={t("extensions.safeSearch")}>
              <Select
                value={form.safeSearch}
                onValueChange={(value) => patch("safeSearch", value)}
              >
                <SelectTrigger className="h-8 text-xs">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value="default">
                    {t("extensions.safeSearchDefault")}
                  </SelectItem>
                  <SelectItem value="0">
                    {t("extensions.safeSearchOff")}
                  </SelectItem>
                  <SelectItem value="1">
                    {t("extensions.safeSearchModerate")}
                  </SelectItem>
                  <SelectItem value="2">
                    {t("extensions.safeSearchStrict")}
                  </SelectItem>
                </SelectContent>
              </Select>
            </Field>
            <SecretField
              className="sm:col-span-2"
              label={t("extensions.searxngApiKey")}
              value={form.searxngApiKey}
              onChange={(value) => patch("searxngApiKey", value)}
              stored={settings.webSearch.hasSearxngKey}
              clear={form.clearSearxngKey}
              onClear={(clear) => patch("clearSearxngKey", clear)}
              storedLabel={t("extensions.keySet")}
              placeholder={t("extensions.keyPlaceholder")}
              hint={t("extensions.searxngKeyHint")}
            />
          </>
        )}

        {usesOllama && (
          <Field label={t("extensions.ollamaHost")}>
            <Input
              value={form.ollamaHost}
              onChange={(e) => patch("ollamaHost", e.target.value)}
              placeholder="http://localhost:11434"
              className="h-8 text-xs"
            />
          </Field>
        )}

        {usesDeepseek && (
          <>
            <Field label={t("extensions.deepseekBaseUrl")}>
              <Input
                value={form.deepseekBaseUrl}
                onChange={(e) => patch("deepseekBaseUrl", e.target.value)}
                placeholder="https://api.deepseek.com"
                className="h-8 text-xs"
              />
            </Field>
            <SecretField
              className="sm:col-span-2"
              label={t("extensions.deepseekApiKey")}
              value={form.deepseekApiKey}
              onChange={(value) => patch("deepseekApiKey", value)}
              stored={settings.webSearch.hasDeepSeekKey}
              clear={form.clearDeepseekKey}
              onClear={(clear) => patch("clearDeepseekKey", clear)}
              storedLabel={t("extensions.keySet")}
              placeholder={t("extensions.keyPlaceholder")}
              hint={t("extensions.deepseekKeyHint")}
            />
          </>
        )}
      </div>

      <div className="grid gap-2 border-t pt-3 sm:grid-cols-2">
        <Field label={t("extensions.fetchProvider")}>
          <Select
            value={form.fetchProvider}
            onValueChange={(value) => patch("fetchProvider", value)}
          >
            <SelectTrigger className="h-8 text-xs">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {FETCH_PROVIDERS.map((provider) => (
                <SelectItem key={provider} value={provider}>
                  {provider === "auto"
                    ? t("extensions.providerAuto")
                    : providerLabel(provider)}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </Field>

        {usesCrawl4ai && (
          <>
            <Field
              label={t("extensions.crawl4aiBaseUrl")}
              hint={t("extensions.crawl4aiHint")}
            >
              <Input
                value={form.crawl4aiBaseUrl}
                onChange={(e) => patch("crawl4aiBaseUrl", e.target.value)}
                placeholder="http://localhost:11235"
                className="h-8 text-xs"
              />
            </Field>
            <Field label={t("extensions.crawl4aiEndpoint")}>
              <Select
                value={form.crawl4aiEndpoint}
                onValueChange={(value) => patch("crawl4aiEndpoint", value)}
              >
                <SelectTrigger className="h-8 text-xs">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {CRAWL4AI_ENDPOINTS.map((endpoint) => (
                    <SelectItem key={endpoint} value={endpoint}>
                      {endpoint === "md"
                        ? t("extensions.crawl4aiEndpointMd")
                        : t("extensions.crawl4aiEndpointCrawl")}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </Field>
            {form.crawl4aiEndpoint === "md" && (
              <Field
                label={t("extensions.crawl4aiFilter")}
                hint={t("extensions.crawl4aiFilterHint")}
              >
                <Select
                  value={form.crawl4aiFilter}
                  onValueChange={(value) => patch("crawl4aiFilter", value)}
                >
                  <SelectTrigger className="h-8 text-xs">
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    {CRAWL4AI_FILTERS.map((filter) => (
                      <SelectItem key={filter} value={filter}>
                        {filter}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              </Field>
            )}
            {form.crawl4aiEndpoint === "md" &&
              form.crawl4aiFilter === "bm25" && (
                <Field label={t("extensions.crawl4aiQuery")}>
                  <Input
                    value={form.crawl4aiQuery}
                    onChange={(e) => patch("crawl4aiQuery", e.target.value)}
                    placeholder={t("extensions.crawl4aiQueryPlaceholder")}
                    className="h-8 text-xs"
                  />
                </Field>
              )}
            <SecretField
              className="sm:col-span-2"
              label={t("extensions.crawl4aiApiKey")}
              value={form.crawl4aiApiKey}
              onChange={(value) => patch("crawl4aiApiKey", value)}
              stored={settings.webFetch.hasCrawl4aiKey}
              clear={form.clearCrawl4aiKey}
              onClear={(clear) => patch("clearCrawl4aiKey", clear)}
              storedLabel={t("extensions.keySet")}
              placeholder={t("extensions.keyPlaceholder")}
              hint={t("extensions.crawl4aiKeyHint")}
            />
          </>
        )}

        {!usesCrawl4ai && (
          <p className="text-subtle-foreground text-[10px] leading-relaxed sm:col-span-2">
            {t("extensions.fetchSharedCredentials")}
          </p>
        )}
      </div>

      <div className="flex justify-end">
        <Button size="sm" variant="outline" onClick={save} disabled={saving}>
          {saving && <Loader2 className="size-3.5 animate-spin" />}
          {t("extensions.saveSettings")}
        </Button>
      </div>
    </div>
  );
}
