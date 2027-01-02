import { Channel, invoke } from "@tauri-apps/api/core";
import type {
  AiAskResult,
  AiChunkEvent,
  AiConfig,
  AppConfig,
  DefinitionResult,
  DictionaryInfo,
  HistoryItem,
  NetworkConfig,
  OnlineLookupResponse,
  PendingOpen,
  RuntimeInfo,
  SuggestionItem,
  UpdateCheckResult,
  UpdaterConfig,
  VocabImportResult,
  VocabItem,
} from "../types";

export const api = {
  getRuntimeInfo: () => invoke<RuntimeInfo>("get_runtime_info"),
  takePendingOpen: () => invoke<PendingOpen | null>("take_pending_open"),
  getConfig: () => invoke<AppConfig>("get_config"),
  saveConfig: (newConfig: AppConfig) =>
    invoke<AppConfig>("save_config", { newConfig }),
  setWindowMode: (mode: "mini" | "workspace") =>
    invoke<void>("set_window_mode", { mode }),
  setAlwaysOnTop: (pinned: boolean) =>
    invoke<void>("set_always_on_top", { pinned }),
  setThemeIcon: (colorTheme: string, isDark: boolean) =>
    invoke<void>("set_theme_icon", { colorTheme, isDark }),
  showWindowSystemMenu: () => invoke<void>("show_window_system_menu"),
  hideToTray: () => invoke<void>("hide_to_tray"),
  ensureMainWindowVisible: () => invoke<void>("ensure_main_window_visible"),

  importMdxFiles: (paths: string[]) =>
    invoke<DictionaryInfo[]>("import_mdx_files", { paths }),
  scanLocalDicts: () => invoke<DictionaryInfo[]>("scan_local_dicts"),
  listDictionaries: () => invoke<DictionaryInfo[]>("list_dictionaries"),
  setDictionaryEnabled: (dictId: number, enabled: boolean) =>
    invoke<void>("set_dictionary_enabled", { dictId, enabled }),
  deleteDictionary: (dictId: number) =>
    invoke<void>("delete_dictionary", { dictId }),
  reorderDictionaries: (orderedIds: number[]) =>
    invoke<void>("reorder_dictionaries", { orderedIds }),

  suggestWords: (query: string, limit = 24) =>
    invoke<SuggestionItem[]>("suggest_words", { query, limit }),
  lookupWord: (word: string, recordHistory = true) =>
    invoke<DefinitionResult[]>("lookup_word", { word, recordHistory }),
  getHistory: (limit = 50) => invoke<HistoryItem[]>("get_history", { limit }),
  clearHistory: () => invoke<void>("clear_history"),

  toggleVocab: (word: string, note = "") =>
    invoke<boolean>("toggle_vocab", { word, note }),
  listVocab: () => invoke<VocabItem[]>("list_vocab"),
  exportVocabFile: (path: string) =>
    invoke<number>("export_vocab_file", { path }),
  importVocabFile: (path: string) =>
    invoke<VocabImportResult>("import_vocab_file", { path }),

  askAiStream: (
    requestId: string,
    query: string,
    bypassCache = false,
    onDelta?: (delta: string) => void,
  ) => {
    const onChunk = new Channel<AiChunkEvent>();
    if (onDelta) {
      onChunk.onmessage = (msg) => {
        if (msg.request_id === requestId && msg.delta) {
          onDelta(msg.delta);
        }
      };
    }
    return invoke<AiAskResult>("ask_ai_stream", {
      requestId,
      query,
      bypassCache,
      onChunk,
    });
  },
  cancelAiStream: () => invoke<void>("cancel_ai_stream"),
  testAiConfig: (aiConfig: AiConfig, networkConfig?: NetworkConfig) =>
    invoke<string>("test_ai_config", { aiConfig, networkConfig }),
  testNetworkProxy: (networkConfig: NetworkConfig) =>
    invoke<string>("test_network_proxy", { networkConfig }),
  clearAiCache: () => invoke<void>("clear_ai_cache"),

  lookupOnlineDicts: (requestId: string, query: string, bypassCache = false) =>
    invoke<OnlineLookupResponse>("lookup_online_dicts", {
      requestId,
      query,
      bypassCache,
    }),
  cancelOnlineDict: () => invoke<void>("cancel_online_dict"),
  clearOnlineDictCache: () => invoke<void>("clear_online_dict_cache"),
  fetchOnlineAudio: (url: string) =>
    invoke<ArrayBuffer>("fetch_online_audio", { url }),

  checkUpdate: (updaterConfig?: UpdaterConfig, networkConfig?: NetworkConfig) =>
    invoke<UpdateCheckResult>("check_update", { updaterConfig, networkConfig }),
  installPortableUpdate: () => invoke<void>("install_portable_update"),
};
