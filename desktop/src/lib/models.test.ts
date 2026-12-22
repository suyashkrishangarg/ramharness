import { describe, expect, it } from 'vitest';
import { type ProviderInfo, byInterest, effortLabel, makerOf, matches, nameProviders, otherJob, providerName, merged, modelName, patched, settingsFor, settingsOn, shortList } from './models';

describe('modelName', () => {
  it.each([
    ['nim:nvidia/nemotron-3.5-super-vl-120b-a12b', 'Nemotron 3.5 Super VL 120B'],
    ['gemini:gemini-3.5-flash-lite', 'Gemini 3.5 Flash Lite'],
    ['openai:gpt-5.5', 'GPT-5.5'],
    ['openrouter:z-ai/glm-5.3:free', 'GLM 5.3 (free)'],
    ['openrouter:openrouter/auto', 'Auto'],
    ['ollama:qwen3.5:4b', 'Qwen3.5 4B'],
    ['nim:google/gemma-3-12b-it', 'Gemma 3 12B'],
    ['raminfer:local', 'Local model'],
    ['', 'Choose a model'],
  ])('%s is %s', (route, name) => expect(modelName(route)).toBe(name));
});

it('finds a model by any of its words, in any order', () => {
  expect(matches('nim:nvidia/nemotron-3.5-super-vl-120b-a12b', undefined, 'super nvidia')).toBe(true);
  expect(matches('nim:nvidia/nemotron-3.5-super-vl-120b-a12b', undefined, 'gemini')).toBe(false);
});

it('names who made a model, and the providers people add', () => {
  expect(makerOf('nim:z-ai/glm-5.3-flash')).toBe('Z.ai');
  expect(makerOf('nim:some-lab/x')).toBe('Some Lab');
  expect(makerOf('gemini:gemini-4-neon')).toBeUndefined();
  nameProviders([{ name: 'groq', title: 'Groq', configured: true, models: [] }]);
  expect(providerName('groq:fast-1')).toBe('Groq');
});

it('knows models that do other jobs than chat', () => {
  for (const id of ['gemini-3-pro-image', 'nano-banana-pro-preview', 'gemini-4-live', 'gemini-robotics-er-2-preview']) expect(otherJob(id)).toBe(true);
  for (const id of ['gemini-4-neon', 'qwen/qwen4-35b-a3b', 'nvidia/nemotron-3.5-super-vl-120b-a12b']) expect(otherJob(id)).toBe(false);
});

it('offers the effort levels a model lists', () => {
  const effort = { name: 'effort', label: 'Effort', help: '', kind: 'choice' as const, choices: ['off', 'minimal', 'low', 'high', 'xhigh', 'max'] };
  const provider: ProviderInfo = { name: 'x', configured: true, settings: [effort], models: [{ id: 'a', efforts: ['off', 'minimal', 'high'] }, { id: 'b' }] };
  expect(settingsFor('x:a', provider)[0].choices).toEqual(['off', 'minimal', 'high']);
  expect(settingsFor('x:b', provider)[0].choices).toEqual(['off', 'low', 'high', 'xhigh', 'max']);
});

it('says the effort in a word', () => {
  expect(effortLabel({})).toBe('');
  expect(effortLabel({ effort: 'max', temperature: 0.3 })).toBe('Max');
  expect(effortLabel({ effort: 'off' })).toBe('No thinking');
});

it('keeps settings with the model they were made for', () => {
  const tuning = { 'nim:a': { temperature: 1.5, seed: 7 } };
  expect(settingsOn('nim:a', tuning, { effort: 'high' }, ['low', 'high'])).toEqual({ temperature: 1.5, seed: 7 });
  expect(settingsOn('chatgpt:b', tuning, { effort: 'high', temperature: 1.5, seed: 7 }, ['low', 'high'])).toEqual({ effort: 'high' });
  expect(settingsOn('chatgpt:b', tuning, { effort: 'max' }, ['low', 'high'])).toEqual({});
  expect(settingsOn('x:c', {}, { effort: 'high' }, undefined)).toEqual({});
});

it('keeps the short menu steady, with the current model in it', () => {
  const yes = () => true;
  expect(shortList('x:b', ['x:a', 'x:b'], ['x:c'], yes, 5)).toEqual(['x:a', 'x:b', 'x:c']);
  expect(shortList('x:z', ['x:a', 'x:b', 'x:c'], [], yes, 2)).toEqual(['x:z', 'x:a']);
  expect(shortList('', ['x:a', 'x:b'], [], (r) => r === 'x:b', 5)).toEqual(['x:b']);
  // The current one stays even when its provider cannot be asked.
  expect(shortList('x:a', ['x:a', 'x:b'], [], () => false, 5)).toEqual(['x:a']);
});

it('unsets a setting with null', () => {
  expect(patched({ effort: 'low', top_p: 0.9 }, { effort: null, seed: 0 })).toEqual({ top_p: 0.9, seed: 0 });
});

it('offers only the settings a model lists', () => {
  const spec = (name: string) => ({ name, label: name, help: '', kind: 'number' as const });
  const provider: ProviderInfo = { name: 'x', configured: true, settings: [spec('top_p'), spec('top_k')], models: [{ id: 'a', settings: ['top_k'] }, { id: 'b' }] };
  expect(settingsFor('x:a', provider).map((s) => s.name)).toEqual(['top_k']);
  expect(settingsFor('x:b', provider)).toHaveLength(2);
  expect(settingsFor('y:b', undefined).map((s) => s.name)).toEqual(['effort', 'temperature']);
});

it('dates new models and keeps a list its provider could not answer for', () => {
  const p = (ids: string[], error?: string): ProviderInfo => ({ name: 'x', configured: true, error, models: ids.map((id) => ({ id })) });
  const first = merged({ providers: [], since: {} }, [p(['a'])], 5);
  expect(first.since).toEqual({ 'x:a': 0 });
  const second = merged(first, [p(['a', 'b'])], 9);
  expect(second.since).toEqual({ 'x:a': 0, 'x:b': 9 });
  expect(merged(second, [p([], 'answered HTTP 500')], 12)).toMatchObject({ since: second.since, providers: [{ models: [{ id: 'a' }, { id: 'b' }] }] });
});

it('puts the newest first, or the biggest and latest when there are no dates', () => {
  const order = (list: { id: string; created?: number }[]) => [...list].sort(byInterest).map((m) => m.id);
  expect(order([{ id: 'a', created: 1 }, { id: 'b', created: 9 }])).toEqual(['b', 'a']);
  expect(order([{ id: 'x/small-4b' }, { id: 'x/super-120b-a12b' }, { id: 'z/glm-5' }])).toEqual(['z/glm-5', 'x/super-120b-a12b', 'x/small-4b']);
  expect(order([{ id: 'gemini-2.5-pro' }, { id: 'gemini-3.5-pro' }])).toEqual(['gemini-3.5-pro', 'gemini-2.5-pro']);
});
