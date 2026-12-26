# ADR 0092: A model is asked once whether it takes pictures

Status: accepted (26 December 2026)

## Context

Whether a model takes pictures was read from its name: "vl", "vision", "omni" and a few known families. Of the nine models
tried at one provider on 26 December, seven see a picture and have a name that does not say so. They got no `view_image`, and a picture the user
sent was left out. A list of names is out of date with every new model, and the provider's own list did not say it either.

## Decision

- The name and the provider's list count first, as before. When both say nothing, the model gets one small picture, green on the left and
  yellow on the right, and is asked for the two colours. Only the right answer in the right order counts as seeing: a model without eyes
  tends to guess, and says red and blue.
- The answer is kept in `.ramharness/models-that-see.json` in the user's folder, by provider and model, so it is asked once.
- An answer of "no" is kept as well, also when the endpoint refuses the picture (HTTP 400, 415, 422). A busy or unreachable endpoint or a wrong key
  leaves it open, and the next turn asks again. It waits 20 seconds at most.
- `--vision` still turns pictures on without a question.
