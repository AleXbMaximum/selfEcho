import { type RefObject, useEffect, useMemo } from "react";
import type { Store } from "../../model/store";
import type { Timeline } from "../../model/timeline";

/** Older pages are asked for this far before the end of the list comes into view. */
const olderMargin = 400;

/**
 * A list shown newest first: its first page is read when it is first opened, and older pages as the
 * end of the list comes near.
 */
export function useLibrary(store: Store, timeline: Timeline, scroller: RefObject<HTMLElement | null>) {
  useEffect(() => {
    if (!timeline.isLoaded) void store.loadNewest(timeline);
  }, [store, timeline]);

  const loadOlderIfNear = () => {
    const el = scroller.current;
    if (!el || !timeline.isLoaded || !timeline.hasOlder || timeline.isLoadingOlder || timeline.loadError !== null) return;
    if (el.scrollHeight - el.scrollTop - el.clientHeight > olderMargin) return;
    void store.loadOlder(timeline);
  };

  useEffect(() => {
    loadOlderIfNear();
  });

  const newestFirst = useMemo(() => [...timeline.messages].reverse(), [timeline.messages]);
  return { newestFirst, onScroll: loadOlderIfNear };
}
