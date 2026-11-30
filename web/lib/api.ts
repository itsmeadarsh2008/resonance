// Typed client for the Resonance native API (§4.4).

export const API_BASE =
  process.env.NEXT_PUBLIC_API_URL ?? "";

export interface ListenItem {
  id: string;
  listened_at: string;
  artist: string;
  track: string;
  album: string | null;
}

export interface SessionUser {
  id: string;
  username: string;
  display_name: string;
  avatar: string | null;
}

export interface SetupInfo {
  first_user: boolean;
  registration_open: boolean;
  require_approval?: boolean;
  max_users?: number | null;
  user_count?: number;
  instance_full?: boolean;
}

export interface RegisterOptions {
  displayName?: string;
  avatar?: string | null;
  recommendationSeeds?: { genres: string[]; artists: string[] };
}

export interface NowPlaying {
  artist: string;
  track: string;
  album: string | null;
}

async function req(
  path: string,
  token: string | null,
  init: RequestInit = {},
): Promise<Response> {
  const headers: Record<string, string> = {
    "Content-Type": "application/json",
    ...((init.headers as Record<string, string>) ?? {}),
  };
  if (token) headers["Authorization"] = `Bearer ${token}`;
  const res = await fetch(`${API_BASE}${path}`, { ...init, headers });
  return res;
}

export async function api<T>(
  path: string,
  token: string | null,
  init: RequestInit = {},
): Promise<T> {
  const res = await req(path, token, init);
  if (res.status === 401) throw new Error("unauthorized");
  if (res.status === 403) throw new Error("forbidden");
  if (!res.ok) throw new Error(await problemDetail(res));
  return (await res.json()) as T;
}

/** Read an RFC 9457 problem body without leaking raw JSON to the UI. */
export async function problemDetail(
  res: Response,
  fallback = `request failed: ${res.status}`,
): Promise<string> {
  const text = await res.text().catch(() => "");
  try {
    const data = JSON.parse(text) as { detail?: string; title?: string };
    const detail = data.detail ?? data.title ?? text;
    return detail.replace(/^bad request:\s*/i, "").trim() || fallback;
  } catch {
    return text.trim() || fallback;
  }
}

export const endpoints = {
  register: (username: string, password: string, opts: RegisterOptions = {}) =>
    fetch(`${API_BASE}/api/v1/users`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        username,
        password,
        display_name: opts.displayName?.trim() || undefined,
        avatar: opts.avatar || undefined,
        recommendation_seeds: opts.recommendationSeeds,
      }),
    }),
  login: (username: string, password: string) =>
    fetch(`${API_BASE}/api/v1/session/login`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ username, password }),
    }),
  setup: () => fetch(`${API_BASE}/api/v1/setup`),
  updateProfile: (
    username: string,
    token: string,
    patch: { displayName?: string; avatar?: string | null },
  ) =>
    fetch(`${API_BASE}/api/v1/users/${encodeURIComponent(username)}/profile`, {
      method: "PATCH",
      headers: {
        "Content-Type": "application/json",
        Authorization: `Bearer ${token}`,
      },
      body: JSON.stringify({
        display_name: patch.displayName,
        // undefined keeps, null asks the API to clear, string replaces.
        avatar: patch.avatar === undefined ? undefined : (patch.avatar ?? ""),
      }),
    }),
};
