import type { NextConfig } from "next";

const nextConfig: NextConfig = {
  // The Rust server owns auth + data; the app is a client-side SPA shell.
  // NEXT_PUBLIC_API_URL points at it (default http://127.0.0.1:4040).
  // NEXT_DIST_DIR lets parallel harnesses (e.g. `just e2e`) keep a scratch
  // build dir instead of clobbering the live .next output.
  distDir: process.env.NEXT_DIST_DIR ?? ".next",
};

export default nextConfig;
