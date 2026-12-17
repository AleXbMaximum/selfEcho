import { useState } from "react";
import type { FileCard, Message } from "../../bindings";
import { actionShortTitle, actionTitle, type FileAction, fileAction } from "../../model/fileWording";
import type { Ocr } from "../../model/format";
import { fraction } from "../../model/progress";
import type { Store } from "../../model/store";
import { Icon } from "../controls/Icon";
import { CopyButton, ProgressBar } from "../controls/controls";
import { useStore } from "../useStore";

export function perform(store: Store, action: FileAction, hash: string): Promise<unknown> {
  switch (action.kind) {
    case "show":
      return store.reveal(action.path);
    case "get":
      return store.getFile(hash);
    case "stop":
      return store.stopFile(hash);
    case "putBack":
      return store.putBack(hash);
  }
}

/** The one action a file's place offers. Stopping is an icon, since it sits beside a progress line. */
export function FileActionButton({ file, attempt }: { file: FileCard; attempt: (work: () => Promise<unknown>) => void }) {
  const store = useStore();
  const action = fileAction(file.here);
  const platform = store.host.info.platform;
  const run = () => attempt(() => perform(store, action, file.hash));
  if (action.kind === "stop") {
    return (
      <button type="button" className="icon-button" aria-label={`Stop receiving ${file.name}`} title="Stop receiving" onClick={run}>
        <Icon name="close" />
      </button>
    );
  }
  return (
    <button type="button" className="button small" aria-label={`${actionTitle(action, platform)}: ${file.name}`} title={actionTitle(action, platform)} onClick={run}>
      {actionShortTitle(action, platform)}
    </button>
  );
}

/** While a file arrives: from its progress events, or before the first one, from where the message says it is. */
export function ArrivingBar({ file }: { file: FileCard }) {
  const store = useStore();
  if (file.here.kind !== "arriving") return null;
  const progress = store.progress.get(file.hash);
  const value = progress ? fraction(progress) : file.size === 0 ? 0 : file.here.done / file.size;
  return <ProgressBar value={value} label={`Arriving: ${file.name}`} />;
}

export function KeepButton({ message, attempt }: { message: Message; attempt: (work: () => Promise<unknown>) => void }) {
  const store = useStore();
  return (
    <button
      type="button"
      className={message.kept ? "icon-button small keep is-kept" : "icon-button small keep"}
      aria-label="Keep"
      aria-pressed={message.kept}
      title={message.kept ? "Kept on every device. Click to stop keeping." : "Keep on every device"}
      onClick={() => attempt(() => store.setKept(message, !message.kept))}
    >
      <Icon name={message.kept ? "pinned" : "pin"} />
    </button>
  );
}

/** An image's preview from the host, or a line saying it cannot be shown. */
export function Preview({ message, name, fit }: { message: Message; name: string; fit: "contain" | "cover" }) {
  const store = useStore();
  const [failed, setFailed] = useState(false);
  if (failed) {
    return (
      <span className="preview-missing">
        <Icon name="image" size={20} />
        The preview could not be shown.
      </span>
    );
  }
  return (
    <img
      className={`preview preview-${fit}`}
      src={store.previewUrl(message)}
      alt={`Preview of ${name}`}
      loading="lazy"
      decoding="async"
      draggable={false}
      onError={() => setFailed(true)}
    />
  );
}

/** Copies what text recognition read: the Markdown and the plain text, each when there is one. */
export function OcrCopyButtons({ ocr, onError }: { ocr: Ocr; onError: (error: unknown) => void }) {
  const store = useStore();
  return (
    <>
      {ocr.markdown !== "" && <CopyButton accent label="Copy Markdown" copy={() => store.copy(ocr.markdown)} onError={onError} />}
      {ocr.text !== "" && <CopyButton label="Copy text" copy={() => store.copy(ocr.text)} onError={onError} />}
    </>
  );
}
