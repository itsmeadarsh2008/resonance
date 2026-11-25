"use client";

import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useState,
  type ReactNode,
} from "react";

export type Align = "left" | "center" | "right";

export interface AppearanceSettings {
  align: Align;
  /** Custom typeface name (Google Fonts via coollabs proxy); "" = theme default. */
  font: string;
  /** Custom backdrop: https URL or data:image URL; null = none. */
  backgroundUrl: string | null;
  /** Readability dim over the backdrop, 0–90. */
  backgroundDim: number;
}

const DEFAULTS: AppearanceSettings = {
  align: "center",
  font: "",
  backgroundUrl: null,
  backgroundDim: 60,
};

const KEY = "resonance.appearance.v1";
const FONT_LINK_ID = "resonance-custom-font";
const FONT_CSS_HOST = "https://fonts.coollabs.io";
const MAX_UPLOAD_BYTES = 2.5 * 1024 * 1024;

function sanitizeFont(name: string): string | null {
  const t = name.trim().replace(/\s+/g, " ");
  if (t.length === 0 || t.length > 60) return null;
  if (!/^[A-Za-z0-9][A-Za-z0-9 +'\-.]*$/.test(t)) return null;
  return t;
}

function sanitizeUrl(url: string): string | null {
  const t = url.trim();
  if (t.length === 0 || t.length > 2048) return null;
  if (/^https?:\/\/[^\s"'<>]+$/i.test(t)) return t;
  if (/^data:image\/(png|jpe?g|gif|webp);base64,[A-Za-z0-9+/=]+$/.test(t)) return t;
  return null;
}

function fontHref(name: string) {
  const family = name.replace(/ /g, "+");
  return `${FONT_CSS_HOST}/css2?family=${family}:wght@400;500;600;700&display=swap`;
}

function load(data: Partial<AppearanceSettings>): AppearanceSettings {
  return {
    align: data.align === "left" || data.align === "right" ? data.align : "center",
    font: typeof data.font === "string" ? data.font : "",
    backgroundUrl: typeof data.backgroundUrl === "string" ? data.backgroundUrl : null,
    backgroundDim:
      typeof data.backgroundDim === "number"
        ? Math.min(90, Math.max(0, Math.round(data.backgroundDim)))
        : DEFAULTS.backgroundDim,
  };
}

interface AppearanceCtx {
  settings: AppearanceSettings;
  setAlign: (a: Align) => void;
  /** Returns an error message, or null on success. */
  setFont: (name: string) => string | null;
  clearFont: () => void;
  setBackgroundUrl: (url: string) => string | null;
  clearBackground: () => void;
  setBackgroundDim: (dim: number) => void;
}

const Ctx = createContext<AppearanceCtx | null>(null);

function applyFont(font: string) {
  const root = document.documentElement;
  const link = document.getElementById(FONT_LINK_ID) as HTMLLinkElement | null;
  if (!font) {
    link?.remove();
    root.style.removeProperty("--font-sans");
    root.style.removeProperty("--font-heading");
    return;
  }
  const href = fontHref(font);
  if (link) {
    if (link.href !== href) link.href = href;
  } else {
    const el = document.createElement("link");
    el.id = FONT_LINK_ID;
    el.rel = "stylesheet";
    el.href = href;
    document.head.appendChild(el);
  }
  const stack = `"${font}", ui-sans-serif, system-ui, sans-serif`;
  root.style.setProperty("--font-sans", stack);
  root.style.setProperty("--font-heading", stack);
}

export function AppearanceProvider({ children }: { children: ReactNode }) {
  const [settings, setSettings] = useState<AppearanceSettings>(DEFAULTS);

  useEffect(() => {
    try {
      const raw = localStorage.getItem(KEY);
      if (raw) setSettings(load(JSON.parse(raw)));
    } catch {
      /* theme defaults */
    }
  }, []);

  useEffect(() => {
    try {
      localStorage.setItem(KEY, JSON.stringify(settings));
    } catch {
      /* private mode / quota: session-only */
    }
    document.documentElement.dataset.align = settings.align;
    applyFont(settings.font);
  }, [settings]);

  const setAlign = useCallback((align: Align) => {
    setSettings((s) => ({ ...s, align }));
  }, []);

  const setFont = useCallback((name: string) => {
    const clean = sanitizeFont(name);
    if (clean === null) {
      return "Use letters, numbers and spaces only (max 60 characters) — e.g. Inter, Fraunces, JetBrains Mono.";
    }
    setSettings((s) => ({ ...s, font: clean }));
    return null;
  }, []);

  const clearFont = useCallback(() => {
    setSettings((s) => ({ ...s, font: "" }));
  }, []);

  const setBackgroundUrl = useCallback((url: string) => {
    const clean = sanitizeUrl(url);
    if (clean === null) {
      return "Enter an https:// image URL (or upload a file below).";
    }
    setSettings((s) => ({ ...s, backgroundUrl: clean }));
    return null;
  }, []);

  const clearBackground = useCallback(() => {
    setSettings((s) => ({ ...s, backgroundUrl: null }));
  }, []);

  const setBackgroundDim = useCallback((dim: number) => {
    setSettings((s) => ({ ...s, backgroundDim: Math.min(90, Math.max(0, Math.round(dim))) }));
  }, []);

  const value = useMemo(
    () => ({
      settings,
      setAlign,
      setFont,
      clearFont,
      setBackgroundUrl,
      clearBackground,
      setBackgroundDim,
    }),
    [settings, setAlign, setFont, clearFont, setBackgroundUrl, clearBackground, setBackgroundDim],
  );
  return <Ctx.Provider value={value}>{children}</Ctx.Provider>;
}

export function useAppearance(): AppearanceCtx {
  const ctx = useContext(Ctx);
  if (!ctx) throw new Error("useAppearance outside AppearanceProvider");
  return ctx;
}

export { MAX_UPLOAD_BYTES };
