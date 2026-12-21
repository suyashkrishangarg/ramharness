import { describe, expect, it } from 'vitest';
import { matches, modelName, settingsLabel } from './models';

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
    ['echo', 'Echo (no model)'],
  ])('%s is %s', (route, name) => expect(modelName(route)).toBe(name));
});

it('finds a model by any of its words, in any order', () => {
  expect(matches('nim:nvidia/nemotron-3.5-super-vl-120b-a12b', undefined, 'super nvidia')).toBe(true);
  expect(matches('nim:nvidia/nemotron-3.5-super-vl-120b-a12b', undefined, 'gemini')).toBe(false);
});

it('says only what was changed', () => {
  expect(settingsLabel('', null)).toBe('');
  expect(settingsLabel('low', 0.3)).toBe('Low · 0.3°');
});
