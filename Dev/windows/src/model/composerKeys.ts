/** What Enter does in the message field. */
export type ReturnKeyAction =
  | "send"
  | "newLine"
  /** An input method is composing, and Enter confirms its text. */
  | "leaveToInputMethod";

export function returnKey(shift: boolean, composing: boolean): ReturnKeyAction {
  if (composing) return "leaveToInputMethod";
  return shift ? "newLine" : "send";
}
