import { useState } from "react";
import type { FileCard, Message } from "../../bindings";
import { type Ocr, ocrOf } from "../../model/format";
import { InlineError } from "../controls/controls";
import { OcrCopyButtons } from "../messages/fileParts";
import { useAttempt, useStore } from "../useStore";

type Mode = "markdown" | "plain";

/** The form to show: the one asked for when the image has it, else the other. */
function shownMode(asked: Mode, ocr: Ocr): Mode {
  if (asked === "markdown") return ocr.markdown !== "" ? "markdown" : "plain";
  return ocr.text !== "" ? "plain" : "markdown";
}

/** The text read from an image, to copy or send on, and the button that reads it again. Key it by message id. */
export function OcrPanel({ message, file }: { message: Message; file: FileCard }) {
  const store = useStore();
  const tries = useAttempt();
  const [asked, setAsked] = useState<Mode>("markdown");
  const [recognizing, setRecognizing] = useState(false);
  const ocr = ocrOf(file);
  const mode = shownMode(asked, ocr);
  const shown = mode === "markdown" ? ocr.markdown : ocr.text;
  const hasOcr = ocr.summary !== "";

  const recognize = () => {
    setRecognizing(true);
    tries.attempt(async () => {
      try {
        await store.host.commands.recognizeImage(message.id);
      } finally {
        setRecognizing(false);
      }
    });
  };

  const sendAsText = () =>
    tries.attempt(async () => {
      await store.sendText(shown, store.conversation);
      store.view(null);
    });

  return (
    <section className="viewer-section">
      <div className="viewer-ocr-header">
        <h3>Text in the image</h3>
        {ocr.markdown !== "" && ocr.text !== "" && (
          <div className="viewer-segments" role="group" aria-label="Text format">
            {(["markdown", "plain"] as const).map((option) => (
              <button
                key={option}
                type="button"
                className={mode === option ? "viewer-segment is-active" : "viewer-segment"}
                aria-pressed={mode === option}
                onClick={() => setAsked(option)}
              >
                {option === "markdown" ? "Markdown" : "Plain"}
              </button>
            ))}
          </div>
        )}
      </div>
      {hasOcr ? (
        <>
          <pre className="viewer-ocr-box selectable">{shown}</pre>
          <div className="viewer-ocr-actions">
            <OcrCopyButtons ocr={ocr} onError={tries.fail} />
            <button type="button" className="button small" onClick={sendAsText}>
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
      <InlineError text={tries.error} />
    </section>
  );
}
