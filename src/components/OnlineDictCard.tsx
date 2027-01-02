import { useEffect, useRef, useState } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import {
  ChevronDown,
  ChevronRight,
  ExternalLink,
  Globe,
  RefreshCw,
  Volume2,
} from "lucide-react";
import { api } from "../lib/tauri";
import type { OnlineDictConfig, OnlineDictResult } from "../types";

export type OnlineDictStatus = "idle" | "loading" | "done" | "error";
export type DetectedQueryLang = "ja" | "en" | "unknown";

interface OnlineDictCardProps {
  query: string;
  config: OnlineDictConfig;
  results: OnlineDictResult[];
  status: OnlineDictStatus;
  error: string | null;
  localLookingUp?: boolean;
  onQuery: (bypassCache: boolean) => void;
}

export function detectOnlineQueryLang(text: string): DetectedQueryLang {
  const trimmed = text.trim();
  if (!trimmed) return "unknown";
  if (/[\u3040-\u309F\u30A0-\u30FF\u31F0-\u31FF\uFF65-\uFF9F\u4E00-\u9FFF\u3400-\u4DBF]/.test(trimmed)) {
    return "ja";
  }
  if (/[A-Za-z]/.test(trimmed)) {
    return "en";
  }
  return "unknown";
}

export function hasMatchingOnlineApi(config: OnlineDictConfig | undefined, query: string): boolean {
  if (!config?.enabled) return false;
  const lang = detectOnlineQueryLang(query);
  if (lang === "ja") return Boolean(config.enable_ja_api || config.enable_youdao_api);
  if (lang === "en") return Boolean(config.enable_en_api || config.enable_youdao_api);
  return Boolean(config.enable_en_api || config.enable_youdao_api || config.enable_ja_api);
}

export function isValidWebDictTemplate(rawTemplate: string): { ok: true } | { ok: false; reason: string } {
  const trimmed = rawTemplate.trim();
  if (!trimmed) {
    return { ok: false, reason: "请填写 URL 模板" };
  }
  if (!trimmed.includes("{word}")) {
    return { ok: false, reason: "URL 模板需包含 {word} 占位符" };
  }
  const probe = trimmed.replaceAll("{word}", () => "lexbuddyprobe");
  let parsed: URL;
  try {
    parsed = new URL(probe);
  } catch {
    return { ok: false, reason: "URL 模板格式无效" };
  }
  if (parsed.protocol !== "https:" && parsed.protocol !== "http:") {
    return { ok: false, reason: "URL 模板需以 https:// 或 http:// 开头" };
  }
  if (parsed.username || parsed.password) {
    return { ok: false, reason: "URL 模板不允许包含账号密码" };
  }
  if (!parsed.hostname || parsed.hostname.includes("lexbuddyprobe")) {
    return { ok: false, reason: "{word} 占位符不能出现在域名中" };
  }
  return { ok: true };
}

export function buildSafeWebDictUrl(rawTemplate: string, query: string): string | null {
  const trimmed = rawTemplate.trim();
  if (!isValidWebDictTemplate(trimmed).ok) return null;
  const encoded = encodeURIComponent(query.trim());
  const built = trimmed.replaceAll("{word}", () => encoded);
  try {
    const parsed = new URL(built);
    if (parsed.protocol !== "https:" && parsed.protocol !== "http:") return null;
    if (parsed.username || parsed.password) return null;
    return parsed.toString();
  } catch {
    return null;
  }
}

function guessAudioMime(url: string): string {
  const lower = url.toLowerCase().split("?")[0];
  if (lower.endsWith(".ogg") || lower.endsWith(".oga")) return "audio/ogg";
  if (lower.endsWith(".wav")) return "audio/wav";
  if (lower.endsWith(".m4a") || lower.endsWith(".mp4")) return "audio/mp4";
  return "audio/mpeg";
}

export function OnlineDictCard({
  query,
  config,
  results,
  status,
  error,
  localLookingUp = false,
  onQuery,
}: OnlineDictCardProps) {
  const [collapsed, setCollapsed] = useState(false);
  const [actionError, setActionError] = useState<string | null>(null);
  const [playingUrl, setPlayingUrl] = useState<string | null>(null);
  const audioRef = useRef<HTMLAudioElement | null>(null);
  const objectUrlRef = useRef<string | null>(null);
  const audioSeqRef = useRef(0);

  const stopAudio = () => {
    audioSeqRef.current += 1;
    if (audioRef.current) {
      audioRef.current.pause();
      audioRef.current.src = "";
      audioRef.current = null;
    }
    if (objectUrlRef.current) {
      URL.revokeObjectURL(objectUrlRef.current);
      objectUrlRef.current = null;
    }
    setPlayingUrl(null);
  };

  useEffect(() => {
    stopAudio();
    setActionError(null);
    return () => {
      stopAudio();
    };
  }, [query]);

  if (!config.enabled) return null;

  const detectedLang = detectOnlineQueryLang(query);
  const webLinks = (config.web_dicts ?? []).filter((w) => {
    if (!w.enabled || !w.url_template.trim()) return false;
    if (w.lang === "all") return true;
    if (detectedLang === "ja") return w.lang === "ja";
    if (detectedLang === "en") return w.lang === "en";
    return w.lang === "en" || w.lang === "ja";
  });

  const activeSourceLabels: string[] = [];
  if (detectedLang === "ja") {
    if (config.enable_ja_api) activeSourceLabels.push("Jisho 日英");
    if (config.enable_youdao_api) activeSourceLabels.push("有道日汉");
  } else if (detectedLang === "en") {
    if (config.enable_en_api) activeSourceLabels.push("Free Dictionary 英英");
    if (config.enable_youdao_api) activeSourceLabels.push("有道英汉");
  } else {
    if (config.enable_en_api) activeSourceLabels.push("Free Dictionary 英英");
    if (config.enable_youdao_api) activeSourceLabels.push("有道英汉");
    if (config.enable_ja_api) activeSourceLabels.push("Jisho 日英");
  }
  const sourceBadgeText =
    activeSourceLabels.length > 0 ? activeSourceLabels.join(" + ") : "仅网页词典";

  const hasContent = results.some((r) => r.entries.length > 0 || r.error);
  const loading = status === "loading";
  const allCached = results.length > 0 && results.every((r) => !r.error && r.from_cache);
  const showSourceHeader = activeSourceLabels.length > 1 || results.length > 1;

  const playAudio = async (url: string) => {
    setActionError(null);
    stopAudio();
    const seq = audioSeqRef.current;
    setPlayingUrl(url);
    try {
      const bytes = await api.fetchOnlineAudio(url);
      if (seq !== audioSeqRef.current) return;
      const blob = new Blob([bytes], { type: guessAudioMime(url) });
      const blobUrl = URL.createObjectURL(blob);
      objectUrlRef.current = blobUrl;
      const audio = new Audio(blobUrl);
      audioRef.current = audio;
      audio.onended = () => {
        if (seq === audioSeqRef.current) {
          stopAudio();
        }
      };
      audio.onerror = () => {
        if (seq === audioSeqRef.current) {
          setActionError("音频播放失败");
          stopAudio();
        }
      };
      await audio.play();
    } catch (e) {
      if (seq === audioSeqRef.current) {
        setActionError(`发音加载失败：${String(e)}`);
        stopAudio();
      }
    }
  };

  const openWebDict = (template: string) => {
    setActionError(null);
    const url = buildSafeWebDictUrl(template, query);
    if (!url) {
      setActionError("网页词典 URL 模板无效或包含不安全字符");
      return;
    }
    openUrl(url).catch((e) => {
      setActionError(`无法打开浏览器链接：${String(e)}`);
    });
  };

  return (
    <div
      className="rounded-xl border overflow-hidden"
      style={{
        background: "var(--bg-card)",
        borderColor: "var(--border-subtle)",
      }}
    >
      {/* Header */}
      <div
        className="px-3.5 py-2 flex items-center justify-between gap-2 border-b"
        style={{ borderColor: collapsed ? "transparent" : "var(--border-subtle)" }}
      >
        <button
          onClick={() => setCollapsed((v) => !v)}
          className="flex items-center gap-2 min-w-0 cursor-pointer text-left"
        >
          <span
            className="w-5 h-5 rounded-md flex items-center justify-center shrink-0"
            style={{ background: "var(--accent-soft)", color: "var(--accent)" }}
          >
            <Globe className="w-3.5 h-3.5" />
          </span>
          <span className="text-xs font-semibold shrink-0">在线词典</span>
          <span
            className="text-[11px] px-1.5 py-0.5 rounded truncate"
            style={{ background: "var(--bg-tag)", color: "var(--text-muted)" }}
          >
            {sourceBadgeText}
          </span>
          {!loading && !showSourceHeader && allCached && (
            <span
              className="text-[11px] px-1.5 py-0.5 rounded shrink-0"
              style={{ background: "var(--accent-soft)", color: "var(--accent-text)" }}
            >
              缓存
            </span>
          )}
        </button>

        <div className="flex items-center gap-1 shrink-0">
          {!loading && activeSourceLabels.length > 0 && status !== "idle" && (
            <button
              onClick={() => onQuery(true)}
              title="绕过缓存重新在线查询"
              className="p-1 rounded-md hover:opacity-80 cursor-pointer"
              style={{ color: "var(--text-muted)" }}
            >
              <RefreshCw className="w-3.5 h-3.5" />
            </button>
          )}
          <button
            onClick={() => setCollapsed((v) => !v)}
            className="p-1 rounded-md cursor-pointer"
            style={{ color: "var(--text-muted)" }}
          >
            {collapsed ? <ChevronRight className="w-3.5 h-3.5" /> : <ChevronDown className="w-3.5 h-3.5" />}
          </button>
        </div>
      </div>

      {!collapsed && (
        <div className="px-3.5 py-3 space-y-3 text-sm select-text">
          {loading ? (
            <div className="flex items-center gap-2 text-xs py-1" style={{ color: "var(--text-muted)" }}>
              <span
                className="w-3.5 h-3.5 border-2 border-current border-t-transparent rounded-full animate-spin"
                style={{ color: "var(--accent)" }}
              />
              <span>正在查询在线词典「{query}」...</span>
            </div>
          ) : status === "error" ? (
            <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
              <span className="text-rose-500 break-words flex-1 min-w-0">
                在线词典查询失败：{error ?? "未知错误"}
              </span>
              {activeSourceLabels.length > 0 && (
                <button
                  onClick={() => onQuery(false)}
                  className="px-2.5 py-1 rounded-lg text-xs font-medium text-white shrink-0 cursor-pointer hover:opacity-90"
                  style={{ background: "var(--accent)" }}
                >
                  重试
                </button>
              )}
            </div>
          ) : hasContent ? (
            <div className="space-y-3">
              {results.map((res, rIdx) => (
                <div
                  key={res.source_id}
                  className={rIdx > 0 ? "pt-2.5 border-t space-y-2" : "space-y-2"}
                  style={rIdx > 0 ? { borderColor: "var(--border-subtle)" } : undefined}
                >
                  {showSourceHeader && !res.error && (
                    <div
                      className="text-[11px] font-medium flex items-center gap-1.5"
                      style={{ color: "var(--text-muted)" }}
                    >
                      <span>{res.source_name}</span>
                      {res.from_cache && (
                        <span
                          className="text-[10px] px-1 rounded"
                          style={{ background: "var(--accent-soft)", color: "var(--accent-text)" }}
                        >
                          缓存
                        </span>
                      )}
                    </div>
                  )}
                  {res.error ? (
                    <div className="text-xs text-rose-500 break-words">
                      {res.source_name}：{res.error}
                    </div>
                  ) : (
                    res.entries.map((entry, eIdx) => (
                      <div key={`${res.source_id}-${eIdx}`} className="space-y-1.5">
                        <div className="flex flex-wrap items-center gap-2">
                          <span className="font-bold text-sm">{entry.headword}</span>
                          {entry.reading && (
                            <span className="text-xs" style={{ color: "var(--text-secondary)" }}>
                              [{entry.reading}]
                            </span>
                          )}
                          {entry.phonetic && (
                            <span className="text-xs font-mono" style={{ color: "var(--text-muted)" }}>
                              {entry.phonetic}
                            </span>
                          )}
                          {entry.audio_url && (
                            <button
                              onClick={() => playAudio(entry.audio_url!)}
                              className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded text-[11px] cursor-pointer hover:opacity-80"
                              style={{ background: "var(--accent-soft)", color: "var(--accent-text)" }}
                              title="播放在线真人发音"
                            >
                              <Volume2 className="w-3 h-3" />
                              <span>{playingUrl === entry.audio_url ? "播放中..." : "发音"}</span>
                            </button>
                          )}
                          {entry.tags.map((tag, tIdx) => (
                            <span
                              key={`${tag}-${tIdx}`}
                              className="text-[10px] px-1.5 py-0.5 rounded font-medium"
                              style={{ background: "var(--bg-tag)", color: "var(--accent-text)" }}
                            >
                              {tag}
                            </span>
                          ))}
                        </div>

                        <div className="space-y-1.5 pl-0.5">
                          {entry.meanings.map((m, mIdx) => (
                            <div key={mIdx} className="space-y-0.5">
                              {m.part_of_speech && (
                                <div
                                  className="text-[11px] font-semibold italic"
                                  style={{ color: "var(--accent-text)" }}
                                >
                                  {m.part_of_speech}
                                </div>
                              )}
                              <ul className="space-y-1 pl-3 list-disc">
                                {m.definitions.map((d, dIdx) => (
                                  <li key={dIdx} className="text-xs leading-relaxed">
                                    <span>{d.definition}</span>
                                    {d.example && (
                                      <div
                                        className="text-[11px] mt-0.5 italic"
                                        style={{ color: "var(--text-muted)" }}
                                      >
                                        “{d.example}”
                                      </div>
                                    )}
                                  </li>
                                ))}
                              </ul>
                            </div>
                          ))}
                        </div>
                      </div>
                    ))
                  )}
                </div>
              ))}
            </div>
          ) : (
            <div className="flex flex-wrap items-center justify-between gap-2 text-xs" style={{ color: "var(--text-muted)" }}>
              <span>
                {activeSourceLabels.length === 0
                  ? "未启用在线词典 API，可直接使用下方网页词典或在设置中开启。"
                  : status === "idle" && localLookingUp
                  ? "等待本地词典检索完成后按策略触发在线查词..."
                  : status === "idle" && config.trigger_mode === "fallback"
                  ? "本地词典已命中，如需补充可手动点击查询在线词典。"
                  : status === "idle"
                  ? "点击按钮查询在线英语/日语词典 API（自动本地缓存）。"
                  : `在线词典未返回「${query}」的释义，可直接使用下方网页词典查询。`}
              </span>
              {activeSourceLabels.length > 0 && status === "idle" && !localLookingUp && (
                <button
                  onClick={() => onQuery(false)}
                  className="px-2.5 py-1 rounded-lg text-xs font-medium text-white shrink-0 cursor-pointer hover:opacity-90"
                  style={{ background: "var(--accent)" }}
                >
                  在线查词
                </button>
              )}
            </div>
          )}

          {actionError && (
            <div className="text-[11px] text-rose-500 break-words">{actionError}</div>
          )}

          {/* Web Dictionary URL Templates Quick Links */}
          {webLinks.length > 0 && (
            <div
              className="pt-2 border-t flex flex-wrap items-center gap-1.5"
              style={{ borderColor: "var(--border-subtle)" }}
            >
              <span className="text-[11px] mr-0.5" style={{ color: "var(--text-muted)" }}>
                网页词典：
              </span>
              {webLinks.map((w) => {
                const previewUrl = buildSafeWebDictUrl(w.url_template, query);
                return (
                  <button
                    key={w.id}
                    onClick={() => openWebDict(w.url_template)}
                    className="inline-flex items-center gap-1 px-2 py-0.5 rounded-md text-[11px] cursor-pointer hover:opacity-80"
                    style={{ background: "var(--bg-tag)", color: "var(--text-secondary)" }}
                    title={previewUrl ?? w.url_template}
                  >
                    <span>{w.name}</span>
                    <ExternalLink className="w-2.5 h-2.5 opacity-60" />
                  </button>
                );
              })}
            </div>
          )}
        </div>
      )}
    </div>
  );
}
