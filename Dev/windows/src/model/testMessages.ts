// Test support: messages built the way `TimelineTests.swift` builds them.

import type { FileCard, Here, Message } from "../bindings";
import type { Calendar } from "./format";

export const base = 1_765_000_000_000;
export const minute = 60_000;
export const day = 24 * 60 * minute;

export const utc: Calendar = { locale: "en-US", timeZone: "UTC", hour12: false };

/** From "pc" unless `from` says otherwise; this device is "mac". `to` makes it a direct message to that device. */
export function message(id: string, at: number, options: { from?: string; to?: string; text?: string; kept?: boolean } = {}): Message {
  const from = options.from ?? "pc";
  return {
    id,
    from,
    fromName: from.toUpperCase(),
    to: options.to === undefined ? null : { id: options.to, name: options.to.toUpperCase() },
    isMine: from === "mac",
    atMs: base + at * minute,
    content: { kind: "text", text: options.text ?? "hello" },
    kept: options.kept ?? false,
    waitingFor: [],
  };
}

export function card(here: Here, options: Partial<FileCard> = {}): FileCard {
  return { hash: "h", name: "a.bin", size: 1000, kind: "other", image: null, video: null, here, holders: [], canGet: false, ...options };
}

export function fileMessage(id: string, at: number, file: FileCard): Message {
  return {
    id,
    from: "pc",
    fromName: "PC",
    to: null,
    isMine: false,
    atMs: base + at * minute,
    content: { kind: "file", file },
    kept: false,
    waitingFor: [],
  };
}

export function imageMessage(id: string, at: number): Message {
  return fileMessage(id, at, card({ kind: "waiting" }, { hash: `h-${id}`, name: `${id}.jpg`, kind: "image", image: { width: 10, height: 10, text: null, markdown: null } }));
}

export function videoMessage(id: string, at: number): Message {
  return fileMessage(id, at, card({ kind: "waiting" }, { hash: `h-${id}`, name: `${id}.mp4`, kind: "video", video: { width: 16, height: 9, durationMs: 1000 } }));
}

export function textOf(message: Message) {
  return message.content.kind === "text" ? message.content.text : "file";
}
