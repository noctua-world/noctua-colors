//! The build directory, kept to what the builds this tool makes use.
//!
//! **Cargo removes nothing it built.** A change to a feature, a profile, a
//! dependency's version or the compiler gives a unit a directory of its own
//! beside the one it had, and every crate compiled incrementally keeps a
//! session directory per unit beside them. Measured on this repository's
//! checkout before the sweep first ran: 1,026 unit directories, 434
//! incremental crate directories and 19.2 GB of files, where one run of the
//! gate and one build of the site use 487 units and 2.6 GB.
//!
//! **What is kept is what cargo says the builds use.** Every cargo this tool
//! starts goes through one door, [`crate::check::cargo_command`], and the door
//! notes it here. After a passing `check`, and after a `build` that built the
//! site, each one that builds is asked again — in the directory and with the
//! build directory it was asked with, `--message-format=json` and nothing else
//! changed — and every unit cargo reports, a fresh one too, is named by the
//! path it reports: a unit's own directory, an uplifted file by the unit whose
//! output of the same name is that file, a build script's run by its
//! `OUT_DIR`. What cargo reports and nothing places — a page of documentation
//! among them, which no step of this tool builds — is a refusal, never a
//! guess. The units are written down under the build directory, one record
//! per verb: `check`'s, and `build`'s, whose playground `check` does not build
//! again. A `check --colors-only` writes nothing down and sweeps nothing,
//! because it runs a part of the gate.
//!
//! **Everything else in a profile's directory of units goes**, after a full
//! `check` passes: a unit no record names, a unit whose fingerprint names
//! another compiler than the records' even where a record names it, the layout
//! cargo wrote before units had directories of their own (`deps`,
//! `.fingerprint`, and a build script's `<package>-<hash>`), and an
//! incremental crate directory whose last session began within [`THE_WINDOW`]
//! after a unit of the same crate name was started, where that unit is not
//! kept — or after none. The sweep holds cargo's locks on each directory it
//! removes from, in the order cargo takes them, so it never removes what a
//! cargo running beside it is writing. `cargo xtask build --sweep` is the
//! sweep alone.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use crate::ui;

/// A cargo this tool started through its door, as it was asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Asked {
    /// The directory it ran in, which decides the workspace it builds.
    pub(crate) directory: PathBuf,
    /// Everything after `cargo`.
    pub(crate) args: Vec<String>,
    /// The build directory it was given in `CARGO_TARGET_DIR`, where it was
    /// given one.
    pub(crate) target: Option<PathBuf>,
}

/// Every cargo this process asked for, once each, in the order it first
/// asked.
static ASKED: Mutex<Vec<Asked>> = Mutex::new(Vec::new());

/// Notes a cargo the door has built, so a census can ask it again.
///
/// **Once each**: `dev` builds the site again at every change, and a list
/// that grew with every rebuild would be asked again whole at every rebuild.
pub(crate) fn note(directory: &Path, args: &[&str], target: Option<&Path>) {
    let asked = Asked {
        directory: directory.to_path_buf(),
        args: args.iter().map(|arg| (*arg).to_owned()).collect(),
        target: target.map(Path::to_path_buf),
    };
    let mut noted = ASKED.lock().unwrap_or_else(PoisonError::into_inner);
    if !noted.contains(&asked) {
        noted.push(asked);
    }
}

/// The verbs that compile, and so leave units behind. Every other verb this
/// tool runs — `fmt`, `metadata` — writes no unit and is not asked again.
const BUILDING: [&str; 8] = [
    "bench", "build", "check", "clippy", "doc", "run", "rustdoc", "test",
];

/// The layout cargo wrote before a unit had a directory of its own: every
/// library, binary and test of a profile in one directory, and every
/// fingerprint in another. Nothing the toolchain this tree pins writes them.
const LEGACY: [&str; 2] = ["deps", ".fingerprint"];

/// Cargo's locks on a profile's directory, in the order cargo takes them.
const CARGO_LOCKS: [&str; 3] = [".cargo-build-lock", ".cargo-lock", ".cargo-artifact-lock"];

/// How long after a unit was started its compiler may have begun the
/// incremental session that is that unit's.
///
/// **Measured at about ten milliseconds**, cargo writing a unit's
/// `invoked.timestamp` and then starting the compiler, which opens its session
/// before it reads a source. A minute is slack for a machine under load, and
/// costs nothing: a session is paired with the latest unit of its crate's name
/// started before it, so a wide window only ever reaches further back.
const THE_WINDOW: Duration = Duration::from_secs(60);

/// Where the records of what each build uses are kept, inside the build
/// directory, so `cargo clean` forgets them with what they name.
const RECORDS: &str = "nc-built";

/// The arguments that ask `args` again for what it builds, and report it.
///
/// `--message-format=json` in place of any format asked for; a test run, and
/// a benchmark, asked with `--no-run` and without what follows `--`, which is
/// the harness's; a `run` asked as the `build` it begins with. Everything else
/// is kept as it was asked — `-- -D warnings` too, which clippy is handed
/// through cargo and which cargo compares when it decides a unit is fresh.
/// `None` for a verb that builds nothing.
fn replayed(args: &[String]) -> Option<Vec<String>> {
    let verb = args.first()?;
    if !BUILDING.contains(&verb.as_str()) {
        return None;
    }
    let cut = args
        .iter()
        .position(|arg| arg == "--")
        .unwrap_or(args.len());
    let (asked, handed_on) = args.split_at(cut);
    let mut again: Vec<String> = Vec::new();
    let mut a_format_follows = false;
    for arg in asked {
        if a_format_follows {
            a_format_follows = false;
        } else if arg == "--message-format" {
            a_format_follows = true;
        } else if !arg.starts_with("--message-format=") {
            again.push(arg.clone());
        }
    }
    again.push("--message-format=json".to_owned());
    match verb.as_str() {
        "test" | "bench" => {
            if !again.iter().any(|arg| arg == "--no-run") {
                again.push("--no-run".to_owned());
            }
        }
        "run" => "build".clone_into(&mut again[0]),
        _ => again.extend(handed_on.iter().cloned()),
    }
    Some(again)
}

/// The directory of the unit `path` is inside, if it is inside one:
/// `<profile>/build/<package>/<hash>`.
fn unit_of(path: &Path) -> Option<PathBuf> {
    path.ancestors()
        .find(|directory| is_a_unit(directory))
        .map(Path::to_path_buf)
}

/// Whether `directory` is a unit's: sixteen hexadecimal digits, two levels
/// under a `build`.
fn is_a_unit(directory: &Path) -> bool {
    directory
        .file_name()
        .and_then(std::ffi::OsStr::to_str)
        .is_some_and(is_a_hash)
        && directory
            .parent()
            .and_then(Path::parent)
            .and_then(Path::file_name)
            .is_some_and(|name| name == "build")
}

/// Whether `name` is the sixteen lower-case hexadecimal digits cargo names a
/// unit by.
fn is_a_hash(name: &str) -> bool {
    name.len() == 16
        && name
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

/// Whether `directory` is one profile's directory of units: one holding a lock
/// cargo takes.
fn is_a_profile(directory: &Path) -> bool {
    CARGO_LOCKS
        .iter()
        .any(|lock| directory.join(lock).is_file())
}

/// The name a package's units are filed under: what follows `#` in its id, up
/// to `@`, or the last part of its path where the id names no package.
fn package_of(id: &str) -> Option<&str> {
    let (source, rest) = id.rsplit_once('#')?;
    match rest.split_once('@') {
        Some((name, _)) => Some(name),
        None => source.rsplit('/').next().filter(|name| !name.is_empty()),
    }
}

/// Whether two paths are one file: a link of one inode where the system says
/// so, its length and its time where it does not.
fn the_same_file(one: &Path, other: &Path) -> bool {
    let (Ok(one), Ok(other)) = (std::fs::metadata(one), std::fs::metadata(other)) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        one.dev() == other.dev() && one.ino() == other.ino()
    }
    #[cfg(not(unix))]
    {
        one.len() == other.len()
            && one.modified().ok().is_some()
            && one.modified().ok() == other.modified().ok()
    }
}

/// The unit an uplifted file is a link of: in the profile directory the file
/// sits in, the unit of `package` whose output of the same name is the same
/// file.
///
/// **Or of the crate's name**: a binary's unit writes it under its crate's
/// name, every `-` a `_`, and cargo uplifts it under the binary's —
/// measured, `out/consumer_rust` uplifted as `consumer-rust`, and reported by
/// that name alone.
fn uplifted(path: &Path, package: &str) -> Option<PathBuf> {
    let profile = path.parent()?;
    if !is_a_profile(profile) {
        return None;
    }
    let name = path.file_name()?.to_str()?;
    let names = [name.to_owned(), name.replace('-', "_")];
    std::fs::read_dir(profile.join("build").join(package))
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .find(|unit| {
            is_a_unit(unit)
                && names
                    .iter()
                    .any(|name| the_same_file(&unit.join("out").join(name), path))
        })
}

/// What a census found: the units the builds use, and the compiler that built
/// them.
#[derive(Debug, Default)]
struct Found {
    /// Every unit directory a build reported.
    units: BTreeSet<PathBuf>,
    /// The `rustc` of their fingerprints, which they all share.
    compiler: Option<u64>,
}

/// Every unit `asked` uses, asked of cargo again.
///
/// # Errors
///
/// Returns that a cargo did not run again, or reported a unit nothing in the
/// build directory is, or that two units name two compilers.
fn census(asked: &[Asked]) -> Result<Found, String> {
    let mut found = Found::default();
    for one in asked {
        let Some(again) = replayed(&one.args) else {
            continue;
        };
        let words: Vec<&str> = again.iter().map(String::as_str).collect();
        // **Not through the door**, which would note the census's own cargo
        // as one more build to ask again.
        let output = crate::check::unnoted(&one.directory, &words, one.target.as_deref())
            .output()
            .map_err(|error| {
                format!(
                    "`cargo {}` could not be run again: {error}",
                    words.join(" ")
                )
            })?;
        if !output.status.success() {
            return Err(format!(
                "`cargo {}` passed and refused when it was asked again for what it built:\n{}",
                words.join(" "),
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            let Ok(message) = serde_json::from_str::<serde_json::Value>(line) else {
                continue;
            };
            placed(&message, &mut found.units)?;
        }
    }
    found.compiler = one_compiler(&found.units)?;
    Ok(found)
}

/// Files the unit `message` reports among `units`.
///
/// # Errors
///
/// Returns that cargo reported a unit no directory of the build is.
fn placed(message: &serde_json::Value, units: &mut BTreeSet<PathBuf>) -> Result<(), String> {
    match message["reason"].as_str() {
        Some("build-script-executed") => {
            let out = message["out_dir"].as_str().unwrap_or_default();
            let Some(unit) = unit_of(Path::new(out)) else {
                return Err(format!(
                    "cargo ran a build script whose output directory `{out}` is no unit's"
                ));
            };
            units.insert(unit);
        }
        Some("compiler-artifact") => {
            let package = message["package_id"]
                .as_str()
                .and_then(package_of)
                .unwrap_or_default()
                .to_owned();
            let paths: Vec<PathBuf> = message["filenames"]
                .as_array()
                .into_iter()
                .flatten()
                .chain(std::iter::once(&message["executable"]))
                .filter_map(serde_json::Value::as_str)
                .map(PathBuf::from)
                .collect();
            let mut placed_one = false;
            for path in &paths {
                if let Some(unit) = unit_of(path).or_else(|| uplifted(path, &package)) {
                    units.insert(unit);
                    placed_one = true;
                }
            }
            if !placed_one {
                return Err(format!(
                    "cargo reported {paths:?} of `{package}`, which is in no unit of the build \
                     directory, so what the build uses cannot be said and nothing is removed"
                ));
            }
        }
        _ => {}
    }
    Ok(())
}

/// Every fingerprint a unit keeps: each `.json` of its `fingerprint`
/// directory.
fn fingerprints_of(unit: &Path) -> Vec<serde_json::Value> {
    let Ok(entries) = std::fs::read_dir(unit.join("fingerprint")) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|entry| entry.path().extension().is_some_and(|kind| kind == "json"))
        .filter_map(|entry| {
            let text = std::fs::read_to_string(entry.path()).ok()?;
            serde_json::from_str(&text).ok()
        })
        .collect()
}

/// The compiler a unit was built by, where every fingerprint it keeps names
/// the same one.
fn compiler_of(unit: &Path) -> Option<u64> {
    let compilers: BTreeSet<Option<u64>> = fingerprints_of(unit)
        .iter()
        .map(|json| json["rustc"].as_u64())
        .collect();
    match compilers.into_iter().collect::<Vec<_>>().as_slice() {
        [Some(compiler)] => Some(*compiler),
        _ => None,
    }
}

/// The compiler every unit of `units` was built by.
///
/// # Errors
///
/// Returns that two of them name two compilers, or one names none.
fn one_compiler(units: &BTreeSet<PathBuf>) -> Result<Option<u64>, String> {
    let mut compilers: BTreeSet<u64> = BTreeSet::new();
    for unit in units {
        let Some(compiler) = compiler_of(unit) else {
            return Err(format!(
                "`{}` is a unit the build uses and its fingerprint names no one compiler",
                unit.display()
            ));
        };
        compilers.insert(compiler);
    }
    if compilers.len() > 1 {
        return Err(format!(
            "the units the build uses name {} compilers, and one build has one",
            compilers.len()
        ));
    }
    Ok(compilers.into_iter().next())
}

/// When cargo last started a unit's compiler: its `invoked.timestamp`.
fn started(unit: &Path) -> Option<SystemTime> {
    std::fs::metadata(unit.join("fingerprint").join("invoked.timestamp"))
        .and_then(|metadata| metadata.modified())
        .ok()
}

/// What `rustc -vV` says in `root`, which is the compiler a record is of.
///
/// # Errors
///
/// Returns that it could not be asked.
fn the_compiler(root: &Path) -> Result<String, String> {
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let output = std::process::Command::new(rustc)
        .arg("-vV")
        .current_dir(root)
        .output()
        .map_err(|error| format!("`rustc -vV` did not run: {error}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        Err(format!(
            "`rustc -vV` refused: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

/// The directory cargo builds this workspace in: `target_directory` from
/// `cargo metadata`, which `CARGO_TARGET_DIR` and `build.target-dir` move.
///
/// # Errors
///
/// Returns why `cargo metadata` could not be read, or that it named none.
pub(crate) fn target_directory(root: &Path) -> Result<PathBuf, String> {
    let output = crate::check::cargo_command(
        root,
        &["metadata", "--format-version", "1", "--no-deps"],
        None,
    )
    .output()
    .map_err(|error| format!("`cargo metadata` did not run: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "`cargo metadata` refused: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    serde_json::from_slice::<serde_json::Value>(&output.stdout)
        .map_err(|error| format!("`cargo metadata` did not answer in JSON: {error}"))?
        ["target_directory"]
        .as_str()
        .map(PathBuf::from)
        .ok_or_else(|| "`cargo metadata` named no target directory".to_owned())
}

/// Writes what `asked` uses as the record `name`, beside what the compiler
/// `rustc` says of itself.
///
/// # Errors
///
/// Returns why the census refused or the record could not be written.
fn record(target: &Path, name: &str, rustc: &str, asked: &[Asked]) -> Result<usize, String> {
    let found = census(asked)?;
    let units: Vec<String> = found
        .units
        .iter()
        .map(|unit| {
            unit.strip_prefix(target)
                .unwrap_or(unit)
                .to_string_lossy()
                .replace('\\', "/")
        })
        .collect();
    let written = serde_json::json!({
        "rustc": rustc,
        "compiler": found.compiler,
        "units": units,
    });
    let directory = target.join(RECORDS);
    std::fs::create_dir_all(&directory)
        .map_err(|error| format!("`{}` could not be made: {error}", directory.display()))?;
    let path = directory.join(format!("{name}.json"));
    let partial = directory.join(format!("{name}.json.partial"));
    std::fs::write(&partial, written.to_string())
        .map_err(|error| format!("`{}` could not be written: {error}", partial.display()))?;
    std::fs::rename(&partial, &path)
        .map_err(|error| format!("`{}` could not be put in place: {error}", path.display()))?;
    Ok(units.len())
}

/// The units the records of the compiler `rustc` name, and the compiler their
/// fingerprints name.
///
/// # Errors
///
/// Returns that no record is of this compiler, or that two disagree, or one
/// could not be read.
fn kept(target: &Path, rustc: &str) -> Result<(BTreeSet<PathBuf>, u64), String> {
    let directory = target.join(RECORDS);
    let mut units = BTreeSet::new();
    let mut compilers = BTreeSet::new();
    for entry in std::fs::read_dir(&directory)
        .into_iter()
        .flatten()
        .flatten()
    {
        let path = entry.path();
        if path.extension().is_none_or(|kind| kind != "json") {
            continue;
        }
        let text = std::fs::read_to_string(&path)
            .map_err(|error| format!("`{}` could not be read: {error}", path.display()))?;
        let json: serde_json::Value = serde_json::from_str(&text)
            .map_err(|error| format!("`{}` is not a record: {error}", path.display()))?;
        if json["rustc"].as_str() != Some(rustc) {
            continue;
        }
        compilers.insert(json["compiler"].as_u64());
        units.extend(
            json["units"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(serde_json::Value::as_str)
                .map(|unit| target.join(unit)),
        );
    }
    match compilers.into_iter().collect::<Vec<_>>().as_slice() {
        [Some(compiler)] => Ok((units, *compiler)),
        [] => Err(format!(
            "no build of this compiler is written down under `{}`, so what the build \
             directory's units are for cannot be said and nothing is removed: `cargo xtask \
             check` writes down what its builds use and sweeps after it",
            directory.display()
        )),
        _ => Err(format!(
            "the records under `{}` of this compiler name different fingerprints for it, so \
             nothing is removed: `cargo xtask check` writes them again",
            directory.display()
        )),
    }
}

/// What a sweep removed, by why.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Swept {
    /// Units no record names.
    pub(crate) other_builds: usize,
    /// Units whose fingerprint names another compiler.
    pub(crate) another_compiler: usize,
    /// Incremental crate directories of no unit kept.
    pub(crate) incremental: usize,
    /// Directories of cargo's earlier layout.
    pub(crate) legacy: usize,
    /// The bytes their files held that no other link holds.
    pub(crate) bytes: u64,
}

/// Every profile directory under `target`: the build directory's own, a
/// target's under it, and a build directory's of its own inside it.
fn profiles(target: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut waiting = vec![(target.to_path_buf(), 0_usize)];
    while let Some((directory, depth)) = waiting.pop() {
        if is_a_profile(&directory) {
            found.push(directory);
            continue;
        }
        if depth == 3 {
            continue;
        }
        for entry in std::fs::read_dir(&directory)
            .into_iter()
            .flatten()
            .flatten()
        {
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                waiting.push((entry.path(), depth + 1));
            }
        }
    }
    found.sort();
    found
}

/// Cargo's locks on `profile`, held: taken in cargo's order, each waited for
/// where a cargo holds it, and said.
///
/// # Errors
///
/// Returns that a lock could not be opened or taken.
fn hold(profile: &Path) -> Result<Vec<std::fs::File>, String> {
    let mut held = Vec::new();
    for name in CARGO_LOCKS {
        let path = profile.join(name);
        let file = match std::fs::File::open(&path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                return Err(format!("`{}` could not be opened: {error}", path.display()));
            }
        };
        match file.try_lock() {
            Ok(()) => {}
            Err(std::fs::TryLockError::WouldBlock) => {
                ui::detail(&format!(
                    "a cargo holds `{}`, and the sweep waits for it",
                    path.display()
                ));
                file.lock().map_err(|error| {
                    format!("`{}` could not be locked: {error}", path.display())
                })?;
            }
            Err(std::fs::TryLockError::Error(error)) => {
                return Err(format!("`{}` could not be locked: {error}", path.display()));
            }
        }
        held.push(file);
    }
    Ok(held)
}

/// One unit directory of a profile, as the sweep reads it.
#[derive(Debug)]
struct Unit {
    /// Its directory.
    directory: PathBuf,
    /// The crate it compiles, from the dependency file its compiler wrote.
    named: Option<String>,
    /// When cargo last started its compiler.
    started: Option<SystemTime>,
    /// The compiler its fingerprints name, where they name one.
    compiler: Option<u64>,
    /// Whether a record keeps it under this compiler.
    kept: bool,
}

/// The crate a unit compiles: its dependency file's name, without the unit's
/// hash, in the spelling a crate's name has.
fn crate_of(unit: &Path) -> Option<String> {
    let name = std::fs::read_dir(unit.join("out"))
        .ok()?
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter_map(|name| name.strip_suffix(".d").map(str::to_owned))
        .min()?;
    let bare = match name.rsplit_once('-') {
        Some((bare, hash)) if is_a_hash(hash) => bare.to_owned(),
        _ => name,
    };
    Some(bare.replace('-', "_"))
}

/// When an incremental crate directory's last session began: the time its
/// compiler wrote into the session's name, in base 36, in microseconds.
fn last_session(crate_directory: &Path) -> Option<SystemTime> {
    std::fs::read_dir(crate_directory)
        .ok()?
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let micros =
                u64::from_str_radix(name.strip_prefix("s-")?.split('-').next()?, 36).ok()?;
            SystemTime::UNIX_EPOCH.checked_add(Duration::from_micros(micros))
        })
        .max()
}

/// Whether the incremental crate directory `named`, whose last session began
/// at `began`, is a kept unit's: the unit of the same crate name started
/// latest before the session, within [`THE_WINDOW`] of it, is kept.
fn incremental_is_kept(units: &[Unit], named: &str, began: SystemTime) -> bool {
    units
        .iter()
        .filter(|unit| unit.named.as_deref() == Some(named))
        .filter_map(|unit| Some((unit.started?, unit)))
        .filter(|(started, _)| *started <= began)
        .max_by_key(|(started, _)| *started)
        .is_some_and(|(started, unit)| {
            began
                .duration_since(started)
                .is_ok_and(|since| since <= THE_WINDOW)
                && unit.kept
        })
}

/// How many bytes the files under `path` hold that no link outside it holds.
fn size_of(path: &Path) -> u64 {
    let mut bytes = 0;
    let mut waiting = vec![path.to_path_buf()];
    while let Some(next) = waiting.pop() {
        let Ok(metadata) = std::fs::symlink_metadata(&next) else {
            continue;
        };
        if metadata.is_dir() {
            waiting.extend(
                std::fs::read_dir(&next)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|entry| entry.path()),
            );
        } else if !linked_elsewhere(&metadata) {
            bytes += metadata.len();
        }
    }
    bytes
}

/// Whether another link holds the same file, so removing this one frees
/// nothing: an uplifted binary is one link of its unit's.
#[cfg(unix)]
fn linked_elsewhere(metadata: &std::fs::Metadata) -> bool {
    std::os::unix::fs::MetadataExt::nlink(metadata) > 1
}

/// Whether another link holds the same file: not asked of this system.
#[cfg(not(unix))]
const fn linked_elsewhere(_metadata: &std::fs::Metadata) -> bool {
    false
}

/// Removes `path`, adding what it held to `bytes`.
///
/// # Errors
///
/// Returns why it could not be removed.
fn remove(path: &Path, bytes: &mut u64) -> Result<(), String> {
    let held = size_of(path);
    let removed = if path.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    };
    removed.map_err(|error| format!("`{}` could not be removed: {error}", path.display()))?;
    *bytes += held;
    Ok(())
}

/// Sweeps one profile's directory, holding cargo's locks on it.
///
/// # Errors
///
/// Returns what could not be locked or removed.
fn sweep_one(
    profile: &Path,
    kept: &BTreeSet<PathBuf>,
    compiler: u64,
    swept: &mut Swept,
) -> Result<(), String> {
    let _held = hold(profile)?;
    for name in LEGACY {
        let path = profile.join(name);
        if path.is_dir() {
            remove(&path, &mut swept.bytes)?;
            swept.legacy += 1;
        }
    }
    let mut units: Vec<Unit> = Vec::new();
    for package in std::fs::read_dir(profile.join("build"))
        .into_iter()
        .flatten()
        .flatten()
    {
        let package = package.path();
        let children: Vec<PathBuf> = std::fs::read_dir(&package)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .collect();
        if !children.iter().any(|child| is_a_unit(child)) {
            let named = package
                .file_name()
                .and_then(std::ffi::OsStr::to_str)
                .unwrap_or_default();
            if named
                .rsplit_once('-')
                .is_some_and(|(_, hash)| is_a_hash(hash))
            {
                remove(&package, &mut swept.bytes)?;
                swept.legacy += 1;
            }
            continue;
        }
        for directory in children.into_iter().filter(|child| is_a_unit(child)) {
            let its = compiler_of(&directory);
            units.push(Unit {
                named: crate_of(&directory),
                started: started(&directory),
                compiler: its,
                kept: kept.contains(&directory) && its == Some(compiler),
                directory,
            });
        }
    }
    for crate_directory in std::fs::read_dir(profile.join("incremental"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
    {
        let named = crate_directory
            .file_name()
            .and_then(std::ffi::OsStr::to_str)
            .and_then(|name| name.rsplit_once('-'))
            .map(|(named, _)| named.to_owned());
        let its = named
            .zip(last_session(&crate_directory))
            .is_some_and(|(named, began)| incremental_is_kept(&units, &named, began));
        if !its {
            remove(&crate_directory, &mut swept.bytes)?;
            swept.incremental += 1;
        }
    }
    for unit in units.iter().filter(|unit| !unit.kept) {
        remove(&unit.directory, &mut swept.bytes)?;
        if unit.compiler.is_some_and(|its| its != compiler) {
            swept.another_compiler += 1;
        } else {
            swept.other_builds += 1;
        }
    }
    for package in std::fs::read_dir(profile.join("build"))
        .into_iter()
        .flatten()
        .flatten()
    {
        let empty =
            std::fs::read_dir(package.path()).is_ok_and(|mut entries| entries.next().is_none());
        if empty {
            remove(&package.path(), &mut swept.bytes)?;
        }
    }
    Ok(())
}

/// Sweeps every profile directory under `target` of what the records of the
/// compiler `rustc` do not keep.
///
/// # Errors
///
/// Returns why nothing could be kept, or what could not be locked or removed.
fn sweep(target: &Path, rustc: &str) -> Result<Swept, String> {
    let (kept, compiler) = kept(target, rustc)?;
    let mut swept = Swept::default();
    for profile in profiles(target) {
        sweep_one(&profile, &kept, compiler, &mut swept)?;
    }
    Ok(swept)
}

/// The cargo `cargo xtask` runs before this tool starts, which no step asks
/// for: the alias in `.cargo/config.toml`, building this tool to run it.
fn this_tool(root: &Path) -> Asked {
    Asked {
        directory: root.to_path_buf(),
        args: ["run", "--quiet", "--package", "xtask"]
            .map(str::to_owned)
            .to_vec(),
        target: None,
    }
}

/// Every cargo this process asked for, and this tool's own build.
fn so_far(root: &Path) -> Vec<Asked> {
    let mut asked = ASKED.lock().unwrap_or_else(PoisonError::into_inner).clone();
    asked.push(this_tool(root));
    asked
}

/// After a full `check` passes: what its builds use written down, and the
/// build directory swept of everything no record names.
///
/// # Errors
///
/// Returns why the census or the sweep refused.
pub(crate) fn after_a_passing_check(root: &Path) -> Result<(), String> {
    let target = target_directory(root)?;
    let rustc = the_compiler(root)?;
    record(&target, "check", &rustc, &so_far(root))?;
    say(&sweep(&target, &rustc)?);
    Ok(())
}

/// After a `build` that built the site: what its builds use written down as
/// `build`'s, so the sweep after a `check` keeps the playground it does not
/// build. Nothing is removed.
///
/// # Errors
///
/// Returns why the census refused or the record could not be written.
pub(crate) fn after_a_build(root: &Path) -> Result<(), String> {
    let target = target_directory(root)?;
    record(&target, "build", &the_compiler(root)?, &so_far(root))?;
    Ok(())
}

/// `cargo xtask build --sweep`: the sweep `check` makes after a pass, alone,
/// keeping what the last records of this compiler name.
///
/// # Errors
///
/// Returns why nothing could be kept, or what could not be locked or removed.
pub(crate) fn run(root: &Path) -> Result<(), String> {
    let target = target_directory(root)?;
    say(&sweep(&target, &the_compiler(root)?)?);
    Ok(())
}

/// Says what a sweep removed.
fn say(swept: &Swept) {
    ui::ok(&format!(
        "the build directory holds what this tool's builds use: {} unit(s) of other builds, \
         {} of another compiler, {} incremental crate directory(ies) and {} of cargo's \
         earlier layout removed, {} freed",
        swept.other_builds,
        swept.another_compiler,
        swept.incremental,
        swept.legacy,
        in_words(swept.bytes)
    ));
}

/// A number of bytes as a reader takes it in: mebibytes, or gibibytes to a
/// tenth.
fn in_words(bytes: u64) -> String {
    const MEBIBYTE: u64 = 1 << 20;
    const GIBIBYTE: u64 = 1 << 30;
    if bytes >= GIBIBYTE {
        format!(
            "{}.{} GiB",
            bytes / GIBIBYTE,
            bytes % GIBIBYTE * 10 / GIBIBYTE
        )
    } else {
        format!("{} MiB", bytes / MEBIBYTE)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Asked, THE_WINDOW, Unit, census, crate_of, in_words, incremental_is_kept, is_a_unit, kept,
        last_session, package_of, placed, profiles, record, replayed, sweep, the_compiler,
    };
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::{Path, PathBuf};
    use std::time::{Duration, SystemTime};

    /// A directory of a test's own under the system's temporary directory,
    /// removed when the test ends, passed or failed.
    struct Scratch {
        /// The directory the test writes in.
        root: PathBuf,
    }

    impl Scratch {
        /// A scratch named for `what`, so one found left behind says which
        /// test made it; the process id and a counter keep two apart.
        fn new(what: &str) -> Self {
            static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let nth = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let root = std::env::temp_dir().join(format!(
                "noctua-colors-sweep-{what}-{}-{nth}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(&root).expect("a writable scratch");
            Self { root }
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    /// Writes `files` under `root`.
    fn write(root: &Path, files: &[(&str, &str)]) {
        for (name, text) in files {
            let path = root.join(name);
            std::fs::create_dir_all(path.parent().expect("a file has a directory"))
                .expect("a writable scratch");
            std::fs::write(&path, text).expect("a writable scratch");
        }
    }

    /// A repository shaped as this one is, at `version`: a workspace of `a`, a
    /// library with a build script; `b`, a library, a binary and an
    /// integration test over both; and `w`, a library built as `noctua-wasm`
    /// is, for a target named and in release. Beside it, outside it, `g`, a
    /// crate of its own as the generated crate is, and `consumer`, which runs
    /// over `g` as the example consumer does, its binary's name hyphenated
    /// as `consumer-rust`'s is.
    fn a_workspace(root: &Path, version: &str) {
        let package = |name: &str| {
            format!("[package]\nname = \"{name}\"\nversion = \"{version}\"\nedition = \"2024\"\n")
        };
        let a = package("a");
        let b = format!(
            "{}\n[dependencies]\na = {{ path = \"../a\" }}\n",
            package("b")
        );
        let w = format!(
            "{}\n[lib]\ncrate-type = [\"cdylib\", \"rlib\"]\n\n[dependencies]\na = {{ path = \"../a\" }}\n",
            package("w")
        );
        let g = format!("[workspace]\n\n{}", package("g"));
        let consumer = format!(
            "[workspace]\n\n{}\n[dependencies]\ng = {{ path = \"../g\" }}\n",
            package("the-consumer")
        );
        write(
            root,
            &[
                (
                    "Cargo.toml",
                    "[workspace]\nmembers = [\"a\", \"b\", \"w\"]\nexclude = [\"g\", \"consumer\"]\nresolver = \"3\"\n",
                ),
                ("a/Cargo.toml", &a),
                (
                    "a/build.rs",
                    "fn main() {\n    println!(\"cargo::rerun-if-changed=build.rs\");\n}\n",
                ),
                (
                    "a/src/lib.rs",
                    "//! A.\n\n/// One.\n#[must_use]\npub const fn one() -> u32 {\n    1\n}\n",
                ),
                ("b/Cargo.toml", &b),
                (
                    "b/src/lib.rs",
                    "//! B.\n\n/// Two.\n#[must_use]\npub const fn two() -> u32 {\n    a::one() + 1\n}\n",
                ),
                (
                    "b/src/main.rs",
                    "//! B's binary.\n\nfn main() {\n    assert_eq!(b::two(), 2);\n}\n",
                ),
                (
                    "b/tests/it.rs",
                    "//! B's suite.\n\n#[test]\nfn two() {\n    assert_eq!(b::two(), 2);\n}\n",
                ),
                ("w/Cargo.toml", &w),
                (
                    "w/src/lib.rs",
                    "//! W.\n\n/// Three.\n#[unsafe(no_mangle)]\npub extern \"C\" fn three() -> u32 {\n    a::one() + 2\n}\n",
                ),
                ("g/Cargo.toml", &g),
                (
                    "g/src/lib.rs",
                    "//! G.\n\n/// Four.\npub const FOUR: u32 = 4;\n",
                ),
                ("consumer/Cargo.toml", &consumer),
                (
                    "consumer/src/main.rs",
                    "//! The consumer.\n\nfn main() {\n    assert_eq!(g::FOUR, 4);\n}\n",
                ),
            ],
        );
    }

    /// The builds `check` and `build` make, in every shape the sweep reads:
    /// the lints of every target and the tests, a crate outside the workspace
    /// built and another run, each into a build directory of its own inside
    /// this one, a library built for a target named in release, and a binary
    /// run, as the alias runs this tool. Each is given its build directory, so
    /// none follows a `CARGO_TARGET_DIR` the suite was run with.
    fn the_gate(root: &Path, rustc: &str) -> Vec<Asked> {
        let target = root.join("target");
        let directory = target.to_string_lossy().into_owned();
        let host = rustc
            .lines()
            .find_map(|line| line.strip_prefix("host: "))
            .expect("rustc names its host")
            .to_owned();
        let asked = |directory: &Path, args: &[&str], target: Option<PathBuf>| Asked {
            directory: directory.to_path_buf(),
            args: args.iter().map(|arg| (*arg).to_owned()).collect(),
            target,
        };
        vec![
            asked(
                root,
                &[
                    "clippy",
                    "--workspace",
                    "--all-targets",
                    "--target-dir",
                    &directory,
                    "--",
                    "-D",
                    "warnings",
                ],
                None,
            ),
            asked(
                root,
                &["test", "--workspace", "--quiet", "--target-dir", &directory],
                None,
            ),
            asked(
                &root.join("g"),
                &["build", "--quiet"],
                Some(target.join("generated-crate")),
            ),
            asked(
                &root.join("consumer"),
                &["run", "--quiet"],
                Some(target.join("examples")),
            ),
            asked(
                root,
                &[
                    "build",
                    "--quiet",
                    "--package",
                    "w",
                    "--target",
                    &host,
                    "--release",
                    "--target-dir",
                    &directory,
                ],
                None,
            ),
            asked(
                root,
                &[
                    "run",
                    "-q",
                    "-p",
                    "b",
                    "--target-dir",
                    &directory,
                    "--",
                    "ignored",
                ],
                None,
            ),
        ]
    }

    /// Runs every one of `asked` as the gate does, each of which must pass.
    fn ran(asked: &[Asked]) {
        for one in asked {
            let words: Vec<&str> = one.args.iter().map(String::as_str).collect();
            let output = crate::check::unnoted(&one.directory, &words, one.target.as_deref())
                .output()
                .expect("cargo runs");
            assert!(
                output.status.success(),
                "`cargo {}` failed in the scratch workspace: {}",
                words.join(" "),
                String::from_utf8_lossy(&output.stderr)
            );
        }
    }

    /// Every unit directory under `target`.
    fn units_under(target: &Path) -> BTreeSet<PathBuf> {
        profiles(target)
            .iter()
            .flat_map(|profile| {
                std::fs::read_dir(profile.join("build"))
                    .into_iter()
                    .flatten()
                    .flatten()
                    .flat_map(|package| {
                        std::fs::read_dir(package.path())
                            .into_iter()
                            .flatten()
                            .flatten()
                    })
                    .map(|entry| entry.path())
                    .filter(|path| is_a_unit(path))
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    /// Every incremental crate directory under `target`, with when its last
    /// session began.
    fn incremental_under(target: &Path) -> BTreeMap<PathBuf, Option<SystemTime>> {
        profiles(target)
            .iter()
            .flat_map(|profile| {
                std::fs::read_dir(profile.join("incremental"))
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|entry| entry.path())
                    .map(|path| {
                        let began = last_session(&path);
                        (path, began)
                    })
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    /// Every unit `asked` reports, asked again, is fresh: what the sweep kept
    /// is everything they read, and nothing is built again.
    fn every_unit_is_fresh(asked: &[Asked]) {
        let mut reported = 0_usize;
        for one in asked {
            let Some(again) = replayed(&one.args) else {
                continue;
            };
            let words: Vec<&str> = again.iter().map(String::as_str).collect();
            let output = crate::check::unnoted(&one.directory, &words, one.target.as_deref())
                .output()
                .expect("cargo runs");
            assert!(
                output.status.success(),
                "`cargo {}` failed",
                words.join(" ")
            );
            for line in String::from_utf8_lossy(&output.stdout).lines() {
                let message: serde_json::Value =
                    serde_json::from_str(line).expect("cargo writes JSON");
                if message["reason"] == "compiler-artifact" {
                    reported += 1;
                    assert_eq!(
                        message["fresh"],
                        true,
                        "after the sweep `cargo {}` built a unit again, so the sweep removed \
                         something a build uses: {line}",
                        words.join(" ")
                    );
                }
            }
        }
        assert!(
            reported > 25,
            "{reported} unit(s) were reported, which is not the gate's build"
        );
    }

    /// A copy of the directory `from` at `to`.
    fn copied(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).expect("a writable scratch");
        for entry in std::fs::read_dir(from).expect("a readable unit").flatten() {
            let path = entry.path();
            if path.is_dir() {
                copied(&path, &to.join(entry.file_name()));
            } else {
                std::fs::copy(&path, to.join(entry.file_name())).expect("a writable scratch");
            }
        }
    }

    /// `n` in base 36, the spelling the compiler names a session by.
    fn base36(mut n: u64) -> String {
        let digits = b"0123456789abcdefghijklmnopqrstuvwxyz";
        let mut spelled = Vec::new();
        loop {
            spelled.push(digits[usize::try_from(n % 36).expect("a digit")]);
            n /= 36;
            if n == 0 {
                break;
            }
        }
        spelled.reverse();
        String::from_utf8(spelled).expect("ASCII")
    }

    /// A copy of a live unit of `a` whose fingerprints name another compiler,
    /// written down by a record of this one as `build`'s would be.
    fn of_another_compiler(
        target: &Path,
        live: &BTreeSet<PathBuf>,
        rustc: &str,
        compiler: u64,
    ) -> PathBuf {
        let units = target.join("debug").join("build").join("a");
        let a_live_unit = live
            .iter()
            .find(|unit| unit.starts_with(&units) && unit.join("out").is_dir())
            .expect("a unit of `a`");
        let planted = units.join("0000000000000000");
        copied(a_live_unit, &planted);
        for entry in std::fs::read_dir(planted.join("fingerprint"))
            .expect("copied")
            .flatten()
        {
            let path = entry.path();
            if path.extension().is_some_and(|kind| kind == "json") {
                let mut json: serde_json::Value =
                    serde_json::from_str(&std::fs::read_to_string(&path).expect("copied"))
                        .expect("JSON");
                json["rustc"] = serde_json::json!(1);
                std::fs::write(&path, json.to_string()).expect("a writable scratch");
            }
        }
        let names_it = serde_json::json!({
            "rustc": rustc,
            "compiler": compiler,
            "units": ["debug/build/a/0000000000000000"],
        });
        write(target, &[("nc-built/build.json", &names_it.to_string())]);
        planted
    }

    /// An incremental crate directory of `a` whose one session began an hour
    /// ago, when no unit of `a` was started.
    fn of_no_unit(profile: &Path) -> PathBuf {
        let an_hour_ago = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .expect("after the epoch")
            .saturating_sub(Duration::from_secs(3600));
        let planted = profile.join("incremental").join("a-0000000000000");
        let session = format!(
            "s-{}-0000000-working",
            base36(u64::try_from(an_hour_ago.as_micros()).expect("a time"))
        );
        std::fs::create_dir_all(planted.join(session)).expect("a writable scratch");
        planted
    }

    /// What a gate's builds use stays, and everything else in every profile
    /// goes: the generation before a change, a unit of another compiler that
    /// a record still names, an incremental crate directory of no unit, and
    /// cargo's earlier layout. And the same builds asked again build nothing.
    #[test]
    fn what_the_builds_use_is_kept_and_everything_else_goes() {
        let scratch = Scratch::new("kept");
        let root = &scratch.root;
        let target = root.join("target");
        let rustc = the_compiler(root).expect("rustc answers");
        a_workspace(root, "0.0.1");
        let gate = the_gate(root, &rustc);
        ran(&gate);
        let superseded = units_under(&target);
        let before = incremental_under(&target);
        a_workspace(root, "0.1.0");
        ran(&gate);
        record(&target, "check", &rustc, &gate).expect("the census places every unit");
        let (live, compiler) = kept(&target, &rustc).expect("a record of this compiler");
        let after_the_gate = incremental_under(&target);
        assert!(
            superseded.len() > 25 && superseded.is_disjoint(&live),
            "the version moved and {:?} of {} unit(s) are still used, so there was no earlier \
             generation to remove",
            superseded.intersection(&live).collect::<Vec<_>>(),
            superseded.len()
        );
        // **A doctest's directory is a unit cargo keeps no fingerprint of and
        // reports nothing of**: `cargo test` makes one, empty, for each
        // library it runs the examples of, and nothing reads it after, so the
        // sweep removes it with the units no record names.
        let of_doctests: Vec<PathBuf> = units_under(&target)
            .into_iter()
            .filter(|unit| !live.contains(unit) && !superseded.contains(unit))
            .collect();
        assert!(
            of_doctests
                .iter()
                .all(|unit| !unit.join("fingerprint").exists()),
            "the gate's builds use units the census did not write down: {of_doctests:?}"
        );
        let debug = target.join("debug");
        let of_another_compiler = of_another_compiler(&target, &live, &rustc, compiler);
        let of_no_unit = of_no_unit(&debug);
        write(
            &debug,
            &[
                ("deps/liba-0123456789abcdef.rlib", "an old library"),
                (".fingerprint/a-0123456789abcdef/lib-a", "0123456789abcdef"),
                ("build/a-0123456789abcdef/output", "an old build script's"),
            ],
        );

        let swept = sweep(&target, &rustc).expect("the sweep runs");

        let missing: Vec<&PathBuf> = live.iter().filter(|unit| !unit.is_dir()).collect();
        assert!(
            missing.is_empty(),
            "the sweep removed units the build uses: {missing:?}"
        );
        let left: Vec<&PathBuf> = superseded.iter().filter(|unit| unit.exists()).collect();
        assert!(
            left.is_empty(),
            "the generation before the version moved is still there: {left:?}"
        );
        assert!(
            !of_another_compiler.exists(),
            "a unit of another compiler is kept because a record names it"
        );
        assert!(
            !of_no_unit.exists(),
            "an incremental crate directory of no unit is kept"
        );
        for legacy in ["deps", ".fingerprint", "build/a-0123456789abcdef"] {
            assert!(
                !debug.join(legacy).exists(),
                "cargo's earlier layout is kept: `{legacy}`"
            );
        }
        let stale: Vec<&PathBuf> = before.keys().filter(|path| path.exists()).collect();
        assert!(
            stale.is_empty(),
            "the earlier generation's incremental directories are kept: {stale:?}"
        );
        let lost: Vec<&PathBuf> = after_the_gate
            .keys()
            .filter(|path| !before.contains_key(*path) && !path.exists())
            .collect();
        assert!(
            lost.is_empty(),
            "the sweep removed the incremental directories of units the build uses: {lost:?}"
        );
        assert_eq!(
            (
                swept.other_builds,
                swept.another_compiler,
                swept.incremental,
                swept.legacy
            ),
            (superseded.len() + of_doctests.len(), 1, before.len() + 1, 3),
            "the sweep counted what it removed under the wrong reasons"
        );
        assert!(
            swept.bytes > 0,
            "the sweep removed units and said it freed nothing"
        );
        every_unit_is_fresh(&gate);
    }

    /// Two runs of a gate with a change between them leave one generation:
    /// every unit under the build directory is one the second run uses, and
    /// there are as many units and incremental directories as the first left.
    #[test]
    fn two_gates_with_a_change_between_them_leave_one_generation() {
        let scratch = Scratch::new("generation");
        let root = &scratch.root;
        let target = root.join("target");
        let rustc = the_compiler(root).expect("rustc answers");
        a_workspace(root, "0.1.0");
        let gate = the_gate(root, &rustc);
        ran(&gate);
        record(&target, "check", &rustc, &gate).expect("the census places every unit");
        sweep(&target, &rustc).expect("the sweep runs");
        let first = units_under(&target);
        let first_incremental = incremental_under(&target).len();
        let manifest = std::fs::read_to_string(root.join("Cargo.toml")).expect("written");
        write(
            root,
            &[(
                "Cargo.toml",
                &format!(
                    "{manifest}\n[profile.dev]\ndebug = \"line-tables-only\"\n\n\
                     [profile.dev.package.\"*\"]\ndebug = false\n"
                ),
            )],
        );
        ran(&gate);
        record(&target, "check", &rustc, &gate).expect("the census places every unit");
        sweep(&target, &rustc).expect("the sweep runs");
        let second = units_under(&target);
        let (live, _) = kept(&target, &rustc).expect("a record of this compiler");
        assert!(
            first.difference(&second).count() > 10,
            "the profile changed and the units did not, so there was no second generation"
        );
        assert_eq!(
            second, live,
            "the build directory holds units the second run does not use"
        );
        assert_eq!(
            (second.len(), incremental_under(&target).len()),
            (first.len(), first_incremental),
            "two runs with a change between them left more than one generation"
        );
        every_unit_is_fresh(&gate);
    }

    /// The sweep waits for a cargo holding a profile's lock before it removes
    /// anything there.
    #[test]
    fn the_sweep_waits_for_a_cargo_holding_the_build_directory() {
        let scratch = Scratch::new("lock");
        let target = scratch.root.join("target");
        let profile = target.join("debug");
        write(
            &profile,
            &[
                (".cargo-build-lock", ""),
                (".cargo-lock", ""),
                (".cargo-artifact-lock", ""),
                ("deps/liba-0123456789abcdef.rlib", "an old library"),
            ],
        );
        let nothing = serde_json::json!({"rustc": "a compiler", "compiler": 1, "units": []});
        write(&target, &[("nc-built/check.json", &nothing.to_string())]);
        let held = std::fs::File::open(profile.join(".cargo-build-lock")).expect("written");
        held.lock().expect("a lock nobody holds");
        let sweeping = {
            let target = target.clone();
            std::thread::spawn(move || sweep(&target, "a compiler"))
        };
        std::thread::sleep(Duration::from_millis(500));
        assert!(
            profile.join("deps").exists(),
            "the sweep removed what a cargo holding the build directory's lock may be writing"
        );
        held.unlock().expect("held");
        let swept = sweeping
            .join()
            .expect("the sweep does not panic")
            .expect("the sweep runs");
        assert!(
            !profile.join("deps").exists(),
            "the sweep did not remove `deps` once the lock was free"
        );
        assert_eq!(swept.legacy, 1);
    }

    /// A unit no directory of the build is, reported by cargo — a page of
    /// documentation among them — is refused rather than guessed at; one
    /// inside a unit's directory is placed there.
    #[test]
    fn a_unit_nothing_places_is_refused() {
        let nowhere = PathBuf::from("nowhere");
        let message = |path: &Path| {
            serde_json::json!({
                "reason": "compiler-artifact",
                "package_id": "path+file:///nowhere/a#0.1.0",
                "filenames": [path],
                "executable": null,
                "target": {"name": "a", "kind": ["lib"]},
                "features": [],
            })
        };
        let mut units = BTreeSet::new();
        for unplaced in [nowhere.join("liba.rlib"), nowhere.join("doc/a/index.html")] {
            let refused = placed(&message(&unplaced), &mut units);
            assert!(
                refused.is_err_and(|why| why.contains("nothing is removed")),
                "`{}`, which nothing places, was accepted",
                unplaced.display()
            );
        }
        let unit = nowhere.join("debug/build/a/0123456789abcdef");
        placed(&message(&unit.join("out/liba.rlib")), &mut units)
            .expect("a unit's own output is placed");
        assert_eq!(units, BTreeSet::from([unit]));
    }

    /// A census refuses a build it cannot run again, so a record is never
    /// written over what a failed census found; and what it asks is not noted
    /// as a build of its own, to be asked again by the next.
    #[test]
    fn a_build_that_does_not_run_again_is_refused() {
        let scratch = Scratch::new("refused");
        let refused = census(&[Asked {
            directory: scratch.root.clone(),
            args: ["build", "--package", "nothing"]
                .map(str::to_owned)
                .to_vec(),
            target: Some(scratch.root.join("target")),
        }]);
        assert!(
            refused.is_err(),
            "a cargo that failed was taken for a build that uses nothing"
        );
        assert!(
            !super::ASKED
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .iter()
                .any(|one| one.directory == scratch.root),
            "the census noted the cargo it asked again as one more build"
        );
    }

    /// Each cargo this tool asks for is asked again for what it builds, and
    /// nothing else.
    #[test]
    fn a_build_is_asked_again_for_what_it_builds_and_nothing_else() {
        let again = |args: &[&str]| {
            replayed(&args.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>())
                .map(|words| words.join(" "))
        };
        assert_eq!(
            again(&[
                "clippy",
                "--workspace",
                "--message-format=json-render-diagnostics",
                "--",
                "-D",
                "warnings"
            ]),
            Some("clippy --workspace --message-format=json -- -D warnings".to_owned())
        );
        assert_eq!(
            again(&["test", "--workspace", "--", "--exact", "a"]),
            Some("test --workspace --message-format=json --no-run".to_owned())
        );
        assert_eq!(
            again(&[
                "run",
                "--quiet",
                "--message-format",
                "short",
                "--package",
                "xtask",
                "--",
                "check"
            ]),
            Some("build --quiet --package xtask --message-format=json".to_owned())
        );
        assert_eq!(again(&["fmt", "--all", "--check"]), None);
        assert_eq!(again(&["metadata", "--format-version", "1"]), None);
    }

    /// A cargo noted twice is asked again once: `dev` builds the site at every
    /// change, and the list would otherwise grow with each.
    #[test]
    fn a_cargo_asked_for_twice_is_noted_once() {
        let directory = Path::new("a directory no other test notes");
        let count = || {
            super::ASKED
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .iter()
                .filter(|one| one.directory == directory)
                .count()
        };
        super::note(directory, &["build", "--package", "w"], None);
        super::note(directory, &["build", "--package", "w"], None);
        assert_eq!(count(), 1, "one cargo asked for twice is noted twice");
        super::note(directory, &["build", "--package", "w"], Some(directory));
        assert_eq!(
            count(),
            2,
            "a cargo given another build directory is taken for one noted before"
        );
    }

    /// A session's time is read from its name, and an incremental directory
    /// is a kept unit's only when the latest unit of its crate started before
    /// the session, within the window, is kept.
    #[test]
    fn an_incremental_directory_is_paired_with_the_unit_that_began_its_session() {
        let scratch = Scratch::new("session");
        let crate_directory = scratch.root.join("a-0123456789abc");
        std::fs::create_dir_all(crate_directory.join("s-hp1l4i9how-1ulb5n9-working"))
            .expect("a writable scratch");
        assert_eq!(
            last_session(&crate_directory),
            SystemTime::UNIX_EPOCH.checked_add(Duration::from_micros(1_797_171_360_183_248))
        );
        let at = |seconds: u64| SystemTime::UNIX_EPOCH + Duration::from_secs(seconds);
        let unit = |started: u64, kept: bool| Unit {
            directory: PathBuf::new(),
            named: Some("a".to_owned()),
            started: Some(at(started)),
            compiler: Some(1),
            kept,
        };
        let units = [unit(1_000, true), unit(2_000, false)];
        assert!(incremental_is_kept(&units, "a", at(1_001)));
        assert!(
            !incremental_is_kept(&units, "a", at(2_001)),
            "a session of a unit not kept is kept"
        );
        assert!(
            !incremental_is_kept(&units, "a", at(1_000) + THE_WINDOW + Duration::from_secs(1)),
            "a session begun past the window is taken for the unit before it"
        );
        assert!(
            !incremental_is_kept(&units, "b", at(1_001)),
            "a session is paired across crates"
        );
        assert!(
            !incremental_is_kept(&units, "a", at(999)),
            "a session is paired with a later unit"
        );
    }

    /// The names the sweep reads off cargo's ids and files.
    #[test]
    fn the_names_cargo_writes_are_read() {
        assert_eq!(
            package_of("path+file:///x/crates/noctua-wasm#0.1.1"),
            Some("noctua-wasm")
        );
        assert_eq!(
            package_of("path+file:///x/system/rust#noctua-colors-tokens@0.3.0"),
            Some("noctua-colors-tokens")
        );
        assert_eq!(
            package_of("registry+https://github.com/rust-lang/crates.io-index#serde@1.0.228"),
            Some("serde")
        );
        let scratch = Scratch::new("names");
        for (file, named) in [
            ("a-0123456789abcdef.d", "a"),
            ("build_script_build.d", "build_script_build"),
            ("noctua_wasm.d", "noctua_wasm"),
            ("consumer-rust.d", "consumer_rust"),
        ] {
            let unit = scratch.root.join(file);
            write(&unit, &[(&format!("out/{file}"), "")]);
            assert_eq!(crate_of(&unit).as_deref(), Some(named), "{file}");
        }
        assert_eq!(in_words(3 << 29), "1.5 GiB");
        assert_eq!(in_words(5 << 20), "5 MiB");
    }
}
