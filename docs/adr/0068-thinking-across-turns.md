# ADR 0068: A model gets its thinking back in later turns too

Status: Accepted, 24 December 2026.

## Context

Since v0.4.11 a model gets its own thinking back in the later steps of the same turn. At the next message it was dropped.
DeepSeek refuses such a conversation when tools are in use (HTTP 400, "must be passed back"), so the second message of a chat
failed, and so did every one after it. We saw this with v0.4.15 and a stand-in server that has the same rule. Kimi says to send all
of it back; Z.ai says the same and that it raises cache hits. OpenCode has had the same error reported several times.

## Decision

- The thinking a step gets back within a turn now stays with it in later turns, and after a restart. `model.call` names it by
  field, model and length; the text is read from the `reasoning.delta` events before it, so the log does not hold it twice.
- The old limits stay: no thinking that was cut or went in circles, none over an eighth of the window, none from another
  model, and none from before cleared outputs or a summary.
- A provider that says the thinking is missing is asked again with an empty field on every reply that has none. From then on
  it always gets the field. One that refuses the field is asked without it, as before.

## Cost

A provider that reads earlier thinking also bills it. In return the start of the request stays the same, so a cache keeps
the whole conversation; before, it was lost from the first thought on. The chat templates of the Nemotron models drop
earlier thinking themselves.

## Evidence

Three messages in one chat, each a new process, against the strict stand-in: v0.4.15 failed at the second, now all three pass.
Not tried against DeepSeek itself.
