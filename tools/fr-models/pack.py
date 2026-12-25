"""Make every model file of a pack again: python pack.py PACK_FOLDER [FR_MODELS_PROGRAM [SKELETONS]]

Runs the source, builds each `source/<name>.model.json`, and puts the files into `client`. The source is
`<name>.py`, or the only `.py` there is. A recipe with "wearers" is built once for each of them: `<wearer>` in it is
the body, and SKELETONS is a folder with the player's own `<body>.dsk`, from which only the resting places of the
joints are read. What comes out is the same each time, so a change in git is a change in the source."""
import json, subprocess, sys, tempfile
from pathlib import Path

pack, tool = Path(sys.argv[1]), sys.argv[2] if len(sys.argv) > 2 else "fr-models"
client = pack / "client"
client.mkdir(exist_ok=True)
for old in client.glob(pack.name.replace("-", "_") + "_*"):
    old.unlink()
sources = {}
for recipe in sorted((pack / "source").glob("*.model.json")):
    own = recipe.with_name(recipe.name.removesuffix(".model.json") + ".py")
    sources.setdefault(own if own.exists() else next((pack / "source").glob("*.py")), []).append(recipe)
for source, recipes in sources.items():
    with tempfile.TemporaryDirectory() as made:
        made = Path(made)
        subprocess.run([sys.executable, "-B", source, made], check=True)
        for recipe in recipes:
            text = recipe.read_text(encoding="utf-8")
            for wearer in json.loads(text).get("wearers", [""]):
                one = json.loads(text.replace("<wearer>", wearer))
                one.pop("wearers", None)
                (made / recipe.name).write_text(json.dumps(one), encoding="utf-8")
                rests = [Path(sys.argv[3]) / f"{wearer}.dsk"] if wearer else []
                subprocess.run([tool, "build", made / recipe.name, client, *rests], check=True)
        for whole in [*made.glob("*.png"), *made.glob("*.wav")]:
            (client / whole.name).write_bytes(whole.read_bytes())
