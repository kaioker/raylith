// File and folder icons for the explorer: small inline SVGs, no icon font or
// downloads. Files are a page with a coloured badge naming the type.

const NS = 'http://www.w3.org/2000/svg';

interface Kind {
  label: string;
  color: string;
}

const BY_EXT: Record<string, Kind> = {
  ts: { label: 'TS', color: '#3178c6' }, tsx: { label: 'TSX', color: '#3178c6' }, mts: { label: 'TS', color: '#3178c6' }, cts: { label: 'TS', color: '#3178c6' },
  js: { label: 'JS', color: '#b8960a' }, jsx: { label: 'JSX', color: '#b8960a' }, mjs: { label: 'JS', color: '#b8960a' }, cjs: { label: 'JS', color: '#b8960a' },
  json: { label: '{}', color: '#a1752c' }, jsonc: { label: '{}', color: '#a1752c' }, json5: { label: '{}', color: '#a1752c' },
  md: { label: 'MD', color: '#4a6b8a' }, mdx: { label: 'MDX', color: '#4a6b8a' }, txt: { label: 'TXT', color: '#696969' }, rst: { label: 'RST', color: '#696969' },
  py: { label: 'PY', color: '#3572a5' }, pyi: { label: 'PY', color: '#3572a5' }, ipynb: { label: 'NB', color: '#e37933' },
  go: { label: 'GO', color: '#00a3cc' }, mod: { label: 'GO', color: '#00a3cc' }, sum: { label: 'GO', color: '#00a3cc' },
  rs: { label: 'RS', color: '#c4562b' }, c: { label: 'C', color: '#555c99' }, h: { label: 'H', color: '#555c99' },
  cpp: { label: 'C++', color: '#d6336c' }, cc: { label: 'C++', color: '#d6336c' }, hpp: { label: 'H++', color: '#d6336c' },
  java: { label: 'JV', color: '#b07219' }, kt: { label: 'KT', color: '#8a5cf6' }, kts: { label: 'KT', color: '#8a5cf6' },
  swift: { label: 'SW', color: '#f05138' }, cs: { label: 'C#', color: '#178600' }, php: { label: 'PHP', color: '#4f5d95' },
  rb: { label: 'RB', color: '#a91e22' }, lua: { label: 'LUA', color: '#000080' }, dart: { label: 'DT', color: '#0175c2' },
  html: { label: '<>', color: '#e34c26' }, htm: { label: '<>', color: '#e34c26' }, vue: { label: 'VUE', color: '#41b883' }, svelte: { label: 'SV', color: '#ff3e00' },
  css: { label: '#', color: '#563d7c' }, scss: { label: '#', color: '#c6538c' }, less: { label: '#', color: '#1d365d' },
  sh: { label: '$', color: '#3f7f13' }, bash: { label: '$', color: '#3f7f13' }, zsh: { label: '$', color: '#3f7f13' }, fish: { label: '$', color: '#3f7f13' },
  ps1: { label: 'PS', color: '#012456' }, bat: { label: 'BAT', color: '#3f7f13' },
  yml: { label: 'YML', color: '#cb171e' }, yaml: { label: 'YML', color: '#cb171e' }, toml: { label: 'TML', color: '#9c4221' },
  ini: { label: 'INI', color: '#696969' }, conf: { label: 'CFG', color: '#696969' }, cfg: { label: 'CFG', color: '#696969' },
  xml: { label: 'XML', color: '#0060ac' }, csv: { label: 'CSV', color: '#237346' }, tsv: { label: 'TSV', color: '#237346' },
  sql: { label: 'SQL', color: '#e38c00' }, db: { label: 'DB', color: '#e38c00' }, sqlite: { label: 'DB', color: '#e38c00' },
  lock: { label: 'LCK', color: '#8a9296' }, log: { label: 'LOG', color: '#8a9296' },
  pdf: { label: 'PDF', color: '#c22a1f' }, zip: { label: 'ZIP', color: '#8a6d3b' }, gz: { label: 'GZ', color: '#8a6d3b' }, tar: { label: 'TAR', color: '#8a6d3b' },
  wav: { label: '♪', color: '#a2569b' }, mp3: { label: '♪', color: '#a2569b' }, ogg: { label: '♪', color: '#a2569b' },
  mp4: { label: '▶', color: '#a2569b' }, mov: { label: '▶', color: '#a2569b' },
  ttf: { label: 'Aa', color: '#696969' }, otf: { label: 'Aa', color: '#696969' }, woff: { label: 'Aa', color: '#696969' }, woff2: { label: 'Aa', color: '#696969' },
};

const BY_NAME: Record<string, Kind> = {
  dockerfile: { label: 'DKR', color: '#2496ed' }, makefile: { label: 'MK', color: '#427819' },
  'package.json': { label: 'NPM', color: '#cb3837' }, 'package-lock.json': { label: 'NPM', color: '#8a9296' },
  'cargo.toml': { label: 'RS', color: '#c4562b' }, 'go.mod': { label: 'GO', color: '#00a3cc' },
  license: { label: '©', color: '#696969' }, 'claude.md': { label: 'AI', color: '#008782' },
};

const IMAGES = new Set(['png', 'jpg', 'jpeg', 'gif', 'webp', 'bmp', 'ico', 'svg', 'tif', 'tiff', 'avif', 'heic']);

function svg(children: string, cls: string): SVGSVGElement {
  const el = document.createElementNS(NS, 'svg');
  el.setAttribute('viewBox', '0 0 16 16');
  el.setAttribute('class', `ficon ${cls}`);
  el.setAttribute('aria-hidden', 'true');
  el.innerHTML = children;
  return el;
}

export function folderIcon(open: boolean): SVGSVGElement {
  return open
    ? svg('<path d="M1.5 4V13h11.2l2-6H4.2L2.7 11" fill="none" stroke="#5f8f8d" stroke-width="1.1" stroke-linejoin="round"/><path d="M1.5 4V3h4l1.3 1.5H12V7" fill="none" stroke="#5f8f8d" stroke-width="1.1" stroke-linejoin="round"/>', 'folder open')
    : svg('<path d="M1.5 3h4l1.3 1.5h7.7V13H1.5z" fill="#7fa9a7" stroke="#5f8f8d" stroke-width="1" stroke-linejoin="round"/>', 'folder');
}

export function fileIcon(name: string): SVGSVGElement {
  const lower = name.toLowerCase();
  const ext = lower.includes('.') ? lower.slice(lower.lastIndexOf('.') + 1) : '';
  const page = '<path d="M3 1.5h6.3L13 5.2V14.5H3z" fill="#f4f6f7" stroke="#8a9296" stroke-width="1" stroke-linejoin="round"/><path d="M9.3 1.5v3.7H13" fill="none" stroke="#8a9296" stroke-width="1" stroke-linejoin="round"/>';
  if (IMAGES.has(ext)) {
    return svg(page + '<path d="M4.5 12.5l2.5-3 1.8 2 1.2-1.3 1.5 2.3z" fill="#8e44ad"/><circle cx="10.3" cy="7.6" r="1" fill="#8e44ad"/>', 'file');
  }
  const dot = lower.startsWith('.') && !ext.includes('/');
  const kind = BY_NAME[lower] ?? (lower.startsWith('dockerfile') ? BY_NAME.dockerfile : BY_EXT[ext]) ?? (dot ? { label: '•••', color: '#8a9296' } : null);
  if (!kind) return svg(page + '<path d="M5 8h5M5 10h5M5 12h3.5" stroke="#a1acb0" stroke-width="1"/>', 'file');
  const size = kind.label.length >= 3 ? 4.1 : 5.2;
  return svg(
    page +
      `<rect x="1" y="8.2" width="12.2" height="6.3" rx="1" fill="${kind.color}"/>` +
      `<text x="7.1" y="13" text-anchor="middle" font-family="-apple-system,Segoe UI,sans-serif" font-weight="700" font-size="${size}" fill="#fff">${escapeXml(kind.label)}</text>`,
    'file',
  );
}

function escapeXml(s: string) {
  return s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
}
