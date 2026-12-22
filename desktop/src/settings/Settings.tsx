// The settings window: its list of pages, and the page that is open.
import { type SettingsPage, useStore } from '../lib/store';
import { useDismiss } from '../components/common';
import * as Icon from '../components/icons';
import { About, Shortcuts } from './About';
import { Addons, isAddon } from './Addons';
import { Connectors } from './Connectors';
import { Engine } from './Engine';
import { General } from './General';
import { Memory } from './Memory';
import { Models } from './Models';
import { Permissions } from './Permissions';
import { Providers } from './Providers';
import { Usage } from './Usage';

const NAV: { group: string; items: { id: SettingsPage; label: string; icon: typeof Icon.Gear }[] }[] = [
  {
    group: 'App',
    items: [
      { id: 'general', label: 'General', icon: Icon.Gear },
    ],
  },
  {
    group: 'Agent',
    items: [
      { id: 'models', label: 'Models', icon: Icon.Cpu },
      { id: 'keys', label: 'Providers', icon: Icon.Key },
      { id: 'permissions', label: 'Permissions', icon: Icon.Shield },
      { id: 'memory', label: 'Memory', icon: Icon.Brain },
      { id: 'usage', label: 'Usage', icon: Icon.Chart },
    ],
  },
  {
    group: 'Extensions',
    items: [
      { id: 'connectors', label: 'Connectors', icon: Icon.Plug },
      { id: 'skills', label: 'Add-ons', icon: Icon.Wand },
    ],
  },
  {
    group: 'System',
    items: [
      { id: 'engine', label: 'Engine', icon: Icon.Terminal },
      { id: 'shortcuts', label: 'Keyboard', icon: Icon.Keyboard },
      { id: 'about', label: 'About', icon: Icon.Info },
    ],
  },
];

export function Settings() {
  const s = useStore();
  const page = s.settingsPage;
  const ref = useDismiss<HTMLDivElement>(!!page, () => s.openSettings(null));
  if (!page) return null;
  return (
    <div className="overlay">
      <div className="modal settings" ref={ref} role="dialog" aria-label="Settings">
        <nav>
          <h2>Settings</h2>
          {NAV.map((g) => (
            <div key={g.group}>
              <div className="nav-label">{g.group}</div>
              {g.items.map((it) => (
                <button key={it.id} className={page === it.id || (it.id === 'skills' && isAddon(page)) ? 'on' : ''} onClick={() => s.openSettings(it.id)}>
                  <it.icon size={16} /> {it.label}
                </button>
              ))}
            </div>
          ))}
        </nav>
        <div className="page">
          <button className="icon-btn close" title="Close (Esc)" onClick={() => s.openSettings(null)}>
            <Icon.X size={17} />
          </button>
          {page === 'general' && <General />}
          {page === 'models' && <Models />}
          {page === 'keys' && <Providers />}
          {page === 'permissions' && <Permissions />}
          {page === 'connectors' && <Connectors />}
          {page === 'memory' && <Memory />}
          {page === 'usage' && <Usage />}
          {page === 'engine' && <Engine />}
          {page === 'shortcuts' && <Shortcuts />}
          {page === 'about' && <About />}
          {isAddon(page) && <Addons page={page} />}
        </div>
      </div>
    </div>
  );
}
