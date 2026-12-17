import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";
import { demoHost } from "../../host/demo/demoHost";
import { Store } from "../../model/store";
import { StoreContext } from "../useStore";
import { SettingsPage } from "./SettingsPage";

it("keeps one shortcut available and only shows changes the host saved", async () => {
  const host = await demoHost(new URLSearchParams("demo=alone"));
  const store = new Store(host);
  store.settings = await host.commands.settings();
  const container = document.createElement("div");
  const root = createRoot(container);
  try {
    root.render(
      <StoreContext.Provider value={store}>
        <SettingsPage />
      </StoreContext.Provider>,
    );
    const button = (name: string) => container.querySelector<HTMLButtonElement>(`button[aria-label="${name}"]`)!;
    const check = (taskbar: boolean, edge: boolean) =>
      vi.waitFor(() => {
        expect(button("Taskbar").getAttribute("aria-checked")).toBe(String(taskbar));
        expect(button("Screen edge").getAttribute("aria-checked")).toBe(String(edge));
        expect(button("Taskbar").disabled).toBe(!edge);
        expect(button("Screen edge").disabled).toBe(!taskbar);
      });

    await check(true, false);
    button("Screen edge").click();
    await check(true, true);
    button("Taskbar").click();
    await check(false, true);
    vi.spyOn(host.commands, "setLaunchers").mockRejectedValueOnce("Could not save shortcuts.");
    button("Taskbar").click();
    await vi.waitFor(() => expect(container.textContent).toContain("Could not save shortcuts."));
    await check(false, true);
    button("Taskbar").click();
    await check(true, true);
    button("Screen edge").click();
    await check(true, false);
    expect(container.textContent).not.toContain("Could not save shortcuts.");
  } finally {
    root.unmount();
  }
});
