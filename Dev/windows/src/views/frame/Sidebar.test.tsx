import { flushSync } from "react-dom";
import { createRoot } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Device } from "../../bindings";
import { demoHost } from "../../host/demo/demoHost";
import { everyone, withDevice } from "../../model/conversation";
import { Store } from "../../model/store";
import { StoreContext } from "../useStore";
import { entryAt } from "./dropPlace";
import { Sidebar } from "./Sidebar";

const local: Device = {
  id: "pc", name: "PC", platform: "windows", isThis: true, online: true, ip: "192.168.1.20", behind: 0, lastSeenMs: null,
};
const peer: Device = { ...local, id: "mac", name: "Mac", platform: "mac", isThis: false, ip: "fd00::1" };

const mounted: (() => void)[] = [];
afterEach(() => {
  for (const unmount of mounted.splice(0)) unmount();
  vi.restoreAllMocks();
});

/** The sidebar of a store whose devices are this one and `others`. */
async function sidebarWith(others: Device[]) {
  const store = new Store(await demoHost(new URLSearchParams("demo=alone")));
  store.devices = [local, ...others];
  const container = document.createElement("div");
  document.body.append(container);
  const root = createRoot(container);
  mounted.push(() => {
    root.unmount();
    container.remove();
  });
  flushSync(() => root.render(<StoreContext.Provider value={store}><Sidebar /></StoreContext.Provider>));
  const addresses = container.querySelectorAll(".entry-ip");
  return { store, container, addresses };
}

describe("the sidebar's addresses", () => {
  it("shows this device's address even alone, and each peer's or why it has none", async () => {
    const cases: { name: string; others: Device[]; shown: string[] }[] = [
      { name: "alone", others: [], shown: [] },
      { name: "an online peer", others: [peer], shown: ["fd00::1"] },
      { name: "an away peer", others: [{ ...peer, online: false }], shown: ["Last IP fd00::1"] },
      { name: "an away peer never seen", others: [{ ...peer, online: false, ip: null }], shown: ["IP unavailable"] },
    ];
    for (const { name, others, shown } of cases) {
      const { addresses } = await sidebarWith(others);
      expect(Array.from(addresses, (el) => el.textContent), name).toEqual([local.ip, ...shown]);
    }
  });

  it("keeps this device out of the conversations", async () => {
    const { container, addresses } = await sidebarWith([peer]);
    expect(addresses[0]?.closest("button")).toBeNull();
    expect(container.querySelector("[data-this-device]")?.textContent).toContain("This device");
    expect(addresses[1]?.closest("button")?.title).toContain("Ctrl+2");
  });
});

describe("removing a device", () => {
  it("removes the chosen peer even when the name and IP match another device", async () => {
    const live = { ...peer, id: "def56789".repeat(8), ip: "192.168.0.110" };
    const away = { ...live, id: "abc01234".repeat(8), online: false, behind: 2 };
    const { store, container, addresses } = await sidebarWith([live, away]);
    const remove = vi.spyOn(store.host.commands, "removeDevice");
    vi.spyOn(store.host.commands, "devices").mockResolvedValue([local, live]);
    const menus = container.querySelectorAll<HTMLButtonElement>('[aria-haspopup="menu"]');
    expect(menus).toHaveLength(2);
    expect(menus[0]!.title).toContain("Device ID def56789");
    expect(menus[1]!.title).toContain("Device ID abc01234");
    const ask = () => {
      const item = document.querySelector<HTMLButtonElement>('[role="menuitem"].is-danger')!;
      expect(item.textContent).toBe("Remove device…");
      flushSync(() => item.click());
      return container.querySelector<HTMLDialogElement>("dialog")!;
    };
    flushSync(() => menus[0]!.click());
    const first = ask();
    expect(first.textContent).toContain(`Online · ${live.ip}\nDevice ID def56789`);
    expect(document.activeElement?.textContent).toBe("Cancel");
    flushSync(() => first.querySelector<HTMLButtonElement>("[data-autofocus]")!.click());
    expect(container.querySelector("dialog")).toBeNull();
    expect(remove).not.toHaveBeenCalled();

    store.open(withDevice(away.id));
    flushSync(() => addresses[2]!.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true })));
    const second = ask();
    expect(second.textContent).toContain(`Away, 2 to catch up · Last IP ${away.ip}\nDevice ID abc01234`);
    expect(remove).not.toHaveBeenCalled();
    second.querySelector<HTMLButtonElement>(".danger-fill")!.click();
    await vi.waitFor(() => expect(store.conversation).toEqual(everyone));
    expect(remove).toHaveBeenCalledExactlyOnceWith(away.id);
    expect(store.otherDevices).toEqual([live]);
  });

  it("dismisses the confirmation if another device has already removed this peer", async () => {
    const { store, container } = await sidebarWith([peer]);
    const remove = vi.spyOn(store.host.commands, "removeDevice");
    flushSync(() => container.querySelector<HTMLButtonElement>('[aria-haspopup="menu"]')!.click());
    flushSync(() => document.querySelector<HTMLButtonElement>('[role="menuitem"].is-danger')!.click());
    expect(container.querySelector("dialog")).not.toBeNull();
    vi.spyOn(store.host.commands, "devices").mockResolvedValue([local]);
    await store.refreshDevices();
    await vi.waitFor(() => expect(container.querySelector("dialog")).toBeNull());
    expect(remove).not.toHaveBeenCalled();
  });

  it("keeps the device and reports a failed removal", async () => {
    const { store, container } = await sidebarWith([peer]);
    const failure = "Could not save the change.";
    vi.spyOn(store.host.commands, "removeDevice").mockRejectedValueOnce(failure);
    flushSync(() => container.querySelector<HTMLButtonElement>('[aria-haspopup="menu"]')!.click());
    flushSync(() => document.querySelector<HTMLButtonElement>('[role="menuitem"].is-danger')!.click());
    container.querySelector<HTMLButtonElement>("dialog .danger-fill")!.click();
    await vi.waitFor(() => expect(store.problems[0]?.text).toBe(failure));
    expect(store.otherDevices).toEqual([peer]);
  });
});

describe("entryAt", () => {
  it("names what lies under the point: this device, a conversation, or nothing", async () => {
    const { addresses } = await sidebarWith([peer]);
    const hit = vi.spyOn(document, "elementFromPoint");
    hit.mockReturnValue(addresses[0]!);
    expect(entryAt(0, 0), "this device's row").toEqual({ kind: "thisDevice" });
    hit.mockReturnValue(addresses[1]!);
    expect(entryAt(0, 0), "a peer's entry").toEqual({ kind: "conversation", conversation: withDevice(peer.id) });
    hit.mockReturnValue(document.body);
    expect(entryAt(0, 0), "outside every entry").toEqual({ kind: "none" });
    hit.mockReturnValue(null);
    expect(entryAt(0, 0), "outside the window").toEqual({ kind: "none" });
  });
});

it("copies a peer's full ID or last address from its own menu", async () => {
  const away = { ...peer, id: "abc01234".repeat(8), online: false };
  const { store, addresses } = await sidebarWith([away]);
  const copy = vi.spyOn(store.host.commands, "copyText").mockResolvedValue(null);
  for (const label of ["Copy device ID", "Copy last IP address"]) {
    flushSync(() => addresses[1]!.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true })));
    const items = document.querySelectorAll<HTMLButtonElement>('[role="menuitem"]');
    flushSync(() => [...items].find((item) => item.textContent === label)!.click());
  }
  expect(copy.mock.calls).toEqual([[away.id], [away.ip]]);
  expect(store.conversation).toEqual(everyone);
});
