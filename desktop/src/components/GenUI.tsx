// Renders one generative-UI block with OpenUI (https://www.openui.com, MIT).
// Loaded lazily: the library and its styles arrive only when a reply has UI.

import { Component, useCallback, useState, type ReactNode } from 'react';
import { BuiltinActionType, Renderer, type ParseResult } from '@openuidev/react-lang';
import { parseErrors } from '../lib/genui-errors';
import { GENUI_DARK, GENUI_LIGHT } from '../lib/genui-theme';
import { ThemeProvider } from '@openuidev/react-ui';
import { openuiLibrary } from '@openuidev/react-ui/genui-lib';
import '@openuidev/react-ui/index.css';
import { openUrl } from '@tauri-apps/plugin-opener';

export interface GenUIProps {
  code: string;
  streaming: boolean;
  dark: boolean;
  /** A @ToAssistant action: what to send to the agent next. */
  onSend: (text: string) => void;
}

class Boundary extends Component<{ children: ReactNode; code: string }, { error: string | null }> {
  state = { error: null as string | null };
  static getDerivedStateFromError(err: unknown) {
    return { error: String(err) };
  }
  componentDidUpdate(prev: { code: string }) {
    if (prev.code !== this.props.code && this.state.error) this.setState({ error: null });
  }
  render() {
    if (this.state.error) {
      return (
        <div className="genui-error">
          This interface could not be drawn. <code>{this.state.error}</code>
        </div>
      );
    }
    return this.props.children;
  }
}

export default function GenUI({ code, streaming, dark, onSend }: GenUIProps) {
  const [errors, setErrors] = useState<string[]>([]);
  const onParseResult = useCallback((result: ParseResult | null) => {
    const next = parseErrors(result);
    setErrors((prev) => (prev.length === next.length && prev.every((e, i) => e === next[i]) ? prev : next));
  }, []);
  return (
    <Boundary code={code}>
      {!streaming && errors.length > 0 && (
        <div className="genui-error" role="alert">
          Part of this interface could not be drawn:
          <ul>
            {errors.map((e) => (
              <li key={e}>
                <code>{e}</code>
              </li>
            ))}
          </ul>
        </div>
      )}
      <div className="genui">
        <ThemeProvider mode={dark ? 'dark' : 'light'} lightTheme={GENUI_LIGHT} darkTheme={GENUI_DARK}>
          <Renderer
            response={code}
            library={openuiLibrary}
            isStreaming={streaming}
            onParseResult={onParseResult}
            onAction={(event) => {
              const p = event.params ?? {};
              if (event.type === BuiltinActionType.OpenUrl && typeof p.url === 'string') {
                if (/^https?:/.test(p.url)) void openUrl(p.url);
                return;
              }
              // ToAssistant and custom actions continue the conversation.
              let text = event.humanFriendlyMessage || (typeof p.message === 'string' ? p.message : '');
              const extra: Record<string, unknown> = {};
              if (p.context !== undefined) extra.context = p.context;
              if (event.formState && Object.keys(event.formState).length) extra.form = event.formState;
              if (Object.keys(extra).length) text += `\n\n\`\`\`json\n${JSON.stringify(extra, null, 2)}\n\`\`\``;
              if (text.trim()) onSend(text);
            }}
          />
        </ThemeProvider>
      </div>
    </Boundary>
  );
}
