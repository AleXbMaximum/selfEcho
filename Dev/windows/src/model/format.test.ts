import { describe, expect, it } from "vitest";
import type { Device } from "../bindings";
import {
  day,
  delivery,
  deviceStatus,
  duration,
  groupSummary,
  list,
  moment,
  part,
  size,
  spaceUsed,
  time,
} from "./format";
import { utc } from "./testMessages";

const at = (y: number, m: number, d: number, h = 0, min = 0) => Date.UTC(y, m - 1, d, h, min);
/** Newer ICU puts a narrow no-break space before AM and PM. */
const plain = (text: string) => text.replace(/\s/g, " ");

describe("size and part", () => {
  it("uses decimal units with one decimal under ten", () => {
    const cases: [number, string][] = [
      [0, "0 bytes"],
      [1, "1 byte"],
      [999, "999 bytes"],
      [1000, "1 KB"],
      [999_499, "999 KB"],
      [999_500, "1 MB"],
      [1_400_000, "1.4 MB"],
      [9_949_999, "9.9 MB"],
      [9_950_000, "10 MB"],
      [312_000_000, "312 MB"],
      [4_800_000_000, "4.8 GB"],
      [20_000_000_000, "20 GB"],
      [1_500_000_000_000_000, "1500 TB"],
    ];
    for (const [bytes, text] of cases) expect(size(bytes), String(bytes)).toBe(text);
  });

  it("says a part in the unit of the whole", () => {
    const cases: [number, number, string][] = [
      [218_000_000, 312_000_000, "218 of 312 MB"],
      [0, 4_800_000_000, "0 of 4.8 GB"],
      [500, 900, "500 of 900 bytes"],
      [2_000, 1_000, "1 of 1 KB"],
      [40_000_000, 2_000_000_000, "0 of 2 GB"],
    ];
    for (const [done, whole, text] of cases) expect(part(done, whole), `${done} of ${whole}`).toBe(text);
  });
});

describe("duration", () => {
  it("rounds up to seconds, then minutes, then hours and minutes", () => {
    const cases: [number, string][] = [
      [0.2, "1 s"],
      [59, "59 s"],
      [59.2, "1 min"],
      [3599, "59 min"],
      [3600, "1 h"],
      [3700, "1 h 1 min"],
      [7322, "2 h 2 min"],
    ];
    for (const [seconds, text] of cases) expect(duration(seconds), String(seconds)).toBe(text);
  });
});

describe("dates", () => {
  it("names the day of a section", () => {
    const now = at(2025, 12, 6, 12);
    const cases: [string, number, number, string][] = [
      ["same day", at(2025, 12, 6, 0, 5), now, "Today"],
      ["the day before", at(2025, 12, 5, 23, 59), now, "Yesterday"],
      ["earlier this year", at(2025, 12, 4, 9), now, "Thursday, December 4"],
      ["the first of the year", at(2025, 1, 1, 9), now, "Wednesday, January 1"],
      ["last year", at(2024, 11, 30, 9), now, "November 30, 2024"],
      ["yesterday across a new year", at(2025, 12, 31, 22), at(2026, 1, 1, 8), "Yesterday"],
    ];
    for (const [name, ms, today, text] of cases) expect(day(ms, today, utc), name).toBe(text);
  });

  it("writes times on the system's clock", () => {
    const cases: [string, number, boolean, string][] = [
      ["afternoon, 24-hour", at(2025, 12, 6, 14, 5), false, "14:05"],
      ["afternoon, 12-hour", at(2025, 12, 6, 14, 5), true, "2:05 PM"],
      ["just after midnight, 24-hour", at(2025, 12, 6, 0, 5), false, "00:05"],
    ];
    for (const [name, ms, hour12, text] of cases) expect(plain(time(ms, { ...utc, hour12 })), name).toBe(text);
  });

  it("gives a time today and a date otherwise", () => {
    const now = at(2025, 12, 6, 15);
    expect(moment(at(2025, 12, 6, 9, 30), now, utc)).toBe("09:30");
    expect(moment(at(2025, 12, 4, 9, 30), now, utc)).toBe("Dec 4");
  });
});

describe("lists", () => {
  it("joins names with and, or with or", () => {
    const cases: [string[], boolean, string][] = [
      [[], false, ""],
      [["iPhone"], false, "iPhone"],
      [["iPhone", "Mac"], false, "iPhone and Mac"],
      [["iPhone", "Mac", "PC"], false, "iPhone, Mac, and PC"],
      [["iPhone", "Mac"], true, "iPhone or Mac"],
    ];
    for (const [names, or, text] of cases) expect(list(names, or), names.join("+")).toBe(text);
  });
});

describe("devices", () => {
  const now = at(2025, 12, 6, 15);
  const device = (d: Partial<Device>): Device => ({
    id: "x",
    name: "iPhone",
    platform: "iphone",
    isThis: false,
    online: false,
    behind: 0,
    lastSeenMs: null,
    ...d,
  });

  it("says where each device is", () => {
    const cases: [string, Device, string][] = [
      ["this one", device({ isThis: true, online: true }), "This device"],
      ["online", device({ online: true }), "Online"],
      ["online and behind", device({ online: true, behind: 2 }), "Online, 2 to catch up"],
      ["away and behind", device({ behind: 2, lastSeenMs: now - 3_600_000 }), "Away, 2 to catch up"],
      ["never reached", device({}), "Not connected yet"],
      ["away since today", device({ lastSeenMs: at(2025, 12, 6, 13) }), "Away since 13:00"],
      ["away since earlier", device({ lastSeenMs: at(2025, 12, 4, 13) }), "Away since Dec 4"],
    ];
    for (const [name, d, text] of cases) expect(deviceStatus(d, now, utc), name).toBe(text);
  });

  it("counts this device as online", () => {
    expect(groupSummary([device({ isThis: true })])).toBe("1 device, 1 online");
    expect(groupSummary([device({ isThis: true }), device({ online: true }), device({})])).toBe("3 devices, 2 online");
  });

  it("names who a message waits for, and counts the devices it cannot name", () => {
    const names: Record<string, string> = { p: "iPhone", m: "MacBook Pro" };
    const name = (id: string) => names[id];
    const cases: [string[], string | null][] = [
      [[], null],
      [["p"], "Waiting for iPhone"],
      [["p", "m"], "Waiting for iPhone and MacBook Pro"],
      [["p", "x"], "Waiting for iPhone and 1 other device"],
      [["x", "y"], "Waiting for 2 other devices"],
    ];
    for (const [ids, text] of cases) expect(delivery(ids, name), ids.join("+")).toBe(text);
  });
});

describe("spaceUsed", () => {
  const totals = { images: 0, videos: 0, pdfs: 0, otherFiles: 0, folderBytes: 8_200_000_000, removedFiles: 0, removedBytes: 0 };
  const settings = (folderLimit: number | null) => ({
    name: "PC",
    folder: "C:\\selfEcho",
    saveFiles: true,
    saveLimit: null,
    fileDays: 30,
    folderLimit,
    messageDays: 365,
  });

  it("says the space used against the limit, on this device", () => {
    expect(spaceUsed(totals, settings(20_000_000_000), "windows")).toBe("8.2 of 20 GB used on this PC");
    expect(spaceUsed(totals, settings(null), "windows")).toBe("8.2 GB used on this PC");
    expect(spaceUsed(totals, settings(null), undefined)).toBe("8.2 GB used here");
  });
});
