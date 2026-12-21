// The one menu of the app: a button and what it opens. It draws above everything, stays inside
// the window, and works with the arrow keys, Home, End and Escape.

import { useCallback, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import { createPortal } from 'react-dom';
import * as Icon from './icons';

export type MenuEntry =
  | 'line'
  | { heading: string }
  | {
      label: string;
      desc?: string;
      icon?: typeof Icon.Plus;
      kbd?: string;
      /** Shows a tick: this is the current choice. */
      on?: boolean;
      danger?: boolean;
      disabled?: boolean;
      run: () => void;
    };

interface Props {
  items: () => (MenuEntry | false | null | undefined)[];
  children: ReactNode;
  title?: string;
  className?: string;
  width?: number;
  align?: 'start' | 'end';
  side?: 'down' | 'up';
  disabled?: boolean;
  /** For a menu something else opens too: a right click, a slash command. */
  open?: boolean;
  onOpen?: (open: boolean) => void;
}

const EDGE = 8;

export function Menu({ items, children, title, className = 'icon-btn', width = 230, align = 'start', side = 'down', disabled, ...control }: Props) {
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
      {open && <MenuList items={items()} anchor={button} width={width} align={align} side={side} onClose={close} onLeave={() => setOpen(false)} />}
    </>
  );
}

function MenuList({
  items,
  anchor,
  width,
  align,
  side,
  onClose,
  onLeave,
}: {
  items: ReturnType<Props['items']>;
  anchor: React.RefObject<HTMLButtonElement>;
  width: number;
  align: 'start' | 'end';
  side: 'down' | 'up';
  onClose: () => void;
  onLeave: () => void;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const [at, setAt] = useState<React.CSSProperties>({ visibility: 'hidden' });

  useLayoutEffect(() => {
    const el = ref.current;
    const from = anchor.current?.getBoundingClientRect();
    if (!el || !from) return;
    const above = from.top - 2 * EDGE;
    const below = window.innerHeight - from.bottom - 2 * EDGE;
    const need = el.scrollHeight + 2;
    const up = side === 'up' ? above >= need || above >= below : below < need && above > below;
    const left = align === 'end' ? from.right - width : from.left;
    setAt({
      left: Math.max(EDGE, Math.min(left, window.innerWidth - width - EDGE)),
      maxHeight: up ? above : below,
      ...(up ? { bottom: window.innerHeight - from.top + 6 } : { top: from.bottom + 6 }),
    });
  }, []);

  useEffect(() => {
    if (at.visibility) return;
    ref.current?.querySelector<HTMLButtonElement>('button:not(:disabled)')?.focus({ preventScroll: true });
  }, [at.visibility]);

  useEffect(() => {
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

  const onKeyDown = (e: React.KeyboardEvent) => {
    e.stopPropagation();
    if (e.key === 'Escape' || e.key === 'Tab') {
      e.preventDefault();
      onClose();
      return;
    }
    const all = [...(ref.current?.querySelectorAll<HTMLButtonElement>('button:not(:disabled)') ?? [])];
    const i = all.indexOf(document.activeElement as HTMLButtonElement);
    const next = { ArrowDown: (i + 1) % all.length, ArrowUp: (i - 1 + all.length) % all.length, Home: 0, End: all.length - 1 }[e.key];
    if (next === undefined) return;
    e.preventDefault();
    all[next]?.focus();
  };

  return createPortal(
    // React sends a portal's events to its parents too; a row under the menu must not hear them.
    <div className="menu" role="menu" ref={ref} style={{ ...at, width }} onKeyDown={onKeyDown} onClick={(e) => e.stopPropagation()} onContextMenu={(e) => e.preventDefault()}>
      {items.map((m, i) => {
        if (!m) return null;
        if (m === 'line') return <div key={i} className="menu-sep" role="separator" />;
        if ('heading' in m) return <div key={i} className="menu-head">{m.heading}</div>;
        const I = m.icon;
        return (
          <button
            key={i}
            role={m.on === undefined ? 'menuitem' : 'menuitemradio'}
            aria-checked={m.on}
            className={`opt ${m.danger ? 'danger' : ''}`}
            disabled={m.disabled}
            onMouseEnter={(e) => e.currentTarget.focus({ preventScroll: true })}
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
            {m.kbd && <span className="kbd">{m.kbd}</span>}
            {m.on && <Icon.Check size={15} className="tick" />}
          </button>
        );
      })}
    </div>,
    document.body,
  );
}
