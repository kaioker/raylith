import type { Rpc } from './rpc';
import { bytesToB64, h } from './util';

/** A file from a drop, with its path relative to what was dropped ("pics/a.png"). */
export interface Dropped {
  rel: string;
  file: File;
}

const CHUNK = 1 << 20;

/** True for a drag that carries files from outside the window. */
export const hasFiles = (e: DragEvent) => [...(e.dataTransfer?.types ?? [])].includes('Files');

function readAll(dir: FileSystemDirectoryEntry): Promise<FileSystemEntry[]> {
  const reader = dir.createReader();
  const out: FileSystemEntry[] = [];
  return new Promise((resolve, reject) => {
    const next = () =>
      reader.readEntries((batch) => {
        if (!batch.length) return resolve(out);
        out.push(...batch);
        next(); // readEntries returns at most ~100 at a time
      }, reject);
    next();
  });
}

async function walk(entry: FileSystemEntry, prefix: string, out: Dropped[]) {
  if (entry.isFile) {
    const file = await new Promise<File>((res, rej) => (entry as FileSystemFileEntry).file(res, rej));
    out.push({ rel: prefix + entry.name, file });
  } else if (entry.isDirectory) {
    for (const child of await readAll(entry as FileSystemDirectoryEntry)) await walk(child, `${prefix}${entry.name}/`, out);
  }
}

/** Everything a drop carries, folders walked. Read it during the drop event: the data goes away after. */
export async function droppedFiles(dt: DataTransfer): Promise<{ files: Dropped[]; tops: string[] }> {
  const entries = [...dt.items].filter((i) => i.kind === 'file').map((i) => i.webkitGetAsEntry?.() ?? null);
  const files: Dropped[] = [];
  const tops: string[] = [];
  if (entries.length && entries.every(Boolean)) {
    for (const e of entries as FileSystemEntry[]) {
      tops.push(e.name);
      await walk(e, '', files);
    }
  } else {
    for (const f of [...dt.files]) {
      tops.push(f.name);
      files.push({ rel: f.name, file: f });
    }
  }
  return { files, tops };
}

const join = (dir: string, rel: string) => (dir ? `${dir}/${rel}` : rel);

/** A small box in the corner that shows upload progress. */
function progressToast() {
  const bar = h('span', { class: 'up-bar' }, h('span'));
  const label = h('span', { class: 'up-label' });
  const el = h('div', { class: 'up-toast' }, label, bar);
  document.body.append(el);
  return {
    set(text: string, frac: number) {
      label.textContent = text;
      (bar.firstElementChild as HTMLElement).style.width = `${Math.round(frac * 100)}%`;
    },
    done(text?: string) {
      if (!text) return el.remove();
      label.textContent = text;
      el.classList.add('done');
      setTimeout(() => el.remove(), 2500);
    },
  };
}

/**
 * Uploads dropped files under `dir` on the host, asking once before replacing
 * files that are already there. Returns the uploaded paths (relative to the
 * project), or null if you cancelled.
 */
export async function upload(rpc: Rpc, files: Dropped[], dir: string, opts: { ask?: boolean } = {}): Promise<string[] | null> {
  if (!files.length) return [];
  let overwrite = false;
  if (opts.ask !== false) {
    const there = (
      await Promise.all(files.map((f) => rpc.call('fs.stat', { path: join(dir, f.rel) }).then(() => f.rel, () => null)))
    ).filter((x): x is string => !!x);
    if (there.length) {
      const list = there.slice(0, 6).join('\n') + (there.length > 6 ? `\n…and ${there.length - 6} more` : '');
      overwrite = confirm(`${there.length === 1 ? 'This file is' : `${there.length} files are`} already in ${dir || 'the project'}:\n\n${list}\n\nReplace ${there.length === 1 ? 'it' : 'them'}? (Cancel keeps ${there.length === 1 ? 'it' : 'them'} and uploads the rest.)`);
      if (!overwrite) files = files.filter((f) => !there.includes(f.rel));
      if (!files.length) return [];
    }
  }
  const total = files.reduce((n, f) => n + f.file.size, 0) || 1;
  let sent = 0;
  const toast = progressToast();
  const done: string[] = [];
  try {
    for (const [i, f] of files.entries()) {
      const path = join(dir, f.rel);
      const label = files.length > 1 ? `Uploading ${i + 1} of ${files.length}: ${f.rel}` : `Uploading ${f.rel}`;
      let offset = 0;
      do {
        const chunk = new Uint8Array(await f.file.slice(offset, offset + CHUNK).arrayBuffer());
        const last = offset + chunk.length >= f.file.size;
        await rpc.call('fs.upload', { path, data: bytesToB64(chunk), offset, done: last, overwrite });
        offset += chunk.length;
        sent += chunk.length;
        toast.set(label, sent / total);
      } while (offset < f.file.size);
      done.push(path);
    }
  } catch (e) {
    toast.done();
    alert(`Upload stopped: ${(e as Error).message ?? e}${done.length ? `\n\n${done.length} file${done.length === 1 ? '' : 's'} made it.` : ''}`);
    return done;
  }
  toast.done(files.length === 1 ? `Uploaded ${files[0].rel}` : `Uploaded ${files.length} files`);
  return done;
}
