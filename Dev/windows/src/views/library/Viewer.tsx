import { day, time } from "../../model/format";
import { actionTitle, fileAction, fileStatus } from "../../model/fileWording";
import { Icon } from "../controls/Icon";
import { CopyButton, Dialog, InlineError } from "../controls/controls";
import { ArrivingBar, KeepButton, perform, Preview } from "../messages/fileParts";
import { useAttempt, useStore } from "../useStore";

/** An image, large, with the text read from it and what can be done with its file. */
export function Viewer() {
  const store = useStore();
  const tries = useAttempt();
  const viewing = store.viewing;
  if (!viewing) return null;
  const message = store.current(viewing);
  if (message.content.kind !== "file") throw new Error("The viewer shows only images.");
  const file = message.content.file;
  const info = file.image;
  if (!info) throw new Error("The viewer shows only images.");
  const action = fileAction(file.here);
  const platform = store.host.info.platform;
  const text = info.text;
  const lines = text === null ? [] : text.split("\n").filter((line) => line.trim() !== "");
  const title = `${file.name} from ${message.fromName}`;
  const close = () => store.view(null);
  return (
    <Dialog label={title} className="viewer" onClose={close}>
      <header className="viewer-header">
        <div className="viewer-title">
          <h2>{file.name}</h2>
          <span>
            {message.fromName}, {day(message.atMs)} {time(message.atMs)}
          </span>
        </div>
        {action.kind === "show" && (
          <>
            <button type="button" className="button" onClick={() => tries.attempt(() => store.openFile(action.path))}>
              <Icon name="open" />
              Open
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
        <div className="viewer-stage">
          <Preview message={message} name={file.name} fit="contain" />
        </div>
        <aside className="viewer-aside">
          {text !== null && lines.length > 0 && (
            <section className="viewer-section">
              <h3>Text in the image</h3>
              <ul className="viewer-lines selectable">
                {lines.map((line, index) => (
                  <li key={index}>{line}</li>
                ))}
              </ul>
              <CopyButton accent label="Copy text" copy={() => store.copy(text)} onError={tries.fail} />
            </section>
          )}
          <section className="viewer-section">
            <h3>On this device</h3>
            <p className="viewer-status">{fileStatus(file, store.progress.get(file.hash), store.holderNames(file))}</p>
            <ArrivingBar file={file} />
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
