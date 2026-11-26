import type { Metadata } from "next";
import "./globals.css";
import { Providers } from "@/components/providers";
import { Maven_Pro } from "next/font/google";
import { cn } from "@/lib/utils";

const mavenPro = Maven_Pro({subsets:['latin'],variable:'--font-sans'});

export const metadata: Metadata = {
  title: "resonance — your last music scrobbler",
  description: "Self-hostable listening history: scrobble, stats, friends, and recommendations.",
  icons: { icon: "/resonance-logo.svg" },
};

export default function RootLayout({ children }: { children: React.ReactNode }) {
  return (
    <html lang="en" className={cn("dark", "font-sans", mavenPro.variable)}>
      <body className="antialiased">
        <Providers>{children}</Providers>
      </body>
    </html>
  );
}
