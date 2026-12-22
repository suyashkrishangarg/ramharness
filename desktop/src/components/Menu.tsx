// The one menu of the app: a button and what it opens. It draws above everything, stays inside
// the window, and works with the arrow keys, Home, End, Escape and the number a row shows. More
// choices open beside the row they belong to, so the menu they came from stays in view.

import { useCallback, useEffect, useLayoutEffect, useRef, useState, type ReactNode, type RefObject } from 'react';
import { createPortal } from 'react-dom';
import { keys } from '../lib/platform';
import * as Icon from './icons';

type Items = (MenuEntry | false | null | undefined)[];

export type MenuEntry =
  | 'line'
  | { heading: string }
  /** A sentence about the choices under it. */
  | { note: string }
  /** Opens more choices beside this row; `value` is the current one. */
  | { label: string; icon?: typeof Icon.Plus; value?: string; disabled?: boolean; sub: () => Items }
  | {
      label: string;
      desc?: string;
      icon?: typeof Icon.Plus;
      kbd?: string;
      /** A few grey words on the right. */
      tag?: string;
      /** Shows a number, and that key picks the row. */
      numbered?: boolean;
      /** Shows a tick: this is the current choice. */
      on?: boolean;
      danger?: boolean;
      disabled?: boolean;
      title?: string;
      run: () => void;
    };

interface Props {
  items: () => Items;
  children: ReactNode;
  title?: string;
  className?: string;
  width?: number;
  align?: 'start' | 'end';
  side?: 'down' | 'up';
  disabled?: boolean;
  /** Puts a search field on top, with these words in it. */
  search?: string;
  /** For a menu something else opens too: a right click, a slash command. */
  open?: boolean;
  onOpen?: (open: boolean) => void;
}

const EDGE = 8;
/** How long the pointer rests on a row before what is beside it changes. */
const REST = 140;

export function Menu({ items, children, title, className = 'icon-btn', width = 230, align = 'start', side = 'down', disabled, search, ...control }: Props) {
  const [own, setOwn] = useState(false);
  const open = control.open ?? own;
  const setOpen = control.onOpen ?? setOwn;
  const button = useRef<HTMLButtonElement>(null);
  const close = useCallback(() => {
    setOpen(false);
    button.current?.focus();
  }, [setOpen]);
  return (
    <>
      <button
        ref={button}
        type="button"
        className={`${className} ${open ? 'open' : ''}`}
        title={title}
        disabled={disabled}
        aria-haspopup="menu"
        aria-expanded={open}
        onClick={(e) => {
          e.stopPropagation();
          setOpen(!open);
        }}
      >
        {children}
      </button>
      {open && createPortal(
        <MenuList items={items()} anchor={button} width={width} align={align} side={side} search={search} onClose={close} onLeave={() => setOpen(false)} />,
        document.body,
      )}
    </>
  );
}

function found(items: Items, query: string): Items {
  const q = query.trim().toLowerCase();
  if (!q) return items;
  return items.filter((m) => m && typeof m === 'object' && 'label' in m && `${m.label} ${'desc' in m ? m.desc : ''}`.toLowerCase().includes(q));
}

function MenuList({ items, anchor, width, align, side, search, onClose, onLeave, onBack, onHold }: {
  items: Items;
  anchor: RefObject<HTMLButtonElement>;
  width: number;
  align: 'start' | 'end';
  side: 'down' | 'up' | 'beside';
  search?: string;
  /** Everything closes, and the button that opened it gets the keyboard back. */
  onClose: () => void;
  onLeave?: () => void;
  /** Beside a row: only this list closes. */
  onBack?: () => void;
  /** The pointer is here, so the row this list belongs to keeps it. */
  onHold?: () => void;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const [at, setAt] = useState<React.CSSProperties>({ visibility: 'hidden' });
  const [query, setQuery] = useState('');
  const [beside, setBeside] = useState<{ row: number; byKey: boolean } | null>(null);
  const row = useRef<HTMLButtonElement | null>(null);
  const rest = useRef(0);
  const shown = found(items, query);

  useLayoutEffect(() => {
    const el = ref.current;
    const from = anchor.current?.getBoundingClientRect();
    if (!el || !from) return;
    const need = el.scrollHeight + 2;
    if (side === 'beside') {
      const right = from.right + 4 + width <= window.innerWidth - EDGE;
      const left = right ? from.right + 4 : from.left - 4 - width;
      const top = Math.max(EDGE, Math.min(from.top - 6, window.innerHeight - EDGE - need));
      setAt({ left: Math.max(EDGE, Math.min(left, window.innerWidth - width - EDGE)), top, maxHeight: window.innerHeight - top - EDGE });
      return;
    }
    const above = from.top - 2 * EDGE;
    const below = window.innerHeight - from.bottom - 2 * EDGE;
    const up = side === 'up' ? above >= need || above >= below : below < need && above > below;
    const left = align === 'end' ? from.right - width : from.left;
    setAt({
      left: Math.max(EDGE, Math.min(left, window.innerWidth - width - EDGE)),
      maxHeight: up ? above : below,
      ...(up ? { bottom: window.innerHeight - from.top + 6 } : { top: from.bottom + 6 }),
    });
  }, []);

  useEffect(() => {
    // A list the pointer opened leaves the keyboard on its row.
    if (at.visibility || (side === 'beside' && !document.activeElement?.closest('[data-keyed]'))) return;
    const pick = (q: string) => ref.current?.querySelector<HTMLElement>(q);
    (pick(':scope > input') ?? pick(':scope > [aria-checked=true]') ?? pick(':scope > button:not(:disabled)'))?.focus({ preventScroll: true });
  }, [at.visibility]);

  useEffect(() => () => window.clearTimeout(rest.current), []);

  useEffect(() => {
    if (!onLeave) return;
    const onDown = (e: MouseEvent) => {
      const t = e.target as Node;
      if (!ref.current?.contains(t) && !anchor.current?.contains(t)) onLeave();
    };
    document.addEventListener('mousedown', onDown);
    window.addEventListener('resize', onLeave);
    return () => {
      document.removeEventListener('mousedown', onDown);
      window.removeEventListener('resize', onLeave);
    };
  }, []);

  const show = (i: number | null, el: HTMLButtonElement | null, byKey = false) => {
    window.clearTimeout(rest.current);
    row.current = el;
    setBeside(i === null ? null : { row: i, byKey });
  };
  const hover = (el: HTMLButtonElement, i: number | null) => {
    el.focus({ preventScroll: true });
    window.clearTimeout(rest.current);
    if (i !== beside?.row) rest.current = window.setTimeout(() => show(i, el), REST);
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    e.stopPropagation();
    const typing = (e.target as HTMLElement).tagName === 'INPUT';
    const active = document.activeElement as HTMLButtonElement;
    if (e.key === 'ArrowRight' && active.getAttribute('aria-haspopup')) {
      e.preventDefault();
      show(Number(active.dataset.i), active, true);
      return;
    }
    if (onBack && (e.key === 'Escape' || (e.key === 'ArrowLeft' && !typing))) {
      e.preventDefault();
      onBack();
      return;
    }
    if (e.key === 'Escape' || e.key === 'Tab') {
      e.preventDefault();
      onClose();
      return;
    }
    if (!typing && /^[1-9]$/.test(e.key)) {
      const hit = ref.current?.querySelector<HTMLButtonElement>(`:scope > [data-key="${e.key}"]`);
      if (hit) {
        e.preventDefault();
        hit.click();
      }
      return;
    }
    const all = [...(ref.current?.querySelectorAll<HTMLButtonElement>(':scope > button:not(:disabled)') ?? [])];
    const i = all.indexOf(active);
    if (typing && e.key === 'Enter') {
      e.preventDefault();
      all[0]?.click();
      return;
    }
    const next = typing
      ? { ArrowDown: 0, ArrowUp: all.length - 1 }[e.key]
      : { ArrowDown: (i + 1) % all.length, ArrowUp: (i - 1 + all.length) % all.length, Home: 0, End: all.length - 1 }[e.key];
    if (next === undefined) return;
    e.preventDefault();
    show(null, null);
    all[next]?.focus();
  };

  let digit = 0;
  const open = beside && shown[beside.row];
  return (
    // React sends a portal's events to its parents too; a row under the menu must not hear them.
    <div
      className="menu"
      role="menu"
      ref={ref}
      style={{ ...at, width }}
      onKeyDown={onKeyDown}
      onClick={(e) => e.stopPropagation()}
      onContextMenu={(e) => e.preventDefault()}
      onMouseEnter={onHold}
      onScroll={(e) => e.target === e.currentTarget && beside && show(null, null)}
    >
      {search && <input className="menu-search" placeholder={search} aria-label={search} value={query} onChange={(e) => { show(null, null); setQuery(e.target.value); }} />}
      {shown.map((m, i) => {
        if (!m) return null;
        if (m === 'line') return <div key={i} className="menu-sep" role="separator" />;
        if ('heading' in m) return <div key={i} className="menu-head">{m.heading}</div>;
        if ('note' in m) return <p key={i} className="menu-note">{m.note}</p>;
        const I = m.icon;
        if ('sub' in m) {
          return (
            <button
              key={i}
              data-i={i}
              role="menuitem"
              aria-haspopup="menu"
              aria-expanded={beside?.row === i}
              className={`opt ${beside?.row === i ? 'sel' : ''}`}
              data-keyed={(beside?.row === i && beside.byKey) || undefined}
              disabled={m.disabled}
              onMouseEnter={(e) => hover(e.currentTarget, i)}
              // Enter and Space click too, without a pointer: `detail` is 0.
              onClick={(e) => show(i, e.currentTarget, e.detail === 0)}
            >
              {I && <I size={16} />}
              <span className="main"><span>{m.label}</span></span>
              {m.value && <span className="kbd">{m.value}</span>}
              <Icon.Chevron size={15} />
            </button>
          );
        }
        const number = m.numbered && digit < 9 ? ++digit : undefined;
        return (
          <button
            key={i}
            role={m.on === undefined ? 'menuitem' : 'menuitemradio'}
            aria-checked={m.on}
            data-key={number}
            className={`opt ${m.danger ? 'danger' : ''}`}
            title={m.title}
            disabled={m.disabled}
            onMouseEnter={(e) => hover(e.currentTarget, null)}
            onClick={() => {
              onClose();
              m.run();
            }}
          >
            {I && <I size={16} />}
            <span className="main">
              <span>{m.label}</span>
              {m.desc && <span className="d">{m.desc}</span>}
            </span>
            {m.tag && <span className="kbd">{m.tag}</span>}
            {m.kbd && <span className="kbd">{keys(m.kbd)}</span>}
            {m.on ? <Icon.Check size={15} className="tick" /> : number && <span className="kbd digit">{number}</span>}
          </button>
        );
      })}
      {!shown.some(Boolean) && <p className="menu-note">Nothing matches.</p>}
      {open && typeof open === 'object' && 'sub' in open && (
        <MenuList
          key={beside.row}
          items={open.sub()}
          anchor={row}
          width={Math.max(width, 250)}
          align="start"
          side="beside"
          onClose={onClose}
          onHold={() => window.clearTimeout(rest.current)}
          onBack={() => { const el = row.current; show(null, null); el?.focus(); }}
        />
      )}
    </div>
  );
}
