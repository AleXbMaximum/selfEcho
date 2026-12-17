import { createContext, useCallback, useContext, useState, useSyncExternalStore } from "react";
import type { Store } from "../model/store";
import { userText } from "../model/userText";

export const StoreContext = createContext<Store | null>(null);

/** The store, re-rendering the caller on each of its changes. */
export function useStore(): Store {
  const store = useContext(StoreContext);
  if (!store) throw new Error("useStore runs only inside StoreContext.");
  useSyncExternalStore(store.subscribe, store.getVersion);
  return store;
}

/**
 * Runs an action and keeps its failure, in the user's words, for the caller to show beside
 * itself. A success clears the last failure.
 */
export function useAttempt() {
  const [error, setError] = useState<string | null>(null);
  const attempt = useCallback((work: () => Promise<unknown>) => {
    work().then(
      () => setError(null),
      (failure: unknown) => setError(userText(failure)),
    );
  }, []);
  const fail = useCallback((failure: unknown) => setError(userText(failure)), []);
  const clear = useCallback(() => setError(null), []);
  return { error, attempt, fail, clear };
}

/** `useAttempt` for a section whose rows each show their own failure, named by `row`. */
export function useRowAttempts() {
  const [errors, setErrors] = useState<Readonly<Record<string, string>>>({});
  const attempt = useCallback((row: string, work: () => Promise<unknown>): Promise<void> => {
    return work().then(
      () => setErrors(({ [row]: _gone, ...rest }) => rest),
      (failure: unknown) => setErrors((now) => ({ ...now, [row]: userText(failure) })),
    );
  }, []);
  const errorOf = (row: string) => errors[row] ?? null;
  return { attempt, errorOf };
}

export type Attempts = ReturnType<typeof useAttempt>;
