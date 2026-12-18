import { flushSync } from "react-dom";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import type { Here, Message } from "../../bindings";
import { demoHost } from "../../host/demo/demoHost";
import { Store } from "../../model/store";
import { card, fileMessage, message } from "../../model/testMessages";
import { App } from "../App";

const local: Here = { kind: "yes", path: "C:\\received\\picture.jpg" };
const photo = (here: Here) => fileMessage("photo", 1, card(here, {
  kind: "image", name: "picture.jpg", image: { width: 1200, height: 800, text: "words", markdown: "# Words" },
}));
const notes = fileMessage("notes", 2, card({ kind: "yes", path: "C:\\notes.pdf" }, { kind: "pdf" }));
const cleanups: (() => void)[] = [];
afterEach(() => {
  for (const clean of cleanups.splice(0)) clean();
  vi.restoreAllMocks();
});

async function windowWith(messages: Message[]) {
  const store = new Store(await demoHost(new URLSearchParams("demo=alone")));
  vi.spyOn(store.host, "previewUrl").mockReturnValue("test:preview");
  vi.spyOn(store.host, "fileUrl").mockReturnValue("test:original");
  store.phase = { kind: "ready", paused: false };
  store.timeline.messages = messages;
  store.timeline.isLoaded = true;
  const files = vi.spyOn(store.host.commands, "copyFiles").mockResolvedValue(null);
  const image = vi.spyOn(store.host.commands, "copyImage").mockResolvedValue(null);
  const text = vi.spyOn(store.host.commands, "copyText").mockResolvedValue(null);
  const container = document.createElement("div");
  document.body.append(container);
  const root = createRoot(container);
  cleanups.push(() => {
    root.unmount();
    container.remove();
  });
  flushSync(() => root.render(<App store={store} />));
  return { store, files, image, text, container };
}

function rightClick(element: Element) {
  flushSync(() => element.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true })));
  return [...document.querySelectorAll<HTMLButtonElement>('[role="menuitem"]')];
}

function ctrlC(element: Element) {
  const event = new KeyboardEvent("keydown", { key: "c", ctrlKey: true, bubbles: true, cancelable: true });
  element.dispatchEvent(event);
  return event.defaultPrevented;
}

it("keeps original pixels, the image file and OCR text separate in the menu", async () => {
  const { container, image, files, text, store } = await windowWith([photo(local)]);
  const row = container.querySelector(".media-button")!;
  for (const label of ["Copy image", "Copy file", "Copy text", "Copy Markdown"]) {
    const action = rightClick(row).find((item) => item.textContent === label);
    expect(action, label).toBeDefined();
    flushSync(() => action!.click());
  }
  expect(image).toHaveBeenCalledExactlyOnceWith("photo");
  expect(files).toHaveBeenCalledExactlyOnceWith(["photo"]);
  expect(text.mock.calls).toEqual([["words"], ["# Words"]]);
  expect(store.viewing).toBeNull();
  image.mockRejectedValueOnce("The image is gone.");
  container.querySelector<HTMLButtonElement>('.message-tools [aria-label="Copy image"]')!.click();
  await vi.waitFor(() => expect(container.querySelector('[role="alert"]')?.textContent).toContain("The image is gone."));
});

it("never offers a preview as the original and keeps the available OCR text", async () => {
  const cases: Here[] = [
    { kind: "waiting" }, { kind: "arriving", done: 5 }, { kind: "notSaved" },
    { kind: "gone" }, { kind: "removed", deletesAtMs: 10 }, { kind: "cleaned", atMs: 1 },
  ];
  const { container, store } = await windowWith([photo(cases[0]!)]);
  for (const [index, state] of cases.entries()) {
    store.receive({ kind: "core", number: index + 1, event: { kind: "changed", messages: [photo(state)] } });
    await new Promise((resolve) => setTimeout(resolve, 0));
    const items = rightClick(container.querySelector(".media-button")!);
    expect(items.map((item) => item.textContent).filter((s) => s?.startsWith("Copy")), state.kind)
      .toEqual(["Copy Markdown", "Copy text"]);
    flushSync(() => items[0]!.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true })));
  }
  flushSync(() => store.receive({ kind: "core", number: 10, event: { kind: "changed", messages: [photo(local)] } }));
  await vi.waitFor(() => expect(container.querySelector('.message-tools [aria-label="Copy image"]')).not.toBeNull());
});

it("copies selected files in chat order, leaving the composer and mixed selections alone", async () => {
  const { container, store, files } = await windowWith([photo(local), notes, message("text", 3)]);
  const toggle = (id: string) => flushSync(() => store.select(id, { toggle: true, range: false }));
  toggle("notes");
  toggle("photo");
  const row = container.querySelector(".file-card")!;
  expect(ctrlC(container.querySelector("textarea")!)).toBe(false);
  expect(ctrlC(row)).toBe(true);
  expect(files).toHaveBeenCalledExactlyOnceWith(["photo", "notes"]);
  const item = rightClick(row).find((item) => item.textContent === "Copy 2 files")!;
  flushSync(() => item.click());
  expect(files).toHaveBeenCalledTimes(2);
  toggle("text");
  expect(ctrlC(row)).toBe(false);
  expect(files).toHaveBeenCalledTimes(2);
});

it("copies the viewed image from its modal without acting on the selection behind it", async () => {
  const { container, store, files, image } = await windowWith([photo(local), notes]);
  store.select("notes", { toggle: true, range: false });
  flushSync(() => container.querySelector<HTMLButtonElement>(".media-button")!.click());
  await vi.waitFor(() => expect(container.querySelector("dialog[open]")).not.toBeNull());
  const dialog = container.querySelector("dialog")!;
  expect(ctrlC(dialog)).toBe(true);
  expect(image).toHaveBeenCalledExactlyOnceWith("photo");
  expect(files).not.toHaveBeenCalled();
  const item = rightClick(dialog.querySelector(".viewer-stage")!).find((item) => item.textContent === "Copy file")!;
  expect(dialog.contains(item)).toBe(true);
  flushSync(() => item.click());
  expect(files).toHaveBeenCalledExactlyOnceWith(["photo"]);
});

it("updates a search result when the original arrives outside the timeline", async () => {
  const { container, store, files, text } = await windowWith([]);
  const find = vi.spyOn(store, "find").mockResolvedValueOnce([photo({ kind: "waiting" })]).mockResolvedValue([photo(local)]);
  flushSync(() => store.setSearch("picture"));
  await vi.waitFor(() => expect(container.querySelector(".result")).not.toBeNull());
  const before = rightClick(container.querySelector(".result")!);
  expect(before.map((item) => item.textContent)).toEqual(["Copy Markdown", "Copy text"]);
  flushSync(() => before[1]!.click());
  expect(text).toHaveBeenCalledExactlyOnceWith("words");
  flushSync(() => store.receive({ kind: "core", number: 1, event: { kind: "changed", messages: [photo(local)] } }));
  const item = await vi.waitFor(() => {
    const action = rightClick(container.querySelector(".result")!).find((item) => item.textContent === "Copy file");
    expect(action).toBeDefined();
    return action!;
  });
  expect(find).toHaveBeenCalledTimes(2);
  flushSync(() => item.click());
  expect(files).toHaveBeenCalledExactlyOnceWith(["photo"]);
});

it("allows dragging a preview to forward it but never drags from a file or OCR action", async () => {
  const { container, store } = await windowWith([photo({ kind: "waiting" }), notes]);
  vi.spyOn(document, "elementFromPoint").mockReturnValue(null);
  for (const selector of [".image-ocr-actions button", ".media-row button", ".file-card button", ".media-button img"]) {
    const target = container.querySelector(selector)!;
    target.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, button: 0 }));
    document.dispatchEvent(new PointerEvent("pointermove", { clientX: 12 }));
    const drag = store.dragging;
    document.dispatchEvent(new PointerEvent("pointercancel"));
    expect(drag, selector).toEqual(selector === ".media-button img" ? { what: "messages", ids: ["photo"] } : null);
  }
});

function typeInto(el: HTMLTextAreaElement | HTMLInputElement, value: string) {
  const type = el instanceof HTMLTextAreaElement ? HTMLTextAreaElement : HTMLInputElement;
  flushSync(() => {
    Object.getOwnPropertyDescriptor(type.prototype, "value")!.set!.call(el, value);
    el.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

it("keeps drafts through search and page changes, across peers and while a send completes", async () => {
  const { container, store } = await windowWith([]);
  const peer = (device: string) => ({ kind: "with" as const, device });
  const draft = () => container.querySelector("textarea");
  typeInto(draft()!, "Everyone");
  await vi.waitFor(() => expect(draft()?.value).toBe("Everyone"));
  store.setSearch("photo");
  await vi.waitFor(() => expect(draft()).toBeNull());
  store.open(peer("a"));
  await vi.waitFor(() => expect(draft()?.value).toBe(""));
  typeInto(draft()!, "First");
  store.go("settings");
  await vi.waitFor(() => expect(draft()).toBeNull());
  store.open(peer("b"));
  await vi.waitFor(() => expect(draft()?.value).toBe(""));
  typeInto(draft()!, "Second");
  store.open(peer("a"));
  await vi.waitFor(() => expect(draft()?.value).toBe("First"));
  const sent = vi.spyOn(store, "sendText").mockRejectedValueOnce("Try again").mockResolvedValue(undefined);
  await expect(store.sendDraft()).rejects.toBe("Try again");
  expect(store.draft).toBe("First");
  const sending = store.sendDraft();
  store.open(peer("b"));
  await sending;
  expect(sent).toHaveBeenLastCalledWith("First", peer("a"));
  expect(store.draft).toBe("Second");
  store.open(peer("a"));
  expect(store.draft).toBe("");
  store.open({ kind: "all" });
  await vi.waitFor(() => expect(draft()?.value).toBe("Everyone"));
});

it("shares recognition progress, failures and retry between a card and its viewer", async () => {
  const { container, store } = await windowWith([photo(local)]);
  let fail!: (error: string) => void;
  const command = vi.spyOn(store.host.commands, "recognizeImage")
    .mockImplementationOnce(() => new Promise((_, reject) => { fail = reject; }))
    .mockResolvedValue(null);
  const action = rightClick(container.querySelector(".media-button")!).find((item) => item.textContent === "Recognize text")!;
  flushSync(() => action.click());
  await store.recognize("photo");
  expect(command).toHaveBeenCalledTimes(1);
  store.view(photo(local));
  await vi.waitFor(() => expect(container.querySelector(".viewer-ocr-header")?.parentElement?.textContent).toContain("Recognizing…"));
  fail("No text detected");
  await vi.waitFor(() => expect(container.querySelector("dialog")?.textContent).toContain("No text detected"));
  await store.recognize("photo");
  expect(command).toHaveBeenCalledTimes(2);
  expect(store.ocrErrors.has("photo")).toBe(false);
  store.receive({ kind: "ocrStatus", id: "photo", running: true, error: null });
  await store.recognize("photo");
  expect(command).toHaveBeenCalledTimes(2);
  store.receive({ kind: "ocrStatus", id: "photo", running: false, error: null });
  expect(store.recognizing.size).toBe(0);
});

it("opens local documents and saves by message ID without opening a preview", async () => {
  const { container, store } = await windowWith([notes, photo({ kind: "waiting" })]);
  const open = vi.spyOn(store.host.commands, "openFile").mockResolvedValue(null);
  const save = vi.spyOn(store.host.commands, "saveAs").mockResolvedValue(null);
  for (const label of ["Open", "Save As…"]) {
    const item = rightClick(container.querySelector(".file-card")!).find((item) => item.textContent === label);
    flushSync(() => item!.click());
  }
  expect(open).toHaveBeenCalledExactlyOnceWith("notes");
  expect(save).toHaveBeenCalledExactlyOnceWith("notes");
  expect(rightClick(container.querySelector(".media-button")!).some((item) => item.textContent === "Save As…")).toBe(false);
});

it("reserves selecting bubble text for copy and lets the grip start forwarding", async () => {
  const { container, store } = await windowWith([message("txt", 3)]);
  vi.spyOn(document, "elementFromPoint").mockReturnValue(null);
  for (const selector of [".bubble.selectable", ".forward-grip"]) {
    const target = container.querySelector(selector)!;
    target.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, button: 0 }));
    document.dispatchEvent(new PointerEvent("pointermove", { clientX: 12 }));
    const started = store.dragging !== null;
    document.dispatchEvent(new PointerEvent("pointercancel"));
    expect(started).toBe(selector === ".forward-grip");
  }
});

it("sends pasted attachments once to the current chat without disturbing the draft or intercepting text", async () => {
  const { store, container } = await windowWith([]);
  const send = vi.spyOn(store.host.commands, "sendClipboard").mockResolvedValue([]);
  for (const target of [null, "peer"]) {
    if (target) store.open({ kind: "with", device: target });
    await vi.waitFor(() => expect(container.querySelector("textarea")?.value).toBe(""));
    const field = container.querySelector("textarea")!;
    typeInto(field, "Keep this draft");
    for (const kind of ["image", "files", "text"]) {
      send.mockClear();
      const event = new Event("paste", { bubbles: true, cancelable: true });
      const types = kind === "files" ? ["Files"] : ["text/plain"];
      const items = kind === "image" ? [{ kind: "file", type: "image/png" }] : [];
      Object.defineProperty(event, "clipboardData", { value: { types, items } });
      flushSync(() => field.dispatchEvent(event));
      expect(event.defaultPrevented).toBe(kind !== "text");
      if (kind === "text") expect(send).not.toHaveBeenCalled();
      else expect(send).toHaveBeenCalledExactlyOnceWith(target);
      expect(store.draft).toBe("Keep this draft");
      expect(container.querySelector("dialog")).toBeNull();
    }
  }
});

it("recalls the selected messages immediately in chat order", async () => {
  const { store, container } = await windowWith([photo(local), notes]);
  const recall = vi.spyOn(store.host.commands, "recall").mockResolvedValue(null);
  for (const id of ["notes", "photo"]) store.select(id, { toggle: true, range: false });
  const item = rightClick(container.querySelector(".file-card")!).find((i) => i.textContent?.startsWith("Recall"));
  expect(item?.textContent).toContain("2 messages from all devices");
  flushSync(() => item!.click());
  expect(container.querySelector("dialog")).toBeNull();
  await vi.waitFor(() => expect(recall.mock.calls).toEqual([["photo"], ["notes"]]));
});

it("shows expiry counts in the choices and applies the selected retention immediately", async () => {
  const { store, container } = await windowWith([]);
  store.settings = { ...(await store.host.commands.settings()), messageDays: 365 };
  const preview = vi.spyOn(store.host.commands, "expiringCount").mockResolvedValue(12);
  const apply = vi.spyOn(store, "changeSettings").mockResolvedValue();
  store.go("settings");
  const picker = () => container.querySelector<HTMLSelectElement>('[aria-label="Keep messages for"]');
  await vi.waitFor(() => expect(picker()).not.toBeNull());
  await vi.waitFor(() => expect(picker()?.querySelector('[value="30"]')?.textContent).toContain("12 expire here"));
  expect(preview).toHaveBeenCalledWith(30);
  expect(preview).not.toHaveBeenCalledWith(365);
  expect(apply).not.toHaveBeenCalled();
  flushSync(() => {
    picker()!.value = "30";
    picker()!.dispatchEvent(new Event("change", { bubbles: true }));
  });
  expect(container.querySelector("dialog")).toBeNull();
  expect(apply).toHaveBeenCalledExactlyOnceWith({ messageDays: 30 });
});


it("accepts spaced full-width pairing digits and exposes invalid characters", async () => {
  const { store, container } = await windowWith([]);
  store.go("addDevice");
  const tabs = () => container.querySelectorAll<HTMLButtonElement>('[role="tab"]');
  await vi.waitFor(() => expect(tabs().length).toBe(2));
  flushSync(() => tabs()[1]!.click());
  const field = container.querySelector<HTMLInputElement>(".code-field")!;
  const address = container.querySelector<HTMLInputElement>('[placeholder^="Such as"]')!;
  typeInto(address, "192.0.2.1");
  const group = String.fromCharCode(0xff10).repeat(3);
  for (const [value, valid] of [[group + " " + group, true], [group + "x" + group, false], [group.repeat(3), false]] as const) {
    typeInto(field, value);
    expect(field.getAttribute("aria-invalid")).toBe(String(!valid));
    expect(container.querySelector<HTMLButtonElement>('button[type="submit"]')!.disabled).toBe(!valid);
  }
});
