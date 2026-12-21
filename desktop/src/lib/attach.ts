// Text files added to a message travel inside it, each in its own tag, and are shown as chips.

export interface TextFile {
  name: string;
  text: string;
}

export const MAX_FILE_CHARS = 200_000;

const TAG = /\n*<attached-file name="([^"\n]*)">\n([\s\S]*?)\n<\/attached-file>/g;

export function withFiles(message: string, files: TextFile[]): string {
  return files.reduce((all, f) => {
    // A closing tag in the file itself would end it early.
    const body = f.text.replace(/<\/attached-file>/g, '<\\/attached-file>');
    return `${all}\n\n<attached-file name="${f.name.replace(/["\n]/g, "'")}">\n${body}\n</attached-file>`;
  }, message).trimStart();
}

/** The message as a person wrote it, and the names of the files that came with it. */
export function splitFiles(prompt: string): { text: string; files: string[] } {
  const files: string[] = [];
  const text = prompt.replace(TAG, (_, name: string) => (files.push(name), ''));
  return { text: text.trim(), files };
}

/** Whether bytes read as text are really text: a zero character means they are not. */
export function isText(text: string): boolean {
  return !text.slice(0, 8000).includes('\0');
}
