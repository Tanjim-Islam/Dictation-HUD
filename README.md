<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/readme/logo-light.png">
  <img src="assets/readme/logo-dark.png" alt="Dictation HUD logo" height="72">
</picture>

# Dictation HUD

**Speak anywhere on Windows or macOS. Your words land where you were typing, cleaned up and formatted.**

An open source alternative to Wispr Flow, built with Tauri 2, Rust and React.

[![Latest release](https://img.shields.io/github/v/release/Tanjim-Islam/Dictation-HUD?style=flat-square&color=1a1a1a&label=release)](https://github.com/Tanjim-Islam/Dictation-HUD/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/Tanjim-Islam/Dictation-HUD/total?style=flat-square&color=1a1a1a)](https://github.com/Tanjim-Islam/Dictation-HUD/releases)
[![Platform](https://img.shields.io/badge/platform-Windows%20%7C%20macOS-1a1a1a?style=flat-square&logo=windows11)](#install)
[![Built with Tauri](https://img.shields.io/badge/built%20with-Tauri%202-1a1a1a?style=flat-square&logo=tauri)](https://tauri.app)
[![Rust](https://img.shields.io/badge/core-Rust-1a1a1a?style=flat-square&logo=rust)](src-tauri)

[**Download**](https://github.com/Tanjim-Islam/Dictation-HUD/releases/latest) &nbsp;·&nbsp; [Features](#features) &nbsp;·&nbsp; [How it works](#how-it-works) &nbsp;·&nbsp; [Privacy](#privacy) &nbsp;·&nbsp; [Development](#development)

<br>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/readme/home-dark.png">
  <img src="assets/readme/home-light.png" alt="Dictation HUD home screen with history and stats" width="900">
</picture>

</div>

<br>

## The Flow Bar

Press the shortcut in any app and a small bar appears at the edge of your screen. It shows a live waveform while you speak, and never takes focus from the app you are typing in. Press the shortcut again, or click the check, and your text is pasted right where you left off.

<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/readme/flowbar-dark.gif">
  <img src="assets/readme/flowbar-light.gif" alt="The Flow Bar with a live waveform" width="420">
</picture>

<sub>Cancel on the left, finish on the right. Dock it to the top, bottom, left or right of the screen.</sub>

</div>

## Features

<table>
<tr>
<td width="50%" valign="top">

### 🎙️ Dictate anywhere
One global shortcut (default <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>Alt</kbd> <kbd>H</kbd>) starts and finishes dictation in any app. Short open and close sounds tell you it heard you, and other apps' audio is muted while you talk. Calls and meetings keep their sound.

</td>
<td width="50%" valign="top">

### 🛡️ Safe delivery
Text is pasted only into the window you started in. If you switched apps or tabs, or the window closed, the text is copied to the clipboard instead and the app tells you why.

</td>
</tr>
<tr>
<td valign="top">

### ⚡ Fast, accurate speech to text
Choose Deepgram (Nova-3, 70+ languages including Bengali), ElevenLabs (Scribe v2 Realtime), OpenRouter, an installed local model, or **Custom** for an OpenAI-compatible transcription service. OpenRouter lists models from its transcription catalog and sends the recording when you finish. ElevenLabs can pool several keys and switch keys mid-recording.

</td>
<td valign="top">

### ✨ AI refinement
Optional cleanup with OpenRouter, Ollama, LM Studio, or a custom chat endpoint. Dictated questions and commands stay in the speaker’s voice. If a model answers, adds commentary, or changes wording beyond the supported edits, Dictation HUD uses the formatted transcript.

</td>
</tr>
<tr>
<td valign="top">

### 🕘 History that keeps everything
Every dictation is saved on your computer with its recording. Play it back, copy it, retry the transcript or the refinement, recover an interrupted dictation, or export a WAV.

</td>
<td valign="top">

### 📖 Dictionary and snippets
Teach it names and terms, fix words it keeps mishearing, and say a short trigger to insert saved text exactly as written. It even suggests entries when you fix a word right after dictating.

</td>
</tr>
<tr>
<td valign="top">

### 💻 Made for coding too
In editors and terminals, say "camel case get user name" for `getUserName`, plus snake, pascal, kebab and constant case. Terminal commands keep a lowercase first word and no trailing period.

</td>
<td valign="top">

### 🌗 Light and dark
A calm, warm interface with Light, Dark and System themes, from the title bar or Settings. The Windows tray and Mac menu bar icons follow the system appearance.

</td>
</tr>
</table>

Quick paste, one-step History corrections, retry comparisons, multi-recording drafts, and cursor-aware pasting are described in the [writing workflows guide](docs/writing-workflows.md).

## A closer look

<table>
<tr>
<td width="50%" align="center">
<img src="assets/readme/insights.png" alt="Insights: words per minute, total words, apps and streak" width="100%"><br>
<sub><b>Insights.</b> Words per minute, time saved, the apps you dictate in, and your streak. Calculated on your computer.</sub>
</td>
<td width="50%" align="center">
<img src="assets/readme/dictionary.png" alt="Dictionary with vocabulary, corrections and suggestions" width="100%"><br>
<sub><b>Dictionary.</b> Vocabulary, corrections for misheard words, and suggestions learned from your fixes.</sub>
</td>
</tr>
<tr>
<td align="center">
<img src="assets/readme/snippets.png" alt="Snippets with spoken triggers" width="100%"><br>
<sub><b>Snippets.</b> Say "my linkedin" and the full link is typed for you.</sub>
</td>
<td align="center">
<img src="assets/readme/settings-speech.png" alt="Speech to text settings with an ElevenLabs key pool" width="100%"><br>
<sub><b>Key pool.</b> Add many ElevenLabs keys at once and watch the combined credits live.</sub>
</td>
</tr>
<tr>
<td align="center">
<img src="assets/readme/settings-audio.png" alt="Audio settings with mute and sound options" width="100%"><br>
<sub><b>Audio.</b> Echo cancellation and noise suppression in Rust, plus muting and dictation sounds.</sub>
</td>
<td align="center">
<img src="assets/readme/insights-dark.png" alt="Insights in dark mode" width="100%"><br>
<sub><b>Dark mode.</b> Every screen, in both themes.</sub>
</td>
</tr>
</table>

## How it works

```mermaid
flowchart LR
    A[Press the shortcut] --> B[Microphone opens at once<br/>audio is recorded locally]
    B --> C[Selected speech provider transcribes audio]
    C --> D[Dictionary, snippets<br/>and smart formatting]
    D --> E[Optional AI refinement]
    E --> F[Pasted into the window<br/>you started in]
```

1. **Press the shortcut.** The microphone opens first, so nothing you say at the start is lost, and the recording is saved locally from the first moment.
2. **Speak.** The native app captures audio and handles speech requests. Custom speech endpoints receive the finished recording as a WAV.
3. **Press it again.** Your dictionary corrections, snippets and spoken commands like "new line" are applied, then optional AI refinement.
4. **Done.** The text is pasted into the app you were using, or copied with a clear reason if that app is gone.

## Privacy

- 🔐 **Keys stay in Windows Credential Manager or macOS Keychain.** They never reach the web views and are never written to logs.
- 💾 **Your data stays on your computer.** Transcripts, recordings and your dictionary live in your app data folder (SQLite and Opus files). Recordings are kept 14 days by default; transcripts are kept.
- 📡 **Only what you choose leaves.** Audio goes to the speech provider you pick. Text goes to an AI provider only when AI refinement is on.
- 🚫 **Never from secure fields.** The optional context awareness never reads password or PIN fields, and that text is never saved.

## Install

1. Download the latest installer from [**Releases**](https://github.com/Tanjim-Islam/Dictation-HUD/releases/latest).
2. Open **Settings → Speech to text** and choose your speech service. Each provider remembers its own model and language. All start in English. Deepgram starts with Nova-3, ElevenLabs with Scribe v2 Realtime, and OpenRouter with ElevenLabs Scribe v2. For Local or Custom, choose your own model. For **OpenRouter**, enter your OpenRouter API key. Speech and AI refinement share the key and have separate model selections. For an OpenAI-compatible service, choose **Custom**, enter its API URL and model ID, and save. Add a bearer API key if your server requires one. **Settings → AI refinement → Custom** has its own URL, model, and key.
3. Press <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>Alt</kbd> <kbd>H</kbd> in any app and start talking.

On macOS 14.2 or later, open the universal DMG and drag **Dictation HUD** to **Applications**. The same app runs on Apple silicon and Intel. If Gatekeeper blocks the first launch, use **System Settings > Privacy & Security > Open Anyway** for the downloaded app. Allow Microphone for dictation and system audio capture for echo cancellation or muting. For pasting, allow Dictation HUD in **Privacy & Security > Device Control and Data Access** (called **Accessibility** on earlier macOS versions). An ad hoc signed update can require permission again. If dictation copies text and reports a permission issue after an update, select the updated Dictation HUD application in that pane. Calls and apps using the microphone keep their audio. Closing the window leaves the app in the menu bar.

Windows uses its existing update service. The Mac app checks `appcast.xml` on the v2.3.0 release. The release workflow keeps that feed pointed at the newest stable Mac update, including when the newest GitHub release contains only Windows files. Sparkle authenticates the update ZIP with Ed25519. The app bundle uses ad hoc signing and has no Apple notarization.

> [!TIP]
> Using many free ElevenLabs accounts from one network can get them flagged for "unusual activity". Those keys still show full credit but are refused for live transcription. Dictation HUD sets such keys aside automatically and tells you why in Settings; a paid plan on the account fixes it.

## Development

<details>
<summary><b>Run it locally</b></summary>

<br>

Install Node 20+, Rust stable, CMake and Ninja. Windows 10/11 needs WebView2. On macOS, install the Xcode Command Line Tools. The first build downloads the pinned Sparkle framework and the local speech runtime.

```powershell
npm ci
npm run dev              # the app with hot reload
npm run dev:frontend     # the UI only, in a browser, with a mocked backend
```

Development builds can read API keys from a `.env` file at the repo root (`DEEPGRAM_API_KEY`, `ELEVENLABS_API_KEY`, `OPENROUTER_API_KEY`). Numbered ElevenLabs entries such as `ELEVENLABS_API_KEY_1` through `ELEVENLABS_API_KEY_35` are imported into the credential store in numeric order. A new pool with several keys starts in Multiple APIs mode. A repeated launch preserves edits to an already imported pool.

A packaged app normally takes keys through Settings. To import the keys from a local file on Mac, quit the menu-bar app, then run the following from the folder containing that file. The import uses Keychain. The installer and update archives contain no provider keys.

```sh
open -a "/Applications/Dictation HUD.app" --args --import-provider-env "$PWD/.env"
```

</details>

<details>
<summary><b>Checks (the same ones CI runs)</b></summary>

<br>

```powershell
npm run check:versions
npm run typecheck
npm run lint
npm test
npm run build:frontend
cargo fmt --manifest-path src-tauri/Cargo.toml --check
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml
npx tauri build --no-bundle
```

</details>

<details>
<summary><b>Releases</b></summary>

<br>

Signed installers are built by the release workflow when a `v<version>` tag is pushed. The version in `package.json`, `package-lock.json`, `src-tauri/Cargo.toml`, `src-tauri/Cargo.lock` and `src-tauri/tauri.conf.json` must match the tag.


Build the Mac installer and signed feed locally with `npm ci` followed by `npm run package:mac`. The DMG, update ZIP and appcast are written to `src-tauri/target/mac-release/<version>/`. The signing script uses the dedicated Sparkle Keychain account `com.r0ju.dictationhud`. CI uses the encrypted repository secret `SPARKLE_PRIVATE_KEY` for the same signing key. Keep this key for future releases. A release tag builds Windows and Mac, verifies the Mac signature against the bundled public key, and publishes the staged assets together.

</details>

<details>
<summary><b>Project layout</b></summary>

<br>

```text
src/            React UI: History, Insights, Dictionary, Snippets, Settings, Flow Bar
src-tauri/src/  Rust: session state machine, audio engine, providers and key pool,
                delivery, text pipeline, history database, tray, updates
```

</details>

<div align="center">
<br>
<sub>Made for people who think faster than they type.</sub>
</div>
