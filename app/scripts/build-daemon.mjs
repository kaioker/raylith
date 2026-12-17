// Builds raylithd with Go.
//
// 1. The local sidecar, where Tauri's externalBin expects it:
//      src-tauri/binaries/raylithd-<rust target triple>[.exe]
// 2. Gzipped builds for the machines Raylith installs onto over SSH (bundled as
//    app resources; the app unpacks one into <project>/.raylith on the host):
//      src-tauri/binaries/remote/raylithd-<goos>-<goarch>.gz
//
// Usage: npm run daemon            (sidecar for this machine + all remote builds)
//        npm run daemon -- all     (sidecars for every desktop target too, for release builds)
import { execFileSync } from 'node:child_process';
import { mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { gzipSync } from 'node:zlib';

const here = dirname(fileURLToPath(import.meta.url));
const daemonDir = join(here, '..', '..', 'daemon');
const outDir = join(here, '..', 'src-tauri', 'binaries');
const remoteDir = join(outDir, 'remote');
mkdirSync(remoteDir, { recursive: true });

const sidecars = {
  'aarch64-apple-darwin': ['darwin', 'arm64'],
  'x86_64-apple-darwin': ['darwin', 'amd64'],
  'x86_64-unknown-linux-gnu': ['linux', 'amd64'],
  'aarch64-unknown-linux-gnu': ['linux', 'arm64'],
  'x86_64-pc-windows-msvc': ['windows', 'amd64'],
  'aarch64-pc-windows-msvc': ['windows', 'arm64'],
};

// Must match remote_asset() in src-tauri/src/lib.rs.
const remotes = [
  ['linux', 'amd64'],
  ['linux', 'arm64'],
  ['darwin', 'amd64'],
  ['darwin', 'arm64'],
  ['freebsd', 'amd64'],
];

function build(goos, goarch, out) {
  execFileSync('go', ['build', '-trimpath', '-ldflags=-s -w', '-o', out, '.'], {
    cwd: daemonDir,
    env: { ...process.env, GOOS: goos, GOARCH: goarch, CGO_ENABLED: '0' },
    stdio: 'inherit',
  });
}

const host = execFileSync('rustc', ['-vV']).toString().match(/host: (\S+)/)[1];
for (const triple of process.argv[2] === 'all' ? Object.keys(sidecars) : [host]) {
  const [goos, goarch] = sidecars[triple] ?? [];
  if (!goos) throw new Error(`no Go target known for ${triple}`);
  const out = join(outDir, `raylithd-${triple}${goos === 'windows' ? '.exe' : ''}`);
  build(goos, goarch, out);
  console.log(`built ${out}`);
}

for (const [goos, goarch] of remotes) {
  const tmp = join(remoteDir, `raylithd-${goos}-${goarch}`);
  build(goos, goarch, tmp);
  // gzipSync writes mtime 0, so the same binary gives the same bytes (and install version)
  writeFileSync(`${tmp}.gz`, gzipSync(readFileSync(tmp), { level: 9 }));
  rmSync(tmp);
  console.log(`built ${tmp}.gz`);
}
