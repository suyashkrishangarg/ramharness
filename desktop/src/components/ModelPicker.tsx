// The button that says which model answers and how hard it thinks, and the short menu behind it.
// Every model is in the window "All models" opens; the rest of its settings have a window too.

import { type ReactNode, useState } from 'react';
import { openUrl } from '@tauri-apps/plugin-opener';
import { EFFORTS, MANAGE_USAGE, byInterest, modelIdOf, modelName, otherJob, providerName, providerOf, shortList } from '../lib/models';
import { type Chat, useStore } from '../lib/store';
import { Menu, type MenuEntry } from './Menu';
import { ModelBrowser } from './ModelBrowser';
import { TuningWindow } from './ModelTuning';
import * as Icon from './icons';

/** Models in the menu, and in the list beside it. */
const SHORT = 5;
const MORE = 9;
const STALE = 5 * 60_000;

/** What the ends of the effort list mean; the levels between speak for themselves. */
const EFFORT_TAGS: Record<string, string> = { '': "The model's choice", off: 'Fastest', max: 'Slowest' };

export function ModelPicker({ current, onPick, chat, children, className = 'btn', side = 'down', align = 'start', ...control }: {
  current: string;
  onPick: (route: string) => void;
  /** With a chat, its effort and settings can be changed here too. */
  chat?: Chat;
  children: ReactNode;
  className?: string;
  side?: 'up' | 'down';
  align?: 'start' | 'end';
  /** For the commands that open it. */
  open?: boolean;
  onOpen?: (open: boolean) => void;
}) {
  const s = useStore();
  const [own, setOwn] = useState(false);
  const [over, setOver] = useState<'models' | 'settings' | null>(null);
  const provider = s.catalog.find((p) => p.name === providerOf(current));

  const usable = (route: string) => {
    if (s.readiness(route) === 'missing') return false;
    const p = s.catalog.find((x) => x.name === providerOf(route));
    const id = modelIdOf(route);
    return !p || (p.models.length ? id === p.default_model || p.models.some((m) => m.id === id) : !p.error);
  };
  const short = shortList(current, s.settings.favoriteModels, s.settings.recentModels, usable, SHORT);

  const pick = (route: string) => {
    onPick(route);
    s.usedModel(route);
    setOver(null);
  };
  const row = (route: string, tag?: string): MenuEntry => ({ label: modelName(route), tag, numbered: true, on: route === current, title: route, run: () => pick(route) });

  const more = (): MenuEntry => {
    const all: MenuEntry = { label: 'All models…', icon: Icon.Search, run: () => setOver('models') };
    const others = (provider?.models ?? []).filter((m) => !otherJob(m.id) && !short.includes(`${provider!.name}:${m.id}`));
    if (!others.length) return all;
    // A ChatGPT plan's list comes in OpenAI's own order.
    if (provider!.name !== 'chatgpt') others.sort(byInterest);
    return {
      label: 'More models',
      sub: () => [{ heading: providerName(current) }, ...others.slice(0, MORE).map((m) => row(`${provider!.name}:${m.id}`)), 'line', all],
    };
  };

  const effort = s.modelInfo(current)?.reasoning === false ? undefined : s.settingsFor(current).find((x) => x.name === 'effort');
  const level = String(chat?.modelSettings.effort ?? '');
  const changed = chat ? Object.keys(chat.modelSettings).filter((k) => k !== 'effort' && !chat.transcript.ignored.includes(k)).length : 0;

  const items = () => [
    { heading: 'Model' },
    ...short.map((r) => row(r, providerName(r))),
    more(),
    ...(chat && current
      ? [
          'line' as const,
          effort && {
            label: 'Effort',
            value: EFFORTS[level]?.label ?? level,
            sub: (): MenuEntry[] => [
              { note: 'More effort gives more careful answers. It takes longer and uses more tokens.' },
              ...['', ...(effort.choices ?? [])].map((l) => ({
                label: EFFORTS[l]?.label ?? l,
                tag: EFFORT_TAGS[l],
                numbered: true,
                on: level === l,
                run: () => void s.setModelSettings(chat, { effort: l || null }),
              })),
            ],
          },
          { label: 'Model settings…', tag: changed ? `${changed} changed` : undefined, run: () => setOver('settings') },
        ]
      : []),
    ...(providerOf(current) === 'chatgpt' ? ['line' as const, { label: 'Using ChatGPT plan', icon: Icon.ChatGpt, tag: 'Manage usage', run: () => void openUrl(MANAGE_USAGE) }] : []),
  ];

  const setOpen = (open: boolean) => {
    if (open) void s.loadCatalog(STALE);
    // With nothing to choose from yet, the window with every provider says what to do.
    if (open && !short.length) setOver('models');
    else (control.onOpen ?? setOwn)(open);
  };
  return (
    <>
      <Menu className={className} title={current ? `${current}. Change the model or its effort` : 'Choose a model'} width={300} align={align} side={side} items={items} open={control.open ?? own} onOpen={setOpen}>
        {children}
      </Menu>
      {over === 'models' && <ModelBrowser current={current} onPick={pick} onClose={() => setOver(null)} />}
      {over === 'settings' && chat && <TuningWindow route={current} settings={chat.modelSettings} ignored={chat.transcript.ignored} onChange={(patch) => void s.setModelSettings(chat, patch)} onClose={() => setOver(null)} />}
    </>
  );
}
