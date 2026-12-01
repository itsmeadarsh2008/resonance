import { ImageResponse } from "next/og";

import { CARD_H, CARD_W, OgFrame } from "./og-frame";

export const size = { width: CARD_W, height: CARD_H };
export const contentType = "image/png";

export default function BrandCard() {
  return new ImageResponse(
    (
      <OgFrame
        title="resonance"
        subtitle="Your last music scrobbler"
        footer="resonance.env.pm"
      />
    ),
    { ...size },
  );
}
