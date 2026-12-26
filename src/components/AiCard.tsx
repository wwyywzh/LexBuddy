import { useEffect, useMemo, useRef, useState } from "react";
import {
  Check,
  ChevronDown,
  ChevronRight,
  Copy,
  RefreshCw,
  Settings2,
  Sparkles,
} from "lucide-react";
import type { AiConfig } from "../types";

interface AiCardProps {
  query: string;
  aiConfig: AiConfig;
  content: string;
  loading: boolean;
  fromCache: boolean;
  error: string | null;
  onAsk: (bypassCache: boolean) => void;
  onOpenAiSettings: () => void;
}

function escapeHtml(text: string): string {
  return text
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

function formatInlineMarkdown(s: string): string {
  const codeTokens: string[] = [];
  const escaped = escapeHtml(s).replace(/`([^`]+)`/g, (_m, code: string) => {
    const idx = codeTokens.length;
    codeTokens.push(
      `<code class="px-1 py-0.5 rounded bg-black/10 dark:bg-white/10 font-mono text-[12px]">${code}</code>`,
    );
    return `\u0000CODE${idx}\u0000`;
  });
  const formatted = escaped
    .replace(/\*\*([^*]+)\*\*/g, '<strong class="font-semibold">$1</strong>')
    .replace(/\*([^*]+)\*/g, '<em class="italic">$1</em>');
  return formatted.replace(/\u0000CODE(\d+)\u0000/g, (_m, idxStr: string) => {
    return codeTokens[Number(idxStr)] ?? "";
  });
}

function splitTableRow(line: string): string[] {
  const trimmed = line.trim().replace(/^\|/, "").replace(/\|$/, "");
  return trimmed.split("|").map((c) => c.trim());
}

function isTableSeparator(line: string): boolean {
  const cells = splitTableRow(line);
  return cells.length > 0 && cells.every((c) => /^:?-{3,}:?$/.test(c));
}

export function renderSimpleMarkdown(md: string): string {
  const lines = md.replace(/\r\n/g, "\n").split("\n");
  const out: string[] = [];
  let listKind: "ul" | "ol" | null = null;
  let inCodeBlock = false;
  let codeLines: string[] = [];

  const closeList = () => {
    if (listKind) {
      out.push(listKind === "ol" ? "</ol>" : "</ul>");
      listKind = null;
    }
  };

  for (let i = 0; i < lines.length; i++) {
    const rawLine = lines[i];
    const line = rawLine.trim();

    if (line.startsWith("```")) {
      closeList();
      if (!inCodeBlock) {
        inCodeBlock = true;
        codeLines = [];
      } else {
        out.push(
          `<pre class="my-1.5 p-2.5 rounded-lg bg-black/10 dark:bg-white/10 overflow-x-auto text-xs font-mono leading-relaxed"><code>${escapeHtml(codeLines.join("\n"))}</code></pre>`,
        );
        inCodeBlock = false;
        codeLines = [];
      }
      continue;
    }

    if (inCodeBlock) {
      codeLines.push(rawLine);
      continue;
    }

    if (!line) {
      closeList();
      continue;
    }

    if (
      line.includes("|") &&
      i + 1 < lines.length &&
      lines[i + 1].trim().includes("|") &&
      isTableSeparator(lines[i + 1])
    ) {
      closeList();
      const headers = splitTableRow(line);
      i += 1;
      const bodyRows: string[][] = [];
      while (
        i + 1 < lines.length &&
        lines[i + 1].trim().includes("|") &&
        !lines[i + 1].trim().startsWith("```")
      ) {
        i += 1;
        bodyRows.push(splitTableRow(lines[i]));
      }
      const headHtml = headers
        .map(
          (h) =>
            `<th class="text-left font-semibold px-2 py-1 border-b border-black/10 dark:border-white/10">${formatInlineMarkdown(h)}</th>`,
        )
        .join("");
      const bodyHtml = bodyRows
        .map(
          (row) =>
            `<tr>${headers
              .map(
                (_h, colIdx) =>
                  `<td class="px-2 py-1 border-b border-black/5 dark:border-white/5 align-top">${formatInlineMarkdown(row[colIdx] ?? "")}</td>`,
              )
              .join("")}</tr>`,
        )
        .join("");
      out.push(
        `<div class="my-1.5 overflow-x-auto"><table class="w-full text-xs border-collapse"><thead><tr>${headHtml}</tr></thead><tbody>${bodyHtml}</tbody></table></div>`,
      );
      continue;
    }

    if (line.startsWith("### ")) {
      closeList();
      out.push(`<h4 class="text-xs font-bold mt-2.5 mb-1 opacity-90">${formatInlineMarkdown(line.slice(4))}</h4>`);
    } else if (line.startsWith("## ")) {
      closeList();
      out.push(`<h3 class="text-sm font-bold mt-2.5 mb-1">${formatInlineMarkdown(line.slice(3))}</h3>`);
    } else if (line.startsWith("# ")) {
      closeList();
      out.push(`<h3 class="text-sm font-bold mt-2 mb-1">${formatInlineMarkdown(line.slice(2))}</h3>`);
    } else if (line.startsWith("> ")) {
      closeList();
      out.push(`<blockquote class="pl-2.5 my-1 border-l-2 border-blue-500/50 opacity-85 text-xs">${formatInlineMarkdown(line.slice(2))}</blockquote>`);
    } else if (/^[-*•]\s+/.test(line)) {
      if (listKind !== "ul") {
        closeList();
        out.push('<ul class="list-disc pl-4 space-y-1 my-1">');
        listKind = "ul";
      }
      const itemText = line.replace(/^[-*•]\s+/, "");
      out.push(`<li class="leading-relaxed">${formatInlineMarkdown(itemText)}</li>`);
    } else if (/^\d+\.\s+/.test(line)) {
      if (listKind !== "ol") {
        closeList();
        out.push('<ol class="list-decimal pl-4 space-y-1 my-1">');
        listKind = "ol";
      }
      const itemText = line.replace(/^\d+\.\s+/, "");
      out.push(`<li class="leading-relaxed">${formatInlineMarkdown(itemText)}</li>`);
    } else {
      closeList();
      out.push(`<p class="leading-relaxed my-1">${formatInlineMarkdown(line)}</p>`);
    }
  }

  if (inCodeBlock && codeLines.length > 0) {
    out.push(
      `<pre class="my-1.5 p-2.5 rounded-lg bg-black/10 dark:bg-white/10 overflow-x-auto text-xs font-mono leading-relaxed"><code>${escapeHtml(codeLines.join("\n"))}</code></pre>`,
    );
  }
  closeList();
  return out.join("\n");
}

export function AiCard({
  query,
  aiConfig,
  content,
  loading,
  fromCache,
  error,
  onAsk,
  onOpenAiSettings,
}: AiCardProps) {
  const [collapsed, setCollapsed] = useState(false);
  const [copied, setCopied] = useState(false);
  const copyTimerRef = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
      }
    };
  }, []);

  const hasConfig = Boolean(aiConfig.base_url.trim() && aiConfig.model.trim());
  const renderedHtml = useMemo(() => renderSimpleMarkdown(content), [content]);

  const handleCopy = () => {
    if (!content || !navigator.clipboard?.writeText) return;
    navigator.clipboard
      .writeText(content)
      .then(() => {
        if (copyTimerRef.current !== null) {
          window.clearTimeout(copyTimerRef.current);
        }
        setCopied(true);
        copyTimerRef.current = window.setTimeout(() => {
          setCopied(false);
          copyTimerRef.current = null;
        }, 1400);
      })
      .catch(() => {});
  };

  if (!aiConfig.enabled) return null;

  return (
    <div
      className="rounded-xl border overflow-hidden transition-all"
      style={{
        background: "var(--bg-card)",
        borderColor: "var(--border-subtle)",
      }}
    >
      {/* Header */}
      <div
        className="px-3.5 py-2.5 flex items-center justify-between gap-2 border-b"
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
            <Sparkles className="w-3.5 h-3.5" />
          </span>
          <span className="text-xs font-semibold truncate">AI 语境解析</span>
          <span
            className="text-[11px] px-1.5 py-0.5 rounded font-mono truncate max-w-[130px]"
            style={{ background: "var(--bg-tag)", color: "var(--text-muted)" }}
          >
            {aiConfig.model || "未配置模型"}
          </span>
          {fromCache && !loading && content && (
            <span
              className="text-[11px] px-1.5 py-0.5 rounded"
              style={{ background: "var(--accent-soft)", color: "var(--accent-text)" }}
            >
              缓存
            </span>
          )}
        </button>

        <div className="flex items-center gap-1 shrink-0">
          {content && !loading && (
            <>
              <button
                onClick={handleCopy}
                title="复制 AI 释义"
                className="p-1 rounded-md hover:opacity-80 cursor-pointer"
                style={{ color: "var(--text-muted)" }}
              >
                {copied ? <Check className="w-3.5 h-3.5 text-emerald-500" /> : <Copy className="w-3.5 h-3.5" />}
              </button>
              <button
                onClick={() => onAsk(true)}
                title="绕过缓存重新生成"
                className="p-1 rounded-md hover:opacity-80 cursor-pointer"
                style={{ color: "var(--text-muted)" }}
              >
                <RefreshCw className="w-3.5 h-3.5" />
              </button>
            </>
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
        <div className="px-3.5 py-3 text-sm select-text">
          {!hasConfig ? (
            <div className="flex flex-wrap items-center justify-between gap-2 text-xs" style={{ color: "var(--text-muted)" }}>
              <span>尚未配置 OpenAI Compatible API（支持 OpenAI / DeepSeek / 硅基流动 / Ollama）。</span>
              <button
                onClick={onOpenAiSettings}
                className="inline-flex items-center gap-1 px-2.5 py-1 rounded-lg font-medium cursor-pointer"
                style={{ background: "var(--accent-soft)", color: "var(--accent-text)" }}
              >
                <Settings2 className="w-3.5 h-3.5" />
                去配置 API
              </button>
            </div>
          ) : error ? (
            <div className="space-y-2">
              <div className="text-xs text-rose-500 break-all">{error}</div>
              <div className="flex items-center gap-2">
                <button
                  onClick={() => onAsk(true)}
                  className="px-2.5 py-1 rounded-lg text-xs font-medium cursor-pointer"
                  style={{ background: "var(--accent-soft)", color: "var(--accent-text)" }}
                >
                  重试
                </button>
                <button
                  onClick={onOpenAiSettings}
                  className="px-2.5 py-1 rounded-lg text-xs cursor-pointer"
                  style={{ background: "var(--bg-tag)", color: "var(--text-secondary)" }}
                >
                  检查 API 设置
                </button>
              </div>
            </div>
          ) : loading && !content ? (
            <div className="flex items-center gap-2 text-xs py-1" style={{ color: "var(--text-muted)" }}>
              <span className="w-3.5 h-3.5 border-2 border-current border-t-transparent rounded-full animate-spin" style={{ color: "var(--accent)" }} />
              <span>正在流式生成「{query}」的语境解析...</span>
            </div>
          ) : content ? (
            <div className="space-y-1">
              <div
                className="text-sm"
                style={{ color: "var(--text-primary)" }}
                dangerouslySetInnerHTML={{ __html: renderedHtml }}
              />
              {loading && (
                <span className="inline-block w-1.5 h-3.5 animate-pulse align-middle ml-0.5" style={{ background: "var(--accent)" }} />
              )}
            </div>
          ) : (
            <div className="flex items-center justify-between gap-2 text-xs" style={{ color: "var(--text-muted)" }}>
              <span>点击按需触发 AI 释义与语境例句（自动本地缓存，节省 Token）。</span>
              <button
                onClick={() => onAsk(false)}
                className="px-3 py-1.5 rounded-lg text-xs font-medium text-white shrink-0 cursor-pointer hover:opacity-90"
                style={{ background: "var(--accent)" }}
              >
                用 AI 解析
              </button>
            </div>
          )}
        </div>
      )}
    </div>
  );
}
