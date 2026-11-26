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
 * Seamless looping backdrop: two players take turns so the loop point
 * never flashes the way a plain `loop` does. The handoff is driven per
 * video frame (requestVideoFrameCallback) with a 120ms watchdog. Players
 * overlap only during the crossfade; a stalled leader hands off to its ready
 * follower instead of freezing.
 */
function LoopingVideo({ src }: { src: string }) {
  const aRef = React.useRef<HTMLVideoElement | null>(null);
  const bRef = React.useRef<HTMLVideoElement | null>(null);
  const leader = React.useRef<0 | 1>(0);
  const lastHandoff = React.useRef(0);
  const stallSince = React.useRef<number | null>(null);
  const [visible, setVisible] = React.useState<0 | 1>(0);
  // Seconds before the end to start the crossfade.
  const LEAD = 0.85;

  const doHandoff = React.useCallback(() => {
    if (Date.now() - lastHandoff.current < 1500) return;
    const els = [aRef.current, bRef.current];
    const from = els[leader.current];
    const nextIdx = (1 - leader.current) as 0 | 1;
    const to = els[nextIdx];
    if (!from || !to || to.readyState < 2) return;
    try {
      to.currentTime = 0;
    } catch {
      return;
    }
    lastHandoff.current = Date.now();
    stallSince.current = null;
    leader.current = nextIdx;
    setVisible(nextIdx);
    const play = to.play();
    if (play) play.catch(() => {});
    // Park the outgoing player after the crossfade: one decoder at a time.
    window.setTimeout(() => {
      try {
        from.pause();
        from.currentTime = 0;
      } catch {
        /* unseekable stream: leave it parked wherever it is */
      }
    }, 650);
  }, []);

  const check = React.useCallback(
    (el: HTMLVideoElement) => {
      const els = [aRef.current, bRef.current];
      if (els[leader.current] !== el) return;
      // Stalled leader (buffering) with a ready follower: hand off early
      // instead of freezing on a frame.
      if (stallSince.current !== null && Date.now() - stallSince.current > 1500) {
        const to = els[1 - leader.current];
        if (to && to.readyState >= 2) doHandoff();
        return;
      }
      const dur = el.duration;
      if (!Number.isFinite(dur) || dur <= LEAD + 0.2) return;
      if (dur - el.currentTime <= LEAD) doHandoff();
    },
    [doHandoff],
  );

  // The watchdog still runs when rVFC stops firing on a stalled video.
  React.useEffect(() => {
    let raf = 0;
    let cancelled = false;
    const timer = window.setInterval(() => {
      if (cancelled) return;
      const el = [aRef.current, bRef.current][leader.current];
      if (el) check(el);
    }, 120);
    const tickRaf = () => {
      if (cancelled) return;
      const el = [aRef.current, bRef.current][leader.current];
      if (!el) return;
      check(el);
      const rvfc = (el as HTMLVideoElement & {
        requestVideoFrameCallback?: (cb: () => void) => number;
      }).requestVideoFrameCallback;
      if (typeof rvfc === "function") {
        raf = rvfc.call(el, tickRaf);
      }
    };
    const first = [aRef.current, bRef.current][leader.current];
    if (first) {
      const rvfc = (
        first as HTMLVideoElement & {
          requestVideoFrameCallback?: (cb: () => void) => number;
        }
      ).requestVideoFrameCallback;
      if (typeof rvfc === "function") {
        raf = rvfc.call(first, tickRaf);
      }
    }
    return () => {
      cancelled = true;
      if (raf && first) {
        const cancel = (
          first as HTMLVideoElement & {
            cancelVideoFrameCallback?: (h: number) => void;
          }
        ).cancelVideoFrameCallback;
        if (typeof cancel === "function") cancel.call(first, raf);
      }
      if (timer) window.clearInterval(timer);
    };
    // Re-subscribes on every handoff (visible flips) so the chain always
    // follows the current leader; `leader` itself is a ref read at subscribe
    // time, which is why `visible` is the dep, not the ref.
  }, [check, src, visible]);

  const onStall = React.useCallback((el: HTMLVideoElement) => {
    if ([aRef.current, bRef.current][leader.current] !== el) return;
    if (stallSince.current === null) stallSince.current = Date.now();
  }, []);
  const onUnstall = React.useCallback((el: HTMLVideoElement) => {
    if ([aRef.current, bRef.current][leader.current] !== el) return;
    stallSince.current = null;
  }, []);

  // Fallback if a handoff was missed: restart the ended player instead of
  // freezing on the last frame.
  const onEnded = React.useCallback((e: React.SyntheticEvent<HTMLVideoElement>) => {
    const el = e.currentTarget;
    try {
      el.currentTime = 0;
    } catch {
      /* unseekable stream: leave it */
    }
    const play = el.play();
    if (play) play.catch(() => {});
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
        onTimeUpdate={(e) => check(e.currentTarget)}
        onWaiting={(e) => onStall(e.currentTarget)}
        onStalled={(e) => onStall(e.currentTarget)}
        onPlaying={(e) => onUnstall(e.currentTarget)}
        onCanPlay={(e) => onUnstall(e.currentTarget)}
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
        onTimeUpdate={(e) => check(e.currentTarget)}
        onWaiting={(e) => onStall(e.currentTarget)}
        onStalled={(e) => onStall(e.currentTarget)}
        onPlaying={(e) => onUnstall(e.currentTarget)}
        onCanPlay={(e) => onUnstall(e.currentTarget)}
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
