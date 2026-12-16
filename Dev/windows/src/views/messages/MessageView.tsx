import type { FileCard, Message } from "../../bindings";
import { fileStatus } from "../../model/fileWording";
import { Icon } from "../controls/Icon";
import { CopyButton, FileName, InlineError } from "../controls/controls";
import { type Attempts, useAttempt, useStore } from "../useStore";
import { ArrivingBar, FileActionButton, KeepButton, Preview } from "./fileParts";

/** One message, drawn for its content, with Copy and Keep beside it on hover or focus. */
export function MessageView({ message, found }: { message: Message; found?: boolean }) {
  const store = useStore();
  const tries = useAttempt();
  const content = message.content;
  const classes = ["message", message.isMine ? "is-mine" : "", found ? "is-found" : ""].filter(Boolean).join(" ");
  return (
    <div className={classes} data-message-id={message.id}>
      <div className="message-line">
        {content.kind === "text" ? (
          <p className="bubble selectable">{content.text}</p>
        ) : content.file.image ? (
          <ImageCard message={message} file={content.file} tries={tries} />
        ) : (
          <FileCardView file={content.file} tries={tries} />
        )}
        <div className={message.kept ? "message-tools is-kept" : "message-tools"}>
          {content.kind === "text" && (
            <CopyButton compact label="Copy" copy={() => store.copy(content.text)} onError={tries.fail} />
          )}
          <KeepButton message={message} attempt={tries.attempt} />
        </div>
      </div>
      <InlineError text={tries.error} />
    </div>
  );
}

export function FileCardView({ file, tries }: { file: FileCard; tries: Attempts }) {
  const store = useStore();
  return (
    <div className="card file-card">
      <div className="file-row">
        <Icon name="file" size={20} className="file-icon" />
        <div className="file-text">
          <FileName name={file.name} className="strong" />
          <span className="file-status">{fileStatus(file, store.progress.get(file.hash), store.holderNames(file))}</span>
        </div>
        <FileActionButton file={file} attempt={tries.attempt} />
      </div>
      <ArrivingBar file={file} />
    </div>
  );
}

const cardMax = 380;
const cardMin = 240;
const previewMax = 300;

export function ImageCard({ message, file, tries }: { message: Message; file: FileCard; tries: Attempts }) {
  const store = useStore();
  const info = file.image;
  if (!info) throw new Error("ImageCard needs an image.");
  const ratio = Math.max(info.width, 1) / Math.max(info.height, 1);
  const width = Math.min(cardMax, Math.max(cardMin, previewMax * ratio));
  const height = Math.min(previewMax, width / ratio);
  const text = info.text;
  return (
    <div className="card image-card" style={{ width }}>
      <button
        type="button"
        className="image-button"
        style={{ aspectRatio: `${width} / ${height}` }}
        aria-label={`Image ${file.name}`}
        title="Open it large"
        onClick={() => store.view(message)}
      >
        <Preview message={message} name={file.name} fit="contain" />
      </button>
      {text !== null && text !== "" && (
        <div className="image-row">
          <Icon name="text" className="image-row-icon" />
          <p className="image-text selectable">{text.replaceAll("\n", " / ")}</p>
          <CopyButton label="Copy text" copy={() => store.copy(text)} onError={tries.fail} />
        </div>
      )}
      {file.here.kind !== "yes" && (
        <div className="image-row">
          <span className="file-status">{fileStatus(file, store.progress.get(file.hash), store.holderNames(file))}</span>
          <FileActionButton file={file} attempt={tries.attempt} />
        </div>
      )}
    </div>
  );
}
