/**
 * Shared Open Graph card frame (1200x630). Rendered by `opengraph-image`
 * routes through `next/og` — keep it dependency-free (inline SVG shapes
 * and system fonts only, no external assets) so static cards survive the
 * production build with zero network.
 *
 * Brand: warm-black ground, signal red (#e5484d, the app primary), white
 * type. The mark redraws the resonance logo (concentric arcs + wedge)
 * with plain stroked paths — no masks — so it rasterizes everywhere.
 */

export const CARD_W = 1200;
export const CARD_H = 630;
const RED = "#e5484d";
const INK = "#fafafa";
const QUIET = "#d4d4d8";
const GROUND = "#131315";

/**
 * Resonance mark, faithful to `public/resonance-logo.svg`: identical
 * paths (wedge offset included), monochrome strokes, hub hole punched.
 * White instead of the file's near-black so it reads on the dark card;
 * the hole is punched with the ground color as the file's mask does.
 */
const MARK = "#fafafa";

export function LogoMark({ size }: { size: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 200 200">
      <path
        d="M100 100 L88.9 179.2 A80 80 0 0 1 88.9 20.8 Z"
        fill={MARK}
        stroke={MARK}
        strokeWidth="6"
        strokeLinejoin="round"
        transform="translate(-4 0)"
      />
      <g fill="none" stroke={MARK} strokeLinecap="round">
        <path strokeWidth="12" d="M115.4 27.6 A74 74 0 0 1 115.4 172.4" />
        <path strokeWidth="10" d="M110.4 51.1 A50 50 0 0 1 110.4 148.9" />
        <path strokeWidth="8" d="M105.8 72.6 A28 28 0 0 1 105.8 127.4" />
      </g>
      <circle cx="100" cy="100" r="13" fill={GROUND} />
    </svg>
  );
}

/** Faint concentric rings echoing the mark, back layer only. */
function Rings() {
  return (
    <svg
      width="760"
      height="760"
      viewBox="0 0 200 200"
      style={{ position: "absolute", right: -180, top: -65, opacity: 0.16 }}
    >
      <g fill="none" stroke={RED} strokeWidth="1.5">
        <circle cx="100" cy="100" r="40" />
        <circle cx="100" cy="100" r="62" />
        <circle cx="100" cy="100" r="84" />
      </g>
    </svg>
  );
}

export function OgFrame({
  title,
  subtitle,
  footer,
  initial,
  avatarUrl,
}: {
  title: string;
  subtitle: string;
  footer: string;
  /** Capital shown in the avatar disc; omit for the brand card, which
      shows the logo mark instead. */
  initial?: string;
  /** Profile picture (data URL); wins over the initial when present. */
  avatarUrl?: string | null;
}) {
  return (
    <div
      style={{
        display: "flex",
        flexDirection: "column",
        justifyContent: "space-between",
        width: CARD_W,
        height: CARD_H,
        padding: "64px 72px",
        backgroundColor: GROUND,
        color: INK,
        fontFamily: "system-ui, -apple-system, sans-serif",
        position: "relative",
        overflow: "hidden",
      }}
    >
      <Rings />
      <div style={{ display: "flex", alignItems: "center", gap: 32 }}>
        {avatarUrl ? (
          // eslint-disable-next-line @next/next/no-img-element
          <img
            src={avatarUrl}
            alt=""
            width={112}
            height={112}
            style={{ borderRadius: "50%", objectFit: "cover" }}
          />
        ) : initial ? (
          <div
            style={{
              display: "flex",
              alignItems: "center",
              justifyContent: "center",
              width: 112,
              height: 112,
              borderRadius: "50%",
              backgroundColor: RED,
              fontSize: 54,
              fontWeight: 800,
            }}
          >
            {initial}
          </div>
        ) : (
          <LogoMark size={112} />
        )}
        <div
          style={{
            width: 64,
            height: 6,
            borderRadius: 3,
            backgroundColor: RED,
          }}
        />
      </div>
      <div style={{ display: "flex", flexDirection: "column", gap: 16 }}>
        <div
          style={{
            fontSize: title.length > 18 ? 88 : 116,
            fontWeight: 800,
            lineHeight: 1,
            letterSpacing: -3,
            whiteSpace: "nowrap",
            overflow: "hidden",
            textOverflow: "ellipsis",
            maxWidth: 1056,
          }}
        >
          {title}
        </div>
        <div style={{ fontSize: 36, color: QUIET }}>{subtitle}</div>
      </div>
      <div style={{ fontSize: 28, color: "#71717a" }}>{footer}</div>
    </div>
  );
}
