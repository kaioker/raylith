import { h } from './util';

/** Right-click menus (explorer, tab bar). One is open at a time. */
export interface MenuItem {
  label: string;
  keys?: string;
  danger?: boolean;
  confirm?: string; // asks again with this text before running
  run: () => void;
}

let current: HTMLElement | null = null;
let menuOff: (() => void) | null = null;

export function showMenu(e: { clientX: number; clientY: number }, items: (MenuItem | null)[]) {
  closeMenu();
  const menu = h('div', { class: 'ctx-menu', role: 'menu' });
  for (const it of items) {
    if (!it) {
      menu.append(h('div', { class: 'ctx-sep' }));
      continue;
    }
    const label = h('span', { class: 'ctx-label' }, it.label);
    const btn = h('button', { class: `ctx-item${it.danger ? ' danger' : ''}`, role: 'menuitem' }, label, it.keys ? h('span', { class: 'ctx-keys' }, it.keys) : null);
    btn.addEventListener('click', (ev) => {
      ev.stopPropagation();
      // a destructive item asks once more, in place
      if (it.confirm && !btn.classList.contains('armed')) {
        btn.classList.add('armed');
        label.textContent = `${it.confirm}?`;
        return;
      }
      closeMenu();
      it.run();
    });
    menu.append(btn);
  }
  document.body.append(menu);
  const r = menu.getBoundingClientRect();
  menu.style.left = `${Math.max(4, Math.min(e.clientX, window.innerWidth - r.width - 4))}px`;
  menu.style.top = `${Math.max(4, Math.min(e.clientY, window.innerHeight - r.height - 4))}px`;
  current = menu;
  const away = (ev: Event) => {
    if (ev instanceof KeyboardEvent ? ev.key === 'Escape' : !menu.contains(ev.target as Node)) closeMenu();
  };
  setTimeout(() => {
    if (current !== menu) return;
    window.addEventListener('mousedown', away, true);
    window.addEventListener('keydown', away, true);
    window.addEventListener('blur', away);
  });
  menuOff = () => {
    window.removeEventListener('mousedown', away, true);
    window.removeEventListener('keydown', away, true);
    window.removeEventListener('blur', away);
  };
}

export function closeMenu() {
  menuOff?.();
  menuOff = null;
  current?.remove();
  current = null;
}
