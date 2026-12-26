import { invoke } from "@tauri-apps/api/core";
import type {
  AiConfig,
  AppConfig,
  DefinitionResult,
  DictionaryInfo,
  HistoryItem,
  NetworkConfig,
  RuntimeInfo,
  SuggestionItem,
  UpdateCheckResult,
  VocabItem,
} from "../types";

export const api = {
  getRuntimeInfo: () => invoke<RuntimeInfo>("get_runtime_info"),
  getConfig: () => invoke<AppConfig>("get_config"),
  saveConfig: (newConfig: AppConfig) =>
    invoke<AppConfig>("save_config", { newConfig }),
  setWindowMode: (mode: "mini" | "workspace") =>
    invoke<void>("set_window_mode", { mode }),
  setAlwaysOnTop: (pinned: boolean) =>
    invoke<void>("set_always_on_top", { pinned }),
  hideToTray: () => invoke<void>("hide_to_tray"),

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
  lookupWord: (word: string) =>
    invoke<DefinitionResult[]>("lookup_word", { word }),
  getHistory: (limit = 50) => invoke<HistoryItem[]>("get_history", { limit }),
  clearHistory: () => invoke<void>("clear_history"),

  toggleVocab: (word: string, note = "") =>
    invoke<boolean>("toggle_vocab", { word, note }),
  listVocab: () => invoke<VocabItem[]>("list_vocab"),

  askAiStream: (requestId: string, query: string, bypassCache = false) =>
    invoke<void>("ask_ai_stream", { requestId, query, bypassCache }),
  testAiConfig: (aiConfig: AiConfig, networkConfig?: NetworkConfig) =>
    invoke<string>("test_ai_config", { aiConfig, networkConfig }),
  testNetworkProxy: (networkConfig: NetworkConfig) =>
    invoke<string>("test_network_proxy", { networkConfig }),
  clearAiCache: () => invoke<void>("clear_ai_cache"),

  checkUpdate: () => invoke<UpdateCheckResult>("check_update"),
  installPortableUpdate: (
    downloadUrl: string,
    checksumsUrl: string | null,
    assetName: string | null,
  ) =>
    invoke<void>("install_portable_update", {
      downloadUrl,
      checksumsUrl,
      assetName,
    }),
};
