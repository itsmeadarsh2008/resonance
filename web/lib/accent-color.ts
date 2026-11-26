// Dynamic UI accent sampled from album art.
//
// The theme defines its accent as CSS vars (--primary/--ring), so overriding
// them on <html> re-themes every accent surface at once (rail, badges,
// heatmap, score bars, toggles). Removal restores the static theme.

function loadImage(url: string): Promise<HTMLImageElement> {
  return new Promise((resolve, reject) => {
    const img = new Image();
    img.crossOrigin = "anonymous";
    img.onload = () => resolve(img);
    img.onerror = () => reject(new Error("cover failed to load"));
    img.src = url;
  });
}

/**
 * Most common saturated color in the image, as `rgb(r, g, b)`.
 * Near-grays and extremes are skipped; null when nothing usable survives
 * (including tainted-canvas CORS failures).
 */
export async function extractAccentColor(url: string): Promise<string | null> {
  try {
    const img = await loadImage(url);
    const size = 48;
    const canvas = document.createElement("canvas");
    canvas.width = size;
    canvas.height = size;
    const ctx = canvas.getContext("2d", { willReadFrequently: true });
    if (!ctx) return null;
    // Cover-fit so letterboxing never skews the vote.
    const s = Math.max(size / img.naturalWidth, size / img.naturalHeight);
    const dw = img.naturalWidth * s;
    const dh = img.naturalHeight * s;
    ctx.drawImage(img, (size - dw) / 2, (size - dh) / 2, dw, dh);
    const { data } = ctx.getImageData(0, 0, size, size);
    const buckets = new Map<number, number>();
    for (let i = 0; i < data.length; i += 4) {
      const r = data[i];
      const g = data[i + 1];
      const b = data[i + 2];
      const hi = Math.max(r, g, b);
      const lo = Math.min(r, g, b);
      const sat = hi === 0 ? 0 : (hi - lo) / hi;
      const light = (hi + lo) / 2 / 255;
      // Dark mud and near-white wash out on the black theme.
      if (sat < 0.3 || light < 0.3 || light > 0.85) continue;
      const key = ((r >> 5) << 10) | ((g >> 5) << 5) | (b >> 5);
      buckets.set(key, (buckets.get(key) ?? 0) + 1);
    }
    let best = 0;
    let bestCount = 0;
    for (const [key, count] of buckets) {
      if (count > bestCount) {
        bestCount = count;
        best = key;
      }
    }
    if (bestCount === 0) return null;
    // 5-bit buckets span 32 levels: the representative is the bin center.
    const bucket = (v: number) => ((best >> v) & 31) * 32 + 16;
    let [r, g, b] = [bucket(10), bucket(5), bucket(0)];
    // Lift dim winners toward white so the accent stays luminous.
    const light = (Math.max(r, g, b) + Math.min(r, g, b)) / 2 / 255;
    if (light < 0.55) {
      const t = Math.min(1, (0.55 - light) * 1.8);
      const lift = (v: number) => Math.round(v + (255 - v) * t);
      [r, g, b] = [lift(r), lift(g), lift(b)];
    }
    return `rgb(${r}, ${g}, ${b})`;
  } catch {
    return null;
  }
}

const FAVICON_PATH = "/resonance-logo.svg";
let faviconSvg: Promise<string> | null = null;
let faviconRevision = 0;

function applyAccentFavicon(color: string | null) {
  const revision = ++faviconRevision;
  const link = document.querySelector<HTMLLinkElement>('link[rel~="icon"]');
  if (!link) return;

  if (!color) {
    link.href = FAVICON_PATH;
    return;
  }

  if (!faviconSvg) {
    faviconSvg = fetch(FAVICON_PATH).then((response) => {
      if (!response.ok) throw new Error(`Could not load favicon: ${response.status}`);
      return response.text();
    });
    void faviconSvg.catch(() => {
      faviconSvg = null;
    });
  }
  void faviconSvg
    .then((svg) => {
      if (revision !== faviconRevision) return;
      link.href = `data:image/svg+xml,${encodeURIComponent(svg.replaceAll("#111111", color))}`;
    })
    .catch((error: unknown) => {
      if (revision !== faviconRevision) return;
      console.error("Could not apply accent color to favicon", error);
      link.href = FAVICON_PATH;
    });
}

/** Apply the accent, or pass null to restore the static theme. */
export function applyAccent(color: string | null) {
  const root = document.documentElement;
  if (color) {
    root.style.setProperty("--primary", color);
    root.style.setProperty("--ring", color);
  } else {
    root.style.removeProperty("--primary");
    root.style.removeProperty("--ring");
  }
  applyAccentFavicon(color);
}
