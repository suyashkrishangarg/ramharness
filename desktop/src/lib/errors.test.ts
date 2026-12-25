import { expect, it } from 'vitest';
import { explainError } from './errors';

it('says in plain words what went wrong, and where to fix it', () => {
  const said = (text: string) => { const e = explainError(text); return [e.title.split('.')[0], e.fix]; };
  expect(said('provider error: HTTP 401: {"message":"bad"}')).toEqual(['The provider did not accept the API key', 'keys']);
  expect(said('provider "x" gave up after 5 attempts: HTTP 503: busy')).toEqual(['The model provider has trouble right now', 'models']);
  expect(said('HTTP 402: {"error":"Insufficient credits"}')).toEqual(['Your account at the model provider has no credit left', 'models']);
  expect(said('provider error: {"code":502,"message":"upstream"}')).toEqual(['The model provider has trouble right now', 'models']);
  expect(said('HTTP 429: slow down')[1]).toBe('models');
  expect(said('request to https://api.example.com/v1 failed: error sending request')).toEqual(['No answer from the model provider', undefined]);
  expect(said('request to http://localhost:11434/v1 failed: error sending request')).toEqual(['Could not reach the model server', 'keys']);
});
