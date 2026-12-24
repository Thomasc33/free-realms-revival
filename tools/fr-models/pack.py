"""Make every model file of a pack again: python pack.py PACK_FOLDER [FR_MODELS_PROGRAM]

Runs each `source/<name>.py`, builds `source/<name>.model.json`, and puts the files into `client`.
What comes out is the same each time, so a change in git is a change in the source."""
import json, subprocess, sys, tempfile
from pathlib import Path

pack, tool = Path(sys.argv[1]), sys.argv[2] if len(sys.argv) > 2 else "fr-models"
client = pack / "client"
client.mkdir(exist_ok=True)
for recipe in sorted((pack / "source").glob("*.model.json")):
    name = recipe.name.removesuffix(".model.json")
    ours = json.loads(recipe.read_text(encoding="utf-8"))["name"]
    with tempfile.TemporaryDirectory() as made:
        subprocess.run([sys.executable, "-B", recipe.with_name(name + ".py"), made], check=True)
        (Path(made) / recipe.name).write_bytes(recipe.read_bytes())
        for old in client.glob(ours + "[._]*"):
            old.unlink()
        subprocess.run([tool, "build", Path(made) / recipe.name, client], check=True)
        for picture in Path(made).glob("*.png"):
            (client / picture.name).write_bytes(picture.read_bytes())
