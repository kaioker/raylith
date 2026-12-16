// WebSocket client for raylithd: request/response by id, plus pushed events.

type Pending = { resolve: (v: any) => void; reject: (e: Error) => void };
type Listener = (data: any) => void;

export class Rpc {
  private nextId = 1;
  private pending = new Map<number, Pending>();
  private listeners = new Map<string, Set<Listener>>();
  onClose: (() => void) | null = null;

  private constructor(private ws: WebSocket) {
    ws.onmessage = (ev) => {
      const msg = JSON.parse(ev.data);
      if (msg.event) {
        this.listeners.get(msg.event)?.forEach((fn) => {
          try {
            fn(msg.data);
          } catch (e) {
            console.error(`listener for ${msg.event} failed`, e);
          }
        });
        return;
      }
      const p = this.pending.get(msg.id);
      if (!p) return;
      this.pending.delete(msg.id);
      if (msg.error) p.reject(new Error(msg.error));
      else p.resolve(msg.result);
    };
    ws.onclose = () => {
      for (const p of this.pending.values()) p.reject(new Error('disconnected'));
      this.pending.clear();
      this.onClose?.();
    };
  }

  static connect(url: string, token: string): Promise<Rpc> {
    return new Promise((resolve, reject) => {
      const ws = new WebSocket(`${url}?token=${encodeURIComponent(token)}`);
      ws.onopen = () => resolve(new Rpc(ws));
      ws.onerror = () => reject(new Error(`could not connect to ${url}`));
    });
  }

  call<T = any>(method: string, params?: unknown): Promise<T> {
    const id = this.nextId++;
    return new Promise<T>((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
      this.ws.send(JSON.stringify({ id, method, params: params ?? {} }));
    });
  }

  on(event: string, fn: Listener): () => void {
    let set = this.listeners.get(event);
    if (!set) this.listeners.set(event, (set = new Set()));
    set.add(fn);
    return () => set!.delete(fn);
  }
}
