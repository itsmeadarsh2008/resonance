"use client";

import GradientASCII from "@/components/GradientASCII";
import { useAsciiRamp } from "@/components/accent";

/**
 * Ambient page background: a slow glow rising from the bottom, pinned
 * behind the app content. It follows the live album accent when one is
 * set, otherwise the default rose wash. Dark areas stay transparent so
 * the page keeps its near-black base; pointer events pass through.
 */
export function SiteBackground() {
  const colors = useAsciiRamp();
  return (
    <div aria-hidden="true" className="pointer-events-none fixed inset-0 z-0">
      <GradientASCII
        colors={colors}
        shape="rise"
        cellSize={18}
        density={0.45}
        glyphOpacity={0.55}
        gradientOpacity={0.6}
        glow={0.15}
        speed={0.6}
        flow={0.4}
        softness={0.65}
        scale={1.1}
        grain={0.06}
        mouseInteraction={false}
        clickEffect="none"
      />
    </div>
  );
}
