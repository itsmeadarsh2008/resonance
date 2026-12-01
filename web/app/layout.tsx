import type { Metadata, Viewport } from "next";
import "./globals.css";
import { Providers } from "@/components/providers";
import { Maven_Pro } from "next/font/google";
import { cn } from "@/lib/utils";
import { siteUrl } from "@/lib/site";

const mavenPro = Maven_Pro({subsets:['latin'],variable:'--font-sans'});

const url = siteUrl();
const title = "resonance — your last music scrobbler";
const description =
  "Self-hostable listening history: scrobble, stats, friends, and recommendations.";

export const metadata: Metadata = {
  metadataBase: new URL(url),
  title: { default: title, template: "%s · resonance" },
  description,
  keywords: [
    "music scrobbler",
    "last.fm alternative",
    "self-hosted music",
    "listening history",
    "music stats",
  ],
  creator: "resonance",
  category: "music",
  alternates: { canonical: "/" },
  openGraph: {
    type: "website",
    siteName: "resonance",
    locale: "en_US",
    url: "/",
    title,
    description,
    images: [
      {
        url: "/opengraph-image",
        width: 1200,
        height: 630,
        alt: title,
      },
    ],
  },
  twitter: {
    card: "summary_large_image",
    title,
    description,
    images: ["/opengraph-image"],
  },
  robots: { index: true, follow: true },
  icons: { icon: "/resonance-logo.svg" },
};

export const viewport: Viewport = {
  themeColor: "#0b0b12",
  colorScheme: "dark",
};

const jsonLd = {
  "@context": "https://schema.org",
  "@graph": [
    {
      "@type": "Organization",
      name: "resonance",
      url,
      logo: `${url}/resonance-logo.svg`,
    },
    {
      "@type": "WebSite",
      name: "resonance",
      url,
      description,
    },
  ],
};

export default function RootLayout({ children }: { children: React.ReactNode }) {
  return (
    <html lang="en" className={cn("dark", "font-sans", mavenPro.variable)}>
      <body className="antialiased">
        <script
          type="application/ld+json"
          dangerouslySetInnerHTML={{ __html: JSON.stringify(jsonLd) }}
        />
        <Providers>{children}</Providers>
      </body>
    </html>
  );
}
