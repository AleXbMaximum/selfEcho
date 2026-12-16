import type { Conversation } from "../../bindings";
import { conversationOfKey } from "../../model/conversation";

/** The sidebar entry under a point of the window, in CSS pixels from its top left corner; `null` anywhere else. */
export function entryAt(x: number, y: number): Conversation | null {
  const key = document.elementFromPoint(x, y)?.closest<HTMLElement>("[data-conversation]")?.dataset.conversation;
  return key === undefined ? null : conversationOfKey(key);
}
