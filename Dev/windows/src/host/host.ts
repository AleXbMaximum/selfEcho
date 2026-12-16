import type { commands, HostEvent, HostInfo, Phase } from "../bindings";

/** Every command but `subscribe`, whose Tauri channel only the real host can make. */
export type Commands = Omit<typeof commands, "subscribe">;

/** A place in the window, in CSS pixels from its top left corner. */
export interface Point {
  readonly x: number;
  readonly y: number;
}

/** Files dragged over the window from Explorer, as the host reports them. */
export type Drag = { kind: "over"; at: Point } | { kind: "leave" } | { kind: "drop"; paths: string[]; at: Point };

/**
 * What the interface needs from the process it runs in: the Tauri host, or in development in a
 * plain browser, the demo host.
 */
export interface Host {
  readonly info: HostInfo;
  readonly commands: Commands;
  /** Call once per page load; `onEvent` receives everything after the answer, and may run before it. */
  subscribe(onEvent: (event: HostEvent) => void): Promise<Phase>;
  /** An image's preview or a video's poster. */
  previewUrl(messageId: string): string;
  /** The file of a video message that is on this device, for a player. */
  fileUrl(messageId: string): string;
  /** Resolves to the function that stops listening. */
  onDrag(handler: (drag: Drag) => void): Promise<() => void>;
}
