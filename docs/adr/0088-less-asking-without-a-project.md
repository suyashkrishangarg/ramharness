# ADR 0088: Less asking without a project, and a door into the Linux sandbox

Status: Accepted, 26 December 2026. Both parts are the owner's decision.

## Context

Ten real uses (ADR 0085) showed two places where the sandbox was in the way of people who do not write code.

- In a chat without a folder, a small calculation asked "Run this command?". There is no project to protect there.
- On Linux each sandboxed command has a network of its own. A site the agent started could not be opened by the user.

## Decision

- **`serve --no-project`**: in workspace-write mode, commands run without a question if a sandbox holds them and they have
  no internet. The app passes it for its folder for such chats. It is never read from the folder: a file in a
  project must not switch questions off. Read-only mode, commands outside a sandbox, commands with the internet, connectors
  and new sites ask as before.
- **The door** (`ram-sandbox/src/door.rs`): while a sandboxed command listens on a port of 1024 or more, the same port is
  opened on this computer, on 127.0.0.1 only. Each connection is a short process that moves into the command's network
  (`setns`, as the owner of that network, without other rights) and carries bytes. It goes in only: the command reaches
  nothing new. A port that is taken stays with its owner.
- **Less than asked for, but working.** `--allow-network` on a Linux without slirp4netns and iptables made every command
  fail. Now commands run without the internet, and a notice says what is missing.

## Verification

Policy tests for each case of the first part, a test of the port table, and a live check in the isolated machine:
a server started in the sandbox answers at the same address outside.
