// Update check for the extension (ADR 0055). The extension is not on a
// marketplace yet, so VS Code cannot update it: once a day it asks GitHub
// which release is newest (where releases/latest redirects, which needs no
// token), and when that is newer than this extension it offers to install the
// release's .vsix, after checking it against the release's SHA256SUMS.txt.
// `ramharness.checkForUpdates: false` turns it off.

import { createHash } from 'node:crypto';

export const REPO_URL = 'https://github.com/suyashkrishangarg/ramharness';
const DAY_MS = 24 * 60 * 60 * 1000;

/** The tag a `releases/latest` redirect points at. */
export function tagFromLocation(location: string | null | undefined): string | null {
  if (!location) return null;
  const match = /\/releases\/tag\/([^/?#]+)\/?(?:[?#].*)?$/.exec(location);
  return match ? decodeURIComponent(match[1]) : null;
}

/** `[major, minor, patch]` of `v1.2.3` or `1.2.3`; null for anything else (pre-releases included). */
export function parseVersion(text: string): [number, number, number] | null {
  const match = /^v?(\d+)\.(\d+)\.(\d+)$/.exec(text.trim());
  return match ? [Number(match[1]), Number(match[2]), Number(match[3])] : null;
}

export function isNewer(latest: string, current: string): boolean {
  const a = parseVersion(latest);
  const b = parseVersion(current);
  if (!a || !b) return false;
  for (let i = 0; i < 3; i++) if (a[i] !== b[i]) return a[i] > b[i];
  return false;
}

/** Whether a day has passed since the last check. */
export function due(lastCheck: number | undefined, now: number): boolean {
  return lastCheck === undefined || now - lastCheck >= DAY_MS || now < lastCheck;
}

/** The hash `SHA256SUMS.txt` gives for `name`. */
export function sumFor(sums: string, name: string): string | null {
  for (const line of sums.split(/\r?\n/)) {
    const match = /^([0-9a-fA-F]{64}) [ *]?(.+)$/.exec(line.trim());
    if (match && match[2] === name) return match[1].toLowerCase();
  }
  return null;
}

export function sha256(bytes: Uint8Array): string {
  return createHash('sha256').update(bytes).digest('hex');
}

export async function latestTag(repo = REPO_URL, timeoutMs = 5000): Promise<string | null> {
  const response = await fetch(`${repo}/releases/latest`, {
    redirect: 'manual',
    signal: AbortSignal.timeout(timeoutMs),
    headers: { 'user-agent': 'ramharness-vscode' },
  });
  return tagFromLocation(response.headers.get('location'));
}

/** Downloads the release's .vsix and returns it once its checksum matches. */
export async function downloadVsix(tag: string, repo = REPO_URL): Promise<{ name: string; bytes: Uint8Array }> {
  const version = tag.replace(/^v/, '');
  const name = `ramharness-${version}.vsix`;
  const base = `${repo}/releases/download/${tag}`;
  const get = async (url: string) => {
    const response = await fetch(url, { signal: AbortSignal.timeout(120_000), headers: { 'user-agent': 'ramharness-vscode' } });
    if (!response.ok) throw new Error(`${url}: ${response.status}`);
    return new Uint8Array(await response.arrayBuffer());
  };
  const [bytes, sums] = await Promise.all([get(`${base}/${name}`), get(`${base}/SHA256SUMS.txt`)]);
  const want = sumFor(new TextDecoder().decode(sums), name);
  if (!want) throw new Error(`SHA256SUMS.txt of ${tag} does not list ${name}`);
  const got = sha256(bytes);
  if (got !== want) throw new Error(`${name} does not match its checksum; it was not installed`);
  return { name, bytes };
}
