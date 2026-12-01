import { ImageResponse } from "next/og";

import { CARD_H, CARD_W, OgFrame } from "../../og-frame";

export const size = { width: CARD_W, height: CARD_H };
export const contentType = "image/png";

const API = process.env.RESONANCE_API_ORIGIN ?? "http://127.0.0.1:4040";

export default async function UserCard({
  params,
}: {
  params: Promise<{ username: string }>;
}) {
  const { username } = await params;
  const name = decodeURIComponent(username).slice(0, 32) || "someone";
  // Anonymous read: only public profiles answer. Data-URL avatars embed
  // directly (no network fetch inside the image renderer).
  let avatar: string | null = null;
  try {
    const res = await fetch(
      `${API}/api/v1/users/${encodeURIComponent(name)}/profile`,
      { next: { revalidate: 300 }, headers: { accept: "application/json" } },
    );
    if (res.ok) {
      const profile = (await res.json()) as { avatar?: unknown };
      if (typeof profile.avatar === "string" && profile.avatar.startsWith("data:image/")) {
        avatar = profile.avatar;
      }
    }
  } catch {
    avatar = null;
  }
  return new ImageResponse(
    (
      <OgFrame
        title={`@${name}`}
        subtitle="Listening stats · tops · compatibility"
        footer="resonance.env.pm"
        initial={avatar ? undefined : name.slice(0, 1).toUpperCase()}
        avatarUrl={avatar}
      />
    ),
    { ...size },
  );
}
