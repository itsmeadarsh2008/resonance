import type { ReactNode } from "react";

/**
 * Track display convention (Last.fm-style): bold title first, artist
 * (plus optional detail) muted underneath. Render inside a
 * `min-w-0 flex-1`-style wrapper owned by the caller.
 */
export function TrackText({
  track,
  artist,
  detail,
}: {
  track: string;
  artist: string;
  detail?: ReactNode;
}) {
  return (
    <>
      <div className="truncate text-sm font-medium">{track}</div>
      <div className="truncate text-xs text-muted-foreground">
        {artist}
        {detail != null && detail !== "" ? <> · {detail}</> : null}
      </div>
    </>
  );
}
