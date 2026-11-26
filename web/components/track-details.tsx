"use client";

import { useState, type KeyboardEvent, type ReactNode } from "react";

import { api } from "@/lib/api";

interface TrackMetadata {
  merged: {
    title: string;
    artist: string;
    album: string | null;
    duration_ms: number | null;
    ids: Record<string, string>;
    provenance: Record<string, string>;
    confidence: number;
  } | null;
  candidates: {
    provider: string;
    ids: Record<string, string>;
    release_year: number | null;
    attribution: string | null;
  }[];
}

function formatDuration(durationMs: number | null | undefined) {
  if (!durationMs || durationMs <= 0) return null;
  const seconds = Math.floor(durationMs / 1000);
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`;
}

export function TrackDetails({
  artist,
  track,
  album,
  token,
  children,
}: {
  artist: string;
  track: string;
  album?: string | null;
  token: string;
  children: ReactNode;
}) {
  const [open, setOpen] = useState(false);
  const [metadata, setMetadata] = useState<TrackMetadata | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function toggleDetails() {
    const nextOpen = !open;
    setOpen(nextOpen);
    if (!nextOpen || metadata || loading) return;

    setLoading(true);
    setError(null);
    try {
      const params = new URLSearchParams({ artist, track });
      params.set("provider", "tidal");
      if (album) params.set("album", album);
      const result = await api<TrackMetadata>(
        `/api/v1/metadata/search?${params.toString()}`,
        token,
      );
      setMetadata(result);
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "Could not load track details");
    } finally {
      setLoading(false);
    }
  }

  function onRowKeyDown(event: KeyboardEvent<HTMLDivElement>) {
    if (event.target !== event.currentTarget) return;
    if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      void toggleDetails();
    }
  }

  const tidalCandidate = metadata?.candidates.find((candidate) => candidate.provider === "tidal");
  const isrc = tidalCandidate?.ids.isrc;
  const duration = formatDuration(metadata?.merged?.duration_ms);
  const sourceProvider = metadata?.candidates[0]?.provider;
  const source = isrc && tidalCandidate?.ids.isrc
    ? "TIDAL"
    : sourceProvider === "tidal"
      ? "TIDAL"
      : sourceProvider;

  return (
    <div className="w-full">
      <div
        role="button"
        tabIndex={0}
        aria-expanded={open}
        onClick={() => void toggleDetails()}
        onKeyDown={onRowKeyDown}
        className="flex cursor-pointer items-center gap-3 rounded-md transition-colors hover:bg-muted/40 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
      >
        {children}
      </div>
      {open && (
        <div className="mt-2 rounded-md border bg-card/60 p-3 text-xs">
          {loading ? (
            <p role="status" className="text-muted-foreground">Looking up track…</p>
          ) : error ? (
            <p role="alert" className="text-destructive">{error}</p>
          ) : metadata ? (
            <dl className="flex flex-col gap-1.5">
              {metadata.merged?.album && (
                <div className="flex justify-between gap-4">
                  <dt className="text-muted-foreground">Album</dt>
                  <dd className="text-right">{metadata.merged.album}</dd>
                </div>
              )}
              {duration && (
                <div className="flex justify-between gap-4">
                  <dt className="text-muted-foreground">Duration</dt>
                  <dd>{duration}</dd>
                </div>
              )}
              <div className="flex justify-between gap-4">
                <dt className="text-muted-foreground">TIDAL ISRC</dt>
                <dd className="font-mono">{isrc ?? "Not found"}</dd>
              </div>
              {source && (
                <div className="flex justify-between gap-4">
                  <dt className="text-muted-foreground">Source</dt>
                  <dd>{source}</dd>
                </div>
              )}
              {!metadata.merged && metadata.candidates.length === 0 && (
                <p className="text-muted-foreground">No catalog match found.</p>
              )}
            </dl>
          ) : null}
        </div>
      )}
    </div>
  );
}
