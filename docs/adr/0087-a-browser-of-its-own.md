# ADR 0087: A browser of its own

Status: Accepted, 26 December 2026.

## Context

ramharness could search the web and read pages. It could not do an errand: compare what a shop asks today, pick a flight
for a date, fill a cart. Shops and travel sites answer a plain request with 403 or 503, and what a search knows is days
old. The Playwright connector needs Node.js and a download, sends about twenty tool schemas, and starts empty each time.
The owner asked for a browser that is good at this, without ego lite (ADR 0054).

## Decision

**A `browser` tool** (`ram-server/src/browser/`), for the main agent, when Chrome, Edge, Brave or Chromium is installed.

- **The user's browser program, a profile of our own** (`~/.ramharness/browser`), in a window that can be seen. Nothing of
  the user's daily browser is read. A sign-in made there lasts. Without a screen it runs without a window.
  `RAMHARNESS_BROWSER` is `off`, `headless` or a path.
- **A pipe, never a port.** The browser takes its orders from this process only. A debugging port could be used by any
  program on the computer, and by a command of the agent. When ramharness ends, so does the browser.
- **Text, not pictures.** A script in a world of its own, which the page cannot see, writes the page as lines. What can
  be used has a number that lives as long as the element. A picture (`look`) is there for models that see.
- **Few tokens.** One tool, listed and loaded when needed. After an action only the new lines come back. A site's menus are
  left out from the second page on. Several fields are filled in one call.
- **Real clicks and keys**, after a check that nothing lies over the button.

**What a yes covers**

| | asked |
|---|---|
| a page `web_search` found: reading | no |
| any other site, and acting on a site | once per site and chat, by the permission policy; rules: `browser(domain:example.com)` |
| a page that led to another site | its text is held back until that site is allowed |
| a button that sends, publishes, uploads or deletes | each time, except with full access |
| a button that orders, pays or books | each time, in every mode, with what, from whom, to where and the total, beside the page's own words on the total |
| passwords, codes, cards | typed by the user in the window (`hand_over`); the tool refuses such fields and never reads them |

Which buttons order is judged by their words in several languages. That can miss one. So the model is also told to
name the order, and a card number, which nearly every payment needs, can only come from the user.

With nobody to answer (a script), nothing is ordered: the reply says what is ready.

**No tricks.** The browser says what it is. A captcha is handed to the user, not solved. A site that refuses is left.

## Limits

- Parts of a page from another site (many payment forms) cannot be read or used; the user fills them in.
- Two ramharness programs at the same time have a profile each; only the first has the sign-ins.

## Verification

Unit tests for sites, buttons, what is free and what is shown; a live test (`live_a_small_shop`, run by hand) against a
real Chrome with a page of its own: reading, clicking, typing, a refused password field, a list, a message box, an order
without a yes, a new tab.
