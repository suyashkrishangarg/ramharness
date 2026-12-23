// Text files added to a message travel inside it, each in its own tag, and are shown as chips.

export interface TextFile {
  name: string;
  text: string;
}

export const MAX_FILE_CHARS = 200_000;

const TAG = /\n*<attached-file name="([^"\n]*)">\n([\s\S]*?)\n<\/attached-file>/g;

/** What the VS Code extension puts before a message: the open file, or the selected lines. */
const EDITOR = /^\[Active (?:file: (.+?) \(cursor line \d+\)\]|editor context: (.+?)\]\n```[^\n]*\n[\s\S]*?\n```)\n\n/;

export function withFiles(message: string, files: TextFile[]): string {
  return files.reduce((all, f) => {
    // A closing tag in the file itself would end it early.
    const body = f.text.replace(/<\/attached-file>/g, '<\\/attached-file>');
    return `${all}\n\n<attached-file name="${f.name.replace(/["\n]/g, "'")}">\n${body}\n</attached-file>`;
  }, message).trimStart();
}

/** Stands in the message for a file that is kept in the chat's folder instead. */
export const keptAt = (path: string) => `[Not included here. The whole file is at ${path}, in this folder. The read tool opens it, also a PDF, Word, Excel or PowerPoint file.]`;

/** A paste this long is shown as a file, so it does not bury what is being asked. */
export const isLongPaste = (text: string) => text.length > 6000 || text.split('\n', 121).length > 120;

/** What the user said about one line of a change. */
export interface LineNote {
  path: string;
  line: string;
  text: string;
}

/** Comments travel as plain text, so they read the same to the model and in the chat. */
export function withNotes(message: string, notes: LineNote[]): string {
  return [message, ...notes.map((n) => `${n.path}, at "${n.line.trim().slice(0, 160)}":\n${n.text}`)].filter(Boolean).join('\n\n');
}

/** The message as a person wrote it, and the names of the files that came with it. */
export function splitFiles(prompt: string): { text: string; files: string[] } {
  const files: string[] = [];
  const own = prompt.replace(EDITOR, (_, open?: string, chosen?: string) => (files.push(open ?? chosen!), ''));
  const text = own.replace(TAG, (_, name: string) => (files.push(name), ''));
  return { text: text.trim(), files };
}

/** `prompt` with other words, and the files it came with. */
export function withWords(prompt: string, words: string): string {
  const editor = EDITOR.exec(prompt)?.[0].trim();
  return [editor, words.trim(), ...(prompt.match(TAG) ?? []).map((f) => f.trim())].filter(Boolean).join('\n\n');
}

/** Whether bytes read as text are really text: a zero character means they are not. */
export function isText(text: string): boolean {
  return !text.slice(0, 8000).includes('\0');
}

/** A chat's first name: the first sentence of its first message, cut between words. */
export function cleanTitle(text: string): string {
  const { text: said, files } = splitFiles(text);
  const t = (said || files.join(', ')).replace(/\s+/g, ' ').trim();
  const first = /^.{12,}?[.!?:](?= )/.exec(t)?.[0] ?? t;
  const title = first.replace(/[.:]$/, '');
  return title.length > 50 ? title.slice(0, 51).replace(/\s+\S*$/, '') + '…' : title;
}
