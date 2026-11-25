"use client";

import GradientASCII from "@/components/GradientASCII";
import { useAsciiRamp } from "@/components/accent";
import { useAppearance } from "@/components/appearance";

/**
 * Ambient page background: a slow glow rising from the bottom, pinned
 * behind the app content. It follows the live album accent when one is
 * set, otherwise the default rose wash. Dark areas stay transparent so
 * the page keeps its near-black base; pointer events pass through.
 */
export function SiteBackground() {
  const colors = useAsciiRamp();
  const {
    settings: { backgroundUrl, backgroundKind, backgroundVideoId, backgroundDim },
    backgroundVideoUrl,
  } = useAppearance();
  // Uploaded videos stream from IndexedDB via a session object URL;
  // video URLs play directly.
  const videoSrc =
    backgroundKind === "video"
      ? (backgroundVideoId ? backgroundVideoUrl : backgroundUrl)
      : null;
  const imageSrc = backgroundKind === "image" ? backgroundUrl : null;
  return (
    <div aria-hidden="true" className="pointer-events-none fixed inset-0 z-0">
      {(videoSrc || imageSrc) && (
        <>
          {videoSrc ? (
            <video
              key={backgroundVideoId ?? videoSrc}
              src={videoSrc}
              autoPlay
              muted
              loop
              playsInline
              preload="auto"
              className="absolute inset-0 h-full w-full object-cover"
            />
          ) : (
            // eslint-disable-next-line @next/next/no-img-element
            <img
              src={imageSrc!}
              alt=""
              className="absolute inset-0 h-full w-full object-cover"
            />
          )}
          <div className="absolute inset-0 bg-black" style={{ opacity: backgroundDim / 100 }} />
        </>
      )}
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
