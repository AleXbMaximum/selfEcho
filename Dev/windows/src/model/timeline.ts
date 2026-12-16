import type { Conversation, FileKind, Filter, Message, Page } from "../bindings";
import { belongsTo, conversationKey } from "./conversation";

const kinds: Record<Exclude<Filter, "everything">, FileKind> = {
  images: "image",
  videos: "video",
  pdfs: "pdf",
  otherFiles: "other",
};

/**
 * The loaded stretch of one `Filter` of one conversation, oldest first, kept current by the core's
 * events.
 *
 * Each message remembers the event number its state is as of. A page read after event `n` is as
 * of `n`; an event changes a message only when it is newer than what is shown. That makes the order
 * in which a page and the events around it reach the window irrelevant.
 *
 * Every change replaces `messages`, so a view can tell a changed list by its identity.
 */
export class Timeline {
  messages: readonly Message[] = [];
  hasOlder = false;
  isLoaded = false;
  isLoadingOlder = false;
  loadError: string | null = null;

  private readonly asOf = new Map<string, number>();
  private readsInFlight = 0;
  /** What events said about each message while a read was in flight; `null` is expired. */
  private readonly journal = new Map<string, { message: Message | null; number: number }>();

  constructor(
    readonly conversation: Conversation,
    readonly filter: Filter,
  ) {}

  /** Tells this timeline from one of another conversation or filter. */
  get key() {
    return `${conversationKey(this.conversation)}|${this.filter}`;
  }

  accepts(message: Message): boolean {
    if (!belongsTo(this.conversation, message)) return false;
    if (this.filter === "everything") return true;
    if (message.content.kind === "text") return false;
    return message.content.file.kind === kinds[this.filter];
  }

  beginRead(older: boolean) {
    this.readsInFlight += 1;
    if (older) this.isLoadingOlder = true;
  }

  failRead(older: boolean, error: string) {
    this.endRead(older);
    this.loadError = error;
  }

  /** Takes the newest page, read once every event up to `number` had been sent. */
  takeNewest(page: Page, number: number) {
    const fresh = this.settle(page.messages, number);
    const freshIds = new Set(fresh.map((m) => m.id));
    const later = this.messages.filter((m) => !freshIds.has(m.id) && this.stamp(m.id) > number);
    let messages = fresh;
    for (const message of later) messages = inOrder(messages, message);
    this.messages = messages;
    this.hasOlder = page.hasOlder;
    this.isLoaded = true;
    this.loadError = null;
    this.endRead(false);
  }

  /** Takes the page before the first loaded message. */
  takeOlder(page: Page, number: number) {
    const present = new Set(this.messages.map((m) => m.id));
    const older = this.settle(page.messages, number).filter((m) => !present.has(m.id));
    this.messages = [...older, ...this.messages];
    this.hasOlder = page.hasOlder;
    this.loadError = null;
    this.endRead(true);
  }

  add(added: readonly Message[], number: number) {
    if (!this.isTracking) return;
    for (const message of added) {
      if (!this.accepts(message)) continue;
      this.record(message.id, message, number);
      const index = this.indexOf(message.id);
      if (index >= 0) {
        this.replace(index, message, number);
      } else if (this.isWithinLoadedRange(message)) {
        this.asOf.set(message.id, number);
        this.messages = inOrder(this.messages, message);
      }
    }
  }

  change(changed: readonly Message[], number: number) {
    for (const message of changed) {
      this.record(message.id, message, number);
      const index = this.indexOf(message.id);
      if (index >= 0) this.replace(index, message, number);
    }
  }

  expire(ids: readonly string[], number: number) {
    const gone = new Set(ids);
    for (const id of ids) {
      this.record(id, null, number);
      this.asOf.delete(id);
    }
    if (this.messages.some((m) => gone.has(m.id))) {
      this.messages = this.messages.filter((m) => !gone.has(m.id));
    }
  }

  /** The result of a call such as `sendText`, made after event `number`. */
  place(message: Message, number: number) {
    if (!this.isTracking || !this.accepts(message)) return;
    const index = this.indexOf(message.id);
    if (index >= 0) {
      this.replace(index, message, number);
    } else {
      this.asOf.set(message.id, number);
      this.messages = inOrder(this.messages, message);
    }
  }

  /** A timeline nobody has opened stays empty until its first read. */
  private get isTracking() {
    return this.isLoaded || this.readsInFlight > 0;
  }

  /** A message nothing has dated yet is older than every event. */
  private stamp(id: string) {
    return this.asOf.get(id) ?? 0;
  }

  private settle(read: readonly Message[], number: number): Message[] {
    const settled: Message[] = [];
    for (const message of read) {
      const entry = this.journal.get(message.id);
      if (entry && entry.number > number) {
        if (entry.message) {
          this.asOf.set(message.id, entry.number);
          settled.push(entry.message);
        }
        continue;
      }
      const index = this.indexOf(message.id);
      const shown = this.messages[index];
      if (shown && this.stamp(message.id) > number) {
        settled.push(shown);
        continue;
      }
      this.asOf.set(message.id, number);
      settled.push(message);
    }
    return settled;
  }

  private replace(index: number, message: Message, number: number) {
    if (this.stamp(message.id) >= number) return;
    this.asOf.set(message.id, number);
    const messages = [...this.messages];
    messages[index] = message;
    this.messages = messages;
  }

  private record(id: string, message: Message | null, number: number) {
    if (this.readsInFlight === 0) return;
    this.journal.set(id, { message, number });
  }

  private endRead(older: boolean) {
    this.readsInFlight -= 1;
    if (older) this.isLoadingOlder = false;
    if (this.readsInFlight === 0) this.journal.clear();
  }

  private indexOf(id: string) {
    return this.messages.findIndex((m) => m.id === id);
  }

  /** A message older than the first loaded one belongs to a page not read yet. */
  private isWithinLoadedRange(message: Message) {
    const first = this.messages[0];
    if (!this.hasOlder || !first) return true;
    return message.atMs >= first.atMs;
  }
}

/** After the last message sent at or before it, so equal times keep the order they arrived in. */
function inOrder(messages: readonly Message[], message: Message): Message[] {
  let index = 0;
  messages.forEach((m, i) => {
    if (m.atMs <= message.atMs) index = i + 1;
  });
  return [...messages.slice(0, index), message, ...messages.slice(index)];
}
