import type { Timeline } from "../../model/timeline";
import { InfoBar, Spinner } from "../controls/controls";
import { useStore } from "../useStore";

/** Below a list: loading, or why the last read failed with a way to read again. */
export function LibraryStatus({ timeline }: { timeline: Timeline }) {
  const store = useStore();
  if (timeline.loadError !== null) {
    return (
      <InfoBar
        tone="error"
        text={timeline.loadError}
        onDismiss={() => store.clearLoadError(timeline)}
        action={{
          label: "Try again",
          run: () => {
            store.clearLoadError(timeline);
            void (timeline.isLoaded ? store.loadOlder(timeline) : store.loadNewest(timeline));
          },
        }}
      />
    );
  }
  if (!timeline.isLoaded) return <div className="older"><Spinner label="Loading" /></div>;
  if (timeline.isLoadingOlder) return <div className="older"><Spinner label="Loading older ones" /></div>;
  return null;
}
