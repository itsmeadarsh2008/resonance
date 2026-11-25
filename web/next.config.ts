import type { NextConfig } from "next";

const nextConfig: NextConfig = {
  // The Rust server owns auth + data; the app is a client-side SPA shell.
  // Browser requests use same-origin paths and are proxied to the Rust API.
  // Set NEXT_PUBLIC_API_URL to bypass the proxy, or RESONANCE_API_ORIGIN to
  // change its server-side destination.
  // NEXT_DIST_DIR lets parallel harnesses (e.g. `just e2e`) keep a scratch
  // build dir instead of clobbering the live .next output.
  distDir: process.env.NEXT_DIST_DIR ?? ".next",
  allowedDevOrigins: (process.env.NEXT_ALLOWED_DEV_ORIGINS ?? "")
    .split(",")
    .map((origin) => origin.trim())
    .filter(Boolean),
  async rewrites() {
    const apiOrigin =
      process.env.RESONANCE_API_ORIGIN ?? "http://127.0.0.1:4040";

    return [
      { source: "/api/:path*", destination: `${apiOrigin}/api/:path*` },
      { source: "/docs", destination: `${apiOrigin}/docs` },
    ];
  },
};

export default nextConfig;
