/**
 * Embeddable playback card: `/user/<username>/playback.svg` renders the
 * user's now playing (or last played) track with cover art, for GitHub
 * READMEs and the like. Fully anonymous — only fully public profiles
 * resolve to a track; anything else gets a neutral private card so no
 * visibility setting can leak through an <img> tag.
 */

const API = process.env.RESONANCE_API_ORIGIN ?? "http://127.0.0.1:4040";
const W = 440;
const H = 130;

function esc(s: string): string {
  return s
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

function fit(s: string, max: number): string {
  const t = s.replace(/\s+/g, " ").trim();
  return t.length <= max ? t : `${t.slice(0, Math.max(0, max - 1))}…`;
}

/**
 * Word-aware wrap for the card: fills line 1 up to maxChars on a word
 * boundary, spills the rest onto line 2 (hard-cut with … only when a
 * single word overflows). Never strands a dangling fragment like
 * "Mangal Rang (From '".
 */
function wrap(s: string, maxChars: number): [string, string] {
  const words = s.replace(/\s+/g, " ").trim().split(" ").filter(Boolean);
  let first = "";
  let i = 0;
  for (; i < words.length; i++) {
    const next = first ? `${first} ${words[i]}` : words[i];
    if (next.length > maxChars) break;
    first = next;
  }
  if (!first && words.length > 0) {
    // One word longer than the line: hard-cut it.
    return [`${words[0].slice(0, Math.max(0, maxChars - 1))}…`, ""];
  }
  const rest = words.slice(i).join(" ");
  if (!rest) return [first, ""];
  if (rest.length <= maxChars) return [first, rest];
  const cut = rest.slice(0, maxChars - 1);
  const atSpace = cut.lastIndexOf(" ");
  return [first, `${atSpace > maxChars / 2 ? cut.slice(0, atSpace) : cut}…`];
}

function ago(iso: string | null): string {
  if (!iso) return "";
  const secs = Math.max(0, Math.round((Date.now() - new Date(iso).getTime()) / 1000));
  if (secs < 60) return "just now";
  if (secs < 3600) return `${Math.floor(secs / 60)}m ago`;
  if (secs < 86400) return `${Math.floor(secs / 3600)}h ago`;
  return `${Math.floor(secs / 86400)}d ago`;
}

async function get<T>(path: string): Promise<T | null> {
  try {
    const res = await fetch(`${API}${path}`, {
      headers: { accept: "application/json" },
      signal: AbortSignal.timeout(8000),
    });
    if (!res.ok) return null;
    return (await res.json()) as T;
  } catch {
    return null;
  }
}

function frame(inner: string): string {
  return (
    `<svg xmlns="http://www.w3.org/2000/svg" width="${W}" height="${H}" viewBox="0 0 ${W} ${H}" role="img">` +
    `<rect width="${W}" height="${H}" rx="8" fill="#131315"/>` +
    `<rect x="0.5" y="0.5" width="${W - 1}" height="${H - 1}" rx="7.5" fill="none" stroke="#27272a"/>` +
    inner +
    `</svg>`
  );
}

function eqBars(playing: boolean): string {
  const bars = [30, 55, 80, 45];
  return bars
    .map((h, i) => {
      const x = 372 + i * 13;
      if (!playing) {
        return `<rect x="${x}" y="${104 - h * 0.4}" width="7" height="${h * 0.4}" rx="3.5" fill="#52525b"/>`;
      }
      return (
        `<rect x="${x}" y="64" width="7" height="40" rx="3.5" fill="#e5484d">` +
        `<animate attributeName="height" values="12;36;20;40;14;36;12" dur="${(0.9 + i * 0.13).toFixed(2)}s" repeatCount="indefinite"/>` +
        `<animate attributeName="y" values="92;68;84;64;90;68;92" dur="${(0.9 + i * 0.13).toFixed(2)}s" repeatCount="indefinite"/>` +
        `</rect>`
      );
    })
    .join("");
}

function privateCard(username: string): string {
  return frame(
    `<text x="24" y="58" font-family="system-ui, sans-serif" font-size="22" font-weight="700" fill="#fafafa">@${esc(fit(username, 26))}</text>` +
      `<text x="24" y="86" font-family="system-ui, sans-serif" font-size="14" fill="#a1a1aa">This profile is private or doesn&#8217;t exist · resonance</text>`,
  );
}

export async function GET(
  _req: Request,
  { params }: { params: Promise<{ username: string }> },
) {
  const { username } = await params;
  const name = decodeURIComponent(username).slice(0, 32);
  const apiName = encodeURIComponent(name);

  const profile = await get<{ display_name: string; avatar: string | null }>(
    `/api/v1/users/${apiName}/profile`,
  );
  if (!profile) {
    const svg = privateCard(name);
    return new Response(svg, {
      headers: {
        "content-type": "image/svg+xml",
        "cache-control": "public, max-age=300",
      },
    });
  }

  const np = await get<{
    now_playing: { artist: string; track: string; album: string | null } | null;
  }>(`/api/v1/users/${apiName}/nowplaying`);

  let artist = np?.now_playing?.artist ?? "";
  let track = np?.now_playing?.track ?? "";
  let album = np?.now_playing?.album ?? null;
  let status = "Now playing";
  let playing = true;

  if (!np?.now_playing) {
    playing = false;
    const recent = await get<{
      items: { artist: string; track: string; album: string | null; listened_at: string }[];
    }>(`/api/v1/users/${apiName}/listens?limit=1`);
    const last = recent?.items?.[0];
    if (!last) {
      const svg = frame(
        `<text x="24" y="58" font-family="system-ui, sans-serif" font-size="22" font-weight="700" fill="#fafafa">@${esc(fit(name, 26))}</text>` +
          `<text x="24" y="86" font-family="system-ui, sans-serif" font-size="14" fill="#a1a1aa">No scrobbles yet · resonance</text>`,
      );
      return new Response(svg, {
        headers: {
          "content-type": "image/svg+xml",
          "cache-control": "public, max-age=300",
        },
      });
    }
    artist = last.artist;
    track = last.track;
    album = last.album;
    status = `Last played · ${ago(last.listened_at)}`;
  }

  let cover: string | null = null;
  try {
    const qp = new URLSearchParams({ artist, track });
    if (album) qp.set("album", album);
    const art = await get<{ cover: { url: string } | null }>(
      `/api/v1/metadata/artwork?${qp.toString()}`,
    );
    cover = art?.cover?.url ?? null;
  } catch {
    cover = null;
  }
  // Inline the pixels as a data URL: remote <image> references do not
  // survive GitHub's camo proxy, so hotlinked art renders as an empty
  // box in READMEs. Falls back to the initial disc on any failure.
  let coverImg: string | null = null;
  if (cover?.startsWith("https://")) {
    try {
      const res = await fetch(cover, {
        headers: { accept: "image/*" },
        signal: AbortSignal.timeout(8000),
      });
      const contentType = res.headers.get("content-type") ?? "";
      if (res.ok && contentType.startsWith("image/")) {
        const buf = Buffer.from(await res.arrayBuffer());
        if (buf.length > 0 && buf.length < 1_000_000) {
          coverImg = `data:${contentType.split(";")[0]};base64,${buf.toString("base64")}`;
        }
      }
    } catch {
      coverImg = null;
    }
  }

  const [line1, line2] = wrap(track, 22);
  const sub = wrap(album ? `${artist} · ${album}` : artist, 32);
  // Ellipsize on a word boundary too — never strand "Grand Theft Aut".
  const subtitle = sub[1]
    ? (() => {
        const cut = sub[0].slice(0, 31);
        const atSpace = cut.lastIndexOf(" ");
        return `${atSpace > 16 ? cut.slice(0, atSpace) : cut}…`;
      })()
    : sub[0];
  // Single-line titles sit on the old baseline; two-liners stack above it.
  const titleLines = line2 ? [line1, line2] : [line1];
  const firstBaseline = line2 ? 62 : 74;
  // Inlined pixels first (survives camo); the hotlinked URL still works
  // in plain browsers when inlining fails.
  const imgSrc =
    coverImg ?? (cover?.startsWith("https://") ? cover : null);
  const art = imgSrc
    ? `<clipPath id="cov"><rect x="16" y="16" width="98" height="98" rx="6"/></clipPath>` +
      `<image href="${esc(imgSrc)}" x="16" y="16" width="98" height="98" clip-path="url(#cov)" preserveAspectRatio="xMidYMid slice"/>`
    : `<circle cx="65" cy="65" r="49" fill="#e5484d"/>` +
      `<text x="65" y="82" text-anchor="middle" font-family="system-ui, sans-serif" font-size="44" font-weight="800" fill="#fafafa">${esc((artist || "?").slice(0, 1).toUpperCase())}</text>`;

  const svg = frame(
    art +
      `<clipPath id="txt"><rect x="128" y="20" width="232" height="90"/></clipPath>` +
      `<g clip-path="url(#txt)">` +
      `<text x="130" y="40" font-family="system-ui, sans-serif" font-size="12" font-weight="700" letter-spacing="1.5" fill="${playing ? "#e5484d" : "#a1a1aa"}">${playing ? "NOW PLAYING" : esc(status.toUpperCase())}</text>` +
      titleLines
        .map(
          (line, i) =>
            `<text x="128" y="${firstBaseline + i * 24}" font-family="system-ui, sans-serif" font-size="20" font-weight="700" fill="#fafafa">${esc(line)}</text>`,
        )
        .join("") +
      `<text x="128" y="110" font-family="system-ui, sans-serif" font-size="13" fill="#a1a1aa">${esc(subtitle)}</text>` +
      `</g>` +
      eqBars(playing),
  );

  return new Response(svg, {
    headers: {
      "content-type": "image/svg+xml",
      "cache-control": "public, max-age=30, s-maxage=60",
    },
  });
}
