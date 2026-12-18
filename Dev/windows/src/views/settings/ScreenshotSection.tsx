import { useEffect, useState } from "react";
import type { OcrLanguage, ScreenshotPreset, ScreenshotScale, ScreenshotSettings } from "../../bindings";
import { InlineError, Select, Spinner, Switch } from "../controls/controls";
import { useHostSetting } from "../useHostSetting";
import { useAttempt, useStore } from "../useStore";
import { Row } from "./Row";
import { maxQuality, minQuality, presetQuality } from "./screenshotQuality";

/** Screenshot format and text recognition. Each change goes to the host; the controls show what it kept. */
export function ScreenshotSection() {
  const store = useStore();
  const { commands } = store.host;
  const settings = useHostSetting(commands.screenshotSettings, commands.setScreenshotSettings);
  const [languages, setLanguages] = useState<OcrLanguage[] | null>(null);
  const languageRead = useAttempt();
  /** The slider's value while it is held, shown only as its label until it is let go. */
  const [dragging, setDragging] = useState<number | null>(null);
  const windows = store.host.info.platform === "windows";

  useEffect(() => {
    if (!windows) return;
    commands.ocrLanguages().then(setLanguages, languageRead.fail);
  }, [commands, windows, languageRead.fail]);

  const shot = settings.value;
  const update = (patch: Partial<ScreenshotSettings>) => void settings.change((now) => ({ ...now, ...patch }));

  const releaseSlider = () => {
    if (dragging === null) return;
    const quality = dragging;
    if (shot !== null && quality === shot.jpegQuality && shot.preset === "custom") return setDragging(null);
    void settings.change((now) => ({ ...now, preset: "custom", jpegQuality: quality })).then(() => setDragging((held) => (held === quality ? null : held)));
  };

  return (
    <section className="settings-section" aria-labelledby="screenshots">
      <h2 id="screenshots">Screenshots &amp; OCR</h2>
      <InlineError text={settings.error} />
      {shot === null ? (
        settings.error === null && <Spinner label="Reading screenshot settings" />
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
                  min={minQuality}
                  max={maxQuality}
                  value={dragging ?? shot.jpegQuality}
                  aria-label="JPEG quality"
                  onChange={(e) => setDragging(Number(e.target.value))}
                  onPointerUp={releaseSlider}
                  onKeyUp={releaseSlider}
                />
                <span className="mono">{dragging ?? shot.jpegQuality}%</span>
              </div>
            </Row>
          )}
          <Row
            title="Recognize text in screenshots automatically"
            description="Windows OCR runs offline. Text syncs with the image."
          >
            <Switch
              label="Recognize text in screenshots automatically"
              checked={shot.autoOcrScreenshots}
              onChange={(autoOcrScreenshots) => update({ autoOcrScreenshots })}
            />
          </Row>
          <Row title="Also recognize pasted images" description="Recognize text when pasting an image from the clipboard.">
            <Switch
              label="Also recognize pasted images"
              checked={shot.autoOcrPastedImages}
              onChange={(autoOcrPastedImages) => update({ autoOcrPastedImages })}
            />
          </Row>
          <Row title="Recognize text in received images"
            description="When an original arrives without text, read it offline and sync the text with the image. For older images, right-click and choose Recognize text.">
            <Switch
              label="Recognize text in received images"
              checked={shot.autoOcrReceivedImages === true}
              onChange={(autoOcrReceivedImages) => update({ autoOcrReceivedImages })}
            />
          </Row>
          {windows && (
            <Row
              title="Windows OCR language"
              description={languages && !languages.some((lang) => /^zh(-|$)/i.test(lang.tag))
                ? "For Chinese, install a Chinese OCR language pack in Windows Settings → Time & language → Language & region."
                : "Automatic checks for Chinese on English systems when a Chinese OCR pack is installed. All recognition runs offline."}
              error={languageRead.error}
            >
              {languages === null ? (
                languageRead.error === null && <Spinner />
              ) : (
                <Select
                  label="Windows OCR language"
                  value={shot.ocrLanguage ?? "auto"}
                  choices={[
                    { value: "auto", label: "Automatic" },
                    ...(shot.ocrLanguage && !languages.some((lang) => lang.tag === shot.ocrLanguage)
                      ? [{ value: shot.ocrLanguage, label: shot.ocrLanguage + " (not installed)" }] : []),
                    ...languages.map((lang) => ({ value: lang.tag, label: lang.name })),
                  ]}
                  onChange={(v) => update({ ocrLanguage: v === "auto" ? null : v })}
                />
              )}
            </Row>
          )}
        </>
      )}
    </section>
  );
}
