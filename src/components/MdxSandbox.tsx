import { useEffect, useMemo, useRef, useState } from "react";

interface MdxSandboxProps {
  html: string;
  dictId: number;
  isDark: boolean;
  fontSize?: string;
  colorTheme?: string;
  onJumpWord: (word: string) => void;
}

const FONT_PX_MAP: Record<string, number> = {
  small: 12.5,
  normal: 14,
  large: 16,
  xlarge: 18.5,
};

const ACCENT_MAP: Record<string, { light: string; dark: string; softLight: string; softDark: string }> = {
  cobalt: { light: "#1d4ed8", dark: "#93c5fd", softLight: "rgba(37,99,235,0.10)", softDark: "rgba(59,130,246,0.18)" },
  emerald: { light: "#047857", dark: "#6ee7b7", softLight: "rgba(5,150,105,0.12)", softDark: "rgba(16,185,129,0.18)" },
  violet: { light: "#6d28d9", dark: "#c4b5fd", softLight: "rgba(124,58,237,0.11)", softDark: "rgba(139,92,246,0.18)" },
  amber: { light: "#b45309", dark: "#fcd34d", softLight: "rgba(217,119,6,0.13)", softDark: "rgba(245,158,11,0.18)" },
  rose: { light: "#be123c", dark: "#fda4af", softLight: "rgba(225,29,72,0.11)", softDark: "rgba(244,63,94,0.18)" },
  slate: { light: "#1e293b", dark: "#e2e8f0", softLight: "rgba(51,65,85,0.12)", softDark: "rgba(148,163,184,0.18)" },
};

const SANDBOX_BRIDGE_SCRIPT = `(function() {
  var fid = document.documentElement.getAttribute("data-fid") || "";
  var lastH = 0;
  function measure(force) {
    var root = document.getElementById("lex-root");
    var bodyRect = document.body ? document.body.getBoundingClientRect().height : 0;
    var rootScroll = root ? root.scrollHeight : 0;
    var h = Math.ceil(Math.max(bodyRect, rootScroll));
    if (h > 0 && (force || h !== lastH)) {
      lastH = h;
      parent.postMessage({ frameId: fid, type: "resize", height: h }, "*");
    }
  }
  if (typeof ResizeObserver !== "undefined") {
    var ro = new ResizeObserver(function() { measure(false); });
    if (document.documentElement) ro.observe(document.documentElement);
    if (document.body) ro.observe(document.body);
    var rootEl = document.getElementById("lex-root");
    if (rootEl) ro.observe(rootEl);
  }
  if (typeof MutationObserver !== "undefined" && document.body) {
    var mo = new MutationObserver(function() { measure(false); });
    mo.observe(document.body, { childList: true, subtree: true, attributes: true });
  }
  document.addEventListener("load", function() { measure(true); }, true);
  window.addEventListener("load", function() { measure(true); });
  if (document.fonts && document.fonts.ready) {
    document.fonts.ready.then(function() { measure(true); });
  }
  measure(true);
  setTimeout(function() { measure(true); }, 60);
  setTimeout(function() { measure(false); }, 260);
  setTimeout(function() { measure(false); }, 800);

  document.addEventListener("click", function(e) {
    var el = e.target;
    while (el && el !== document.body) {
      if (el.getAttribute) {
        var sound = el.getAttribute("data-lex-sound");
        if (sound) {
          e.preventDefault();
          parent.postMessage({ frameId: fid, type: "sound", url: sound }, "*");
          return;
        }
        var entry = el.getAttribute("data-lex-entry");
        if (entry) {
          e.preventDefault();
          parent.postMessage({ frameId: fid, type: "entry", word: entry }, "*");
          return;
        }
      }
      el = el.parentElement;
    }
    setTimeout(function() { measure(false); }, 30);
  });
})();`;

const SANDBOX_BRIDGE_SHA256 = "sha256-pYu1suICe8ZUBecNkdfROtSsYyiU8dtAurjkNhkdEjg=";

/**
 * Isolated iframe renderer for MDX dictionary HTML.
 * - Prevents third-party MDX CSS from leaking into LexBuddy's UI or other dictionaries.
 * - Auto-sizes smoothly to the full rendered content height via ResizeObserver + MutationObserver + postMessage.
 * - Syncs font size and color palette cleanly with LexBuddy appearance settings.
 * - Intercepts `data-lex-sound` (audio playback from `.mdd`) and `data-lex-entry` (jump to word).
 */
export function MdxSandbox({
  html,
  dictId,
  isDark,
  fontSize = "normal",
  colorTheme = "cobalt",
  onJumpWord,
}: MdxSandboxProps) {
  const [height, setHeight] = useState<number>(96);
  const frameId = useMemo(
    () => `mdx-${dictId}-${Math.random().toString(36).slice(2, 8)}`,
    [dictId, html, fontSize, colorTheme, isDark],
  );
  const iframeRef = useRef<HTMLIFrameElement | null>(null);
  const audioRef = useRef<HTMLAudioElement | null>(null);

  useEffect(() => {
    setHeight(96);
  }, [frameId]);

  useEffect(() => {
    const handler = (event: MessageEvent) => {
      // Strictly accept messages only from this exact sandboxed iframe instance
      if (!iframeRef.current || event.source !== iframeRef.current.contentWindow) return;
      const data = event.data;
      if (!data || data.frameId !== frameId) return;
      if (data.type === "resize" && typeof data.height === "number") {
        setHeight(Math.max(48, Math.ceil(data.height) + 8));
      } else if (data.type === "entry" && typeof data.word === "string") {
        onJumpWord(data.word);
      } else if (data.type === "sound" && typeof data.url === "string") {
        // Only allow audio served from LexBuddy's local mdd protocol
        const lower = data.url.toLowerCase();
        if (
          !lower.startsWith("http://mdd.localhost/") &&
          !lower.startsWith("mdd://localhost/")
        ) {
          return;
        }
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

  useEffect(() => {
    return () => {
      if (audioRef.current) {
        audioRef.current.pause();
        audioRef.current = null;
      }
    };
  }, []);

  const srcDoc = useMemo(() => {
    const basePx = FONT_PX_MAP[fontSize] ?? 14;
    const palette = ACCENT_MAP[colorTheme] ?? ACCENT_MAP.cobalt;
    const linkColor = isDark ? palette.dark : palette.light;
    const soundBg = isDark ? palette.softDark : palette.softLight;
    const textColor = isDark
      ? "#e2e8f0"
      : colorTheme === "amber"
        ? "#292118"
        : "#0f172a";
    const sepColor = isDark ? "rgba(255,255,255,0.12)" : "rgba(15,23,42,0.12)";

    const darkCss = isDark
      ? `
        html, body { background: transparent !important; color: ${textColor} !important; }
        a { color: ${linkColor}; }
        img { max-width: 100%; height: auto; }
        [style*="background:#fff"], [style*="background: #fff"],
        [style*="background-color:#fff"], [style*="background-color: #fff"],
        [style*="background-color: white"], [style*="background: white"] {
          background-color: rgba(255,255,255,0.05) !important;
          color: ${textColor} !important;
        }
      `
      : `
        html, body { background: transparent !important; color: ${textColor} !important; }
        a { color: ${linkColor}; }
        img { max-width: 100%; height: auto; }
      `;

    return `<!doctype html>
<html data-fid="${frameId}">
<head>
<meta charset="utf-8" />
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src http://mdd.localhost mdd: data:; style-src 'unsafe-inline' http://mdd.localhost mdd:; font-src http://mdd.localhost mdd: data:; media-src http://mdd.localhost mdd: data:; script-src '${SANDBOX_BRIDGE_SHA256}' http://mdd.localhost mdd:;" />
<style>
  * { box-sizing: border-box; }
  html, body {
    margin: 0;
    padding: 2px 0;
    font-family: "Segoe UI Variable", "Segoe UI", -apple-system, BlinkMacSystemFont, "PingFang SC", "Microsoft YaHei", sans-serif;
    font-size: ${basePx}px;
    line-height: 1.65;
    word-break: break-word;
  }
  hr.lex-entry-sep {
    border: 0;
    border-top: 1px dashed ${sepColor};
    margin: 12px 0;
  }
  a[data-lex-sound] {
    display: inline-flex;
    align-items: center;
    padding: 1px 6px;
    border-radius: 6px;
    text-decoration: none;
    background: ${soundBg};
    color: ${linkColor};
    font-size: ${Math.max(11, basePx - 1.5)}px;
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
<style>
  html, body {
    height: auto !important;
    min-height: 0 !important;
    max-height: none !important;
    overflow-x: hidden !important;
    overflow-y: visible !important;
    display: flow-root !important;
  }
  #lex-root {
    height: auto !important;
    max-height: none !important;
    overflow-x: auto !important;
    overflow-y: visible !important;
    display: flow-root !important;
  }
</style>
<script>${SANDBOX_BRIDGE_SCRIPT}</script>
</body>
</html>`;
  }, [html, isDark, fontSize, colorTheme, frameId]);

  return (
    <iframe
      ref={iframeRef}
      title={`mdx-dict-${dictId}`}
      srcDoc={srcDoc}
      sandbox="allow-scripts"
      className="w-full border-0 block bg-transparent"
      style={{ height: `${height}px` }}
    />
  );
}
