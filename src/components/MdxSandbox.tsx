import { useEffect, useMemo, useRef, useState } from "react";

interface MdxSandboxProps {
  html: string;
  dictId: number;
  isDark: boolean;
  onJumpWord: (word: string) => void;
}

/**
 * Isolated iframe renderer for MDX dictionary HTML.
 * - Prevents third-party MDX CSS from leaking into LexBuddy's UI or other dictionaries.
 * - Auto-sizes smoothly via ResizeObserver + postMessage.
 * - Intercepts `data-lex-sound` (audio playback from `.mdd`) and `data-lex-entry` (jump to word).
 */
export function MdxSandbox({ html, dictId, isDark, onJumpWord }: MdxSandboxProps) {
  const [height, setHeight] = useState<number>(120);
  const frameId = useMemo(
    () => `mdx-${dictId}-${Math.random().toString(36).slice(2, 8)}`,
    [dictId, html],
  );
  const audioRef = useRef<HTMLAudioElement | null>(null);

  useEffect(() => {
    const handler = (event: MessageEvent) => {
      const data = event.data;
      if (!data || data.frameId !== frameId) return;
      if (data.type === "resize" && typeof data.height === "number") {
        setHeight(Math.max(48, Math.ceil(data.height) + 8));
      } else if (data.type === "entry" && typeof data.word === "string") {
        onJumpWord(data.word);
      } else if (data.type === "sound" && typeof data.url === "string") {
        try {
          if (audioRef.current) {
            audioRef.current.pause();
          }
          const audio = new Audio(data.url);
          audioRef.current = audio;
          audio.play().catch(() => {});
        } catch {
          // Ignore unsupported legacy codecs such as .spx
        }
      }
    };
    window.addEventListener("message", handler);
    return () => window.removeEventListener("message", handler);
  }, [frameId, onJumpWord]);

  const srcDoc = useMemo(() => {
    const darkCss = isDark
      ? `
        html, body { background: transparent !important; color: #e2e8f0 !important; }
        a { color: #93c5fd; }
        img { max-width: 100%; height: auto; }
        /* Gentle darkening for legacy inline light backgrounds */
        [style*="background:#fff"], [style*="background: #fff"],
        [style*="background-color:#fff"], [style*="background-color: #fff"],
        [style*="background-color: white"], [style*="background: white"] {
          background-color: rgba(255,255,255,0.05) !important;
          color: #e2e8f0 !important;
        }
      `
      : `
        html, body { background: transparent !important; color: #0f172a !important; }
        a { color: #1d4ed8; }
        img { max-width: 100%; height: auto; }
      `;

    return `<!doctype html>
<html>
<head>
<meta charset="utf-8" />
<style>
  * { box-sizing: border-box; }
  html, body {
    margin: 0;
    padding: 2px 0;
    font-family: "Segoe UI Variable", "Segoe UI", -apple-system, BlinkMacSystemFont, "PingFang SC", "Microsoft YaHei", sans-serif;
    font-size: 13.5px;
    line-height: 1.65;
    overflow: hidden;
    word-break: break-word;
  }
  a[data-lex-sound] {
    display: inline-flex;
    align-items: center;
    padding: 1px 6px;
    border-radius: 6px;
    text-decoration: none;
    background: ${isDark ? "rgba(59,130,246,0.18)" : "rgba(37,99,235,0.10)"};
    color: ${isDark ? "#93c5fd" : "#1d4ed8"};
    font-size: 12px;
    margin: 0 2px;
  }
  a[data-lex-entry] {
    text-decoration: underline;
    text-decoration-style: dotted;
    cursor: pointer;
  }
  ${darkCss}
</style>
</head>
<body>
<div id="lex-root">${html}</div>
<script>
(function() {
  var fid = ${JSON.stringify(frameId)};
  function reportHeight() {
    var root = document.getElementById('lex-root');
    var h = root ? root.scrollHeight : document.body.scrollHeight;
    parent.postMessage({ frameId: fid, type: 'resize', height: h }, '*');
  }
  if (typeof ResizeObserver !== 'undefined') {
    var ro = new ResizeObserver(reportHeight);
    ro.observe(document.body);
  }
  window.addEventListener('load', reportHeight);
  setTimeout(reportHeight, 60);
  setTimeout(reportHeight, 260);

  document.addEventListener('click', function(e) {
    var el = e.target;
    while (el && el !== document.body) {
      if (el.getAttribute) {
        var sound = el.getAttribute('data-lex-sound');
        if (sound) {
          e.preventDefault();
          parent.postMessage({ frameId: fid, type: 'sound', url: sound }, '*');
          return;
        }
        var entry = el.getAttribute('data-lex-entry');
        if (entry) {
          e.preventDefault();
          parent.postMessage({ frameId: fid, type: 'entry', word: entry }, '*');
          return;
        }
      }
      el = el.parentElement;
    }
  });
})();
</script>
</body>
</html>`;
  }, [html, isDark, frameId]);

  return (
    <iframe
      title={`mdx-dict-${dictId}`}
      srcDoc={srcDoc}
      sandbox="allow-scripts allow-same-origin"
      className="w-full border-0 block bg-transparent"
      style={{ height: `${height}px` }}
    />
  );
}
