"use client";

import type { ReactNode } from "react";
import Link from "next/link";
import { usePathname, useRouter } from "next/navigation";
import { Disc3, History, LayoutDashboard, Search, Settings, Sparkles, Users, Download, ShieldCheck, LogOut } from "lucide-react";

import { AuthProvider, useAuth } from "@/lib/auth";
import { Island, IslandProvider } from "@/lib/island";
import { NowPlayingIsland } from "@/components/now-playing-island";
import { Button, buttonVariants } from "@/components/ui/button";

const LINKS = [
  { href: "/dashboard", label: "Dashboard", icon: LayoutDashboard },
  { href: "/history", label: "History", icon: History },
  { href: "/friends", label: "Friends", icon: Users },
  { href: "/recommendations", label: "For you", icon: Sparkles },
  { href: "/search", label: "Search", icon: Search },
  { href: "/import", label: "Import", icon: Download },
  { href: "/settings", label: "Settings", icon: Settings },
  { href: "/admin", label: "Admin", icon: ShieldCheck },
];

function Shell({ children }: { children: ReactNode }) {
  const pathname = usePathname();
  const router = useRouter();
  const { session, logout } = useAuth();
  const bare = pathname === "/login" || pathname === "/register";

  if (bare) return <>{children}</>;

  return (
    <div className="min-h-screen bg-background text-foreground">
      <header className="sticky top-0 z-40 border-b bg-background/80 backdrop-blur">
        <div className="mx-auto flex h-14 max-w-5xl items-center gap-2 px-4">
          <Link href="/dashboard" className="flex items-center gap-2 font-semibold">
            <Disc3 className="h-5 w-5" />
            <span>resonance</span>
          </Link>
          <nav className="ml-4 hidden items-center gap-1 md:flex">
            {LINKS.map(({ href, label, icon: Icon }) => (
              <Link
                key={href}
                href={href}
                className={buttonVariants({
                  variant: pathname === href ? "secondary" : "ghost",
                  size: "sm",
                })}
              >
                <Icon data-icon="inline-start" className="mr-1" />
                {label}
              </Link>
            ))}
          </nav>
          <div className="ml-auto flex items-center gap-2 text-sm">
            {session ? (
              <>
                <span className="text-muted-foreground">{session.username}</span>
                <Button
                  variant="ghost"
                  size="sm"
                  onClick={() => {
                    logout();
                    router.push("/login");
                  }}
                >
                  <LogOut data-icon="inline-start" />
                </Button>
              </>
            ) : (
              <Link className={buttonVariants({ size: "sm" })} href="/login">
                Sign in
              </Link>
            )}
          </div>
        </div>
        <nav className="flex items-center gap-1 overflow-x-auto px-4 pb-2 md:hidden">
          {LINKS.map(({ href, label }) => (
            <Link
              key={href}
              href={href}
              className={buttonVariants({
                variant: pathname === href ? "secondary" : "ghost",
                size: "sm",
              })}
            >
              {label}
            </Link>
          ))}
        </nav>
      </header>
      <main className="mx-auto max-w-5xl px-4 py-6">{children}</main>
    </div>
  );
}

export function Providers({ children }: { children: ReactNode }) {
  return (
    <AuthProvider>
      <IslandProvider>
        <Island placement="viewport" />
        <NowPlayingIsland />
        <Shell>{children}</Shell>
      </IslandProvider>
    </AuthProvider>
  );
}
