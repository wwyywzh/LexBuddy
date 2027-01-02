use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AiConfig {
    pub enabled: bool,
    /// "manual" | "sentence_auto" | "always"
    pub trigger_mode: String,
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub system_prompt: String,
    pub temperature: f32,
    pub cache_enabled: bool,
    pub disable_thinking: bool,
}

impl Default for AiConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            trigger_mode: "sentence_auto".to_string(),
            base_url: "https://api.openai.com/v1".to_string(),
            api_key: String::new(),
            model: "gpt-4o-mini".to_string(),
            system_prompt: "你是专业且简洁的双语词典助手。若用户输入单个词或短语，请按以下简洁结构输出 Markdown：\n1. **核心释义**（按词性分条，中英对照）\n2. **地道例句**（2 句带中文翻译）\n3. **常见搭配 / 近义辨析**（简明扼要）\n若用户输入完整句子或段落，请给出自然流畅的中文翻译，并简要拆解其中的关键词汇与语法结构。".to_string(),
            temperature: 0.3,
            cache_enabled: true,
            disable_thinking: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdaterConfig {
    pub repo: String,
    /// Optional GitHub mirror prefix, e.g. "https://ghfast.top/" (empty = direct)
    pub proxy_prefix: String,
    pub auto_check: bool,
}

impl Default for UpdaterConfig {
    fn default() -> Self {
        Self {
            repo: "wwyywzh/LexBuddy".to_string(),
            proxy_prefix: String::new(),
            auto_check: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NetworkConfig {
    /// "system" | "direct" | "custom"
    pub proxy_mode: String,
    /// Custom proxy URL, e.g. "http://127.0.0.1:7890" or "socks5://127.0.0.1:10808"
    pub proxy_url: String,
    pub apply_to_ai: bool,
    pub apply_to_updater: bool,
    pub apply_to_online_dict: bool,
}

impl Default for NetworkConfig {
    fn default() -> Self {
        Self {
            proxy_mode: "system".to_string(),
            proxy_url: String::new(),
            apply_to_ai: true,
            apply_to_updater: true,
            apply_to_online_dict: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WebDictTemplate {
    pub id: String,
    pub name: String,
    /// URL template containing `{word}`, e.g. "https://dictionary.cambridge.org/dictionary/english/{word}"
    pub url_template: String,
    pub enabled: bool,
    /// "en" | "ja" | "all"
    pub lang: String,
}

impl Default for WebDictTemplate {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            url_template: String::new(),
            enabled: true,
            lang: "all".to_string(),
        }
    }
}

/// Validate that a web dictionary URL template uses http/https, has no embedded credentials,
/// and does not allow `{word}` inside the URL host/authority.
pub fn is_safe_web_dict_url_template(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() || !trimmed.contains("{word}") {
        return false;
    }
    let sentinel = trimmed.replace("{word}", "lexbuddyprobe");
    let Ok(parsed) = reqwest::Url::parse(&sentinel) else {
        return false;
    };
    if parsed.scheme() != "https" && parsed.scheme() != "http" {
        return false;
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return false;
    }
    let host = parsed.host_str().unwrap_or("");
    if host.is_empty() || host.contains("lexbuddyprobe") {
        return false;
    }
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OnlineDictConfig {
    pub enabled: bool,
    /// "fallback" (auto when local MDX misses) | "always" | "manual"
    pub trigger_mode: String,
    pub enable_en_api: bool,
    pub enable_ja_api: bool,
    /// Optional unofficial Youdao API (EN-ZH / JA-ZH), default off.
    pub enable_youdao_api: bool,
    pub cache_enabled: bool,
    pub web_dicts: Vec<WebDictTemplate>,
}

impl Default for OnlineDictConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            trigger_mode: "fallback".to_string(),
            enable_en_api: true,
            enable_ja_api: true,
            enable_youdao_api: false,
            cache_enabled: true,
            web_dicts: vec![
                WebDictTemplate {
                    id: "cambridge-en".to_string(),
                    name: "剑桥英英".to_string(),
                    url_template: "https://dictionary.cambridge.org/dictionary/english/{word}".to_string(),
                    enabled: true,
                    lang: "en".to_string(),
                },
                WebDictTemplate {
                    id: "cambridge-zhs".to_string(),
                    name: "剑桥英汉".to_string(),
                    url_template: "https://dictionary.cambridge.org/zhs/%E8%AF%8D%E5%85%B8/%E8%8B%B1%E8%AF%AD-%E6%B1%89%E8%AF%AD-%E7%AE%80%E4%BD%93/{word}".to_string(),
                    enabled: true,
                    lang: "en".to_string(),
                },
                WebDictTemplate {
                    id: "bing-dict".to_string(),
                    name: "必应词典".to_string(),
                    url_template: "https://www.bing.com/dict/search?q={word}".to_string(),
                    enabled: true,
                    lang: "en".to_string(),
                },
                WebDictTemplate {
                    id: "youdao-en".to_string(),
                    name: "有道英汉".to_string(),
                    url_template: "https://www.youdao.com/result?word={word}&lang=en".to_string(),
                    enabled: true,
                    lang: "en".to_string(),
                },
                WebDictTemplate {
                    id: "iciba-en".to_string(),
                    name: "金山词霸".to_string(),
                    url_template: "https://www.iciba.com/word?w={word}".to_string(),
                    enabled: true,
                    lang: "en".to_string(),
                },
                WebDictTemplate {
                    id: "hujiang-ja".to_string(),
                    name: "沪江小D(日中)".to_string(),
                    url_template: "https://dict.hjenglish.com/jp/jc/{word}".to_string(),
                    enabled: true,
                    lang: "ja".to_string(),
                },
                WebDictTemplate {
                    id: "youdao-ja".to_string(),
                    name: "有道日汉".to_string(),
                    url_template: "https://www.youdao.com/result?word={word}&lang=ja".to_string(),
                    enabled: true,
                    lang: "ja".to_string(),
                },
                WebDictTemplate {
                    id: "weblio-cjjc".to_string(),
                    name: "Weblio日中".to_string(),
                    url_template: "https://cjjc.weblio.jp/content/{word}".to_string(),
                    enabled: true,
                    lang: "ja".to_string(),
                },
                WebDictTemplate {
                    id: "weblio-ja".to_string(),
                    name: "Weblio(国语)".to_string(),
                    url_template: "https://www.weblio.jp/content/{word}".to_string(),
                    enabled: true,
                    lang: "ja".to_string(),
                },
                WebDictTemplate {
                    id: "moji-ja".to_string(),
                    name: "MOJi辞书".to_string(),
                    url_template: "https://www.mojidict.com/searchText/{word}".to_string(),
                    enabled: true,
                    lang: "ja".to_string(),
                },
            ],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    /// "system" | "light" | "dark"
    pub theme: String,
    /// "cobalt" | "emerald" | "violet" | "amber" | "rose" | "slate"
    pub color_theme: String,
    /// "small" | "normal" | "large" | "xlarge"
    pub font_size: String,
    /// Global shortcut to toggle lookup window
    pub hotkey: String,
    /// Minutes hidden in tray before destroying WebView to release RAM (0 = never destroy)
    pub sleep_after_minutes: u32,
    pub start_minimized: bool,
    pub auto_start: bool,
    /// "mini" | "workspace"
    pub default_window_mode: String,
    pub always_on_top: bool,
    /// Disable mini mode completely and always use workspace mode
    pub disable_mini_mode: bool,
    /// Number of dictionaries to show in mini mode (clamped to 1..=3)
    pub mini_max_dicts: u32,
    pub network: NetworkConfig,
    pub online_dict: OnlineDictConfig,
    pub ai: AiConfig,
    pub updater: UpdaterConfig,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            theme: "system".to_string(),
            color_theme: "cobalt".to_string(),
            font_size: "normal".to_string(),
            hotkey: "Alt+Space".to_string(),
            sleep_after_minutes: 3,
            start_minimized: false,
            auto_start: false,
            default_window_mode: "mini".to_string(),
            always_on_top: false,
            disable_mini_mode: false,
            mini_max_dicts: 1,
            network: NetworkConfig::default(),
            online_dict: OnlineDictConfig::default(),
            ai: AiConfig::default(),
            updater: UpdaterConfig::default(),
        }
    }
}

impl AppConfig {
    pub fn normalized(mut self) -> Self {
        self.mini_max_dicts = self.mini_max_dicts.clamp(1, 3);
        if self.disable_mini_mode {
            self.default_window_mode = "workspace".to_string();
        } else if self.default_window_mode != "workspace" && self.default_window_mode != "mini" {
            self.default_window_mode = "mini".to_string();
        }
        match self.online_dict.trigger_mode.as_str() {
            "fallback" | "always" | "manual" => {}
            _ => self.online_dict.trigger_mode = "fallback".to_string(),
        }
        self.online_dict.web_dicts = self
            .online_dict
            .web_dicts
            .into_iter()
            .enumerate()
            .filter_map(|(idx, mut w)| {
                w.name = w.name.trim().to_string();
                w.url_template = w.url_template.trim().to_string();
                if w.name.is_empty() || !is_safe_web_dict_url_template(&w.url_template) {
                    return None;
                }
                if w.id.trim().is_empty() {
                    w.id = format!("web-{}", idx + 1);
                }
                w.lang = match w.lang.trim().to_ascii_lowercase().as_str() {
                    "en" => "en".to_string(),
                    "ja" => "ja".to_string(),
                    _ => "all".to_string(),
                };
                Some(w)
            })
            .collect();
        self
    }

    pub fn load(path: &Path) -> Self {
        match fs::read_to_string(path) {
            Ok(raw) => match serde_json::from_str::<Self>(&raw) {
                Ok(cfg) => cfg.normalized(),
                Err(_) => {
                    // Preserve corrupted config before falling back to defaults
                    let mut bak_os = path.as_os_str().to_os_string();
                    bak_os.push(".bak");
                    let _ = fs::copy(path, std::path::PathBuf::from(bak_os));
                    Self::default()
                }
            },
            Err(_) => {
                let cfg = Self::default();
                let _ = cfg.save(path);
                cfg
            }
        }
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let content = serde_json::to_string_pretty(self)?;
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let mut tmp_os = path.as_os_str().to_os_string();
        tmp_os.push(format!(".{}.{}.tmp", std::process::id(), seq));
        let tmp_path = std::path::PathBuf::from(tmp_os);
        {
            use std::io::Write;
            let mut file = fs::File::create(&tmp_path)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = file.set_permissions(fs::Permissions::from_mode(0o600));
            }
            file.write_all(content.as_bytes())?;
            file.sync_all()?;
        }
        if let Err(e) = fs::rename(&tmp_path, path) {
            let _ = fs::remove_file(&tmp_path);
            return Err(e.into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_corrupted_config_is_backed_up_before_default_fallback() {
        let dir = std::env::temp_dir().join(format!("lexbuddy_cfg_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let cfg_path = dir.join("config.json");
        fs::write(&cfg_path, "{ broken json ").unwrap();

        let loaded = AppConfig::load(&cfg_path);
        assert_eq!(loaded.hotkey, "Alt+Space");
        assert_eq!(loaded.mini_max_dicts, 1);

        let bak_path = dir.join("config.json.bak");
        assert!(bak_path.is_file());
        assert_eq!(fs::read_to_string(&bak_path).unwrap(), "{ broken json ");

        fs::write(&cfg_path, r#"{"mini_max_dicts": 0}"#).unwrap();
        assert_eq!(AppConfig::load(&cfg_path).mini_max_dicts, 1);

        fs::write(&cfg_path, r#"{"mini_max_dicts": 9}"#).unwrap();
        assert_eq!(AppConfig::load(&cfg_path).mini_max_dicts, 3);

        fs::write(&cfg_path, r#"{"mini_max_dicts": 2}"#).unwrap();
        assert_eq!(AppConfig::load(&cfg_path).mini_max_dicts, 2);

        fs::write(
            &cfg_path,
            r#"{"disable_mini_mode": true, "default_window_mode": "mini"}"#,
        )
        .unwrap();
        let no_mini = AppConfig::load(&cfg_path);
        assert!(no_mini.disable_mini_mode);
        assert_eq!(no_mini.default_window_mode, "workspace");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_online_dict_normalization_and_url_safety() {
        assert!(is_safe_web_dict_url_template("https://example.com/dict?q={word}"));
        assert!(is_safe_web_dict_url_template("https://dictionary.cambridge.org/zhs/%E8%AF%8D%E5%85%B8/%E8%8B%B1%E8%AF%AD-%E6%B1%89%E8%AF%AD-%E7%AE%80%E4%BD%93/{word}"));
        assert!(!is_safe_web_dict_url_template("javascript:alert('{word}')"));
        assert!(!is_safe_web_dict_url_template("https://{word}.example.com/"));
        assert!(!is_safe_web_dict_url_template("https://user:pass@example.com/{word}"));
        assert!(!is_safe_web_dict_url_template("https://example.com/no-placeholder"));

        let partial = r#"{
            "online_dict": {
                "trigger_mode": "invalid_mode",
                "web_dicts": [
                    { "name": "Valid", "url_template": "  https://example.com/?q={word}  " },
                    { "name": "BadScheme", "url_template": "file:///etc/{word}" },
                    { "name": "BadHost", "url_template": "https://{word}/search" }
                ]
            }
        }"#;
        let cfg: AppConfig = serde_json::from_str(partial).unwrap();
        let norm = cfg.normalized();
        assert_eq!(norm.online_dict.trigger_mode, "fallback");
        assert!(!norm.online_dict.enable_youdao_api);
        assert_eq!(norm.online_dict.web_dicts.len(), 1);
        assert_eq!(norm.online_dict.web_dicts[0].id, "web-1");
        assert!(norm.online_dict.web_dicts[0].enabled);
        assert_eq!(norm.online_dict.web_dicts[0].lang, "all");
        assert_eq!(
            norm.online_dict.web_dicts[0].url_template,
            "https://example.com/?q={word}"
        );
    }
}
