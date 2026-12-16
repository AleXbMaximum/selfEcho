import type { Conversation, Device, Message } from "../bindings";

export const everyone: Conversation = { kind: "all" };

export function withDevice(device: string): Conversation {
  return { kind: "with", device };
}

/** The same conversation as text, for keys, maps and the `data-conversation` of a sidebar entry. */
export function conversationKey(conversation: Conversation): string {
  return conversation.kind === "all" ? "all" : `with:${conversation.device}`;
}

export function conversationOfKey(key: string): Conversation | null {
  if (key === "all") return everyone;
  const device = key.startsWith("with:") ? key.slice("with:".length) : "";
  return device === "" ? null : withDevice(device);
}

export function sameConversation(a: Conversation, b: Conversation) {
  return conversationKey(a) === conversationKey(b);
}

/** The `to` of a message sent there: the device's id, or `null` for everyone. */
export function recipientOf(conversation: Conversation): string | null {
  return conversation.kind === "all" ? null : conversation.device;
}

/**
 * Whether an event's message belongs to a conversation's pages. `With` repeats the core's query:
 * the direct messages from this device to that one and from that one to this one.
 */
export function belongsTo(conversation: Conversation, message: Message) {
  if (conversation.kind === "all") return true;
  if (message.to === null) return false;
  return message.isMine ? message.to.id === conversation.device : message.from === conversation.device;
}

/** "All", or the device's name; `null` for a device that has left the group. */
export function conversationTitle(conversation: Conversation, devices: readonly Device[]) {
  if (conversation.kind === "all") return "All";
  return devices.find((d) => d.id === conversation.device)?.name ?? null;
}

/** Whom a message sent there reaches, inside a sentence: "everyone", "Lab PC". */
export function recipientName(conversation: Conversation, devices: readonly Device[]) {
  if (conversation.kind === "all") return "everyone";
  return devices.find((d) => d.id === conversation.device)?.name ?? "a device that left the group";
}

/** Where a message can be sent on from `open`: everyone, then each other device, never where it already is. */
export function sendTargets(devices: readonly Device[], open: Conversation): Conversation[] {
  const all = [everyone, ...devices.filter((d) => !d.isThis).map((d) => withDevice(d.id))];
  return all.filter((target) => !sameConversation(target, open));
}
