import { useEffect, useRef, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import {
  AlertTriangle,
  ArrowDown,
  ArrowUp,
  BookOpen,
  FolderSearch,
  Plus,
  Trash2,
} from "lucide-react";
import { api } from "../lib/tauri";
import type { DictionaryInfo, RuntimeInfo } from "../types";

interface DictionaryLibraryProps {
  dictionaries: DictionaryInfo[];
  runtimeInfo: RuntimeInfo | null;
  onRefresh: () => Promise<void>;
}

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
}

export function DictionaryLibrary({
  dictionaries,
  runtimeInfo,
  onRefresh,
}: DictionaryLibraryProps) {
  const [busyMsg, setBusyMsg] = useState<string | null>(null);
  const [noticeMsg, setNoticeMsg] = useState<string | null>(null);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const noticeTimerRef = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      if (noticeTimerRef.current !== null) {
        window.clearTimeout(noticeTimerRef.current);
      }
    };
  }, []);

  const showNotice = (msg: string) => {
    if (noticeTimerRef.current !== null) {
      window.clearTimeout(noticeTimerRef.current);
    }
    setNoticeMsg(msg);
    noticeTimerRef.current = window.setTimeout(() => {
      setNoticeMsg(null);
      noticeTimerRef.current = null;
    }, 2400);
  };

  const handleImport = async () => {
    setErrorMsg(null);
    setNoticeMsg(null);
    try {
      const selected = await open({
        multiple: true,
        title: "选择 MDict 词典文件 (.mdx)",
        filters: [{ name: "MDict Dictionary", extensions: ["mdx", "MDX"] }],
      });
      if (!selected) return;
      const paths = Array.isArray(selected) ? selected : [selected];
      if (!paths.length) return;

      setBusyMsg(`正在建立 SQLite 索引（共 ${paths.length} 个词典，大词典仅需数秒）...`);
      await api.importMdxFiles(paths);
      await onRefresh();
      showNotice(`成功导入 ${paths.length} 本词典`);
    } catch (e) {
      setErrorMsg(String(e));
    } finally {
      setBusyMsg(null);
    }
  };

  const handleScanLocal = async () => {
    setErrorMsg(null);
    setNoticeMsg(null);
    setBusyMsg("正在扫描同级 dicts/ 文件夹...");
    try {
      const added = await api.scanLocalDicts();
      await onRefresh();
      if (added.length === 0) {
        showNotice("扫描完成：未发现新的 .mdx 词典文件");
      } else {
        showNotice(`已自动导入 ${added.length} 本本地词典`);
      }
    } catch (e) {
      setErrorMsg(String(e));
    } finally {
      setBusyMsg(null);
    }
  };

  const handleToggle = async (dict: DictionaryInfo) => {
    setErrorMsg(null);
    try {
      await api.setDictionaryEnabled(dict.id, !dict.enabled);
      await onRefresh();
    } catch (e) {
      setErrorMsg(String(e));
    }
  };

  const handleDelete = async (dict: DictionaryInfo) => {
    setErrorMsg(null);
    try {
      await api.deleteDictionary(dict.id);
      await onRefresh();
    } catch (e) {
      setErrorMsg(String(e));
    }
  };

  const handleMove = async (index: number, delta: -1 | 1) => {
    const target = index + delta;
    if (target < 0 || target >= dictionaries.length) return;
    setErrorMsg(null);
    try {
      const ids = dictionaries.map((d) => d.id);
      [ids[index], ids[target]] = [ids[target], ids[index]];
      await api.reorderDictionaries(ids);
      await onRefresh();
    } catch (e) {
      setErrorMsg(String(e));
    }
  };

  return (
    <div className="h-full w-full overflow-y-auto p-3.5 space-y-3">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div>
          <h2 className="text-base font-bold">词典库管理</h2>
          <p className="text-xs mt-1" style={{ color: "var(--text-muted)" }}>
            支持导入欧陆 / MDict 的 <code className="font-mono">.mdx</code> 词典，同目录的 <code className="font-mono">.mdd</code> 音频/图片/CSS 会自动零解压关联，绝不复制原文件。
          </p>
        </div>
        <div className="flex items-center gap-2 shrink-0">
          <button
            onClick={handleScanLocal}
            disabled={!!busyMsg}
            className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-lg border text-xs font-medium cursor-pointer hover:opacity-85 disabled:opacity-50"
            style={{
              background: "var(--bg-card)",
              borderColor: "var(--border-subtle)",
              color: "var(--text-primary)",
            }}
          >
            <FolderSearch className="w-3.5 h-3.5" />
            扫描 dicts/
          </button>
          <button
            onClick={handleImport}
            disabled={!!busyMsg}
            className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-lg text-xs font-medium text-white cursor-pointer hover:opacity-90 disabled:opacity-50"
            style={{ background: "var(--accent)" }}
          >
            <Plus className="w-3.5 h-3.5" />
            导入 .mdx 词典
          </button>
        </div>
      </div>

      {runtimeInfo && (
        <div
          className="px-3.5 py-2.5 rounded-xl border text-xs flex flex-wrap items-center justify-between gap-2"
          style={{
            background: "var(--bg-sidebar)",
            borderColor: "var(--border-subtle)",
            color: "var(--text-secondary)",
          }}
        >
          <span>
            便携扫描目录：<code className="font-mono select-text">{runtimeInfo.local_dicts_dir}</code>
          </span>
          <span className="opacity-75">放入此目录的词典按相对路径存储，整包搬家不失效</span>
        </div>
      )}

      {busyMsg && (
        <div
          className="px-3.5 py-2.5 rounded-xl text-xs flex items-center gap-2"
          style={{ background: "var(--accent-soft)", color: "var(--accent-text)" }}
        >
          <span className="w-3.5 h-3.5 border-2 border-current border-t-transparent rounded-full animate-spin shrink-0" />
          <span>{busyMsg}</span>
        </div>
      )}

      {noticeMsg && !busyMsg && (
        <div
          className="px-3.5 py-2.5 rounded-xl text-xs"
          style={{ background: "var(--accent-soft)", color: "var(--accent-text)" }}
        >
          {noticeMsg}
        </div>
      )}

      {errorMsg && (
        <div className="px-3.5 py-2.5 rounded-xl text-xs bg-rose-500/10 text-rose-500 border border-rose-500/20">
          {errorMsg}
        </div>
      )}

      {dictionaries.length === 0 ? (
        <div
          className="rounded-2xl border border-dashed p-10 text-center space-y-3"
          style={{ borderColor: "var(--border-strong)" }}
        >
          <div
            className="w-11 h-11 mx-auto rounded-xl flex items-center justify-center"
            style={{ background: "var(--accent-soft)", color: "var(--accent)" }}
          >
            <BookOpen className="w-5 h-5" />
          </div>
          <div className="text-sm font-semibold">还没有导入本地词典</div>
          <p className="text-xs max-w-md mx-auto leading-relaxed" style={{ color: "var(--text-muted)" }}>
            点击右上角「导入 .mdx 词典」，或者直接把你的牛津/柯林斯/朗文 <code className="font-mono">.mdx/.mdd</code> 放进软件同级的 <code className="font-mono">dicts/</code> 目录即可。
          </p>
        </div>
      ) : (
        <div className="space-y-2">
          {dictionaries.map((d, idx) => (
            <div
              key={d.id}
              className="rounded-xl border px-3.5 py-3 flex items-center justify-between gap-3"
              style={{
                background: "var(--bg-card)",
                borderColor: "var(--border-subtle)",
                opacity: d.enabled ? 1 : 0.65,
              }}
            >
              <div className="min-w-0 space-y-1">
                <div className="flex items-center gap-2">
                  <span className="text-xs font-semibold truncate">{d.name}</span>
                  {d.mdd_count > 0 && (
                    <span
                      className="text-[11px] px-1.5 py-0.5 rounded font-mono shrink-0"
                      style={{ background: "var(--accent-soft)", color: "var(--accent-text)" }}
                    >
                      +{d.mdd_count} MDD
                    </span>
                  )}
                  {d.is_relative && (
                    <span
                      className="text-[11px] px-1.5 py-0.5 rounded shrink-0"
                      style={{ background: "var(--bg-tag)", color: "var(--text-muted)" }}
                    >
                      便携相对路径
                    </span>
                  )}
                  {!d.file_exists && (
                    <span className="inline-flex items-center gap-1 text-[11px] px-1.5 py-0.5 rounded bg-amber-500/15 text-amber-600 dark:text-amber-400 shrink-0">
                      <AlertTriangle className="w-3 h-3" />
                      原文件未找到
                    </span>
                  )}
                </div>
                <div className="text-[11px] font-mono truncate" style={{ color: "var(--text-muted)" }}>
                  {d.entry_count.toLocaleString()} 词条 · {formatBytes(d.file_size)} · {d.mdx_path}
                </div>
              </div>

              <div className="flex items-center gap-1 shrink-0">
                <button
                  onClick={() => handleMove(idx, -1)}
                  disabled={idx === 0}
                  title="上移优先级"
                  className="p-1.5 rounded-lg cursor-pointer disabled:opacity-30 hover:opacity-80"
                  style={{ color: "var(--text-muted)" }}
                >
                  <ArrowUp className="w-3.5 h-3.5" />
                </button>
                <button
                  onClick={() => handleMove(idx, 1)}
                  disabled={idx === dictionaries.length - 1}
                  title="下移优先级"
                  className="p-1.5 rounded-lg cursor-pointer disabled:opacity-30 hover:opacity-80"
                  style={{ color: "var(--text-muted)" }}
                >
                  <ArrowDown className="w-3.5 h-3.5" />
                </button>
                <button
                  onClick={() => handleToggle(d)}
                  className="px-2.5 py-1 rounded-full text-xs font-medium cursor-pointer ml-1"
                  style={{
                    background: d.enabled ? "var(--accent-soft)" : "var(--bg-tag)",
                    color: d.enabled ? "var(--accent-text)" : "var(--text-muted)",
                  }}
                >
                  {d.enabled ? "已启用" : "已停用"}
                </button>
                <button
                  onClick={() => handleDelete(d)}
                  title="从索引中移除（不删除原文件）"
                  className="p-1.5 rounded-lg cursor-pointer text-rose-500/80 hover:text-rose-500 ml-0.5"
                >
                  <Trash2 className="w-3.5 h-3.5" />
                </button>
              </div>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}
