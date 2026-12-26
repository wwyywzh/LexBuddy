import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import {
  BookOpen,
  ChevronDown,
  ChevronRight,
  Clock,
  Maximize2,
  Minimize2,
  Pin,
  Search,
  Settings,
  Star,
  Trash2,
  Volume2,
  X,
} from "lucide-react";

import { AiCard } from "./components/AiCard";
import { BrandIcon } from "./components/BrandIcon";
import { DictionaryLibrary } from "./components/DictionaryLibrary";
import { MdxSandbox } from "./components/MdxSandbox";
import { SettingsView, type SettingsSection } from "./components/SettingsView";
import { api } from "./lib/tauri";
import type {
  AiChunkEvent,
  AiDoneEvent,
  AiErrorEvent,
  AppConfig,
  DefinitionResult,
  DictionaryInfo,
  HistoryItem,
  RuntimeInfo,
  SuggestionItem,
  VocabItem,
} from "./types";

type WindowMode = "mini" | "workspace";
type NavTab = "lookup" | "library" | "vocab" | "settings";

function looksLikeSentence(text: string): boolean {
  const trimmed = text.trim();
  const wordCount = trimmed.split(/\s+/).filter(Boolean).length;
  return wordCount >= 4 || trimmed.length >= 28 || /[.?!。？！,，;；]/.test(trimmed);
}

export default function App() {
  const [config, setConfig] = useState<AppConfig | null>(null);
  const [runtimeInfo, setRuntimeInfo] = useState<RuntimeInfo | null>(null);
  const [mode, setMode] = useState<WindowMode>("mini");
  const [nav, setNav] = useState<NavTab>("lookup");
  const [settingsSection, setSettingsSection] = useState<SettingsSection>("general");
  const [sidebarTab, setSidebarTab] = useState<"suggest" | "history">("suggest");
  const [isDark, setIsDark] = useState(false);
  const [appearancePreview, setAppearancePreview] = useState<
    Partial<Pick<AppConfig, "theme" | "color_theme" | "font_size">>
  >({});

  const [dictionaries, setDictionaries] = useState<DictionaryInfo[]>([]);
  const [history, setHistory] = useState<HistoryItem[]>([]);
  const [vocab, setVocab] = useState<VocabItem[]>([]);
  const [hasUpdateBadge, setHasUpdateBadge] = useState(false);

  // Search & Lookup state
  const [query, setQuery] = useState("");
  const [activeQuery, setActiveQuery] = useState("");
  const [suggestions, setSuggestions] = useState<SuggestionItem[]>([]);
  const [selectedSuggestIdx, setSelectedSuggestIdx] = useState(-1);
  const [definitions, setDefinitions] = useState<DefinitionResult[]>([]);
  const [lookingUp, setLookingUp] = useState(false);
  const [collapsedDicts, setCollapsedDicts] = useState<Record<number, boolean>>({});

  // AI streaming state
  const [aiContent, setAiContent] = useState("");
  const [aiLoading, setAiLoading] = useState(false);
  const [aiFromCache, setAiFromCache] = useState(false);
  const [aiError, setAiError] = useState<string | null>(null);
  const activeAiReqRef = useRef<string>("");
  const suggestSeqRef = useRef<number>(0);
  const lookupSeqRef = useRef<number>(0);

  const searchInputRef = useRef<HTMLInputElement | null>(null);

  const vocabSet = useMemo(() => new Set(vocab.map((v) => v.word.toLowerCase())), [vocab]);
  const activeThemePref = appearancePreview.theme ?? config?.theme ?? "system";
  const activePalette = appearancePreview.color_theme ?? config?.color_theme ?? "cobalt";
  const activeFontSize = appearancePreview.font_size ?? config?.font_size ?? "normal";

  const resetAppearancePreview = useCallback(() => {
    setAppearancePreview({});
  }, []);

  const refreshData = useCallback(async () => {
    const [dicts, hist, voc] = await Promise.all([
      api.listDictionaries(),
      api.getHistory(50),
      api.listVocab(),
    ]);
    setDictionaries(dicts);
    setHistory(hist);
    setVocab(voc);
  }, []);

  // Appearance sync: light/dark + color palette + font size tier
  useEffect(() => {
    const media = window.matchMedia("(prefers-color-scheme: dark)");
    const apply = () => {
      const dark = activeThemePref === "dark" || (activeThemePref === "system" && media.matches);
      setIsDark(dark);
      document.documentElement.classList.toggle("dark", dark);
      document.documentElement.setAttribute("data-palette", activePalette);
      document.documentElement.setAttribute("data-font-size", activeFontSize);
    };
    apply();
    media.addEventListener("change", apply);
    return () => media.removeEventListener("change", apply);
  }, [activeThemePref, activePalette, activeFontSize]);

  // Initial load + consume one-shot PendingOpen target + silent update check
  useEffect(() => {
    (async () => {
      const [cfg, rt, pending] = await Promise.all([
        api.getConfig(),
        api.getRuntimeInfo(),
        api.takePendingOpen(),
      ]);
      setConfig(cfg);
      setRuntimeInfo(rt);
      const targetMode =
        pending?.mode === "workspace" || pending?.mode === "mini"
          ? pending.mode
          : cfg.default_window_mode === "workspace"
            ? "workspace"
            : "mini";
      setMode(targetMode);
      if (
        pending?.settings_section === "updater" ||
        pending?.settings_section === "ai" ||
        pending?.settings_section === "network" ||
        pending?.settings_section === "general"
      ) {
        setNav("settings");
        setSettingsSection(pending.settings_section);
      }
      await refreshData();

      if (cfg.updater.auto_check) {
        api
          .checkUpdate()
          .then((res) => {
            if (res.has_update) setHasUpdateBadge(true);
          })
          .catch(() => {});
      }
    })();
  }, [refreshData]);

  // Listen to backend Tauri events (focus search, tray mode switch, dict scan, AI stream)
  useEffect(() => {
    const unlisteners: Promise<() => void>[] = [];

    unlisteners.push(
      listen("dicts://changed", () => {
        refreshData().catch(() => {});
      }),
    );

    unlisteners.push(
      listen("app://focus-search", () => {
        setTimeout(() => {
          searchInputRef.current?.focus();
          searchInputRef.current?.select();
        }, 30);
      }),
    );

    unlisteners.push(
      listen<string>("app://set-mode", (e) => {
        const target = e.payload === "workspace" ? "workspace" : "mini";
        setMode(target);
        if (target === "mini") setNav("lookup");
      }),
    );

    unlisteners.push(
      listen<string>("app://open-settings", (e) => {
        setMode("workspace");
        setNav("settings");
        if (
          e.payload === "updater" ||
          e.payload === "ai" ||
          e.payload === "network" ||
          e.payload === "general"
        ) {
          setSettingsSection(e.payload);
        }
      }),
    );

    unlisteners.push(
      listen<AiChunkEvent>("ai://chunk", (e) => {
        if (e.payload.request_id !== activeAiReqRef.current) return;
        setAiContent((prev) => prev + e.payload.delta);
      }),
    );

    unlisteners.push(
      listen<AiDoneEvent>("ai://done", (e) => {
        if (e.payload.request_id !== activeAiReqRef.current) return;
        setAiContent(e.payload.full_text);
        setAiFromCache(e.payload.from_cache);
        setAiLoading(false);
      }),
    );

    unlisteners.push(
      listen<AiErrorEvent>("ai://error", (e) => {
        if (e.payload.request_id !== activeAiReqRef.current) return;
        setAiError(e.payload.message);
        setAiLoading(false);
      }),
    );

    return () => {
      unlisteners.forEach((p) => p.then((fn) => fn()));
    };
  }, [refreshData]);

  // Global keyboard shortcuts inside the app window
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        // Never hijack Escape while IME composition is active
        if (e.isComposing || e.keyCode === 229) return;
        const active = document.activeElement;
        const tag = active?.tagName?.toUpperCase();
        // Let form controls in settings/sub-views handle Escape naturally
        if (tag === "SELECT" || tag === "TEXTAREA" || (tag === "INPUT" && nav !== "lookup")) {
          return;
        }
        e.preventDefault();
        if (nav !== "lookup") {
          setNav("lookup");
        } else {
          api.hideToTray();
        }
      } else if ((e.ctrlKey || e.metaKey) && (e.key.toLowerCase() === "l" || e.key.toLowerCase() === "k")) {
        e.preventDefault();
        setNav("lookup");
        setTimeout(() => {
          searchInputRef.current?.focus();
          searchInputRef.current?.select();
        }, 10);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [nav]);

  // Live prefix suggestions (debounced 80ms) with race-condition protection
  useEffect(() => {
    const q = query.trim();
    const seq = ++suggestSeqRef.current;
    if (!q || looksLikeSentence(q)) {
      setSuggestions([]);
      setSelectedSuggestIdx(-1);
      return;
    }
    const timer = setTimeout(() => {
      api
        .suggestWords(q, 24)
        .then((list) => {
          if (seq !== suggestSeqRef.current) return;
          setSuggestions(list);
          setSelectedSuggestIdx(-1);
        })
        .catch(() => {});
    }, 80);
    return () => clearTimeout(timer);
  }, [query]);

  const triggerAi = useCallback(
    (targetQuery: string, bypassCache = false) => {
      const cleaned = targetQuery.trim();
      if (!cleaned) return;
      const reqId = `ai-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`;
      activeAiReqRef.current = reqId;
      setAiContent("");
      setAiError(null);
      setAiFromCache(false);
      setAiLoading(true);
      api.askAiStream(reqId, cleaned, bypassCache).catch((err) => {
        if (activeAiReqRef.current !== reqId) return;
        setAiError(String(err));
        setAiLoading(false);
      });
    },
    [],
  );

  const performLookup = useCallback(
    async (rawWord: string) => {
      const cleaned = rawWord.trim();
      if (!cleaned) return;
      const seq = ++lookupSeqRef.current;
      setQuery(cleaned);
      setActiveQuery(cleaned);
      setNav("lookup");
      setLookingUp(true);

      // Reset & cancel any in-flight AI stream for previous query
      activeAiReqRef.current = "";
      api.cancelAiStream().catch(() => {});
      setAiContent("");
      setAiError(null);
      setAiFromCache(false);
      setAiLoading(false);

      try {
        const defs = await api.lookupWord(cleaned);
        if (seq !== lookupSeqRef.current) return;
        setDefinitions(defs);
        const hist = await api.getHistory(50);
        if (seq !== lookupSeqRef.current) return;
        setHistory(hist);

        // Decide whether to auto-trigger AI according to user's trigger_mode
        if (config?.ai.enabled && config.ai.base_url.trim() && config.ai.model.trim()) {
          const modePref = config.ai.trigger_mode;
          const isSent = looksLikeSentence(cleaned);
          if (modePref === "always" || (modePref === "sentence_auto" && (isSent || defs.length === 0))) {
            triggerAi(cleaned, false);
          }
        }
      } finally {
        if (seq === lookupSeqRef.current) {
          setLookingUp(false);
        }
      }
    },
    [config, triggerAi],
  );

  const switchMode = async (next: WindowMode) => {
    setMode(next);
    if (next === "mini") setNav("lookup");
    setConfig((prev) => (prev ? { ...prev, default_window_mode: next } : prev));
    await api.setWindowMode(next);
  };

  const handleTogglePin = async () => {
    if (!config) return;
    const next = !config.always_on_top;
    setConfig({ ...config, always_on_top: next });
    await api.setAlwaysOnTop(next);
  };

  const handleToggleVocab = async (word: string) => {
    if (!word.trim()) return;
    await api.toggleVocab(word.trim(), "");
    const voc = await api.listVocab();
    setVocab(voc);
  };

  const speakTts = (text: string, lang: "en-US" | "en-GB") => {
    if (!text.trim() || !("speechSynthesis" in window)) return;
    window.speechSynthesis.cancel();
    const u = new SpeechSynthesisUtterance(text);
    u.lang = lang;
    u.rate = 0.94;
    window.speechSynthesis.speak(u);
  };

  const handleSearchKeyDown = (e: React.KeyboardEvent<HTMLInputElement>) => {
    // Never hijack Enter or Arrow keys during IME composition (e.g. Pinyin input)
    if (e.nativeEvent.isComposing || e.keyCode === 229) return;
    if (e.key === "ArrowDown" && suggestions.length > 0) {
      e.preventDefault();
      setSelectedSuggestIdx((i) => Math.min(suggestions.length - 1, i + 1));
    } else if (e.key === "ArrowUp" && suggestions.length > 0) {
      e.preventDefault();
      setSelectedSuggestIdx((i) => Math.max(-1, i - 1));
    } else if (e.key === "Enter") {
      e.preventDefault();
      if (selectedSuggestIdx >= 0 && suggestions[selectedSuggestIdx]) {
        performLookup(suggestions[selectedSuggestIdx].word);
      } else {
        performLookup(query);
      }
    }
  };

  const openAiSettings = () => {
    setSettingsSection("ai");
    setNav("settings");
    if (mode !== "workspace") {
      switchMode("workspace");
    }
  };

  const openLibrary = () => {
    setNav("library");
    if (mode !== "workspace") {
      switchMode("workspace");
    }
  };

  const enabledDictCount = dictionaries.filter((d) => d.enabled).length;
  const visibleDefinitions = mode === "mini" ? definitions.slice(0, 1) : definitions;
  const hiddenMiniCount = mode === "mini" ? Math.max(0, definitions.length - 1) : 0;

  return (
    <div
      className="h-screen w-screen flex flex-col overflow-hidden border"
      style={{
        background: "var(--bg-app)",
        color: "var(--text-primary)",
        borderColor: "var(--border-subtle)",
      }}
    >
      {/* ==================== Custom Frameless Titlebar ==================== */}
      <header
        data-tauri-drag-region
        className="h-10 px-3 flex items-center justify-between gap-2 border-b shrink-0"
        style={{
          background: "var(--bg-sidebar)",
          borderColor: "var(--border-subtle)",
        }}
      >
        <div data-tauri-drag-region className="flex items-center gap-2 min-w-0">
          <BrandIcon className="w-5 h-5 shrink-0 pointer-events-none" />
          <span data-tauri-drag-region className="text-xs font-semibold tracking-tight truncate">
            LexBuddy
          </span>
          <span
            data-tauri-drag-region
            className="text-xs px-1.5 py-0.5 rounded hidden sm:inline"
            style={{ background: "var(--bg-tag)", color: "var(--text-muted)" }}
          >
            {mode === "mini" ? "迷你查词" : "完整工作台"}
          </span>
        </div>

        <div className="flex items-center gap-1 shrink-0">
          <button
            onClick={handleTogglePin}
            title={config?.always_on_top ? "取消窗口置顶" : "窗口置顶"}
            className="p-1.5 rounded-md cursor-pointer transition-colors"
            style={{
              background: config?.always_on_top ? "var(--accent-soft)" : "transparent",
              color: config?.always_on_top ? "var(--accent)" : "var(--text-muted)",
            }}
          >
            <Pin className="w-3.5 h-3.5" />
          </button>

          <button
            onClick={() => switchMode(mode === "mini" ? "workspace" : "mini")}
            title={mode === "mini" ? "展开完整工作台" : "切回迷你查词卡片"}
            className="inline-flex items-center gap-1 px-2 py-1 rounded-md text-xs font-medium cursor-pointer transition-opacity hover:opacity-90"
            style={{
              background: mode === "mini" ? "var(--accent)" : "var(--bg-card)",
              color: mode === "mini" ? "#ffffff" : "var(--text-primary)",
              border: mode === "mini" ? "none" : "1px solid var(--border-subtle)",
            }}
          >
            {mode === "mini" ? (
              <>
                <Maximize2 className="w-3 h-3" />
                <span>展开</span>
              </>
            ) : (
              <>
                <Minimize2 className="w-3 h-3" />
                <span>迷你</span>
              </>
            )}
          </button>

          <button
            onClick={() => api.hideToTray()}
            title="收起到系统托盘 (Esc)"
            className="p-1.5 rounded-md cursor-pointer hover:bg-black/5 dark:hover:bg-white/10"
            style={{ color: "var(--text-muted)" }}
          >
            <X className="w-3.5 h-3.5" />
          </button>
        </div>
      </header>

      {/* ==================== Body Area ==================== */}
      <div className="flex-1 flex min-h-0">
        {/* Far-Left Navigation Rail (Workspace Mode Only) */}
        {mode === "workspace" && (
          <nav
            className="w-16 shrink-0 border-r flex flex-col items-center py-3 gap-1.5"
            style={{
              background: "var(--bg-sidebar)",
              borderColor: "var(--border-subtle)",
            }}
          >
            {(
              [
                ["lookup", "查词", Search],
                ["library", "词典", BookOpen],
                ["vocab", "生词", Star],
                ["settings", "设置", Settings],
              ] as const
            ).map(([id, label, Icon]) => {
              const active = nav === id;
              return (
                <button
                  key={id}
                  onClick={() => setNav(id)}
                  className="relative w-12 py-2 rounded-xl flex flex-col items-center gap-1 text-[11px] font-medium cursor-pointer transition-colors"
                  style={{
                    background: active ? "var(--accent-soft)" : "transparent",
                    color: active ? "var(--accent-text)" : "var(--text-muted)",
                  }}
                >
                  <Icon className="w-4 h-4" />
                  <span>{label}</span>
                  {id === "settings" && hasUpdateBadge && (
                    <span className="absolute top-1.5 right-2.5 w-2 h-2 rounded-full bg-rose-500" />
                  )}
                </button>
              );
            })}
          </nav>
        )}

        {/* ==================== Main Content Switcher ==================== */}
        {nav === "library" && mode === "workspace" ? (
          <div className="flex-1 min-w-0">
            <DictionaryLibrary
              dictionaries={dictionaries}
              runtimeInfo={runtimeInfo}
              onRefresh={refreshData}
            />
          </div>
        ) : nav === "vocab" && mode === "workspace" ? (
          <div className="flex-1 overflow-y-auto p-5 space-y-4">
            <div>
              <h2 className="text-base font-bold">生词本</h2>
              <p className="text-xs mt-1" style={{ color: "var(--text-muted)" }}>
                收藏的重点词汇保存在本地 SQLite 中，点击词条可立即回查释义。
              </p>
            </div>
            {vocab.length === 0 ? (
              <div
                className="rounded-2xl border border-dashed p-10 text-center text-xs"
                style={{ borderColor: "var(--border-strong)", color: "var(--text-muted)" }}
              >
                还没有收藏生词。在查词结果右上角点击星标即可加入生词本。
              </div>
            ) : (
              <div className="space-y-2">
                {vocab.map((v) => (
                  <div
                    key={v.word}
                    className="rounded-xl border px-3.5 py-2.5 flex items-center justify-between gap-2"
                    style={{
                      background: "var(--bg-card)",
                      borderColor: "var(--border-subtle)",
                    }}
                  >
                    <button
                      onClick={() => performLookup(v.word)}
                      className="text-sm font-semibold hover:underline cursor-pointer text-left"
                      style={{ color: "var(--accent-text)" }}
                    >
                      {v.word}
                    </button>
                    <button
                      onClick={() => handleToggleVocab(v.word)}
                      className="p-1.5 rounded-lg text-rose-500/80 hover:text-rose-500 cursor-pointer"
                      title="移出生词本"
                    >
                      <Trash2 className="w-3.5 h-3.5" />
                    </button>
                  </div>
                ))}
              </div>
            )}
          </div>
        ) : nav === "settings" && mode === "workspace" && config ? (
          <div className="flex-1 min-w-0">
            <SettingsView
              config={config}
              runtimeInfo={runtimeInfo}
              initialSection={settingsSection}
              onConfigSaved={(saved) => {
                setConfig(saved);
                setAppearancePreview({});
                api.getRuntimeInfo().then(setRuntimeInfo).catch(() => {});
              }}
              onPreviewAppearance={(patch) =>
                setAppearancePreview((prev) => ({ ...prev, ...patch }))
              }
              onResetPreview={resetAppearancePreview}
            />
          </div>
        ) : (
          /* ==================== Lookup View (Both Mini & Workspace) ==================== */
          <div className="flex-1 flex min-w-0 min-h-0">
            {/* Workspace Left Sidebar: Search + Candidates / History */}
            {mode === "workspace" && (
              <aside
                className="w-56 shrink-0 border-r flex flex-col min-h-0"
                style={{
                  background: "var(--bg-sidebar)",
                  borderColor: "var(--border-subtle)",
                }}
              >
                <div className="p-2.5 border-b" style={{ borderColor: "var(--border-subtle)" }}>
                  <div
                    className="flex items-center gap-2 px-2.5 py-1.5 rounded-lg border"
                    style={{
                      background: "var(--bg-card)",
                      borderColor: "var(--border-subtle)",
                    }}
                  >
                    <Search className="w-3.5 h-3.5 shrink-0" style={{ color: "var(--text-muted)" }} />
                    <input
                      ref={searchInputRef}
                      type="text"
                      autoFocus
                      value={query}
                      onChange={(e) => setQuery(e.target.value)}
                      onKeyDown={handleSearchKeyDown}
                      placeholder="查词或粘贴整句..."
                      className="w-full bg-transparent text-xs outline-none"
                      style={{ color: "var(--text-primary)" }}
                    />
                  </div>
                </div>

                <div
                  className="px-2 py-1.5 flex gap-1 border-b text-xs"
                  style={{ borderColor: "var(--border-subtle)" }}
                >
                  <button
                    onClick={() => setSidebarTab("suggest")}
                    className="flex-1 py-1 rounded-md font-medium cursor-pointer"
                    style={{
                      background: sidebarTab === "suggest" ? "var(--bg-card)" : "transparent",
                      color: sidebarTab === "suggest" ? "var(--text-primary)" : "var(--text-muted)",
                    }}
                  >
                    联想词
                  </button>
                  <button
                    onClick={() => setSidebarTab("history")}
                    className="flex-1 py-1 rounded-md font-medium cursor-pointer inline-flex items-center justify-center gap-1"
                    style={{
                      background: sidebarTab === "history" ? "var(--bg-card)" : "transparent",
                      color: sidebarTab === "history" ? "var(--text-primary)" : "var(--text-muted)",
                    }}
                  >
                    <Clock className="w-3 h-3" />
                    历史
                  </button>
                </div>

                <div className="flex-1 overflow-y-auto p-1.5 space-y-0.5">
                  {sidebarTab === "suggest" ? (
                    suggestions.length > 0 ? (
                      suggestions.map((s, idx) => {
                        const isSel =
                          idx === selectedSuggestIdx ||
                          (selectedSuggestIdx === -1 &&
                            s.word.toLowerCase() === activeQuery.toLowerCase());
                        return (
                          <button
                            key={s.word}
                            onClick={() => performLookup(s.word)}
                            className="w-full px-2.5 py-1.5 rounded-lg text-left flex items-center justify-between gap-2 text-xs cursor-pointer"
                            style={{
                              background: isSel ? "var(--accent-soft)" : "transparent",
                              color: isSel ? "var(--accent-text)" : "var(--text-primary)",
                            }}
                          >
                            <span className="truncate font-medium">{s.word}</span>
                            <span className="text-[11px] opacity-60 font-mono shrink-0">
                              {s.dict_count}
                            </span>
                          </button>
                        );
                      })
                    ) : (
                      <div className="px-2.5 py-6 text-center text-xs" style={{ color: "var(--text-muted)" }}>
                        {query.trim() ? "按 Enter 直接查询或用 AI 解析" : "输入关键词实时匹配本地词典"}
                      </div>
                    )
                  ) : history.length > 0 ? (
                    <>
                      {history.map((h) => (
                        <button
                          key={h.word}
                          onClick={() => performLookup(h.word)}
                          className="w-full px-2.5 py-1.5 rounded-lg text-left flex items-center justify-between gap-2 text-xs cursor-pointer hover:bg-black/5 dark:hover:bg-white/5"
                        >
                          <span className="truncate">{h.word}</span>
                          <span className="text-[11px] font-mono opacity-55 shrink-0">{h.count}</span>
                        </button>
                      ))}
                      <button
                        onClick={async () => {
                          await api.clearHistory();
                          setHistory([]);
                        }}
                        className="w-full mt-2 py-1 text-[11px] cursor-pointer hover:underline"
                        style={{ color: "var(--text-muted)" }}
                      >
                        清空查词历史
                      </button>
                    </>
                  ) : (
                    <div className="px-2.5 py-6 text-center text-xs" style={{ color: "var(--text-muted)" }}>
                      暂无查词历史
                    </div>
                  )}
                </div>
              </aside>
            )}

            {/* Right / Main Reading Canvas */}
            <div className="flex-1 flex flex-col min-w-0 min-h-0">
              {/* Mini Mode Top Search Input */}
              {mode === "mini" && (
                <div
                  className="px-3.5 py-2.5 border-b shrink-0 relative"
                  style={{ borderColor: "var(--border-subtle)" }}
                >
                  <div className="flex items-center gap-2">
                    <Search className="w-4 h-4 shrink-0" style={{ color: "var(--accent)" }} />
                    <input
                      ref={searchInputRef}
                      type="text"
                      autoFocus
                      value={query}
                      onChange={(e) => setQuery(e.target.value)}
                      onKeyDown={handleSearchKeyDown}
                      placeholder="输入单词或粘贴句子，Enter 查询..."
                      className="w-full bg-transparent text-sm font-medium outline-none"
                      style={{ color: "var(--text-primary)" }}
                    />
                    {query && (
                      <button
                        onClick={() => {
                          lookupSeqRef.current += 1;
                          activeAiReqRef.current = "";
                          api.cancelAiStream().catch(() => {});
                          setQuery("");
                          setActiveQuery("");
                          setDefinitions([]);
                          setAiContent("");
                          setAiError(null);
                          setAiLoading(false);
                          searchInputRef.current?.focus();
                        }}
                        className="p-1 rounded cursor-pointer"
                        style={{ color: "var(--text-muted)" }}
                      >
                        <X className="w-3.5 h-3.5" />
                      </button>
                    )}
                  </div>

                  {/* Compact horizontal suggestion chips in Mini mode */}
                  {suggestions.length > 0 && query.trim().toLowerCase() !== activeQuery.toLowerCase() && (
                    <div className="mt-2 flex items-center gap-1.5 overflow-x-auto pb-0.5">
                      {suggestions.slice(0, 6).map((s, idx) => (
                        <button
                          key={s.word}
                          onClick={() => performLookup(s.word)}
                          className="px-2 py-0.5 rounded-md text-xs shrink-0 cursor-pointer"
                          style={{
                            background:
                              idx === selectedSuggestIdx ? "var(--accent-soft)" : "var(--bg-tag)",
                            color:
                              idx === selectedSuggestIdx ? "var(--accent-text)" : "var(--text-secondary)",
                          }}
                        >
                          {s.word}
                        </button>
                      ))}
                    </div>
                  )}
                </div>
              )}

              {/* Scrollable Results Stream */}
              <main className="flex-1 overflow-y-auto p-4 space-y-3">
                {!activeQuery ? (
                  <div className="h-full flex flex-col items-center justify-center text-center px-4 py-8 space-y-2.5">
                    <BrandIcon className="w-12 h-12 drop-shadow-sm opacity-90" />
                    <div className="text-sm font-semibold tracking-tight">LexBuddy</div>
                    <p className="text-xs" style={{ color: "var(--text-muted)" }}>
                      输入单词或粘贴句子，按 Enter 开始查询
                    </p>
                  </div>
                ) : (
                  <>
                    {/* Word Header Bar */}
                    <div
                      className="flex flex-wrap items-center justify-between gap-2 pb-2.5 border-b"
                      style={{ borderColor: "var(--border-subtle)" }}
                    >
                      <div className="min-w-0">
                        <h1 className="text-lg font-bold tracking-tight break-words select-text">
                          {activeQuery}
                        </h1>
                        <div className="flex flex-wrap items-center gap-1.5 mt-1">
                          <button
                            onClick={() => speakTts(activeQuery, "en-US")}
                            className="inline-flex items-center gap-1 px-2 py-0.5 rounded text-[11px] cursor-pointer hover:opacity-80"
                            style={{ background: "var(--bg-tag)", color: "var(--text-secondary)" }}
                          >
                            <Volume2 className="w-3 h-3" /> 美音朗读
                          </button>
                          <button
                            onClick={() => speakTts(activeQuery, "en-GB")}
                            className="inline-flex items-center gap-1 px-2 py-0.5 rounded text-[11px] cursor-pointer hover:opacity-80"
                            style={{ background: "var(--bg-tag)", color: "var(--text-secondary)" }}
                          >
                            <Volume2 className="w-3 h-3" /> 英音朗读
                          </button>
                        </div>
                      </div>

                      <button
                        onClick={() => handleToggleVocab(activeQuery)}
                        title="加入/移出生词本"
                        className="inline-flex items-center gap-1 px-2.5 py-1 rounded-lg border text-xs cursor-pointer shrink-0"
                        style={{
                          background: "var(--bg-card)",
                          borderColor: "var(--border-subtle)",
                          color: vocabSet.has(activeQuery.toLowerCase())
                            ? "#f59e0b"
                            : "var(--text-muted)",
                        }}
                      >
                        <Star
                          className="w-3.5 h-3.5"
                          fill={vocabSet.has(activeQuery.toLowerCase()) ? "currentColor" : "none"}
                        />
                        <span>{vocabSet.has(activeQuery.toLowerCase()) ? "已收藏" : "收藏"}</span>
                      </button>
                    </div>

                    {/* OpenAI Compatible AI Explanation Card */}
                    {config && (
                      <AiCard
                        query={activeQuery}
                        aiConfig={config.ai}
                        content={aiContent}
                        loading={aiLoading}
                        fromCache={aiFromCache}
                        error={aiError}
                        onAsk={(bypass) => triggerAi(activeQuery, bypass)}
                        onOpenAiSettings={openAiSettings}
                      />
                    )}

                    {/* MDX Dictionary Cards */}
                    {lookingUp ? (
                      <div className="text-xs py-6 text-center" style={{ color: "var(--text-muted)" }}>
                        正在检索本地 MDX 词典...
                      </div>
                    ) : visibleDefinitions.length > 0 ? (
                      <div className="space-y-3">
                        {visibleDefinitions.map((def) => {
                          const folded = !!collapsedDicts[def.dict_id];
                          return (
                            <div
                              key={`${def.dict_id}-${def.word}`}
                              className="rounded-xl border overflow-hidden"
                              style={{
                                background: "var(--bg-card)",
                                borderColor: "var(--border-subtle)",
                              }}
                            >
                              <button
                                onClick={() =>
                                  setCollapsedDicts((prev) => ({
                                    ...prev,
                                    [def.dict_id]: !prev[def.dict_id],
                                  }))
                                }
                                className="w-full px-3.5 py-2 flex items-center justify-between gap-2 text-left cursor-pointer border-b"
                                style={{
                                  borderColor: folded ? "transparent" : "var(--border-subtle)",
                                }}
                              >
                                <div className="flex items-center gap-2 min-w-0">
                                  <span
                                    className="w-2 h-2 rounded-full shrink-0"
                                    style={{ background: "var(--accent)" }}
                                  />
                                  <span className="text-xs font-semibold truncate">
                                    {def.dict_name}
                                  </span>
                                  {def.redirected_from && (
                                    <span
                                      className="text-xs px-1.5 py-0.5 rounded shrink-0"
                                      style={{
                                        background: "var(--bg-tag)",
                                        color: "var(--text-muted)",
                                      }}
                                    >
                                      跳转自 {def.redirected_from}
                                    </span>
                                  )}
                                </div>
                                {folded ? (
                                  <ChevronRight className="w-3.5 h-3.5 shrink-0 opacity-60" />
                                ) : (
                                  <ChevronDown className="w-3.5 h-3.5 shrink-0 opacity-60" />
                                )}
                              </button>

                              {!folded && (
                                <div className="px-3.5 py-2.5">
                                  <MdxSandbox
                                    html={def.html}
                                    dictId={def.dict_id}
                                    isDark={isDark}
                                    fontSize={activeFontSize}
                                    colorTheme={activePalette}
                                    onJumpWord={(w) => performLookup(w)}
                                  />
                                </div>
                              )}
                            </div>
                          );
                        })}

                        {hiddenMiniCount > 0 && (
                          <button
                            onClick={() => switchMode("workspace")}
                            className="w-full py-2 rounded-xl border border-dashed text-xs font-medium cursor-pointer hover:opacity-85"
                            style={{
                              borderColor: "var(--border-strong)",
                              color: "var(--accent-text)",
                            }}
                          >
                            还有 {hiddenMiniCount} 本词典命中 · 展开工作台查看全部对照 →
                          </button>
                        )}
                      </div>
                    ) : (
                      <div
                        className="rounded-xl border border-dashed p-5 text-center space-y-2 text-xs"
                        style={{
                          borderColor: "var(--border-strong)",
                          color: "var(--text-muted)",
                        }}
                      >
                        <div>
                          {enabledDictCount === 0
                            ? "本地尚未导入 MDX 词典（可使用上方 AI 语境解析，或先导入词典）。"
                            : `本地词典未收录「${activeQuery}」。`}
                        </div>
                        {enabledDictCount === 0 && (
                          <button
                            onClick={openLibrary}
                            className="font-medium hover:underline cursor-pointer"
                            style={{ color: "var(--accent-text)" }}
                          >
                            + 前往词典库导入 .mdx / .mdd
                          </button>
                        )}
                      </div>
                    )}
                  </>
                )}
              </main>

              {/* Compact Bottom Status Strip */}
              <footer
                className="h-7 px-3 border-t flex items-center justify-between text-[11px] shrink-0"
                style={{
                  background: "var(--bg-sidebar)",
                  borderColor: "var(--border-subtle)",
                  color: "var(--text-muted)",
                }}
              >
                <span className="truncate">
                  {config?.hotkey || "Alt+Space"} 唤起 · Esc 收回托盘
                  {runtimeInfo?.is_portable ? " · 便携模式" : ""}
                </span>
                <div className="flex items-center gap-2.5 shrink-0">
                  {mode === "mini" && (
                    <button
                      onClick={openLibrary}
                      className="cursor-pointer hover:underline"
                      style={{ color: "var(--accent-text)" }}
                    >
                      词典库 ({enabledDictCount})
                    </button>
                  )}
                  <button
                    onClick={() => {
                      setSettingsSection("updater");
                      setNav("settings");
                      if (mode !== "workspace") switchMode("workspace");
                    }}
                    className="cursor-pointer hover:underline inline-flex items-center gap-1"
                  >
                    <span>v{runtimeInfo?.version ?? "0.1.0"}</span>
                    {hasUpdateBadge && (
                      <span className="px-1 rounded bg-rose-500 text-white text-[10px]">
                        新版本
                      </span>
                    )}
                  </button>
                </div>
              </footer>
            </div>
          </div>
        )}
      </div>
    </div>
  );
}
