/**
 * The words to show for a failed call. The host throws the core's sentence for the user as a
 * string; anything else is a fault in this window, shown as it is rather than hidden.
 */
export function userText(error: unknown): string {
  if (typeof error === "string") return error;
  if (error instanceof Error) return error.message;
  return String(error);
}
