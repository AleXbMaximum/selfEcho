import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";
import { demoHost } from "../../host/demo/demoHost";
import { Store } from "../../model/store";
import { StoreContext } from "../useStore";
import { SettingsPage } from "./SettingsPage";

it("shows the host's refusal on the row that asked and the switches the host kept", async () => {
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
      });
    const refusal = "Choose at least one place to show selfEcho.";

    await check(true, false);
    button("Taskbar").click();
    await vi.waitFor(() => expect(container.textContent).toContain(refusal));
    await check(true, false);
    expect(button("Taskbar").disabled, "the last switch is not greyed out").toBe(false);

    button("Screen edge").click();
    await check(true, true);
    expect(container.textContent).not.toContain(refusal);

    vi.spyOn(host.commands, "setLaunchers").mockRejectedValueOnce("Could not save where selfEcho appears.");
    button("Taskbar").click();
    await vi.waitFor(() => expect(container.textContent).toContain("Could not save where selfEcho appears."));
    await check(true, true);
  } finally {
    root.unmount();
  }
});
