import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { returnKey } from "../../model/composerKeys";
import { Icon } from "../controls/Icon";
import { InfoBar } from "../controls/controls";
import { useAttempt, useStore } from "../useStore";

const maxFieldHeight = 140;

/** The message field: Enter sends, Shift+Enter starts a line, a paste of files or an image sends them. */
export function Composer() {
  const store = useStore();
  const [text, setText] = useState("");
  const [sending, setSending] = useState(false);
  const { error, attempt, clear } = useAttempt();
  const field = useRef<HTMLTextAreaElement>(null);

  useLayoutEffect(() => {
    const el = field.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(maxFieldHeight, el.scrollHeight)}px`;
  }, [text]);

  useEffect(() => {
    field.current?.focus();
  }, []);

  const trimmed = text.trim();

  const send = () => {
    if (trimmed === "" || sending) return;
    setSending(true);
    attempt(async () => {
      try {
        await store.sendText(trimmed);
        setText("");
      } finally {
        setSending(false);
      }
    });
  };

  return (
    <div className="composer">
      {error && <InfoBar tone="error" text={error} onDismiss={clear} />}
      <div className="composer-box">
        <textarea
          ref={field}
          className="composer-field"
          rows={1}
          value={text}
          readOnly={sending}
          placeholder="Message, or drop files here"
          aria-label="Message"
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => {
            if (e.key !== "Enter") return;
            // 229 is what a key press reports while an input method composes.
            const composing = e.nativeEvent.isComposing || e.keyCode === 229;
            if (returnKey(e.shiftKey, composing) === "send") {
              e.preventDefault();
              send();
            }
          }}
          onPaste={(e) => {
            const data = e.clipboardData;
            const hasFiles = data.types.includes("Files") || [...data.items].some((item) => item.kind === "file");
            if (!hasFiles) return;
            e.preventDefault();
            attempt(() => store.sendClipboard());
          }}
        />
        <button type="button" className="icon-button" aria-label="Send files" title="Send files (Ctrl+O)" onClick={() => attempt(() => store.attachFiles())}>
          <Icon name="attach" />
        </button>
        <button
          type="button"
          className="icon-button accent"
          aria-label="Send"
          title="Send (Enter)"
          disabled={trimmed === "" || sending}
          onClick={send}
        >
          <Icon name="send" />
        </button>
      </div>
    </div>
  );
}
