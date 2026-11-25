"use client";

import { createContext, useContext, useEffect, useState, type ReactNode } from "react";

import { applyAccent, extractAccentColor } from "@/lib/accent-color";

const DEFAULT_RAMP = ["#4c0519", "#9f1239", "#fb7185", "#ffe4e6"];

const AccentContext = createContext<{
  accent: string | null;
  setAccent: (c: string | null) => void;
}>({ accent: null, setAccent: () => {} });

export function AccentProvider({ children }: { children: ReactNode }) {
  const [accent, setAccent] = useState<string | null>(null);
  useEffect(() => {
    applyAccent(accent);
  }, [accent]);
  return <AccentContext.Provider value={{ accent, setAccent }}>{children}</AccentContext.Provider>;
}

/** Sample a cover and publish it as the app accent; clears on unmount. */
export function useAlbumAccent(coverUrl: string | null) {
  const { setAccent } = useContext(AccentContext);
  useEffect(() => {
    let live = true;
    if (!coverUrl) {
      setAccent(null);
      return;
    }
    extractAccentColor(coverUrl).then((c) => {
      if (live) setAccent(c);
    });
    return () => {
      live = false;
      setAccent(null);
    };
  }, [coverUrl, setAccent]);
}

type RGB = [number, number, number];

function parseRgb(s: string): RGB | null {
  const m = /rgb\(\s*(\d+),\s*(\d+),\s*(\d+)\s*\)/.exec(s);
  if (!m) return null;
  return [Number(m[1]), Number(m[2]), Number(m[3])];
}

const css = (c: RGB) => `rgb(${c[0]}, ${c[1]}, ${c[2]})`;
const mix = (a: RGB, b: RGB, t: number): RGB =>
  a.map((v, i) => Math.round(v + (b[i] - v) * t)) as RGB;

/** ASCII light ramp derived from the live accent, else the default wash. */
export function useAsciiRamp(): string[] {
  const { accent } = useContext(AccentContext);
  if (!accent) return DEFAULT_RAMP;
  const base = parseRgb(accent);
  if (!base) return DEFAULT_RAMP;
  const black: RGB = [5, 5, 8];
  const white: RGB = [255, 255, 255];
  return [
    css(mix(base, black, 0.85)),
    css(mix(base, black, 0.35)),
    css(base),
    css(mix(base, white, 0.55)),
  ];
}
