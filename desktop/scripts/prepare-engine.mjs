// Copies the ramharness engine into src-tauri/binaries under the name Tauri
// expects for a bundled sidecar (ramharness-<target triple>[.exe]). The
// installer then puts it next to the app, where the app looks for it first.
// Uses engine/target/release when built, else engine/target/debug; with RAM_TARGET, the build for
// that triple.
import { execFileSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync, statSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const desktop = join(dirname(fileURLToPath(import.meta.url)), '..');
const engine = join(desktop, '..', 'engine', 'target', process.env.RAM_TARGET ?? '');
const ext = process.platform === 'win32' ? '.exe' : '';
const wantRelease = process.argv.includes('--release');

const host = process.env.RAM_TARGET || execFileSync('rustc', ['-vV'], { encoding: 'utf8' })
  .split('\n')
  .find((line) => line.startsWith('host:'))
  ?.slice(5)
  .trim();
if (!host) throw new Error('could not read the Rust host triple from `rustc -vV`');

const profiles = wantRelease ? ['release'] : ['release', 'debug'];
const source = profiles.map((p) => join(engine, p, `ramharness${ext}`)).find((p) => existsSync(p));
if (!source) {
  console.error(
    `No engine found in ${profiles.map((p) => join(engine, p)).join(' or ')}.\n` +
      'Build it first: cd engine && cargo build --release --package ramharness-cli',
  );
  process.exit(1);
}

const target = join(desktop, 'src-tauri', 'binaries', `ramharness-${host}${ext}`);
mkdirSync(dirname(target), { recursive: true });
copyFileSync(source, target);
const mb = (statSync(target).size / 1024 / 1024).toFixed(1);
console.log(`engine: ${source} -> ${target} (${mb} MB)`);
