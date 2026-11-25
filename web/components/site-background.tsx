"use client";

import * as React from "react";

import GradientASCII from "@/components/GradientASCII";
import { useAsciiRamp } from "@/components/accent";
import { useAppearance } from "@/components/appearance";

/**
 * Ambient page background: a slow glow rising from the bottom, pinned
 * behind the app content. It follows the live album accent when one is
 * set, otherwise the default rose wash. Dark areas stay transparent so
 * the page keeps its near-black base; pointer events pass through.
 */
/**
 * Seamless looping backdrop: two players take turns. When the leader is
 * ~0.5s from the end, the follower starts from 0 and crossfades in, so
 * the loop point never flashes or stalls the way a plain `loop` does.
 */
function LoopingVideo({ src }: { src: string }) {
  const aRef = React.useRef<HTMLVideoElement>(null);
  const bRef = React.useRef<HTMLVideoElement>(null);
  const leader = React.useRef(0);
  const lastHandoff = React.useRef(0);
  const [visible, setVisible] = React.useState<0 | 1>(0);
  // Seconds before the end to start the crossfade.
  const LEAD = 0.5;

  const onTimeUpdate = React.useCallback(
    (e: React.SyntheticEvent<HTMLVideoElement>) => {
      const el = e.currentTarget;
      const refs = [aRef.current, bRef.current];
      if (refs[leader.current] !== el) return;
      const dur = el.duration;
      if (!Number.isFinite(dur) || dur <= LEAD + 0.1) return;
      if (Date.now() - lastHandoff.current < 1000) return;
      if (dur - el.currentTime > LEAD) return;
      const next = refs[1 - leader.current];
      if (!next) return;
      try {
        next.currentTime = 0;
      } catch {
        return;
      }
      lastHandoff.current = Date.now();
      const nextLeader = (1 - leader.current) as 0 | 1;
      leader.current = nextLeader;
      setVisible(nextLeader);
      next.play().catch(() => {});
    },
    [],
  );

  // Fallback if a handoff was missed: restart the ended leader instead of
  // freezing on the last frame.
  const onEnded = React.useCallback((e: React.SyntheticEvent<HTMLVideoElement>) => {
    const el = e.currentTarget;
    try {
      el.currentTime = 0;
    } catch {
      /* unseekable stream: leave it */
    }
    el.play().catch(() => {});
  }, []);

  const cls = (i: 0 | 1) =>
    `absolute inset-0 h-full w-full object-cover transition-opacity duration-500 ${
      visible === i ? "opacity-100" : "opacity-0"
    }`;

  return (
    <>
      <video
        ref={aRef}
        src={src}
        autoPlay
        muted
        playsInline
        preload="auto"
        disablePictureInPicture
        onTimeUpdate={onTimeUpdate}
        onEnded={onEnded}
        className={cls(0)}
      />
      <video
        ref={bRef}
        src={src}
        muted
        playsInline
        preload="auto"
        disablePictureInPicture
        onTimeUpdate={onTimeUpdate}
        onEnded={onEnded}
        className={cls(1)}
      />
    </>
  );
}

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
            <LoopingVideo key={backgroundVideoId ?? videoSrc} src={videoSrc} />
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
