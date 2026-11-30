"use client";

import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useState,
  type ReactNode,
} from "react";

import { api, endpoints, problemDetail, type RegisterOptions } from "@/lib/api";

export interface Session {
  token: string;
  username: string;
  displayName: string | null;
  avatar: string | null;
}

interface AuthCtx {
  /** undefined while the stored session is hydrating. */
  session: Session | null | undefined;
  login: (username: string, password: string) => Promise<void>;
  register: (
    username: string,
    password: string,
    opts?: RegisterOptions,
  ) => Promise<{ approved: boolean }>;
  /** Patch the locally cached profile after a settings edit. */
  updateSession: (patch: {
    username?: string;
    displayName?: string | null;
    avatar?: string | null;
  }) => void;
  logout: () => void;
}

const Ctx = createContext<AuthCtx | null>(null);

const KEY = "resonance.session";

function saveSession(session: Session) {
  localStorage.setItem(KEY, JSON.stringify(session));
}

export function AuthProvider({ children }: { children: ReactNode }) {
  const [session, setSession] = useState<Session | null | undefined>(undefined);

  useEffect(() => {
    try {
      const raw = localStorage.getItem(KEY);
      if (!raw) {
        setSession(null);
        return;
      }
      const parsed = JSON.parse(raw) as Partial<Session>;
      if (!parsed.token || !parsed.username) {
        setSession(null);
        return;
      }
      // Sessions saved before profile fields existed hydrate with fallbacks;
      // a fresh login fills them in.
      setSession({
        token: parsed.token,
        username: parsed.username,
        displayName: parsed.displayName ?? null,
        avatar: parsed.avatar ?? null,
      });
    } catch {
      setSession(null);
    }
  }, []);

  const login = useCallback(async (username: string, password: string) => {
    const res = await endpoints.login(username, password);
    if (!res.ok) throw new Error(await problemDetail(res, "invalid username or password"));
    const data = await res.json();
    const next: Session = {
      token: data.token as string,
      username: data.user.username as string,
      displayName: (data.user.display_name as string | undefined) ?? null,
      avatar: (data.user.avatar as string | null | undefined) ?? null,
    };
    saveSession(next);
    setSession(next);
  }, []);

  const register = useCallback(
    async (
      username: string,
      password: string,
      opts: RegisterOptions = {},
    ): Promise<{ approved: boolean }> => {
      const res = await endpoints.register(username, password, opts);
      if (!res.ok) {
        throw new Error(await problemDetail(res, "registration failed"));
      }
      // Instances with signup approval hold new accounts as pending; those
      // cannot sign in until an admin approves them.
      const created = (await res.json()) as { approved?: boolean };
      const approved = created.approved !== false;
      if (approved) {
        await login(username, password);
      }
      return { approved };
    },
    [login],
  );

  const updateSession = useCallback(
    (patch: {
      username?: string;
      displayName?: string | null;
      avatar?: string | null;
    }) => {
      setSession((current) => {
        if (!current) return current;
        const next = {
          ...current,
          username: patch.username ?? current.username,
          displayName:
            patch.displayName === undefined ? current.displayName : patch.displayName,
          avatar: patch.avatar === undefined ? current.avatar : patch.avatar,
        };
        saveSession(next);
        return next;
      });
    },
    [],
  );

  const logout = useCallback(() => {
    if (session?.token) {
      void api<{ revoked: boolean }>("/api/v1/session/logout", session.token, {
        method: "POST",
        keepalive: true,
      }).catch((error) => {
        if (error instanceof Error && error.message === "unauthorized") return;
        console.error("Could not revoke the server session during sign-out:", error);
      });
    }
    localStorage.removeItem(KEY);
    setSession(null);
  }, [session]);

  const value = useMemo(
    () => ({ session, login, register, updateSession, logout }),
    [session, login, register, updateSession, logout],
  );
  return <Ctx.Provider value={value}>{children}</Ctx.Provider>;
}

export function useAuth(): AuthCtx {
  const ctx = useContext(Ctx);
  if (!ctx) throw new Error("useAuth outside AuthProvider");
  return ctx;
}
