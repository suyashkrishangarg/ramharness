---
title: Testing session/steer against a real server
author: Suyashkrishangarg
date: 2026-12-19
branch: main
cost: { minutes: 25 }
id: l-57804b60
scope: repo
status: active
src: agent
---

Server::handle("session/prompt") returns only when the turn ends (it returns the terminal summary), so a test that awaits it and then steers is steering an idle session. Worse, a model stub that holds its answer makes the await hang until the HTTP client gives up (about 15 minutes here). Run the prompt and the mid-turn call side by side with tokio::join!, poll the stub's request channel with try_recv plus a short sleep, and wrap the join in tokio::time::timeout. Separately: steering's last check before a turn ends must take the queue and close steering under one lock (Running::finish). A plain take() followed by dropping the guard leaves a window where session/steer says queued and nobody ever reads the message.
