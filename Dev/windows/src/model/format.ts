// The words and numbers the interface shows. It formats what the core decided and adds nothing.

import type { Activity, Device, FileCard, Filter, Flow, Message, Platform } from "../bindings";

/** Where days begin and how times read. Tests pass a fixed one; the window uses `systemCalendar()`. */
export interface Calendar {
  readonly locale: string;
  /** An IANA zone; `undefined` is the system's. */
  readonly timeZone: string | undefined;
  readonly hour12: boolean;
}

let system: Calendar | undefined;

/** English words in the system's zone and clock. A system language that is not English still gets English dates, since every other word in the window is English. */
export function systemCalendar(): Calendar {
  if (!system) {
    const language = navigator.language;
    system = {
      locale: language.toLowerCase().startsWith("en") ? language : "en-US",
      timeZone: undefined,
      hour12: new Intl.DateTimeFormat(undefined, { hour: "numeric" }).resolvedOptions().hour12 === true,
    };
  }
  return system;
}

const formatters = new Map<string, Intl.DateTimeFormat>();

function formatter(calendar: Calendar, name: string, options: Intl.DateTimeFormatOptions, locale = calendar.locale) {
  const key = `${name}|${locale}|${calendar.timeZone ?? ""}|${calendar.hour12}`;
  let found = formatters.get(key);
  if (!found) {
    found = new Intl.DateTimeFormat(locale, { ...options, timeZone: calendar.timeZone });
    formatters.set(key, found);
  }
  return found;
}

interface CivilDay {
  year: number;
  month: number;
  day: number;
}

function civilDay(ms: number, calendar: Calendar): CivilDay {
  const parts = formatter(calendar, "civil", { year: "numeric", month: "numeric", day: "numeric" }, "en-US").formatToParts(ms);
  const part = (type: Intl.DateTimeFormatPartTypes) => {
    const value = parts.find((p) => p.type === type)?.value;
    if (value === undefined) throw new Error(`The date has no ${type}.`);
    return Number(value);
  };
  return { year: part("year"), month: part("month"), day: part("day") };
}

function sameCivilDay(a: CivilDay, b: CivilDay) {
  return a.year === b.year && a.month === b.month && a.day === b.day;
}

/** Counted on the civil date, so a day that is 23 or 25 hours long still has one yesterday. */
function previousCivilDay(day: CivilDay): CivilDay {
  const date = new Date(Date.UTC(day.year, day.month - 1, day.day - 1));
  return { year: date.getUTCFullYear(), month: date.getUTCMonth() + 1, day: date.getUTCDate() };
}

export function isSameDay(a: number, b: number, calendar: Calendar) {
  return sameCivilDay(civilDay(a, calendar), civilDay(b, calendar));
}

const units = ["KB", "MB", "GB", "TB"] as const;

function unitIndex(bytes: number) {
  let index = 0;
  let value = bytes / 1000;
  while (value >= 999.5 && index < units.length - 1) {
    value /= 1000;
    index += 1;
  }
  return index;
}

function scaled(bytes: number, index: number) {
  return bytes / 1000 ** (index + 1);
}

function number(value: number) {
  if (value < 9.95) {
    const tenths = Math.round(value * 10) / 10;
    return Number.isInteger(tenths) ? String(tenths) : tenths.toFixed(1);
  }
  return String(Math.round(value));
}

/** Decimal units, as Explorer and Finder show them: "312 MB", "1.4 MB", "8.2 GB". */
export function size(bytes: number) {
  if (bytes < 1000) return bytes === 1 ? "1 byte" : `${bytes} bytes`;
  const index = unitIndex(bytes);
  return `${number(scaled(bytes, index))} ${units[index]}`;
}

/** "218 of 312 MB", both in the unit of the whole. */
export function part(done: number, of: number) {
  if (of < 1000) return `${done} of ${of} bytes`;
  const index = unitIndex(of);
  return `${number(scaled(Math.min(done, of), index))} of ${number(scaled(of, index))} ${units[index]}`;
}

export function duration(seconds: number) {
  const whole = Math.ceil(seconds);
  if (whole < 60) return `${Math.max(whole, 1)} s`;
  if (whole < 3600) return `${Math.floor(whole / 60)} min`;
  const hours = Math.floor(whole / 3600);
  const minutes = Math.floor((whole % 3600) / 60);
  return minutes === 0 ? `${hours} h` : `${hours} h ${minutes} min`;
}

export function time(ms: number, calendar: Calendar = systemCalendar()) {
  return formatter(calendar, "time", {
    hour: "numeric",
    minute: "2-digit",
    hourCycle: calendar.hour12 ? "h12" : "h23",
  }).format(ms);
}

/** "Dec 14". */
export function shortDate(ms: number, calendar: Calendar = systemCalendar()) {
  return formatter(calendar, "short", { month: "short", day: "numeric" }).format(ms);
}

/** "Today", "Yesterday", "Monday, December 14", or with the year when it is not this one. */
export function day(ms: number, now: number = Date.now(), calendar: Calendar = systemCalendar()) {
  const date = civilDay(ms, calendar);
  const today = civilDay(now, calendar);
  if (sameCivilDay(date, today)) return "Today";
  if (sameCivilDay(date, previousCivilDay(today))) return "Yesterday";
  if (date.year === today.year) {
    return formatter(calendar, "day", { weekday: "long", month: "long", day: "numeric" }).format(ms);
  }
  return formatter(calendar, "dayYear", { month: "long", day: "numeric", year: "numeric" }).format(ms);
}

/** A time today, otherwise a short date. */
export function moment(ms: number, now: number = Date.now(), calendar: Calendar = systemCalendar()) {
  return isSameDay(ms, now, calendar) ? time(ms, calendar) : shortDate(ms, calendar);
}

const lists = new Map<string, Intl.ListFormat>();

export function list(names: readonly string[], or = false, locale = "en-US") {
  const key = `${locale}|${or}`;
  let found = lists.get(key);
  if (!found) {
    found = new Intl.ListFormat(locale, { style: "long", type: or ? "disjunction" : "conjunction" });
    lists.set(key, found);
  }
  return found.format(names);
}

export function deviceIP(device: Device) {
  if (device.ip === null) return "IP unavailable";
  return device.online ? device.ip : `Last IP ${device.ip}`;
}

export function deviceStatus(device: Device, now: number = Date.now(), calendar: Calendar = systemCalendar()) {
  if (device.isThis) return "This device";
  const catchUp = device.behind > 0 ? `, ${device.behind} to catch up` : "";
  if (device.online) return `Online${catchUp}`;
  if (catchUp) return `Away${catchUp}`;
  if (device.lastSeenMs === null) return "Not connected yet";
  return `Away since ${moment(device.lastSeenMs, now, calendar)}`;
}

/** Reinstalling on the same computer can leave two devices with the same name and IP. */
export function deviceDetails(device: Device) {
  return `${deviceStatus(device)} · ${deviceIP(device)}\nDevice ID ${device.id.slice(0, 8)}`;
}

/** `null` when every device has the message. */
export function delivery(waitingFor: readonly string[], name: (id: string) => string | undefined) {
  if (waitingFor.length === 0) return null;
  const names = waitingFor.map(name).filter((n): n is string => n !== undefined);
  const unnamed = waitingFor.length - names.length;
  if (unnamed > 0) names.push(unnamed === 1 ? "1 other device" : `${unnamed} other devices`);
  return `Waiting for ${list(names)}`;
}

export function platformName(platform: Platform) {
  switch (platform) {
    case "mac":
      return "Mac";
    case "windows":
      return "PC";
    case "iphone":
      return "iPhone";
    case "other":
      return "Device";
  }
}

/** The folder against its limit: "4.2 GB of 20 GB", or "4.2 GB used" when it has none. */
export function spaceUsed(folderBytes: number, folderLimit: number | null) {
  if (folderLimit === null) return `${size(folderBytes)} used`;
  return `${size(folderBytes)} of ${size(folderLimit)}`;
}

/** "1 message", "3 messages". */
export function counted(n: number, one: string, many: string) {
  return n === 1 ? `1 ${one}` : `${n} ${many}`;
}

/** "Receiving 2 files, 34 of 120 MB"; `null` while nothing moves that way. */
function flow(flow: Flow, verb: string) {
  if (flow.files === 0) return null;
  const files = `${verb} ${counted(flow.files, "file", "files")}`;
  return flow.totalBytes > 0 ? `${files}, ${part(flow.doneBytes, flow.totalBytes)}` : files;
}

/**
 * What this device is doing for the group, as one phrase: "Receiving 2 files, 34 of 120 MB",
 * "Sending 1 file, 3 of 9 MB", "3 messages waiting for delivery" or "Up to date". Several at once
 * join with semicolons in that order, so the commas inside each part stay readable.
 */
export function activityPhrase(activity: Activity, paused: boolean) {
  const parts: string[] = [];
  if (paused) parts.push("Paused");
  const receiving = flow(activity.receiving, "Receiving");
  if (receiving !== null) parts.push(receiving);
  const sending = flow(activity.sending, "Sending");
  if (sending !== null) parts.push(sending);
  if (activity.undelivered > 0) parts.push(`${counted(activity.undelivered, "message", "messages")} waiting for delivery`);
  const [first, ...rest] = parts;
  if (first === undefined) return "Up to date";
  return [first, ...rest.map((p) => p.charAt(0).toLowerCase() + p.slice(1))].join("; ");
}

/** The mark of a direct message where everyone's messages show too; `null` for a message to everyone. */
export function directMark(message: Message) {
  if (message.to === null) return null;
  return message.isMine ? `to ${message.to.name} only` : "to you only";
}

/** How long a video plays, as a player shows it: "0:42", "12:05", "1:02:03". */
export function videoLength(ms: number) {
  const seconds = ms > 0 ? Math.max(1, Math.round(ms / 1000)) : 0;
  const hours = Math.floor(seconds / 3600);
  const minutes = Math.floor((seconds % 3600) / 60);
  const rest = String(seconds % 60).padStart(2, "0");
  return hours > 0 ? `${hours}:${String(minutes).padStart(2, "0")}:${rest}` : `${minutes}:${rest}`;
}

/** The name of a filter where it is chosen. */
export function filterName(filter: Filter) {
  switch (filter) {
    case "everything":
      return "All";
    case "images":
      return "Images";
    case "videos":
      return "Videos";
    case "pdfs":
      return "PDFs";
    case "otherFiles":
      return "Other files";
  }
}

/** What an empty timeline says: "No messages yet", "No videos with Lab PC yet". `deviceName` is `null` for All. */
export function emptyTimeline(filter: Filter, deviceName: string | null) {
  const what = { everything: "messages", images: "images", videos: "videos", pdfs: "PDFs", otherFiles: "other files" }[filter];
  return deviceName === null ? `No ${what} yet` : `No ${what} with ${deviceName} yet`;
}

/** How much went through before an error interrupted a batch. */
export function sent(done: number, total: number, what: "messages" | "files", to: string) {
  const [one, many] = what === "messages" ? ["message", "messages"] : ["file", "files"];
  const count = done === total ? counted(total, one, many) : `${done} of ${counted(total, one, many)}`;
  return `Sent ${count} to ${to}`;
}

/** What text recognition read from an image: each form trimmed, `""` when absent. */
export interface Ocr {
  readonly text: string;
  readonly markdown: string;
  /** The line a card shows: the plain text, else the Markdown. */
  readonly summary: string;
}

export function ocrOf(file: FileCard): Ocr {
  const text = file.image?.text?.trim() ?? "";
  const markdown = file.image?.markdown?.trim() ?? "";
  return { text, markdown, summary: text !== "" ? text : markdown };
}
