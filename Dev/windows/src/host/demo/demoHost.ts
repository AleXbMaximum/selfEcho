// Development only: a stand-in for the Tauri host with the demo group, for `npm run vite:dev` in a
// plain browser. It answers like the host, throws sentences like the host, and numbers its events.
// `?demo=alone|opening|failed|paused|problem` shows the other states of the window.

import type { AsOf, Content, Conversation, DeviceSettings, Event, FileCard, Filter, HostEvent, Message, Phase } from "../../bindings";
import type { Commands, Drag, Host } from "../host";
import * as fixtures from "./fixtures";
import { fakeQr, plot } from "./pictures";

const latency = 40;
const minute = 60_000;

function later<T>(work: () => T, delay = latency): Promise<T> {
  return new Promise((resolve, reject) => {
    setTimeout(() => {
      try {
        resolve(work());
      } catch (error) {
        reject(error);
      }
    }, delay);
  });
}

const kinds = { images: "image", videos: "video", pdfs: "pdf", otherFiles: "other" } as const;

function matches(conversation: Conversation, filter: Filter, message: Message) {
  if (conversation.kind === "with") {
    const other = message.isMine ? message.to?.id : message.to === null ? undefined : message.from;
    if (other !== conversation.device) return false;
  }
  if (filter === "everything") return true;
  if (message.content.kind === "text") return false;
  return message.content.file.kind === kinds[filter];
}

function basename(path: string) {
  return path.split(/[\\/]/).at(-1) ?? path;
}

export function demoHost(query: URLSearchParams): Host {
  const mode = query.get("demo");
  const alone = mode === "alone";
  const now = Date.now();
  const fixture = alone ? { messages: [], previews: new Map<string, string>() } : fixtures.messages(now);
  let messages: Message[] = fixture.messages;
  const previews = fixture.previews;
  let devices = fixtures.devices(alone, now);
  let removed = alone ? [] : fixtures.removed(now);
  let nearby = [...fixtures.nearby];
  let settings: DeviceSettings = {
    name: "Windows PC",
    folder: fixtures.folder,
    saveFiles: true,
    saveLimit: null,
    fileDays: 30,
    folderLimit: 20_000_000_000,
    messageDays: 365,
  };
  let paused = mode === "paused";
  let atLogin = true;
  let phase: Phase = mode === "opening" ? { kind: "opening" } : mode === "failed"
    ? { kind: "failed", text: "selfEcho could not start. The folder C:\\Users\\Demo\\selfEcho is on a drive that is not connected." }
    : { kind: "ready", paused };
  let last = 0;
  let nextId = 0;
  let listener: ((event: HostEvent) => void) | undefined;

  const send = (event: HostEvent) => setTimeout(() => listener?.(event), 0);
  const emit = (...events: Event[]) => {
    for (const event of events) send({ kind: "core", number: ++last, event });
  };
  const asOf = <T>(value: T): AsOf<T> => ({ value, asOf: last });

  const append = (content: Content, to: string | null): AsOf<Message> => {
    nextId += 1;
    const waitingFor = devices.filter((d) => !d.isThis && !d.online && (to === null || d.id === to)).map((d) => d.id);
    const recipient = to === null ? null : devices.find((d) => d.id === to && !d.isThis);
    if (recipient === undefined) throw "That device is not in the group.";
    const message: Message = {
      id: `new-${nextId}`,
      from: fixtures.pc,
      fromName: settings.name,
      to: recipient && { id: recipient.id, name: recipient.name },
      isMine: true,
      atMs: Date.now(),
      content,
      kept: false,
      waitingFor,
    };
    const answer = asOf(message);
    messages = [...messages, message];
    emit({ kind: "added", messages: [message] });
    return answer;
  };

  const sendFile = (path: string, size: number, to: string | null): AsOf<Message> => {
    const name = basename(path);
    const isImage = /\.(png|jpe?g|gif|webp|heic)$/i.test(name);
    const image = isImage ? { width: 1200, height: 800, text: null } : null;
    const card: FileCard = {
      hash: `h-new-${nextId + 1}`,
      name,
      size,
      // Only the core knows the other kinds.
      kind: isImage ? "image" : "other",
      image,
      video: null,
      here: { kind: "yes", path },
      holders: [],
      canGet: false,
    };
    if (isImage) previews.set(`new-${nextId + 1}`, plot(name, nextId));
    const sent = append({ kind: "file", file: card }, to);
    emit({ kind: "totals" });
    return sent;
  };

  const updateFile = (hash: string, change: (file: FileCard) => FileCard) => {
    const changed: Message[] = [];
    messages = messages.map((m) => {
      if (m.content.kind !== "file" || m.content.file.hash !== hash) return m;
      const next = { ...m, content: { kind: "file" as const, file: change(m.content.file) } };
      changed.push(next);
      return next;
    });
    return changed;
  };

  const fileOf = (hash: string) => {
    for (const m of messages) if (m.content.kind === "file" && m.content.file.hash === hash) return m.content.file;
    throw "That file is not in any message.";
  };

  /** Arrives in `steps` progress events, then lands in the folder. */
  const arrive = (hash: string, from: number, steps: number, every: number) => {
    const file = fileOf(hash);
    let step = 0;
    const tick = () => {
      if (fileOf(hash).here.kind !== "arriving") return;
      step += 1;
      if (step < steps) {
        emit({ kind: "progress", hash, done: Math.round(from + ((file.size - from) * step) / steps), size: file.size });
        setTimeout(tick, every);
      } else {
        const path = `${settings.folder}\\${file.name}`;
        emit({ kind: "changed", messages: updateFile(hash, (f) => ({ ...f, here: { kind: "yes", path } })) }, { kind: "totals" });
      }
    };
    setTimeout(tick, every);
  };

  const ready = () => {
    if (!alone) arrive("h-sweep", 218_000_000, 180, 500);
    if (mode === "problem") {
      send({ kind: "problem", text: "Windows did not let selfEcho show notifications. Turn them on in Settings, System, Notifications." });
      emit({ kind: "problem", text: "sweep_5MHz.mat could not be cleaned up because another app has it open. The next cleanup tries again." });
    }
  };

  const commands: Commands = {
    hostInfo: () => later(() => ({ platform: "windows", version: "0.1.0-demo", imageBase: "demo:" })),
    messages: (conversation, filter, before, limit) =>
      later(() => {
        const all = messages.filter((m) => matches(conversation, filter, m));
        let end = all.length;
        if (before !== null) {
          end = all.findIndex((m) => m.id === before);
          if (end < 0) throw "That message is no longer here.";
        }
        const start = Math.max(0, end - limit);
        return asOf({ messages: all.slice(start, end), hasOlder: start > 0 });
      }),
    search: (words, limit) =>
      later(() => {
        const terms = words.toLowerCase().split(/\s+/).filter(Boolean);
        return messages
          .filter((m) => {
            const haystack = m.content.kind === "text" ? m.content.text : `${m.content.file.name} ${m.content.file.image?.text ?? ""}`;
            return terms.every((t) => haystack.toLowerCase().includes(t));
          })
          .reverse()
          .slice(0, limit);
      }),
    sendText: (text, to) =>
      later(() => {
        if (text.trim() === "") throw "There is nothing to send.";
        return append({ kind: "text", text }, to);
      }),
    sendFiles: (paths, to) => later(() => paths.map((path, i) => sendFile(path, 1_200_000 + i * 734_000, to))),
    sendClipboard: (to) =>
      later(() => {
        const stamp = new Date().toISOString().slice(0, 19).replace("T", " at ").replaceAll(":", ".");
        return [sendFile(`${settings.folder}\\Pasted image ${stamp}.png`, 412_000, to)];
      }),
    forward: (id, to) =>
      later(() => {
        const found = messages.find((m) => m.id === id);
        if (!found) throw "That message is no longer here.";
        return append(found.content, to);
      }),
    pickFiles: () =>
      later(() => {
        const answer = window.prompt("Paths of the files to send, separated by ;", "C:\\Users\\Demo\\Pictures\\Probe holder.jpg; C:\\Users\\Demo\\Documents\\report.pdf");
        return answer === null ? [] : answer.split(";").map((p) => p.trim()).filter(Boolean);
      }, 0),
    getFile: (hash) =>
      later(() => {
        const changed = updateFile(hash, (f) => ({ ...f, here: { kind: "arriving", done: 0 } }));
        if (changed.length === 0) throw "That file is not in any message.";
        emit({ kind: "changed", messages: changed });
        arrive(hash, 0, 10, 300);
        return null;
      }),
    stopFile: (hash) =>
      later(() => {
        emit({ kind: "changed", messages: updateFile(hash, (f) => ({ ...f, here: { kind: "notSaved" } })) });
        return null;
      }),
    setKept: (id, kept) =>
      later(() => {
        const found = messages.find((m) => m.id === id);
        if (!found) throw "That message is no longer here.";
        const next = { ...found, kept };
        messages = messages.map((m) => (m.id === id ? next : m));
        emit({ kind: "changed", messages: [next] });
        return null;
      }),
    removedFiles: () => later(() => removed),
    putBack: (hash) =>
      later(() => {
        removed = removed.filter((r) => r.hash !== hash);
        emit({ kind: "totals" });
        return null;
      }),
    devices: () => later(() => devices),
    removeDevice: (id) =>
      later(() => {
        devices = devices.filter((d) => d.id !== id);
        emit({ kind: "devices" });
        return null;
      }),
    invite: () =>
      later(() => {
        const link = "selfecho://join?code=482915&at=192.168.1.20:47100&id=d-pc";
        return {
          invitation: { code: "482915", link, address: "192.168.1.20:47100", endsAtMs: Date.now() + 5 * minute },
          qrSvg: fakeQr(link),
        };
      }),
    stopInviting: () => later(() => null),
    nearby: () => later(() => nearby),
    join: (_device, code) => joined(code),
    joinAddress: (_address, code) => joined(code),
    settings: () => later(() => settings),
    changeSettings: (next) =>
      later(() => {
        if (next.name.trim() === "") throw "A device needs a name.";
        settings = next;
        emit({ kind: "totals" });
        return null;
      }),
    pickFolder: () => later(() => window.prompt("Folder for received files", settings.folder), 0),
    totals: () =>
      later(() => {
        const cards = messages.flatMap((m) => (m.content.kind === "file" ? [m.content.file] : []));
        return {
          images: cards.filter((c) => c.kind === "image").length,
          videos: cards.filter((c) => c.kind === "video").length,
          pdfs: cards.filter((c) => c.kind === "pdf").length,
          otherFiles: cards.filter((c) => c.kind === "other").length,
          folderBytes: alone ? 0 : 8_200_000_000,
          removedFiles: removed.length,
          removedBytes: removed.reduce((sum, r) => sum + r.size, 0),
        };
      }),
    activity: () =>
      later(() => ({
        receiving: { files: 0, doneBytes: 0, totalBytes: 0 },
        sending: { files: 0, doneBytes: 0, totalBytes: 0 },
        undelivered: messages.filter((m) => m.waitingFor.length > 0).length,
      })),
    setPaused: (next) =>
      later(() => {
        paused = next;
        return paused;
      }),
    startAtLogin: () => later(() => atLogin),
    setStartAtLogin: (on) =>
      later(() => {
        atLogin = on;
        return null;
      }),
    openFolder: () => later(() => null),
    openFile: () => later(() => null),
    reveal: () => later(() => null),
    copyText: (text) => navigator.clipboard.writeText(text).then(() => null),
  };

  function joined(code: string) {
    return later(() => {
      if (code !== "123456") throw "That code is not right. Check the six digits and try again.";
      const device = { id: "d-imac", name: "Studio iMac", platform: "mac" as const, isThis: false, online: true, behind: 0, lastSeenMs: Date.now() };
      devices = [...devices, device];
      nearby = nearby.filter((n) => n.id !== device.id);
      emit({ kind: "devices" }, { kind: "nearby" });
      return device;
    }, 1000);
  }

  return {
    info: { platform: "windows", version: "0.1.0-demo", imageBase: "demo:" },
    commands,
    subscribe(onEvent) {
      listener = onEvent;
      if (phase.kind === "opening") {
        setTimeout(() => {
          phase = { kind: "ready", paused };
          send({ kind: "ready", paused });
          ready();
        }, 2000);
      } else if (phase.kind === "ready") {
        ready();
      }
      return later(() => phase);
    },
    previewUrl(messageId) {
      const url = previews.get(messageId);
      if (url === undefined) throw new Error(`The demo has no preview for ${messageId}.`);
      return url;
    },
    onDrag(handler: (drag: Drag) => void) {
      // A browser hides the paths of dropped files, so the demo makes them up from the names.
      let depth = 0;
      const enter = (e: DragEvent) => {
        if (!e.dataTransfer?.types.includes("Files")) return;
        e.preventDefault();
        depth += 1;
        if (depth === 1) handler({ kind: "enter" });
      };
      const over = (e: DragEvent) => e.preventDefault();
      const leave = () => {
        depth = Math.max(0, depth - 1);
        if (depth === 0) handler({ kind: "leave" });
      };
      const drop = (e: DragEvent) => {
        e.preventDefault();
        depth = 0;
        const files = [...(e.dataTransfer?.files ?? [])];
        handler({ kind: "drop", paths: files.map((f) => `C:\\Users\\Demo\\Desktop\\${f.name}`) });
      };
      window.addEventListener("dragenter", enter);
      window.addEventListener("dragover", over);
      window.addEventListener("dragleave", leave);
      window.addEventListener("drop", drop);
      return Promise.resolve(() => {
        window.removeEventListener("dragenter", enter);
        window.removeEventListener("dragover", over);
        window.removeEventListener("dragleave", leave);
        window.removeEventListener("drop", drop);
      });
    },
  };
}
