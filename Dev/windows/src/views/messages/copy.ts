import type { Message } from "../../bindings";
import { ocrOf } from "../../model/format";
import type { Store } from "../../model/store";
import type { MenuItem } from "../controls/controls";
import type { Attempts } from "../useStore";

export interface CopyAction {
  label: string;
  copy: () => Promise<unknown>;
}

/** First is the hover button and keyboard action. An image also has its original file. */
export function copyActions(store: Store, message: Message): CopyAction[] {
  const content = message.content;
  if (content.kind === "text") return [{ label: "Copy", copy: () => store.copy(content.text) }];
  if (content.file.here.kind !== "yes") return [];
  const file = { label: "Copy file", copy: () => store.host.commands.copyFiles([message.id]) };
  return content.file.kind === "image"
    ? [{ label: "Copy image", copy: () => store.host.commands.copyImage(message.id) }, file]
    : [file];
}

export function copyMenu(actions: CopyAction[], tries: Attempts): MenuItem[] {
  return actions.map(({ label, copy }) => ({ label, icon: "copy", run: () => tries.attempt(copy) }));
}

export function fileMenu(store: Store, message: Message, tries: Attempts): MenuItem[] {
  if (message.content.kind !== "file") return [];
  const { here, kind } = message.content.file;
  if (here.kind !== "yes") return [];
  const items: MenuItem[] = [];
  if (kind === "pdf" || kind === "other") {
    items.push({ label: "Open", icon: "open", run: () => tries.attempt(() => store.openFile(message.id)) });
  }
  items.push({ label: "Save As…", icon: "down", run: () => tries.attempt(() => store.host.commands.saveAs(message.id)) });
  return items;
}

/** Text already received with a preview is usable even before the original arrives. */
export function imageTextMenu(store: Store, message: Message, tries: Attempts): MenuItem[] {
  if (message.content.kind !== "file" || !message.content.file.image) return [];
  const file = message.content.file;
  const { markdown, text } = ocrOf(file);
  const items: MenuItem[] = [];
  if (markdown) items.push({ label: "Copy Markdown", icon: "copy", run: () => tries.attempt(() => store.copy(markdown)) });
  if (text) items.push({ label: "Copy text", icon: "copy", run: () => tries.attempt(() => store.copy(text)) });
  if (file.here.kind === "yes" && !store.recognizing.has(message.id)) {
    items.push({ label: "Recognize text", icon: "text", run: () => void store.recognize(message.id) });
  }
  return items;
}

export function selectionCopy(store: Store): CopyAction | undefined {
  const ids = store.selection.ids;
  if (!ids.size) return;
  const messages = store.timeline.messages.filter((item) => ids.has(item.id));
  if (messages.length !== ids.size) return;
  if (messages.length === 1) return copyActions(store, messages[0]!)[0];
  if (!messages.every((item) => item.content.kind === "file" && item.content.file.here.kind === "yes")) return;
  return {
    label: `Copy ${messages.length} files`,
    copy: () => store.host.commands.copyFiles(messages.map((item) => item.id)),
  };
}
