"""Exercise the published MSI through the Windows accessibility tree on a disposable runner."""
import ctypes
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import time
from uuid import uuid4

from PIL import ImageGrab
import uiautomation as ui


def wait_for(check, description, timeout=12):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if result := check():
            return result
        time.sleep(0.15)
    raise AssertionError(description)


def control(root, name, kind=None):
    factory = getattr(root, kind + "Control") if kind else root.Control
    element = factory(Name=name)
    assert element.Exists(8, 0.15), f"Missing {kind or 'control'}: {name}"
    return element


def click(root, name):
    button = control(root, name, "Button")
    wait_for(lambda: button.IsEnabled, "Disabled button: " + name)
    # Chromium exposes aria-expanded buttons through ExpandCollapse instead of Invoke.
    if invoke := button.GetInvokePattern():
        invoke.Invoke()
    else:
        button.SetFocus()
        wait_for(lambda: ui.GetFocusedControl().Name == name, "Could not focus " + name)
        ui.SendKeys("{Enter}")


def capture(element):
    r = element.BoundingRectangle
    assert r.width() > 0 and r.height() > 0
    return ImageGrab.grab(bbox=(r.left, r.top, r.right, r.bottom), all_screens=True).convert("RGB")


def verify_colors(element, background, foreground):
    image = capture(element)
    pixels = list(image.get_flattened_data())
    assert pixels.count(background) > 8, f"Missing background {background} in {element.Name}"
    # Antialiasing blends small strokes with their background.
    assert any(max(abs(a - b) for a, b in zip(pixel, foreground)) <= 12 for pixel in pixels), (
        f"Missing foreground {foreground} in {element.Name}"
    )


def seed_history(db):
    assert db.execute("SELECT COUNT(*) FROM sessions").fetchone()[0] == 0
    for delivery, recovery in [("draft", None), ("copied", "interrupted")]:
        db.execute("""INSERT INTO sessions
            (id,created_at,trigger,status,provider,model,language,final_text,delivery_status,recovered_from)
            VALUES (?,?,'app','completed','custom','fixture','en','Installer test',?,?)""",
                   (str(uuid4()), int(time.time() * 1000), delivery, recovery))
    db.commit()


def run_theme(exe, db, theme, version):
    # Prepare the profile between launches. All feature interactions below use the installed UI.
    prefs = Path(os.environ["APPDATA"]) / "com.r0ju.dictationhud" / "prefs.json"
    prefs.parent.mkdir(parents=True, exist_ok=True)
    state = json.loads(prefs.read_text(encoding="utf-8-sig")) if prefs.exists() else {}
    state.setdefault("settings", {})["theme"] = theme
    prefs.write_text(json.dumps(state), encoding="utf-8")
    with subprocess.Popen([str(exe)], cwd=exe.parent) as proc:
        try:
            window = ui.WindowControl(searchDepth=1, Name="Dictation HUD", ClassName="Tauri Window")
            assert window.Exists(35, 0.2) and window.ProcessId == proc.pid, "The installed window did not appear"
            window.SetActive()
            control(window, "Pause and continue")
            badge = control(window, "Recovered", "Text")
            control(window, "Draft recording", "Text")
            assert not any("state not managed" in node.Name for node, _ in ui.WalkControl(window))
            if theme == "dark":
                verify_colors(badge, (22, 54, 50), (78, 180, 167))

            for page in ["Insights", "Dictionary", "Snippets", "History"]:
                click(window, page)
                control(window, page if page != "History" else "Pause and continue", "Text")
            click(window, "New draft")
            field = control(window, "Draft text", "Edit")
            # Wait for focus to settle after React expands and scrolls the editor into view.
            field.SetFocus()
            wait_for(lambda: ui.GetFocusedControl().Name == "Draft text", "Draft field did not receive keyboard focus")
            field.SendKeys("Installed draft", interval=0.03)
            click(window, "Save edits")
            wait_for(lambda: db.execute("SELECT text FROM drafts").fetchall() == [("Installed draft",)], "Draft was not saved")
            click(window, "Close draft")
            click(window, "Open saved drafts")
            assert control(window, "Draft text", "Edit").GetValuePattern().Value == "Installed draft"
            click(window, "Delete draft")
            control(window, "Delete this draft?")
            if theme == "dark":
                verify_colors(control(window, "Delete draft", "Button"), (255, 87, 87), (26, 26, 26))
            click(window, "Cancel")
            assert db.execute("SELECT COUNT(*) FROM drafts").fetchone()[0] == 1
            click(window, "Delete draft")
            control(window, "Delete this draft?")
            click(window, "Delete draft")
            wait_for(lambda: db.execute("SELECT COUNT(*) FROM drafts").fetchone()[0] == 0, "Draft was not deleted")
            click(window, "Settings")
            sections = {
                "General": "Dictation shortcut", "Audio": "Microphone", "Speech to text": "Provider",
                "AI refinement": "AI provider", "Flow Bar": "Flow Bar position", "Coding": "Coding awareness",
                "Privacy": "Context awareness", "History": "Keep recordings", "About": "Version " + version,
            }
            navigation = control(window, "Settings sections")
            for section, marker in sections.items():
                click(navigation, section)
                control(window, marker)
            click(window, "Close settings")
            card = control(window, "Draft and quick paste")
            if theme == "dark":
                capture(card).save(Path(os.environ["RUNNER_TEMP"]) / "installed-drafts.png")
            print(f"{theme} passed native navigation, all nine settings sections, and the draft lifecycle", flush=True)
        finally:
            proc.terminate()
            proc.wait(timeout=15)


def main():
    assert os.environ.get("GITHUB_ACTIONS") == "true", "Requires a disposable GitHub runner"
    ctypes.windll.user32.SetProcessDPIAware()
    exe = Path(os.environ["ProgramFiles"]) / "Dictation HUD" / "dictation-hud.exe"
    db_file = Path(os.environ["LOCALAPPDATA"]) / "com.r0ju.dictationhud" / "history" / "dictation.db"
    assert db_file.is_file(), "Run the native first-launch check before this verification"
    with sqlite3.connect(db_file, timeout=10) as db:
        seed_history(db)
        for theme in ("light", "dark"):
            run_theme(exe, db, theme, os.environ["RELEASE_TAG"][1:])


if __name__ == "__main__":
    main()
