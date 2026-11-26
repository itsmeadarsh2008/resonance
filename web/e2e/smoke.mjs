// Browser smoke test for the Resonance web UI.
// Expects a running backend + frontend (see `just e2e`) and a seeded user.
//
//   WEB_URL=http://127.0.0.1:3000 API_URL=http://127.0.0.1:4040 \
//   E2E_USER=e2euser E2E_PASSWORD=secret \
//   PLAYWRIGHT_SHELL=/path/to/chrome-headless-shell \
//   node web/e2e/smoke.mjs
import { chromium } from "playwright-core";

const SHELL =
  process.env.PLAYWRIGHT_SHELL ??
  `${process.env.HOME}/.cache/ms-playwright/chromium_headless_shell-1248/chrome-headless-shell-linux64/chrome-headless-shell`;
const WEB = process.env.WEB_URL ?? "http://127.0.0.1:3000";
const USER = process.env.E2E_USER ?? "e2euser";
const PASSWORD = process.env.E2E_PASSWORD ?? "e2ePW123456";

const browser = await chromium.launch({ executablePath: SHELL });
const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
const errors = [];
// The unknown-font negative test points the browser at fabricated woff2 URLs,
// which 404 by design. Those resource errors are the assertion working, not
// app breakage, so they are filtered here and covered by the explicit check.
const EXPECTED_RESOURCE_ERRORS = [/cdn\.fonts\.coollabs\.io/i, /fonts\.gstatic\.com/i];
page.on("console", (m) => {
  if (m.type() !== "error") return;
  const text = m.text();
  if (m.location().url?.match(/cdn\.fonts\.coollabs\.io|fonts\.gstatic\.com/i)) return;
  if (EXPECTED_RESOURCE_ERRORS.some((re) => re.test(text))) return;
  errors.push(text);
});
page.on("pageerror", (e) => errors.push(String(e)));

let failed = 0;
const check = (name, ok) => {
  console.log(`${ok ? "PASS" : "FAIL"} ${name}`);
  if (!ok) failed += 1;
};

// Landing: left-aligned editorial hero, one CTA
await page.goto(`${WEB}/`, { waitUntil: "networkidle" });
check("landing renders", await page.getByText("Your last music scrobbler.").isVisible());
check("nav labels intact", (await page.getByRole("link", { name: "History" }).count()) > 0);
check("no leaked icon names", (await page.getByText("IconHistory").count()) === 0);
check(
  "hero left-aligned",
  await page.evaluate(() => {
    const h1 = document.querySelector("h1");
    return h1 ? ["left", "start"].includes(getComputedStyle(h1).textAlign) : false;
  }),
);
check("index rows present", (await page.getByText("Drop-in APIs").count()) > 0);

// Login
await page.goto(`${WEB}/login`, { waitUntil: "networkidle" });
await page.getByLabel("Username").fill(USER);
await page.getByLabel("Password").fill(PASSWORD);
await page.locator("form button[type=submit]").click();
await page.waitForURL("**/dashboard", { timeout: 10000 });
check("login redirects to dashboard", page.url().includes("/dashboard"));
check(
  "greeting shows user",
  await page.getByText(`Good to see you, ${USER}`).isVisible(),
);

// Dashboard data (seeded via API before this ran)
await page.getByText("Slowdive").first().waitFor({ timeout: 10000 }).catch(() => {});
check("top artist rendered", await page.getByText("Slowdive").first().isVisible());
check("clock rendered", (await page.locator("[title*='plays']").count()) > 0);

// History
await page.goto(`${WEB}/history`, { waitUntil: "networkidle" });
await page.getByText("Listening history").waitFor({ timeout: 10000 }).catch(() => {});
await page.locator("text=Alison").first().waitFor({ timeout: 10000 }).catch(() => {});
check("history shows scrobble", (await page.locator("text=Alison").count()) > 0);

// The active track is highlighted in Recent Scrobbles; the two listening
// sections share a row on desktop and stack on mobile.
await page.goto(`${WEB}/dashboard`, { waitUntil: "networkidle" });
const nowPlayingLabel = page.getByText("Now playing", { exact: true }).first();
await nowPlayingLabel.waitFor({ timeout: 10000 }).catch(() => {});
check(
  "now-playing track highlighted in Recent Scrobbles",
  (await nowPlayingLabel.isVisible().catch(() => false)) &&
    (await nowPlayingLabel.evaluate(
      (element) => element.closest("li")?.classList.contains("border-primary/25") ?? false,
    )),
);
const obsessionsTitle = page.getByText("Current obsessions", { exact: true });
const recentTitle = page.getByRole("link", { name: "Recent scrobbles" });
const obsessionsDesktop = await obsessionsTitle.boundingBox();
const recentDesktop = await recentTitle.boundingBox();
check(
  "obsessions and recent scrobbles share a desktop row",
  !!obsessionsDesktop &&
    !!recentDesktop &&
    Math.abs(obsessionsDesktop.y - recentDesktop.y) <= 4 &&
    obsessionsDesktop.x < recentDesktop.x,
);
await page.setViewportSize({ width: 390, height: 844 });
const obsessionsMobile = await obsessionsTitle.boundingBox();
const recentMobile = await recentTitle.boundingBox();
check(
  "obsessions and recent scrobbles stack on mobile",
  !!obsessionsMobile && !!recentMobile && recentMobile.y > obsessionsMobile.y,
);
await page.setViewportSize({ width: 1280, height: 900 });

// Recommendations + friends pages load
await page.goto(`${WEB}/recommendations`, { waitUntil: "networkidle" });
await page.getByText("audra-v2").first().waitFor({ timeout: 10000 }).catch(() => {});
check("recommendations loads", await page.getByText("audra-v2").first().isVisible());
await page.goto(`${WEB}/friends`, { waitUntil: "networkidle" });
check("friends loads", await page.getByRole("tab", { name: /followers/i }).isVisible());

// Import toggle group + settings fields
await page.goto(`${WEB}/import`, { waitUntil: "networkidle" });
check("import toggle group", (await page.getByRole("group", { name: /import source/i }).count()) > 0);
await page.goto(`${WEB}/settings`, { waitUntil: "networkidle" });
check("settings fields", (await page.getByText("Normalization rules").count()) > 0);

// Appearance controls
check("appearance card present", (await page.getByText("Content position on large screens").count()) > 0);
await page.getByRole("button", { name: "Align right" }).click();
check(
  "alignment setting applies",
  await page.evaluate(() => document.documentElement.dataset.align === "right"),
);
const transparency = page.getByLabel("Card transparency");
await transparency.focus();
for (let i = 0; i < 5; i++) await transparency.press("ArrowRight");
check(
  "appearance settings survive reload",
  await page
    .waitForFunction(
      () => {
        try {
          const settings = JSON.parse(localStorage.getItem("resonance.appearance.v1") || "{}");
          return settings.align === "right" && settings.cardTransparency === 25;
        } catch {
          return false;
        }
      },
      null,
      { timeout: 10000 },
    )
    .then(() => true)
    .catch(() => false),
);
await page.reload({ waitUntil: "networkidle" });
check(
  "appearance settings restore after reload",
  await page
    .waitForFunction(
      () => {
        try {
          const settings = JSON.parse(localStorage.getItem("resonance.appearance.v1") || "{}");
          const slider = document.getElementById("card-transparency");
          return (
            settings.align === "right" &&
            settings.cardTransparency === 25 &&
            document.documentElement.dataset.align === "right" &&
            slider?.value === "25"
          );
        } catch {
          return false;
        }
      },
      null,
      { timeout: 10000 },
    )
    .then(() => true)
    .catch(() => false),
);
await page.getByRole("button", { name: "Align center" }).click();
check(
  "center mode has symmetric margins",
  await page.evaluate(() => {
    const el = document.getElementById("content-column");
    if (!el) return false;
    const cs = getComputedStyle(el);
    return cs.marginLeft === cs.marginRight && cs.marginLeft !== "0px";
  }),
);
await page.getByRole("button", { name: "Align left" }).click();
check(
  "left mode pins the column clear of the rail",
  await page.evaluate(() => {
    const el = document.getElementById("content-column");
    const rail = document.querySelector("aside");
    if (!el || !rail) return false;
    const cs = getComputedStyle(el);
    const r = el.getBoundingClientRect();
    const railR = rail.getBoundingClientRect();
    // Pinned left (no auto margin) and starting clear of the fixed rail.
    return cs.marginLeft === "0px" && r.left >= railR.right - 1;
  }),
);
await page.getByRole("button", { name: "Align center" }).click();
await page.getByLabel("Typeface").fill("!!!bad???");
await page.getByRole("button", { name: "Apply" }).first().click();
check("invalid font rejected", (await page.getByText(/letters, numbers and spaces only/i).count()) > 0);
await page.getByLabel("Typeface").fill("NotARealFontXYZ123");
await page.getByRole("button", { name: "Apply" }).first().click();
check(
  "unknown font rejected after load check",
  await page.getByText(/couldn.t load/i).first().waitFor({ timeout: 30000 }).then(() => true).catch(() => false),
);
await page.getByLabel("Typeface").fill("Inter");
await page.getByRole("button", { name: "Apply" }).first().click();
check(
  "font loads via coollabs proxy",
  await page
    .waitForFunction(
      () => {
        const el = document.getElementById("resonance-custom-font");
        return !!el && el.href.includes("api.fonts.coollabs.io");
      },
      null,
      { timeout: 30000 },
    )
    .then(() => true)
    .catch(() => false),
);
// The commit (and body text) only lands after real load verification.
check(
  "applied font reaches body text",
  await page
    .waitForFunction(() => getComputedStyle(document.body).fontFamily.includes("Inter"), null, {
      timeout: 30000,
    })
    .then(() => true)
    .catch(() => false),
);
// Provider toggle re-points the stylesheet at Google Fonts. Poll the full
// end state (persisted setting + live stylesheet + user-visible note) so a
// slow paint under headless load can't flake the check.
await page.getByRole("button", { name: "Font provider Google" }).click();
check(
  "provider switch re-points to google",
  await page
    .waitForFunction(
      () => {
        try {
          const s = JSON.parse(localStorage.getItem("resonance.appearance.v1") || "{}");
          const el = document.getElementById("resonance-custom-font");
          const note = [...document.querySelectorAll("p")].some((p) =>
            /now loads from Google Fonts/i.test(p.textContent || ""),
          );
          return (
            s.fontProvider === "google" &&
            !!el &&
            el.href.includes("fonts.googleapis.com") &&
            note
          );
        } catch {
          return false;
        }
      },
      null,
      { timeout: 60000 },
    )
    .then(() => true)
    .catch(() => false),
);
check(
  "font still applied after provider switch",
  await page.evaluate(() => getComputedStyle(document.body).fontFamily.includes("Inter")),
);
await page.getByRole("button", { name: "Font provider Coollabs" }).click();
await page
  .getByText(/now loads from the Coollabs proxy/i)
  .first()
  .waitFor({ timeout: 30000 })
  .catch(() => {});
await page.getByRole("button", { name: "Default" }).click();
await page.getByLabel("Backdrop image or video").fill("notaurl");
await page.getByRole("button", { name: "Set URL" }).click();
check("invalid backdrop rejected", (await page.getByText(/https:\/\/ image or video URL/i).count()) > 0);
await page.getByLabel("Backdrop image or video").fill("https://example.com/bg.mp4");
await page.getByRole("button", { name: "Set URL" }).click();
check(
  "video backdrop renders seamless loop pair",
  await page.evaluate(
    () =>
      document.querySelectorAll('div[aria-hidden="true"] video').length === 2 &&
      ![...document.querySelectorAll('div[aria-hidden="true"] video')].some((v) =>
        v.hasAttribute("loop"),
      ),
  ),
);
// A real video must actually play (not freeze on frame 0). MDN's flower
// clip: small, openly licensed, VP9/WebM so every headless build decodes it.
await page.getByLabel("Backdrop image or video").fill(
  "https://interactive-examples.mdn.mozilla.net/media/cc0-videos/flower.webm",
);
await page.getByRole("button", { name: "Set URL" }).click();
check(
  "backdrop video plays without freezing",
  await page
    .waitForFunction(
      () => {
        const vs = [...document.querySelectorAll('div[aria-hidden="true"] video')];
        return vs.some((v) => !v.paused && v.readyState >= 2 && v.currentTime > 0.25);
      },
      null,
      { timeout: 25000 },
    )
    .then(() => true)
    .catch(() => false),
);
const stalledLeaderTriggered = await page.evaluate(() => {
  const videos = [...document.querySelectorAll('div[aria-hidden="true"] video')];
  const leader = videos.find((video) => getComputedStyle(video).opacity === "1");
  if (!leader || leader.paused) return false;
  leader.pause();
  leader.dispatchEvent(new Event("waiting"));
  return true;
});
check(
  "stalled backdrop hands off to its ready player",
  stalledLeaderTriggered &&
    (await page
      .waitForFunction(
        () =>
          [...document.querySelectorAll('div[aria-hidden="true"] video')].some(
            (video) => !video.paused && video.readyState >= 2 && video.currentTime > 0.25,
          ),
        null,
        { timeout: 5000 },
      )
      .then(() => true)
      .catch(() => false)),
);
await page.getByLabel("Backdrop image or video").fill("https://example.com/bg.jpg");
await page.getByRole("button", { name: "Set URL" }).click();
check(
  "translucent surfaces show the backdrop",
  await page.evaluate(() => {
    const card = document.querySelector('[data-slot="card"]');
    if (!card) return false;
    const bg = getComputedStyle(card).backgroundColor;
    const m = bg.match(/[\d.]+/g);
    if (!m || m.length < 4) return false;
    const alpha = Number(m[3]);
    return alpha > 0 && alpha < 1;
  }),
);
check(
  "image backdrop renders an img element",
  await page.evaluate(
    () => !!document.querySelector('div[aria-hidden="true"] img[src*="example.com/bg.jpg"]'),
  ),
);

// Mobile viewport: no horizontal overflow, bottom tab bar reachable
await page.setViewportSize({ width: 375, height: 812 });
for (const route of ["/dashboard", "/history", "/settings"]) {
  await page.goto(`${WEB}${route}`, { waitUntil: "networkidle" });
  check(
    `mobile no overflow ${route}`,
    await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth + 1),
  );
}
check(
  "mobile bottom tab bar visible",
  await page.evaluate(() => {
    const nav = document.querySelector("nav.fixed.bottom-0");
    if (!nav) return false;
    const r = nav.getBoundingClientRect();
    return r.width > 0 && r.bottom <= window.innerHeight + 1 && r.bottom > 0;
  }),
);

console.log(`console errors: ${errors.length}`);
errors.slice(0, 10).forEach((e) => console.log("  !", e.slice(0, 200)));
await browser.close();
if (errors.length > 0) failed += errors.length;
process.exitCode = failed > 0 ? 1 : 0;
