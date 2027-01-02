import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { open as openDialog, save as saveDialog } from "@tauri-apps/plugin-dialog";
import {
  ArrowLeft,
  ChevronDown,
  ChevronRight,
  Clock,
  Download,
  Maximize2,
  Minimize2,
  Pin,
  Search,
  Settings,
  Star,
  Trash2,
  Upload,
  Volume2,
  X,
} from "lucide-react";

import { AiCard } from "./components/AiCard";
import { BrandIcon } from "./components/BrandIcon";
import { MdxSandbox } from "./components/MdxSandbox";
import {
  OnlineDictCard,
  hasMatchingOnlineApi,
  type OnlineDictStatus,
} from "./components/OnlineDictCard";
import { SettingsView, type SettingsSection } from "./components/SettingsView";
import { api } from "./lib/tauri";
import type {
  AppConfig,
  DefinitionResult,
  DictionaryInfo,
  HistoryItem,
  OnlineDictResult,
  RuntimeInfo,
  SuggestionItem,
  VocabItem,
} from "./types";

type WindowMode = "mini" | "workspace";
type NavTab = "lookup" | "vocab";

const SETTINGS_SECTIONS: readonly SettingsSection[] = [
  "general",
  "dictionaries",
  "online",
  "ai",
  "network",
  "updater",
];

function isSettingsSection(value: unknown): value is SettingsSection {
  return typeof value === "string" && (SETTINGS_SECTIONS as readonly string[]).includes(value);
}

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
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [settingsSection, setSettingsSection] = useState<SettingsSection>("general");
  const [sidebarTab, setSidebarTab] = useState<"suggest" | "history">("suggest");
  const [isDark, setIsDark] = useState(false);
  const [appearancePreview, setAppearancePreview] = useState<
    Partial<Pick<AppConfig, "theme" | "color_theme" | "font_size">>
  >({});

  const [dictionaries, setDictionaries] = useState<DictionaryInfo[]>([]);
  const [dictsLoaded, setDictsLoaded] = useState(false);
  const [history, setHistory] = useState<HistoryItem[]>([]);
  const [vocab, setVocab] = useState<VocabItem[]>([]);
  const [vocabStatus, setVocabStatus] = useState<{ ok: boolean; msg: string } | null>(null);
  const [vocabBusy, setVocabBusy] = useState(false);
  const vocabTimerRef = useRef<number | null>(null);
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
  const [onlineResults, setOnlineResults] = useState<OnlineDictResult[]>([]);
  const [onlineStatus, setOnlineStatus] = useState<OnlineDictStatus>("idle");
  const [onlineError, setOnlineError] = useState<string | null>(null);
  const activeOnlineReqRef = useRef<string>("");
  const onlineSeqRef = useRef<number>(0);
  const suggestSeqRef = useRef<number>(0);
  const lookupSeqRef = useRef<number>(0);

  const searchInputRef = useRef<HTMLInputElement | null>(null);
  const miniDisabledRef = useRef<boolean>(false);

  const miniDisabled = Boolean(config?.disable_mini_mode);
  const effectiveMode: WindowMode = miniDisabled ? "workspace" : mode;
  miniDisabledRef.current = miniDisabled;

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
    setDictsLoaded(true);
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

  // Only recolor the native window/taskbar/tray icon when theme or dark mode actually changes,
  // not on unrelated config updates (pin, window mode, AI/network settings).
  const hasConfigLoaded = config !== null;
  useEffect(() => {
    if (!hasConfigLoaded) return;
    api.setThemeIcon(activePalette, isDark).catch(() => {});
  }, [hasConfigLoaded, activePalette, isDark]);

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
      const targetMode = cfg.disable_mini_mode
        ? "workspace"
        : pending?.mode === "workspace" || pending?.mode === "mini"
          ? pending.mode
          : cfg.default_window_mode === "workspace"
            ? "workspace"
            : "mini";
      setMode(targetMode);
      if (isSettingsSection(pending?.settings_section)) {
        setSettingsSection(pending.settings_section);
        setSettingsOpen(true);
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

  // Window is created hidden to avoid a startup white flash. Once the real config has
  // rendered (and theme classes are applied), wait two animation frames and ask the backend
  // to reveal it. Backend also has a 2.5s fallback if this never fires.
  const hasInitialConfig = config !== null;
  useEffect(() => {
    if (!hasInitialConfig) return;
    let cancelled = false;
    let secondRaf = 0;
    const firstRaf = window.requestAnimationFrame(() => {
      secondRaf = window.requestAnimationFrame(() => {
        if (!cancelled) api.ensureMainWindowVisible().catch(() => {});
      });
    });
    return () => {
      cancelled = true;
      window.cancelAnimationFrame(firstRaf);
      if (secondRaf) window.cancelAnimationFrame(secondRaf);
    };
  }, [hasInitialConfig]);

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
        const target = miniDisabledRef.current
          ? "workspace"
          : e.payload === "workspace"
            ? "workspace"
            : "mini";
        setMode(target);
        if (target === "mini") {
          setSettingsOpen(false);
          setNav("lookup");
        }
      }),
    );

    unlisteners.push(
      listen<string>("app://open-settings", (e) => {
        setMode("workspace");
        if (isSettingsSection(e.payload)) {
          setSettingsSection(e.payload);
        }
        setSettingsOpen(true);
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
        if (tag === "SELECT" || tag === "TEXTAREA" || (tag === "INPUT" && (settingsOpen || nav !== "lookup"))) {
          return;
        }
        e.preventDefault();
        if (settingsOpen) {
          setSettingsOpen(false);
        } else if (nav !== "lookup") {
          setNav("lookup");
        } else {
          api.hideToTray();
        }
      } else if ((e.ctrlKey || e.metaKey) && (e.key.toLowerCase() === "l" || e.key.toLowerCase() === "k")) {
        e.preventDefault();
        setSettingsOpen(false);
        setNav("lookup");
        setTimeout(() => {
          searchInputRef.current?.focus();
          searchInputRef.current?.select();
        }, 10);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [nav, settingsOpen]);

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
      api
        .askAiStream(reqId, cleaned, bypassCache, (delta) => {
          if (activeAiReqRef.current !== reqId) return;
          setAiContent((prev) => prev + delta);
        })
        .then((res) => {
          if (activeAiReqRef.current !== reqId) return;
          if (!res.cancelled) {
            setAiContent(res.full_text);
            setAiFromCache(res.from_cache);
          }
          setAiLoading(false);
        })
        .catch((err) => {
          if (activeAiReqRef.current !== reqId) return;
          setAiError(String(err));
          setAiLoading(false);
        });
    },
    [],
  );

  const triggerOnlineDict = useCallback((targetQuery: string, bypassCache = false) => {
    const cleaned = targetQuery.trim();
    if (!cleaned) return;
    if (!hasMatchingOnlineApi(config?.online_dict, cleaned)) {
      setOnlineResults([]);
      setOnlineError(null);
      setOnlineStatus("idle");
      return;
    }
    const reqId = `on-${++onlineSeqRef.current}`;
    activeOnlineReqRef.current = reqId;
    setOnlineResults([]);
    setOnlineError(null);
    setOnlineStatus("loading");
    api
      .lookupOnlineDicts(reqId, cleaned, bypassCache)
      .then((res) => {
        if (activeOnlineReqRef.current !== reqId) return;
        if (!res.cancelled) {
          setOnlineResults(res.results);
          setOnlineStatus("done");
        } else {
          setOnlineStatus("idle");
        }
      })
      .catch((err) => {
        if (activeOnlineReqRef.current !== reqId) return;
        setOnlineError(String(err));
        setOnlineStatus("error");
      });
  }, [config]);

  const performLookup = useCallback(
    async (rawWord: string) => {
      const cleaned = rawWord.trim();
      if (!cleaned) return;
      const seq = ++lookupSeqRef.current;
      setQuery(cleaned);
      setActiveQuery(cleaned);
      setSettingsOpen(false);
      setNav("lookup");
      setLookingUp(true);

      // Reset & cancel any in-flight AI stream and online dict request for previous query
      activeAiReqRef.current = "";
      activeOnlineReqRef.current = "";
      setAiContent("");
      setAiError(null);
      setAiFromCache(false);
      setAiLoading(false);
      setOnlineResults([]);
      setOnlineError(null);
      setOnlineStatus("idle");

      try {
        const [defs] = await Promise.all([
          api.lookupWord(cleaned),
          api.cancelAiStream().catch(() => {}),
          api.cancelOnlineDict().catch(() => {}),
        ]);
        if (seq !== lookupSeqRef.current) return;
        setDefinitions(defs);
        const hist = await api.getHistory(50);
        if (seq !== lookupSeqRef.current) return;
        setHistory(hist);

        // Auto-trigger online dictionaries (EN/JA APIs) only for word-like queries with matching enabled API
        if (
          config?.online_dict?.enabled &&
          !looksLikeSentence(cleaned) &&
          hasMatchingOnlineApi(config.online_dict, cleaned)
        ) {
          const onlineMode = config.online_dict.trigger_mode;
          if (onlineMode === "always" || (onlineMode === "fallback" && defs.length === 0)) {
            triggerOnlineDict(cleaned, false);
          }
        }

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
    [config, triggerAi, triggerOnlineDict],
  );

  const switchMode = async (next: WindowMode) => {
    setMode(next);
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

  useEffect(() => {
    return () => {
      if (vocabTimerRef.current !== null) {
        window.clearTimeout(vocabTimerRef.current);
      }
    };
  }, []);

  const showVocabStatus = (ok: boolean, msg: string) => {
    if (vocabTimerRef.current !== null) {
      window.clearTimeout(vocabTimerRef.current);
    }
    setVocabStatus({ ok, msg });
    vocabTimerRef.current = window.setTimeout(() => {
      setVocabStatus(null);
      vocabTimerRef.current = null;
    }, 3200);
  };

  const handleImportVocab = async () => {
    setVocabStatus(null);
    try {
      const selected = await openDialog({
        multiple: false,
        title: "导入生词本 (.txt / .csv / .json)",
        filters: [
          { name: "生词表文件", extensions: ["txt", "csv", "json"] },
          { name: "所有文件", extensions: ["*"] },
        ],
      });
      if (!selected) return;
      const path = Array.isArray(selected) ? selected[0] : selected;
      if (!path) return;

      setVocabBusy(true);
      const res = await api.importVocabFile(path);
      const voc = await api.listVocab();
      setVocab(voc);
      showVocabStatus(
        true,
        `导入完成：新增 ${res.added} 个生词，跳过 ${res.skipped} 个重复词（当前共 ${res.total} 个）`,
      );
    } catch (e) {
      showVocabStatus(false, `导入失败: ${String(e)}`);
    } finally {
      setVocabBusy(false);
    }
  };

  const handleExportVocab = async () => {
    if (vocab.length === 0) return;
    setVocabStatus(null);
    try {
      const target = await saveDialog({
        title: "导出生词本",
        defaultPath: "lexbuddy-vocab.txt",
        filters: [
          { name: "文本词表 (*.txt)", extensions: ["txt"] },
          { name: "CSV 表格 (*.csv)", extensions: ["csv"] },
          { name: "JSON 备份 (*.json)", extensions: ["json"] },
        ],
      });
      if (!target) return;

      setVocabBusy(true);
      const count = await api.exportVocabFile(target);
      showVocabStatus(true, `已导出 ${count} 个生词到 ${target}`);
    } catch (e) {
      showVocabStatus(false, `导出失败: ${String(e)}`);
    } finally {
      setVocabBusy(false);
    }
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
    setSettingsOpen(true);
  };

  const openLibrary = () => {
    setSettingsSection("dictionaries");
    setSettingsOpen(true);
  };

  const handleRefreshDictionaries = useCallback(async () => {
    await refreshData();
    if (!activeQuery) return;
    const seq = ++lookupSeqRef.current;
    try {
      const defs = await api.lookupWord(activeQuery, false);
      if (seq === lookupSeqRef.current) {
        setDefinitions(defs);
      }
    } catch {
      // Ignore refresh lookup errors
    }
  }, [activeQuery, refreshData]);

  const orderedDefinitions = useMemo(() => {
    if (!dictsLoaded) return definitions;
    const orderMap = new Map<number, number>();
    dictionaries.forEach((d, idx) => {
      if (d.enabled) orderMap.set(d.id, idx);
    });
    return definitions
      .filter((def) => orderMap.has(def.dict_id))
      .slice()
      .sort((a, b) => (orderMap.get(a.dict_id) ?? 0) - (orderMap.get(b.dict_id) ?? 0));
  }, [definitions, dictionaries, dictsLoaded]);

  const enabledDictCount = dictionaries.filter((d) => d.enabled).length;
  const miniLimit = Math.min(3, Math.max(1, config?.mini_max_dicts ?? 1));
  const visibleDefinitions =
    effectiveMode === "mini" ? orderedDefinitions.slice(0, miniLimit) : orderedDefinitions;
  const hiddenMiniCount =
    effectiveMode === "mini" ? Math.max(0, orderedDefinitions.length - miniLimit) : 0;

  return (
    <div
      className="h-screen w-screen flex flex-col overflow-hidden border"
      style={{
        background: "var(--bg-app)",
        color: "var(--text-primary)",
        borderColor: "var(--border-subtle)",
      }}
      onContextMenu={(e) => {
        const target = e.target as HTMLElement | null;
        if (target?.closest("input, textarea, [contenteditable='true']")) return;
        if (window.getSelection()?.toString()) return;
        e.preventDefault();
      }}
    >
      {/* ==================== Custom Frameless Titlebar ==================== */}
      <header
        data-tauri-drag-region
        onContextMenu={(e) => {
          e.preventDefault();
          e.stopPropagation();
          api.showWindowSystemMenu().catch(() => {});
        }}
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
          {effectiveMode === "mini" && (
            <span
              data-tauri-drag-region
              className="text-xs px-1.5 py-0.5 rounded hidden sm:inline"
              style={{ background: "var(--bg-tag)", color: "var(--text-muted)" }}
            >
              迷你查词
            </span>
          )}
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
            onClick={() => {
              setSettingsOpen(false);
              setNav((cur) => (cur === "vocab" ? "lookup" : "vocab"));
            }}
            title={nav === "vocab" ? "返回查词" : "生词本"}
            className="p-1.5 rounded-md cursor-pointer transition-colors"
            style={{
              background: nav === "vocab" && !settingsOpen ? "var(--accent-soft)" : "transparent",
              color: nav === "vocab" && !settingsOpen ? "var(--accent)" : "var(--text-muted)",
            }}
          >
            <Star className="w-3.5 h-3.5" />
          </button>

          <button
            onClick={() => setSettingsOpen((cur) => !cur)}
            title={settingsOpen ? "关闭设置" : "设置（词典管理 / AI 配置 / 外观 / 网络 / 升级）"}
            className="relative p-1.5 rounded-md cursor-pointer transition-colors"
            style={{
              background: settingsOpen ? "var(--accent-soft)" : "transparent",
              color: settingsOpen ? "var(--accent)" : "var(--text-muted)",
            }}
          >
            <Settings className="w-3.5 h-3.5" />
            {hasUpdateBadge && (
              <span className="absolute top-1 right-1 w-1.5 h-1.5 rounded-full bg-rose-500" />
            )}
          </button>

          {!miniDisabled && (
            <button
              onClick={() => switchMode(effectiveMode === "mini" ? "workspace" : "mini")}
              title={effectiveMode === "mini" ? "展开完整工作台" : "切回迷你查词卡片"}
              className="inline-flex items-center gap-1 px-2 py-1 rounded-md text-xs font-medium cursor-pointer transition-opacity hover:opacity-90"
              style={{
                background: effectiveMode === "mini" ? "var(--accent)" : "var(--bg-card)",
                color: effectiveMode === "mini" ? "#ffffff" : "var(--text-primary)",
                border: effectiveMode === "mini" ? "none" : "1px solid var(--border-subtle)",
              }}
            >
              {effectiveMode === "mini" ? (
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
          )}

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
        {/* ==================== Main Content Switcher ==================== */}
        {nav === "vocab" ? (
          <div className="flex-1 overflow-y-auto p-4 space-y-3">
            <div className="flex flex-wrap items-start justify-between gap-2">
              <div>
                <h2 className="text-base font-bold">生词本 ({vocab.length})</h2>
                <p className="text-xs mt-0.5" style={{ color: "var(--text-muted)" }}>
                  支持导入/导出 TXT、CSV、JSON 词表，点击词条可立即回查释义。
                </p>
              </div>
              <div className="flex flex-wrap items-center gap-1.5 shrink-0">
                <button
                  onClick={handleImportVocab}
                  disabled={vocabBusy}
                  title="支持 .txt（每行一词或 word\tnote）、.csv、.json"
                  className="inline-flex items-center gap-1 px-2.5 py-1 rounded-lg border text-xs font-medium cursor-pointer hover:opacity-85 disabled:opacity-50"
                  style={{
                    background: "var(--bg-card)",
                    borderColor: "var(--border-subtle)",
                    color: "var(--text-primary)",
                  }}
                >
                  <Upload className="w-3.5 h-3.5" />
                  导入
                </button>
                <button
                  onClick={handleExportVocab}
                  disabled={vocabBusy || vocab.length === 0}
                  title={vocab.length === 0 ? "暂无生词可导出" : "导出为 .txt / .csv / .json"}
                  className="inline-flex items-center gap-1 px-2.5 py-1 rounded-lg border text-xs font-medium cursor-pointer hover:opacity-85 disabled:opacity-45"
                  style={{
                    background: "var(--bg-card)",
                    borderColor: "var(--border-subtle)",
                    color: "var(--text-primary)",
                  }}
                >
                  <Download className="w-3.5 h-3.5" />
                  导出
                </button>
                <button
                  onClick={() => setNav("lookup")}
                  className="inline-flex items-center gap-1 px-2.5 py-1 rounded-lg text-xs font-medium cursor-pointer hover:opacity-85"
                  style={{ background: "var(--bg-tag)", color: "var(--text-secondary)" }}
                >
                  <ArrowLeft className="w-3.5 h-3.5" />
                  返回查词
                </button>
              </div>
            </div>

            {vocabStatus && (
              <div
                className={`px-3 py-2 rounded-lg text-xs ${
                  vocabStatus.ok
                    ? "bg-emerald-500/12 text-emerald-600 dark:text-emerald-400"
                    : "bg-rose-500/12 text-rose-500"
                }`}
              >
                {vocabStatus.msg}
              </div>
            )}

            {vocab.length === 0 ? (
              <div
                className="rounded-2xl border border-dashed p-10 text-center text-xs"
                style={{ borderColor: "var(--border-strong)", color: "var(--text-muted)" }}
              >
                还没有收藏生词。在查词结果右上角点击星标，或点击上方「导入」批量导入词表。
              </div>
            ) : (
              <div className="space-y-1.5">
                {vocab.map((v) => (
                  <div
                    key={v.word}
                    className="rounded-xl border px-3 py-2 flex items-center justify-between gap-2"
                    style={{
                      background: "var(--bg-card)",
                      borderColor: "var(--border-subtle)",
                    }}
                  >
                    <div className="min-w-0 flex-1">
                      <button
                        onClick={() => performLookup(v.word)}
                        className="text-sm font-semibold hover:underline cursor-pointer text-left truncate block max-w-full"
                        style={{ color: "var(--accent-text)" }}
                      >
                        {v.word}
                      </button>
                      {v.note && (
                        <div className="text-[11px] truncate mt-0.5" style={{ color: "var(--text-muted)" }}>
                          {v.note}
                        </div>
                      )}
                    </div>
                    <button
                      onClick={() => handleToggleVocab(v.word)}
                      className="p-1.5 rounded-lg text-rose-500/80 hover:text-rose-500 cursor-pointer shrink-0"
                      title="移出生词本"
                    >
                      <Trash2 className="w-3.5 h-3.5" />
                    </button>
                  </div>
                ))}
              </div>
            )}
          </div>
        ) : (
          /* ==================== Lookup View (Both Mini & Workspace) ==================== */
          <div className="flex-1 flex min-w-0 min-h-0">
            {/* Workspace Left Sidebar: Search + Candidates / History */}
            {effectiveMode === "workspace" && (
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
              {effectiveMode === "mini" && (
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

                    {/* Built-in Online Dictionaries (Free Dictionary EN / Jisho JA / Youdao optional / Web URLs) */}
                    {config?.online_dict?.enabled && (
                      <OnlineDictCard
                        query={activeQuery}
                        config={config.online_dict}
                        results={onlineResults}
                        status={onlineStatus}
                        error={onlineError}
                        localLookingUp={lookingUp}
                        onQuery={(bypass) => triggerOnlineDict(activeQuery, bypass)}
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
                            ? "本地尚未导入 MDX 词典（可直接使用上方在线词典 / AI 解析，或导入本地词典）。"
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
                  {config
                    ? config.hotkey.trim()
                      ? `${config.hotkey} 唤起`
                      : "快捷键已禁用"
                    : "Alt+Space 唤起"}{" "}
                  · Esc 收回托盘
                  {runtimeInfo?.is_portable ? " · 便携模式" : ""}
                </span>
                <div className="flex items-center gap-2.5 shrink-0">
                  {effectiveMode === "mini" && (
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
                      setSettingsOpen(true);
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

      {/* ==================== Settings Popup Modal ==================== */}
      {settingsOpen && config && (
        <div
          className="fixed inset-0 top-10 z-50 flex items-center justify-center p-3 sm:p-5 bg-black/40 backdrop-blur-[2px]"
          onMouseDown={(e) => {
            if (e.target === e.currentTarget) {
              setSettingsOpen(false);
            }
          }}
        >
          <div
            role="dialog"
            aria-modal="true"
            aria-label="设置中心"
            className="w-full max-w-[780px] h-full max-h-[620px] rounded-xl border shadow-2xl overflow-hidden flex flex-col"
            style={{
              background: "var(--bg-app)",
              borderColor: "var(--border-subtle)",
            }}
          >
            <SettingsView
              config={config}
              runtimeInfo={runtimeInfo}
              dictionaries={dictionaries}
              initialSection={settingsSection}
              onRefreshDictionaries={handleRefreshDictionaries}
              onConfigSaved={(saved) => {
                setConfig(saved);
                if (saved.disable_mini_mode) {
                  setMode("workspace");
                }
                setAppearancePreview({});
                api.getRuntimeInfo().then(setRuntimeInfo).catch(() => {});
              }}
              onPreviewAppearance={(patch) =>
                setAppearancePreview((prev) => ({ ...prev, ...patch }))
              }
              onResetPreview={resetAppearancePreview}
              onOnlineCacheCleared={() =>
                setOnlineResults((prev) => prev.map((r) => ({ ...r, from_cache: false })))
              }
              onBack={() => setSettingsOpen(false)}
            />
          </div>
        </div>
      )}
    </div>
  );
}
