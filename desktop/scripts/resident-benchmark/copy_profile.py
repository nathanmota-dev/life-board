"""copy_profile.py <source profile> <target>: copies the data read-only, without tokens or caches."""
import json, pathlib, shutil, sqlite3, sys

source, target = map(pathlib.Path, sys.argv[1:3])
assert target.resolve() != source.resolve() and not target.exists(), "the target must be a new folder"
target.mkdir(parents=True)
with sqlite3.connect(f"file:{source}/life-board.db?mode=ro", uri=True) as old, sqlite3.connect(target / "life-board.db") as new:
    old.backup(new)
    # Never point at a folder outside the copy, and never reach GitHub or Google.
    new.execute("UPDATE app_settings SET uploads_base_dir = NULL")
    new.execute("DELETE FROM github_settings")
    new.execute("DELETE FROM google_settings")
for folder in ("uploads", "pages"):
    if (source / folder).exists():
        shutil.copytree(source / folder, target / folder)
if (source / "pomodoro.json").exists():
    shutil.copy(source / "pomodoro.json", target)
(target / "startup-settings.json").write_text(json.dumps({"startOnLogin": False, "keepInBackground": True}))
