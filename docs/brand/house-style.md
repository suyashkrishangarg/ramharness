# House style: a calm afternoon in pixels

The one look shared by ramyaai.tech, the ramharness desktop app, the VS Code extension and the terminal
UI. Read this before you change any UI. The same text lives in the website repo as `DESIGN.md`, so
keep both copies in step.

## The feeling

A quiet summer afternoon, drawn in pixels. It is unhurried, warm and a little cute, never loud.
Think bone-white paper, ink, moss and the sea, with a sunset at the end of the day. Pixel art gives
the work its *details*: the mark, the labels, the corners, a scene. It is not a game skin. The work
itself (conversation, code, diffs) is set in plain, readable type.

Rules that follow from this:

1. **Calm first.** One accent (moss). No gradients on chrome, no glows, no neon, no rainbow. If a
   screen feels busy, remove things before restyling them.
2. **Pixels are seasoning.** Use pixel type for brand, headings and small labels only. Body text,
   code and inputs stay in the text and mono fonts. One scene per view at most.
3. **Paper and ink.** Light surfaces are warm bone, not white; dark surfaces are night moss, not
   black or grey. Text is ink, never pure #000 or #fff on large areas.
4. **Hard, not soft.** Shadows are short, hard offsets (pixel drops), not blurry. Corners are small
   (3–10px) or stepped. No pill shapes (`999px`).
5. **Colour carries meaning, never alone.** Red = removed or failed, green = added or done,
   yellow = needs you, sea = code and links. Every state also has a word or a symbol.
6. **Motion is slow and optional.** Stepped animations (`steps()`), short travel, nothing that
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
| Text | Space Grotesk 400/500/600 | everything people read |
| Pixel display | Pixelify Sans 600/700 | brand word, page titles, hero lines |
| Labels | Silkscreen 400, 9–12px, `letter-spacing: .06em`, uppercase | section labels, kickers, code-block heads, status |
| Mono | the platform mono (Cascadia, Consolas, VS Code's editor font) | code, paths, diffs |
| Terminal (website only) | VT323 | terminal mock-ups |

Fonts ship with the app (`@fontsource/*`, or `media/fonts` in the extension), never from a CDN.

## Shape and depth

- Radii (desktop names): `--r-xs 3px`, `--r-sm 4px`, `--r 6px`, `--r-lg 8px`, `--r-xl 10px`. Nothing rounder.
- Shadows: a hard drop, for example `0 2px 0 var(--accent-deep)` under a primary button, or
  `7px 8px 0 rgba(14,18,13,.14)` under a card on the website. Pressing a button removes the drop
  and moves it down 2px.
- The **active marker** is a 3px moss bar on the left (`box-shadow: inset 3px 0 0 var(--accent)`)
  on an accent-soft background: chat rows, palette rows, the user message in VS Code.
- Dashed lines mean "steps" or "optional" (tool step groups, starter prompts).
- Stepped pixel corners (clip-path or box-shadow notches) are for framed art: scenes and hero
  panels, not for every card.

## The scenes

`world.ts` (website `components/pixel/world.ts`, desktop `src/lib/world.ts`) draws the pixel
worlds on a canvas at `CELL = 4`, with `image-rendering: pixelated`:

- **DayScene**: an afternoon of sky, hills and drifting clouds. Light theme.
- **DuskScene**: the sunset, with a house and fireflies that gather towards the pointer. Dark
  theme and the website's closing band. People love this one; keep it.
- **LeafField**: leaves that drift, and can morph into a shape (`SHAPES`).

Use a scene for an empty or welcome state, or one framed panel on a page. Never behind text
people read, and never more than one per view. A scene draws a still frame when reduced motion is
on and pauses while the page is hidden.

## The mark

The pixel moss sprout (`docs/brand/mark-pixel.svg`, `desktop/src/assets/mark-pixel.svg`,
`ide/vscode/media/mark-pixel.svg`, website `public/brand/`; screenshots in `public/shots/`). Always render it with
`image-rendering: pixelated` at whole-pixel sizes. Do not recolour or outline it.

## Per surface

**Website (ramyaai.tech).** Styles live in `app/(site)/pixel.css`, building blocks in `components/pixel/` (`ui.tsx`: `Vista`, `VistaWindow`, `VistaTerm`; `tour.tsx`: `AppShot`, `Tour`; `shots.tsx`: one screenshot per surface). The home hero is centred words in the sky with the real app standing in the meadow (`data-wires="off"` keeps the telephone line off the text). Features are shown, not boxed: a `Tour` row is one idea beside one readable screenshot, and short points are open columns (`.px-open`: a rule, an icon, words). Light panels have a quiet edge (`--edge`); ink edges are for the nav, buttons and pictures. Labels are 11px or larger. Bone paper sections, with dark game-screen bands (`.px-dark`) for
contrast. Pixel kickers type themselves out, headings drop in word by word, and blocks reveal
with a dither. Hover = 2px lift plus a hard shadow. The sunset closes the page. Product pictures
are real screenshots of real runs, never invented UI.

**Desktop app (Tauri).** All colour, type and shape come from the tokens at the top of
`desktop/src/styles.css`. The "house style: pixel details" block at the end holds the pixel
touches. Don't hard-code colours or radii in components. The welcome and empty chat show
`<Scene />`. One moss primary action per view.

**VS Code extension.** The webview follows the user's VS Code theme (`--vscode-*` variables) for
surfaces and text, and adds only `--rh-accent` (moss) and `--rh-soft`. That covers the pixel
labels, the user-message marker, the tool marks, the Send button and the empty state with the
mark. It must look at home in any VS Code theme.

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
- [ ] Text contrast is at least 4.5:1 (labels in Silkscreen at least 9.5px).
- [ ] Any mock-up or screenshot is a real render of the real product.
