# ADR 0078: Programs from winget in the sandbox

Status: Accepted, 25 December 2026. The owner approved widening the sandbox for this.

## Context

winget unpacks portable programs, ffmpeg among them, into a folder of the person's own
(`%LOCALAPPDATA%\Microsoft\WinGet\Packages`). The sandbox shows commands the folders on `PATH` that hold a known developer tool, and
no others. So a person who had ffmpeg installed was told by the agent that it was missing.

## Decision

Folders on `PATH` that lie inside a winget package can be read and run by commands in the sandbox. When winget's folder of links is on
`PATH`, the packages its links lead to count too. A link that leads out of the packages does not.

Commands cannot change these folders. The folder of all packages, and packages that are not on `PATH`, stay closed.
`RAMHARNESS_SANDBOX_TOOLCHAINS=0` turns this off with the other tool folders.

## Limits

Programs in other folders of the person, such as those Scoop keeps, are not covered.
