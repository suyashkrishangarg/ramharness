// What to ask first. A click fills the message box; it sends nothing.
import * as Icon from './icons';

/** For a chat in a project. */
export const STARTERS = [
  { icon: Icon.Book, label: 'Explain this project', prompt: 'Give me a tour of this project: what it does, how it is laid out, and where the main entry points are.' },
  { icon: Icon.Tasks, label: 'Fix failing tests', prompt: 'Run the test suite, find what fails, and fix it. Tell me what you changed.' },
  { icon: Icon.Eye, label: 'Review my changes', prompt: '/review' },
];
/** For a chat without a folder, and for an empty library: each leaves something to keep. */
export const LOOSE_STARTERS = [
  { icon: Icon.Window, label: 'Make a page or tool', prompt: 'Make a small web page I can keep: ' },
  { icon: Icon.Flow, label: 'Draw a diagram', prompt: 'Draw a diagram of ' },
  { icon: Icon.File, label: 'Write a document', prompt: 'Help me write ' },
];
