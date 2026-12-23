// What an artifact looked like when it was last written, for its picture in the library. Artifacts
// that are files are read from the disk instead. Kept in IndexedDB: pages are too big for
// localStorage. Every call may fail quietly; the library then shows the kind's icon.

const STORE = 'stills';

let opened: Promise<IDBDatabase> | undefined;

function database(): Promise<IDBDatabase> {
  opened ??= new Promise((resolve, reject) => {
    const request = indexedDB.open('ramharness-library', 1);
    request.onupgradeneeded = () => request.result.createObjectStore(STORE);
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error);
  });
  return opened;
}

async function run<T>(mode: IDBTransactionMode, act: (store: IDBObjectStore) => IDBRequest<T>): Promise<T | undefined> {
  try {
    const request = act((await database()).transaction(STORE, mode).objectStore(STORE));
    return await new Promise((resolve) => {
      request.onsuccess = () => resolve(request.result);
      request.onerror = () => resolve(undefined);
    });
  } catch {
    return undefined;
  }
}

export const stills = {
  get: (key: string) => run<string>('readonly', (s) => s.get(key)),
  put: (key: string, text: string) => run('readwrite', (s) => s.put(text, key)),
  drop: (key: string) => run('readwrite', (s) => s.delete(key)),
};
