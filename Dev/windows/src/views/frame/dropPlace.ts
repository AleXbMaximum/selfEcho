import type { Conversation } from "../../bindings";
import { conversationOfKey } from "../../model/conversation";

/** What lies under a point of the window when something is dragged over it. */
export type DropPlace =
  | { readonly kind: "conversation"; readonly conversation: Conversation }
  /** The sidebar's row for this device, which takes nothing: it is not a conversation. */
  | { readonly kind: "thisDevice" }
  /** Outside every entry, where files go to the open chat. */
  | { readonly kind: "none" };

export function entryAt(x: number, y: number): DropPlace {
  const entry = document.elementFromPoint(x, y)?.closest<HTMLElement>("[data-conversation], [data-this-device]");
  if (entry?.hasAttribute("data-this-device")) return { kind: "thisDevice" };
  const conversation = entry?.dataset.conversation === undefined ? null : conversationOfKey(entry.dataset.conversation);
  return conversation === null ? { kind: "none" } : { kind: "conversation", conversation };
}
