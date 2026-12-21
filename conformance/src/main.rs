//! Runs the test vectors against an implementation of binc. See `conformance/README.md`.

use binc::document::Document;
use binc::dump::{dump_info, dump_tree};
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const USAGE: &str = "Usage:
  binc-conformance check [--only <group>]... [--tree-only] [<command>...]
      Check an implementation, or binc-rs itself if there is no command
  binc-conformance bless
      Write the .binc files from the .hex files, and the expected results from binc-rs";

/// What an implementation answers for a file
trait Implementation {
    fn tree(&self, file: &Path) -> Result<String>;
    fn info(&self, file: &Path) -> Result<String>;
    /// Read a file, and write the document again
    fn copy(&self, file: &Path) -> Result<Vec<u8>>;
}

struct BincRs;

impl BincRs {
    fn load(file: &Path) -> Result<binc::document::Loaded> {
        Ok(Document::load(&mut fs::File::open(file)?)?)
    }
}

impl Implementation for BincRs {
    fn tree(&self, file: &Path) -> Result<String> {
        Ok(dump_tree(&Self::load(file)?.document.nodes))
    }

    fn info(&self, file: &Path) -> Result<String> {
        Ok(dump_info(&Self::load(file)?))
    }

    fn copy(&self, file: &Path) -> Result<Vec<u8>> {
        let mut bytes = vec![];
        Self::load(file)?.document.write(&mut bytes)?;
        Ok(bytes)
    }
}

/// A program that takes `tree <file>`, `info <file>` or `copy <file> <output>` as its last arguments
struct External(Vec<String>);

impl External {
    fn run(&self, action: &str, files: &[&Path]) -> Result<String> {
        let output = Command::new(&self.0[0])
            .args(&self.0[1..])
            .arg(action)
            .args(files)
            .output()?;
        if !output.status.success() {
            let message = String::from_utf8_lossy(&output.stderr);
            let first = message.lines().next().unwrap_or("no message");
            return Err(format!("{}: {first}", output.status).into());
        }
        Ok(String::from_utf8(output.stdout)?.replace("\r\n", "\n"))
    }
}

impl Implementation for External {
    fn tree(&self, file: &Path) -> Result<String> {
        self.run("tree", &[file])
    }

    fn info(&self, file: &Path) -> Result<String> {
        self.run("info", &[file])
    }

    fn copy(&self, file: &Path) -> Result<Vec<u8>> {
        let output = std::env::temp_dir().join(format!("binc-copy-{}", std::process::id()));
        self.run("copy", &[file, &output])?;
        let bytes = fs::read(&output)?;
        fs::remove_file(&output)?;
        Ok(bytes)
    }
}

fn vectors() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("vectors")
}

/// All files with an extension, sorted by path
fn files(extension: &str) -> Result<Vec<PathBuf>> {
    let mut files = vec![];
    for group in fs::read_dir(vectors())? {
        let group = group?.path();
        if group.is_dir() {
            for file in fs::read_dir(group)? {
                let file = file?.path();
                if file.extension().is_some_and(|e| e == extension) {
                    files.push(file);
                }
            }
        }
    }
    files.sort();
    Ok(files)
}

fn name(file: &Path) -> String {
    let group = file.parent().and_then(Path::file_name).unwrap_or_default();
    let stem = file.file_stem().unwrap_or_default();
    format!("{}/{}", group.to_string_lossy(), stem.to_string_lossy())
}

/// The bytes in a .hex file. Everything from `#` to the end of a line is a comment.
fn read_hex(file: &Path) -> Result<Vec<u8>> {
    let mut digits = String::new();
    for line in fs::read_to_string(file)?.lines() {
        let code = line.split('#').next().unwrap_or_default();
        digits.extend(code.split_whitespace());
    }
    if !digits.is_ascii() || !digits.len().is_multiple_of(2) {
        return Err(format!("{}: not a whole number of bytes", file.display()).into());
    }
    (0..digits.len())
        .step_by(2)
        .map(|i| Ok(u8::from_str_radix(&digits[i..i + 2], 16)?))
        .collect()
}

fn compare(what: &str, actual: Result<String>, expected: &str) -> Option<String> {
    match actual {
        Err(error) => Some(format!("{what}: {error}")),
        Ok(actual) if actual == expected => None,
        Ok(actual) => {
            let line = actual
                .lines()
                .zip(expected.lines())
                .take_while(|(a, e)| a == e)
                .count();
            let get = |text: &str| text.lines().nth(line).unwrap_or("nothing").to_string();
            Some(format!(
                "{what}, line {}: expected `{}`, got `{}`",
                line + 1,
                get(expected),
                get(&actual)
            ))
        }
    }
}

/// Everything that is wrong with the results for a file
fn check(implementation: &dyn Implementation, file: &Path, tree_only: bool) -> Result<Vec<String>> {
    let tree = fs::read_to_string(file.with_extension("tree"))?;
    let info = fs::read_to_string(file.with_extension("info"))?;
    let mut failures = vec![];
    failures.extend(compare("tree", implementation.tree(file), &tree));
    if tree_only {
        return Ok(failures);
    }

    failures.extend(compare("info", implementation.info(file), &info));
    let length: usize = info
        .lines()
        .find_map(|line| line.strip_prefix("length "))
        .ok_or("no length in the .info file")?
        .parse()?;
    match implementation.copy(file) {
        Err(error) => failures.push(format!("copy: {error}")),
        Ok(copy) if copy != fs::read(file)?[..length] => {
            failures.push(format!("copy: not the first {length} bytes of the file"));
        }
        Ok(_) => {}
    }
    Ok(failures)
}

fn bless() -> Result<()> {
    for hex in files("hex")? {
        fs::write(hex.with_extension("binc"), read_hex(&hex)?)?;
    }
    for file in files("binc")? {
        fs::write(file.with_extension("tree"), BincRs.tree(&file)?)?;
        fs::write(file.with_extension("info"), BincRs.info(&file)?)?;
    }
    Ok(())
}

fn run() -> Result<bool> {
    let mut args = std::env::args().skip(1).peekable();
    match args.next().as_deref() {
        Some("bless") => bless().map(|()| true),
        Some("check") => {
            let mut groups = vec![];
            let mut tree_only = false;
            while let Some(option) = args.next_if(|a| a.starts_with("--")) {
                match option.as_str() {
                    "--only" => groups.push(args.next().ok_or(USAGE)?),
                    "--tree-only" => tree_only = true,
                    _ => return Err(USAGE.into()),
                }
            }
            let command: Vec<String> = args.collect();
            let implementation: Box<dyn Implementation> = match command.is_empty() {
                true => Box::new(BincRs),
                false => Box::new(External(command)),
            };

            let (mut passed, mut failed) = (0, 0);
            for file in files("binc")? {
                let name = name(&file);
                let group = name.split('/').next().unwrap_or_default();
                if !groups.is_empty() && !groups.iter().any(|g| g == group) {
                    continue;
                }
                let failures = check(implementation.as_ref(), &file, tree_only)?;
                if failures.is_empty() {
                    passed += 1;
                } else {
                    failed += 1;
                    println!("FAILED {name}\n  {}", failures.join("\n  "));
                }
            }
            println!("{passed} passed, {failed} failed");
            Ok(failed == 0 && passed > 0)
        }
        _ => Err(USAGE.into()),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binc_rs_conforms() {
        let files = files("binc").unwrap();
        assert!(!files.is_empty());
        for file in files {
            let failures = check(&BincRs, &file, false).unwrap();
            assert!(failures.is_empty(), "{}: {failures:?}", name(&file));
        }
    }

    #[test]
    fn hex_and_binc_files_match() {
        for hex in files("hex").unwrap() {
            let bytes = fs::read(hex.with_extension("binc")).unwrap();
            assert_eq!(read_hex(&hex).unwrap(), bytes, "{}", name(&hex));
        }
    }
}
