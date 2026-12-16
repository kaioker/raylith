// Builds raylithd with Go and places it where Tauri's externalBin expects it:
//   src-tauri/binaries/raylithd-<rust target triple>[.exe]
// Usage: npm run daemon            (this machine)
//        npm run daemon -- all     (every desktop target, for release builds)
import { execFileSync } from 'node:child_process';
import { mkdirSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const daemonDir = join(here, '..', '..', 'daemon');
const outDir = join(here, '..', 'src-tauri', 'binaries');
mkdirSync(outDir, { recursive: true });

const targets = {
  'aarch64-apple-darwin': ['darwin', 'arm64'],
  'x86_64-apple-darwin': ['darwin', 'amd64'],
  'x86_64-unknown-linux-gnu': ['linux', 'amd64'],
  'aarch64-unknown-linux-gnu': ['linux', 'arm64'],
  'x86_64-pc-windows-msvc': ['windows', 'amd64'],
  'aarch64-pc-windows-msvc': ['windows', 'arm64'],
};

const host = execFileSync('rustc', ['-vV']).toString().match(/host: (\S+)/)[1];
const wanted = process.argv[2] === 'all' ? Object.keys(targets) : [host];

for (const triple of wanted) {
  const [goos, goarch] = targets[triple] ?? [];
  if (!goos) throw new Error(`no Go target known for ${triple}`);
  const out = join(outDir, `raylithd-${triple}${goos === 'windows' ? '.exe' : ''}`);
  execFileSync('go', ['build', '-trimpath', '-ldflags=-s -w', '-o', out, '.'], {
    cwd: daemonDir,
    env: { ...process.env, GOOS: goos, GOARCH: goarch, CGO_ENABLED: '0' },
    stdio: 'inherit',
  });
  console.log(`built ${out}`);
}
