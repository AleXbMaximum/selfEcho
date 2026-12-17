import { type KeyboardEvent, type ReactNode, useEffect, useState } from "react";
import type {
  DeviceSettings,
  Launchers,
  OcrLanguage,
  ScreenshotPreset,
  ScreenshotScale,
  ScreenshotSettings,
  ShortcutKey,
  ShortcutPreferences,
  ShortcutState,
} from "../../bindings";
import { moment, platformName, size } from "../../model/format";
import { userText } from "../../model/userText";
import { type Choice, FileName, InlineError, ProgressBar, Select, Spinner, Switch } from "../controls/controls";
import { useAttempt, useStore } from "../useStore";
import { DevicesSection } from "./DevicesSection";

const megabyte = 1_000_000;
const gigabyte = 1_000_000_000;
const none = "none";

/** The offered values, plus the current one when it was set to something else. */
function options(values: readonly number[], current: number | null) {
  if (current === null || values.includes(current)) return values;
  return [...values, current].sort((a, b) => a - b);
}

function choices(values: readonly number[], current: number | null, label: (value: number) => string, noneLabel: string): Choice[] {
  return [...options(values, current).map((v) => ({ value: String(v), label: label(v) })), { value: none, label: noneLabel }];
}

function chosen(value: string): number | null {
  return value === none ? null : Number(value);
}

function messageDays(days: number) {
  switch (days) {
    case 30:
      return "1 month";
    case 90:
      return "3 months";
    case 180:
      return "6 months";
    case 365:
      return "1 year";
    case 730:
      return "2 years";
    default:
      return `${days} days`;
  }
}

function Row({ title, description, error, children, wide }: { title: string; description?: ReactNode; error?: string | null; children?: ReactNode; wide?: boolean }) {
  return (
    <div className={wide ? "row is-wide" : "row"}>
      <div className="row-text">
        <span className="row-title">{title}</span>
        {description && <span className="row-description">{description}</span>}
        <InlineError text={error ?? null} />
      </div>
      {children && <div className="row-control">{children}</div>}
    </div>
  );
}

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
        <Cleanup settings={settings} />
        <DevicesSection />
        <p className="settings-version">selfEcho {store.host.info.version}</p>
      </div>
    </div>
  );
}

function useChange(settings: DeviceSettings) {
  const store = useStore();
  const tries = useAttempt();
  const change = (edit: Partial<DeviceSettings>) => {
    const next = { ...settings, ...edit };
    const same = (Object.keys(edit) as (keyof DeviceSettings)[]).every((key) => next[key] === settings[key]);
    if (same) return;
    tries.attempt(() => store.changeSettings(edit));
  };
  return { ...tries, change };
}

function ThisDevice({ settings }: { settings: DeviceSettings }) {
  const store = useStore();
  const platform = store.host.info.platform;
  const name = useChange(settings);
  const folder = useChange(settings);
  const saving = useChange(settings);
  const session = useAttempt();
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
    name.change({ name: draft.trim() });
  };

  const chooseFolder = () =>
    folder.attempt(async () => {
      const picked = await store.pickFolder();
      if (picked !== null) folder.change({ folder: picked });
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
      <Row title="Name" description="What your other devices call this one." error={name.error}>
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
      <Row title="Folder" description="Everything you receive is saved here under its own name." error={folder.error} wide>
        <FileName name={settings.folder} className="mono folder-path" />
        <button type="button" className="button" onClick={chooseFolder}>
          Change…
        </button>
      </Row>
      <Row title="Save images and files automatically" error={saving.error}>
        <Switch checked={settings.saveFiles} label="Save images and files automatically" onChange={(on) => saving.change({ saveFiles: on })} />
      </Row>
      {settings.saveFiles && (
        <Row title="Only files up to" description="Larger ones wait until you choose Get.">
          <Select
            label="Only files up to"
            value={settings.saveLimit === null ? none : String(settings.saveLimit)}
            choices={choices([100, 500, 1000, 5000].map((m) => m * megabyte), settings.saveLimit, size, "Any size")}
            onChange={(v) => saving.change({ saveLimit: chosen(v) })}
          />
        </Row>
      )}
      <Row title="Receiving" error={session.error}>
        <button type="button" className="button" onClick={() => session.attempt(() => store.setPaused(!store.paused))}>
          {store.paused ? "Resume receiving" : "Pause receiving"}
        </button>
        <button type="button" className="button" onClick={() => session.attempt(() => store.host.commands.quit())}>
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

function LauncherSettings() {
  const { commands } = useStore().host;
  const [locations, setLocations] = useState<Launchers | null>(null);
  const [saving, setSaving] = useState(false);
  const { attempt, error } = useAttempt();

  useEffect(() => {
    attempt(async () => setLocations(await commands.launchers()));
  }, [commands, attempt]);

  const change = (next: Launchers) => {
    setSaving(true);
    attempt(async () => {
      try {
        setLocations(await commands.setLaunchers(next));
      } finally {
        setSaving(false);
      }
    });
  };

  return (
    <section className="settings-section" aria-labelledby="launchers">
      <h2 id="launchers">Show selfEcho in one or more places</h2>
      <InlineError text={error} />
      {locations === null ? (
        error === null && <Spinner label="Reading shortcuts" />
      ) : (
        <>
          <Row title="Taskbar" description="Show selfEcho on the taskbar even when the window is closed.">
            <Switch
              label="Taskbar"
              checked={locations.taskbar}
              disabled={saving || !locations.edge}
              onChange={(taskbar) => change({ ...locations, taskbar })}
            />
          </Row>
          <Row title="Screen edge" description="Drag the icon to any edge. Drop files on it to send to all devices. Right-click for the menu.">
            <Switch
              label="Screen edge"
              checked={locations.edge}
              disabled={saving || !locations.taskbar}
              onChange={(edge) => change({ ...locations, edge })}
            />
          </Row>
        </>
      )}
    </section>
  );
}

const defaultWindowsShortcuts: ShortcutPreferences = {
  toggleWindow: { vk: 0x4c, ctrl: true, alt: true, shift: false, win: false },
  captureScreenshot: { vk: 0x41, ctrl: true, alt: true, shift: false, win: false },
};

function formatShortcut(key: ShortcutKey | null): string {
  if (!key) return "Not set";
  const parts: string[] = [];
  if (key.ctrl) parts.push("Ctrl");
  if (key.alt) parts.push("Alt");
  if (key.shift) parts.push("Shift");
  if (key.win) parts.push("Win");
  const label = vkToLabel(key.vk);
  parts.push(label ?? `Key(${key.vk})`);
  return parts.join("+");
}

function vkToLabel(vk: number): string | null {
  if ((vk >= 0x30 && vk <= 0x39) || (vk >= 0x41 && vk <= 0x5a)) return String.fromCharCode(vk);
  if (vk >= 0x70 && vk <= 0x7b) return `F${vk - 0x6f}`;
  const special: Record<number, string> = {
    0x20: "Space",
    0xba: ";",
    0xbb: "=",
    0xbc: ",",
    0xbd: "-",
    0xbe: ".",
    0xbf: "/",
    0xc0: "`",
    0xdb: "[",
    0xdc: "\\",
    0xdd: "]",
    0xde: "'",
  };
  return special[vk] ?? null;
}

function eventToShortcut(e: KeyboardEvent<HTMLButtonElement>): ShortcutKey | null {
  const vk = e.keyCode;
  if (vkToLabel(vk) === null) return null;
  if (!e.ctrlKey && !e.altKey && !e.metaKey) return null;
  return { vk, ctrl: e.ctrlKey, alt: e.altKey, shift: e.shiftKey, win: e.metaKey };
}

function ShortcutsSection() {
  const { commands } = useStore().host;
  const [state, setState] = useState<ShortcutState | null>(null);
  const [recording, setRecording] = useState<"toggleWindow" | "captureScreenshot" | null>(null);
  const { attempt, error } = useAttempt();

  useEffect(() => {
    attempt(async () => setState(await commands.shortcuts()));
  }, [commands, attempt]);

  useEffect(() => {
    void commands.setRecordingShortcut(recording !== null).catch(() => undefined);
    return () => {
      if (recording !== null) void commands.setRecordingShortcut(false).catch(() => undefined);
    };
  }, [commands, recording]);

  const save = (next: ShortcutPreferences) => {
    attempt(async () => setState(await commands.setShortcuts(next)));
  };

  const renderRecorder = (
    field: "toggleWindow" | "captureScreenshot",
    title: string,
    description: string,
    rowError: string | null,
  ) => {
    if (!state) return null;
    const value = state.preferences[field];
    const active = recording === field;
    return (
      <Row title={title} description={description} error={rowError}>
        <div className="shortcut-controls">
          <button
            type="button"
            className={active ? "button accent shortcut-pill" : "button shortcut-pill"}
            onClick={() => setRecording(active ? null : field)}
            onBlur={() => {
              if (active) setRecording(null);
            }}
            onKeyDown={(e) => {
              if (!active) return;
              e.preventDefault();
              e.stopPropagation();
              if (e.key === "Escape") {
                setRecording(null);
                return;
              }
              const captured = eventToShortcut(e);
              if (!captured) return;
              setRecording(null);
              save({ ...state.preferences, [field]: captured });
            }}
          >
            {active ? "Press keys…" : formatShortcut(value)}
          </button>
          {value !== null && !active && (
            <button
              type="button"
              className="button small"
              aria-label={`Disable ${title}`}
              title="Disable shortcut"
              onClick={() => save({ ...state.preferences, [field]: null })}
            >
              Clear
            </button>
          )}
        </div>
      </Row>
    );
  };

  return (
    <section className="settings-section" aria-labelledby="shortcuts">
      <div className="section-heading">
        <h2 id="shortcuts">Shortcuts</h2>
        <button type="button" className="button small" onClick={() => save(defaultWindowsShortcuts)}>
          Reset defaults
        </button>
      </div>
      <InlineError text={error} />
      {state === null ? (
        error === null && <Spinner label="Reading shortcuts" />
      ) : (
        <>
          {renderRecorder(
            "toggleWindow",
            "Open or hide selfEcho",
            "Bring the window to the front, or minimize it if already active.",
            state.toggleError,
          )}
          {renderRecorder(
            "captureScreenshot",
            "Capture screenshot",
            "Freeze the screen to select a region or window.",
            state.captureError,
          )}
        </>
      )}
    </section>
  );
}

function ScreenshotSection() {
  const store = useStore();
  const { commands } = store.host;
  const [shot, setShot] = useState<ScreenshotSettings | null>(null);
  const [languages, setLanguages] = useState<OcrLanguage[]>([]);
  const { attempt, error } = useAttempt();

  useEffect(() => {
    attempt(async () => {
      const [loaded, langs] = await Promise.all([commands.screenshotSettings(), commands.ocrLanguages()]);
      setShot(loaded);
      setLanguages(langs);
    });
  }, [commands, attempt]);

  const update = (patch: Partial<ScreenshotSettings>) => {
    if (!shot) return;
    const next: ScreenshotSettings = { ...shot, ...patch };
    setShot(next);
    attempt(async () => setShot(await commands.setScreenshotSettings(next)));
  };

  const presetQuality = (preset: ScreenshotPreset, current: number) => {
    switch (preset) {
      case "high":
        return 92;
      case "balanced":
        return 80;
      case "compact":
        return 65;
      default:
        return current;
    }
  };

  return (
    <section className="settings-section" aria-labelledby="screenshots">
      <h2 id="screenshots">Screenshots &amp; OCR</h2>
      <InlineError text={error} />
      {shot === null ? (
        error === null && <Spinner label="Reading screenshot settings" />
      ) : (
        <>
          <Row title="Resolution" description="Keep native HiDPI pixels for sharp text and diagrams.">
            <Select
              label="Resolution"
              value={shot.scale}
              choices={[
                { value: "native", label: "Native (HiDPI)" },
                { value: "logical1x", label: "Standard (1x)" },
              ]}
              onChange={(v) => update({ scale: v as ScreenshotScale })}
            />
          </Row>
          <Row title="Image quality" description="Lossless PNG keeps UI text razor-sharp; JPEG reduces file size.">
            <Select
              label="Image quality"
              value={shot.preset}
              choices={[
                { value: "lossless", label: "Lossless (PNG)" },
                { value: "high", label: "High (JPEG 92%)" },
                { value: "balanced", label: "Balanced (JPEG 80%)" },
                { value: "compact", label: "Compact (JPEG 65%)" },
                { value: "custom", label: "Custom JPEG" },
              ]}
              onChange={(v) => {
                const preset = v as ScreenshotPreset;
                update({ preset, jpegQuality: presetQuality(preset, shot.jpegQuality) });
              }}
            />
          </Row>
          {shot.preset !== "lossless" && (
            <Row title="JPEG quality">
              <div className="quality-slider">
                <input
                  type="range"
                  min={60}
                  max={100}
                  value={shot.jpegQuality}
                  aria-label="JPEG quality"
                  onChange={(e) => update({ preset: "custom", jpegQuality: Number(e.target.value) })}
                />
                <span className="mono">{shot.jpegQuality}%</span>
              </div>
            </Row>
          )}
          <Row
            title="Recognize text in screenshots automatically"
            description="Runs offline with Windows OCR and syncs Markdown to every device."
          >
            <Switch
              label="Recognize text in screenshots automatically"
              checked={shot.autoOcrScreenshots}
              onChange={(autoOcrScreenshots) => update({ autoOcrScreenshots })}
            />
          </Row>
          <Row
            title="Also recognize pasted images"
            description="Recognize text when pasting an image from the clipboard."
          >
            <Switch
              label="Also recognize pasted images"
              checked={shot.autoOcrPastedImages}
              onChange={(autoOcrPastedImages) => update({ autoOcrPastedImages })}
            />
          </Row>
          {store.host.info.platform === "windows" && (
            <Row title="Windows OCR language" description="Uses installed Windows language packs offline.">
              <Select
                label="Windows OCR language"
                value={shot.ocrLanguage ?? "auto"}
                choices={[
                  { value: "auto", label: "Automatic (User profile)" },
                  ...languages.map((lang) => ({ value: lang.tag, label: lang.name })),
                ]}
                onChange={(v) => update({ ocrLanguage: v === "auto" ? null : v })}
              />
            </Row>
          )}
        </>
      )}
    </section>
  );
}

function Cleanup({ settings }: { settings: DeviceSettings }) {
  const store = useStore();
  const tries = useChange(settings);
  const [reviewing, setReviewing] = useState(false);
  const totals = store.totals;
  const self = store.thisDevice;
  const place = self ? `this ${platformName(self.platform)}` : "this device";
  const used = totals ? size(totals.folderBytes) : null;
  const removedSummary =
    totals === null
      ? null
      : totals.removedFiles === 0
        ? "Nothing was removed lately."
        : `${totals.removedFiles === 1 ? "1 file" : `${totals.removedFiles} files`}, ${size(totals.removedBytes)}. Each can be put back for 7 days.`;
  return (
    <section className="settings-section" aria-labelledby="cleanup">
      <div className="section-heading">
        <h2 id="cleanup">Automatic cleanup</h2>
        {used !== null && (
          <span className="section-note">{settings.folderLimit === null ? `${used} used` : `${used} of ${size(settings.folderLimit)} used`}</span>
        )}
      </div>
      {totals && settings.folderLimit !== null && settings.folderLimit > 0 && (
        <ProgressBar value={totals.folderBytes / settings.folderLimit} label="Space used" />
      )}
      <InlineError text={tries.error} />
      <Row title={`Remove files from ${place} after`} description="Files you keep or have edited are never removed.">
        <Select
          label={`Remove files from ${place} after`}
          value={settings.fileDays === null ? none : String(settings.fileDays)}
          choices={choices([7, 14, 30, 60, 90], settings.fileDays, (d) => `${d} days`, "Never")}
          onChange={(v) => tries.change({ fileDays: chosen(v) })}
        />
      </Row>
      <Row title="Keep the folder under" description="When it fills up, the oldest files go first.">
        <Select
          label="Keep the folder under"
          value={settings.folderLimit === null ? none : String(settings.folderLimit)}
          choices={choices([5, 10, 20, 50, 100].map((g) => g * gigabyte), settings.folderLimit, size, "No limit")}
          onChange={(v) => tries.change({ folderLimit: chosen(v) })}
        />
      </Row>
      <Row title="Keep messages for" description="The same on every device. Previews and text in images stay with the message.">
        <Select
          label="Keep messages for"
          value={settings.messageDays === null ? none : String(settings.messageDays)}
          choices={choices([30, 90, 180, 365, 730], settings.messageDays, messageDays, "Forever")}
          onChange={(v) => tries.change({ messageDays: chosen(v) })}
        />
      </Row>
      <div className="row-group">
        <Row title="Recently removed" description={removedSummary}>
          <button
            type="button"
            className="button"
            aria-expanded={reviewing}
            disabled={store.removedFiles.length === 0}
            onClick={() => setReviewing(!reviewing)}
          >
            {reviewing ? "Hide" : "Review"}
          </button>
        </Row>
        {reviewing && store.removedFiles.length > 0 && <RemovedFiles place={place} />}
      </div>
    </section>
  );
}

function RemovedFiles({ place }: { place: string }) {
  const store = useStore();
  return (
    <div className="removed">
      <p className="row-description">Cleanup removed these files from {place}. Each can be put back until the date shown.</p>
      <ul className="removed-list">
        {store.removedFiles.map((file) => (
          <RemovedFileRow key={file.hash} hash={file.hash} name={file.name} line={`${size(file.size)}. Put back until ${moment(file.deletesAtMs)}`} />
        ))}
      </ul>
    </div>
  );
}

function RemovedFileRow({ hash, name, line }: { hash: string; name: string; line: string }) {
  const store = useStore();
  const tries = useAttempt();
  return (
    <li className="removed-item">
      <span className="row-text">
        <FileName name={name} />
        <span className="row-description">{line}</span>
        <InlineError text={tries.error} />
      </span>
      <button type="button" className="button small" aria-label={`Put back ${name}`} onClick={() => tries.attempt(() => store.putBack(hash))}>
        Put back
      </button>
    </li>
  );
}
