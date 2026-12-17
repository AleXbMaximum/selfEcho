import { flushSync } from "react-dom";
import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";
import type { Device } from "../../bindings";
import { demoHost } from "../../host/demo/demoHost";
import { withDevice } from "../../model/conversation";
import { Store } from "../../model/store";
import { StoreContext } from "../useStore";
import { entryAt } from "./dropPlace";
import { Sidebar } from "./Sidebar";

it("shows the local IP even alone and only offers conversations with peers", async () => {
  const store = new Store(await demoHost(new URLSearchParams("demo=alone")));
  const local: Device = {
    id: "pc", name: "PC", platform: "windows", isThis: true, online: true, ip: "192.168.1.20", behind: 0, lastSeenMs: null,
  };
  const peer = { ...local, id: "mac", name: "Mac", platform: "mac" as const, isThis: false, ip: "fd00::1" };
  const container = document.createElement("div");
  const root = createRoot(container);
  const hit = vi.spyOn(document, "elementFromPoint");
  try {
    for (const [others, addresses] of [
      [[], []],
      [[peer], ["fd00::1"]],
      [[{ ...peer, online: false }], ["Last IP fd00::1"]],
      [[{ ...peer, online: false, ip: null }], ["IP unavailable"]],
    ] as const) {
      store.devices = [local, ...others];
      flushSync(() => root.render(<StoreContext.Provider value={store}><Sidebar /></StoreContext.Provider>));
      const ips = container.querySelectorAll(".entry-ip");
      expect(Array.from(ips, (el) => el.textContent)).toEqual([local.ip, ...addresses]);
      expect(ips[0]?.closest("button")).toBeNull();
      expect(container.querySelector("[data-this-device]")?.textContent).toContain("This device");
      hit.mockReturnValue(ips[0]!);
      expect(entryAt(0, 0)).toBe("local");
      if (ips[1]) {
        hit.mockReturnValue(ips[1]);
        expect(entryAt(0, 0)).toEqual(withDevice(peer.id));
        expect(ips[1].closest("button")?.title).toContain("Ctrl+2");
      }
    }
  } finally {
    hit.mockRestore();
    root.unmount();
  }
});
