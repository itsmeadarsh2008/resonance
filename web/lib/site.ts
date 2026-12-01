/**
 * Canonical public URL of this instance. Used for absolute metadata URLs
 * (Open Graph images, sitemap, JSON-LD), which social crawlers require.
 * Self-hosters: set NEXT_PUBLIC_SITE_URL to your own origin at build time.
 */
export function siteUrl(): string {
  const raw = (process.env.NEXT_PUBLIC_SITE_URL ?? "").trim();
  const fallback = "https://resonance.env.pm";
  if (!raw) return fallback;
  try {
    return new URL(raw).origin;
  } catch {
    return fallback;
  }
}
