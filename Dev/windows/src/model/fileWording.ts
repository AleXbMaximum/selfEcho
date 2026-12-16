import type { FileCard, Here, Platform } from "../bindings";
import { type Calendar, list, moment, part, shortDate, duration, size, systemCalendar } from "./format";
import { type FileProgress, secondsLeft } from "./progress";

/** The one thing a file card offers for where its file is. */
export type FileAction = { kind: "show"; path: string } | { kind: "get" } | { kind: "stop" } | { kind: "putBack" };

export function fileAction(here: Here): FileAction {
  switch (here.kind) {
    case "yes":
      return { kind: "show", path: here.path };
    case "arriving":
    case "waiting":
      return { kind: "stop" };
    case "removed":
      return { kind: "putBack" };
    case "notSaved":
    case "cleaned":
    case "gone":
      return { kind: "get" };
  }
}

/** `platform` is the host's: Explorer on Windows, Finder when the app runs on a Mac for testing. */
export function actionTitle(action: FileAction, platform: Platform) {
  switch (action.kind) {
    case "show":
      return platform === "mac" ? "Show in Finder" : "Show in Explorer";
    case "get":
      return "Get";
    case "stop":
      return "Stop";
    case "putBack":
      return "Put back";
  }
}

export function actionShortTitle(action: FileAction, platform: Platform) {
  return action.kind === "show" ? "Show" : actionTitle(action, platform);
}

/** The line under a file's name in the chat: its size and where it is. */
export function fileStatus(
  file: FileCard,
  progress: FileProgress | undefined,
  holderNames: readonly string[],
  now: number = Date.now(),
  calendar: Calendar = systemCalendar(),
) {
  const whole = size(file.size);
  const here = file.here;
  switch (here.kind) {
    case "yes":
      return whole;
    case "arriving": {
      const sofar = part(progress?.done ?? here.done, file.size);
      const left = progress ? secondsLeft(progress) : null;
      return left === null ? sofar : `${sofar}, ${duration(left)} left`;
    }
    case "waiting":
      if (file.canGet) return `${whole}, starting soon`;
      if (holderNames.length === 0) return `${whole}, waiting for a device that has it`;
      return `${whole}, arrives when ${list(holderNames, true)} is online`;
    case "notSaved":
      return `${whole}, not saved here`;
    case "removed":
      return `${whole}, removed here. Can be put back until ${moment(here.deletesAtMs, now, calendar)}`;
    case "cleaned":
      return `${whole}, cleaned up here on ${shortDate(here.atMs, calendar)}`;
    case "gone":
      return `${whole}, moved or deleted here`;
  }
}

/** The line under a file's name in the Files list: "312 MB from Windows PC. Arriving now". */
export function fileListing(
  file: FileCard,
  sender: string,
  kept: boolean,
  holderNames: readonly string[],
  now: number = Date.now(),
  calendar: Calendar = systemCalendar(),
) {
  const here = file.here;
  let place: string;
  switch (here.kind) {
    case "yes":
      place = holderNames.length === 0 ? "Only here" : `Also on ${list(holderNames)}`;
      break;
    case "arriving":
      place = "Arriving now";
      break;
    case "waiting":
      place = "Waiting to arrive";
      break;
    case "notSaved":
      place = holderNames.length === 0 ? "Not saved here" : `Not saved here, on ${list(holderNames)}`;
      break;
    case "removed":
      place = `Removed here, can be put back until ${moment(here.deletesAtMs, now, calendar)}`;
      break;
    case "cleaned":
      place = `Cleaned up here on ${shortDate(here.atMs, calendar)}`;
      if (holderNames.length > 0) place += `, still on ${list(holderNames)}`;
      break;
    case "gone":
      place = "Moved or deleted here";
      break;
  }
  if (kept) place += ", kept";
  return `${size(file.size)} from ${sender}. ${place}`;
}
