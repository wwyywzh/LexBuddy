import { useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { openUrl } from "@tauri-apps/plugin-opener";
import {
  CheckCircle2,
  Download,
  ExternalLink,
  Eye,
  EyeOff,
  RefreshCw,
  Save,
  Sparkles,
  Trash2,
} from "lucide-react";
import { api } from "../lib/tauri";
import type {
  AppConfig,
  RuntimeInfo,
  UpdateCheckResult,
  UpdateProgressEvent,
} from "../types";

interface SettingsViewProps {
  config: AppConfig;
  runtimeInfo: RuntimeInfo | null;
  initialSection?: "general" | "ai" | "updater";
  onConfigSaved: (cfg: AppConfig) => void;
}

const AI_PRESETS = [
  { name: "OpenAI", base_url: "https://api.openai.com/v1", model: "gpt-4o-mini" },
  { name: "DeepSeek", base_url: "https://api.deepseek.com/v1", model: "deepseek-chat" },
  { name: "OpenRouter", base_url: "https://openrouter.ai/api/v1", model: "openai/gpt-4o-mini" },
  { name: "硅基流动", base_url: "https://api.siliconflow.cn/v1", model: "Qwen/Qwen2.5-7B-Instruct" },
  { name: "本地 Ollama", base_url: "http://127.0.0.1:11434/v1", model: "qwen2.5:7b" },
];

export function SettingsView({
  config,
  runtimeInfo,
  initialSection = "general",
  onConfigSaved,
}: SettingsViewProps) {
  const [section, setSection] = useState<"general" | "ai" | "updater">(initialSection);
  const [draft, setDraft] = useState<AppConfig>(config);
  const [showKey, setShowKey] = useState(false);
  const [saving, setSaving] = useState(false);
  const [toast, setToast] = useState<{ ok: boolean; msg: string } | null>(null);

  const [testingAi, setTestingAi] = useState(false);
  const [aiTestMsg, setAiTestMsg] = useState<{ ok: boolean; msg: string } | null>(null);

  const [checkingUpdate, setCheckingUpdate] = useState(false);
  const [updateInfo, setUpdateInfo] = useState<UpdateCheckResult | null>(null);
  const [updateError, setUpdateError] = useState<string | null>(null);
  const [installingUpdate, setInstallingUpdate] = useState(false);
  const [updateProgress, setUpdateProgress] = useState<UpdateProgressEvent | null>(null);

  useEffect(() => {
    setDraft(config);
  }, [config]);

  useEffect(() => {
    setSection(initialSection);
  }, [initialSection]);

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    listen<UpdateProgressEvent>("updater://progress", (e) => {
      setUpdateProgress(e.payload);
    }).then((fn) => {
      unlisten = fn;
    });
    return () => {
      unlisten?.();
    };
  }, []);

  const showToast = (ok: boolean, msg: string) => {
    setToast({ ok, msg });
    setTimeout(() => setToast(null), 2600);
  };

  const handleSave = async () => {
    setSaving(true);
    try {
      const saved = await api.saveConfig(draft);
      onConfigSaved(saved);
      showToast(true, "设置已保存并立即生效");
    } catch (e) {
      showToast(false, String(e));
    } finally {
      setSaving(false);
    }
  };

  const handleTestAi = async () => {
    setTestingAi(true);
    setAiTestMsg(null);
    try {
      const msg = await api.testAiConfig(draft.ai);
      setAiTestMsg({ ok: true, msg });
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

  const handleCheckUpdate = async () => {
    setCheckingUpdate(true);
    setUpdateError(null);
    try {
      const saved = await api.saveConfig(draft);
      onConfigSaved(saved);
      const res = await api.checkUpdate();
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
      await api.installPortableUpdate(
        updateInfo.portable_download_url,
        updateInfo.checksums_url,
        updateInfo.portable_asset_name,
      );
    } catch (e) {
      setUpdateError(String(e));
      setInstallingUpdate(false);
    }
  };

  const inputCls =
    "w-full px-3 py-1.5 rounded-lg border text-xs outline-none focus:ring-2 focus:ring-blue-500/30";
  const inputStyle = {
    background: "var(--bg-app)",
    borderColor: "var(--border-subtle)",
    color: "var(--text-primary)",
  };

  return (
    <div className="h-full flex flex-col min-h-0">
      {/* Sub-tabs */}
      <div
        className="px-5 pt-4 pb-3 border-b flex flex-wrap items-center justify-between gap-3"
        style={{ borderColor: "var(--border-subtle)" }}
      >
        <div className="flex items-center gap-1.5 text-xs">
          {(
            [
              ["general", "常规与托盘"],
              ["ai", "OpenAI API"],
              ["updater", "在线升级与便携状态"],
            ] as const
          ).map(([key, label]) => (
            <button
              key={key}
              onClick={() => setSection(key)}
              className="px-3 py-1.5 rounded-lg font-medium cursor-pointer transition-colors"
              style={{
                background: section === key ? "var(--accent-soft)" : "transparent",
                color: section === key ? "var(--accent-text)" : "var(--text-muted)",
              }}
            >
              {label}
            </button>
          ))}
        </div>

        <button
          onClick={handleSave}
          disabled={saving}
          className="inline-flex items-center gap-1.5 px-3.5 py-1.5 rounded-lg text-xs font-medium text-white cursor-pointer hover:opacity-90 disabled:opacity-50"
          style={{ background: "var(--accent)" }}
        >
          <Save className="w-3.5 h-3.5" />
          {saving ? "保存中..." : "保存设置"}
        </button>
      </div>

      {toast && (
        <div
          className={`mx-5 mt-3 px-3 py-2 rounded-lg text-xs ${
            toast.ok ? "bg-emerald-500/12 text-emerald-600 dark:text-emerald-400" : "bg-rose-500/12 text-rose-500"
          }`}
        >
          {toast.msg}
        </div>
      )}

      {/* Body */}
      <div className="flex-1 overflow-y-auto p-5 space-y-4 text-xs">
        {section === "general" && (
          <div className="space-y-4 max-w-xl">
            <div
              className="rounded-xl border p-4 space-y-3.5"
              style={{ background: "var(--bg-card)", borderColor: "var(--border-subtle)" }}
            >
              <div className="font-semibold text-sm">外观与窗口行为</div>

              <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                <label className="space-y-1 block">
                  <span style={{ color: "var(--text-secondary)" }}>主题外观</span>
                  <select
                    value={draft.theme}
                    onChange={(e) => setDraft({ ...draft, theme: e.target.value })}
                    className={inputCls}
                    style={inputStyle}
                  >
                    <option value="system">跟随系统（自动）</option>
                    <option value="light">亮色模式</option>
                    <option value="dark">暗色模式</option>
                  </select>
                </label>

                <label className="space-y-1 block">
                  <span style={{ color: "var(--text-secondary)" }}>默认唤起形态</span>
                  <select
                    value={draft.default_window_mode}
                    onChange={(e) =>
                      setDraft({ ...draft, default_window_mode: e.target.value })
                    }
                    className={inputCls}
                    style={inputStyle}
                  >
                    <option value="mini">迷你悬浮卡片（推荐）</option>
                    <option value="workspace">完整双栏工作台</option>
                  </select>
                </label>
              </div>

              <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                <label className="space-y-1 block">
                  <span style={{ color: "var(--text-secondary)" }}>全局唤起快捷键</span>
                  <input
                    type="text"
                    value={draft.hotkey}
                    onChange={(e) => setDraft({ ...draft, hotkey: e.target.value })}
                    placeholder="例如 Alt+Space 或 Ctrl+Alt+D"
                    className={`${inputCls} font-mono`}
                    style={inputStyle}
                  />
                </label>

                <label className="space-y-1 block">
                  <span style={{ color: "var(--text-secondary)" }}>托盘深度休眠（释放 WebView 内存）</span>
                  <select
                    value={draft.sleep_after_minutes}
                    onChange={(e) =>
                      setDraft({
                        ...draft,
                        sleep_after_minutes: Number(e.target.value),
                      })
                    }
                    className={inputCls}
                    style={inputStyle}
                  >
                    <option value={1}>隐藏 1 分钟后释放（最省内存）</option>
                    <option value={3}>隐藏 3 分钟后释放（推荐）</option>
                    <option value={10}>隐藏 10 分钟后释放</option>
                    <option value={0}>永不销毁窗口（秒开优先）</option>
                  </select>
                </label>
              </div>

              <div className="pt-1 space-y-2.5">
                <label className="flex items-center gap-2.5 cursor-pointer">
                  <input
                    type="checkbox"
                    checked={draft.auto_start}
                    onChange={(e) => setDraft({ ...draft, auto_start: e.target.checked })}
                    className="accent-blue-600"
                  />
                  <span>Windows 开机自动启动并静默最小化到系统托盘（无需管理员权限）</span>
                </label>

                <label className="flex items-center gap-2.5 cursor-pointer">
                  <input
                    type="checkbox"
                    checked={draft.start_minimized}
                    onChange={(e) =>
                      setDraft({ ...draft, start_minimized: e.target.checked })
                    }
                    className="accent-blue-600"
                  />
                  <span>每次手动启动时也直接隐藏到托盘</span>
                </label>
              </div>
            </div>
          </div>
        )}

        {section === "ai" && (
          <div className="space-y-4 max-w-2xl">
            <div
              className="rounded-xl border p-4 space-y-3.5"
              style={{ background: "var(--bg-card)", borderColor: "var(--border-subtle)" }}
            >
              <div className="flex items-center justify-between gap-2">
                <div className="flex items-center gap-2 font-semibold text-sm">
                  <Sparkles className="w-4 h-4 text-blue-500" />
                  <span>OpenAI Compatible API 配置</span>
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
                <span style={{ color: "var(--text-secondary)" }}>API Key（本地 Ollama 可留空）</span>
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

              <div className="flex flex-wrap items-center justify-between gap-2 pt-1">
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
          <div className="space-y-4 max-w-2xl">
            {/* Portable Runtime Status */}
            {runtimeInfo && (
              <div
                className="rounded-xl border p-4 space-y-2"
                style={{ background: "var(--bg-card)", borderColor: "var(--border-subtle)" }}
              >
                <div className="flex items-center justify-between">
                  <span className="font-semibold text-sm">运行环境与便携目录</span>
                  <span
                    className="px-2 py-0.5 rounded-full text-[11px] font-medium"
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
                <div className="grid grid-cols-1 gap-1 font-mono text-[11px] select-text" style={{ color: "var(--text-muted)" }}>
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
                  <span style={{ color: "var(--text-secondary)" }}>下载镜像前缀（可选，国内加速）</span>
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
                      onClick={() => openUrl(updateInfo.release_url)}
                      className="inline-flex items-center gap-1 cursor-pointer hover:underline"
                      style={{ color: "var(--accent-text)" }}
                    >
                      查看 Release <ExternalLink className="w-3 h-3" />
                    </button>
                  </div>

                  {updateInfo.release_notes && (
                    <pre
                      className="whitespace-pre-wrap text-[11px] leading-relaxed p-2.5 rounded-lg max-h-36 overflow-y-auto select-text"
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
                      <div className="flex items-center justify-between text-[11px]">
                        <span>{updateProgress.message}</span>
                        {updateProgress.total ? (
                          <span className="font-mono">
                            {Math.round((updateProgress.downloaded / updateProgress.total) * 100)}%
                          </span>
                        ) : null}
                      </div>
                      <div className="h-1.5 rounded-full overflow-hidden bg-black/10 dark:bg-white/10">
                        <div
                          className="h-full bg-blue-500 transition-all"
                          style={{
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
                          onClick={() => openUrl(updateInfo.release_url)}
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
    </div>
  );
}
