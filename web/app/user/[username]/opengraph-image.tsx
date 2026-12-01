import { ImageResponse } from "next/og";

import { CARD_H, CARD_W, OgFrame } from "../../og-frame";

export const size = { width: CARD_W, height: CARD_H };
export const contentType = "image/png";

export default async function UserCard({
  params,
}: {
  params: Promise<{ username: string }>;
}) {
  const { username } = await params;
  const name = decodeURIComponent(username).slice(0, 32) || "someone";
  return new ImageResponse(
    (
      <OgFrame
        title={`@${name}`}
        subtitle="Listening stats · tops · compatibility"
        footer="resonance.env.pm"
        initial={name.slice(0, 1).toUpperCase()}
      />
    ),
    { ...size },
  );
}
