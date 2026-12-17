import { useCallback, useEffect, useRef, useState } from "react";
import { userText } from "../model/userText";

/**
 * A value the host owns, read once and changed through it. The window shows only what the host
 * last answered, never a value it has not accepted. Changes run one at a time, each built from the
 * answer before it, so two quick ones cannot send each other's field as it was; while a newer
 * change waits, an older answer is not shown, so a late reply never covers a newer one. A refused
 * change leaves the shown value and sets `error`.
 */
export function useHostSetting<T>(read: () => Promise<T>, write: (next: T) => Promise<T>) {
  const [value, setValue] = useState<T | null>(null);
  const [error, setError] = useState<string | null>(null);
  const io = useRef({ read, write });
  const answered = useRef<T | null>(null);
  const queue = useRef<Promise<unknown>>(Promise.resolve());
  const newest = useRef(0);
  const live = useRef(true);

  useEffect(() => {
    io.current = { read, write };
  });

  useEffect(() => {
    live.current = true;
    const ticket = ++newest.current;
    queue.current = queue.current
      .then(() => io.current.read())
      .then(
        (first) => {
          answered.current = first;
          if (live.current && ticket === newest.current) {
            setValue(first);
            setError(null);
          }
        },
        (failure: unknown) => {
          if (live.current) setError(userText(failure));
        },
      );
    return () => {
      live.current = false;
    };
  }, []);

  /** Resolves once this change has been answered or refused; the outcome is in `value` and `error`. */
  const change = useCallback((edit: (current: T) => T): Promise<void> => {
    const ticket = ++newest.current;
    const run = queue.current.then(async () => {
      try {
        const current = answered.current;
        if (current === null) throw new Error("This setting has not been read yet.");
        const next = await io.current.write(edit(current));
        answered.current = next;
        if (live.current && ticket === newest.current) {
          setValue(next);
          setError(null);
        }
      } catch (failure) {
        if (live.current && ticket === newest.current) {
          // An older answer that was held back is the host's state now.
          if (answered.current !== null) setValue(answered.current);
          setError(userText(failure));
        }
      }
    });
    queue.current = run;
    return run;
  }, []);

  return { value, error, change };
}
