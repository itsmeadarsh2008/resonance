"use client";

import type { ReactNode } from "react";
import Link from "next/link";
import { usePathname, useRouter } from "next/navigation";
import { IconDisc, IconHistory, IconLayoutDashboard, IconSearch, IconSettings, IconSparkles, IconUsers, IconDownload, IconShieldCheck, IconLogout, IconArrowRight } from "@tabler/icons-react";

import { cn } from "@/lib/utils";
import { AuthProvider, useAuth } from "@/lib/auth";
import { Button } from "@/components/ui/button";
import GradientASCII from "@/components/GradientASCII";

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
  const bare = pathname === "/login" || pathname === "/register";

  if (bare) return <>{children}</>;

  return (
    <div className="min-h-screen bg-background text-foreground">
      {/* Rotated ASCII strip, right edge: the horizon turned vertical */}
      <div
        aria-hidden="true"
        className="pointer-events-none fixed inset-y-0 right-0 z-0 hidden w-44 overflow-hidden md:block lg:w-60"
      >
        <div
          className="absolute left-1/2 top-1/2"
          style={{
            width: "100vh",
            height: "100%",
            transform: "translate(-50%, -50%) rotate(90deg)",
          }}
        >
          <GradientASCII
            colors={["#4c0519", "#881337", "#e11a48", "#fb7185"]}
            shape="horizon"
            cellSize={18}
            density={0.5}
            glyphOpacity={0.55}
            gradientOpacity={0.65}
            glow={0.15}
            speed={0.7}
            flow={0.4}
            softness={0.65}
            scale={1.15}
            grain={0.06}
            mouseInteraction={false}
            clickEffect="none"
          />
        </div>
      </div>
      {/* Left icon rail (koito-style) */}
      <aside className="fixed inset-y-0 left-0 z-40 hidden w-14 flex-col items-center gap-1 border-r bg-background py-3 md:flex">
        <Link href="/dashboard" aria-label="resonance home" className="mb-2 flex size-10 items-center justify-center">
          <IconDisc size={24} className="text-primary" />
        </Link>
        {LINKS.map(({ href, label, icon }) => (
          <RailLink key={href} href={href} label={label} icon={icon} active={pathname === href} />
        ))}
        <div className="mt-auto flex flex-col items-center gap-1">
          {session ? (
            <>
              <span
                title={session.username}
                className="flex size-10 items-center justify-center rounded-lg bg-muted font-mono text-xs font-bold text-muted-foreground"
              >
                {session.username.slice(0, 2).toUpperCase()}
              </span>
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

      <main className="relative z-10 mx-auto max-w-5xl px-4 py-6 pb-24 md:ml-14 md:pb-6 md:pl-4">{children}</main>

      {/* Bottom tab bar on small screens */}
      <nav className="fixed inset-x-0 bottom-0 z-40 flex items-center justify-around border-t bg-background px-2 py-2 md:hidden">
        {LINKS.map(({ href, label, icon: Icon }) => (
          <Link
            key={href}
            href={href}
            aria-label={label}
            className={cn(
              "flex size-10 items-center justify-center rounded-lg",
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
      <Shell>{children}</Shell>
    </AuthProvider>
  );
}
