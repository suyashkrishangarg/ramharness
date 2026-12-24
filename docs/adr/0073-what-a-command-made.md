# ADR 0073: What a command made, said in a line

Status: Accepted, 25 December 2026.

## Context

A script that writes a picture, a video or a 3D model prints what the model told it to print. Asked for a planter to print, Nemotron
3.5 Super wrote the STL file by hand and left the rim open. Its own check found 128 open edges, and the model took that for the right
number. In video tasks it spent steps on asking for the length and the sound of the file it had just made.

## Decision

When a command ends, the engine names the files of these kinds that it made or changed in the workspace, with the facts that decide
whether they can be used:

- STL: number of triangles, size, and whether the skin is closed.
- MP4 and MOV: length, picture size, sound or none.
- PNG, JPEG, GIF, WebP: size, and "one colour all over" when nothing is on it.
- HTML: the look of [ADR 0072](0072-a-look-at-a-page.md).

It takes no tool, no words in the prompt and no choice by the model. The files are read directly, in milliseconds. Only files that the
agent may read without a question are looked at.

## Limits

Up to four files after one command. More than four pictures or pages at once are a batch (the frames of a video, the output of a test
suite) and are left out. The walk sees 3,000 entries, three folders deep, and passes by `node_modules`, `target`, `dist`, virtual
environments and hidden folders.
