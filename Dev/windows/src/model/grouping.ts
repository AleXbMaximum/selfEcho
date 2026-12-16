import type { Message } from "../bindings";
import { type Calendar, isSameDay, systemCalendar } from "./format";

/** Messages in a row from one sender to the same recipients, shown under one name and time. */
export interface MessageGroup {
  readonly id: string;
  readonly from: string;
  readonly fromName: string;
  readonly isMine: boolean;
  readonly atMs: number;
  /** The one device the messages are for, or `null` for everyone. */
  readonly to: Message["to"];
  readonly messages: Message[];
}

/** One calendar day of groups. */
export interface DaySection {
  readonly id: string;
  readonly dayMs: number;
  readonly groups: MessageGroup[];
}

/** A pause this long starts a new group even from the same sender. */
export const groupPause = 10 * 60 * 1000;

function group(message: Message): MessageGroup {
  return {
    id: message.id,
    from: message.from,
    fromName: message.fromName,
    isMine: message.isMine,
    atMs: message.atMs,
    to: message.to,
    messages: [message],
  };
}

/** Splits messages, oldest first, by day, then by sender, recipient and pause. */
export function sections(messages: readonly Message[], calendar: Calendar = systemCalendar()): DaySection[] {
  const days: DaySection[] = [];
  for (const message of messages) {
    const section = days.at(-1);
    if (section && isSameDay(section.dayMs, message.atMs, calendar)) {
      const last = section.groups.at(-1);
      const previous = last?.messages.at(-1);
      const together =
        last && previous && last.from === message.from && last.to?.id === message.to?.id && message.atMs - previous.atMs < groupPause;
      if (last && together) {
        last.messages.push(message);
      } else {
        section.groups.push(group(message));
      }
    } else {
      days.push({ id: message.id, dayMs: message.atMs, groups: [group(message)] });
    }
  }
  return days;
}
