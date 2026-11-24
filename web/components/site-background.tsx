"use client";

import GradientASCII from "@/components/GradientASCII";

/**
 * Ambient page background: a slow rose glow rising from the bottom,
 * pinned behind the app content. Dark areas stay transparent so the page
 * keeps its near-black base; pointer events pass straight through to the UI.
 */
export function SiteBackground() {
  return (
    <div aria-hidden="true" className="pointer-events-none fixed inset-0 z-0">
      <GradientASCII
        colors={["#4c0519", "#9f1239", "#fb7185", "#ffe4e6"]}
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
