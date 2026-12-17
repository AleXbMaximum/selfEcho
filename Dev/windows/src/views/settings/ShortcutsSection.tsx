import { useEffect, useState } from "react";
import type { ShortcutKey, ShortcutPreferences } from "../../bindings";
import { userText } from "../../model/userText";
import { InlineError, Spinner } from "../controls/controls";
import { useHostSetting } from "../useHostSetting";
import { useStore } from "../useStore";
import { Row } from "./Row";
import { defaultWindowsShortcuts, eventToShortcut, formatShortcut } from "./shortcutKeys";

type Field = keyof ShortcutPreferences;

/** The global shortcuts. While one is being recorded, the host lets go of them all so the keys reach this window. */
export function ShortcutsSection() {
  const { commands } = useStore().host;
  const shortcuts = useHostSetting(commands.shortcuts, (state) => commands.setShortcuts(state.preferences));
  const [recording, setRecording] = useState<Field | null>(null);
  const [recordFailure, setRecordFailure] = useState<{ field: Field; text: string } | null>(null);
  const isRecording = recording !== null;

  // The one place that tells the host: true when recording begins, false when it ends, however it ends.
  useEffect(() => {
    if (recording === null) return;
    const field = recording;
    const fail = (failure: unknown) => setRecordFailure({ field, text: userText(failure) });
    commands.setRecordingShortcut(true).then(
      () => setRecordFailure(null),
      (failure: unknown) => {
        setRecording(null);
        fail(failure);
      },
    );
    return () => {
      commands.setRecordingShortcut(false).catch(fail);
    };
  }, [commands, isRecording]);

  const save = (preferences: (now: ShortcutPreferences) => ShortcutPreferences) =>
    void shortcuts.change((state) => ({ ...state, preferences: preferences(state.preferences) }));

  const state = shortcuts.value;
  const row = (field: Field, title: string, description: string, hostError: string | null) => {
    if (!state) return null;
    return (
      <ShortcutRow
        title={title}
        description={description}
        value={state.preferences[field]}
        recording={recording === field}
        error={recordFailure?.field === field ? recordFailure.text : hostError}
        onRecord={() => setRecording(field)}
        onStop={() => setRecording(null)}
        onCapture={(key) => {
          setRecording(null);
          save((now) => ({ ...now, [field]: key }));
        }}
        onClear={() => save((now) => ({ ...now, [field]: null }))}
      />
    );
  };

  return (
    <section className="settings-section" aria-labelledby="shortcuts">
      <div className="section-heading">
        <h2 id="shortcuts">Shortcuts</h2>
        <button type="button" className="button small" onClick={() => save(() => defaultWindowsShortcuts)}>
          Reset defaults
        </button>
      </div>
      <InlineError text={shortcuts.error} />
      {state === null ? (
        shortcuts.error === null && <Spinner label="Reading shortcuts" />
      ) : (
        <>
          {row("toggleWindow", "Open or hide selfEcho", "Bring the window to the front, or minimize it if already active.", state.toggleError)}
          {row("captureScreenshot", "Capture screenshot", "Freeze the screen to select a region or window.", state.captureError)}
        </>
      )}
    </section>
  );
}

function ShortcutRow({
  title,
  description,
  value,
  recording,
  error,
  onRecord,
  onStop,
  onCapture,
  onClear,
}: {
  title: string;
  description: string;
  value: ShortcutKey | null;
  recording: boolean;
  error: string | null;
  onRecord: () => void;
  onStop: () => void;
  onCapture: (key: ShortcutKey) => void;
  onClear: () => void;
}) {
  return (
    <Row title={title} description={description} error={error}>
      <div className="shortcut-controls">
        <button
          type="button"
          className={recording ? "button accent shortcut-pill" : "button shortcut-pill"}
          onClick={recording ? onStop : onRecord}
          onBlur={() => {
            if (recording) onStop();
          }}
          onKeyDown={(e) => {
            if (!recording) return;
            // Tab moves on as usual; the blur that follows ends the recording.
            if (e.key === "Tab") return;
            e.preventDefault();
            e.stopPropagation();
            if (e.key === "Escape") return onStop();
            const captured = eventToShortcut(e);
            if (captured) onCapture(captured);
          }}
        >
          {recording ? "Press keys…" : formatShortcut(value)}
        </button>
        {value !== null && !recording && (
          <button type="button" className="button small" aria-label={`Disable ${title}`} title="Disable shortcut" onClick={onClear}>
            Clear
          </button>
        )}
      </div>
    </Row>
  );
}
