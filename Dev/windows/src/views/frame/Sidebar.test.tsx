import { flushSync } from "react-dom";
import { createRoot } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Device } from "../../bindings";
import { demoHost } from "../../host/demo/demoHost";
import { withDevice } from "../../model/conversation";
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
  const root = createRoot(container);
  mounted.push(() => root.unmount());
  flushSync(() => root.render(<StoreContext.Provider value={store}><Sidebar /></StoreContext.Provider>));
  const addresses = container.querySelectorAll(".entry-ip");
  return { container, addresses };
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
