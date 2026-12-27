export interface AiConfig {
  enabled: boolean;
  trigger_mode: "manual" | "sentence_auto" | "always" | string;
  base_url: string;
  api_key: string;
  model: string;
  system_prompt: string;
  temperature: number;
  cache_enabled: boolean;
  disable_thinking: boolean;
}

export interface UpdaterConfig {
  repo: string;
  proxy_prefix: string;
  auto_check: boolean;
}

export interface NetworkConfig {
  proxy_mode: "system" | "direct" | "custom" | string;
  proxy_url: string;
  apply_to_ai: boolean;
  apply_to_updater: boolean;
}

export type ColorTheme = "cobalt" | "emerald" | "violet" | "amber" | "rose" | "slate";
export type FontSizeTier = "small" | "normal" | "large" | "xlarge";

export interface AppConfig {
  theme: "system" | "light" | "dark" | string;
  color_theme: ColorTheme | string;
  font_size: FontSizeTier | string;
  hotkey: string;
  sleep_after_minutes: number;
  start_minimized: boolean;
  auto_start: boolean;
  default_window_mode: "mini" | "workspace" | string;
  always_on_top: boolean;
  disable_mini_mode: boolean;
  mini_max_dicts: number;
  network: NetworkConfig;
  ai: AiConfig;
  updater: UpdaterConfig;
}

export interface PendingOpen {
  mode: "mini" | "workspace" | string | null;
  settings_section: "general" | "dictionaries" | "network" | "ai" | "updater" | string | null;
}

export interface RuntimeInfo {
  version: string;
  is_portable: boolean;
  data_dir: string;
  local_dicts_dir: string;
  exe_path: string;
  platform: string;
  hotkey_error?: string | null;
}

export interface DictionaryInfo {
  id: number;
  name: string;
  description: string;
  mdx_path: string;
  mdd_count: number;
  is_relative: boolean;
  enabled: boolean;
  sort_order: number;
  entry_count: number;
  file_size: number;
  indexed_at: string;
  file_exists: boolean;
}

export interface SuggestionItem {
  word: string;
  dict_count: number;
}

export interface DefinitionResult {
  dict_id: number;
  dict_name: string;
  word: string;
  redirected_from: string | null;
  html: string;
}

export interface HistoryItem {
  word: string;
  count: number;
  last_looked_up: string;
}

export interface VocabItem {
  word: string;
  note: string;
  created_at: string;
}

export interface VocabImportResult {
  added: number;
  skipped: number;
  total: number;
}

export interface UpdateCheckResult {
  current_version: string;
  latest_version: string;
  has_update: boolean;
  release_url: string;
  release_notes: string;
  published_at: string;
  portable_download_url: string | null;
  checksums_url: string | null;
  portable_asset_name: string | null;
  can_in_place_update: boolean;
}

export interface UpdateProgressEvent {
  stage: string;
  downloaded: number;
  total: number | null;
  message: string;
}

export interface AiChunkEvent {
  request_id: string;
  delta: string;
}

export interface AiDoneEvent {
  request_id: string;
  full_text: string;
  from_cache: boolean;
}

export interface AiErrorEvent {
  request_id: string;
  message: string;
}
