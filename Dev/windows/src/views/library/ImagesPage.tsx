import { useRef } from "react";
import type { Message } from "../../bindings";
import { moment } from "../../model/format";
import { Icon } from "../controls/Icon";
import { EmptyState } from "../controls/controls";
import { Preview } from "../messages/fileParts";
import { useStore } from "../useStore";
import { LibraryStatus } from "./LibraryStatus";
import { useLibrary } from "./useLibrary";

/** Every image, newest first. A tile opens the viewer, which holds every action. */
export function ImagesPage() {
  const store = useStore();
  const timeline = store.images;
  const scroller = useRef<HTMLDivElement>(null);
  const { newestFirst, onScroll } = useLibrary(store, timeline, scroller);
  return (
    <div className="library" ref={scroller} onScroll={onScroll}>
      {timeline.isLoaded && newestFirst.length === 0 && (
        <EmptyState icon="image" title="No images yet" text="Images sent from any device show up here." />
      )}
      {newestFirst.length > 0 && (
        <ul className="grid" aria-label="Images">
          {newestFirst.map((message) => (
            <li key={message.id}>
              <ImageTile message={message} />
            </li>
          ))}
        </ul>
      )}
      <LibraryStatus timeline={timeline} />
    </div>
  );
}

function ImageTile({ message }: { message: Message }) {
  const store = useStore();
  if (message.content.kind !== "file") return null;
  const file = message.content.file;
  return (
    <button
      type="button"
      className="tile"
      aria-label={`Image ${file.name} from ${message.fromName}${message.kept ? ", kept" : ""}`}
      onClick={() => store.view(message)}
    >
      <span className="tile-image">
        <Preview message={message} name={file.name} fit="cover" />
        {message.kept && (
          <span className="tile-kept" title="Kept on every device">
            <Icon name="pinned" size={14} />
          </span>
        )}
      </span>
      <span className="tile-caption">
        {message.fromName}, {moment(message.atMs)}
      </span>
    </button>
  );
}
