import { type MouseEvent, useRef, useState } from "react";
import type { FileCard, FileKind, Message } from "../../bindings";
import { recipientName, sendTargets } from "../../model/conversation";
import { counted, ocrOf, videoLength } from "../../model/format";
import { actionTitle, type FileAction, fileAction, fileStatus } from "../../model/fileWording";
import type { Store } from "../../model/store";
import { pressMessage } from "../chat/messageDrag";
import { Icon, type IconName } from "../controls/Icon";
import { CopyButton, Dialog, FileName, InlineError, Menu, type MenuItem, type MenuSection } from "../controls/controls";
import { type Attempts, useAttempt, useStore } from "../useStore";
import { copyActions, copyMenu, fileMenu, imageTextMenu, selectionCopy } from "./copy";
import { ArrivingBar, FileActionButton, KeepButton, OcrCopyButtons, perform, Preview } from "./fileParts";

export const kindIcons: Record<FileKind, IconName> = { image: "image", video: "video", pdf: "pdf", other: "file" };

/** An image opens large and a video plays, also one sent without a poster. */
function opens(message: Message) {
  return message.content.kind === "file" && (message.content.file.image !== null || message.content.file.kind === "video");
}

/** A click on these does what they do; elsewhere on a message it chooses the message. */
const controls = "button, a, input, textarea, select, video, .selectable";

/**
 * One message, drawn for its content. Ctrl+click and Shift+click choose it with others, dragging
 * it onto a sidebar entry sends it there, and its menu, from the More button or a right click,
 * offers the same and the rest of what can be done with it.
 */
export function MessageView({ message, found }: { message: Message; found?: boolean }) {
  const store = useStore();
  const tries = useAttempt();
  const [menuAt, setMenuAt] = useState<{ x: number; y: number } | null>(null);
  const [recalling, setRecalling] = useState<readonly string[] | null>(null);
  const content = message.content;
  const dragStart = useRef<{ x: number; y: number } | null>(null);
  const primary = copyActions(store, message)[0];
  const selected = store.selection.ids.has(message.id);
  const classes = ["message", message.isMine ? "is-mine" : "", found ? "is-found" : "", selected ? "is-selected" : ""].filter(Boolean).join(" ");

  const choose = (e: MouseEvent) => {
    // The menu is in a portal, whose clicks pass through the message in React but not in the page.
    if (!(e.target instanceof Node) || !e.currentTarget.contains(e.target)) return;
    const toggle = e.ctrlKey || e.metaKey;
    if (toggle || e.shiftKey) {
      e.preventDefault();
      e.stopPropagation();
      store.select(message.id, { toggle, range: e.shiftKey });
    }
  };

  return (
    <>
      <div
        className={classes}
        data-message-id={message.id}
        onPointerDown={(e) => pressMessage(store, message.id, e.nativeEvent)}
        onClickCapture={choose}
        onClick={(e) => {
          if (e.target instanceof Element && e.target.closest(controls)) return;
          store.select(message.id, { toggle: false, range: false });
        }}
        onContextMenu={(e) => {
          if (e.target instanceof Element && e.target.closest(".selectable") && window.getSelection()?.toString()) return;
          e.preventDefault();
          setMenuAt({ x: e.clientX, y: e.clientY });
        }}
      >
        <div className="message-line">
          {content.kind === "text" ? (
            <p className="bubble selectable">{content.text}</p>
          ) : content.file.image ? (
            <ImageCard message={message} file={content.file} tries={tries} />
          ) : content.file.video ? (
            <VideoCard message={message} file={content.file} tries={tries} />
          ) : (
            <FileCardView message={message} file={content.file} tries={tries} />
          )}
          <div className={message.kept ? "message-tools is-kept" : "message-tools"}>
            {content.kind === "text" && (
              <span className="forward-grip" title="Drag to a conversation to forward" aria-label="Drag to forward">
                <Icon name="sendTo" />
              </span>
            )}
            {content.kind === "file" && primary && (
              <button
                type="button"
                className="icon-button small file-grip"
                title="Drag the file to Explorer or another app. Click to save a copy."
                aria-label="Save As or drag file"
                onPointerDown={(e) => {
                  if (e.button !== 0) return;
                  dragStart.current = { x: e.clientX, y: e.clientY };
                  e.currentTarget.setPointerCapture(e.pointerId);
                }}
                onPointerMove={(e) => {
                  const start = dragStart.current;
                  if (!start || !(e.buttons & 1) || Math.hypot(e.clientX - start.x, e.clientY - start.y) < 5) return;
                  dragStart.current = null;
                  e.currentTarget.releasePointerCapture(e.pointerId);
                  tries.attempt(() => store.dragFile(message.id));
                }}
                onPointerCancel={() => { dragStart.current = null; }}
                onClick={(e) => {
                  if (dragStart.current || e.detail === 0) tries.attempt(() => store.host.commands.saveAs(message.id));
                  dragStart.current = null;
                }}
              >
                <Icon name="down" />
              </button>
            )}
            {primary && <CopyButton compact {...primary} onError={tries.fail} />}
            <KeepButton message={message} attempt={tries.attempt} />
            <button
              type="button"
              className="icon-button small"
              aria-label="More"
              aria-haspopup="menu"
              aria-expanded={menuAt !== null}
              title="More, including Send to"
              onClick={(e) => {
                const box = e.currentTarget.getBoundingClientRect();
                setMenuAt({ x: box.left, y: box.bottom });
              }}
            >
              <Icon name="more" />
            </button>
          </div>
        </div>
        {selected && <span className="visually-hidden">Selected</span>}
        {store.recognizing.has(message.id) && <span role="status">Recognizing text…</span>}
        <InlineError text={store.ocrErrors.get(message.id) ?? tries.error} />
        {menuAt && (
          <Menu at={menuAt} label="Message" sections={messageMenu(store, message, tries, setRecalling)} onClose={() => setMenuAt(null)} />
        )}
      </div>
      {recalling && <RecallDialog ids={recalling} onClose={() => setRecalling(null)} />}
    </>
  );
}

/** What can be done with a message; Send to takes the selection when the message is in it. */
function messageMenu(
  store: Store,
  message: Message,
  tries: Attempts,
  askRecall: (ids: readonly string[]) => void,
): MenuSection[] {
  const ids = store.carried(message.id);
  const multiple = ids.length > 1 && selectionCopy(store);
  const first: MenuItem[] = copyMenu(multiple ? [multiple] : copyActions(store, message), tries);
  const content = message.content;
  if (content.kind === "file") {
    const file = content.file;
    first.push(...fileMenu(store, message, tries));
    if (opens(message)) {
      const video = file.kind === "video";
      first.push({ label: video ? "Play" : "Open", icon: video ? "play" : "open", run: () => store.view(message) });
    }
    const action = fileAction(file.here);
    const icons: Record<FileAction["kind"], IconName> = { show: "reveal", get: "down", stop: "close", putBack: "folder" };
    first.push({
      label: actionTitle(action, store.host.info.platform),
      icon: icons[action.kind],
      run: () => tries.attempt(() => perform(store, action, file.hash)),
    });
    first.push(...imageTextMenu(store, message, tries));
  }
  first.push({
    label: message.kept ? "Don't keep" : "Keep",
    icon: message.kept ? "pinned" : "pin",
    run: () => tries.attempt(() => store.setKept(message, !message.kept)),
  });
  const sections: MenuSection[] = [{ items: first }];
  const sendTo = sendToSection(store, ids);
  if (sendTo) sections.push(sendTo);
  sections.push({
    items: [{
      label: ids.length > 1 ? "Recall " + counted(ids.length, "message", "messages") : "Recall",
      icon: "recall",
      danger: true,
      run: () => askRecall(ids),
    }],
  });
  return sections;
}

/** Recalling removes the messages from every device, which nothing undoes, so it asks first. */
function RecallDialog({ ids, onClose }: { ids: readonly string[]; onClose: () => void }) {
  const store = useStore();
  const what = counted(ids.length, "message", "messages");
  return (
    <Dialog label={`Recall ${what}?`} className="confirm" onClose={onClose}>
      <div className="confirm-body">
        <h2>Recall {what} from every device?</h2>
        <p>
          {ids.length > 1
            ? "Every device deletes them, along with any copies selfEcho saved of their files."
            : "Every device deletes it, along with any copy selfEcho saved of its file."}{" "}
          This cannot be undone.
        </p>
      </div>
      <div className="confirm-buttons">
        <button
          type="button"
          className="button accent danger-fill"
          onClick={() => {
            onClose();
            void store.recall(ids);
          }}
        >
          Recall
        </button>
        <button type="button" className="button" data-autofocus onClick={onClose}>
          Cancel
        </button>
      </div>
    </Dialog>
  );
}

/** Everyone and each other device but the open conversation; `null` when there is nowhere else. */
export function sendToSection(store: Store, ids: readonly string[]): MenuSection | null {
  const targets = sendTargets(store.devices, store.conversation);
  if (targets.length === 0) return null;
  return {
    label: ids.length > 1 ? `Send ${counted(ids.length, "message", "messages")} to` : "Send to",
    items: targets.map((target) => ({
      key: target.kind === "all" ? "all" : target.device,
      label: target.kind === "all" ? "Everyone" : recipientName(target, store.devices),
      icon: "sendTo",
      run: () => void store.sendOn(ids, target),
    })),
  };
}

export function FileCardView({ message, file, tries }: { message: Message; file: FileCard; tries: Attempts }) {
  const store = useStore();
  return (
    <div className="card file-card">
      <div className="file-row">
        <Icon name={kindIcons[file.kind]} size={24} className={`file-icon kind-${file.kind}`} />
        <div className="file-text">
          <FileName name={file.name} className="strong" />
          <span className="file-status">{fileStatus(file, store.progress.get(file.hash), store.holderNames(file))}</span>
        </div>
        {file.kind === "video" && file.here.kind === "yes" && (
          <button type="button" className="button small" aria-label={`Play ${file.name}`} onClick={() => store.view(message)}>
            Play
          </button>
        )}
        <FileActionButton file={file} attempt={tries.attempt} />
      </div>
      <ArrivingBar file={file} />
    </div>
  );
}

const cardMax = 380;
const cardMin = 240;
const previewMax = 300;

/** The size a preview of `width` by `height` takes in the timeline. */
function cardSize(width: number, height: number) {
  const ratio = Math.max(width, 1) / Math.max(height, 1);
  const cardWidth = Math.min(cardMax, Math.max(cardMin, previewMax * ratio));
  return { width: cardWidth, height: Math.min(previewMax, cardWidth / ratio) };
}

/** Where the file is and its one action, under a preview while the file is not here. */
function MediaStatus({ file, tries }: { file: FileCard; tries: Attempts }) {
  const store = useStore();
  if (file.here.kind === "yes") return null;
  return (
    <>
      <div className="media-row">
        <span className="file-status">{fileStatus(file, store.progress.get(file.hash), store.holderNames(file))}</span>
        <FileActionButton file={file} attempt={tries.attempt} />
      </div>
      <ArrivingBar file={file} />
    </>
  );
}

export function ImageCard({ message, file, tries }: { message: Message; file: FileCard; tries: Attempts }) {
  const store = useStore();
  const info = file.image;
  if (!info) throw new Error("ImageCard needs an image.");
  const { width, height } = cardSize(info.width, info.height);
  const ocr = ocrOf(file);
  return (
    <div className="card media-card" style={{ width }}>
      <button
        type="button"
        className="media-button"
        style={{ aspectRatio: `${width} / ${height}` }}
        aria-label={`Image ${file.name}`}
        title="Open it large"
        onClick={() => store.view(message)}
      >
        <Preview message={message} name={file.name} fit="contain" />
      </button>
      {ocr.summary !== "" && (
        <div className="image-ocr">
          <div className="image-ocr-line">
            <Icon name="text" className="media-row-icon" />
            <p className="image-text selectable">{ocr.summary.replaceAll("\n", " / ")}</p>
          </div>
          <div className="image-ocr-actions">
            <OcrCopyButtons ocr={ocr} onError={tries.fail} />
            <button type="button" className="button small" onClick={() => store.view(message)}>
              Inspect
            </button>
          </div>
        </div>
      )}
      <MediaStatus file={file} tries={tries} />
    </div>
  );
}

/** The poster the sender made, with a play mark and the length; it plays in the viewer. */
export function VideoCard({ message, file, tries }: { message: Message; file: FileCard; tries: Attempts }) {
  const store = useStore();
  const info = file.video;
  if (!info) throw new Error("VideoCard needs a video.");
  const { width, height } = cardSize(info.width, info.height);
  const length = videoLength(info.durationMs);
  return (
    <div className="card media-card" style={{ width }}>
      <button
        type="button"
        className="media-button video-button"
        style={{ aspectRatio: `${width} / ${height}` }}
        aria-label={`Video ${file.name}, ${length}`}
        title="Play it"
        onClick={() => store.view(message)}
      >
        <Preview message={message} name={file.name} fit="cover" />
        <span className="play-mark" aria-hidden="true">
          <Icon name="play" size={20} />
        </span>
        <span className="video-length" aria-hidden="true">
          {length}
        </span>
      </button>
      <MediaStatus file={file} tries={tries} />
    </div>
  );
}
