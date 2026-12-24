# House style: a calm afternoon in pixels

The one look shared by ramyaai.tech, the ramharness desktop app, the VS Code extension and the terminal
UI. Read this before you change any UI. The same text lives in the website repo as `DESIGN.md`, so
keep both copies in step.

## The feeling

A quiet summer afternoon, drawn in pixels. It is unhurried, warm and a little cute, never loud.
Think bone-white paper, ink, moss and the sea, with a sunset at the end of the day. It must look like
the product of a company, not like a hobby project: one plain typeface, clear hierarchy, room, and
nothing decorative that does not help. Pixel art is the *signature*: the mark, the brand word and one
scene. It is not a game skin.

Rules that follow from this:

1. **Calm first.** One accent (moss). No gradients on chrome, no glows, no neon, no rainbow. If a
   screen feels busy, remove things before restyling them.
2. **Pixels are the signature.** Pixel type is for the brand word only (the website's home page may set
   one hero line in it). Titles, labels, text and inputs are in the text font. One scene per view at most.
3. **Paper and ink.** Light surfaces are warm bone, not white; dark surfaces are night moss, not
   black or grey. Text is ink, never pure #000 or #fff on large areas.
4. **Crisp, not puffy.** Corners are small (12px at most) or stepped, and there are no pill shapes
   (`999px`). Hairlines and faint shadows everywhere; no hard drops.
5. **Colour carries meaning, never alone.** Red = removed or failed, green = added or done,
   yellow = needs you, sea = code and links. Every state also has a word or a symbol.
6. **Motion is slow and optional.** Short travel, nothing that
   loops in the user's eye line except a tiny spinner. Everything honours reduced motion.
7. **Words are plain.** Short sentences, sentence case, no hype, no emoji. Wording comes from the
   READMEs.

## Palette

| Token | Light | Dark | Use |
|---|---|---|---|
| paper / bg | `#f6f5ee` | `#0e120d` (night moss) | page |
| paper-2 / raised | `#eeede3`, `#fbfaf4` | `#121810`, `#182016` | sidebars, cards |
| line | `#d9dccd` (desktop: ink at 10%) | `#2c3828` (desktop: bone at 8%) | borders |
| ink | `#0e120d` | `#f1f0e6` | text |
| muted / faint | `#566151` / `#8a9384` | `#a8b3a3` / `#6f786b` | secondary text |
| **moss (accent)** | `#5fbf4a` fill, `#2f7a33` deep, `#4fae3c` text | `#8fdc6a` | primary buttons, on-states, the active marker |
| moss-pale (accent-soft) | `#e3f0dc` | moss at 11% | user message, selected row |
| sea | `#2f8fd0`, deep `#1f5f8f` | `#7fd3ff` | code, links, focus ring |
| spark | `#f2d36b` | `#f2d36b` | "needs you", fireflies, sun |
| red | `#d9573a` (text `#c0432e`) | `#f0937e` | removed, failed |

Text on a moss fill is ink (`#0e120d`), never white.

## Type

| Role | Font | Where |
|---|---|---|
| Text | Inter (variable), 400/500/600 | everything people read. Titles are 600 with tight tracking (-0.02em) |
| Brand | Pixelify Sans 600 | the brand word, and one line of the website's home hero |
| Mono | the platform mono (Cascadia, Consolas, VS Code's editor font) | code, paths, diffs |

Fonts ship with the app (`@fontsource*`, or `media/fonts` in the extension), never from a CDN.

## Shape and depth

- **Website:** hairline panels, plain buttons with small corners, no drops, no dark bands.
- **Desktop:** quieter, because people work in it all day. Radii are `--r-xs 4px`, `--r-sm 6px`,
  `--r 8px`, `--r-lg 10px`, `--r-xl 12px`; nothing is rounder. Lines are hairlines (`--line`).
  Only things that float have a shadow (`--shadow`, `--shadow-pop`), and it is soft and faint.
- **VS Code:** the user's message carries a 3px moss bar on the left.
- **Rows in the desktop app** are neutral: `--hover` under the pointer, `--press` for the open one.
  Moss is for the primary button, switches that are on, and ticks.

## The scenes

`world.ts` (website `components/pixel/world.ts`, desktop `src/lib/world.ts`) draws the pixel
worlds on a canvas at `CELL = 4`, with `image-rendering: pixelated`:

- **DayScene**: an afternoon of sky, hills and drifting clouds. Light theme.
- **DuskScene**: the sunset, with a house and fireflies that gather towards the pointer. Dark
  theme and the website's closing band. People love this one; keep it.
- **LeafField** (website only): leaves that drift, and can morph into a shape (`SHAPES`).

Use a scene as the land at the foot of an empty chat or a page: its sky fades into the page. Never behind text
people read, and never more than one per view. A scene draws a still frame when reduced motion is
on and pauses while the page is hidden.

## The mark

The pixel moss sprout (`docs/brand/mark-pixel.svg`, `desktop/src/assets/mark-pixel.svg`,
`ide/vscode/media/mark-pixel.svg`, website `public/brand/`; screenshots in `public/shots/`). Always render it with
`image-rendering: pixelated` at whole-pixel sizes. Do not recolour or outline it.

## Per surface

**Website (ramyaai.tech).** It is the company's site: products (ramharness, raminfer), Download, Security,
Changelog, Company, Contact. Styles live in `app/(site)/pixel.css`, building blocks in `components/pixel/`
(`chrome.tsx`: nav, `PageTop`, `PageHero`, footer; `tour.tsx`: `AppShot`, `Tour`; `get-app.tsx`: the download
button for the visitor's system; `content.ts`: facts, releases and links). Features are shown, not boxed: a `Tour`
row is one idea beside one readable screenshot. Headings may run in two tones (`.px-soft`). One moss button per
view. Product pictures are real screenshots of real runs, never invented UI.

**Desktop app (Tauri).** All colour, type and shape come from `desktop/src/styles/tokens.css`; the
other files there are one per area (`base`, `shell`, `chat`, `composer`, `pages`). Don't hard-code
colours or radii in components. The one exception is OpenAI's sign-in button, which may only be black
or white. Pixel type is for the brand word only. The message box holds everything that belongs to a message:
folder, mode, model. A new chat shows `<Scene />` at its foot. One moss primary action per view.

**VS Code extension.** The webview follows the user's VS Code theme (`--vscode-*` variables) for
surfaces and text, and adds only `--rh-accent` (moss) and `--rh-soft`: the user-message marker, the
tool ticks, the primary button and the file chip. Pixel type is for the start screen's title. One
message box holds everything that belongs to a message; what needs a yes is a card above it, and
while one is open its button is the only moss one. It must look at home in any VS Code theme.

**Terminal UI (`ramharness chat`).** Truecolour, from `engine/crates/ram-cli/src/chat/style.rs`.
Moss is the accent (brand word, tool bullets, selection), sea marks code, night moss draws the
rules, and the welcome bar runs light moss → moss → sea. The spinner is one pixel walking a 2x2
square (`▖ ▘ ▝ ▗`). `NO_COLOR` turns everything off. See Design.md for the layout.

## Checklist before you ship UI

- [ ] Uses tokens, with no new hard-coded colours or radii.
- [ ] One accent, and the screen is calm at a glance.
- [ ] Light and dark both checked, with a screenshot of each.
- [ ] Reduced motion checked (static scene, no looping animation).
- [ ] Every coloured state also has a word or a symbol.
- [ ] Text contrast is at least 4.5:1 (no text under 11px).
- [ ] Any mock-up or screenshot is a real render of the real product.
