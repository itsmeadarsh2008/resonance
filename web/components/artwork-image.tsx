"use client";

import { useEffect, useState } from "react";

import { resolveArtworkObjectUrl } from "@/lib/idb-artwork";

interface ArtworkImageProps {
  src: string;
  alt: string;
  className?: string;
  /** Above-the-fold art: eager load + high fetch priority. */
  eager?: boolean;
}

/**
 * Artwork <img> backed by the IndexedDB byte cache: repeat views paint from
 * disk with zero network, first views download once through a single
 * pipeline. Fades in over a shimmer placeholder so loading feels instant
 * either way. Decorative by default (empty alt is respected as passed).
 */
export function ArtworkImage({ src, alt, className, eager = false }: ArtworkImageProps) {
  const [url, setUrl] = useState<string | null>(null);
  const [ready, setReady] = useState(false);

  useEffect(() => {
    let live = true;
    setUrl(null);
    setReady(false);
    resolveArtworkObjectUrl(src).then((objectUrl) => {
      if (!live) return;
      // Object URL when cached/fetched; remote URL when the cache path
      // failed (offline CORS, private mode) so the image still resolves.
      setUrl(objectUrl ?? src);
    });
    return () => {
      live = false;
    };
  }, [src]);

  return (
    <span className={`relative block overflow-hidden ${className ?? ""}`} aria-hidden={alt === "" ? true : undefined}>
      {!ready && <span aria-hidden="true" className="absolute inset-0 animate-pulse bg-muted" />}
      {url && (
        // eslint-disable-next-line @next/next/no-img-element
        <img
          src={url}
          alt={alt}
          className={`size-full object-cover transition-opacity duration-300 ${
            ready ? "opacity-100" : "opacity-0"
          }`}
          loading={eager ? "eager" : "lazy"}
          fetchPriority={eager ? "high" : "auto"}
          decoding="async"
          draggable={false}
          onLoad={() => setReady(true)}
          onError={() => setReady(true)}
        />
      )}
    </span>
  );
}
