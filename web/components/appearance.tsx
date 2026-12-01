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

export type FontProvider = "coollabs" | "google";

export type BackdropKind = "image" | "video";

export interface AppearanceSettings {
  align: Align;
  /** Custom typeface name; "" = theme default. */
  font: string;
  /** Where the typeface CSS comes from; coollabs is the privacy-friendly default. */
  fontProvider: FontProvider;
  /** Custom backdrop: https URL or data: URL; null = none. */
  backgroundUrl: string | null;
  /** What the backdrop is; uploads and pasted URLs are classified on save. */
  backgroundKind: BackdropKind;
  /** IndexedDB lookup id for an uploaded video file; null when unused. */
  backgroundVideoId: string | null;
  /** Readability dim over the backdrop, 0–90. */
  backgroundDim: number;
  /** Additional transparency applied to card surfaces, 0–80%. */
  cardTransparency: number;
}

const DEFAULTS: AppearanceSettings = {
  align: "center",
  font: "",
  fontProvider: "coollabs",
  backgroundUrl: null,
  backgroundKind: "image",
  backgroundVideoId: null,
  backgroundDim: 60,
  cardTransparency: 0,
};

const KEY = "resonance.appearance.v1";
const FONT_LINK_ID = "resonance-custom-font";
/**
 * Stylesheet hosts. NOTE: `fonts.coollabs.io/css2` serves the Coollabs
 * website as HTML, not CSS — the working endpoint is `api.fonts.coollabs.io`.
 * Verified 2026-11-25: returns text/css with real @font-face rules.
 */
const FONT_HOSTS: Record<FontProvider, string> = {
  coollabs: "https://api.fonts.coollabs.io",
  google: "https://fonts.googleapis.com",
};
const VIDEO_IDB_ID = "video";
/** Input guard only: big photos are downscaled before storage (see below). */
const MAX_IMAGE_INPUT_BYTES = 25 * 1024 * 1024;
const MAX_VIDEO_BYTES = 200 * 1024 * 1024;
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

function fontHref(name: string, provider: FontProvider) {
  const family = name.replace(/ /g, "+");
  return `${FONT_HOSTS[provider]}/css2?family=${family}:wght@400;500;600;700&display=swap`;
}

function load(data: Partial<AppearanceSettings>): AppearanceSettings {
  return {
    align: data.align === "left" || data.align === "right" ? data.align : "center",
    font: typeof data.font === "string" ? data.font : "",
    fontProvider: data.fontProvider === "google" ? "google" : "coollabs",
    backgroundUrl: typeof data.backgroundUrl === "string" ? data.backgroundUrl : null,
    backgroundKind: data.backgroundKind === "video" ? "video" : "image",
    backgroundVideoId:
      typeof data.backgroundVideoId === "string" ? data.backgroundVideoId : null,
    backgroundDim:
      typeof data.backgroundDim === "number"
        ? Math.min(90, Math.max(0, Math.round(data.backgroundDim)))
        : DEFAULTS.backgroundDim,
    cardTransparency:
      typeof data.cardTransparency === "number"
        ? Math.min(80, Math.max(0, Math.round(data.cardTransparency)))
        : DEFAULTS.cardTransparency,
  };
}

export interface ServerAppearance {
  font: string;
  font_provider: FontProvider;
  background_url: string | null;
  background_kind: BackdropKind;
  background_dim: number;
  card_transparency: number;
  align: Align;
}

interface AppearanceCtx {
  settings: AppearanceSettings;
  /** Object URL for an IndexedDB-stored video upload; null when unused. */
  backgroundVideoUrl: string | null;
  /** Apply server-persisted customization (font + URL backdrop + layout). Never
   * overwrites a local video upload with a server URL. */
  importServerAppearance: (a: Partial<ServerAppearance>) => void;
  setAlign: (a: Align) => void;
  /**
   * Validate (spelling, then a real load through the given provider) and
   * apply a typeface. Resolves null on success, an error message otherwise;
   * nothing is committed on failure.
   */
  applyFontName: (name: string, provider: FontProvider) => Promise<string | null>;
  /** Switch the stylesheet host without changing the typeface. */
  setFontProvider: (p: FontProvider) => void;
  clearFont: () => void;
  setBackgroundUrl: (url: string) => string | null;
  clearBackground: () => void;
  setBackgroundDim: (dim: number) => void;
  setCardTransparency: (transparency: number) => void;
  /**
   * Store a photo (downscaled to fit, returned as a data URL so the caller
   * can persist it) or a video (IndexedDB, browser-local only).
   * Resolves an error message on failure, null error on success.
   */
  setBackgroundFile: (file: File) => Promise<{ dataUrl: string | null; error: string | null }>;
}

const Ctx = createContext<AppearanceCtx | null>(null);

function ensureFontLink(): HTMLLinkElement {
  let link = document.getElementById(FONT_LINK_ID) as HTMLLinkElement | null;
  if (!link) {
    link = document.createElement("link");
    link.id = FONT_LINK_ID;
    link.rel = "stylesheet";
    document.head.appendChild(link);
  }
  return link;
}

function applyFont(font: string, provider: FontProvider) {
  const root = document.documentElement;
  if (!font) {
    document.getElementById(FONT_LINK_ID)?.remove();
    root.style.removeProperty("--font-sans");
    root.style.removeProperty("--font-heading");
    return;
  }
  ensureFontLink().href = fontHref(font, provider);
  const stack = `"${font}", ui-sans-serif, system-ui, sans-serif`;
  root.style.setProperty("--font-sans", stack);
  root.style.setProperty("--font-heading", stack);
}

function waitForStylesheet(link: HTMLLinkElement, timeoutMs = 12000): Promise<void> {
  // link.sheet is non-null once this exact href has parsed (e.g. cache hit).
  try {
    if (link.sheet) return Promise.resolve();
  } catch {
    /* cross-origin sheet: fall through to events */
  }
  return new Promise<void>((resolve, reject) => {
    const done = () => {
      clearTimeout(timer);
      link.onload = null;
      link.onerror = null;
    };
    const timer = setTimeout(() => {
      done();
      reject(new Error("timeout"));
    }, timeoutMs);
    link.onload = () => {
      done();
      resolve();
    };
    link.onerror = () => {
      done();
      reject(new Error("stylesheet failed to load"));
    };
  });
}

/**
 * True when the browser can actually render the family. document.fonts.load
 * alone is not proof (it resolves with nothing to do for unknown families),
 * so the deciding vote is canvas measurement: render a probe string with
 * the candidate stacked over a generic family and compare against the
 * generic alone. Equal widths mean the candidate never materialized.
 */
async function isFontAvailable(family: string): Promise<boolean> {
  try {
    await Promise.race([
      (async () => {
        try {
          await document.fonts.load(`400 40px "${family}"`, "abcdefghijklmnopqrstuvwxyz");
        } catch {
          /* keep going: the canvas comparison is the real test */
        }
        try {
          await document.fonts.load(`700 40px "${family}"`, "abcdefghijklmnopqrstuvwxyz");
        } catch {
          /* keep going */
        }
      })(),
      new Promise((_, reject) => setTimeout(() => reject(new Error("timeout")), 9000)),
    ]);
  } catch {
    return false;
  }
  const probe = "mmmmmmmmmmlliilll";
  const measure = (stack: string) => {
    const ctx = document.createElement("canvas").getContext("2d");
    if (!ctx) return 0;
    ctx.font = `40px ${stack}`;
    return ctx.measureText(probe).width;
  };
  if (Math.abs(measure(`"${family}", monospace`) - measure("monospace")) > 0.5) return true;
  return Math.abs(measure(`"${family}", sans-serif`) - measure("sans-serif")) > 0.5;
}

export function AppearanceProvider({ children }: { children: ReactNode }) {
  const [settings, setSettings] = useState<AppearanceSettings>(DEFAULTS);
  const [backgroundVideoUrl, setBackgroundVideoUrl] = useState<string | null>(null);
  const [storageLoaded, setStorageLoaded] = useState(false);

  useEffect(() => {
    try {
      const raw = localStorage.getItem(KEY);
      if (raw) setSettings(load(JSON.parse(raw)));
    } catch {
      /* theme defaults */
    } finally {
      setStorageLoaded(true);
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
    if (!storageLoaded) return;
    try {
      localStorage.setItem(KEY, JSON.stringify(settings));
    } catch {
      /* private mode / quota: session-only */
    }
    document.documentElement.dataset.align = settings.align;
    document.documentElement.style.setProperty(
      "--card-transparency",
      `${settings.cardTransparency}%`,
    );
    applyFont(settings.font, settings.fontProvider);
  }, [settings, storageLoaded]);

  const setAlign = useCallback((align: Align) => {
    setSettings((s) => ({ ...s, align }));
  }, []);

  const applyFontName = useCallback(
    async (name: string, provider: FontProvider): Promise<string | null> => {
      const clean = sanitizeFont(name);
      if (clean === null) {
        return "Use letters, numbers and spaces only (max 60 characters) — e.g. Inter, Fraunces, JetBrains Mono.";
      }
      const link = ensureFontLink();
      const prevHref = link.href || null;
      link.href = fontHref(clean, provider);
      try {
        // Stylesheet must parse first: fonts.load can't see rules that
        // haven't arrived yet, which would false-negative on slow networks.
        await waitForStylesheet(link);
      } catch {
        if (prevHref) link.href = prevHref;
        else link.remove();
        return `Couldn’t reach the ${provider === "coollabs" ? "Coollabs proxy" : "Google Fonts"} stylesheet — check your connection and try again.`;
      }
      if (!(await isFontAvailable(clean))) {
        if (prevHref) link.href = prevHref;
        else link.remove();
        return `Couldn’t load “${clean}” from ${provider === "coollabs" ? "the Coollabs proxy" : "Google Fonts"} — check the spelling.`;
      }
      setSettings((s) => ({ ...s, font: clean, fontProvider: provider }));
      return null;
    },
    [],
  );

  const setFontProvider = useCallback((p: FontProvider) => {
    setSettings((s) => ({ ...s, fontProvider: p }));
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
        return {
          dataUrl: null,
          error: `Video is too large (max ${MAX_VIDEO_BYTES / 1024 / 1024} MB).`,
        };
      }
      try {
        await putBackdropVideo(file);
      } catch {
        return { dataUrl: null, error: "Could not store that video in this browser." };
      }
      setSettings((s) => ({
        ...s,
        backgroundUrl: null,
        backgroundKind: "video",
        backgroundVideoId: VIDEO_IDB_ID,
      }));
      return { dataUrl: null, error: null };
    }
    if (!file.type.startsWith("image/")) {
      return { dataUrl: null, error: "That file is not an image or video." };
    }
    if (file.size > MAX_IMAGE_INPUT_BYTES) {
      return {
        dataUrl: null,
        error: `Image is too large (max ${MAX_IMAGE_INPUT_BYTES / 1024 / 1024} MB).`,
      };
    }
    let dataUrl: string;
    try {
      dataUrl = await fileToBackdropDataUrl(file);
    } catch {
      return { dataUrl: null, error: "Could not read that image." };
    }
    void clearBackdropVideo();
    setSettings((s) => ({
      ...s,
      backgroundUrl: dataUrl,
      backgroundKind: "image",
      backgroundVideoId: null,
    }));
    return { dataUrl, error: null };
  }, []);

  const setBackgroundDim = useCallback((dim: number) => {
    setSettings((s) => ({ ...s, backgroundDim: Math.min(90, Math.max(0, Math.round(dim))) }));
  }, []);

  const setCardTransparency = useCallback((transparency: number) => {
    setSettings((s) => ({
      ...s,
      cardTransparency: Math.min(80, Math.max(0, Math.round(transparency))),
    }));
  }, []);

  const importServerAppearance = useCallback((a: Partial<ServerAppearance>) => {
    setSettings((s) => {
      // A local video upload always wins over a server URL backdrop.
      const keepLocalVideo = s.backgroundVideoId != null;
      const serverUrl =
        typeof a.background_url === "string" && a.background_url.length > 0
          ? a.background_url
          : null;
      const next: AppearanceSettings = { ...s };
      if (typeof a.font === "string") next.font = a.font;
      if (a.font_provider === "coollabs" || a.font_provider === "google") {
        next.fontProvider = a.font_provider;
      }
      if (!keepLocalVideo && (serverUrl !== null || a.background_url === null)) {
        next.backgroundUrl = serverUrl;
        if (a.background_kind === "image" || a.background_kind === "video") {
          next.backgroundKind = a.background_kind;
        } else if (serverUrl) {
          next.backgroundKind = classifyUrl(serverUrl);
        } else {
          next.backgroundKind = "image";
        }
        next.backgroundVideoId = null;
      }
      if (typeof a.background_dim === "number") {
        next.backgroundDim = Math.min(90, Math.max(0, Math.round(a.background_dim)));
      }
      if (typeof a.card_transparency === "number") {
        next.cardTransparency = Math.min(
          80,
          Math.max(0, Math.round(a.card_transparency)),
        );
      }
      if (a.align === "left" || a.align === "center" || a.align === "right") {
        next.align = a.align;
      }
      return next;
    });
  }, []);

  const value = useMemo(
    () => ({
      settings,
      backgroundVideoUrl,
      importServerAppearance,
      setAlign,
      applyFontName,
      setFontProvider,
      clearFont,
      setBackgroundUrl,
      clearBackground,
      setBackgroundDim,
      setCardTransparency,
      setBackgroundFile,
    }),
    [
      settings,
      backgroundVideoUrl,
      importServerAppearance,
      setAlign,
      applyFontName,
      setFontProvider,
      clearFont,
      setBackgroundUrl,
      clearBackground,
      setBackgroundDim,
      setCardTransparency,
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
