"use client";

/** Input guard: big camera photos are downscaled before upload. */
export const MAX_AVATAR_INPUT_BYTES = 10 * 1024 * 1024;

/** Avatars are stored as data URLs, so keep them small: square-crop the
 * file and re-encode as a 256px JPEG (~20–40 KB). */
export async function fileToAvatarDataUrl(file: File, edge = 256): Promise<string> {
  if (!file.type.startsWith("image/")) {
    throw new Error("Choose an image file.");
  }
  if (file.size > MAX_AVATAR_INPUT_BYTES) {
    throw new Error("Image is too large (max 10 MB).");
  }
  const bitmap = await createImageBitmap(file);
  try {
    const side = Math.min(bitmap.width, bitmap.height);
    const sx = (bitmap.width - side) / 2;
    const sy = (bitmap.height - side) / 2;
    const canvas = document.createElement("canvas");
    canvas.width = edge;
    canvas.height = edge;
    const ctx = canvas.getContext("2d");
    if (!ctx) throw new Error("Could not read that image.");
    // JPEG has no alpha; fill the crop with the app's base colour first.
    ctx.fillStyle = "#181310";
    ctx.fillRect(0, 0, edge, edge);
    ctx.drawImage(bitmap, sx, sy, side, side, 0, 0, edge, edge);
    return canvas.toDataURL("image/jpeg", 0.85);
  } finally {
    bitmap.close();
  }
}
