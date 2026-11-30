"use client";

import { useEffect, useRef } from "react";

interface VisualiserProps {
  /** Animate the bars. When false, a flat resting row is drawn once. */
  active: boolean;
  bars?: number;
  className?: string;
}

/**
 * Decorative equalizer bars for the Now Playing card. Resonance displays
 * remote scrobbles — there is no local audio to analyse — so the motion is
 * ambient: smooth layered sine drift while something is playing, a flat
 * resting row otherwise. Pure canvas, no dependencies.
 */
export function Visualiser({ active, bars = 16, className }: VisualiserProps) {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const ctx = canvas.getContext("2d");
    if (!ctx) return;

    let raf = 0;
    let widths = { w: 0, h: 0 };
    const dpr = Math.min(2, window.devicePixelRatio || 1);

    const resize = () => {
      const rect = canvas.getBoundingClientRect();
      widths = { w: Math.max(1, rect.width), h: Math.max(1, rect.height) };
      canvas.width = Math.round(widths.w * dpr);
      canvas.height = Math.round(widths.h * dpr);
    };
    resize();
    const observer = new ResizeObserver(resize);
    observer.observe(canvas);

    const color = getComputedStyle(canvas).color || "#fb7185";
    const reduced = window.matchMedia("(prefers-reduced-motion: reduce)").matches;

    const phases = Array.from({ length: bars }, (_, i) => ({
      speed: 1.6 + (i % 5) * 0.55,
      phase: (i * 2.39) % (Math.PI * 2),
      phase2: (i * 4.13) % (Math.PI * 2),
      level: 0.2,
    }));

    const drawBar = (x: number, barW: number, h: number, alpha: number) => {
      const bh = Math.max(2, h);
      const y = widths.h - bh;
      ctx.globalAlpha = alpha;
      if (typeof ctx.roundRect === "function") {
        ctx.beginPath();
        ctx.roundRect(x, y, barW, bh, Math.min(barW / 2, 2));
        ctx.fill();
      } else {
        ctx.fillRect(x, y, barW, bh);
      }
      ctx.globalAlpha = 1;
    };

    const layout = () => {
      const gap = Math.max(1, Math.min(3, widths.w / bars / 3));
      const barW = Math.max(1.5, (widths.w - gap * (bars - 1)) / bars);
      return { gap, barW };
    };

    // Resting state: a flat, quiet row. Drawn once — no loop.
    const drawIdle = () => {
      resize();
      const { gap, barW } = layout();
      ctx.clearRect(0, 0, canvas.width, canvas.height);
      ctx.save();
      ctx.scale(dpr, dpr);
      ctx.fillStyle = color;
      for (let i = 0; i < bars; i++) {
        drawBar(i * (barW + gap), barW, widths.h * 0.16, 0.45);
      }
      ctx.restore();
    };

    if (!active || reduced) {
      drawIdle();
      return () => observer.disconnect();
    }

    let last = performance.now();
    let t = Math.random() * 100;

    const frame = (now: number) => {
      const dt = Math.min(0.05, (now - last) / 1000);
      last = now;
      t += dt;
      const { gap, barW } = layout();
      ctx.clearRect(0, 0, canvas.width, canvas.height);
      ctx.save();
      ctx.scale(dpr, dpr);
      ctx.fillStyle = color;
      for (let i = 0; i < bars; i++) {
        const p = phases[i];
        const target =
          0.18 +
          0.82 *
            (0.5 + 0.5 * Math.sin(t * p.speed + p.phase)) *
            (0.55 + 0.45 * Math.sin(t * p.speed * 0.37 + p.phase2));
        // Fast attack, slow release — reads like music, not noise.
        const rate = target > p.level ? 10 : 4;
        p.level += (target - p.level) * Math.min(1, rate * dt);
        drawBar(i * (barW + gap), barW, widths.h * p.level, 0.55 + 0.45 * p.level);
      }
      ctx.restore();
      raf = requestAnimationFrame(frame);
    };
    raf = requestAnimationFrame(frame);

    return () => {
      cancelAnimationFrame(raf);
      observer.disconnect();
    };
  }, [active, bars]);

  return (
    <canvas
      ref={canvasRef}
      aria-hidden="true"
      className={className ?? "h-5 w-16"}
    />
  );
}
