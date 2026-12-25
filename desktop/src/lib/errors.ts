/** A plain-words headline for engine and provider errors; the raw text folds away. */
export function explainError(text: string): { title: string; fix?: 'keys' | 'models' | 'engine' | 'usage' } {
  if (/subscription_sharing_usage_limit_exceeded/.test(text)) return { title: 'Usage limit reached. Check your ChatGPT plan, or the limit for this app, in ChatGPT.', fix: 'usage' };
  if (/continue with chatgpt|subscription_sharing_/i.test(text)) return { title: text.replace(/^provider error:\s*/i, '').split('\n')[0], fix: 'keys' };
  const start = /^The engine (could not start|stopped)\.?\s+(?:(?:error|ramharness): )?(.+)/.exec(text);
  if (start) return { title: `The engine ${start[1]}: ${start[2].slice(0, 200)}`, fix: 'engine' };
  const http = (/HTTP (\d{3})/.exec(text) ?? /"code":\s*"?(\d{3})\b/.exec(text))?.[1];
  if (http === '402' || /insufficient.{0,12}(credit|balance|funds|quota)|payment required/i.test(text)) return { title: 'Your account at the model provider has no credit left. Add some there, or pick another model.', fix: 'models' };
  if (http === '429' || /quota|rate.?limit/i.test(text)) return { title: 'The model provider is rate-limiting you, or the quota is used up. Try again later or pick another model.', fix: 'models' };
  if (http === '401' || http === '403' || /api key|unauthori[sz]ed|invalid.*key/i.test(text)) {
    if (/not set|missing/i.test(text)) return { title: 'This provider needs an API key.', fix: 'keys' };
    return { title: 'The provider did not accept the API key.', fix: 'keys' };
  }
  if (/_API_KEY/.test(text)) return { title: 'This provider needs an API key.', fix: 'keys' };
  if (http === '404' || /model.*not found|unknown model/i.test(text)) return { title: 'The provider does not know this model name.', fix: 'models' };
  if (http?.startsWith('5')) return { title: 'The model provider has trouble right now. Try again in a moment, or pick another model.', fix: 'models' };
  if (/connect|refused|request to \S+ failed|error sending request|timed? ?out|sent no response|dns/i.test(text)) {
    if (/\/\/(localhost|127\.|0\.0\.0\.0|\[::1\]|10\.|192\.168\.)/.test(text)) return { title: 'Could not reach the model server. Is it running, and is the address right?', fix: 'keys' };
    return { title: 'No answer from the model provider. Check your internet connection, then try again.' };
  }
  if (/not found|engine/i.test(text) && /ramharness/i.test(text)) return { title: 'The engine could not start.', fix: 'engine' };
  if (/^provider error/i.test(text) || http) return { title: 'The model provider returned an error.', fix: 'models' };
  return { title: text.split('\n')[0].slice(0, 240) };
}
