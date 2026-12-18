// Development only: a stand-in for the Tauri host with the demo group, for `npm run vite:dev` in a
// plain browser. It answers like the host, throws sentences like the host, and numbers its events.
// `?demo=alone|opening|failed|paused|problem|firewall|public` shows the other states of the window:
// `firewall` is blocked until Allow, which Windows grants after a moment, and `public` is a network
// only the user can make private.

import type { Activity, AsOf, Content, Conversation, DeviceSettings, Event, FileCard, Filter, Firewall, Flow, HostEvent, Message, Phase, ScreenshotSettings, ShortcutPreferences, ShortcutState } from "../../bindings";
import type { Commands, Drag, Host } from "../host";
import * as fixtures from "./fixtures";
import { fakeQr, playableVideo, plot } from "./pictures";

const latency = 40;
const minute = 60_000;
/** How long Windows' permission prompt stays open before the demo user agrees. */
const promptTime = 2500;
/** A video address the browser fails to play, as WebView2 fails an iPhone's HEVC. */
const unplayable = "data:video/quicktime;base64,AAAA";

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

/** The sentences `firewall.rs` writes for these cases. */
const firewalls: Record<string, Firewall> = {
  firewall: {
    kind: "blocked",
    fix: "allow",
    text: "Windows Firewall blocks other devices from connecting to selfEcho, so they cannot pair with this PC or get files from it. Allow selfEcho through the firewall to fix this; Windows asks for your permission first.",
  },
  public: {
    kind: "blocked",
    fix: "makePrivate",
    text: "This PC is on a public network, where Windows Firewall keeps other devices from connecting to selfEcho. If you trust this network, make it private: in Settings, open Network & internet, then this network's properties, and set its network profile type to Private network.",
  },
};

export async function demoHost(query: URLSearchParams): Promise<Host> {
  const mode = query.get("demo");
  const alone = mode === "alone";
  const now = Date.now();
  const fixture = alone ? { messages: [], previews: new Map<string, string>(), playable: "" } : fixtures.messages(now);
  const recorded = alone ? null : await playableVideo(2);
  if (!alone && recorded === null) console.warn("This browser cannot record the demo's video, so no video plays.");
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
  let locations = { taskbar: true, edge: false };
  let shortcutPrefs: ShortcutPreferences = {
    toggleWindow: { vk: 0x4c, ctrl: true, alt: true, shift: false, win: false },
    captureScreenshot: { vk: 0x41, ctrl: true, alt: true, shift: false, win: false },
  };
  let shotSettings: ScreenshotSettings = {
    scale: "native",
    preset: "lossless",
    jpegQuality: 92,
    autoOcrScreenshots: true,
    autoOcrPastedImages: true,
    autoOcrReceivedImages: true,
    ocrLanguage: null,
  };
  let firewall: Firewall = (mode !== null && firewalls[mode]) || { kind: "open" };
  let phase: Phase =
    mode === "opening"
      ? { kind: "opening" }
      : mode === "failed"
        ? { kind: "failed", text: "selfEcho could not start. The folder C:\\Users\\Demo\\selfEcho is on a drive that is not connected." }
        : { kind: "ready", paused };
  let last = 0;
  let nextId = 0;
  let listener: ((event: HostEvent) => void) | undefined;
  /** What has arrived of each file being received. */
  const arrived = new Map<string, number>();
  /** A file another device is fetching from this one. */
  let sending: Flow = { files: 0, doneBytes: 0, totalBytes: 0 };

  const send = (event: HostEvent) => setTimeout(() => listener?.(event), 0);
  const emit = (...events: Event[]) => {
    for (const event of events) send({ kind: "core", number: ++last, event });
  };
  const asOf = <T>(value: T): AsOf<T> => ({ value, asOf: last });

  const activity = (): Activity => {
    const arriving = new Map<string, FileCard>();
    for (const m of messages) {
      if (m.content.kind === "file" && m.content.file.here.kind === "arriving") arriving.set(m.content.file.hash, m.content.file);
    }
    let doneBytes = 0;
    let totalBytes = 0;
    for (const [hash, file] of arriving) {
      doneBytes += arrived.get(hash) ?? (file.here.kind === "arriving" ? file.here.done : 0);
      totalBytes += file.size;
    }
    return {
      receiving: { files: arriving.size, doneBytes, totalBytes },
      sending,
      undelivered: messages.filter((m) => m.isMine && m.waitingFor.length > 0).length,
    };
  };
  const activityChanged = () => emit({ kind: "activity", activity: activity() });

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
    if (waitingFor.length > 0) activityChanged();
    return answer;
  };

  const sendFile = (path: string, size: number, to: string | null): AsOf<Message> => {
    const name = basename(path);
    const kind = fixtures.kindOf(name);
    const id = `new-${nextId + 1}`;
    if (kind === "image") previews.set(id, plot(name, nextId));
    const card: FileCard = {
      ...fixtures.card(`h-${id}`, name, size, { kind: "yes", path }, [], kind === "image" ? { image: { width: 1200, height: 800, text: null, markdown: null } } : {}),
      canGet: false,
    };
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
        const done = Math.round(from + ((file.size - from) * step) / steps);
        arrived.set(hash, done);
        emit({ kind: "progress", hash, done, size: file.size });
        activityChanged();
        setTimeout(tick, every);
      } else {
        arrived.delete(hash);
        const path = `${settings.folder}\\${file.name}`;
        emit({ kind: "changed", messages: updateFile(hash, (f) => ({ ...f, here: { kind: "yes", path } })) }, { kind: "totals" });
        activityChanged();
      }
    };
    setTimeout(tick, every);
  };

  /** The MacBook fetching a file from this PC, for a while. */
  const serve = (size: number, steps: number, every: number) => {
    let step = 0;
    const tick = () => {
      step += 1;
      sending = step < steps ? { files: 1, doneBytes: Math.round((size * step) / steps), totalBytes: size } : { files: 0, doneBytes: 0, totalBytes: 0 };
      activityChanged();
      if (step < steps) setTimeout(tick, every);
    };
    sending = { files: 1, doneBytes: 0, totalBytes: size };
    activityChanged();
    setTimeout(tick, every);
  };

  const ready = () => {
    if (!alone) {
      arrive("h-sweep", 218_000_000, 180, 500);
      serve(9_000_000, 60, 500);
    }
    if (mode === "problem") {
      send({ kind: "problem", text: "Windows did not let selfEcho show notifications. Turn them on in Settings, System, Notifications." });
      emit({ kind: "problem", text: "sweep_5MHz.mat could not be cleaned up because another app has it open. The next cleanup tries again." });
    }
  };

  const info = { platform: "windows", version: "0.1.0-demo", mediaBase: "demo:" } as const;

  const commands: Commands = {
    hostInfo: () => later(() => info),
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
        const sent = append(found.content, to);
        const preview = previews.get(id);
        if (preview !== undefined) previews.set(sent.value.id, preview);
        return sent;
      }),
    pickFiles: () =>
      later(() => {
        const answer = window.prompt(
          "Paths of the files to send, separated by ;",
          "C:\\Users\\Demo\\Pictures\\Probe holder.jpg; C:\\Users\\Demo\\Documents\\report.pdf",
        );
        return answer === null
          ? []
          : answer
              .split(";")
              .map((p) => p.trim())
              .filter(Boolean);
      }, 0),
    getFile: (hash) =>
      later(() => {
        const changed = updateFile(hash, (f) => ({ ...f, here: { kind: "arriving", done: 0 } }));
        if (changed.length === 0) throw "That file is not in any message.";
        emit({ kind: "changed", messages: changed });
        activityChanged();
        arrive(hash, 0, 10, 300);
        return null;
      }),
    stopFile: (hash) =>
      later(() => {
        arrived.delete(hash);
        emit({ kind: "changed", messages: updateFile(hash, (f) => ({ ...f, here: { kind: "notSaved" } })) });
        activityChanged();
        return null;
      }),
    recall: (id) =>
      later(() => {
        messages = messages.filter((m) => m.id !== id);
        emit({ kind: "expired", ids: [id] });
        emit({ kind: "totals" });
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
    expiringCount: (days) => later(() => messages.filter((m) => !m.kept && m.atMs < Date.now() - days * 86_400_000).length),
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
    activity: () => later(() => asOf(activity())),
    quit: () => later(() => undefined),
    setPaused: (next) =>
      later(() => {
        paused = next;
        return paused;
      }),
    launchers: () => later(() => locations),
    setLaunchers: (next) =>
      later(() => {
        if (!next.taskbar && !next.edge) throw new Error("Choose at least one place to show selfEcho.");
        locations = next;
        return locations;
      }),
    shortcuts: (): Promise<ShortcutState> => later(() => ({ preferences: shortcutPrefs, toggleError: null, captureError: null })),
    setShortcuts: (next): Promise<ShortcutState> =>
      later(() => {
        shortcutPrefs = next;
        return { preferences: shortcutPrefs, toggleError: null, captureError: null };
      }),
    setRecordingShortcut: () => later(() => null),
    screenshotSettings: () => later(() => shotSettings),
    setScreenshotSettings: (next) =>
      later(() => {
        shotSettings = next;
        return shotSettings;
      }),
    ocrLanguages: () =>
      later(() => [
        { tag: "en-US", name: "English (United States)" },
        { tag: "zh-Hans-CN", name: "Chinese (Simplified, China)" },
      ]),
    captureScreenshot: () => later(() => null),
    recognizeImage: (messageId) =>
      later(() => {
        const target = messages.find((m) => m.id === messageId);
        if (!target) throw new Error("That image is no longer here.");
        if (target.content.kind !== "file" || !target.content.file.image) throw new Error("Only images can be recognized.");
        if (target.content.file.here.kind !== "yes") throw new Error("Get the image on this device before recognizing text.");
        const updated: Message = {
          ...target,
          content: {
            kind: "file",
            file: {
              ...target.content.file,
              image: {
                ...target.content.file.image,
                text: "Recognized demo text",
                markdown: "# Recognized demo text\n\n- Captured offline",
              },
            },
          },
        };
        messages = messages.map((m) => (m.id === messageId ? updated : m));
        emit({ kind: "changed", messages: [updated] });
        return null;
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
    saveAs: async () => { throw new Error("The browser demo has no local files to save."); },
    dragFile: async () => { throw new Error("Drag files in the desktop app."); },
    copyFiles: async () => { throw new Error("The browser demo has no local files. Copy files in the desktop app."); },
    copyImage: async () => { throw new Error("The browser demo has only previews. Copy images in the desktop app."); },
    firewallState: () => later(() => firewall),
    allowFirewall: () =>
      later(() => {
        if (firewall.kind === "blocked" && firewall.fix === "allow") firewall = { kind: "open" };
        return null;
      }, promptTime),
  };

  function joined(code: string) {
    return later(() => {
      if (code !== "123456") throw "That code is not right. Check the six digits and try again.";
      const device = { id: "d-imac", name: "Studio iMac", platform: "mac" as const, isThis: false, online: true, ip: "192.168.1.23", behind: 0, lastSeenMs: Date.now() };
      devices = [...devices, device];
      nearby = nearby.filter((n) => n.id !== device.id);
      emit({ kind: "devices" }, { kind: "nearby" });
      return device;
    }, 1000);
  }

  return {
    info,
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
    fileUrl: (messageId) => (messageId === fixture.playable && recorded !== null ? recorded : unplayable),
    onDrag(handler: (drag: Drag) => void) {
      // A browser hides the paths of dropped files, so the demo makes them up from the names.
      let depth = 0;
      const enter = (e: DragEvent) => {
        if (!e.dataTransfer?.types.includes("Files")) return;
        e.preventDefault();
        depth += 1;
      };
      const over = (e: DragEvent) => {
        if (!e.dataTransfer?.types.includes("Files")) return;
        e.preventDefault();
        handler({ kind: "over", at: { x: e.clientX, y: e.clientY } });
      };
      const leave = () => {
        depth = Math.max(0, depth - 1);
        if (depth === 0) handler({ kind: "leave" });
      };
      const drop = (e: DragEvent) => {
        e.preventDefault();
        depth = 0;
        const files = [...(e.dataTransfer?.files ?? [])];
        handler({ kind: "drop", paths: files.map((f) => `C:\\Users\\Demo\\Desktop\\${f.name}`), at: { x: e.clientX, y: e.clientY } });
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
