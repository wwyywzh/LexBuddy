import { useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { openUrl } from "@tauri-apps/plugin-opener";
import {
  BookOpen,
  CheckCircle2,
  Download,
  ExternalLink,
  Eye,
  EyeOff,
  Globe,
  Languages,
  Palette,
  Plus,
  RefreshCw,
  Save,
  Settings2,
  Sparkles,
  Trash2,
  X,
} from "lucide-react";
import { api } from "../lib/tauri";
import { DictionaryLibrary } from "./DictionaryLibrary";
import { isValidWebDictTemplate } from "./OnlineDictCard";
import type {
  AppConfig,
  ColorTheme,
  DictionaryInfo,
  FontSizeTier,
  RuntimeInfo,
  UpdateCheckResult,
  UpdateProgressEvent,
} from "../types";

export type SettingsSection = "general" | "dictionaries" | "online" | "ai" | "network" | "updater";

interface SettingsViewProps {
  config: AppConfig;
  runtimeInfo: RuntimeInfo | null;
  dictionaries: DictionaryInfo[];
  initialSection?: SettingsSection;
  onRefreshDictionaries: () => Promise<void>;
  onConfigSaved: (cfg: AppConfig) => void;
  onPreviewAppearance: (patch: Partial<Pick<AppConfig, "theme" | "color_theme" | "font_size">>) => void;
  onResetPreview: () => void;
  onOnlineCacheCleared?: () => void;
  onBack?: () => void;
}

const COLOR_THEMES: { id: ColorTheme; label: string; desc: string; swatch: string; surface: string }[] = [
  { id: "cobalt", label: "晴空蓝", desc: "清爽经典", swatch: "#2563eb", surface: "#f8fafc" },
  { id: "emerald", label: "森氧绿", desc: "清新护眼", swatch: "#059669", surface: "#f6fbf9" },
  { id: "violet", label: "暮光紫", desc: "现代极客", swatch: "#7c3aed", surface: "#f9f8fe" },
  { id: "amber", label: "暖纸杏", desc: "纸感阅读", swatch: "#d97706", surface: "#fbf8f2" },
  { id: "rose", label: "绯樱红", desc: "优雅活力", swatch: "#e11d48", surface: "#fdf8f9" },
  { id: "slate", label: "极简墨", desc: "黑白克制", swatch: "#334155", surface: "#f7f7f8" },
];

const FONT_SIZES: { id: FontSizeTier; label: string; sample: string }[] = [
  { id: "small", label: "小", sample: "Aa 紧凑" },
  { id: "normal", label: "正常", sample: "Aa 标准" },
  { id: "large", label: "大", sample: "Aa 舒适" },
  { id: "xlarge", label: "很大", sample: "Aa 醒目" },
];

const AI_PRESETS = [
  { name: "OpenAI", base_url: "https://api.openai.com/v1", model: "gpt-4o-mini" },
  { name: "DeepSeek", base_url: "https://api.deepseek.com/v1", model: "deepseek-chat" },
  { name: "OpenRouter", base_url: "https://openrouter.ai/api/v1", model: "openai/gpt-4o-mini" },
];

export function SettingsView({
  config,
  runtimeInfo,
  dictionaries,
  initialSection = "general",
  onRefreshDictionaries,
  onConfigSaved,
  onPreviewAppearance,
  onResetPreview,
  onOnlineCacheCleared,
  onBack,
}: SettingsViewProps) {
  const [section, setSection] = useState<SettingsSection>(initialSection);
  const [draft, setDraft] = useState<AppConfig>(config);
  const [showKey, setShowKey] = useState(false);
  const [saving, setSaving] = useState(false);
  const [toast, setToast] = useState<{ ok: boolean; msg: string } | null>(null);

  const [testingProxy, setTestingProxy] = useState(false);
  const [proxyTestMsg, setProxyTestMsg] = useState<{ ok: boolean; msg: string } | null>(null);

  const [testingAi, setTestingAi] = useState(false);
  const [aiTestMsg, setAiTestMsg] = useState<{ ok: boolean; msg: string } | null>(null);

  const [newWebName, setNewWebName] = useState("");
  const [newWebUrl, setNewWebUrl] = useState("");
  const [newWebLang, setNewWebLang] = useState<"en" | "ja" | "all">("en");

  const [checkingUpdate, setCheckingUpdate] = useState(false);
  const [updateInfo, setUpdateInfo] = useState<UpdateCheckResult | null>(null);
  const [updateError, setUpdateError] = useState<string | null>(null);
  const [installingUpdate, setInstallingUpdate] = useState(false);
  const [updateProgress, setUpdateProgress] = useState<UpdateProgressEvent | null>(null);
  const toastTimerRef = useRef<number | null>(null);
  const prevConfigRef = useRef<AppConfig>(config);

  useEffect(() => {
    const prev = prevConfigRef.current;
    prevConfigRef.current = config;

    // Preserve unsaved form edits when only titlebar flags (`always_on_top` / `default_window_mode`)
    // change externally while Settings is open (e.g. clicking Pin or Expand/Mini in the header).
    const onlyTitlebarChanged =
      prev.theme === config.theme &&
      prev.color_theme === config.color_theme &&
      prev.font_size === config.font_size &&
      prev.hotkey === config.hotkey &&
      prev.sleep_after_minutes === config.sleep_after_minutes &&
      prev.start_minimized === config.start_minimized &&
      prev.auto_start === config.auto_start &&
      prev.disable_mini_mode === config.disable_mini_mode &&
      prev.mini_max_dicts === config.mini_max_dicts &&
      JSON.stringify(prev.network) === JSON.stringify(config.network) &&
      JSON.stringify(prev.online_dict) === JSON.stringify(config.online_dict) &&
      JSON.stringify(prev.ai) === JSON.stringify(config.ai) &&
      JSON.stringify(prev.updater) === JSON.stringify(config.updater);

    if (onlyTitlebarChanged) {
      setDraft((cur) => ({
        ...cur,
        always_on_top:
          cur.always_on_top === prev.always_on_top
            ? config.always_on_top
            : cur.always_on_top,
        default_window_mode:
          cur.default_window_mode === prev.default_window_mode
            ? config.default_window_mode
            : cur.default_window_mode,
      }));
    } else {
      setDraft(config);
    }
  }, [config]);

  useEffect(() => {
    setSection(initialSection);
  }, [initialSection]);

  // Revert unsaved appearance previews and clear timers when navigating away from Settings
  useEffect(() => {
    return () => {
      onResetPreview();
      if (toastTimerRef.current !== null) {
        window.clearTimeout(toastTimerRef.current);
      }
    };
  }, [onResetPreview]);

  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;
    listen<UpdateProgressEvent>("updater://progress", (e) => {
      setUpdateProgress(e.payload);
    }).then((fn) => {
      if (disposed) {
        fn();
      } else {
        unlisten = fn;
      }
    });
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  const showToast = (ok: boolean, msg: string) => {
    if (toastTimerRef.current !== null) {
      window.clearTimeout(toastTimerRef.current);
    }
    setToast({ ok, msg });
    toastTimerRef.current = window.setTimeout(() => {
      setToast(null);
      toastTimerRef.current = null;
    }, 2600);
  };

  const updateAppearanceDraft = (
    patch: Partial<Pick<AppConfig, "theme" | "color_theme" | "font_size">>,
  ) => {
    setDraft((prev) => ({ ...prev, ...patch }));
    onPreviewAppearance(patch);
  };

  const handleSave = async () => {
    setSaving(true);
    try {
      const saved = await api.saveConfig(draft);
      onConfigSaved(saved);
      if (onBack) {
        onBack();
      } else {
        showToast(true, "设置已保存并立即生效");
      }
    } catch (e) {
      showToast(false, String(e));
    } finally {
      setSaving(false);
    }
  };

  const handleTestProxy = async () => {
    setTestingProxy(true);
    setProxyTestMsg(null);
    try {
      const msg = await api.testNetworkProxy(draft.network);
      setProxyTestMsg({ ok: true, msg });
    } catch (e) {
      setProxyTestMsg({ ok: false, msg: String(e) });
    } finally {
      setTestingProxy(false);
    }
  };

  const handleTestAi = async () => {
    setTestingAi(true);
    setAiTestMsg(null);
    try {
      const msg = await api.testAiConfig(draft.ai, draft.network);
      const hint =
        JSON.stringify(draft.ai) !== JSON.stringify(config.ai) ||
        JSON.stringify(draft.network) !== JSON.stringify(config.network)
          ? "（记得点击右上角「保存设置 *」使其生效）"
          : "";
      setAiTestMsg({ ok: true, msg: `${msg}${hint}` });
    } catch (e) {
      setAiTestMsg({ ok: false, msg: String(e) });
    } finally {
      setTestingAi(false);
    }
  };

  const handleClearAiCache = async () => {
    await api.clearAiCache();
    showToast(true, "已清空本地 AI 释义缓存");
  };

  const handleClearOnlineCache = async () => {
    try {
      await api.clearOnlineDictCache();
      onOnlineCacheCleared?.();
      showToast(true, "已清空在线词典缓存");
    } catch (e) {
      showToast(false, `清空缓存失败：${String(e)}`);
    }
  };

  const handleAddWebDict = () => {
    const name = newWebName.trim();
    const url = newWebUrl.trim();
    if (!name) {
      showToast(false, "请填写词典名称");
      return;
    }
    const validation = isValidWebDictTemplate(url);
    if (!validation.ok) {
      showToast(false, validation.reason);
      return;
    }
    const id =
      typeof crypto !== "undefined" && typeof crypto.randomUUID === "function"
        ? `custom-${crypto.randomUUID().slice(0, 8)}`
        : `custom-${Date.now()}`;
    setDraft((prev) => ({
      ...prev,
      online_dict: {
        ...prev.online_dict,
        web_dicts: [
          ...(prev.online_dict.web_dicts ?? []),
          {
            id,
            name,
            url_template: url,
            enabled: true,
            lang: newWebLang,
          },
        ],
      },
    }));
    setNewWebName("");
    setNewWebUrl("");
    setNewWebLang("en");
  };

  const handleCheckUpdate = async () => {
    setCheckingUpdate(true);
    setUpdateError(null);
    try {
      const res = await api.checkUpdate(draft.updater, draft.network);
      setUpdateInfo(res);
    } catch (e) {
      setUpdateError(String(e));
    } finally {
      setCheckingUpdate(false);
    }
  };

  const handleInstallPortable = async () => {
    if (!updateInfo?.portable_download_url) return;
    setInstallingUpdate(true);
    setUpdateError(null);
    try {
      // Persist updater/network edits only (merged onto saved config) without saving unrelated drafts
      const updaterOrNetChanged =
        JSON.stringify(draft.updater) !== JSON.stringify(config.updater) ||
        JSON.stringify(draft.network) !== JSON.stringify(config.network);
      if (updaterOrNetChanged) {
        const saved = await api.saveConfig({
          ...config,
          updater: draft.updater,
          network: draft.network,
        });
        // Keep unsaved edits in other tabs: update the baseline ref first so the [config]
        // effect treats this as an external sync rather than resetting the whole draft.
        prevConfigRef.current = saved;
        setDraft((cur) => ({
          ...cur,
          updater: saved.updater,
          network: saved.network,
        }));
        onConfigSaved(saved);
      }
      await api.installPortableUpdate();
    } catch (e) {
      setUpdateError(String(e));
      setInstallingUpdate(false);
    }
  };

  const handleOpenRelease = (url: string) => {
    openUrl(url).catch((e) => setUpdateError(`无法打开浏览器链接: ${String(e)}`));
  };

  const isDirty = JSON.stringify(draft) !== JSON.stringify(config);

  const inputCls =
    "w-full px-3 py-1.5 rounded-lg border text-xs outline-none focus:ring-2 focus:ring-blue-500/30";
  const compactInputCls =
    "w-full px-2.5 py-1 rounded-lg border text-xs outline-none focus:ring-2 focus:ring-blue-500/30";
  const inputStyle = {
    background: "var(--bg-app)",
    borderColor: "var(--border-subtle)",
    color: "var(--text-primary)",
  };

  return (
    <div className="h-full flex flex-col min-h-0">
      {/* Top Modal Header */}
      <div
        className="px-4 py-2.5 border-b flex items-center justify-between gap-2 shrink-0"
        style={{
          background: "var(--bg-sidebar)",
          borderColor: "var(--border-subtle)",
        }}
      >
        <div className="flex items-center gap-2 text-xs font-semibold">
          <Settings2 className="w-4 h-4" style={{ color: "var(--accent)" }} />
          <span>设置中心</span>
        </div>

        {onBack && (
          <button
            type="button"
            onClick={onBack}
            title="取消并关闭"
            aria-label="关闭设置"
            className="p-1 rounded-md cursor-pointer transition-colors hover:opacity-80"
            style={{ color: "var(--text-muted)" }}
          >
            <X className="w-4 h-4" />
          </button>
        )}
      </div>

      {/* Left Vertical Tabs + Right Stretchable Content */}
      <div className="flex-1 flex min-h-0">
        <aside
          className="w-32 sm:w-36 shrink-0 border-r p-1.5 flex flex-col gap-1 overflow-y-auto"
          style={{
            background: "var(--bg-sidebar)",
            borderColor: "var(--border-subtle)",
          }}
        >
          {(
            [
              ["general", "外观与常规", Palette],
              ["dictionaries", "词典管理", BookOpen],
              ["online", "在线词典", Languages],
              ["ai", "AI 配置", Sparkles],
              ["network", "网络代理", Globe],
              ["updater", "在线升级", Download],
            ] as const
          ).map(([key, label, Icon]) => {
            const active = section === key;
            return (
              <button
                key={key}
                onClick={() => setSection(key)}
                className="w-full px-2 py-2 rounded-lg text-xs font-medium flex items-center gap-1.5 text-left cursor-pointer transition-colors"
                style={{
                  background: active ? "var(--accent-soft)" : "transparent",
                  color: active ? "var(--accent-text)" : "var(--text-muted)",
                }}
              >
                <Icon className="w-3.5 h-3.5 shrink-0" />
                <span className="truncate">{label}</span>
              </button>
            );
          })}
        </aside>

        <div className="flex-1 min-w-0 min-h-0 flex flex-col">
          {toast && (
            <div
              className={`mx-4 mt-3 px-3 py-2 rounded-lg text-xs shrink-0 ${
                toast.ok
                  ? "bg-emerald-500/12 text-emerald-600 dark:text-emerald-400"
                  : "bg-rose-500/12 text-rose-500"
              }`}
            >
              {toast.msg}
            </div>
          )}

          {/* Body */}
          {section === "dictionaries" ? (
            <div className="flex-1 min-h-0">
              <DictionaryLibrary
                dictionaries={dictionaries}
                runtimeInfo={runtimeInfo}
                onRefresh={onRefreshDictionaries}
              />
            </div>
          ) : (
            <div className="flex-1 overflow-y-auto p-3.5 space-y-2.5 text-xs">
              {section === "general" && (
                <div className="w-full space-y-2.5">
            {/* Appearance: Color Themes + Font Size + Dark Mode + Mini Dict Count */}
            <div
              className="rounded-xl border p-3 space-y-2.5"
              style={{ background: "var(--bg-card)", borderColor: "var(--border-subtle)" }}
            >
              <div className="flex items-center justify-between gap-2">
                <div className="flex items-center gap-1.5 font-semibold text-xs">
                  <Palette className="w-3.5 h-3.5" style={{ color: "var(--accent)" }} />
                  <span>外观与显示</span>
                </div>
                <span className="text-[11px]" style={{ color: "var(--text-muted)" }}>
                  点击实时预览，记得保存
                </span>
              </div>

              {/* Color Theme Swatches */}
              <div className="space-y-1">
                <div className="text-[11px]" style={{ color: "var(--text-secondary)" }}>
                  配色主题
                </div>
                <div className="grid grid-cols-3 sm:grid-cols-6 gap-1.5">
                  {COLOR_THEMES.map((t) => {
                    const active = (draft.color_theme || "cobalt") === t.id;
                    return (
                      <button
                        key={t.id}
                        type="button"
                        title={t.desc}
                        onClick={() => updateAppearanceDraft({ color_theme: t.id })}
                        className="px-2 py-1.5 rounded-lg border flex items-center gap-1.5 cursor-pointer transition-all"
                        style={{
                          background: active ? "var(--accent-soft)" : "var(--bg-app)",
                          borderColor: active ? "var(--accent)" : "var(--border-subtle)",
                          color: active ? "var(--accent-text)" : "var(--text-primary)",
                        }}
                      >
                        <span
                          className="w-3 h-3 rounded-full shrink-0 border"
                          style={{
                            background: t.swatch,
                            borderColor: "rgba(0,0,0,0.12)",
                          }}
                        />
                        <span className="font-medium truncate text-[11px]">{t.label}</span>
                      </button>
                    );
                  })}
                </div>
              </div>

              {/* Font Size + Mini Dict Count */}
              <div className="grid grid-cols-1 sm:grid-cols-2 gap-2.5">
                <div className="space-y-1">
                  <div className="text-[11px]" style={{ color: "var(--text-secondary)" }}>
                    UI 与正文大小
                  </div>
                  <div className="grid grid-cols-4 gap-1">
                    {FONT_SIZES.map((f) => {
                      const active = (draft.font_size || "normal") === f.id;
                      return (
                        <button
                          key={f.id}
                          type="button"
                          title={f.sample}
                          onClick={() => updateAppearanceDraft({ font_size: f.id })}
                          className="py-1 px-1.5 rounded-lg border text-center cursor-pointer transition-all font-medium text-[11px]"
                          style={{
                            background: active ? "var(--accent-soft)" : "var(--bg-app)",
                            borderColor: active ? "var(--accent)" : "var(--border-subtle)",
                            color: active ? "var(--accent-text)" : "var(--text-primary)",
                          }}
                        >
                          {f.label}
                        </button>
                      );
                    })}
                  </div>
                </div>

                <div className={`space-y-1 ${draft.disable_mini_mode ? "opacity-45" : ""}`}>
                  <div
                    className="text-[11px]"
                    style={{ color: "var(--text-secondary)" }}
                    title="按词典管理中的排序展示前 N 本命中词典，未命中自动顺延"
                  >
                    迷你展开词典数（按排序顺延）
                  </div>
                  <div className="grid grid-cols-3 gap-1">
                    {[
                      { value: 1, label: "1 本" },
                      { value: 2, label: "2 本" },
                      { value: 3, label: "3 本" },
                    ].map((opt) => {
                      const currentVal = Math.min(3, Math.max(1, draft.mini_max_dicts || 1));
                      const active = currentVal === opt.value;
                      return (
                        <button
                          key={opt.value}
                          type="button"
                          disabled={draft.disable_mini_mode}
                          onClick={() => setDraft({ ...draft, mini_max_dicts: opt.value })}
                          className="py-1 px-1.5 rounded-lg border text-center cursor-pointer disabled:cursor-not-allowed transition-all font-medium text-[11px]"
                          style={{
                            background: active ? "var(--accent-soft)" : "var(--bg-app)",
                            borderColor: active ? "var(--accent)" : "var(--border-subtle)",
                            color: active ? "var(--accent-text)" : "var(--text-primary)",
                          }}
                        >
                          {opt.label}
                        </button>
                      );
                    })}
                  </div>
                </div>
              </div>

              {/* Light / Dark Mode + Default Window Mode */}
              <div className="grid grid-cols-2 gap-2">
                <label className="space-y-1 block">
                  <span className="text-[11px]" style={{ color: "var(--text-secondary)" }}>
                    明暗模式
                  </span>
                  <select
                    value={draft.theme}
                    onChange={(e) => updateAppearanceDraft({ theme: e.target.value })}
                    className={compactInputCls}
                    style={inputStyle}
                  >
                    <option value="system">跟随系统</option>
                    <option value="light">亮色模式</option>
                    <option value="dark">暗色模式</option>
                  </select>
                </label>

                <label className={`space-y-1 block ${draft.disable_mini_mode ? "opacity-45" : ""}`}>
                  <span className="text-[11px]" style={{ color: "var(--text-secondary)" }}>
                    默认唤起形态
                  </span>
                  <select
                    disabled={draft.disable_mini_mode}
                    value={draft.disable_mini_mode ? "workspace" : draft.default_window_mode}
                    onChange={(e) =>
                      setDraft({ ...draft, default_window_mode: e.target.value })
                    }
                    className={`${compactInputCls} disabled:cursor-not-allowed`}
                    style={inputStyle}
                  >
                    <option value="mini">迷你悬浮卡片</option>
                    <option value="workspace">完整双栏工作台</option>
                  </select>
                </label>
              </div>

              <label className="flex items-center gap-2 cursor-pointer pt-0.5 text-[11px]">
                <input
                  type="checkbox"
                  checked={draft.disable_mini_mode}
                  onChange={(e) =>
                    setDraft({
                      ...draft,
                      disable_mini_mode: e.target.checked,
                      default_window_mode: e.target.checked
                        ? "workspace"
                        : draft.default_window_mode,
                    })
                  }
                  className="accent-blue-600"
                />
                <span>禁用迷你模式（始终使用完整工作台，隐藏右上角切换按钮）</span>
              </label>
            </div>

            {/* Tray & Shortcut Behavior */}
            <div
              className="rounded-xl border p-3 space-y-2.5"
              style={{ background: "var(--bg-card)", borderColor: "var(--border-subtle)" }}
            >
              <div className="font-semibold text-xs">托盘常驻与快捷键</div>

              <div className="grid grid-cols-1 sm:grid-cols-2 gap-2">
                <label className="space-y-1 block">
                  <span className="text-[11px]" style={{ color: "var(--text-secondary)" }}>
                    全局快捷键（留空禁用）
                  </span>
                  <input
                    type="text"
                    value={draft.hotkey}
                    onChange={(e) => setDraft({ ...draft, hotkey: e.target.value })}
                    placeholder="Alt+Space / Ctrl+Alt+D"
                    className={`${compactInputCls} font-mono`}
                    style={inputStyle}
                  />
                </label>

                <label className="space-y-1 block">
                  <span className="text-[11px]" style={{ color: "var(--text-secondary)" }}>
                    托盘深度休眠
                  </span>
                  <select
                    value={draft.sleep_after_minutes}
                    onChange={(e) =>
                      setDraft({
                        ...draft,
                        sleep_after_minutes: Number(e.target.value),
                      })
                    }
                    className={compactInputCls}
                    style={inputStyle}
                  >
                    <option value={1}>隐藏 1 分钟后释放</option>
                    <option value={3}>隐藏 3 分钟后释放（推荐）</option>
                    <option value={10}>隐藏 10 分钟后释放</option>
                    <option value={0}>永不销毁窗口（秒开）</option>
                  </select>
                </label>
              </div>

              {runtimeInfo?.hotkey_error && (
                <div className="px-2.5 py-1.5 rounded-lg text-[11px] bg-amber-500/12 text-amber-600 dark:text-amber-400">
                  {runtimeInfo.hotkey_error}
                </div>
              )}

              <div className="space-y-1.5 pt-0.5 text-[11px]">
                {(!runtimeInfo || runtimeInfo.platform === "windows") && (
                  <label className="flex items-center gap-2 cursor-pointer">
                    <input
                      type="checkbox"
                      checked={draft.auto_start}
                      onChange={(e) => setDraft({ ...draft, auto_start: e.target.checked })}
                      className="accent-blue-600"
                    />
                    <span>开机自动启动并静默最小化到系统托盘</span>
                  </label>
                )}

                <label className="flex items-center gap-2 cursor-pointer">
                  <input
                    type="checkbox"
                    checked={draft.start_minimized}
                    onChange={(e) =>
                      setDraft({ ...draft, start_minimized: e.target.checked })
                    }
                    className="accent-blue-600"
                  />
                  <span>手动启动时也直接隐藏到托盘</span>
                </label>
              </div>
            </div>
          </div>
        )}

        {section === "online" && (
          <div className="w-full space-y-3">
            <div
              className="rounded-xl border p-4 space-y-3.5"
              style={{ background: "var(--bg-card)", borderColor: "var(--border-subtle)" }}
            >
              <div className="flex items-center justify-between gap-2">
                <div className="flex items-center gap-2 font-semibold text-sm">
                  <Languages className="w-4 h-4" style={{ color: "var(--accent)" }} />
                  <span>在线词典 API</span>
                </div>
                <label className="inline-flex items-center gap-2 cursor-pointer text-xs">
                  <input
                    type="checkbox"
                    checked={draft.online_dict.enabled}
                    onChange={(e) =>
                      setDraft({
                        ...draft,
                        online_dict: { ...draft.online_dict, enabled: e.target.checked },
                      })
                    }
                    className="accent-blue-600"
                  />
                  <span>启用在线词典卡片</span>
                </label>
              </div>

              <div
                className={`space-y-3.5 ${!draft.online_dict.enabled ? "opacity-50 pointer-events-none" : ""}`}
              >
                <label className="space-y-1 block">
                  <span style={{ color: "var(--text-secondary)" }}>自动触发策略</span>
                  <select
                    disabled={!draft.online_dict.enabled}
                    value={draft.online_dict.trigger_mode}
                    onChange={(e) =>
                      setDraft({
                        ...draft,
                        online_dict: { ...draft.online_dict, trigger_mode: e.target.value },
                      })
                    }
                    className={inputCls}
                    style={inputStyle}
                  >
                    <option value="fallback">仅在本地词典无结果时自动查询（推荐）</option>
                    <option value="always">每次查词同时查询在线词典</option>
                    <option value="manual">仅手动点击触发</option>
                  </select>
                </label>

                <div className="space-y-2 pt-1">
                  <div style={{ color: "var(--text-secondary)" }}>启用接口</div>
                  <label className="flex items-start gap-2.5 cursor-pointer">
                    <input
                      type="checkbox"
                      disabled={!draft.online_dict.enabled}
                      checked={draft.online_dict.enable_en_api}
                      onChange={(e) =>
                        setDraft({
                          ...draft,
                          online_dict: { ...draft.online_dict, enable_en_api: e.target.checked },
                        })
                      }
                      className="accent-blue-600 mt-0.5"
                    />
                    <span>
                      <span className="font-medium">Free Dictionary（英英）</span>
                      <span className="block text-[11px]" style={{ color: "var(--text-muted)" }}>
                        官方免 Key 接口，含音标、真人发音音频、释义与例句。
                      </span>
                    </span>
                  </label>

                  <label className="flex items-start gap-2.5 cursor-pointer">
                    <input
                      type="checkbox"
                      disabled={!draft.online_dict.enabled}
                      checked={draft.online_dict.enable_ja_api}
                      onChange={(e) =>
                        setDraft({
                          ...draft,
                          online_dict: { ...draft.online_dict, enable_ja_api: e.target.checked },
                        })
                      }
                      className="accent-blue-600 mt-0.5"
                    />
                    <span>
                      <span className="font-medium">Jisho（日英）</span>
                      <span className="block text-[11px]" style={{ color: "var(--text-muted)" }}>
                        基于 JMdict，支持假名读音、常用词与 JLPT 等级标签。
                      </span>
                    </span>
                  </label>

                  <label className="flex items-start gap-2.5 cursor-pointer">
                    <input
                      type="checkbox"
                      disabled={!draft.online_dict.enabled}
                      checked={Boolean(draft.online_dict.enable_youdao_api)}
                      onChange={(e) =>
                        setDraft({
                          ...draft,
                          online_dict: { ...draft.online_dict, enable_youdao_api: e.target.checked },
                        })
                      }
                      className="accent-blue-600 mt-0.5"
                    />
                    <span>
                      <span className="font-medium">有道词典（英汉 / 日汉，实验性）</span>
                      <span className="block text-[11px]" style={{ color: "var(--text-muted)" }}>
                        默认关闭。使用公开非官方 JSON 接口，可能触发限流或 403；建议配合本地缓存使用。
                      </span>
                    </span>
                  </label>
                </div>

                <div className="flex flex-wrap items-center justify-between gap-2 pt-1 border-t" style={{ borderColor: "var(--border-subtle)" }}>
                  <label className="inline-flex items-center gap-2 cursor-pointer">
                    <input
                      type="checkbox"
                      disabled={!draft.online_dict.enabled}
                      checked={draft.online_dict.cache_enabled}
                      onChange={(e) =>
                        setDraft({
                          ...draft,
                          online_dict: { ...draft.online_dict, cache_enabled: e.target.checked },
                        })
                      }
                      className="accent-blue-600"
                    />
                    <span>将在线释义缓存到本地 SQLite</span>
                  </label>
                  <button
                    type="button"
                    disabled={!draft.online_dict.enabled}
                    onClick={handleClearOnlineCache}
                    className="inline-flex items-center gap-1 px-2.5 py-1.5 rounded-lg cursor-pointer"
                    style={{ background: "var(--bg-tag)", color: "var(--text-secondary)" }}
                  >
                    <Trash2 className="w-3 h-3" />
                    <span>清空在线缓存</span>
                  </button>
                </div>
              </div>
            </div>

            {/* Web Dictionary URL Templates */}
            <div
              className="rounded-xl border p-4 space-y-3"
              style={{ background: "var(--bg-card)", borderColor: "var(--border-subtle)" }}
            >
              <div className="flex items-center justify-between gap-2">
                <div className="flex items-center gap-2 font-semibold text-sm">
                  <ExternalLink className="w-4 h-4" style={{ color: "var(--accent)" }} />
                  <span>网页词典 URL 模板</span>
                </div>
                <span className="text-[11px]" style={{ color: "var(--text-muted)" }}>
                  使用 <code className="font-mono">{"{word}"}</code> 作为词条占位符
                </span>
              </div>

              <div className="space-y-1.5">
                {(draft.online_dict.web_dicts ?? []).map((item) => (
                  <div
                    key={item.id}
                    className="flex items-center gap-2 px-2.5 py-1.5 rounded-lg border"
                    style={{ background: "var(--bg-app)", borderColor: "var(--border-subtle)" }}
                  >
                    <input
                      type="checkbox"
                      checked={item.enabled}
                      onChange={(e) =>
                        setDraft({
                          ...draft,
                          online_dict: {
                            ...draft.online_dict,
                            web_dicts: (draft.online_dict.web_dicts ?? []).map((w) =>
                              w.id === item.id ? { ...w, enabled: e.target.checked } : w,
                            ),
                          },
                        })
                      }
                      className="accent-blue-600 shrink-0"
                    />
                    <span className="font-medium shrink-0">{item.name}</span>
                    <span
                      className="text-[10px] px-1.5 py-0.5 rounded uppercase shrink-0"
                      style={{ background: "var(--bg-tag)", color: "var(--text-muted)" }}
                    >
                      {item.lang === "ja" ? "JA" : item.lang === "en" ? "EN" : "ALL"}
                    </span>
                    <span
                      className="flex-1 min-w-0 truncate font-mono text-[11px]"
                      style={{ color: "var(--text-muted)" }}
                      title={item.url_template}
                    >
                      {item.url_template}
                    </span>
                    <button
                      type="button"
                      onClick={() =>
                        setDraft({
                          ...draft,
                          online_dict: {
                            ...draft.online_dict,
                            web_dicts: (draft.online_dict.web_dicts ?? []).filter((w) => w.id !== item.id),
                          },
                        })
                      }
                      title="删除模板"
                      className="p-1 rounded hover:text-rose-500 cursor-pointer shrink-0"
                      style={{ color: "var(--text-muted)" }}
                    >
                      <Trash2 className="w-3.5 h-3.5" />
                    </button>
                  </div>
                ))}
              </div>

              <div className="grid grid-cols-1 sm:grid-cols-[120px_76px_1fr_auto] gap-2 pt-1">
                <input
                  type="text"
                  value={newWebName}
                  onChange={(e) => setNewWebName(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter" && !e.nativeEvent.isComposing) {
                      e.preventDefault();
                      handleAddWebDict();
                    }
                  }}
                  placeholder="词典名称"
                  className={compactInputCls}
                  style={inputStyle}
                />
                <select
                  value={newWebLang}
                  onChange={(e) => setNewWebLang(e.target.value as "en" | "ja" | "all")}
                  className={compactInputCls}
                  style={inputStyle}
                >
                  <option value="en">英语</option>
                  <option value="ja">日语</option>
                  <option value="all">通用</option>
                </select>
                <input
                  type="text"
                  value={newWebUrl}
                  onChange={(e) => setNewWebUrl(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter" && !e.nativeEvent.isComposing) {
                      e.preventDefault();
                      handleAddWebDict();
                    }
                  }}
                  placeholder="https://example.com/dict?q={word}"
                  className={`${compactInputCls} font-mono`}
                  style={inputStyle}
                />
                <button
                  type="button"
                  onClick={handleAddWebDict}
                  className="inline-flex items-center justify-center gap-1 px-2.5 py-1 rounded-lg font-medium cursor-pointer shrink-0"
                  style={{ background: "var(--accent-soft)", color: "var(--accent-text)" }}
                >
                  <Plus className="w-3.5 h-3.5" />
                  <span>添加</span>
                </button>
              </div>
            </div>
          </div>
        )}

        {section === "network" && (
          <div className="w-full space-y-3">
            <div
              className="rounded-xl border p-4 space-y-4"
              style={{ background: "var(--bg-card)", borderColor: "var(--border-subtle)" }}
            >
              <div className="flex items-center gap-2 font-semibold text-sm">
                <Globe className="w-4 h-4" style={{ color: "var(--accent)" }} />
                <span>网络代理设置（HTTP / HTTPS / SOCKS5）</span>
              </div>

              <p style={{ color: "var(--text-muted)" }}>
                统一控制 LexBuddy 的对外网络请求（在线词典 API、OpenAI Compatible API 与 GitHub 在线升级），支持 Clash、v2rayN、sing-box 等本地代理端口。
              </p>

              {/* Mode Selector */}
              <div className="grid grid-cols-1 sm:grid-cols-3 gap-2">
                {(
                  [
                    ["system", "跟随系统代理"],
                    ["direct", "直连网络"],
                    ["custom", "自定义代理"],
                  ] as const
                ).map(([modeKey, title]) => {
                  const active = (draft.network?.proxy_mode || "system") === modeKey;
                  return (
                    <button
                      key={modeKey}
                      type="button"
                      onClick={() =>
                        setDraft({
                          ...draft,
                          network: { ...draft.network, proxy_mode: modeKey },
                        })
                      }
                      className="px-3 py-2 rounded-xl border text-center cursor-pointer transition-all"
                      style={{
                        background: active ? "var(--accent-soft)" : "var(--bg-app)",
                        borderColor: active ? "var(--accent)" : "var(--border-subtle)",
                      }}
                    >
                      <div className="font-semibold">{title}</div>
                    </button>
                  );
                })}
              </div>

              {draft.network?.proxy_mode === "custom" && (
                <label className="space-y-1 block pt-1">
                  <span style={{ color: "var(--text-secondary)" }}>
                    代理地址（支持 <code className="font-mono">http://</code>、<code className="font-mono">https://</code>、<code className="font-mono">socks5://</code>、<code className="font-mono">socks5h://</code>）
                  </span>
                  <input
                    type="text"
                    value={draft.network.proxy_url}
                    onChange={(e) =>
                      setDraft({
                        ...draft,
                        network: { ...draft.network, proxy_url: e.target.value },
                      })
                    }
                    placeholder="例如 http://127.0.0.1:7890 或 socks5://127.0.0.1:10808"
                    className={`${inputCls} font-mono`}
                    style={inputStyle}
                  />
                </label>
              )}

              {/* Scope Toggles */}
              <div className="space-y-2 pt-1">
                <div style={{ color: "var(--text-secondary)" }}>代理生效范围</div>
                <label className="flex items-center gap-2.5 cursor-pointer">
                  <input
                    type="checkbox"
                    checked={draft.network.apply_to_online_dict}
                    onChange={(e) =>
                      setDraft({
                        ...draft,
                        network: { ...draft.network, apply_to_online_dict: e.target.checked },
                      })
                    }
                    className="accent-blue-600"
                  />
                  <span>应用于在线词典 API 请求（Free Dictionary、Jisho、有道）</span>
                </label>

                <label className="flex items-center gap-2.5 cursor-pointer">
                  <input
                    type="checkbox"
                    checked={draft.network.apply_to_ai}
                    onChange={(e) =>
                      setDraft({
                        ...draft,
                        network: { ...draft.network, apply_to_ai: e.target.checked },
                      })
                    }
                    className="accent-blue-600"
                  />
                  <span>应用于 OpenAI Compatible API 请求（若使用本地或内网接口可关闭此项）</span>
                </label>

                <label className="flex items-center gap-2.5 cursor-pointer">
                  <input
                    type="checkbox"
                    checked={draft.network.apply_to_updater}
                    onChange={(e) =>
                      setDraft({
                        ...draft,
                        network: { ...draft.network, apply_to_updater: e.target.checked },
                      })
                    }
                    className="accent-blue-600"
                  />
                  <span>应用于 GitHub 在线更新检查与便携程序下载</span>
                </label>
              </div>

              <div className="flex items-center justify-between gap-2 pt-1">
                <span style={{ color: "var(--text-muted)" }}>
                  测试目标：<code className="font-mono">https://api.github.com/zen</code>
                </span>
                <button
                  type="button"
                  onClick={handleTestProxy}
                  disabled={testingProxy}
                  className="px-3 py-1.5 rounded-lg font-medium cursor-pointer disabled:opacity-50"
                  style={{ background: "var(--accent-soft)", color: "var(--accent-text)" }}
                >
                  {testingProxy ? "测试连通性..." : "测试代理连通性"}
                </button>
              </div>

              {proxyTestMsg && (
                <div
                  className={`px-3 py-2 rounded-lg text-xs ${
                    proxyTestMsg.ok
                      ? "bg-emerald-500/12 text-emerald-600 dark:text-emerald-400"
                      : "bg-rose-500/12 text-rose-500"
                  }`}
                >
                  {proxyTestMsg.msg}
                </div>
              )}
            </div>
          </div>
        )}

        {section === "ai" && (
          <div className="w-full space-y-3">
            <div
              className="rounded-xl border p-4 space-y-3.5"
              style={{ background: "var(--bg-card)", borderColor: "var(--border-subtle)" }}
            >
              <div className="flex items-center justify-between gap-2">
                <div className="flex items-center gap-2 font-semibold text-sm">
                  <Sparkles className="w-4 h-4" style={{ color: "var(--accent)" }} />
                  <span>AI 配置</span>
                </div>
                <label className="inline-flex items-center gap-2 cursor-pointer text-xs">
                  <input
                    type="checkbox"
                    checked={draft.ai.enabled}
                    onChange={(e) =>
                      setDraft({
                        ...draft,
                        ai: { ...draft.ai, enabled: e.target.checked },
                      })
                    }
                    className="accent-blue-600"
                  />
                  <span>启用 AI 卡片</span>
                </label>
              </div>

              {/* Presets */}
              <div className="flex flex-wrap items-center gap-1.5">
                <span style={{ color: "var(--text-muted)" }}>快速填入预设：</span>
                {AI_PRESETS.map((p) => (
                  <button
                    key={p.name}
                    onClick={() =>
                      setDraft({
                        ...draft,
                        ai: { ...draft.ai, base_url: p.base_url, model: p.model },
                      })
                    }
                    className="px-2 py-1 rounded-md cursor-pointer hover:opacity-85"
                    style={{ background: "var(--bg-tag)", color: "var(--text-secondary)" }}
                  >
                    {p.name}
                  </button>
                ))}
              </div>

              <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                <label className="space-y-1 block">
                  <span style={{ color: "var(--text-secondary)" }}>API Base URL</span>
                  <input
                    type="text"
                    value={draft.ai.base_url}
                    onChange={(e) =>
                      setDraft({
                        ...draft,
                        ai: { ...draft.ai, base_url: e.target.value },
                      })
                    }
                    placeholder="https://api.openai.com/v1"
                    className={`${inputCls} font-mono`}
                    style={inputStyle}
                  />
                </label>

                <label className="space-y-1 block">
                  <span style={{ color: "var(--text-secondary)" }}>模型名称 (Model)</span>
                  <input
                    type="text"
                    value={draft.ai.model}
                    onChange={(e) =>
                      setDraft({
                        ...draft,
                        ai: { ...draft.ai, model: e.target.value },
                      })
                    }
                    placeholder="gpt-4o-mini / deepseek-chat"
                    className={`${inputCls} font-mono`}
                    style={inputStyle}
                  />
                </label>
              </div>

              <label className="space-y-1 block">
                <span style={{ color: "var(--text-secondary)" }}>API Key</span>
                <div className="relative">
                  <input
                    type={showKey ? "text" : "password"}
                    value={draft.ai.api_key}
                    onChange={(e) =>
                      setDraft({
                        ...draft,
                        ai: { ...draft.ai, api_key: e.target.value },
                      })
                    }
                    placeholder="sk-..."
                    className={`${inputCls} font-mono pr-9`}
                    style={inputStyle}
                  />
                  <button
                    type="button"
                    onClick={() => setShowKey((v) => !v)}
                    className="absolute right-2.5 top-1/2 -translate-y-1/2 cursor-pointer"
                    style={{ color: "var(--text-muted)" }}
                  >
                    {showKey ? <EyeOff className="w-3.5 h-3.5" /> : <Eye className="w-3.5 h-3.5" />}
                  </button>
                </div>
              </label>

              <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                <label className="space-y-1 block">
                  <span style={{ color: "var(--text-secondary)" }}>触发策略</span>
                  <select
                    value={draft.ai.trigger_mode}
                    onChange={(e) =>
                      setDraft({
                        ...draft,
                        ai: { ...draft.ai, trigger_mode: e.target.value },
                      })
                    }
                    className={inputCls}
                    style={inputStyle}
                  >
                    <option value="sentence_auto">查单词手动点 / 输入长句自动触发（推荐）</option>
                    <option value="manual">仅手动点击触发（最省 Token）</option>
                    <option value="always">每次查词自动流式触发</option>
                  </select>
                </label>

                <label className="space-y-1 block">
                  <span style={{ color: "var(--text-secondary)" }}>
                    Temperature ({draft.ai.temperature.toFixed(1)})
                  </span>
                  <input
                    type="range"
                    min={0}
                    max={1}
                    step={0.1}
                    value={draft.ai.temperature}
                    onChange={(e) =>
                      setDraft({
                        ...draft,
                        ai: { ...draft.ai, temperature: Number(e.target.value) },
                      })
                    }
                    className="w-full accent-blue-600 mt-1.5"
                  />
                </label>
              </div>

              <label className="space-y-1 block">
                <span style={{ color: "var(--text-secondary)" }}>System Prompt 模板</span>
                <textarea
                  rows={4}
                  value={draft.ai.system_prompt}
                  onChange={(e) =>
                    setDraft({
                      ...draft,
                      ai: { ...draft.ai, system_prompt: e.target.value },
                    })
                  }
                  className={`${inputCls} resize-y leading-relaxed`}
                  style={inputStyle}
                />
              </label>

              <div className="space-y-2 pt-1">
                <label className="flex items-center gap-2 cursor-pointer">
                  <input
                    type="checkbox"
                    checked={draft.ai.disable_thinking}
                    onChange={(e) =>
                      setDraft({
                        ...draft,
                        ai: { ...draft.ai, disable_thinking: e.target.checked },
                      })
                    }
                    className="accent-blue-600"
                  />
                  <span>
                    关闭模型思考（对支持非思考模式的模型禁用思维链，加快首字与整体响应速度）
                  </span>
                </label>

                <div className="flex flex-wrap items-center justify-between gap-2">
                  <label className="inline-flex items-center gap-2 cursor-pointer">
                    <input
                      type="checkbox"
                      checked={draft.ai.cache_enabled}
                      onChange={(e) =>
                        setDraft({
                          ...draft,
                          ai: { ...draft.ai, cache_enabled: e.target.checked },
                        })
                      }
                      className="accent-blue-600"
                    />
                    <span>将 AI 释义缓存到本地 SQLite（重复查词零耗费）</span>
                  </label>

                  <div className="flex items-center gap-2">
                    <button
                      onClick={handleClearAiCache}
                      className="inline-flex items-center gap-1 px-2.5 py-1.5 rounded-lg cursor-pointer"
                      style={{ background: "var(--bg-tag)", color: "var(--text-secondary)" }}
                    >
                      <Trash2 className="w-3.5 h-3.5" />
                      清空缓存
                    </button>
                    <button
                      onClick={handleTestAi}
                      disabled={testingAi}
                      className="px-3 py-1.5 rounded-lg font-medium cursor-pointer disabled:opacity-50"
                      style={{ background: "var(--accent-soft)", color: "var(--accent-text)" }}
                    >
                      {testingAi ? "测试中..." : "测试连接"}
                    </button>
                  </div>
                </div>
              </div>

              {aiTestMsg && (
                <div
                  className={`px-3 py-2 rounded-lg text-xs ${
                    aiTestMsg.ok
                      ? "bg-emerald-500/12 text-emerald-600 dark:text-emerald-400"
                      : "bg-rose-500/12 text-rose-500"
                  }`}
                >
                  {aiTestMsg.msg}
                </div>
              )}
            </div>
          </div>
        )}

        {section === "updater" && (
          <div className="w-full space-y-3">
            {/* Portable Runtime Status */}
            {runtimeInfo && (
              <div
                className="rounded-xl border p-4 space-y-2"
                style={{ background: "var(--bg-card)", borderColor: "var(--border-subtle)" }}
              >
                <div className="flex items-center justify-between">
                  <span className="font-semibold text-sm">运行环境与便携目录</span>
                  <span
                    className="px-2 py-0.5 rounded-full text-xs font-medium"
                    style={{
                      background: runtimeInfo.is_portable
                        ? "rgba(16, 185, 129, 0.14)"
                        : "var(--bg-tag)",
                      color: runtimeInfo.is_portable ? "#10b981" : "var(--text-muted)",
                    }}
                  >
                    {runtimeInfo.is_portable ? "便携模式（同目录 data/）" : "标准系统目录模式"}
                  </span>
                </div>
                <div className="grid grid-cols-1 gap-1 font-mono text-xs select-text" style={{ color: "var(--text-muted)" }}>
                  <div>当前版本：v{runtimeInfo.version} ({runtimeInfo.platform})</div>
                  <div className="truncate">程序路径：{runtimeInfo.exe_path}</div>
                  <div className="truncate">数据目录：{runtimeInfo.data_dir}</div>
                  <div className="truncate">词典目录：{runtimeInfo.local_dicts_dir}</div>
                </div>
              </div>
            )}

            {/* Online Updater Card */}
            <div
              className="rounded-xl border p-4 space-y-3.5"
              style={{ background: "var(--bg-card)", borderColor: "var(--border-subtle)" }}
            >
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div>
                  <div className="font-semibold text-sm">在线升级（GitHub Releases）</div>
                  <p className="mt-0.5" style={{ color: "var(--text-muted)" }}>
                    便携单文件 <code className="font-mono">LexBuddy.exe</code> 支持校验 SHA-256 后一键原地替换并自动重启。
                  </p>
                </div>
                <button
                  onClick={handleCheckUpdate}
                  disabled={checkingUpdate || installingUpdate}
                  className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-lg font-medium text-white cursor-pointer disabled:opacity-50"
                  style={{ background: "var(--accent)" }}
                >
                  <RefreshCw className={`w-3.5 h-3.5 ${checkingUpdate ? "animate-spin" : ""}`} />
                  {checkingUpdate ? "检查中..." : "立即检查更新"}
                </button>
              </div>

              <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                <label className="space-y-1 block">
                  <span style={{ color: "var(--text-secondary)" }}>GitHub 仓库</span>
                  <input
                    type="text"
                    value={draft.updater.repo}
                    onChange={(e) =>
                      setDraft({
                        ...draft,
                        updater: { ...draft.updater, repo: e.target.value },
                      })
                    }
                    className={`${inputCls} font-mono`}
                    style={inputStyle}
                  />
                </label>

                <label className="space-y-1 block">
                  <span style={{ color: "var(--text-secondary)" }}>下载镜像前缀（可选，也可在「网络代理」配代理）</span>
                  <input
                    type="text"
                    value={draft.updater.proxy_prefix}
                    onChange={(e) =>
                      setDraft({
                        ...draft,
                        updater: { ...draft.updater, proxy_prefix: e.target.value },
                      })
                    }
                    placeholder="留空直连，如 https://ghfast.top/"
                    className={`${inputCls} font-mono`}
                    style={inputStyle}
                  />
                </label>
              </div>

              <label className="inline-flex items-center gap-2 cursor-pointer">
                <input
                  type="checkbox"
                  checked={draft.updater.auto_check}
                  onChange={(e) =>
                    setDraft({
                      ...draft,
                      updater: { ...draft.updater, auto_check: e.target.checked },
                    })
                  }
                  className="accent-blue-600"
                />
                <span>启动时静默检查新版本</span>
              </label>

              {updateError && (
                <div className="px-3 py-2 rounded-lg bg-rose-500/10 text-rose-500">
                  {updateError}
                </div>
              )}

              {updateInfo && (
                <div
                  className="rounded-xl border p-3.5 space-y-2.5"
                  style={{
                    background: "var(--bg-sidebar)",
                    borderColor: "var(--border-subtle)",
                  }}
                >
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div className="flex items-center gap-2 font-semibold">
                      <CheckCircle2
                        className={`w-4 h-4 ${
                          updateInfo.has_update ? "text-blue-500" : "text-emerald-500"
                        }`}
                      />
                      <span>
                        {updateInfo.has_update
                          ? `发现新版本 v${updateInfo.latest_version}（当前 v${updateInfo.current_version}）`
                          : `已是最新版本 v${updateInfo.current_version}`}
                      </span>
                    </div>
                    <button
                      onClick={() => handleOpenRelease(updateInfo.release_url)}
                      className="inline-flex items-center gap-1 cursor-pointer hover:underline"
                      style={{ color: "var(--accent-text)" }}
                    >
                      查看 Release <ExternalLink className="w-3 h-3" />
                    </button>
                  </div>

                  {updateInfo.release_notes && (
                    <pre
                      className="whitespace-pre-wrap text-xs leading-relaxed p-2.5 rounded-lg max-h-36 overflow-y-auto select-text"
                      style={{
                        background: "var(--bg-card)",
                        color: "var(--text-secondary)",
                      }}
                    >
                      {updateInfo.release_notes}
                    </pre>
                  )}

                  {updateProgress && installingUpdate && (
                    <div className="space-y-1.5">
                      <div className="flex items-center justify-between text-xs">
                        <span>{updateProgress.message}</span>
                        {updateProgress.total ? (
                          <span className="font-mono">
                            {Math.round((updateProgress.downloaded / updateProgress.total) * 100)}%
                          </span>
                        ) : null}
                      </div>
                      <div className="h-1.5 rounded-full overflow-hidden bg-black/10 dark:bg-white/10">
                        <div
                          className="h-full transition-all"
                          style={{
                            background: "var(--accent)",
                            width: updateProgress.total
                              ? `${Math.min(100, (updateProgress.downloaded / updateProgress.total) * 100)}%`
                              : "45%",
                          }}
                        />
                      </div>
                    </div>
                  )}

                  {updateInfo.has_update && (
                    <div className="flex flex-wrap items-center gap-2 pt-1">
                      {updateInfo.can_in_place_update ? (
                        <button
                          onClick={handleInstallPortable}
                          disabled={installingUpdate}
                          className="inline-flex items-center gap-1.5 px-3.5 py-1.5 rounded-lg font-medium text-white cursor-pointer disabled:opacity-50"
                          style={{ background: "var(--accent)" }}
                        >
                          <Download className="w-3.5 h-3.5" />
                          {installingUpdate ? "正在升级..." : "一键原地下载并重启升级"}
                        </button>
                      ) : (
                        <button
                          onClick={() => handleOpenRelease(updateInfo.release_url)}
                          className="inline-flex items-center gap-1.5 px-3.5 py-1.5 rounded-lg font-medium text-white cursor-pointer"
                          style={{ background: "var(--accent)" }}
                        >
                          <ExternalLink className="w-3.5 h-3.5" />
                          前往浏览器下载新版本
                        </button>
                      )}
                    </div>
                  )}
                </div>
              )}
            </div>
          </div>
        )}
            </div>
          )}
        </div>
      </div>

      {/* Bottom Action Footer */}
      <div
        className="px-4 py-2.5 border-t flex items-center justify-end gap-2 shrink-0"
        style={{
          background: "var(--bg-sidebar)",
          borderColor: "var(--border-subtle)",
        }}
      >
        {onBack && (
          <button
            type="button"
            onClick={onBack}
            className="px-3.5 py-1.5 rounded-lg text-xs font-medium cursor-pointer transition-opacity hover:opacity-85"
            style={{ background: "var(--bg-tag)", color: "var(--text-secondary)" }}
          >
            取消
          </button>
        )}
        <button
          type="button"
          onClick={handleSave}
          disabled={saving}
          className="inline-flex items-center gap-1.5 px-3.5 py-1.5 rounded-lg text-xs font-medium text-white cursor-pointer transition-opacity hover:opacity-90 disabled:opacity-50"
          style={{ background: "var(--accent)" }}
        >
          <Save className="w-3.5 h-3.5" />
          {saving ? "保存中..." : isDirty ? "保存设置 *" : "保存设置"}
        </button>
      </div>
    </div>
  );
}
