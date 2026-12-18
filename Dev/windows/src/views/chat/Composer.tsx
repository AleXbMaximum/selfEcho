import { useEffect, useLayoutEffect, useRef, useSyncExternalStore } from "react";
import { returnKey } from "../../model/composerKeys";
import { conversationKey, recipientName } from "../../model/conversation";
import { Icon } from "../controls/Icon";
import { InfoBar } from "../controls/controls";
import { useAttempt, useStore } from "../useStore";

const maxFieldHeight = 140;

/**
 * The message field for the open conversation: Enter sends, Shift+Enter starts a line, a paste of
 * files or an image asks before sending. Each conversation keeps its own unsent text.
 */
export function Composer() {
  const store = useStore();
  const key = conversationKey(store.conversation);
  const text = useSyncExternalStore(store.subscribeDraft, store.getDraft);
  const sending = store.sendingDraft;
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
  }, [key]);

  const to = recipientName(store.conversation, store.devices);
  const trimmed = text.trim();

  const send = () => attempt(() => store.sendDraft());

  return (
    <div className="composer">
      {error && <InfoBar tone="error" text={error} onDismiss={clear} />}
      <div className="composer-box">
        <textarea
          key={key}
          ref={field}
          className="composer-field"
          rows={1}
          value={text}
          readOnly={sending}
          placeholder={`Message ${to}`}
          aria-label={`Message ${to}`}
          onChange={(e) => store.setDraft(e.target.value)}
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
        <button
          type="button"
          className="icon-button"
          aria-label={`Send files to ${to}`}
          title={`Send files to ${to} (Ctrl+O)`}
          onClick={() => attempt(() => store.attachFiles())}
        >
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
