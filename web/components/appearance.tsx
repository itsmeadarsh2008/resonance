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

import { clearBackdropVideo, getBackdropVideo, putBackdropVideo } from "@/lib/idb-backdrop";

export type Align = "left" | "center" | "right";

export type BackdropKind = "image" | "video";

export interface AppearanceSettings {
  align: Align;
  /** Custom typeface name (Google Fonts via coollabs proxy); "" = theme default. */
  font: string;
  /** Custom backdrop: https URL or data: URL; null = none. */
  backgroundUrl: string | null;
  /** What the backdrop is; uploads and pasted URLs are classified on save. */
  backgroundKind: BackdropKind;
  /** IndexedDB lookup id for an uploaded video file; null when unused. */
  backgroundVideoId: string | null;
  /** Readability dim over the backdrop, 0–90. */
  backgroundDim: number;
}

const DEFAULTS: AppearanceSettings = {
  align: "center",
  font: "",
  backgroundUrl: null,
  backgroundKind: "image",
  backgroundVideoId: null,
  backgroundDim: 60,
};

const KEY = "resonance.appearance.v1";
const FONT_LINK_ID = "resonance-custom-font";
const FONT_CSS_HOST = "https://fonts.coollabs.io";
const VIDEO_IDB_ID = "video";
/** Input guard only: big photos are downscaled before storage (see below). */
const MAX_IMAGE_INPUT_BYTES = 25 * 1024 * 1024;
const MAX_VIDEO_BYTES = 100 * 1024 * 1024;
/** Photos are downscaled to fit this box (longest edge, aspect kept). */
const MAX_PHOTO_EDGE = 1920;

function sanitizeFont(name: string): string | null {
  const t = name.trim().replace(/\s+/g, " ");
  if (t.length === 0 || t.length > 60) return null;
  if (!/^[A-Za-z0-9][A-Za-z0-9 +'\-.]*$/.test(t)) return null;
  return t;
}

function sanitizeUrl(url: string): string | null {
  const t = url.trim();
  if (t.length === 0 || t.length > 4096) return null;
  if (/^https?:\/\/[^\s"'<>]+$/i.test(t)) return t;
  if (/^data:(image|video)\/(png|jpe?g|gif|webp|mp4|webm|ogg);base64,[A-Za-z0-9+/=]+$/.test(t))
    return t;
  return null;
}

/** Classify a saved backdrop URL so the renderer picks <img> vs <video>. */
function classifyUrl(url: string): BackdropKind {
  const t = url.trim();
  if (/^data:video\//i.test(t)) return "video";
  const noQuery = t.split(/[?#]/)[0];
  if (/\.(mp4|webm|ogv|ogg|mov|m4v)$/i.test(noQuery)) return "video";
  return "image";
}

/** Downscale a photo so it fits browser storage; keeps small files as-is
 * (preserves GIF animation and PNG transparency). Returns a data URL. */
async function fileToBackdropDataUrl(file: File): Promise<string> {
  if (file.size <= 1024 * 1024) {
    const buf = await file.arrayBuffer();
    let binary = "";
    const bytes = new Uint8Array(buf);
    for (let i = 0; i < bytes.length; i++) binary += String.fromCharCode(bytes[i]);
    return `data:${file.type || "image/png"};base64,${btoa(binary)}`;
  }
  const bmp = await createImageBitmap(file);
  try {
    const longest = Math.max(bmp.width, bmp.height);
    const scale = Math.min(1, MAX_PHOTO_EDGE / longest);
    const canvas = document.createElement("canvas");
    canvas.width = Math.max(1, Math.round(bmp.width * scale));
    canvas.height = Math.max(1, Math.round(bmp.height * scale));
    const ctx = canvas.getContext("2d");
    if (!ctx) throw new Error("canvas 2d unavailable");
    ctx.drawImage(bmp, 0, 0, canvas.width, canvas.height);
    return canvas.toDataURL("image/jpeg", 0.85);
  } finally {
    bmp.close();
  }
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
    backgroundKind: data.backgroundKind === "video" ? "video" : "image",
    backgroundVideoId:
      typeof data.backgroundVideoId === "string" ? data.backgroundVideoId : null,
    backgroundDim:
      typeof data.backgroundDim === "number"
        ? Math.min(90, Math.max(0, Math.round(data.backgroundDim)))
        : DEFAULTS.backgroundDim,
  };
}

interface AppearanceCtx {
  settings: AppearanceSettings;
  /** Object URL for an IndexedDB-stored video upload; null when unused. */
  backgroundVideoUrl: string | null;
  setAlign: (a: Align) => void;
  /** Returns an error message, or null on success. */
  setFont: (name: string) => string | null;
  clearFont: () => void;
  setBackgroundUrl: (url: string) => string | null;
  clearBackground: () => void;
  setBackgroundDim: (dim: number) => void;
  /** Store a photo (downscaled to fit) or a video (IndexedDB) upload. */
  setBackgroundFile: (file: File) => Promise<string | null>;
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
  const [backgroundVideoUrl, setBackgroundVideoUrl] = useState<string | null>(null);

  useEffect(() => {
    try {
      const raw = localStorage.getItem(KEY);
      if (raw) setSettings(load(JSON.parse(raw)));
    } catch {
      /* theme defaults */
    }
  }, []);

  // Rehydrate an uploaded video blob into a session object URL.
  useEffect(() => {
    if (!settings.backgroundVideoId) {
      setBackgroundVideoUrl((prev) => {
        if (prev) URL.revokeObjectURL(prev);
        return null;
      });
      return;
    }
    let live = true;
    getBackdropVideo().then((blob) => {
      if (!live) return;
      if (!blob) {
        // Blob gone (cleared storage): drop the dangling reference.
        setSettings((s) =>
          s.backgroundVideoId ? { ...s, backgroundVideoId: null, backgroundKind: "image" } : s,
        );
        return;
      }
      setBackgroundVideoUrl((prev) => {
        if (prev) URL.revokeObjectURL(prev);
        return URL.createObjectURL(blob);
      });
    });
    return () => {
      live = false;
    };
  }, [settings.backgroundVideoId]);

  // Revoke the session object URL on unmount.
  useEffect(
    () => () => {
      setBackgroundVideoUrl((prev) => {
        if (prev) URL.revokeObjectURL(prev);
        return null;
      });
    },
    [],
  );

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
      return "Enter an https:// image or video URL (or upload a file below).";
    }
    // Switching away from a stored video upload frees its IndexedDB blob.
    void clearBackdropVideo();
    setSettings((s) => ({
      ...s,
      backgroundUrl: clean,
      backgroundKind: classifyUrl(clean),
      backgroundVideoId: null,
    }));
    return null;
  }, []);

  const clearBackground = useCallback(() => {
    void clearBackdropVideo();
    setSettings((s) => ({
      ...s,
      backgroundUrl: null,
      backgroundKind: "image",
      backgroundVideoId: null,
    }));
  }, []);

  const setBackgroundFile = useCallback(async (file: File) => {
    if (file.type.startsWith("video/")) {
      if (file.size > MAX_VIDEO_BYTES) {
        return `Video is too large (max ${MAX_VIDEO_BYTES / 1024 / 1024} MB).`;
      }
      try {
        await putBackdropVideo(file);
      } catch {
        return "Could not store that video in this browser.";
      }
      setSettings((s) => ({
        ...s,
        backgroundUrl: null,
        backgroundKind: "video",
        backgroundVideoId: VIDEO_IDB_ID,
      }));
      return null;
    }
    if (!file.type.startsWith("image/")) {
      return "That file is not an image or video.";
    }
    if (file.size > MAX_IMAGE_INPUT_BYTES) {
      return `Image is too large (max ${MAX_IMAGE_INPUT_BYTES / 1024 / 1024} MB).`;
    }
    let dataUrl: string;
    try {
      dataUrl = await fileToBackdropDataUrl(file);
    } catch {
      return "Could not read that image.";
    }
    void clearBackdropVideo();
    setSettings((s) => ({
      ...s,
      backgroundUrl: dataUrl,
      backgroundKind: "image",
      backgroundVideoId: null,
    }));
    return null;
  }, []);

  const setBackgroundDim = useCallback((dim: number) => {
    setSettings((s) => ({ ...s, backgroundDim: Math.min(90, Math.max(0, Math.round(dim))) }));
  }, []);

  const value = useMemo(
    () => ({
      settings,
      backgroundVideoUrl,
      setAlign,
      setFont,
      clearFont,
      setBackgroundUrl,
      clearBackground,
      setBackgroundDim,
      setBackgroundFile,
    }),
    [
      settings,
      backgroundVideoUrl,
      setAlign,
      setFont,
      clearFont,
      setBackgroundUrl,
      clearBackground,
      setBackgroundDim,
      setBackgroundFile,
    ],
  );
  return <Ctx.Provider value={value}>{children}</Ctx.Provider>;
}

export function useAppearance(): AppearanceCtx {
  const ctx = useContext(Ctx);
  if (!ctx) throw new Error("useAppearance outside AppearanceProvider");
  return ctx;
}
