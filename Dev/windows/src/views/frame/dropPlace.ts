import type { Conversation } from "../../bindings";
import { conversationOfKey } from "../../model/conversation";

/** Outside an entry, files go to the open chat. The local row must refuse them instead. */
export function entryAt(x: number, y: number): Conversation | "local" | null {
  const entry = document.elementFromPoint(x, y)?.closest<HTMLElement>("[data-conversation], [data-this-device]");
  if (entry?.hasAttribute("data-this-device")) return "local";
  return entry?.dataset.conversation === undefined ? null : conversationOfKey(entry.dataset.conversation);
}
