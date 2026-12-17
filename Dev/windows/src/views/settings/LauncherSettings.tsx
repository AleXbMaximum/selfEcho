import { useState } from "react";
import type { Launchers } from "../../bindings";
import { InlineError, Spinner, Switch } from "../controls/controls";
import { useStore } from "../useStore";
import { useHostSetting } from "../useHostSetting";
import { Row } from "./Row";

type Place = keyof Launchers;

/**
 * Where selfEcho appears on Windows. The host refuses to turn the last one off, and its words
 * show on the row that asked; the switches show what it kept.
 */
export function LauncherSettings() {
  const { commands } = useStore().host;
  const places = useHostSetting(commands.launchers, commands.setLaunchers);
  const [asked, setAsked] = useState<Place | null>(null);

  const change = (place: Place, on: boolean) => {
    setAsked(place);
    void places.change((now) => ({ ...now, [place]: on }));
  };

  return (
    <section className="settings-section" aria-labelledby="launchers">
      <h2 id="launchers">Show selfEcho in one or more places</h2>
      {places.value === null ? (
        places.error === null ? <Spinner label="Reading where selfEcho appears" /> : <InlineError text={places.error} />
      ) : (
        <>
          <Row
            title="Taskbar"
            description="Show selfEcho on the taskbar even when the window is closed."
            error={asked === "taskbar" ? places.error : null}
          >
            <Switch label="Taskbar" checked={places.value.taskbar} onChange={(on) => change("taskbar", on)} />
          </Row>
          <Row
            title="Screen edge"
            description="Drag the icon to any edge. Drop files on it to send to all devices. Right-click for the menu."
            error={asked === "edge" ? places.error : null}
          >
            <Switch label="Screen edge" checked={places.value.edge} onChange={(on) => change("edge", on)} />
          </Row>
        </>
      )}
    </section>
  );
}
