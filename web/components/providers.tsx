"use client";

import type { ReactNode } from "react";
import Link from "next/link";
import { usePathname, useRouter } from "next/navigation";
import { IconDisc, IconHistory, IconLayoutDashboard, IconSearch, IconSettings, IconSparkles, IconUsers, IconDownload, IconShieldCheck, IconLogout, IconArrowRight } from "@tabler/icons-react";

import { cn } from "@/lib/utils";
import { AccentProvider } from "@/components/accent";
import { BrandMark } from "@/components/brand-mark";
import { AppearanceProvider, useAppearance } from "@/components/appearance";
import { AuthProvider, useAuth } from "@/lib/auth";
import { Button } from "@/components/ui/button";
import { SiteBackground } from "@/components/site-background";
import { UserAvatar } from "@/components/user-avatar";

const LINKS = [
  { href: "/dashboard", label: "Dashboard", icon: IconLayoutDashboard },
  { href: "/history", label: "History", icon: IconHistory },
  { href: "/friends", label: "Friends", icon: IconUsers },
  { href: "/recommendations", label: "For you", icon: IconSparkles },
  { href: "/search", label: "Search", icon: IconSearch },
  { href: "/import", label: "Import", icon: IconDownload },
  { href: "/settings", label: "Settings", icon: IconSettings },
  { href: "/admin", label: "Admin", icon: IconShieldCheck },
];

function RailLink({ href, label, icon: Icon, active }: { href: string; label: string; icon: typeof IconDisc; active: boolean }) {
  return (
    <Link
      href={href}
      aria-label={label}
      title={label}
      className={cn(
        "flex size-10 items-center justify-center rounded-lg transition-colors",
        active
          ? "bg-primary text-primary-foreground"
          : "text-muted-foreground hover:bg-muted hover:text-foreground",
      )}
    >
      <Icon size={20} stroke={1.75} />
    </Link>
  );
}

function Shell({ children }: { children: ReactNode }) {
  const pathname = usePathname();
  const router = useRouter();
  const { session, logout } = useAuth();
  const {
    settings: { align },
  } = useAppearance();
  const bare = pathname === "/login" || pathname === "/register";

  if (bare) return <>{children}</>;

  // Content column placement on large screens; always centered below lg.
  // The rail offset (md:ml-14) stays put so the column never slides under
  // the fixed icon rail; alignment happens inside the remaining space.
  const alignCls =
    align === "left" ? "ml-0 mr-auto" : align === "right" ? "ml-auto mr-0" : "mx-auto";

  return (
    <div className="min-h-screen bg-background text-foreground">
      <SiteBackground />
      {/* Left icon rail (koito-style) */}
      <aside className="glass-bar fixed inset-y-0 left-0 z-40 hidden w-14 flex-col items-center gap-1 border-r py-3 md:flex">
        <Link href="/dashboard" aria-label="resonance home" className="mb-2 flex size-10 items-center justify-center">
          <BrandMark />
        </Link>
        {LINKS.map(({ href, label, icon }) => (
          <RailLink key={href} href={href} label={label} icon={icon} active={pathname === href} />
        ))}
        <div className="mt-auto flex flex-col items-center gap-1">
          {session ? (
            <>
              <Link
                href={`/user/${session.username}`}
                aria-label="Your profile"
                title={session.username}
              >
                <UserAvatar
                  name={session.displayName || session.username}
                  avatar={session.avatar}
                  className="size-10 rounded-lg after:rounded-lg"
                  fallbackClassName="rounded-lg bg-muted text-xs"
                />
              </Link>
              <Button
                variant="ghost"
                size="icon"
                aria-label="Sign out"
                title="Sign out"
                onClick={() => {
                  logout();
                  router.push("/login");
                }}
              >
                <IconLogout size={20} stroke={1.75} />
              </Button>
            </>
          ) : (
            <Link
              href="/login"
              aria-label="Sign in"
              title="Sign in"
              className="flex size-10 items-center justify-center rounded-lg bg-primary text-primary-foreground"
            >
              <IconArrowRight size={20} stroke={1.75} />
            </Link>
          )}
        </div>
      </aside>

      <main className="relative z-10 min-w-0 px-3 py-4 pb-24 sm:px-4 sm:py-6 md:ml-14 md:pb-6 md:pl-4">
        <div id="content-column" className={cn("mx-auto w-full min-w-0 max-w-5xl", alignCls)}>
          {children}
        </div>
      </main>

      {/* Bottom tab bar on small screens */}
      <nav aria-label="Main navigation" className="glass-bar fixed inset-x-0 bottom-0 z-40 flex items-center justify-around gap-0 overflow-x-auto border-t bg-background/95 px-1 py-2 backdrop-blur-xl md:hidden">
        {LINKS.map(({ href, label, icon: Icon }) => (
          <Link
            key={href}
            href={href}
            aria-label={label}
            className={cn(
              "flex size-9 shrink-0 items-center justify-center rounded-lg",
              pathname === href ? "bg-primary text-primary-foreground" : "text-muted-foreground",
            )}
          >
            <Icon size={22} stroke={1.75} />
          </Link>
        ))}
      </nav>
    </div>
  );
}

export function Providers({ children }: { children: ReactNode }) {
  return (
    <AuthProvider>
      <AppearanceProvider>
        <AccentProvider>
          <Shell>{children}</Shell>
        </AccentProvider>
      </AppearanceProvider>
    </AuthProvider>
  );
}
