/**
 * Messages chosen to send on together: Ctrl+click adds or removes one, Shift+click takes the run
 * from the anchor, a plain click starts over. The anchor is where the next Shift+click starts.
 */
export interface Selection {
  readonly ids: ReadonlySet<string>;
  readonly anchor: string | null;
}

export const noSelection: Selection = { ids: new Set(), anchor: null };

export interface Modifiers {
  /** Ctrl, or Command when the app runs on a Mac for testing. */
  readonly toggle: boolean;
  readonly range: boolean;
}

/** `order` is the ids the timeline shows, oldest first. Ctrl+Shift adds the run to what is chosen. */
export function clicked(selection: Selection, id: string, modifiers: Modifiers, order: readonly string[]): Selection {
  if (modifiers.range) {
    const from = selection.anchor === null ? -1 : order.indexOf(selection.anchor);
    const to = order.indexOf(id);
    if (from < 0 || to < 0) return { ids: new Set([id]), anchor: id };
    const run = order.slice(Math.min(from, to), Math.max(from, to) + 1);
    return { ids: new Set(modifiers.toggle ? [...selection.ids, ...run] : run), anchor: selection.anchor };
  }
  if (modifiers.toggle) {
    const ids = new Set(selection.ids);
    if (!ids.delete(id)) ids.add(id);
    return { ids, anchor: id };
  }
  return { ids: new Set(), anchor: id };
}

/** What a drag or a Send to that starts on `id` carries, oldest first: the selection when it holds `id`, else `id` alone. */
export function carried(selection: Selection, id: string, order: readonly string[]): string[] {
  if (!selection.ids.has(id)) return [id];
  return order.filter((m) => selection.ids.has(m));
}

/** Without the messages that are no longer shown. */
export function within(selection: Selection, order: readonly string[]): Selection {
  const shown = new Set(order);
  const ids = [...selection.ids].filter((id) => shown.has(id));
  const anchor = selection.anchor !== null && shown.has(selection.anchor) ? selection.anchor : null;
  if (ids.length === selection.ids.size && anchor === selection.anchor) return selection;
  return { ids: new Set(ids), anchor };
}
