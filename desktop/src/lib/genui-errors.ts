import type { ParseResult } from '@openuidev/react-lang';

/**
 * The parse and validation errors that drop part of a generative-UI block. OpenUI leaves a
 * component out when a prop has the wrong type (chart labels written as numbers, for example) and
 * says so only in the parse result, so the app shows these once the reply has finished streaming.
 * Warnings (the program still renders) are left out.
 */
export function parseErrors(result: ParseResult | null): string[] {
  if (!result) return [];
  return result.meta.errors
    .filter((e) => e.severity !== 'warning')
    .map((e) => `${e.component}${e.path && e.path !== '/' ? ` ${e.path}` : ''}: ${e.message}`);
}
