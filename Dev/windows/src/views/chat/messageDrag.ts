// Dragging messages onto a sidebar entry, with the pointer rather than HTML drag and drop: on
// Windows Tauri's handler for files from Explorer takes every drop on the window, the page's own
// drags included.

import type { Point } from "../../host/host";
import type { Store } from "../../model/store";
import { entryAt } from "../frame/dropPlace";

/** A press that moves this far is a drag, not a click. */
const threshold = 5;
/** A press here does what the control does, or selects text. */
const notADrag = "button:not(.media-button), a, input, textarea, select, video, .selectable, .message-tools";

type Follower = (at: Point) => void;
const followers = new Set<Follower>();
let lastPointer: Point = { x: 0, y: 0 };

/** For what follows the pointer while messages are dragged: where it is now, and each move after. */
export function followPointer(follower: Follower) {
  followers.add(follower);
  follower(lastPointer);
  return () => {
    followers.delete(follower);
  };
}

/**
 * Watches a press on a message, which becomes a drag of what the message carries once the pointer
 * moves. Escape, losing the window or a press that is cancelled ends it without sending.
 */
export function pressMessage(store: Store, id: string, down: PointerEvent) {
  if (down.button !== 0 || down.ctrlKey || down.metaKey || down.shiftKey) return;
  if (!(down.target instanceof Element)) return;
  if (down.target.closest(notADrag) && !down.target.closest(".forward-grip")) return;
  const start = { x: down.clientX, y: down.clientY };
  let dragging = false;

  const move = (event: PointerEvent) => {
    if (!dragging) {
      if (Math.hypot(event.clientX - start.x, event.clientY - start.y) < threshold) return;
      dragging = true;
      store.beginDrag({ what: "messages", ids: store.carried(id) });
    }
    lastPointer = { x: event.clientX, y: event.clientY };
    for (const follower of followers) follower(lastPointer);
    const place = entryAt(event.clientX, event.clientY);
    store.dragOverEntry(place.kind === "conversation" ? place.conversation : null);
  };
  const finish = (drop: boolean) => {
    document.removeEventListener("pointermove", move);
    document.removeEventListener("pointerup", up);
    document.removeEventListener("pointercancel", cancel);
    window.removeEventListener("keydown", key, true);
    window.removeEventListener("blur", cancel);
    if (!dragging) return;
    swallowNextClick();
    const target = store.dragOver;
    const carried = store.dragging;
    if (drop && target !== null && carried?.what === "messages" && store.takesDrop(target)) {
      void store.dropMessages(carried.ids, target);
    } else {
      store.endDrag();
    }
  };
  const up = () => finish(true);
  const cancel = () => finish(false);
  const key = (event: KeyboardEvent) => {
    if (event.key !== "Escape" || !dragging) return;
    event.preventDefault();
    event.stopPropagation();
    finish(false);
  };
  document.addEventListener("pointermove", move);
  document.addEventListener("pointerup", up);
  document.addEventListener("pointercancel", cancel);
  window.addEventListener("keydown", key, true);
  window.addEventListener("blur", cancel);
}

/** A drag that ends where it began would also click the message or the image it started on. */
function swallowNextClick() {
  const swallow = (event: MouseEvent) => {
    event.preventDefault();
    event.stopPropagation();
  };
  window.addEventListener("click", swallow, { capture: true, once: true });
  // A drag that ends elsewhere clicks nothing, so the next real click must not be eaten.
  setTimeout(() => window.removeEventListener("click", swallow, { capture: true }), 0);
}
