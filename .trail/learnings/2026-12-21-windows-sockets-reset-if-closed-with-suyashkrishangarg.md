---
title: Windows sockets reset if closed with unread input
author: Suyashkrishangarg
date: 2026-12-21
branch: main
id: l-1112de69
scope: repo
status: active
src: agent
touches:
  - "engine/crates/ram-sandbox/src/egress.rs#serve_absolute"
---

The egress parallel flake (absolute_form_requests_are_forwarded_as_origin_form, os error 10054) was not a test bug. On Windows, under load, the proxy's plain close after copying the upstream answer could turn into a reset, and the client lost an answer it had fully received. Every path that answers and then closes must call linger() (shutdown write, then drain briefly), as respond() already did. Reproduce with 4 parallel copies of the ram_sandbox test binary, --test-threads=32: about 2 in 100 failed before the fix, 0 in 200 after.
