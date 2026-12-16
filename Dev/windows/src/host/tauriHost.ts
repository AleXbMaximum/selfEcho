import { Channel } from "@tauri-apps/api/core";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { commands, type HostEvent } from "../bindings";
import type { Host } from "./host";

export async function tauriHost(): Promise<Host> {
  const info = await commands.hostInfo();
  return {
    info,
    commands,
    subscribe(onEvent) {
      const channel = new Channel<HostEvent>();
      channel.onmessage = onEvent;
      return commands.subscribe(channel);
    },
    // A message id is hex and digits, safe in a path as it is.
    previewUrl: (messageId) => `${info.mediaBase}preview/${messageId}`,
    fileUrl: (messageId) => `${info.mediaBase}file/${messageId}`,
    onDrag(handler) {
      // Tauri reports where in physical pixels; the page lays out in CSS pixels.
      const at = (position: { x: number; y: number }) => ({
        x: position.x / window.devicePixelRatio,
        y: position.y / window.devicePixelRatio,
      });
      return getCurrentWebview().onDragDropEvent(({ payload }) => {
        switch (payload.type) {
          case "enter":
          case "over":
            handler({ kind: "over", at: at(payload.position) });
            break;
          case "drop":
            handler({ kind: "drop", paths: payload.paths, at: at(payload.position) });
            break;
          case "leave":
            handler({ kind: "leave" });
            break;
        }
      });
    },
  };
}
