//! `fr-models build RECIPE OUT [WEARER.dsk]` makes a model's files; `fr-models check FILE...` checks
//! some, as the launcher does with a stranger's.
use fr_models::{Error, Result, check, recipe, skeleton};
use std::{fs, path::Path, process::ExitCode};

fn read(path: &str) -> Result<Vec<u8>> {
    fs::read(path).map_err(|e| Error(format!("{path}: {e}")))
}

fn build(from: &str, out: &str, wearer: Option<&&str>) -> Result<()> {
    let rests = wearer.map(|path| read(path).and_then(|b| skeleton::read(&b))).transpose()?;
    for (name, bytes) in recipe::build(Path::new(from), rests.as_deref())? {
        let path = Path::new(out).join(&name);
        fs::write(&path, &bytes).map_err(|e| Error(format!("{}: {e}", path.display())))?;
        println!("{name} {}", bytes.len());
    }
    Ok(())
}

fn look(files: &[&str]) -> Result<()> {
    for file in files {
        let needs = check(file, &read(file)?).map_err(|e| Error(format!("{file}: {e}")))?;
        println!("{file} is good; it needs {}", if needs.is_empty() { "nothing".into() } else { needs.join(", ") });
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let done = match &args[..] {
        ["build", from, out, rest @ ..] if rest.len() < 2 => build(from, out, rest.first()),
        ["check", files @ ..] if !files.is_empty() => look(files),
        _ => Err(Error("usage: fr-models build RECIPE.json OUT_FOLDER [WEARER.dsk]\n       fr-models check FILE...".into())),
    };
    done.map_or_else(
        |e| {
            eprintln!("{e}");
            ExitCode::FAILURE
        },
        |()| ExitCode::SUCCESS,
    )
}
