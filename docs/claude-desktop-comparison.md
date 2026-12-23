# ramharness desktop beside Claude desktop

**Looked at:** 23 December 2026. Claude desktop 39161.7 and ramharness 0.4.2, on the same Windows 11
computer, light and dark. Every menu, page and settings page of both was opened. In ramharness, one real task ran on a
ChatGPT plan (GPT-6 Luna): run the tests of a small folder, fix what fails, explain in a table. No
task was sent in Claude desktop, so the parts about a running chat are about ramharness alone.

The older [parity audit](parity-audit.md) asks "does the feature exist?". This one asks "is it easy
to find and pleasant to use?", and that is where most of the gap is.

**Done since:** the tables below describe 0.4.2. Everything marked 1 is in v0.4.3, with the Plugins
page, the grouped search and the notification switches. v0.4.4 adds kinds and key hints in Search,
"Pick up" on a new chat, shortcuts that can be changed, a rule editor, tidying old chats, starting
with the computer, several keys for one provider, and a pass over every page with an accessibility
checker. After v0.4.4, the Library shows what each page, drawing, diagram and document looks
like. Approvals say what a call is for
and show the change itself. Code has three sets of colours (Settings, General). **No:** code in the Library (Files and
Changes have it), a drawing in the empty chat list (one scene per view), and the plan's usage beside
the account (OpenAI shows it; the model menu links there).

**Order of work:** 1 = first, 2 = next, 3 = later. "No" = we will not copy it, with the reason.

## What Claude desktop does that we mostly do not

1. **A second level opens beside the first.** The menu you came from stays in view.
2. **Menus are short.** Four to six rows. Rare things live on a page, not in a menu.
3. **One line of help, never cut off.** We cut text with "…" in the mode and folder menus.
4. **The button says the state in words**: a name and an effort. Ours prints codes ("High · 1.5° · +5").
5. **Every page has a search box, and an empty page says what to do next.**
6. **Settings use a label on the left and one small control on the right.**

## Model picker, effort and model settings

| | Claude desktop | ramharness 0.4.2 | Work |
|---|---|---|---|
| Button | Name and effort: "Haiku 5.5 Low" | "GPT-6.2 Sol High · 1.5° · +5": nobody can read it | 1 |
| Effort | One row; opens beside the menu | Replaces the menu, two steps deep, and is repeated in Model settings | 1 |
| Max effort | Always in the list | Last in a list that scrolls; missing or wrong when the model list has not been read yet | 1 |
| Levels | One line that explains effort; one level marked as recommended | A sentence under each level, no recommendation | 1 |
| Models in the menu | Four, with a grey tag, and number keys | Up to seven from any provider, no number keys | 1 |
| More models | A list beside the menu | A separate window. Good for 60 models, too heavy for "the other ChatGPT model" | 1 |
| Order in a list | By family, newest first | ChatGPT in OpenAI's order; ids shown under each name | 2 |
| Provider names | n/a | A server the user added shows its id in the menu ("test-bed") | 1 |
| Model settings | None | A 320px strip that scrolls; help wraps on the right, buttons wrap on two lines | 1 |
| Settings and models | Effort is kept per model | Temperature, top_k and seed chosen for one model follow to every other model | 1 |

## New chat

| | Claude desktop | ramharness 0.4.2 | Work |
|---|---|---|---|
| Under the box | Folder, where it runs, model | Folder, mode, model | Fine |
| Folder menu | Search, recent, open a folder | No search; long paths cut at the end, where the useful part is | 1 |
| Suggestions | Continue in a recent folder, connect GitHub | Three fixed lines | 2 |
| + menu | Four rows | Ten rows | 1 |
| Permission menu | Four modes, one full sentence each | Five modes, three of the sentences cut off | 1 |
| Model menu | Opens below the button | Opens upwards over the picture and the heading | 1 |

## A running chat (ramharness only)

| Seen | Work |
|---|---|
| The table header broke inside a word: "Functi / on", and code cells broke the same way | 1 |
| A small task left eight rows above the answer: Thought, Ran, Thought, Searched, Thought, Ran, Thought, Edited. When a turn is done they should fold into one | 1 |
| "0ms" and "7ms" beside steps say nothing. Show a time from one second up | 1 |
| "Worked for 2m 52s" counts the time it waited for the person to press Allow | 2 |
| The chat's name is the whole message until the first answer is done | 2 |
| Approval card: clear, keys shown, good | Fine |

## Sidebar and account menu

| | Claude desktop | ramharness 0.4.2 | Work |
|---|---|---|---|
| Rows | New, Search, Projects, Library, Scheduled, Plugins, More | New chat, Search, Library, Scheduled, Plugins | Fine |
| Pinned | Own section that folds | Own section | 3 |
| Usage | Ring beside the account, with the reset time | Only on the Usage page | 2, where the provider says it |
| Empty list | A small drawing and a sentence | One grey sentence | 3 |
| Help, feedback | In the account menu | Missing | 1 |

## Search (Ctrl K)

| | Claude desktop | ramharness 0.4.2 | Work |
|---|---|---|---|
| Kinds | Tabs: all, artifacts, sessions, code, projects, scheduled | One list; actions fill it before you type | 2 |
| Keys | Shown at the bottom | Not shown | 2 |

## Plugins, library, scheduled

| | Claude desktop | ramharness 0.4.2 | Work |
|---|---|---|---|
| Plugins | A page of its own: search, all, connectors, skills, one Add button | A tab inside the Settings window; connectors are somewhere else | 2 |
| Library | Recents, artifacts, code, scheduled on one page with search | Artifacts only; a preview can show raw text | 2 |
| Scheduled | Templates and "create with Claude" | Three ideas to start from | 3 |

## Settings

| | Claude desktop | ramharness 0.4.2 | Work |
|---|---|---|---|
| Search | Yes | No | 1 |
| Text size | One control | Five buttons that all say "Aa" | 1 |
| Notifications | A switch per event, and sound | One switch | 2 |
| Steps in a chat | Normal, focus, thinking, verbose | One switch, "Show tool details" | 1 |
| Code look | Theme, font, size | Follows the app | 3 |
| Start with the computer, keep it awake | Yes | No | 2 |
| Shortcuts | Can be changed | The quick question key can only be on or off | 3 |
| Tidy old chats | Archive after a time | By hand | 3 |

## What we will not copy

- **The looks.** Our colours, type, sprout and scenes stay; see [the house style](brand/house-style.md).
- **Cloud sessions, plans, billing, phone apps.** ramharness runs on your computer and has no account.
- **Hiding model settings.** Temperature and the rest matter with open models. They get a better
  place instead of being taken away.

## Where we are ahead

Any provider in one picker; every setting a provider takes; a rewind of files per turn; replies with
charts and forms in our own colours; permission modes that the sandbox enforces.
