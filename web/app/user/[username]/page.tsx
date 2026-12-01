import type { Metadata } from "next";

import ProfileClient from "./profile-client";

const API = process.env.RESONANCE_API_ORIGIN ?? "http://127.0.0.1:4040";

interface PublicProfile {
  username: string;
  display_name: string;
  avatar: string | null;
  created_at: number;
  scrobble_count?: number;
}

interface PublicWrapped {
  total_plays: number;
  top_artists: { artist: string; plays: number }[];
}

async function publicJson<T>(path: string): Promise<T | null> {
  try {
    const res = await fetch(`${API}${path}`, {
      next: { revalidate: 300 },
      headers: { accept: "application/json" },
    });
    if (!res.ok) return null;
    return (await res.json()) as T;
  } catch {
    return null;
  }
}

export async function generateMetadata({
  params,
}: {
  params: Promise<{ username: string }>;
}): Promise<Metadata> {
  const { username } = await params;
  const name = decodeURIComponent(username);
  // No credential: only fully public profiles answer, so crawlers never
  // see private data in tags.
  const [profile, wrapped] = await Promise.all([
    publicJson<PublicProfile>(`/api/v1/users/${encodeURIComponent(name)}/profile`),
    publicJson<PublicWrapped>(`/api/v1/users/${encodeURIComponent(name)}/wrapped?period=all`),
  ]);
  if (!profile) return {};
  const display =
    profile.display_name && profile.display_name !== profile.username
      ? `${profile.display_name} (@${profile.username})`
      : `@${profile.username}`;
  const title = `${display} on resonance`;
  const top = wrapped?.top_artists?.[0];
  const description = top
    ? `Top artist: ${top.artist} · ${wrapped?.total_plays ?? 0} plays. Listening stats, tops and compatibility.`
    : `Listening stats and tops for @${profile.username} on resonance.`;
  return {
    title,
    description,
    openGraph: { title, description },
    twitter: { title, description },
  };
}

export default async function ProfilePage({
  params,
}: {
  params: Promise<{ username: string }>;
}) {
  const { username } = await params;
  return <ProfileClient username={decodeURIComponent(username)} />;
}
