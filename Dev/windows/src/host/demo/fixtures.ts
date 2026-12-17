// Development only: the Mac's demo group (`apple/Demo/DemoFixtures.swift`), seen from the PC.

import type { Content, Device, FileCard, FileKind, Here, ImageInfo, Message, Nearby, RemovedFile, VideoInfo } from "../../bindings";
import { plot, videoFrame, whiteboard, whiteboardText } from "./pictures";

export const pc = "d-pc";
export const mac = "d-mac";
export const phone = "d-phone";
export const folder = "C:\\Users\\Demo\\selfEcho";

const names: Record<string, string> = { [pc]: "Windows PC", [mac]: "MacBook Pro", [phone]: "iPhone" };
const minute = 60_000;
const day = 24 * 60 * minute;

export function devices(alone: boolean, now: number): Device[] {
  const self: Device = { id: pc, name: "Windows PC", platform: "windows", isThis: true, online: true, ip: "192.168.1.20", behind: 0, lastSeenMs: null };
  if (alone) return [self];
  return [
    self,
    { id: mac, name: "MacBook Pro", platform: "mac", isThis: false, online: true, ip: "192.168.1.21", behind: 0, lastSeenMs: now },
    { id: phone, name: "iPhone", platform: "iphone", isThis: false, online: false, ip: "192.168.1.22", behind: 2, lastSeenMs: now - 50 * minute },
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

/** The kind the core gives a file by its name, for files the demo sends. */
export function kindOf(name: string): FileKind {
  const extension = name.split(".").at(-1)?.toLowerCase() ?? "";
  if (["png", "jpg", "jpeg", "gif", "webp", "heic"].includes(extension)) return "image";
  if (["mp4", "mov", "m4v", "webm", "mkv", "avi"].includes(extension)) return "video";
  return extension === "pdf" ? "pdf" : "other";
}

/** Every other device that is online can serve a file it holds. */
export function card(
  hash: string,
  name: string,
  size: number,
  here: Here,
  holders: string[],
  media: { image?: ImageInfo; video?: VideoInfo } = {},
): FileCard {
  const image = media.image ?? null;
  const video = media.video ?? null;
  return { hash, name, size, kind: kindOf(name), image, video, here, holders, canGet: holders.includes(mac) };
}

export interface Fixture {
  messages: Message[];
  /** Preview URLs by message id. */
  previews: Map<string, string>;
  /** The message whose video this browser can play, once the demo has recorded one. */
  playable: string;
}

export function messages(now: number): Fixture {
  const list: Message[] = [];
  const previews = new Map<string, string>();
  const add = (id: string, from: string, atMs: number, content: Content, options: { kept?: boolean; waitingFor?: string[]; to?: string } = {}) => {
    const fromName = names[from];
    if (fromName === undefined) throw new Error(`No demo device ${from}`);
    const to = options.to === undefined ? null : { id: options.to, name: names[options.to] ?? options.to };
    list.push({ id, from, fromName, to, isMine: from === pc, atMs, content, kept: options.kept ?? false, waitingFor: options.waitingFor ?? [] });
  };
  const file = (file: FileCard): Content => ({ kind: "file", file });
  const saved = (name: string): Here => ({ kind: "yes", path: `${folder}\\${name}` });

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
    const image: ImageInfo = { width: 1200, height: 800, text: null, markdown: null };
    add(id, index % 2 === 0 ? phone : mac, now - day + index * 30 * minute, file(card(`h-${id}`, name, 2_400_000 + index * 310_000, saved(name), [mac, phone], { image })));
  });

  add("raw", mac, now - day + 5 * 60 * minute, file(card("h-raw", "raw_rf_2026-11-02.zip", 4_800_000_000, { kind: "cleaned", atMs: now - 14 * day }, [mac])));
  add(
    "notes",
    phone,
    now - day + 6 * 60 * minute,
    file(card("h-notes", "Ultrasound phantom measurement session 2026-12-15, final revised notes with annotations.pdf", 18_300_000, { kind: "waiting" }, [phone])),
  );
  add("ask", mac, now - 3 * 60 * minute, { kind: "text", text: "Can you send me the retest script? Only I need it." }, { to: pc });
  add("script", pc, now - 3 * 60 * minute + 2 * minute, file(card("h-script", "retest_20mm.m", 14_200, saved("retest_20mm.m"), [mac])), { to: mac });
  add("thanks", mac, now - 3 * 60 * minute + 4 * minute, { kind: "text", text: "Got it, thanks." }, { to: pc });

  previews.set("beam", videoFrame("Beam sweep", 0, 640, 360));
  add("beam", mac, now - 2 * 60 * minute, file(card("h-beam", "beam_sweep.webm", 3_100_000, saved("beam_sweep.webm"), [mac], { video: { width: 640, height: 360, durationMs: 2_000 } })));
  previews.set("holder", videoFrame("Holder test", 2, 360, 640));
  add(
    "holder",
    phone,
    now - 90 * minute,
    file(card("h-holder", "IMG_0415.MOV", 48_600_000, saved("IMG_0415.MOV"), [phone], { video: { width: 1080, height: 1920, durationMs: 42_000 } })),
  );
  add("door", phone, now - 80 * minute, { kind: "text", text: "Lab door code is 4417 from tomorrow." }, { to: pc });
  add("fig2", mac, now - 50 * minute, file(card("h-fig2", "Fig2_axes_mm.pdf", 1_400_000, saved("Fig2_axes_mm.pdf"), [mac, phone])), { kept: true });
  previews.set("align", videoFrame("Alignment", 3, 640, 360));
  add(
    "align",
    phone,
    now - 20 * minute,
    file(card("h-align", "probe_alignment.mov", 126_000_000, { kind: "waiting" }, [phone], { video: { width: 1920, height: 1080, durationMs: 65_000 } })),
  );
  add("sweep", mac, now - 7 * minute, file(card("h-sweep", "sweep_7p5MHz.mat", 312_000_000, { kind: "arriving", done: 218_000_000 }, [mac])));

  previews.set("board", whiteboard());
  add("board", phone, now - 4 * minute, file(card("h-board", "IMG_0412.jpg", 2_900_000, saved("IMG_0412.jpg"), [mac, phone], { image: { width: 1650, height: 1100, text: whiteboardText, markdown: whiteboardText } })));
  add("mm", mac, now - 3 * minute, { kind: "text", text: "图 2 坐标轴改成 mm，探头参数按白板上的来" });
  add("reply", pc, now - 1 * minute, { kind: "text", text: "收到，重测脚本在这里：D:\\sim\\retest_20mm.m" }, { waitingFor: [phone] });
  return { messages: list, previews, playable: "beam" };
}
