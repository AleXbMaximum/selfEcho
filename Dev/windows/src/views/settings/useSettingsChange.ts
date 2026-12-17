import type { DeviceSettings } from "../../bindings";
import { useRowAttempts, useStore } from "../useStore";

/** Changes to this device's settings, each failure shown on the row that asked. */
export function useSettingsChange(settings: DeviceSettings) {
  const store = useStore();
  const rows = useRowAttempts();
  const change = (row: string, edit: Partial<DeviceSettings>) => {
    const unchanged = (Object.keys(edit) as (keyof DeviceSettings)[]).every((key) => edit[key] === settings[key]);
    if (unchanged) return Promise.resolve();
    return rows.attempt(row, () => store.changeSettings(edit));
  };
  return { ...rows, change };
}
