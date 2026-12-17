# ADR 0028 — Images: `view_image`

**Version:** 1.0
**Date:** 17 December 2026
**Status:** Accepted (owner direction: every Claude Code feature, and better)
**Owner:** Suyash

## Context

Claude Code shows the model images: a pasted screenshot, or an image file it reads. Codex has
a `view_image` tool. Until now, ramharness messages were text only.

Two constraints shaped the design:

- **The log rule.** What the model sees must be logged, so that `--resume` sends exactly the
  same thing (ADR 0021).
- **Text-only models.** A model that takes no images fails the whole request when one is sent.

## Decision

- **Messages carry images.**
  - `TurnMessage.images` and `ChatMessage.images` hold `data:` URLs.
  - On the wire, a user message with images becomes OpenAI content parts: one `text` part and
    one `image_url` part per image.
- **A note carries the image.**
  - `TurnEvent::Note` (`context.note`) has an optional `images` list. The history rebuild reads
    it back.
  - The event log already moves large payloads into the session's BLAKE3 blob store, so
    images need no storage of their own, and replay sends the same bytes.
- **The `view_image` tool** (`ram-agent::image`):
  - It is offered only to standard-profile sessions whose model takes images (see "Which
    models get it").
  - The loop answers the call itself.
  - **The path** must resolve inside the workspace. A path outside it is refused.
  - **The policy check.** The call goes through the permission policy as a read of that
    file, so a settings rule `Read(...)` covers it; `Read` maps to `view_image` as well.
  - **The file** must be PNG, JPEG, GIF or WebP, judged by its bytes and not its extension,
    and at most 5 MB.
  - **The tool result** is one line, for example
    `Showing chart.png (image/png, 1 KB); the picture follows.` After the step's results, one
    logged note brings the step's images, as `[view_image] chart.png`.
- **Which models get it.**
  - The model's name decides (`image::sees_images`). A name with a `vl`, `vision`, `omni` or
    `multimodal` part, or one starting with `gemini`, `gpt-4o`, `gpt-4.1`, `gpt-5`, `claude`,
    `llava` or `pixtral`, takes images.
  - `--vision` on `run` and `serve` offers the tool to any model.
  - A wrong guess costs one failed request, and only after the model chose to look at an
    image.
- **Summaries.** The summarizer is not sent the pictures. Its input says where images were
  shown, and older images go away with the messages that a summary replaces.

## Not done here

- **Images in the prompt** came later the same day, as `@path` mentions (`ram-agent::mention`):
  - `@shot.png` attaches the picture, and `@src/a.rs` inlines the text;
  - both arrive as logged notes after the prompt and are checked by the policy as reads;
  - test `mentioned_files_come_with_the_prompt_and_replay_identically`;
  - live on Super VL, `@geo.py` was answered with no tool call.

  Pasting into a client still needs the actor's prompt API to carry attachments.
- **Resizing** large images before sending them.
- **Images in tool results** from MCP servers.
- **A per-model capability table.** For now, `--vision` covers models whose names say nothing.

## Verification

- **Unit tests:**
  - content sniffing and data URLs;
  - the model-name rule, with Super VL, Nano Omni, Qwen 2.5 VL, Gemini, GPT-4o and Llama
    Vision in, and Bolt, Qwen 4, DeepSeek and a name containing `vl` inside a word out;
  - the wire shape;
  - `Read(...)` rules covering `view_image`.
- **Loop test** (`a_viewed_image_reaches_the_model_and_replays_identically`):
  - the next request carries the picture;
  - a path outside the workspace is refused;
  - the rebuilt history equals the live messages, images included.
- **Live** on NIM Super VL with a 120×60 PNG that is red on the left and blue on the right:
  - the model called `glob` and then `view_image`;
  - the note was logged with the data URL;
  - the model answered "red on the left and blue on the right", using 10 403 tokens in
    3 calls.
