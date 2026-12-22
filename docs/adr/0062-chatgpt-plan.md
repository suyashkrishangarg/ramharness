# ADR 0062: Using a ChatGPT plan

Status: Accepted, 22 December 2026.

## Context

People asked to use the plans they already pay for (ChatGPT, Claude, Google) in place of an API key.
We read what each company allows, on 22 December 2026:

- **OpenAI** offers this to open-source programs that run on the user's own computer, without a
  secret or an approval step, for people on ChatGPT Plus and Pro
  ([quickstart](https://developers.openai.com/siwc/quickstart),
  [documentation](https://developers.openai.com/siwc/token-sharing-open-source)).
- **Anthropic** does not permit other products to offer a claude.ai login or to route requests
  through a Claude plan ([legal and compliance](https://code.claude.com/docs/en/legal-and-compliance)).
- **Google** prohibits using Antigravity's sign-in in other tools
  ([terms](https://antigravity.google/terms)). It allows running the unmodified Antigravity program
  from another one. Apart from that, a pilot until 9 January 2027 lets Google AI Ultra plans pay in
  seven named programs, OpenCode among them. Google's page gives no way to apply, and says that use in
  a program not on its list breaks its terms
  ([eligible programs](https://aistudio.google.com/docs/google-ai-plan-in-other-apps)).

## Decision

- **ChatGPT** is a provider named `chatgpt`. Its place for a key is a sign-in, made in the browser by
  `ramharness chatgpt login` or **Continue with ChatGPT** in the app. It is OpenAI's documented flow:
  a client id of our own per account, PKCE, a loopback address, and an identity whose signature,
  issuer, audience and nonce are checked.
- **Tokens** are in `~/.ramharness/secrets/chatgpt.json`, which the file tools and the sandbox
  refuse. It is sealed to the Windows user with DPAPI, and readable only by its owner elsewhere. A
  refresh token works once, so a lock file lets one process renew it for all. No token is logged,
  printed or put in an address; the browser's address may hold an old identity as a hint, as the
  documentation says.
- **Requests** go to `https://api.openai.com/v1/responses`, the only address the plan pays for. The
  chat client keeps its retries, loop guard and progress events; `responses.rs` translates both
  ways. Tools are in a namespace, `store` is false, and only the settings the route takes are sent
  (effort, verbosity, parallel tools), with a `prompt_cache_key` that a conversation keeps. The model's sealed thinking is kept with its tool calls and
  goes back only to the same model.
- **A refused code** (`invalid_grant`) is followed by one fresh sign-in with the client id OpenAI gave,
  as its documentation asks. A second refusal ends the sign-in, and the message names the plans that
  work: OpenAI's answer gives no reason.
- **Limits and refusals** are said in plain words with the address where a person changes them. We
  never change to another way of paying by ourselves.
- **Claude and Google plans** are not offered as a sign-in. Their API keys work as before (Anthropic's
  through a provider you add). We do not run Claude Code or Antigravity as helpers (the owner's
  decision). If Google opens its pilot to more programs, ramharness should apply.
- **The `chat` profile** now uses the same client as everything else, so model settings, model
  changes and retry notices work there too.

## Consequences

Several accounts can be signed in, one in use at a time. The black (or, on dark, white) sign-in
button is OpenAI's own and an exception to the house style. The flow is a preview at OpenAI and may
change; its limits are listed in the module's documentation.
