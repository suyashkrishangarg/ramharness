# ADR 0062: Using a ChatGPT plan

Status: Accepted, 22 December 2026.

## Context

People asked to use the plans they already pay for (ChatGPT, Claude, Google) in place of an API key.
We read what each company allows, on 22 December 2026:

- **OpenAI** offers this to open-source programs that run on the user's own computer, without a
  secret or an approval step ([documentation](https://developers.openai.com/siwc/token-sharing-open-source)).
- **Anthropic** does not permit other products to offer a claude.ai login or to route requests
  through a Claude plan ([legal and compliance](https://code.claude.com/docs/en/legal-and-compliance)).
- **Google** prohibits using Antigravity's sign-in in other tools
  ([terms](https://antigravity.google/terms)). It allows running the unmodified Antigravity program
  from another one.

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
  (effort, verbosity, parallel tools). The model's sealed thinking is kept with its tool calls and
  goes back only to the same model.
- **Limits and refusals** are said in plain words with the address where a person changes them. We
  never change to another way of paying by ourselves.
- **Claude and Google plans** are not offered as a sign-in. Their API keys work as before (Anthropic's
  through a provider you add).
- **The `chat` profile** now uses the same client as everything else, so model settings, model
  changes and retry notices work there too.

## Consequences

Several accounts can be signed in, one in use at a time. The black (or, on dark, white) sign-in
button is OpenAI's own and an exception to the house style. The flow is a preview at OpenAI and may
change; its limits are listed in the module's documentation.
