import { createRoot } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { useHostSetting } from "./useHostSetting";

type Setting = ReturnType<typeof useHostSetting<number>>;

const unmounts: (() => void)[] = [];
afterEach(() => {
  for (const unmount of unmounts.splice(0)) unmount();
});

/** A setting whose host starts at 1 and answers each write only when the test says so. */
function mountSetting() {
  const writes: { sent: number; answer: (value: number) => void; refuse: (why: string) => void }[] = [];
  const shown: { current: Setting | null } = { current: null };
  function Probe() {
    shown.current = useHostSetting<number>(
      () => Promise.resolve(1),
      (next) =>
        new Promise((answer, refuse) => {
          writes.push({ sent: next, answer, refuse });
        }),
    );
    return null;
  }
  const root = createRoot(document.createElement("div"));
  unmounts.push(() => root.unmount());
  root.render(<Probe />);
  return { writes, shown, ready: () => vi.waitFor(() => expect(shown.current?.value).toBe(1)) };
}

describe("useHostSetting", () => {
  it("runs changes in turn on the last answer, and never shows an answer a newer change has passed", async () => {
    const { writes, shown, ready } = mountSetting();
    await ready();
    void shown.current!.change((now) => now + 10);
    void shown.current!.change((now) => now + 20);
    await vi.waitFor(() => expect(writes).toHaveLength(1));
    expect(writes[0]!.sent).toBe(11);
    writes[0]!.answer(11);
    await vi.waitFor(() => expect(writes).toHaveLength(2));
    expect(writes[1]!.sent, "built from the answer before it").toBe(31);
    expect(shown.current?.value, "the older answer is held back").toBe(1);
    writes[1]!.answer(31);
    await vi.waitFor(() => expect(shown.current?.value).toBe(31));
  });

  it("keeps the value the host last answered when it refuses a change, and says why", async () => {
    const { writes, shown, ready } = mountSetting();
    await ready();
    void shown.current!.change(() => 5);
    await vi.waitFor(() => expect(writes).toHaveLength(1));
    writes[0]!.refuse("Choose at least one place.");
    await vi.waitFor(() => expect(shown.current?.error).toBe("Choose at least one place."));
    expect(shown.current?.value).toBe(1);
    void shown.current!.change(() => 2);
    await vi.waitFor(() => expect(writes).toHaveLength(2));
    writes[1]!.answer(2);
    await vi.waitFor(() => expect(shown.current?.value).toBe(2));
    expect(shown.current?.error).toBeNull();
  });

  it("falls back to the older answer when the newer change is refused", async () => {
    const { writes, shown, ready } = mountSetting();
    await ready();
    void shown.current!.change(() => 7);
    void shown.current!.change(() => 8);
    await vi.waitFor(() => expect(writes).toHaveLength(1));
    writes[0]!.answer(7);
    await vi.waitFor(() => expect(writes).toHaveLength(2));
    writes[1]!.refuse("No.");
    await vi.waitFor(() => expect(shown.current?.error).toBe("No."));
    expect(shown.current?.value).toBe(7);
  });
});
