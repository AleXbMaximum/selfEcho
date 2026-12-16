/** How far a file has come, from the core's `progress` events. Times are in milliseconds. */
export interface FileProgress {
  readonly done: number;
  readonly size: number;
  readonly firstDone: number;
  readonly firstAt: number;
  readonly lastAt: number;
}

export function startProgress(done: number, size: number, at: number): FileProgress {
  return { done, size, firstDone: done, firstAt: at, lastAt: at };
}

/** A count that goes back means the transfer started over, so the rate is measured afresh. */
export function advance(progress: FileProgress, done: number, size: number, at: number): FileProgress {
  if (done < progress.done) return startProgress(done, size, at);
  return { ...progress, done, size, lastAt: at };
}

export function fraction(progress: FileProgress) {
  return progress.size === 0 ? 0 : Math.min(1, progress.done / progress.size);
}

/** The time left at the rate seen so far; `null` until a second has been measured. */
export function secondsLeft(progress: FileProgress): number | null {
  const elapsed = (progress.lastAt - progress.firstAt) / 1000;
  const moved = progress.done > progress.firstDone ? progress.done - progress.firstDone : 0;
  if (elapsed < 1 || moved <= 0) return null;
  return Math.max(0, progress.size - progress.done) / (moved / elapsed);
}
