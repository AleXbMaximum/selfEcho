import { useState } from "react";
import type { FileCard, Message } from "../../bindings";
import { day, time, videoLength } from "../../model/format";
import { actionTitle, fileAction, fileStatus } from "../../model/fileWording";
import { Icon } from "../controls/Icon";
import { CopyButton, Dialog, InlineError } from "../controls/controls";
import { ArrivingBar, KeepButton, perform, Preview } from "../messages/fileParts";
import { type Attempts, useAttempt, useStore } from "../useStore";

/** An image large, or a video playing, with what can be done with its file. */
export function Viewer() {
  const store = useStore();
  const tries = useAttempt();
  const [ocrMode, setOcrMode] = useState<"markdown" | "plain">("markdown");
  const [recognizing, setRecognizing] = useState(false);
  const [fullFailed, setFullFailed] = useState<string | null>(null);
  const viewing = store.viewing;
  if (!viewing) return null;
  const message = store.current(viewing);
  if (message.content.kind !== "file") throw new Error("The viewer shows only images and videos.");
  const file = message.content.file;
  const action = fileAction(file.here);
  const platform = store.host.info.platform;
  const text = file.image?.text?.trim() ?? "";
  const markdown = file.image?.markdown?.trim() ?? "";
  const activeMode = ocrMode === "markdown" && markdown !== "" ? "markdown" : text !== "" ? "plain" : "markdown";
  const shownOcr = activeMode === "markdown" ? markdown : text;
  const hasOcr = text !== "" || markdown !== "";
  const close = () => store.view(null);
  const showFullImage = file.kind !== "video" && file.here.kind === "yes" && fullFailed !== message.id;

  const recognize = () => {
    setRecognizing(true);
    tries.attempt(async () => {
      try {
        await store.recognizeImage(message.id);
      } finally {
        setRecognizing(false);
      }
    });
  };

  return (
    <Dialog label={`${file.name} from ${message.fromName}`} className="viewer" onClose={close}>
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
            <button type="button" className="button" onClick={() => tries.attempt(() => store.openFile(action.path))}>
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
        <div className="viewer-stage">
          {file.kind === "video" ? (
            <VideoStage key={message.id} message={message} file={file} tries={tries} />
          ) : showFullImage ? (
            <img
              className="viewer-image"
              src={store.fileUrl(message)}
              alt={file.name}
              onError={() => setFullFailed(message.id)}
            />
          ) : (
            <Preview message={message} name={file.name} fit="contain" />
          )}
        </div>
        <aside className="viewer-aside">
          {file.image && (
            <section className="viewer-section">
              <div className="viewer-ocr-header">
                <h3>Text in the image</h3>
                {markdown !== "" && text !== "" && (
                  <div className="viewer-tabs" role="tablist">
                    <button
                      type="button"
                      className={activeMode === "markdown" ? "viewer-tab is-active" : "viewer-tab"}
                      onClick={() => setOcrMode("markdown")}
                    >
                      Markdown
                    </button>
                    <button
                      type="button"
                      className={activeMode === "plain" ? "viewer-tab is-active" : "viewer-tab"}
                      onClick={() => setOcrMode("plain")}
                    >
                      Plain
                    </button>
                  </div>
                )}
              </div>
              {hasOcr ? (
                <>
                  <pre className="viewer-ocr-box selectable">{shownOcr}</pre>
                  <div className="viewer-ocr-actions">
                    {markdown !== "" && <CopyButton accent label="Copy Markdown" copy={() => store.copy(markdown)} onError={tries.fail} />}
                    {text !== "" && <CopyButton label="Copy text" copy={() => store.copy(text)} onError={tries.fail} />}
                    <button
                      type="button"
                      className="button small"
                      onClick={() =>
                        tries.attempt(async () => {
                          await store.sendText(shownOcr, store.conversation);
                          close();
                        })
                      }
                    >
                      Send as text
                    </button>
                  </div>
                </>
              ) : (
                <p className="viewer-status">No text recognized yet.</p>
              )}
              {file.here.kind === "yes" && (
                <button type="button" className="button small" disabled={recognizing} onClick={recognize}>
                  {recognizing ? "Recognizing…" : hasOcr ? "Recognize again" : "Recognize text"}
                </button>
              )}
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

/**
 * The video from the host once it is here, and until then its poster. What WebView2 cannot decode,
 * such as HEVC from an iPhone without the codec installed, opens in the default player instead.
 */
function VideoStage({ message, file, tries }: { message: Message; file: FileCard; tries: Attempts }) {
  const store = useStore();
  const [cannotPlay, setCannotPlay] = useState(false);
  const here = file.here;
  if (here.kind !== "yes") {
    return file.video ? (
      <Preview message={message} name={file.name} fit="contain" />
    ) : (
      <p className="stage-note">
        <Icon name="video" size={32} />
        The video plays here once it is on this device.
      </p>
    );
  }
  if (cannotPlay) {
    return (
      <div className="stage-note" role="alert">
        <Icon name="video" size={32} />
        <p>This video can't play here.</p>
        <button type="button" className="button accent" onClick={() => tries.attempt(() => store.openFile(here.path))}>
          <Icon name="open" />
          Open
        </button>
      </div>
    );
  }
  return (
    <video
      className="viewer-video"
      src={store.fileUrl(message)}
      poster={file.video ? store.previewUrl(message) : undefined}
      controls
      autoPlay
      onError={() => setCannotPlay(true)}
      // Chromium can play the sound of a video whose picture it cannot decode without reporting an error.
      onLoadedMetadata={(e) => {
        if (e.currentTarget.videoWidth === 0) setCannotPlay(true);
      }}
    />
  );
}
