// The house style for generated interfaces (OpenUI). Colours come from the app's own tokens, so
// a theme change needs nothing here; only the chart colours are literal, because the charts
// compute with them.

import type { Theme } from '@openuidev/react-ui';

// Series colours. A chart takes them from the middle out: one series is moss, three are sun,
// moss and sea. Both orders pass the colour-blindness and contrast checks for neighbours on
// their surface (#fbfaf4 and #182016); change them only with that check rerun.
const SERIES_LIGHT = ['#d9573a', '#7f63b8', '#c99a1a', '#3f8f35', '#1f5f8f', '#d07fb0'];
const SERIES_DARK = ['#e0705a', '#8a6cc9', '#b98f22', '#358038', '#3f93cf', '#b65f98'];
// One hue for magnitude (heatmaps, calendars), dark to light.
const MOSS_RAMP = ['#1d4a20', '#2f7a33', '#3f8f35', '#5fbf4a', '#8fd47e', '#bfe5b4', '#e3f0dc'];

const FONT = 'var(--font)';

function build(series: string[]): Theme {
  const charts = Object.fromEntries(
    ['barChartPalette', 'lineChartPalette', 'areaChartPalette', 'pieChartPalette', 'radarChartPalette', 'radialChartPalette', 'horizontalBarChartPalette'].map(
      (key) => [key, series],
    ),
  );
  return {
    ...charts,
    defaultChartPalette: MOSS_RAMP,
    fontBody: FONT,
    fontHeading: FONT,
    fontLabel: FONT,
    fontNumbers: FONT,
    fontCode: 'var(--mono)',
    background: 'transparent',
    foreground: 'var(--raised)',
    popoverBackground: 'var(--raised)',
    sunkLight: 'var(--sunk)',
    sunk: 'var(--sunk)',
    sunkDeep: 'var(--sunk)',
    elevatedLight: 'var(--raised)',
    elevated: 'var(--raised)',
    elevatedStrong: 'var(--raised)',
    elevatedIntense: 'var(--raised)',
    highlightSubtle: 'var(--hover)',
    highlight: 'var(--hover)',
    highlightStrong: 'var(--press)',
    highlightIntense: 'var(--press)',
    invertedBackground: 'var(--ink)',
    infoBackground: 'var(--sea-soft)',
    successBackground: 'var(--add-bg)',
    alertBackground: 'var(--warn-bg)',
    dangerBackground: 'var(--del-bg)',
    textNeutralPrimary: 'var(--text)',
    textNeutralSecondary: 'var(--muted)',
    textNeutralTertiary: 'var(--muted)',
    textNeutralLink: 'var(--sea-text)',
    textBrand: 'var(--text)',
    textAccentPrimary: 'var(--on-accent)',
    textSuccessPrimary: 'var(--add)',
    textAlertPrimary: 'var(--warn)',
    textDangerPrimary: 'var(--del)',
    textInfoPrimary: 'var(--sea-text)',
    interactiveAccentDefault: 'var(--accent)',
    interactiveAccentHover: 'color-mix(in srgb, var(--accent) 88%, var(--ink))',
    interactiveAccentPressed: 'var(--accent-deep)',
    interactiveAccentDisabled: 'var(--line-strong)',
    borderDefault: 'var(--line)',
    borderInteractive: 'var(--line-strong)',
    borderInteractiveEmphasis: 'var(--faint)',
    borderInteractiveSelected: 'var(--accent-deep)',
    borderAccent: 'var(--accent)',
    borderAccentEmphasis: 'var(--accent-deep)',
    radius3xs: '2px',
    radius2xs: '2px',
    radiusXs: 'var(--r-xs)',
    radiusS: 'var(--r-xs)',
    radiusM: 'var(--r-sm)',
    radiusL: 'var(--r)',
    radiusXl: 'var(--r)',
    radius2xl: 'var(--r-lg)',
    radius3xl: 'var(--r-lg)',
    radius4xl: 'var(--r-xl)',
    radius5xl: 'var(--r-xl)',
    radius6xl: 'var(--r-xl)',
    radius7xl: 'var(--r-xl)',
    radius8xl: 'var(--r-xl)',
    radius9xl: 'var(--r-xl)',
    radiusFull: 'var(--r-xs)',
    shadowS: 'none',
    shadowM: '0 2px 0 var(--line)',
    shadowL: 'var(--shadow)',
    shadowXl: 'var(--shadow)',
    shadow2xl: 'var(--shadow-pop)',
    shadow3xl: 'var(--shadow-pop)',
  };
}

export const GENUI_LIGHT = build(SERIES_LIGHT);
export const GENUI_DARK = build(SERIES_DARK);
