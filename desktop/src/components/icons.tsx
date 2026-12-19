// One-color line icons (24px grid, 1.6 stroke), drawn for this app.

import type { SVGProps } from 'react';

type P = SVGProps<SVGSVGElement> & { size?: number };

function I({ size = 16, children, ...rest }: P & { children: React.ReactNode }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.7}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      {...rest}
    >
      {children}
    </svg>
  );
}

export const Mark = ({ size = 20, ...rest }: P) => (
  <svg width={size} height={size} viewBox="595 523 1000 1000" aria-hidden="true" {...rest}>
    <path fill="currentColor" d={MARK_PATH} />
  </svg>
);

export const Plus = (p: P) => <I {...p}><path d="M12 5v14M5 12h14" /></I>;
export const Search = (p: P) => <I {...p}><circle cx="11" cy="11" r="6.5" /><path d="m20 20-4.2-4.2" /></I>;
export const Sidebar = (p: P) => <I {...p}><rect x="3" y="4" width="18" height="16" rx="4" /><path d="M9 4v16" /></I>;
export const PanelRight = (p: P) => <I {...p}><rect x="3" y="4" width="18" height="16" rx="4" /><path d="M15 4v16" /></I>;
export const Gear = (p: P) => (
  <I {...p}>
    <circle cx="12" cy="12" r="3" />
    <path d="M19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z" />
  </I>
);
export const Folder = (p: P) => <I {...p}><path d="M3 7.5A2.5 2.5 0 0 1 5.5 5H9l2 2.5h7.5A2.5 2.5 0 0 1 21 10v7.5a2.5 2.5 0 0 1-2.5 2.5h-13A2.5 2.5 0 0 1 3 17.5z" /></I>;
export const File = (p: P) => <I {...p}><path d="M14 3H7.5A2.5 2.5 0 0 0 5 5.5v13A2.5 2.5 0 0 0 7.5 21h9a2.5 2.5 0 0 0 2.5-2.5V8z" /><path d="M14 3v5h5" /></I>;
export const Chevron = (p: P) => <I {...p}><path d="m9 6 6 6-6 6" /></I>;
export const ChevronDown = (p: P) => <I {...p}><path d="m6 9 6 6 6-6" /></I>;
export const ArrowUp = (p: P) => <I {...p}><path d="M12 19V5M5.5 11.5 12 5l6.5 6.5" /></I>;
export const Stop = (p: P) => <I {...p}><rect x="7" y="7" width="10" height="10" rx="2.5" fill="currentColor" stroke="none" /></I>;
export const Copy = (p: P) => <I {...p}><rect x="8" y="8" width="12" height="12" rx="3" /><path d="M16 8V6.5A2.5 2.5 0 0 0 13.5 4h-7A2.5 2.5 0 0 0 4 6.5v7A2.5 2.5 0 0 0 6.5 16H8" /></I>;
export const Check = (p: P) => <I {...p}><path d="m5 12.5 4.5 4.5L19 7.5" /></I>;
export const X = (p: P) => <I {...p}><path d="M6 6l12 12M18 6 6 18" /></I>;
export const Retry = (p: P) => <I {...p}><path d="M4 12a8 8 0 0 1 14-5.3L20 9" /><path d="M20 4v5h-5" /><path d="M20 12a8 8 0 0 1-14 5.3L4 15" /><path d="M4 20v-5h5" /></I>;
export const Pencil = (p: P) => <I {...p}><path d="M15.5 4.5a2.1 2.1 0 0 1 3 3L8 18l-4 1 1-4z" /></I>;
export const Trash = (p: P) => <I {...p}><path d="M4 7h16M9.5 7V5h5v2M6 7l1 12.5A1.5 1.5 0 0 0 8.5 21h7a1.5 1.5 0 0 0 1.5-1.5L18 7" /></I>;
export const Pin = (p: P) => <I {...p}><path d="M9 4h6l-1 5 3 3H7l3-3zM12 12v8" /></I>;
export const Dots = (p: P) => <I {...p}><circle cx="5.5" cy="12" r="1" fill="currentColor" /><circle cx="12" cy="12" r="1" fill="currentColor" /><circle cx="18.5" cy="12" r="1" fill="currentColor" /></I>;
export const Terminal = (p: P) => <I {...p}><rect x="3" y="4.5" width="18" height="15" rx="3.5" /><path d="m7.5 10 2.5 2-2.5 2M12.5 14.5h4" /></I>;
export const Eye = (p: P) => <I {...p}><path d="M2.5 12S6 5.5 12 5.5 21.5 12 21.5 12 18 18.5 12 18.5 2.5 12 2.5 12z" /><circle cx="12" cy="12" r="2.8" /></I>;
export const Globe = (p: P) => <I {...p}><circle cx="12" cy="12" r="8.5" /><path d="M3.5 12h17M12 3.5c2.4 2.5 3.5 5.3 3.5 8.5s-1.1 6-3.5 8.5c-2.4-2.5-3.5-5.3-3.5-8.5s1.1-6 3.5-8.5z" /></I>;
export const Wand = (p: P) => <I {...p}><path d="m4 20 11-11M14 4v3M12.5 5.5h3M19 9v3M17.5 10.5h3M9 3v2M8 4h2" /></I>;
export const Plug = (p: P) => <I {...p}><path d="M9 3v5M15 3v5M6.5 8h11v3a5.5 5.5 0 0 1-11 0zM12 16.5V21" /></I>;
export const Key = (p: P) => <I {...p}><circle cx="8" cy="15" r="4" /><path d="m11 12 8.5-8.5M16 7l2.5 2.5M14 9l2 2" /></I>;
export const Shield = (p: P) => <I {...p}><path d="M12 3 4.5 6v5.5c0 4.5 3.2 8.3 7.5 9.5 4.3-1.2 7.5-5 7.5-9.5V6z" /></I>;
export const Cpu = (p: P) => <I {...p}><rect x="6" y="6" width="12" height="12" rx="3" /><path d="M9.5 2.5v3.5M14.5 2.5v3.5M9.5 18v3.5M14.5 18v3.5M2.5 9.5H6M2.5 14.5H6M18 9.5h3.5M18 14.5h3.5" /></I>;
export const Book = (p: P) => <I {...p}><path d="M5 4.5A1.5 1.5 0 0 1 6.5 3H19v15H6.5A1.5 1.5 0 0 0 5 19.5zM5 19.5A1.5 1.5 0 0 0 6.5 21H19" /></I>;
export const Hook = (p: P) => <I {...p}><path d="M12 3v10a4 4 0 1 1-4-4" /><circle cx="12" cy="3" r="0.6" fill="currentColor" /></I>;
export const Bot = (p: P) => <I {...p}><rect x="4.5" y="8" width="15" height="11" rx="4" /><path d="M12 4.5V8M9 13h.01M15 13h.01" /></I>;
export const Slash = (p: P) => <I {...p}><rect x="3.5" y="3.5" width="17" height="17" rx="4.5" /><path d="m14.5 7.5-5 9" /></I>;
export const Brain = (p: P) => <I {...p}><path d="M9 4.5a3 3 0 0 0-3 3v.2A3 3 0 0 0 4.5 13 3 3 0 0 0 6 18a3 3 0 0 0 6 .5v-14A3 3 0 0 0 9 4.5zM15 4.5a3 3 0 0 1 3 3v.2a3 3 0 0 1 1.5 5.3A3 3 0 0 1 18 18a3 3 0 0 1-6 .5" /></I>;
export const Keyboard = (p: P) => <I {...p}><rect x="2.5" y="6" width="19" height="12" rx="3" /><path d="M6.5 10h.01M10 10h.01M14 10h.01M17.5 10h.01M8 14h8" /></I>;
export const Info = (p: P) => <I {...p}><circle cx="12" cy="12" r="8.5" /><path d="M12 11v5M12 8h.01" /></I>;
export const Paperclip = (p: P) => <I {...p}><path d="m20 11.5-7.8 7.8a5 5 0 0 1-7.1-7.1l8.2-8.2a3.3 3.3 0 0 1 4.7 4.7l-8.2 8.2a1.7 1.7 0 0 1-2.4-2.4L15 7" /></I>;
export const At = (p: P) => <I {...p}><circle cx="12" cy="12" r="3.5" /><path d="M15.5 12v1.5a2.5 2.5 0 0 0 5 0V12a8.5 8.5 0 1 0-3.4 6.8" /></I>;
export const Plan = (p: P) => <I {...p}><path d="M8 6h12M8 12h12M8 18h12M4 6h.01M4 12h.01M4 18h.01" /></I>;
export const Diff = (p: P) => <I {...p}><path d="M7 4v8M3 8h8M13 18h8M17 3.5v0" /><rect x="3" y="15" width="8" height="6" rx="2" opacity="0" /></I>;
export const Tasks = (p: P) => <I {...p}><path d="m4 6.5 1.5 1.5L8.5 5M4 12.5 5.5 14l3-3M4 18.5 5.5 20l3-3M12 6.5h8M12 12.5h8M12 18.5h8" /></I>;
export const Sun = (p: P) => <I {...p}><circle cx="12" cy="12" r="4" /><path d="M12 2.5v2M12 19.5v2M2.5 12h2M19.5 12h2M5.3 5.3l1.4 1.4M17.3 17.3l1.4 1.4M5.3 18.7l1.4-1.4M17.3 6.7l1.4-1.4" /></I>;
export const Moon = (p: P) => <I {...p}><path d="M20 14.5A8 8 0 1 1 9.5 4a6.5 6.5 0 0 0 10.5 10.5z" /></I>;
export const Undo = (p: P) => <I {...p}><path d="M9 14 4 9l5-5" /><path d="M4 9h10.5a5.5 5.5 0 0 1 0 11H11" /></I>;
export const Download = (p: P) => <I {...p}><path d="M12 4v11M7 10.5l5 5 5-5M5 20h14" /></I>;
export const Spark = (p: P) => <I {...p}><path d="M12 3v4M12 17v4M3 12h4M17 12h4M6 6l2.5 2.5M15.5 15.5 18 18M6 18l2.5-2.5M15.5 8.5 18 6" /></I>;
export const Lock = (p: P) => <I {...p}><rect x="5" y="10.5" width="14" height="10" rx="3" /><path d="M8.5 10.5V8a3.5 3.5 0 0 1 7 0v2.5" /></I>;
export const Zap = (p: P) => <I {...p}><path d="M13 3 5 13.5h6.5L11 21l8-10.5h-6.5z" /></I>;
export const Question = (p: P) => <I {...p}><circle cx="12" cy="12" r="8.5" /><path d="M9.6 9.5a2.5 2.5 0 0 1 4.8.9c0 1.7-2.4 2.2-2.4 3.6M12 17h.01" /></I>;
export const External = (p: P) => <I {...p}><path d="M14 4h6v6M20 4l-9 9M18 14v4.5a1.5 1.5 0 0 1-1.5 1.5h-11A1.5 1.5 0 0 1 4 18.5v-11A1.5 1.5 0 0 1 5.5 6H10" /></I>;

export function toolIcon(tool: string) {
  if (/^(shell|bash|pwsh|powershell|exec|run|command)/.test(tool)) return Terminal;
  if (/^(read|view|cat|notebook_read)/.test(tool)) return Eye;
  if (/^(edit|write|apply_patch|notebook_edit|multi_edit)/.test(tool)) return Pencil;
  if (/^(grep|glob|search|find|list|ls)/.test(tool)) return Search;
  if (/^web/.test(tool)) return Globe;
  if (/^(todo|task)/.test(tool)) return Tasks;
  if (/^(agent|subagent|spawn|send_message|team)/.test(tool)) return Bot;
  if (/^skill/.test(tool)) return Wand;
  if (/^memory|^forget/.test(tool)) return Brain;
  if (/^mcp__/.test(tool)) return Plug;
  if (/^ask/.test(tool)) return Question;
  return Zap;
}

const MARK_PATH =
  'M 1015 551.134 C 997.792 553.950, 971.786 572.698, 956.319 593.438 C 949.149 603.051, 947.004 607.019, 932.736 637.056 C 901.837 702.107, 859.041 738.624, 807.500 743.919 C 790.206 745.696, 777.734 749.711, 767.123 756.916 C 742.055 773.940, 727.534 816.930, 734.500 853.499 C 739.032 877.287, 748.844 887.011, 773.313 891.963 C 779.259 893.166, 786.684 895.079, 789.813 896.214 C 795.135 898.144, 797.457 898.266, 826 898.109 C 857.927 897.933, 870.330 899.021, 875.571 902.454 C 878.804 904.573, 878.787 909.630, 875.503 922.622 C 871.289 939.295, 869.706 941.649, 840.890 974.064 C 746.361 1080.398, 722.737 1112.967, 701.664 1166 C 681.407 1216.981, 677.268 1254.521, 688.158 1288.500 C 692.060 1300.676, 702.228 1321.134, 711.020 1334.500 C 756.108 1403.041, 799.937 1440.995, 880.500 1481.261 C 912.545 1497.278, 910.330 1496.538, 922.473 1495.279 C 935.083 1493.971, 940.979 1491.511, 947.079 1485.014 C 954.268 1477.357, 956.979 1470.397, 970.847 1424 C 1000.048 1326.307, 1065.691 1135.079, 1074.641 1121.634 C 1079.268 1114.683, 1099.823 1095.013, 1112.500 1085.405 C 1172.126 1040.216, 1276.412 983.694, 1367.500 947.198 C 1460.934 909.763, 1491.534 893.720, 1499.504 877.992 C 1511.615 854.092, 1509.399 791.914, 1495.888 776.525 C 1493.349 773.634, 1491.874 773.003, 1484.240 771.548 C 1444.464 763.965, 1386.773 770.278, 1282.500 793.624 C 1227.939 805.841, 1223.489 806.801, 1215.762 808.035 C 1206.866 809.455, 1195.686 808.931, 1191.534 806.897 C 1181.824 802.143, 1182.060 789, 1192.536 751 C 1202.637 714.361, 1210.624 649.629, 1207.101 632.953 C 1204.337 619.873, 1194.047 607.565, 1181.064 601.813 C 1177.454 600.213, 1172.250 597.792, 1169.500 596.433 C 1166.750 595.074, 1144.925 587.270, 1121 579.090 C 1097.075 570.911, 1070.205 561.482, 1061.290 558.137 C 1039.951 550.133, 1030.165 548.652, 1015 551.134';
