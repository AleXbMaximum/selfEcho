// Development only: the Mac's demo group (`apple/Demo/DemoFixtures.swift`), seen from the PC.

import type { Content, Device, FileCard, FileKind, Here, ImageInfo, Message, Nearby, RemovedFile } from "../../bindings";
import { plot, whiteboard, whiteboardText } from "./pictures";

export const pc = "d-pc";
export const mac = "d-mac";
export const phone = "d-phone";
export const folder = "C:\\Users\\Demo\\selfEcho";

const names: Record<string, string> = { [pc]: "Windows PC", [mac]: "MacBook Pro", [phone]: "iPhone" };
const minute = 60_000;
const day = 24 * 60 * minute;

export function devices(alone: boolean, now: number): Device[] {
  const self: Device = { id: pc, name: "Windows PC", platform: "windows", isThis: true, online: true, behind: 0, lastSeenMs: null };
  if (alone) return [self];
  return [
    self,
    { id: mac, name: "MacBook Pro", platform: "mac", isThis: false, online: true, behind: 0, lastSeenMs: now },
    { id: phone, name: "iPhone", platform: "iphone", isThis: false, online: false, behind: 2, lastSeenMs: now - 50 * minute },
  ];
}

export const nearby: Nearby[] = [{ id: "d-imac", name: "Studio iMac", isInviting: true }];

export function removed(now: number): RemovedFile[] {
  return [
    { hash: "r1", name: "sweep_5MHz.mat", size: 640_000_000, deletesAtMs: now + 3 * day },
    { hash: "r2", name: "phantom_scan_03.zip", size: 420_000_000, deletesAtMs: now + 5 * day },
    { hash: "r3", name: "notes_1102.pdf", size: 40_000_000, deletesAtMs: now + 6 * day },
  ];
}

/** Every other device that is online can serve a file it holds. */
export function card(
  hash: string,
  name: string,
  size: number,
  image: ImageInfo | null,
  here: Here,
  holders: string[],
  kind: FileKind = image === null ? "other" : "image",
): FileCard {
  return { hash, name, size, kind, image, video: null, here, holders, canGet: holders.includes(mac) };
}

export interface Fixture {
  messages: Message[];
  /** Preview URLs by message id. */
  previews: Map<string, string>;
}

export function messages(now: number): Fixture {
  const list: Message[] = [];
  const previews = new Map<string, string>();
  const add = (id: string, from: string, atMs: number, content: Content, kept = false, waitingFor: string[] = []) => {
    const fromName = names[from];
    if (fromName === undefined) throw new Error(`No demo device ${from}`);
    list.push({ id, from, fromName, to: null, isMine: from === pc, atMs, content, kept, waitingFor });
  };

  const history: [string, string][] = [
    [pc, "Sweep at 5 MHz is done, starting 7.5 next."],
    [mac, "Keep the same gain, please."],
    [phone, "Photos of the probe holder coming."],
    [pc, "Aperture is 128 elements, pitch 0.2 mm."],
    [mac, "Then f-number 2 is fine for 20 mm."],
    [pc, "Agreed."],
  ];
  const start = now - 2 * day;
  for (let index = 0; index < 84; index++) {
    const entry = history[index % history.length];
    if (!entry) throw new Error("The demo history is empty.");
    add(`old-${index}`, entry[0], start + index * 9 * minute, { kind: "text", text: entry[1] });
  }

  ["Beam profile", "Phantom B-mode", "Probe holder", "Element map"].forEach((title, index) => {
    const id = `img-${index}`;
    const name = `${title.replaceAll(" ", "_")}.png`;
    previews.set(id, plot(title, index));
    const image: ImageInfo = { width: 1200, height: 800, text: null };
    add(id, index % 2 === 0 ? phone : mac, now - day + index * 30 * minute, {
      kind: "file",
      file: card(`h-${id}`, name, 2_400_000 + index * 310_000, image, { kind: "yes", path: `${folder}\\${name}` }, [mac, phone]),
    });
  });

  add("raw", mac, now - day + 5 * 60 * minute, {
    kind: "file",
    file: card("h-raw", "raw_rf_2026-11-02.zip", 4_800_000_000, null, { kind: "cleaned", atMs: now - 14 * day }, [mac]),
  });
  add("notes", phone, now - day + 6 * 60 * minute, {
    kind: "file",
    file: card(
      "h-notes",
      "Ultrasound phantom measurement session 2026-12-15, final revised notes with annotations.pdf",
      18_300_000,
      null,
      { kind: "waiting" },
      [phone],
      "pdf",
    ),
  });
  add("fig2", mac, now - 50 * minute, {
    kind: "file",
    file: card("h-fig2", "Fig2_axes_mm.pdf", 1_400_000, null, { kind: "yes", path: `${folder}\\Fig2_axes_mm.pdf` }, [mac, phone], "pdf"),
  }, true);
  add("sweep", mac, now - 7 * minute, {
    kind: "file",
    file: card("h-sweep", "sweep_7p5MHz.mat", 312_000_000, null, { kind: "arriving", done: 218_000_000 }, [mac]),
  });

  previews.set("board", whiteboard());
  add("board", phone, now - 4 * minute, {
    kind: "file",
    file: card("h-board", "IMG_0412.jpg", 2_900_000, { width: 1650, height: 1100, text: whiteboardText }, {
      kind: "yes",
      path: `${folder}\\IMG_0412.jpg`,
    }, [mac, phone]),
  });
  add("mm", mac, now - 3 * minute, { kind: "text", text: "图 2 坐标轴改成 mm，探头参数按白板上的来" });
  add("reply", pc, now - 1 * minute, { kind: "text", text: "收到，重测脚本在这里：D:\\sim\\retest_20mm.m" }, false, [phone]);
  return { messages: list, previews };
}
