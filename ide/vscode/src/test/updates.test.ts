import { test } from 'node:test';
import assert from 'node:assert/strict';
import { due, isNewer, parseVersion, sha256, sumFor, tagFromLocation } from '../updates';

test('the latest-release redirect names the tag', () => {
  assert.equal(tagFromLocation('https://github.com/o/r/releases/tag/v0.3.3'), 'v0.3.3');
  assert.equal(tagFromLocation('https://github.com/o/r/releases/tag/v0.3.3/'), 'v0.3.3');
  assert.equal(tagFromLocation('https://github.com/o/r/releases'), null);
  assert.equal(tagFromLocation(null), null);
});

test('only a newer release is offered', () => {
  assert.deepEqual(parseVersion('v1.20.3'), [1, 20, 3]);
  assert.equal(parseVersion('v1.2.3-beta'), null);
  assert.equal(isNewer('v0.3.3', '0.3.2'), true);
  assert.equal(isNewer('v0.10.0', '0.9.9'), true);
  assert.equal(isNewer('v0.3.2', '0.3.2'), false);
  assert.equal(isNewer('v0.3.1', '0.3.2'), false);
  assert.equal(isNewer('nightly', '0.3.2'), false);
});

test('the quiet check runs at most once a day', () => {
  const now = Date.UTC(2026, 11, 21);
  assert.equal(due(undefined, now), true);
  assert.equal(due(now - 60_000, now), false);
  assert.equal(due(now - 25 * 3600_000, now), true);
  assert.equal(due(now + 60_000, now), true, 'a clock set back does not stop checks');
});

test('the .vsix is checked against SHA256SUMS.txt', () => {
  const bytes = new TextEncoder().encode('vsix');
  const hash = sha256(bytes);
  const sums = `${'0'.repeat(64)}  ramharness-setup-x64.exe\n${hash.toUpperCase()}  ramharness-0.3.3.vsix\n`;
  assert.equal(sumFor(sums, 'ramharness-0.3.3.vsix'), hash);
  assert.equal(sumFor(sums, 'ramharness-0.3.4.vsix'), null);
});
