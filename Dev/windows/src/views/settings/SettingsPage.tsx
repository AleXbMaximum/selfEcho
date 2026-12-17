import { useEffect, useState } from "react";
import type { DeviceSettings } from "../../bindings";
import { size } from "../../model/format";
import { userText } from "../../model/userText";
import { FileName, Select, Spinner, Switch } from "../controls/controls";
import { useStore } from "../useStore";
import { choices, chosen, none } from "./choices";
import { CleanupSection } from "./CleanupSection";
import { DevicesSection } from "./DevicesSection";
import { LauncherSettings } from "./LauncherSettings";
import { Row } from "./Row";
import { ScreenshotSection } from "./ScreenshotSection";
import { ShortcutsSection } from "./ShortcutsSection";
import { useSettingsChange } from "./useSettingsChange";

const megabyte = 1_000_000;

/** This device's settings. Each change goes to the core at once; what it accepts is read back. */
export function SettingsPage() {
  const store = useStore();
  const settings = store.settings;
  if (!settings) {
    return (
      <div className="settings">
        <Spinner label="Reading the settings" />
      </div>
    );
  }
  return (
    <div className="settings">
      <div className="settings-column">
        <ThisDevice settings={settings} />
        {store.host.info.platform === "windows" && <LauncherSettings />}
        <ShortcutsSection />
        <ScreenshotSection />
        <CleanupSection settings={settings} />
        <DevicesSection />
        <p className="settings-version">selfEcho {store.host.info.version}</p>
      </div>
    </div>
  );
}

function ThisDevice({ settings }: { settings: DeviceSettings }) {
  const store = useStore();
  const platform = store.host.info.platform;
  const rows = useSettingsChange(settings);
  const [draft, setDraft] = useState(settings.name);
  const [editing, setEditing] = useState(false);
  const [atLogin, setAtLogin] = useState<boolean | null>(null);
  const [loginError, setLoginError] = useState<string | null>(null);

  useEffect(() => {
    if (!editing) setDraft(settings.name);
  }, [settings.name, editing]);

  useEffect(() => {
    store.startAtLogin().then(setAtLogin, (failure: unknown) => setLoginError(userText(failure)));
  }, [store]);

  const commitName = () => {
    setEditing(false);
    rows.change("name", { name: draft.trim() });
  };

  const chooseFolder = () =>
    rows.attempt("folder", async () => {
      const picked = await store.pickFolder();
      if (picked !== null) await store.changeSettings({ folder: picked });
    });

  const setLogin = (on: boolean) => {
    store
      .setStartAtLogin(on)
      .then(() => store.startAtLogin())
      .then(
        (now) => {
          setAtLogin(now);
          setLoginError(null);
        },
        (failure: unknown) => setLoginError(`Could not change this. ${userText(failure)}`),
      );
  };

  return (
    <section className="settings-section" aria-labelledby="this-device">
      <h2 id="this-device">This device</h2>
      <Row title="Name" description="What your other devices call this one." error={rows.errorOf("name")}>
        <input
          className="field name-field"
          value={draft}
          aria-label="Name"
          onFocus={() => setEditing(true)}
          onChange={(e) => setDraft(e.target.value)}
          onBlur={commitName}
          onKeyDown={(e) => {
            if (e.key === "Enter") e.currentTarget.blur();
            if (e.key === "Escape") {
              setDraft(settings.name);
              setEditing(false);
            }
          }}
        />
      </Row>
      <Row title="Folder" description="Everything you receive is saved here under its own name." error={rows.errorOf("folder")} wide>
        <FileName name={settings.folder} className="mono folder-path" />
        <button type="button" className="button" onClick={chooseFolder}>
          Change…
        </button>
      </Row>
      <Row title="Save images and files automatically" error={rows.errorOf("saving")}>
        <Switch checked={settings.saveFiles} label="Save images and files automatically" onChange={(on) => rows.change("saving", { saveFiles: on })} />
      </Row>
      {settings.saveFiles && (
        <Row title="Only files up to" description="Larger ones wait until you choose Get." error={rows.errorOf("saving")}>
          <Select
            label="Only files up to"
            value={settings.saveLimit === null ? none : String(settings.saveLimit)}
            choices={choices([100, 500, 1000, 5000].map((m) => m * megabyte), settings.saveLimit, size, "Any size")}
            onChange={(v) => rows.change("saving", { saveLimit: chosen(v) })}
          />
        </Row>
      )}
      <Row title="Receiving" error={rows.errorOf("session")}>
        <button type="button" className="button" onClick={() => rows.attempt("session", () => store.setPaused(!store.paused))}>
          {store.paused ? "Resume receiving" : "Pause receiving"}
        </button>
        <button type="button" className="button" onClick={() => rows.attempt("session", () => store.host.commands.quit())}>
          Quit selfEcho
        </button>
      </Row>
      <Row
        title={platform === "mac" ? "Start at login" : "Start with Windows"}
        description="Messages still arrive and notify while the window is closed."
        error={loginError}
      >
        {atLogin === null ? (
          loginError === null && <Spinner />
        ) : (
          <Switch checked={atLogin} label={platform === "mac" ? "Start at login" : "Start with Windows"} onChange={setLogin} />
        )}
      </Row>
    </section>
  );
}
