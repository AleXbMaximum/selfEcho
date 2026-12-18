import { useState } from "react";
import { day, time, videoLength } from "../../model/format";
import { actionTitle, fileAction, fileStatus } from "../../model/fileWording";
import { Icon } from "../controls/Icon";
import { CopyButton, Dialog, InlineError, Menu } from "../controls/controls";
import { copyActions, copyMenu } from "../messages/copy";
import { ArrivingBar, KeepButton, perform } from "../messages/fileParts";
import { useAttempt, useStore } from "../useStore";
import { OcrPanel } from "./OcrPanel";
import { ViewerStage } from "./ViewerStage";

/** An image large, or a video playing, with what can be done with its file. */
export function Viewer() {
  const store = useStore();
  const tries = useAttempt();
  const [menuAt, setMenuAt] = useState<{ x: number; y: number } | null>(null);
  const viewing = store.viewing;
  if (!viewing) return null;
  const message = store.current(viewing);
  if (message.content.kind !== "file") throw new Error("The viewer shows only images and videos.");
  const file = message.content.file;
  const action = fileAction(file.here);
  const copies = copyActions(store, message);
  const platform = store.host.info.platform;
  const close = () => store.view(null);

  return (
    <Dialog
      label={`${file.name} from ${message.fromName}`}
      className="viewer"
      onClose={close}
      onKeyDown={(e) => {
        if (e.key.toLowerCase() !== "c" || !e.ctrlKey || e.shiftKey || e.altKey || e.metaKey) return;
        if (e.defaultPrevented || menuAt || window.getSelection()?.toString() || !copies[0]) return;
        e.preventDefault();
        tries.attempt(copies[0].copy);
      }}
    >
      <header className="viewer-header">
        <div className="viewer-title">
          <h2>{file.name}</h2>
          <span>
            {message.fromName}, {day(message.atMs)} {time(message.atMs)}
            {file.video && `, ${videoLength(file.video.durationMs)}`}
            {file.image && `, ${file.image.width}×${file.image.height}`}
          </span>
        </div>
        {action.kind === "show" && (
          <>
            <button type="button" className="button" onClick={() => tries.attempt(() => store.openFile(message.id))}>
              <Icon name="open" />
              <span className="wide-only">Open</span>
            </button>
            <button
              type="button"
              className="button"
              aria-label={actionTitle(action, platform)}
              title={actionTitle(action, platform)}
              onClick={() => tries.attempt(() => store.reveal(action.path))}
            >
              <Icon name="reveal" />
              <span className="wide-only">{actionTitle(action, platform)}</span>
            </button>
          </>
        )}
        <KeepButton message={message} attempt={tries.attempt} />
        <button type="button" className="icon-button" aria-label="Close" title="Close (Esc)" onClick={close}>
          <Icon name="close" />
        </button>
      </header>
      <div className="viewer-body">
        <div
          className="viewer-stage"
          onContextMenu={(e) => {
            if (!file.image) return;
            e.preventDefault();
            if (copies.length > 0) setMenuAt({ x: e.clientX, y: e.clientY });
          }}
        >
          <ViewerStage key={message.id} message={message} file={file} tries={tries} />
          {menuAt && copies.length > 0 && (
            <Menu at={menuAt} label="Image" sections={[{ items: copyMenu(copies, tries) }]} onClose={() => setMenuAt(null)} />
          )}
        </div>
        <aside className="viewer-aside">
          {file.image && <OcrPanel key={message.id} message={message} file={file} />}
          <section className="viewer-section">
            <h3>On this device</h3>
            <p className="viewer-status">{fileStatus(file, store.progress.get(file.hash), store.holderNames(file))}</p>
            <ArrivingBar file={file} />
            {copies.map((item) => <CopyButton key={item.label} {...item} onError={tries.fail} />)}
            {action.kind !== "show" && (
              <button
                type="button"
                className={action.kind === "stop" ? "button" : "button accent"}
                onClick={() => tries.attempt(() => perform(store, action, file.hash))}
              >
                {actionTitle(action, platform)}
              </button>
            )}
          </section>
          <InlineError text={tries.error} />
        </aside>
      </div>
    </Dialog>
  );
}
