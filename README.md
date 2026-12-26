# LexBuddy

轻量、低资源消耗、常驻系统托盘的现代桌面词典（Windows 11 优先，面向 macOS 跨平台架构）。

## 核心特性

- **极低常驻内存（托盘深度休眠）**：基于 Tauri 2 (Rust + 系统 WebView2)。关闭窗口即收起到系统托盘；闲置超过设定分钟数后自动销毁 WebView 窗口，后台仅保留纯 Rust 托盘与全局热键监听（约 **6–12 MB** 内存，CPU 0%）。
- **方案 C 双态界面**：
  - **迷你悬浮查词卡片**：按 `Alt + Space` 随时唤起，支持窗口置顶与 `Esc` 瞬时隐藏；
  - **完整双栏工作台**：一键展开，支持多词典对照阅读、联想词/历史记录、词典库管理、生词本与设置中心。
- **MDX / MDD 零解压高性能引擎**：
  - 支持导入欧陆 / MDict `.mdx` 词典，仅将词条偏移建立轻量 SQLite 索引，**不复制原词典文件**；
  - 同级 `.mdd` 资源（CSS / 图片 / 字体 / 音频）通过自定义协议按需流式读取，**零解压不占硬盘**；
  - 每本词典运行在独立沙盒中，样式互不干扰，支持暗色模式适配与 `@@@LINK=` 跳转。
- **内置 OpenAI Compatible API**：
  - 兼容 OpenAI、DeepSeek、OpenRouter、硅基流动、本地 Ollama 等任意 OpenAI 格式接口；
  - Rust 后端直连 SSE 流式输出，支持「手动触发 / 长句自动触发 / 总是触发」与本地 SQLite 缓存省 Token。
- **真·便携模式、网络代理 & 原地在线自升级**：
  - 把单个 `LexBuddy-*-windows-x64-portable.exe` 放进 C 盘任意自建目录（如 `C:\Tools\LexBuddy\`）即可直接运行；
  - 配置、索引库和 WebView2 缓存全部保存在同级 `data/` 目录，词典可放在同级 `dicts/`（自动扫描、相对路径）或外部任意盘符引用；
  - 内置**可配置网络代理**（系统代理 / 直连 / 自定义 HTTP、HTTPS、SOCKS5 代理），可独立控制是否作用于 OpenAI API 与在线升级；
  - 内置 **6 套明暗自适应配色主题**（晴空蓝、森氧绿、暮光紫、暖纸杏、绯樱红、极简墨）与 **4 档全局字号**（小 / 正常 / 大 / 很大，同步作用于界面与 MDX 词典正文）；
  - 内置 GitHub Releases 更新检查与 SHA-256 校验，支持 Windows 便携单文件**原地替换并自动重启升级**（支持代理与可选加速镜像前缀）。

## 便携目录结构示例

```text
C:\Tools\LexBuddy\
├── LexBuddy.exe        # 单个绿色主程序（支持原地在线自升级）
├── dicts\              # 可选：放入 .mdx / .mdd 自动扫描，整包搬家不失效
└── data\               # 自动生成：所有数据与缓存，不污染系统盘
    ├── config.json
    ├── lexbuddy.db
    └── webview2\
```

## 构建与发版

### 自动发布（GitHub Actions）

推送语义化版本标签即可自动触发 Windows 11 构建（单文件便携 `.exe` + NSIS 安装包 + `SHA256SUMS.txt`）并发布到 GitHub Releases：

```bash
git tag v0.1.0
git push origin v0.1.0
```

也可以在 GitHub 仓库的 **Actions → Release Build → Run workflow** 中手动触发构建（可勾选 `build_macos` 同步构建 macOS `.dmg`）。

### 本地开发

```bash
npm install
npm run tauri dev
```
