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

import { endpoints } from "@/lib/api";

interface Session {
  token: string;
  username: string;
}

interface AuthCtx {
  /** undefined while the stored session is hydrating. */
  session: Session | null | undefined;
  login: (username: string, password: string) => Promise<void>;
  register: (username: string, password: string) => Promise<void>;
  logout: () => void;
}

const Ctx = createContext<AuthCtx | null>(null);

const KEY = "resonance.session";

export function AuthProvider({ children }: { children: ReactNode }) {
  const [session, setSession] = useState<Session | null | undefined>(undefined);

  useEffect(() => {
    try {
      const raw = localStorage.getItem(KEY);
      setSession(raw ? JSON.parse(raw) : null);
    } catch {
      setSession(null);
    }
  }, []);

  const login = useCallback(async (username: string, password: string) => {
    const res = await endpoints.login(username, password);
    if (!res.ok) throw new Error("invalid username or password");
    const data = await res.json();
    const next = { token: data.token as string, username: data.user.username as string };
    localStorage.setItem(KEY, JSON.stringify(next));
    setSession(next);
  }, []);

  const register = useCallback(
    async (username: string, password: string) => {
      const res = await endpoints.register(username, password);
      if (!res.ok) {
        const text = await res.text().catch(() => "");
        throw new Error(text || "registration failed");
      }
      await login(username, password);
    },
    [login],
  );

  const logout = useCallback(() => {
    localStorage.removeItem(KEY);
    setSession(null);
  }, []);

  const value = useMemo(
    () => ({ session, login, register, logout }),
    [session, login, register, logout],
  );
  return <Ctx.Provider value={value}>{children}</Ctx.Provider>;
}

export function useAuth(): AuthCtx {
  const ctx = useContext(Ctx);
  if (!ctx) throw new Error("useAuth outside AuthProvider");
  return ctx;
}
