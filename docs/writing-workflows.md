# Writing workflows

## Quick paste

- `Ctrl+Shift+Alt+V` pastes the last completed dictation using the version kept in History.
- `Ctrl+Shift+Alt+B` pastes that dictation before AI refinement, with normal dictionary corrections and formatting.
- Change either shortcut in Settings > General. History also has a Quick paste menu.

These actions use the existing safe paste checks. When the target cannot safely receive input, the text is copied and the reason is shown. Quick paste is unavailable during a recording or another paste.

## Fix and remember

In History, open a transcript's **More actions** (three dots) menu and choose **Fix and remember**. Enter the misheard word or phrase and its replacement, then choose **Fix and save to Dictionary**. This updates every matching whole phrase in that transcript and saves the rule in Dictionary together. Earlier versions remain available. Conflicting Dictionary rules must be edited in Dictionary first.

## Compare retries

Open a transcript with a retained recording. Under **Compare retries**, choose a configured speech provider, model, and language, then choose **Try recording**. The recording is sent to that provider; the app's usual provider setting stays unchanged.

The kept result and another result appear side by side with their changed passage highlighted. **Keep this version** changes History and quick paste. You can select an earlier version again. Retrying requires the audio to still exist; comparing saved results does not.

## Pause and continue

In History, choose **New draft**, then **Continue recording**, or use your usual dictation shortcut. Press the shortcut again, or **Pause recording**, to finish one part. Each completed part is saved to the draft without pasting.

Continue recording more parts, edit and save the draft if needed, then choose **Paste draft**. The saved draft remains available afterward. **Stop adding** returns the usual dictation shortcut to individual dictations. Creating another draft preserves older drafts in the selector. Only one draft collects recordings at a time.

Drafts survive restarts. They can contain up to 200,000 characters. Retrying or correcting an already appended recording does not silently rewrite your composed draft; edit the draft explicitly when needed.

**Close draft** stops collection for that draft and hides the editor. When editing, **Save and close** saves the changes first. **Open saved drafts** reopens the editor. **Clear text** empties the saved draft. **Delete draft** removes it from the list. Both ask for confirmation and preserve the original recordings in History.

## Smart pasting

Settings > General > **Smart pasting** adjusts boundary spaces, common sentence starters, and duplicate punctuation using the text beside the cursor. Surrounding text stays in memory on this device and is never stored or sent to a provider by smart pasting.

This works in text fields that expose a real caret through macOS Accessibility or Windows UI Automation. Password fields are not read. Code editors, terminals, and fields that do not expose a usable caret keep the original text. Saved snippet boundaries retain their literal case and punctuation. Turn the setting off to always paste the stored wording exactly.
