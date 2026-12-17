// Builds Raylith Editor and numbers the build, the same way as Reel.
//
// Version: vYY.WW.NN, the ISO year . ISO week of the year . build number that week.
// NN goes up on every successful build (no matter how small) and resets to 01 each new week.
// The last version is kept in ../VERSION (without the leading "v"), written only once the build
// has succeeded.
//
// Usage: npm run build:app              (installer for this OS: .dmg / .msi / .deb / .AppImage)
//        npm run build:app -- --debug   (debug build, still numbered)
//        npm run build:app -- <any other tauri build flags>
//
// Installers need semver, which has no leading zeros, so they get 26.51.2 for v26.51.02; the app
// itself shows the full version (RAYLITH_VERSION, compiled in).
import { execFileSync } from 'node:child_process';
import { readFileSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const app = join(here, '..');
const versionFile = join(app, '..', 'VERSION');

/** ISO 8601 week-numbering year and week for a date, in local time (like `date +%g.%V`). */
export function isoWeek(d = new Date()) {
  const t = new Date(d.getFullYear(), d.getMonth(), d.getDate());
  t.setDate(t.getDate() + 3 - ((t.getDay() + 6) % 7)); // the Thursday of this week decides the year
  const jan4 = new Date(t.getFullYear(), 0, 4);
  const week = 1 + Math.round(((t - jan4) / 86400000 - 3 + ((jan4.getDay() + 6) % 7)) / 7);
  return { year: t.getFullYear(), week };
}

/** The next version after `last` (VERSION's contents), for date `d`. */
export function nextVersion(last, d = new Date()) {
  const { year, week } = isoWeek(d);
  const yw = `${String(year % 100).padStart(2, '0')}.${String(week).padStart(2, '0')}`;
  const n = last?.startsWith(yw + '.') ? parseInt(last.slice(yw.length + 1), 10) + 1 : 1;
  return `${yw}.${String(n).padStart(2, '0')}`;
}

const semver = (v) => v.split('.').map((p) => String(parseInt(p, 10))).join('.');

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  let last = '';
  try {
    last = readFileSync(versionFile, 'utf8').trim();
  } catch {}
  const ver = nextVersion(last);
  const npm = process.platform === 'win32' ? 'npm.cmd' : 'npm';
  const npx = process.platform === 'win32' ? 'npx.cmd' : 'npx';
  const run = (cmd, args, env) => execFileSync(cmd, args, { cwd: app, stdio: 'inherit', env: { ...process.env, ...env }, shell: process.platform === 'win32' });

  console.log(`Building Raylith Editor v${ver}`);
  run(npm, ['run', 'daemon']);
  run(npx, ['tauri', 'build', '--config', JSON.stringify({ version: semver(ver) }), ...process.argv.slice(2)], { RAYLITH_VERSION: ver });
  writeFileSync(versionFile, ver + '\n');
  console.log(`Built Raylith Editor v${ver}`);
}
