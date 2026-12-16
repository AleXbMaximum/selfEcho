import { useRef } from "react";
import type { Message } from "../../bindings";
import { platformName } from "../../model/format";
import { fileListing } from "../../model/fileWording";
import { Icon } from "../controls/Icon";
import { EmptyState, FileName, InlineError } from "../controls/controls";
import { ArrivingBar, FileActionButton, KeepButton } from "../messages/fileParts";
import { useAttempt, useStore } from "../useStore";
import { LibraryStatus } from "./LibraryStatus";
import { useLibrary } from "./useLibrary";

/** Every file that is not an image, newest first, with Keep and the one action for each. */
export function FilesPage() {
  const store = useStore();
  const timeline = store.files;
  const scroller = useRef<HTMLDivElement>(null);
  const { newestFirst, onScroll } = useLibrary(store, timeline, scroller);
  return (
    <div className="library" ref={scroller} onScroll={onScroll}>
      {timeline.isLoaded && newestFirst.length === 0 && (
        <EmptyState icon="file" title="No files yet" text="Files sent from any device show up here." />
      )}
      {newestFirst.length > 0 && (
        <ul className="rows" aria-label="Files">
          {newestFirst.map((message) => (
            <FileRow key={message.id} message={message} />
          ))}
        </ul>
      )}
      <LibraryStatus timeline={timeline} />
    </div>
  );
}

function FileRow({ message }: { message: Message }) {
  const store = useStore();
  const tries = useAttempt();
  if (message.content.kind !== "file") return null;
  const file = message.content.file;
  const self = store.thisDevice;
  const sender = message.isMine && self ? `this ${platformName(self.platform)}` : message.fromName;
  return (
    <li className="row file-item">
      <Icon name="file" size={20} className="file-icon" />
      <div className="row-text">
        <FileName name={file.name} />
        <span className="row-description">
          {fileListing(file, sender, message.kept, store.holderNames(file))}
        </span>
        <ArrivingBar file={file} />
        <InlineError text={tries.error} />
      </div>
      <div className="row-control">
        <KeepButton message={message} attempt={tries.attempt} />
        <FileActionButton file={file} attempt={tries.attempt} />
      </div>
    </li>
  );
}
