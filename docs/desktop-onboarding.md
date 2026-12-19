# Desktop onboarding

The first-run guide opens automatically for new profiles. Users can pause it,
resume it from Home, or open it again from Settings. Pausing saves the current
step locally. It does not mark a lesson or the guide complete.

## Five steps

1. **Welcome.** The four local examples use the same fixed transcript as the
   command library. Switching between them needs no API key, makes no model
   request, and leaves the user's default command unchanged.
2. **Microphone and services.** Pick an available device and configure the
   recognition and writing providers. For a new Aliyun account, choose the
   account region first. Saving configuration moves focus to the next missing
   key. Unsaved edits must be saved or cleared before leaving. The guide
   distinguishes stored configuration from a successful service connection.
3. **Shortcut.** Test the main shortcut without recording, change it, or
   continue using the recording button. Changing the shortcut or returning
   to the test clears its previous feedback.
4. **Dictation.** Record once with 智能整理 and compare the recognized text
   with the result. Accepting it can open the final step directly. The
   alternative opens an optional 列成清单 exercise with a new recording.
   Skipping that exercise keeps the first completion intact.
5. **Ready.** The guide shows the current shortcut and normal delivery
   preference. Starting everyday use exits practice. Insertion into another
   application is not tested during the guide.

## Practice and recovery

The existing persisted lesson identifiers `chat` and `document` now select
`auto` and `checklist` for new recordings. The optional lesson shares the
fourth progress marker. The native engine enforces completion of the first
practice before entering Ready or finishing. It checks the active session,
generation, released resources, source and output. The UI submits the
accepted lesson and destination together with an expected progress version.
Older saved progress and the two-command transition remain readable.

Practice uses the normal microphone, cloud recognition and writing pipeline.
Only practice recordings force preview delivery and disable surrounding input
collection. They count towards usage and respect the history preference.
The sample reading prompts never become recognized text. When practice is open,
secondary command hotkeys cannot override the lesson.

The result view distinguishes recognized text, a recovered draft, and a regular
result. Continuing with a fallback acknowledges its exact output revision.
Retrying a saved result binds the candidate to the original source and base
revision. A candidate with unresolved review issues leaves the old result
intact. Retrying a failed save uses the pending commit ID.

## Validation

From the repository root, build the app and run the isolated browser scenarios
with an unused local port and a fresh output directory.

```powershell
npm --prefix app test
npm --prefix app run build
python -B -X utf8 scripts/onboarding-browser-qa.py --serve --out "$env:TEMP/speakmode-onboarding-$([guid]::NewGuid())"
```

The browser fixtures use synthetic IPC. Native tests cover progress,
shortcut routing and session ownership. Neither verifies a physical
microphone, cloud account, system hotkey registration or external insertion.

Earlier reports cover [0.2.24](experiments/desktop-onboarding-0.2.24-2026-10-18.md)
and [0.2.25](experiments/onboarding-recorder-0.2.25-2026-10-18.md).
