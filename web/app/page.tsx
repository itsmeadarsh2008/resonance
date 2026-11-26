"use client";

import Link from "next/link";
import { useRouter } from "next/navigation";
import { useEffect } from "react";
import { IconArrowRight } from "@tabler/icons-react";

import { BrandMark } from "@/components/brand-mark";
import { useAuth } from "@/lib/auth";
import { buttonVariants } from "@/components/ui/button";
import { Separator } from "@/components/ui/separator";

const CAPABILITIES: [string, string, string][] = [
  ["01", "Drop-in APIs", "Last.fm 2.0, AS 1.2 and ListenBrainz — keep your existing scrobblers."],
  ["02", "Wrapped stats", "Listening clock, streaks and top lists for any period."],
  ["03", "Friends & feed", "Follow, compare taste and watch the feed."],
  ["04", "Own your data", "Imports, exports and multi-destination forwarding."],
];

export default function Home() {
  const { session } = useAuth();
  const router = useRouter();

  useEffect(() => {
    if (session) router.replace("/dashboard");
  }, [session, router]);

  return (
    <div className="mx-auto max-w-3xl px-4 py-10">
      <div className="flex items-center justify-between">
        <span className="flex items-center gap-2 font-semibold">
          <BrandMark />
          resonance
        </span>
        <Link className="text-sm text-muted-foreground hover:text-foreground" href="/login">
          Sign in
        </Link>
      </div>

      <div className="mt-16 flex max-w-xl flex-col gap-6 md:mt-24">
        <h1 className="font-heading text-4xl font-bold leading-[1.05] tracking-tight sm:text-5xl md:text-6xl">
          Your last music scrobbler.
        </h1>
        <p className="max-w-md text-lg text-muted-foreground">
          A self-hostable home for everything you listen to — compatible with
          the clients you already use.
        </p>
        <div>
          <Link className={buttonVariants({ size: "lg" })} href="/register">
            Get started
            <IconArrowRight data-icon="inline-end" />
          </Link>
        </div>
      </div>

      <div className="mt-16 md:mt-24">
        {CAPABILITIES.map(([n, title, body], i) => (
          <div key={n}>
            {i > 0 && <Separator />}
            <div className="flex gap-6 py-5">
              <span className="font-mono text-sm text-muted-foreground">{n}</span>
              <div>
                <h2 className="font-semibold">{title}</h2>
                <p className="text-muted-foreground">{body}</p>
              </div>
            </div>
          </div>
        ))}
      </div>

      <p className="mt-16 text-sm text-muted-foreground">
        Free software, AGPL-3.0. Your listens never leave your server unless you forward them.
      </p>
    </div>
  );
}
