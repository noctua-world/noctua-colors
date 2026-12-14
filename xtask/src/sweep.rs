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
//! `OUT_DIR`. **Cargo's two directories are read apart**, as `cargo metadata`
//! names them for each cargo asked: its units are in the build directory,
//! which `build.build-dir` moves, and what it uplifts under the name it was
//! asked for is in the target directory. What cargo reports and nothing places
//! — a page of documentation among them, which no step of this tool builds —
//! is a refusal, never a guess. The units are written down in this
//! workspace's build directory with the build directories they are in, one
//! record per verb and workspace: `check`'s, with this tool's own build, and
//! `build`'s, whose playground `check` does not build again, without it. A
//! `check --colors-only` writes nothing down and sweeps nothing, because it
//! runs a part of the gate.
//!
//! **Everything else in those build directories' profiles goes**, after a
//! full `check` passes: a unit no record names — this workspace's, or another
//! one's that shares the directory and wrote its own — a unit whose
//! fingerprint names another compiler than the records' even where a record
//! names it, the layout cargo wrote before units had directories of their own
//! (`deps`, `.fingerprint`, and a build script's `<package>-<hash>`), and an
//! incremental crate directory whose last session began within [`THE_WINDOW`]
//! after a unit of the same crate name was started, where that unit is not
//! kept — or after none. A profile is one of the build directory's own, or one
//! under a directory of it named after a target; **another tool's build
//! directory nested inside** — an editor's, where `cargo.targetDir` puts it —
//! is neither, and is left alone. The sweep holds cargo's locks on each
//! directory it removes from, in the order cargo takes them, so it never
//! removes what a cargo running beside it is writing, opening each for
//! writing as cargo does. Where cargo takes none — a file system that keeps
//! no locks, and on Linux an NFS mount, where it tries none — the sweep goes
//! on without them as one more cargo there would. **A unit started since
//! this workspace's gate last wrote down what its builds use is left for the
//! next sweep**, whatever built it, because cargo holds none of those locks
//! while it runs what it built: a test run beside the sweep, this checkout's
//! or another's sharing the directory, may be about to run it. An earlier
//! cargo's layout is left whole where it started a unit of it since, as it
//! keeps every unit's files in the same few directories. **That is all
//! a run beside the sweep is kept**: cargo writes nothing for a unit it finds
//! fresh, so a unit started before that line which such a run reuses and no
//! record names — a hand-run `cargo test` of a shape no gate asks, another
//! checkout's gate that has not passed since it built — goes from under it,
//! and the run fails with cargo's `could not execute process` until it is
//! run again. And `cargo xtask build --sweep` is the sweep alone: it draws the
//! gate's line, so it refuses where no gate has written its builds down, and
//! keeps this tool's own build as it is now beside what the records name. **A
//! tree that moved under a run** — a file saved while it ran, which does not
//! build yet — makes a cargo the census asks again refuse; then nothing is
//! written down or removed, and the verb that passed says so and still passes.

use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};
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

/// When this process first asked for a cargo.
static BEGAN: OnceLock<SystemTime> = OnceLock::new();

/// When this run began: when it first asked for a cargo, or now, where it
/// has asked for none.
fn began() -> SystemTime {
    *BEGAN.get_or_init(SystemTime::now)
}

/// Notes a cargo the door has built, so a census can ask it again.
///
/// **Once each**: `dev` builds the site again at every change, and a list
/// that grew with every rebuild would be asked again whole at every rebuild.
pub(crate) fn note(directory: &Path, args: &[&str], target: Option<&Path>) {
    began();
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

/// What `cargo metadata` is asked, for where a cargo builds.
const METADATA: [&str; 4] = ["metadata", "--format-version", "1", "--no-deps"];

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
/// so, and otherwise the same bytes.
///
/// **The bytes, for a copy**: cargo links what it uplifts where it can and
/// copies it where it cannot — measured, a build directory on another file
/// system than the target directory's gave a binary of one link and another
/// inode. **Never a length and a time alone**: a copy on Windows keeps the
/// time of what it copies, and two files written within one tick of the
/// clock a file system stamps them with share one.
fn the_same_file(one: &Path, other: &Path) -> bool {
    let (Ok(first), Ok(second)) = (std::fs::metadata(one), std::fs::metadata(other)) else {
        return false;
    };
    if first.len() != second.len() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        if first.dev() == second.dev() && first.ino() == second.ino() {
            return true;
        }
    }
    the_same_bytes(one, other)
}

/// Whether two files of one length hold the same bytes.
fn the_same_bytes(one: &Path, other: &Path) -> bool {
    use std::io::Read as _;
    let (Ok(mut one), Ok(mut other)) = (std::fs::File::open(one), std::fs::File::open(other))
    else {
        return false;
    };
    let mut first = vec![0_u8; 1 << 16];
    let mut second = vec![0_u8; 1 << 16];
    loop {
        let Ok(read) = one.read(&mut first) else {
            return false;
        };
        if read == 0 {
            return other.read(&mut second).is_ok_and(|more| more == 0);
        }
        if other.read_exact(&mut second[..read]).is_err() || first[..read] != second[..read] {
            return false;
        }
    }
}

/// The profile of the build directory a file uplifted to `path` was built in:
/// the target directory's profile the file sits in, or whose `examples` it
/// sits in, at the same place under the build directory. An example is
/// uplifted into its profile's `examples` and reported there alone —
/// measured, `debug/examples/one` of a unit's `out/one`.
fn built_in(path: &Path, at: &Directories) -> Option<PathBuf> {
    let directory = path.parent()?.strip_prefix(&at.target).ok()?;
    let profile = at.build.join(directory);
    if is_a_profile(&profile) {
        return Some(profile);
    }
    let profile = at.build.join(directory.parent()?);
    (directory.file_name()? == "examples" && is_a_profile(&profile)).then_some(profile)
}

/// The units an uplifted file is of: in the build directory's profile it was
/// built in, every unit of `package` whose output of the same name is the
/// same file.
///
/// **Or of the crate's name**: a binary's unit writes it under its crate's
/// name, every `-` a `_`, and cargo uplifts it under the binary's —
/// measured, `out/consumer_rust` uplifted as `consumer-rust`, and reported by
/// that name alone. **Every unit, not the first**: a copy is matched by its
/// bytes, and two generations that built the same bytes are both kept rather
/// than the wrong one guessed.
fn uplifted(path: &Path, package: &str, at: &Directories) -> Vec<PathBuf> {
    let Some(profile) = built_in(path, at) else {
        return Vec::new();
    };
    let Some(name) = path.file_name().and_then(std::ffi::OsStr::to_str) else {
        return Vec::new();
    };
    let names = [name.to_owned(), name.replace('-', "_")];
    std::fs::read_dir(profile.join("build").join(package))
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|unit| {
            is_a_unit(unit)
                && names
                    .iter()
                    .any(|name| the_same_file(&unit.join("out").join(name), path))
        })
        .collect()
}

/// What a census found: the units the builds use, the build directories they
/// were built in, and the compiler that built them.
#[derive(Debug, Default)]
struct Found {
    /// Every unit directory a build reported.
    units: BTreeSet<PathBuf>,
    /// The build directory of every cargo asked again.
    directories: BTreeSet<PathBuf>,
    /// The `rustc` of their fingerprints, which they all share.
    compiler: Option<u64>,
}

/// Every unit `asked` uses, asked of cargo again.
///
/// # Errors
///
/// Returns that a cargo refused when it was asked again, which a tree that
/// moved since it built makes it do, or that it could not be run, or
/// reported a unit nothing in the build directory is, or that two units name
/// two compilers.
fn census(asked: &[Asked]) -> Result<Found, Unwritten> {
    let mut found = Found::default();
    for one in asked {
        let Some(again) = replayed(&one.args) else {
            continue;
        };
        let at = where_asked(one)?;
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
            return Err(Unwritten::Moved(format!(
                "`cargo {}` passed and refused when it was asked again for what it built:\n{}",
                words.join(" "),
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            let Ok(message) = serde_json::from_str::<serde_json::Value>(line) else {
                continue;
            };
            placed(&message, &at, &mut found.units)?;
        }
        found.directories.insert(at.build);
    }
    found.compiler = one_compiler(&found.units)?;
    Ok(found)
}

/// Files the unit `message`, of a cargo that builds `at`, reports among
/// `units`.
///
/// # Errors
///
/// Returns that cargo reported a unit no directory of the build is.
fn placed(
    message: &serde_json::Value,
    at: &Directories,
    units: &mut BTreeSet<PathBuf>,
) -> Result<(), String> {
    match message["reason"].as_str() {
        Some("build-script-executed") => {
            let out = lexical(Path::new(message["out_dir"].as_str().unwrap_or_default()));
            let Some(unit) = unit_of(&out) else {
                return Err(format!(
                    "cargo ran a build script whose output directory `{}` is no unit's",
                    out.display()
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
                .map(|path| lexical(Path::new(path)))
                .collect();
            let mut placed_one = false;
            for path in &paths {
                let of_it =
                    unit_of(path).map_or_else(|| uplifted(path, &package, at), |unit| vec![unit]);
                placed_one |= !of_it.is_empty();
                units.extend(of_it);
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

/// When cargo last started a unit: the latest `invoked.timestamp` it keeps,
/// written in its `fingerprint` as cargo starts a compiler, and in its `run`
/// as cargo starts a build script it compiled.
///
/// **Both**: a build script's run keeps its own under `run` alone — measured,
/// `build/anyhow/<hash>/run/invoked.timestamp` beside
/// `fingerprint/run-build-script-build-script-build.json`, and no
/// `fingerprint/invoked.timestamp`. Read from the fingerprint alone, a run
/// started since the line would keep no time, the line would not leave it,
/// and a test run beside the sweep would lose the `OUT_DIR` it reads.
fn started(unit: &Path) -> Option<SystemTime> {
    ["fingerprint", "run"]
        .iter()
        .filter_map(|kept_in| {
            std::fs::metadata(unit.join(kept_in).join("invoked.timestamp"))
                .and_then(|metadata| metadata.modified())
                .ok()
        })
        .max()
}

/// What the compiler in `root` answers to `args`.
///
/// # Errors
///
/// Returns that it could not be asked.
fn rustc(root: &Path, args: &[&str]) -> Result<String, String> {
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let asked = args.join(" ");
    let output = std::process::Command::new(rustc)
        .args(args)
        .current_dir(root)
        .output()
        .map_err(|error| format!("`rustc {asked}` did not run: {error}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        Err(format!(
            "`rustc {asked}` refused: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

/// What `rustc -vV` says in `root`, which is the compiler a record is of.
///
/// # Errors
///
/// Returns that it could not be asked.
fn the_compiler(root: &Path) -> Result<String, String> {
    rustc(root, &["-vV"])
}

/// Every target the compiler in `root` knows, by the name cargo gives a
/// target's directory of profiles under a build directory.
///
/// # Errors
///
/// Returns that it could not be asked.
fn the_targets(root: &Path) -> Result<BTreeSet<String>, String> {
    Ok(rustc(root, &["--print", "target-list"])?
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect())
}

/// Why a census wrote nothing down.
#[derive(Debug)]
enum Unwritten {
    /// A cargo the census started on the tree as it is now refused, where
    /// the run's own cargos passed on the tree as it was: the tree moved
    /// under the run — a source or a manifest saved while it ran, which does
    /// not build yet — so what the run's builds used can no longer be asked.
    /// Nothing is written down and nothing removed, and the next run that
    /// passes writes it down.
    Moved(String),
    /// Anything else that kept the census from saying what the builds use, or
    /// the record from being written: the census's own failure.
    Refused(String),
}

impl From<String> for Unwritten {
    fn from(why: String) -> Self {
        Self::Refused(why)
    }
}

impl From<Unwritten> for String {
    fn from(unwritten: Unwritten) -> Self {
        match unwritten {
            Unwritten::Moved(why) | Unwritten::Refused(why) => why,
        }
    }
}

/// Where a cargo builds, as `cargo metadata` names it for that cargo.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Directories {
    /// `build_directory`: its units, their incremental sessions, and the lock
    /// cargo takes on a build. `build.build-dir` moves it apart from the
    /// target directory; where nothing does, it is the target directory.
    build: PathBuf,
    /// `target_directory`, which `CARGO_TARGET_DIR` and `build.target-dir`
    /// move: what cargo uplifts under the name it was asked for.
    target: PathBuf,
}

/// `path` with every `.` and `..` in it resolved by its words: cargo names a
/// directory as it was configured, `a/../build` and all, and one directory
/// spelled two ways would be two.
fn lexical(path: &Path) -> PathBuf {
    let mut resolved = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !resolved.pop() && !resolved.has_root() {
                    resolved.push(Component::ParentDir);
                }
            }
            other => resolved.push(other),
        }
    }
    resolved
}

/// The `--config` options among `args`, ahead of what is handed on after
/// `--`: they move a build directory as the environment does, so `cargo
/// metadata` is asked with them.
fn configs(args: &[String]) -> Vec<String> {
    let mut found = Vec::new();
    let mut words = args.iter().take_while(|arg| *arg != "--");
    while let Some(arg) = words.next() {
        if arg == "--config" {
            found.push(arg.clone());
            found.extend(words.next().cloned());
        } else if arg.starts_with("--config=") {
            found.push(arg.clone());
        }
    }
    found
}

/// Where `cargo metadata`, run as `command`, says its workspace builds.
///
/// # Errors
///
/// Returns that `cargo metadata` refused, which a manifest saved since the
/// run's cargos read it makes it do, or why it could not be read, or that it
/// named no target directory.
fn directories(command: &mut std::process::Command) -> Result<Directories, Unwritten> {
    let output = command
        .output()
        .map_err(|error| format!("`cargo metadata` did not run: {error}"))?;
    if !output.status.success() {
        return Err(Unwritten::Moved(format!(
            "`cargo metadata` refused: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let json: serde_json::Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("`cargo metadata` did not answer in JSON: {error}"))?;
    let named = |key: &str| json[key].as_str().map(|path| lexical(Path::new(path)));
    let target = named("target_directory")
        .ok_or_else(|| "`cargo metadata` named no target directory".to_owned())?;
    // A cargo older than `build.build-dir` names none, and builds in its
    // target directory.
    let build = named("build_directory").unwrap_or_else(|| target.clone());
    Ok(Directories { build, target })
}

/// Where this workspace builds.
///
/// # Errors
///
/// Returns why `cargo metadata` refused or could not be read.
fn of_the_workspace(root: &Path) -> Result<Directories, Unwritten> {
    directories(&mut crate::check::cargo_command(root, &METADATA, None))
}

/// Where the cargo `one` builds: `cargo metadata` asked in its directory,
/// with its build directory and its `--config` options, and not noted.
///
/// # Errors
///
/// Returns why `cargo metadata` refused or could not be read.
fn where_asked(one: &Asked) -> Result<Directories, Unwritten> {
    let configs = configs(&one.args);
    let words: Vec<&str> = METADATA
        .into_iter()
        .chain(configs.iter().map(String::as_str))
        .collect();
    directories(&mut crate::check::unnoted(
        &one.directory,
        &words,
        one.target.as_deref(),
    ))
}

/// The directory cargo uplifts this workspace's builds into:
/// `target_directory` from `cargo metadata`, which `CARGO_TARGET_DIR` and
/// `build.target-dir` move.
///
/// # Errors
///
/// Returns why `cargo metadata` could not be read, or that it named none.
pub(crate) fn target_directory(root: &Path) -> Result<PathBuf, String> {
    Ok(of_the_workspace(root)?.target)
}

/// What a workspace's records are filed under: its path, hashed (64-bit
/// FNV-1a), so two workspaces sharing a build directory write two records.
fn filed_as(workspace: &Path) -> String {
    let hash = workspace
        .as_os_str()
        .as_encoded_bytes()
        .iter()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
        });
    format!("{hash:016x}")
}

/// The record `name` of `workspace`, in the build directory `home`.
fn record_of(home: &Path, workspace: &Path, name: &str) -> PathBuf {
    home.join(RECORDS)
        .join(format!("{name}.{}.json", filed_as(workspace)))
}

/// Writes `record` as the record `name` of `workspace`, in the build
/// directory `home`.
///
/// # Errors
///
/// Returns why it could not be written.
fn write_record(
    home: &Path,
    workspace: &Path,
    name: &str,
    record: &serde_json::Value,
) -> Result<(), String> {
    let directory = home.join(RECORDS);
    std::fs::create_dir_all(&directory)
        .map_err(|error| format!("`{}` could not be made: {error}", directory.display()))?;
    let path = record_of(home, workspace, name);
    let partial = path.with_extension("json.partial");
    std::fs::write(&partial, record.to_string())
        .map_err(|error| format!("`{}` could not be written: {error}", partial.display()))?;
    std::fs::rename(&partial, &path)
        .map_err(|error| format!("`{}` could not be put in place: {error}", path.display()))
}

/// Writes what `asked` uses as the record `name` of `workspace`, in its build
/// directory `home`, beside what the compiler `rustc` says of itself and the
/// build directories the units are in.
///
/// # Errors
///
/// Returns why the census refused or the record could not be written.
fn record(
    home: &Path,
    workspace: &Path,
    name: &str,
    rustc: &str,
    asked: &[Asked],
) -> Result<usize, Unwritten> {
    let found = census(asked)?;
    let written_as = |path: &PathBuf| {
        path.strip_prefix(home)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/")
    };
    let units: Vec<String> = found.units.iter().map(written_as).collect();
    let directories: Vec<String> = found.directories.iter().map(written_as).collect();
    write_record(
        home,
        workspace,
        name,
        &serde_json::json!({
            "workspace": workspace.to_string_lossy(),
            "rustc": rustc,
            "compiler": found.compiler,
            "directories": directories,
            "units": units,
        }),
    )?;
    Ok(units.len())
}

/// What the records in a build directory keep.
#[derive(Debug, Default)]
struct Kept {
    /// Every unit a record of this compiler names: this workspace's, and
    /// another's or another tool's that shares the directory and wrote its
    /// own.
    units: BTreeSet<PathBuf>,
    /// The compiler their fingerprints name.
    compiler: u64,
    /// The build directories this workspace's records of this compiler were
    /// built in, which are the only ones it sweeps.
    directories: BTreeSet<PathBuf>,
    /// The records of a workspace they name and that is no longer there.
    stale: Vec<PathBuf>,
}

/// What the records in the build directory `home` keep, for `workspace` and
/// the compiler `rustc`.
///
/// **Another workspace's records keep its units too**, so two that share a
/// build directory never remove each other's; but only this workspace's
/// records name the directories it sweeps. A record of a workspace that is no
/// longer there keeps nothing, and is said to be stale; one that names no
/// workspace is never said to be, and keeps its units. One gone by the time it
/// is read keeps nothing either.
///
/// # Errors
///
/// Returns that this workspace has no record of this compiler, or that two
/// records disagree about it, or one could not be read.
fn kept(home: &Path, workspace: &Path, rustc: &str) -> Result<Kept, String> {
    let directory = home.join(RECORDS);
    let ours = filed_as(workspace);
    let mut kept = Kept::default();
    let mut compilers = BTreeSet::new();
    let mut of_ours = false;
    for entry in std::fs::read_dir(&directory)
        .into_iter()
        .flatten()
        .flatten()
    {
        let path = entry.path();
        if path.extension().is_none_or(|kind| kind != "json") {
            continue;
        }
        let mine = path
            .file_stem()
            .and_then(std::ffi::OsStr::to_str)
            .and_then(|stem| stem.rsplit_once('.'))
            .is_some_and(|(_, filed)| filed == ours);
        #[cfg(test)]
        tests::before_reading(&path);
        // **A record gone since it was listed keeps nothing**, as a stale one
        // keeps nothing: another sweep sharing the build directory found it
        // stale and removed it in between.
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                return Err(format!("`{}` could not be read: {error}", path.display()));
            }
        };
        let json: serde_json::Value = serde_json::from_str(&text)
            .map_err(|error| format!("`{}` is not a record: {error}", path.display()))?;
        // **Only a workspace the record names, and that is not there, makes it
        // stale.** A record that names none — another tool's sharing the build
        // directory, which writes no such key — cannot be shown to be of
        // something gone, and keeps what it names.
        let gone = json["workspace"]
            .as_str()
            .is_some_and(|workspace| !Path::new(workspace).is_dir());
        if !mine && gone {
            kept.stale.push(path);
            continue;
        }
        if json["rustc"].as_str() != Some(rustc) {
            continue;
        }
        let named = |key: &str| -> Vec<PathBuf> {
            json[key]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(serde_json::Value::as_str)
                .map(|written| lexical(&home.join(written)))
                .collect()
        };
        let units = named("units");
        // **A record that keeps no unit and names no compiler has nothing to
        // agree on**, and is passed over: such a tool writes one for a verb
        // that starts no cargo.
        let compiler = json["compiler"].as_u64();
        if compiler.is_some() || !units.is_empty() {
            compilers.insert(compiler);
        }
        kept.units.extend(units);
        if mine {
            of_ours = true;
            kept.directories.extend(named("directories"));
        }
    }
    if !of_ours {
        return Err(format!(
            "no build of this compiler is written down for `{}` under `{}`, so what the build \
             directory's units are for cannot be said and nothing is removed: `cargo xtask \
             check` writes down what its builds use and sweeps after it",
            workspace.display(),
            directory.display()
        ));
    }
    match compilers.into_iter().collect::<Vec<_>>().as_slice() {
        [Some(compiler)] => {
            kept.compiler = *compiler;
            Ok(kept)
        }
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
    /// Units no record keeps, started since the line [`since`] draws, and
    /// directories of cargo's earlier layout, of which an earlier cargo
    /// started a unit since then, which a cargo beside the sweep may yet run:
    /// left for the next sweep.
    pub(crate) left: usize,
    /// The bytes their files held that no other link holds.
    pub(crate) bytes: u64,
}

/// Every profile directory of the build directory `build`: one of its own,
/// and one under a directory of its named after a target the compiler knows,
/// where cargo puts a target's.
///
/// **No deeper, and no other directory**: another tool's build directory
/// nested inside this one — an editor's, which `cargo.targetDir` puts at
/// `target/rust-analyzer` — holds profiles too, and they are its own.
fn profiles(build: &Path, targets: &BTreeSet<String>) -> Vec<PathBuf> {
    let directories = |directory: &Path| -> Vec<std::fs::DirEntry> {
        std::fs::read_dir(directory)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
            .collect()
    };
    let mut found = Vec::new();
    for entry in directories(build) {
        let path = entry.path();
        if is_a_profile(&path) {
            found.push(path);
        } else if entry
            .file_name()
            .to_str()
            .is_some_and(|name| targets.contains(name))
        {
            found.extend(
                directories(&path)
                    .iter()
                    .map(std::fs::DirEntry::path)
                    .filter(|profile| is_a_profile(profile)),
            );
        }
    }
    found.sort();
    found
}

/// Whether cargo reads `profile` as on an NFS mount, where it tries none of
/// its locks (cargo's `util/flock.rs`, which asks before every lock), because
/// `flock` there may wait for ever even asked not to wait (cargo's issue
/// 2615): on Linux with glibc, a directory whose file system `statfs` gives
/// as `NFS_SUPER_MAGIC`, which is a mount of type `nfs` or `nfs4` ([`NFS`]).
#[cfg(all(target_os = "linux", not(target_env = "musl")))]
fn on_nfs(profile: &Path) -> bool {
    file_system_of(profile).is_some_and(|kind| NFS.contains(&kind.as_str()))
}

/// Whether cargo reads `profile` as on an NFS mount: never, on any system or
/// C library but Linux with glibc, as cargo built for one checks none.
#[cfg(not(all(target_os = "linux", not(target_env = "musl"))))]
fn on_nfs(_profile: &Path) -> bool {
    false
}

/// The types of mount whose file system `statfs` gives as `NFS_SUPER_MAGIC`:
/// Linux's NFS client reports it for every version it mounts.
#[cfg(all(target_os = "linux", not(target_env = "musl")))]
const NFS: [&str; 2] = ["nfs", "nfs4"];

/// The type of the file system `directory` is on: the type
/// `/proc/self/mountinfo` gives the mount of the device `stat` reports for
/// it. One device is one file system, whose type `statfs` reads, so this is
/// the type cargo's `statfs` finds — **read without `statfs`**, which no code
/// here may call, as this workspace forbids `unsafe`. Where the table cannot
/// be read or names no mount of that device — a subvolume of btrfs reports a
/// device of its own, and is no NFS mount — none: the directory is not taken
/// for NFS, its locks are tried as anywhere else, and one refused refuses the
/// sweep, removing nothing.
#[cfg(all(target_os = "linux", not(target_env = "musl")))]
fn file_system_of(directory: &Path) -> Option<String> {
    use std::os::unix::fs::MetadataExt as _;
    let device = std::fs::metadata(directory).ok()?.dev();
    let mounts = std::fs::read_to_string("/proc/self/mountinfo");
    #[cfg(test)]
    let mounts = tests::as_the_mount_table_reads(mounts, device);
    mounted_as(&mounts.ok()?, device).map(str::to_owned)
}

/// The type `mounts`, a table in the form of `/proc/self/mountinfo`, gives the
/// file system of `device`: of the first mount whose third field is the
/// device's `major:minor` ([`major_and_minor`]), the field after the `-` that
/// ends its optional fields.
#[cfg(all(target_os = "linux", not(target_env = "musl")))]
fn mounted_as(mounts: &str, device: u64) -> Option<&str> {
    let (major, minor) = major_and_minor(device);
    mounts.lines().find_map(|mount| {
        let mut fields = mount.split_ascii_whitespace();
        let (its_major, its_minor) = fields.nth(2)?.split_once(':')?;
        if its_major.parse::<u64>().ok()? != major || its_minor.parse::<u64>().ok()? != minor {
            return None;
        }
        // Past the root, the mount point and the options, the optional
        // fields, ended by `-`, and then the type.
        fields.skip(3).skip_while(|field| *field != "-").nth(1)
    })
}

/// The major and the minor of `device`, a number as glibc's `makedev` makes
/// one of them, as glibc's `major` and `minor` read them.
#[cfg(all(target_os = "linux", not(target_env = "musl")))]
fn major_and_minor(device: u64) -> (u64, u64) {
    (
        ((device >> 32) & 0xffff_f000) | ((device >> 8) & 0x0fff),
        ((device >> 12) & 0xffff_ff00) | (device & 0x00ff),
    )
}

/// Whether `error`, from trying one of cargo's locks, says the file system
/// keeps no locks at all, as cargo counts it (`error_unsupported` in cargo's
/// `util/flock.rs`), which then builds there without the lock: `ENOSYS`,
/// `ENOTSUP` or `EOPNOTSUPP` on Unix, which the standard library calls
/// [`std::io::ErrorKind::Unsupported`], and `ERROR_INVALID_FUNCTION` on
/// Windows, which it does not.
fn keeps_no_locks(error: &std::io::Error) -> bool {
    /// Windows' `ERROR_INVALID_FUNCTION`.
    const ERROR_INVALID_FUNCTION: i32 = 1;
    error.kind() == std::io::ErrorKind::Unsupported
        || cfg!(windows) && error.raw_os_error() == Some(ERROR_INVALID_FUNCTION)
}

/// Cargo's locks on `profile`, held: taken in cargo's order, each waited for
/// where a cargo holds it, and said.
///
/// **Opened for writing, as cargo opens a lock it takes exclusively**: a
/// file system may refuse an exclusive lock on a file open only for reading
/// — Linux's NFS client answers `EBADF`, as it takes the lock as a byte-range
/// lock of the whole file — where it grants cargo's.
///
/// **Where cargo takes none, none**, and that said once: on an NFS mount as
/// cargo reads one ([`on_nfs`]), where it tries none, and where the file
/// system keeps no locks ([`keeps_no_locks`]), where it builds without them.
/// Measured, cargo 1.100 under `flock` answering `ENOSYS` or `EOPNOTSUPP`
/// builds and exits 0, and with `statfs` answering `NFS_SUPER_MAGIC` it takes
/// none of the three and builds, every `flock` there answering `ENOLCK`. A
/// cargo beside the sweep there holds nothing it could wait for, and a sweep
/// that refused would fail every gate that passed there and leave the build
/// directory to grow without end.
///
/// # Errors
///
/// Returns that a lock could not be opened, or could not be taken for any
/// other reason — off an NFS mount, `ENOLCK` and `EBADF` among them, which
/// cargo refuses as well.
fn hold(profile: &Path) -> Result<Vec<std::fs::File>, String> {
    if on_nfs(profile) {
        ui::detail(&format!(
            "`{}` is on an NFS mount, where cargo tries none of its locks, and the sweep tries \
             none either",
            profile.display()
        ));
        return Ok(Vec::new());
    }
    let mut held = Vec::new();
    let mut unkept = None;
    for name in CARGO_LOCKS {
        let path = profile.join(name);
        let file = match std::fs::File::options().read(true).write(true).open(&path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                return Err(format!("`{}` could not be opened: {error}", path.display()));
            }
        };
        let tried = file.try_lock();
        #[cfg(test)]
        let tried = tests::as_the_file_system_answers(&file, tried);
        match tried {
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
            Err(std::fs::TryLockError::Error(error)) if keeps_no_locks(&error) => {
                unkept.get_or_insert(error);
                continue;
            }
            Err(std::fs::TryLockError::Error(error)) => {
                return Err(format!("`{}` could not be locked: {error}", path.display()));
            }
        }
        held.push(file);
    }
    if let Some(error) = unkept {
        ui::detail(&format!(
            "the file system of `{}` keeps no locks, answering `{error}`: cargo builds there \
             without them, and the sweep goes on without them too",
            profile.display()
        ));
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
    /// When cargo last started it: its compiler, or a build script's run.
    started: Option<SystemTime>,
    /// The compiler its fingerprints name, where they name one.
    compiler: Option<u64>,
    /// Whether the sweep keeps it: a record keeps it under this compiler, or
    /// it was started since the line [`since`] draws.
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
    #[cfg(test)]
    tests::before_removing(path);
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

/// The layout an earlier cargo wrote in `profile`, before a unit had a
/// directory of its own: `deps`, `.fingerprint`, and each build script's
/// `<package>-<hash>` under `build`, a package's directory that holds no
/// unit.
fn legacy_of(profile: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = LEGACY
        .iter()
        .map(|name| profile.join(name))
        .filter(|path| path.is_dir())
        .collect();
    found.extend(
        std::fs::read_dir(profile.join("build"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|package| {
                package
                    .file_name()
                    .and_then(std::ffi::OsStr::to_str)
                    .and_then(|named| named.rsplit_once('-'))
                    .is_some_and(|(_, hash)| is_a_hash(hash))
                    && !std::fs::read_dir(package)
                        .into_iter()
                        .flatten()
                        .flatten()
                        .any(|child| is_a_unit(&child.path()))
            }),
    );
    found
}

/// When an earlier cargo last started a unit of the layout `legacy` it
/// wrote: the latest `invoked.timestamp` in one of its directories or in a
/// directory of one of them, which such a cargo writes as it starts each
/// unit — measured, cargo 1.89 writes a compiler's at
/// `.fingerprint/<package>-<hash>/invoked.timestamp` and a build script's
/// run's at `build/<package>-<hash>/invoked.timestamp`.
///
/// **The layout is left whole while one unit of it was started since the
/// line**: an earlier cargo holds none of the locks while it runs what it
/// built either, and keeps every unit's files in the same few directories —
/// every test binary it may be about to run in `deps`, beside every other.
fn legacy_started(legacy: &[PathBuf]) -> Option<SystemTime> {
    legacy
        .iter()
        .flat_map(|directory| {
            std::iter::once(directory.clone()).chain(
                std::fs::read_dir(directory)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|entry| entry.path()),
            )
        })
        .filter_map(|directory| {
            std::fs::metadata(directory.join("invoked.timestamp"))
                .and_then(|metadata| metadata.modified())
                .ok()
        })
        .max()
}

/// Sweeps one profile's directory, holding cargo's locks on it, of every
/// unit `kept` does not name under `compiler` and that was started before
/// `since`, and of cargo's earlier layout where an earlier cargo started no
/// unit of it since then.
///
/// # Errors
///
/// Returns what could not be locked or removed.
fn sweep_one(
    profile: &Path,
    kept: &BTreeSet<PathBuf>,
    compiler: u64,
    since: SystemTime,
    swept: &mut Swept,
) -> Result<(), String> {
    let _held = hold(profile)?;
    let legacy = legacy_of(profile);
    if legacy_started(&legacy).is_some_and(|began| began > since) {
        swept.left += legacy.len();
    } else {
        for path in &legacy {
            remove(path, &mut swept.bytes)?;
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
            continue;
        }
        for directory in children.into_iter().filter(|child| is_a_unit(child)) {
            let its = compiler_of(&directory);
            let began = started(&directory);
            let named = kept.contains(&directory) && its == Some(compiler);
            let lately = began.is_some_and(|began| began > since);
            if lately && !named {
                swept.left += 1;
            }
            units.push(Unit {
                named: crate_of(&directory),
                started: began,
                compiler: its,
                kept: named || lately,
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

/// Sweeps every profile of the build directories `workspace`'s records in
/// `home` were built in of what the records of the compiler `rustc` there do
/// not keep and was started before `since`, where `targets` are the targets
/// the compiler knows; and removes the records of a workspace that is no
/// longer there.
///
/// # Errors
///
/// Returns why nothing could be kept, or what could not be locked or removed.
fn sweep(
    home: &Path,
    workspace: &Path,
    rustc: &str,
    targets: &BTreeSet<String>,
    since: SystemTime,
) -> Result<Swept, String> {
    swept_but(&kept(home, workspace, rustc)?, targets, since)
}

/// The sweep alone: what the records in `home` keep for `workspace` and the
/// compiler `rustc`, and what `tool` uses now, asked of cargo again; every
/// other unit of the build directories the records name goes, where
/// `targets` are the targets the compiler knows, but what was started since
/// the line [`since`] draws for a run that `began` then.
///
/// **Only where the gate has written its builds down**, which is the line it
/// draws: with no such record the line would be when this sweep began, and
/// every unit a test run beside it built a moment before would go from under
/// it.
///
/// **The running tool's build as it is now**, which `cargo xtask` made before
/// this tool started and which no record names where its units moved away
/// from what the last `check` wrote down — a version, a dependency, a
/// profile. Where they moved to units started before that record — a
/// checkout gone back to a version whose units cargo still has — the line
/// does not leave them either: kept by the records alone, the units this
/// tool and the crates it uses were built in would go, and the next
/// `cargo xtask` would build them all again.
///
/// # Errors
///
/// Returns that no gate of `workspace` has written its builds down, why
/// nothing could be kept, that the tool's build could not be asked again or
/// names another compiler than the records, or what could not be locked or
/// removed.
fn alone(
    home: &Path,
    workspace: &Path,
    rustc: &str,
    targets: &BTreeSet<String>,
    tool: &Asked,
    began: SystemTime,
) -> Result<Swept, String> {
    if last_written(home, workspace).is_none() {
        return Err(format!(
            "no gate of `{}` has written down what its builds use under `{}`, so the sweep alone \
             has no line to leave a run beside it what that run built, and nothing is removed: \
             `cargo xtask check` writes it down and sweeps after it",
            workspace.display(),
            home.join(RECORDS).display()
        ));
    }
    let since = since(home, workspace, began);
    let mut kept = kept(home, workspace, rustc)?;
    let its = census(std::slice::from_ref(tool))?;
    if its
        .compiler
        .is_some_and(|compiler| compiler != kept.compiler)
    {
        return Err(format!(
            "this tool's own build names another compiler than the records under `{}`, so \
             nothing is removed: `cargo xtask check` writes them again",
            home.join(RECORDS).display()
        ));
    }
    kept.units.extend(its.units);
    swept_but(&kept, targets, since)
}

/// Sweeps every profile of the build directories `kept` names of every unit
/// it does not keep under its compiler and that was started before `since`,
/// where `targets` are the targets the compiler knows; and removes the
/// records it found stale.
///
/// **A stale record already gone is what removing it was for**: two sweeps
/// sharing the build directory may both have found it stale, and the second
/// to remove it finds it removed.
///
/// # Errors
///
/// Returns what could not be locked or removed.
fn swept_but(kept: &Kept, targets: &BTreeSet<String>, since: SystemTime) -> Result<Swept, String> {
    for stale in &kept.stale {
        match std::fs::remove_file(stale) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(format!(
                    "`{}` could not be removed: {error}",
                    stale.display()
                ));
            }
        }
    }
    let mut swept = Swept::default();
    let every: BTreeSet<PathBuf> = kept
        .directories
        .iter()
        .flat_map(|build| profiles(build, targets))
        .collect();
    for profile in every {
        sweep_one(&profile, &kept.units, kept.compiler, since, &mut swept)?;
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

/// Every cargo this process asked for.
fn noted() -> Vec<Asked> {
    ASKED.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

/// Every cargo this process asked for, and this tool's own build.
fn so_far(root: &Path) -> Vec<Asked> {
    let mut asked = noted();
    asked.push(this_tool(root));
    asked
}

/// When `workspace`'s gate last wrote down what its builds use in the build
/// directory `home`: the time of its `check` record, where there is one.
fn last_written(home: &Path, workspace: &Path) -> Option<SystemTime> {
    std::fs::metadata(record_of(home, workspace, "check"))
        .and_then(|metadata| metadata.modified())
        .ok()
}

/// The line a sweep draws: a unit started since it is left for the next
/// sweep, whatever built it and whether or not a record names it. When
/// `workspace`'s gate last wrote down what its builds use in the build
/// directory `home` — its `check` record — or when this run `began`, where
/// that is earlier or there is no such record.
///
/// **Cargo holds none of the build directory's locks while it runs what it
/// built**: measured, `cargo test` takes them to compile and lets them go
/// before its first test binary starts. So a test run beside the sweep — this
/// checkout's, or another's gate sharing the build directory — may be about
/// to run a unit no record names, and the sweep would remove it from under
/// it. A unit built since the gate last wrote its record is one such a cargo
/// may have built; the next sweep removes it if no record names it by then.
///
/// **Only such a unit is left.** Cargo writes nothing for a unit it finds
/// fresh — measured, a second `cargo test` changed no file of the build
/// directory — so a unit started before the line that a run beside the sweep
/// reuses, and no record names, cannot be told from one no cargo asks for
/// any more, and goes from under that run: it fails with cargo's `could not
/// execute process`, and runs again once it has built the unit again.
fn since(home: &Path, workspace: &Path, began: SystemTime) -> SystemTime {
    last_written(home, workspace).map_or(began, |written| written.min(began))
}

/// What `asked` uses written down as `workspace`'s `check` record in its
/// build directory `home`, and the build directories swept of everything no
/// record keeps, where `rustc` is the compiler, `targets` the targets it
/// knows, and `began` when this run began.
///
/// **The line is drawn before the record is written**, from the record this
/// one replaces.
///
/// # Errors
///
/// Returns that the tree moved under the run, or why the census or the sweep
/// refused.
fn written_down_and_swept(
    home: &Path,
    workspace: &Path,
    rustc: &str,
    asked: &[Asked],
    targets: &BTreeSet<String>,
    began: SystemTime,
) -> Result<Swept, Unwritten> {
    let since = since(home, workspace, began);
    record(home, workspace, "check", rustc, asked)?;
    Ok(sweep(home, workspace, rustc, targets, since)?)
}

/// After a full `check` passes: what its builds use written down, and the
/// build directories swept of everything no record names.
///
/// **A tree that moved under the run fails nothing**: the gate passed on the
/// tree it built, and a file saved since, which does not build yet, is no
/// verdict on it. Said, and nothing is written down or removed.
///
/// # Errors
///
/// Returns why the census or the sweep refused.
pub(crate) fn after_a_passing_check(root: &Path) -> Result<(), String> {
    let began = began();
    let swept = of_the_workspace(root).and_then(|at| {
        written_down_and_swept(
            &at.build,
            root,
            &the_compiler(root)?,
            &so_far(root),
            &the_targets(root)?,
            began,
        )
    });
    match swept {
        Ok(swept) => {
            say(&swept);
            Ok(())
        }
        Err(Unwritten::Moved(why)) => {
            moved(&why);
            Ok(())
        }
        Err(Unwritten::Refused(why)) => Err(why),
    }
}

/// After a `build` that built the site: what its builds use written down as
/// `build`'s, so the sweep after a `check` keeps the playground it does not
/// build. Nothing is removed.
///
/// **What the build asked for, and not this tool's own build**, which the
/// gate's record and the sweep alone ask again. `dev` builds the site again
/// at every change, from the tool it started with: asked again there, this
/// tool's build would compile every edit to its sources inside a rebuild of
/// the site, and fail the rebuild on one that does not compile yet. **A tree
/// that moved under the build fails nothing either**, as after a `check`:
/// the site was built from the tree as it was.
///
/// # Errors
///
/// Returns why the census refused or the record could not be written.
pub(crate) fn after_a_build(root: &Path) -> Result<(), String> {
    let written = of_the_workspace(root)
        .and_then(|at| record(&at.build, root, "build", &the_compiler(root)?, &noted()));
    match written {
        Ok(_) => Ok(()),
        Err(Unwritten::Moved(why)) => {
            moved(&why);
            Ok(())
        }
        Err(Unwritten::Refused(why)) => Err(why),
    }
}

/// Says the tree moved under the run, so nothing was written down or removed.
fn moved(why: &str) {
    ui::warn(&format!(
        "what this run's builds use was not written down, and nothing was removed: a cargo \
         asked again for what the run built refused, so the tree moved since — a file saved \
         while the run ran, which does not build yet — and the next run that passes writes it \
         down: {why}"
    ));
}

/// `cargo xtask build --sweep`: the sweep `check` makes after a pass, alone,
/// keeping what the last records of this compiler name and what this tool's
/// own build uses now; refused where no `check` has written its builds down.
///
/// # Errors
///
/// Returns that no gate has written its builds down, why nothing could be
/// kept, or what could not be locked or removed.
pub(crate) fn run(root: &Path) -> Result<(), String> {
    let began = began();
    let home = of_the_workspace(root)?.build;
    say(&alone(
        &home,
        root,
        &the_compiler(root)?,
        &the_targets(root)?,
        &this_tool(root),
        began,
    )?);
    Ok(())
}

/// Says what a sweep removed.
fn say(swept: &Swept) {
    ui::ok(&format!(
        "the build directory holds what this tool's builds use: {} unit(s) of other builds, \
         {} of another compiler, {} incremental crate directory(ies) and {} of cargo's \
         earlier layout removed, {} freed; {} unit(s) and directory(ies) of cargo's earlier \
         layout built since the gate last wrote its builds down, which a cargo beside this one \
         may yet run, left for the next sweep",
        swept.other_builds,
        swept.another_compiler,
        swept.incremental,
        swept.legacy,
        in_words(swept.bytes),
        swept.left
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
        Asked, Directories, THE_WINDOW, Unit, alone, census, crate_of, in_words,
        incremental_is_kept, is_a_unit, kept, last_session, package_of, placed, profiles, record,
        record_of, replayed, since, sweep, swept_but, the_compiler, the_same_file, the_targets,
        write_record, written_down_and_swept,
    };
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::{Path, PathBuf};
    use std::time::{Duration, SystemTime};

    /// Where every scratch of these tests is, under the system's temporary
    /// directory, followed by the user's id where the system has one.
    const SCRATCHES: &str = "noctua-colors-sweep";

    /// The directory every scratch of this run is in, made once.
    fn scratches() -> &'static Path {
        static ALL: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
        ALL.get_or_init(|| {
            scratches_in(&std::env::temp_dir()).unwrap_or_else(|why| panic!("{why}"))
        })
    }

    /// The directory of this user's own that every scratch is in, under
    /// `temp`, made where it is not there.
    ///
    /// **This user's, and nobody else's.** The temporary directory is one
    /// for every user where it is `/tmp`, as on Linux: under one name for
    /// all, the first user to run the suite would own it and every other
    /// user's run would fail, and one who made that name first — a link to a
    /// directory of the user's — would decide what a run removes. So the name
    /// carries the user's id, the directory is made for its owner alone, and
    /// one already there is refused unless it is a directory, not a link,
    /// that only its owner may enter, and its owner is this user.
    ///
    /// # Errors
    ///
    /// Returns why the directory could not be made, or that the one there is
    /// not such a one.
    #[cfg(unix)]
    fn scratches_in(temp: &Path) -> Result<PathBuf, String> {
        use std::os::unix::fs::DirBuilderExt as _;
        let user = this_user(temp)?;
        let all = temp.join(format!("{SCRATCHES}-{user}"));
        match std::fs::DirBuilder::new().mode(0o700).create(&all) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(format!("`{}` could not be made: {error}", all.display())),
        }
        its_own(&all, user)?;
        Ok(all)
    }

    /// The directory every scratch is in, under `temp`: Windows gives each
    /// user a temporary directory of its own, which no other user enters.
    ///
    /// # Errors
    ///
    /// Returns why the directory could not be made.
    #[cfg(not(unix))]
    fn scratches_in(temp: &Path) -> Result<PathBuf, String> {
        let all = temp.join(SCRATCHES);
        std::fs::create_dir_all(&all)
            .map_err(|error| format!("`{}` could not be made: {error}", all.display()))?;
        Ok(all)
    }

    /// The user this run is: the owner of a file it makes in `temp`, under a
    /// name no other run makes, and removes.
    ///
    /// # Errors
    ///
    /// Returns why the file could not be made, read or removed.
    #[cfg(unix)]
    fn this_user(temp: &Path) -> Result<u32, String> {
        use std::os::unix::fs::MetadataExt as _;
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let probe = temp.join(format!(".{SCRATCHES}-{}-{now}", std::process::id()));
        let made = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&probe)
            .map_err(|error| format!("`{}` could not be made: {error}", probe.display()));
        let user = made.and_then(|file| {
            file.metadata()
                .map(|metadata| metadata.uid())
                .map_err(|error| format!("`{}` could not be read: {error}", probe.display()))
        });
        match std::fs::remove_file(&probe) {
            Ok(()) => user,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => user,
            Err(error) => Err(format!(
                "`{}` could not be removed: {error}",
                probe.display()
            )),
        }
    }

    /// That `all` is a directory of `user`'s that only its owner may enter —
    /// mode 700, as [`scratches_in`] makes it — and not a link to one.
    ///
    /// # Errors
    ///
    /// Returns that it is not, or could not be read.
    #[cfg(unix)]
    fn its_own(all: &Path, user: u32) -> Result<(), String> {
        use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
        let metadata = std::fs::symlink_metadata(all)
            .map_err(|error| format!("`{}` could not be read: {error}", all.display()))?;
        if metadata.is_dir()
            && metadata.uid() == user
            && metadata.permissions().mode() & 0o777 == 0o700
        {
            Ok(())
        } else {
            Err(format!(
                "`{}` is not a directory of this user's own that only its owner may enter, so \
                 no test writes in it: remove it",
                all.display()
            ))
        }
    }

    /// A directory of a test's own in the user's directory of scratches,
    /// removed when the test ends, passed or failed, and by the test's next
    /// run where this one was stopped first.
    struct Scratch {
        /// The directory the test writes in.
        root: PathBuf,
        /// The lock on it, held until it is removed, so the same test run
        /// beside this one — another checkout's suite — waits rather than
        /// removing it from under this one.
        _held: std::fs::File,
    }

    impl Scratch {
        /// The scratch of `what`, at the same path in every run. **One a run
        /// left behind is removed by the next**: a run stopped by a signal
        /// drops nothing, and a fixture's builds are hundreds of megabytes,
        /// which a name of each run's own would keep for good.
        fn new(what: &str) -> Self {
            let all = scratches();
            let held = std::fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(all.join(format!("{what}.lock")))
                .expect("a writable scratch");
            held.lock().expect("a lock on a test's scratch");
            let root = all.join(what);
            match std::fs::remove_dir_all(&root) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => panic!("`{}` could not be removed: {error}", root.display()),
            }
            std::fs::create_dir_all(&root).expect("a writable scratch");
            Self { root, _held: held }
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
    /// library with a build script and an example, which no crate here has
    /// yet and `cargo test` would build; `b`, a library, a binary and an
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
                (
                    "a/examples/one.rs",
                    "//! One, shown.\n\nfn main() {\n    assert_eq!(a::one(), 1);\n}\n",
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

    /// A cargo asked in `directory` with `args`, given `target` as its target
    /// directory and `build` as its build directory — `--config`, which
    /// outranks the environment — so it follows neither a `CARGO_TARGET_DIR`
    /// nor a `build.build-dir` the suite was run with.
    fn asked(directory: &Path, args: &[&str], target: &Path, build: &Path) -> Asked {
        let mut args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
        let at = args
            .iter()
            .position(|arg| arg == "--")
            .unwrap_or(args.len());
        args.splice(
            at..at,
            [
                "--config".to_owned(),
                format!("build.build-dir='{}'", build.display()),
            ],
        );
        Asked {
            directory: directory.to_path_buf(),
            args,
            target: Some(target.to_path_buf()),
        }
    }

    /// The host the compiler that says `rustc` to `rustc -vV` names, which
    /// every toolchain can build for: a target named puts its profiles under
    /// a directory of its name.
    fn the_host(rustc: &str) -> String {
        rustc
            .lines()
            .find_map(|line| line.strip_prefix("host: "))
            .expect("rustc names its host")
            .to_owned()
    }

    /// The builds `check` and `build` make, in every shape the sweep reads:
    /// the lints of every target and the tests, a crate outside the workspace
    /// built and another run, each into a target directory of its own inside
    /// this one, a library built for a target named in release, and a binary
    /// run, as the alias runs this tool. Each builds in its target directory,
    /// or all in `apart` where one is given, as `build.build-dir` has them.
    fn the_gate(root: &Path, rustc: &str, apart: Option<&Path>) -> Vec<Asked> {
        let target = root.join("target");
        let host = the_host(rustc);
        let asked = |directory: &Path, args: &[&str], target: PathBuf| {
            asked(directory, args, &target, apart.unwrap_or(&target))
        };
        vec![
            asked(
                root,
                &[
                    "clippy",
                    "--workspace",
                    "--all-targets",
                    "--",
                    "-D",
                    "warnings",
                ],
                target.clone(),
            ),
            asked(root, &["test", "--workspace", "--quiet"], target.clone()),
            asked(
                &root.join("g"),
                &["build", "--quiet"],
                target.join("generated-crate"),
            ),
            asked(
                &root.join("consumer"),
                &["run", "--quiet"],
                target.join("examples"),
            ),
            asked(
                root,
                &[
                    "build",
                    "--quiet",
                    "--message-format=json-render-diagnostics",
                    "--package",
                    "w",
                    "--target",
                    &host,
                    "--release",
                ],
                target.clone(),
            ),
            asked(root, &["run", "-q", "-p", "b", "--", "ignored"], target),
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

    /// Every target the compiler knows, asked once.
    fn known_targets() -> &'static BTreeSet<String> {
        static KNOWN: std::sync::OnceLock<BTreeSet<String>> = std::sync::OnceLock::new();
        KNOWN.get_or_init(|| the_targets(&std::env::temp_dir()).expect("rustc answers"))
    }

    /// Every profile of the build directory `build`, and of the build
    /// directories the gate gives the crates outside the workspace inside it.
    fn profiles_of(build: &Path) -> Vec<PathBuf> {
        [
            build.to_path_buf(),
            build.join("generated-crate"),
            build.join("examples"),
        ]
        .iter()
        .flat_map(|build| profiles(build, known_targets()))
        .collect()
    }

    /// Every unit directory of the build directory `build`, and of the build
    /// directories the gate gives the crates outside the workspace inside it.
    fn units_under(build: &Path) -> BTreeSet<PathBuf> {
        profiles_of(build)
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

    /// Every incremental crate directory of the build directory `build`, and
    /// of those inside it, with when its last session began.
    fn incremental_under(build: &Path) -> BTreeMap<PathBuf, Option<SystemTime>> {
        profiles_of(build)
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
    /// started an hour ago, as an earlier toolchain's was, and written down by
    /// a record of this one as `build`'s would be.
    fn of_another_compiler(
        target: &Path,
        workspace: &Path,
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
        started_at(&planted, SystemTime::now() - Duration::from_secs(3600));
        let names_it = serde_json::json!({
            "workspace": workspace,
            "rustc": rustc,
            "compiler": compiler,
            "directories": [""],
            "units": ["debug/build/a/0000000000000000"],
        });
        write_record(target, workspace, "build", &names_it).expect("a writable scratch");
        planted
    }

    /// The incremental crate directory `named` of `profile`, whose one session
    /// began at `began`, as the compiler names it.
    fn a_session_of(profile: &Path, named: &str, began: SystemTime) -> PathBuf {
        let micros = began
            .duration_since(SystemTime::UNIX_EPOCH)
            .expect("after the epoch")
            .as_micros();
        let planted = profile.join("incremental").join(named);
        let session = format!(
            "s-{}-0000000-working",
            base36(u64::try_from(micros).expect("a time"))
        );
        std::fs::create_dir_all(planted.join(session)).expect("a writable scratch");
        planted
    }

    /// An incremental crate directory of `a` whose one session began an hour
    /// ago, when no unit of `a` was started.
    fn of_no_unit(profile: &Path) -> PathBuf {
        a_session_of(
            profile,
            "a-0000000000000",
            SystemTime::now() - Duration::from_secs(3600),
        )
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
        let gate = the_gate(root, &rustc, None);
        ran(&gate);
        let superseded = units_under(&target);
        let before = incremental_under(&target);
        a_workspace(root, "0.1.0");
        // The run that sweeps begins after the generation before it was
        // built, and no gate wrote its builds down before it: its line.
        let began = SystemTime::now();
        ran(&gate);
        record(&target, root, "check", &rustc, &gate).expect("the census places every unit");
        let (live, compiler) = kept(&target, root, &rustc)
            .map(|kept| (kept.units, kept.compiler))
            .expect("a record of this compiler");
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
        let of_another_compiler = of_another_compiler(&target, root, &live, &rustc, compiler);
        let of_no_unit = of_no_unit(&debug);
        write(
            &debug,
            &[
                ("deps/liba-0123456789abcdef.rlib", "an old library"),
                (".fingerprint/a-0123456789abcdef/lib-a", "0123456789abcdef"),
                ("build/a-0123456789abcdef/output", "an old build script's"),
            ],
        );

        let targets = the_targets(root).expect("rustc answers");
        let swept = sweep(&target, root, &rustc, &targets, began).expect("the sweep runs");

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
    /// The line the second draws is the first's record, which the generation
    /// before the change was built before.
    #[test]
    fn two_gates_with_a_change_between_them_leave_one_generation() {
        let scratch = Scratch::new("generation");
        let root = &scratch.root;
        let target = root.join("target");
        let rustc = the_compiler(root).expect("rustc answers");
        let targets = the_targets(root).expect("rustc answers");
        a_workspace(root, "0.1.0");
        let gate = the_gate(root, &rustc, None);
        let began = SystemTime::now();
        ran(&gate);
        written_down_and_swept(&target, root, &rustc, &gate, &targets, began)
            .expect("the census places every unit, and the sweep runs");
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
        let began = SystemTime::now();
        ran(&gate);
        let swept = written_down_and_swept(&target, root, &rustc, &gate, &targets, began)
            .expect("the census places every unit, and the sweep runs");
        let second = units_under(&target);
        let live = kept(&target, root, &rustc)
            .expect("a record of this compiler")
            .units;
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
        assert_eq!(
            swept.left, 0,
            "the second run left units no cargo beside it built"
        );
        every_unit_is_fresh(&gate);
    }

    /// The example `name` that `asked`, asked again, reports it wrote:
    /// **where cargo put it**, which a target `build.target` names moves
    /// under that target's name, and named by the target's convention,
    /// `.exe` on Windows.
    fn the_example(asked: &Asked, name: &str) -> PathBuf {
        let again = replayed(&asked.args).expect("a cargo that builds");
        let words: Vec<&str> = again.iter().map(String::as_str).collect();
        let output = crate::check::unnoted(&asked.directory, &words, asked.target.as_deref())
            .output()
            .expect("cargo runs");
        assert!(
            output.status.success(),
            "`cargo {}` failed",
            words.join(" ")
        );
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
            .filter(|message| {
                message["reason"] == "compiler-artifact"
                    && message["target"]["name"] == name
                    && message["target"]["kind"]
                        .as_array()
                        .is_some_and(|kinds| kinds.iter().any(|kind| kind == "example"))
            })
            .find_map(|message| message["executable"].as_str().map(PathBuf::from))
            .unwrap_or_else(|| panic!("`cargo {}` reported no example `{name}`", words.join(" ")))
    }

    /// With a build directory apart from the target directory —
    /// `build.build-dir` — the units are read, written down and swept where
    /// cargo builds them, and what it uplifts into the target directory, an
    /// example's binary too, is placed by the unit it is of.
    #[test]
    fn a_build_directory_apart_from_the_target_directory_is_kept_and_swept() {
        let scratch = Scratch::new("apart");
        let root = &scratch.root;
        let target = root.join("target");
        let build = root.join("elsewhere");
        let rustc = the_compiler(root).expect("rustc answers");
        a_workspace(root, "0.0.1");
        let gate = the_gate(root, &rustc, Some(&build));
        ran(&gate);
        let superseded = units_under(&build);
        a_workspace(root, "0.1.0");
        let began = SystemTime::now();
        ran(&gate);
        let tests = gate
            .iter()
            .find(|one| one.args.first().is_some_and(|verb| verb == "test"))
            .expect("the gate runs the tests");
        let example = the_example(tests, "one");
        assert!(
            units_under(&target).is_empty()
                && std::fs::canonicalize(&example).is_ok_and(|example| {
                    std::fs::canonicalize(&target).is_ok_and(|target| example.starts_with(target))
                }),
            "the builds did not keep their units apart from what they uplift: the example is at \
             `{}`",
            example.display()
        );
        record(&build, root, "check", &rustc, &gate).expect("the census places every unit");
        let live = kept(&build, root, &rustc)
            .expect("a record of this compiler")
            .units;
        assert!(
            superseded.len() > 25 && superseded.is_disjoint(&live),
            "the version moved and {} unit(s) are still used, so there was no earlier generation \
             to remove",
            superseded.intersection(&live).count()
        );
        let targets = the_targets(root).expect("rustc answers");
        let swept = sweep(&build, root, &rustc, &targets, began).expect("the sweep runs");
        let missing: Vec<&PathBuf> = live.iter().filter(|unit| !unit.is_dir()).collect();
        assert!(
            missing.is_empty(),
            "the sweep removed units the build uses: {missing:?}"
        );
        let left: Vec<&PathBuf> = superseded.iter().filter(|unit| unit.exists()).collect();
        assert!(
            left.is_empty(),
            "the generation before the version moved is still in the build directory: {left:?}"
        );
        assert!(swept.other_builds >= superseded.len());
        every_unit_is_fresh(&gate);
    }

    /// Another tool's build directory nested inside this one — an editor's,
    /// which `cargo.targetDir` puts at `target/rust-analyzer` — is not this
    /// tool's, and the sweep leaves every unit of it.
    #[test]
    fn another_tools_build_directory_inside_this_one_is_left_alone() {
        let scratch = Scratch::new("nested");
        let root = &scratch.root;
        let target = root.join("target");
        let rustc = the_compiler(root).expect("rustc answers");
        a_workspace(root, "0.1.0");
        let gate = [asked(
            root,
            &["build", "--quiet", "-p", "b"],
            &target,
            &target,
        )];
        ran(&gate);
        let editor = target.join("rust-analyzer");
        ran(&[asked(
            root,
            &["check", "--quiet", "-p", "b"],
            &editor,
            &editor,
        )]);
        let its = units_under(&editor);
        assert!(!its.is_empty(), "the editor's check built nothing");
        record(&target, root, "check", &rustc, &gate).expect("the census places every unit");
        let targets = the_targets(root).expect("rustc answers");
        sweep(&target, root, &rustc, &targets, SystemTime::now()).expect("the sweep runs");
        let lost: Vec<&PathBuf> = its.iter().filter(|unit| !unit.is_dir()).collect();
        assert!(
            lost.is_empty(),
            "the sweep removed units of another tool's build directory inside this one: {lost:?}"
        );
    }

    /// Two workspaces sharing one build directory keep each other's units: a
    /// record is filed by workspace as well as by verb, so neither writes over
    /// the other's, and each sweep keeps what both name. Until one is no
    /// longer there: the record the gate wrote names it, so the other's next
    /// sweep removes that record and the units it alone kept. A record that
    /// named no workspace would keep them for as long as the compiler stays,
    /// and every checkout made and removed beside the directory would grow it.
    #[test]
    fn two_workspaces_sharing_a_build_directory_keep_each_others_units_until_one_goes() {
        let scratch = Scratch::new("shared");
        let shared = scratch.root.join("shared");
        let rustc = the_compiler(&scratch.root).expect("rustc answers");
        let targets = the_targets(&scratch.root).expect("rustc answers");
        let builds = |root: &Path| {
            [asked(
                root,
                &["build", "--quiet", "-p", "b"],
                &shared,
                &shared,
            )]
        };
        let workspaces = [
            (scratch.root.join("one"), "0.1.0"),
            (scratch.root.join("other"), "0.2.0"),
        ];
        for (root, version) in &workspaces {
            a_workspace(root, version);
            ran(&builds(root));
            record(&shared, root, "check", &rustc, &builds(root))
                .expect("the census places every unit");
        }
        let named = kept(&shared, &workspaces[0].0, &rustc)
            .expect("a record of this compiler")
            .units;
        for (root, _) in &workspaces {
            let its = kept(&shared, root, &rustc)
                .expect("a record of this compiler")
                .units;
            assert_eq!(
                its, named,
                "a workspace's sweep keeps less than both records name"
            );
        }
        assert!(
            named.len() >= 6,
            "{} unit(s) are named, which is not two workspaces' builds",
            named.len()
        );
        for (root, _) in &workspaces {
            sweep(&shared, root, &rustc, &targets, SystemTime::now()).expect("the sweep runs");
        }
        let lost: Vec<&PathBuf> = named.iter().filter(|unit| !unit.is_dir()).collect();
        assert!(
            lost.is_empty(),
            "a workspace's sweep removed units another sharing its build directory uses: {lost:?}"
        );
        let [(one, _), (other, _)] = &workspaces;
        let ours = census(&builds(one))
            .expect("the census places every unit")
            .units;
        let theirs: BTreeSet<PathBuf> = census(&builds(other))
            .expect("the census places every unit")
            .units
            .difference(&ours)
            .cloned()
            .collect();
        assert!(
            !theirs.is_empty(),
            "the two workspaces' builds are the same units, so none is the other's alone"
        );
        std::fs::remove_dir_all(other).expect("a writable scratch");
        sweep(&shared, one, &rustc, &targets, SystemTime::now()).expect("the sweep runs");
        let outlived: Vec<&PathBuf> = theirs.iter().filter(|unit| unit.exists()).collect();
        assert!(
            outlived.is_empty(),
            "units only a workspace no longer there named outlived the sweep: {outlived:?}"
        );
        assert!(
            !record_of(&shared, other, "check").exists(),
            "the record of a workspace no longer there outlived the sweep"
        );
        let lost: Vec<&PathBuf> = ours.iter().filter(|unit| !unit.is_dir()).collect();
        assert!(
            lost.is_empty(),
            "the sweep removed units of the workspace still there: {lost:?}"
        );
    }

    /// A test run beside the sweep — another checkout's gate sharing the
    /// build directory — runs every test it built, and reads what a build
    /// script it ran wrote in its `OUT_DIR`. Cargo holds none of the build
    /// directory's locks while it runs what it built, so the sweep is not
    /// kept waiting; the units that run built and ran since the sweeping
    /// workspace's gate last wrote its builds down — the build script's run
    /// too, which keeps its time apart from a compiler's — are left for the
    /// next sweep. Here that gate begins and ends while the other checkout's
    /// first test is held, after every test of it was built: the line is the
    /// record, and not when the gate began.
    #[test]
    fn a_test_run_beside_the_sweep_runs_every_test_it_built() {
        let scratch = Scratch::new("beside");
        let shared = scratch.root.join("shared");
        let rustc = the_compiler(&scratch.root).expect("rustc answers");
        let targets = the_targets(&scratch.root).expect("rustc answers");
        let builds = |root: &Path| {
            [asked(
                root,
                &["build", "--quiet", "-p", "b"],
                &shared,
                &shared,
            )]
        };
        let one = scratch.root.join("one");
        let other = scratch.root.join("other");
        for (root, version) in [(&one, "0.1.0"), (&other, "0.2.0")] {
            a_workspace(root, version);
            ran(&builds(root));
            record(&shared, root, "check", &rustc, &builds(root))
                .expect("the census places every unit");
        }
        let running = scratch.root.join("running");
        let go = scratch.root.join("go");
        let held = format!(
            r#"//! Run before `it`, and held until it is let go; then it reads what
//! `b`'s build script wrote in its `OUT_DIR`, as a test reads a file built
//! for it.

#[test]
fn held() {{
    std::fs::write({running:?}, "").expect("a writable scratch");
    for _ in 0..12_000 {{
        if std::path::Path::new({go:?}).exists() {{
            let written =
                std::fs::read_to_string(std::path::Path::new(env!("OUT_DIR")).join("written"));
            assert_eq!(
                written.ok().as_deref(),
                Some("by the build script"),
                "what the build script wrote went from under the run"
            );
            return;
        }}
        std::thread::sleep(std::time::Duration::from_millis(10));
    }}
    panic!("never let go");
}}
"#
        );
        write(
            &other,
            &[
                (
                    "b/build.rs",
                    "fn main() {\n    let out = std::env::var_os(\"OUT_DIR\").expect(\"cargo \
                     names one\");\n    std::fs::write(std::path::Path::new(&out).join(\"written\"), \
                     \"by the build script\")\n        .expect(\"a writable OUT_DIR\");\n    \
                     println!(\"cargo::rerun-if-changed=build.rs\");\n}\n",
                ),
                ("b/tests/a_first.rs", &held),
            ],
        );
        let test = asked(&other, &["test", "--quiet", "-p", "b"], &shared, &shared);
        let words: Vec<&str> = test.args.iter().map(String::as_str).collect();
        let mut beside = crate::check::unnoted(&other, &words, test.target.as_deref())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("cargo runs");
        let deadline = std::time::Instant::now() + Duration::from_secs(600);
        while !running.exists() {
            let ended = beside.try_wait().expect("cargo is waited for").is_some();
            if ended || std::time::Instant::now() > deadline {
                let _ = beside.kill();
                let output = beside.wait_with_output().expect("cargo is waited for");
                panic!(
                    "the test run beside the sweep never reached its held test: {}",
                    String::from_utf8_lossy(&output.stderr)
                );
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let began = SystemTime::now();
        let swept = written_down_and_swept(&shared, &one, &rustc, &builds(&one), &targets, began);
        let let_go = std::fs::write(&go, "");
        let output = beside.wait_with_output().expect("cargo is waited for");
        let_go.expect("a writable scratch");
        let swept = swept.expect("the census places every unit, and the sweep runs");
        assert!(
            output.status.success(),
            "the sweep removed what a test run beside it had yet to run: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            swept.left > 0,
            "the sweep left nothing, so the run beside it built nothing to leave"
        );
    }

    /// The line a sweep draws is when the gate last wrote its builds down —
    /// its `check` record, which a `build` writing its own does not move —
    /// or when the run began, where that is earlier or there is no record: a
    /// gate of the same workspace beside this one writes the record after
    /// this run began.
    #[test]
    fn the_line_is_the_gates_last_record_or_when_the_run_began() {
        let scratch = Scratch::new("line");
        let root = &scratch.root;
        let target = root.join("target");
        let ago = |minutes: u64| SystemTime::now() - Duration::from_secs(minutes * 60);
        let began = ago(10);
        assert_eq!(
            since(&target, root, began),
            began,
            "with no record the line is not when the run began"
        );
        // The time the file system keeps, which may be coarser than the
        // clock's: a second, on some.
        let written = |name: &str, at: SystemTime| -> SystemTime {
            write_record(
                &target,
                root,
                name,
                &a_record_of(root, "this compiler", &[]),
            )
            .expect("a writable scratch");
            let record = record_of(&target, root, name);
            std::fs::File::options()
                .write(true)
                .open(&record)
                .and_then(|file| file.set_modified(at))
                .and_then(|()| std::fs::metadata(&record)?.modified())
                .expect("a writable scratch")
        };
        let checked = written("check", ago(60));
        written("build", ago(30));
        assert_eq!(
            since(&target, root, began),
            checked,
            "the line is not when the gate last wrote its builds down"
        );
        written("check", ago(1));
        assert_eq!(
            since(&target, root, began),
            began,
            "a record written after the run began moved the line past it"
        );
    }

    /// The gate's record names this tool's own build, which `cargo xtask`
    /// made before the gate's first cargo, so the line does not leave it:
    /// written down without it, every gate that passed would remove the
    /// running tool's units, and every `cargo xtask` after it would build the
    /// tool again. The tool is built here as the alias builds it; the gate is
    /// then run in a process of its own, as `cargo xtask` runs it, whose run
    /// begins with its first cargo.
    #[test]
    fn the_gates_record_keeps_this_tools_own_build() {
        const GATE: &str = "NOCTUA_COLORS_SWEEP_THIS_TOOL_IN";
        if let Some(root) = std::env::var_os(GATE) {
            let root = PathBuf::from(root);
            let built =
                crate::check::cargo_command(&root, &["build", "--quiet", "--package", "b"], None)
                    .status()
                    .is_ok_and(|status| status.success());
            assert!(built, "`cargo build` failed");
            super::after_a_passing_check(&root).unwrap_or_else(|why| panic!("{why}"));
            return;
        }
        let scratch = Scratch::new("this-tool");
        let root = &scratch.root;
        let target = root.join("target");
        with_this_tool(root);
        let alias = super::this_tool(root);
        let words: Vec<&str> = alias.args.iter().map(String::as_str).collect();
        let tool = asked(root, &words, &target, &target);
        ran(std::slice::from_ref(&tool));
        let its = census(std::slice::from_ref(&tool))
            .expect("the census places every unit")
            .units;
        assert!(!its.is_empty(), "this tool's own build has no unit");
        let this = format!(
            "{}::the_gates_record_keeps_this_tools_own_build",
            module_path!()
                .split_once("::")
                .map_or(module_path!(), |(_, path)| path)
        );
        let run = std::process::Command::new(std::env::current_exe().expect("this test's binary"))
            .args([this.as_str(), "--exact", "--nocapture", "--test-threads=1"])
            .env(GATE, root)
            .env("CARGO_TARGET_DIR", &target)
            .env("CARGO_BUILD_BUILD_DIR", &target)
            .output()
            .expect("this test's binary runs");
        assert!(
            run.status.success(),
            "the gate failed: {}{}",
            String::from_utf8_lossy(&run.stdout),
            String::from_utf8_lossy(&run.stderr)
        );
        let recorded = kept(&target, root, &the_compiler(root).expect("rustc answers"))
            .expect("the gate's record")
            .units;
        let unnamed: Vec<&PathBuf> = its
            .iter()
            .filter(|unit| !recorded.contains(*unit))
            .collect();
        assert!(
            unnamed.is_empty(),
            "the gate's record does not name this tool's own build: {unnamed:?}"
        );
        let lost: Vec<&PathBuf> = its.iter().filter(|unit| !unit.is_dir()).collect();
        assert!(
            lost.is_empty(),
            "the gate's sweep removed this tool's own build, which every `cargo xtask` after it \
             builds again: {lost:?}"
        );
    }

    /// The gate's sweep where no `check` record is there yet — a checkout's
    /// first gate, or the first after `cargo clean` — draws its line at when
    /// its run began, and leaves a unit started since: another checkout's
    /// test run sharing the build directory built it while this gate ran, and
    /// may be about to run it. Here that unit is a copy of one of `a`'s under
    /// a name no record gives it, started after the gate's first cargo. The
    /// gate is run in a process of its own, as `cargo xtask` runs it, whose
    /// run begins with that cargo.
    #[test]
    fn the_first_gate_leaves_what_was_started_since_its_run_began() {
        const FIRST: &str = "NOCTUA_COLORS_SWEEP_FIRST_GATE_IN";
        const PLANTED: &str = "debug/build/a/0000000000000000";
        if let Some(root) = std::env::var_os(FIRST) {
            let root = PathBuf::from(root);
            let built =
                crate::check::cargo_command(&root, &["build", "--quiet", "--workspace"], None)
                    .status()
                    .is_ok_and(|status| status.success());
            assert!(built, "`cargo build` failed");
            let planted = root.join("target").join(PLANTED);
            let units = planted.parent().expect("a unit has a package");
            let a_live_unit = std::fs::read_dir(units)
                .expect("the units of `a`")
                .flatten()
                .map(|entry| entry.path())
                .find(|unit| is_a_unit(unit))
                .expect("a unit of `a`");
            copied(&a_live_unit, &planted);
            started_at(&planted, SystemTime::now());
            assert!(
                super::started(&planted).is_some_and(|started| started > super::began()),
                "the file system keeps no time fine enough to tell a unit started since the run \
                 began"
            );
            super::after_a_passing_check(&root).unwrap_or_else(|why| panic!("{why}"));
            return;
        }
        let scratch = Scratch::new("first-gate");
        let root = &scratch.root;
        let target = root.join("target");
        with_this_tool(root);
        let this = format!(
            "{}::the_first_gate_leaves_what_was_started_since_its_run_began",
            module_path!()
                .split_once("::")
                .map_or(module_path!(), |(_, path)| path)
        );
        let run = std::process::Command::new(std::env::current_exe().expect("this test's binary"))
            .args([this.as_str(), "--exact", "--nocapture", "--test-threads=1"])
            .env(FIRST, root)
            .env("CARGO_TARGET_DIR", &target)
            .env("CARGO_BUILD_BUILD_DIR", &target)
            .output()
            .expect("this test's binary runs");
        assert!(
            run.status.success(),
            "the gate failed: {}{}",
            String::from_utf8_lossy(&run.stdout),
            String::from_utf8_lossy(&run.stderr)
        );
        assert!(
            record_of(&target, root, "check").is_file(),
            "the gate wrote no record, so it swept nothing"
        );
        assert!(
            target.join(PLANTED).is_dir(),
            "the gate's first sweep removed a unit started since its run began, which a cargo \
             beside it may be about to run"
        );
    }

    /// Cargo's earlier layout is left whole while an earlier cargo started a
    /// unit of it since the line, and goes with a sweep whose line is after
    /// every one: a `cargo +1.89` sharing the build directory holds none of
    /// the locks while it runs what it built either, and every test binary
    /// it may be about to run is in `deps`. Planted as cargo 1.89 writes it:
    /// a compiler's start in its fingerprint's directory under
    /// `.fingerprint`, a build script's run's in its `<package>-<hash>` under
    /// `build`.
    #[test]
    fn an_earlier_cargos_layout_started_since_the_line_is_left_whole() {
        const COMPILED: &str = ".fingerprint/b-0123456789abcdef";
        const RUN: &str = "build/b-fedcba9876543210";
        let stamped = |profile: &Path, directory: &str, at: SystemTime| {
            let stamp = profile.join(directory).join("invoked.timestamp");
            std::fs::create_dir_all(stamp.parent().expect("a directory"))
                .expect("a writable scratch");
            std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(false)
                .open(&stamp)
                .and_then(|stamp| stamp.set_modified(at))
                .expect("a writable scratch");
        };
        let line = SystemTime::now() - Duration::from_secs(60);
        let before = line - Duration::from_secs(3600);
        let lately = SystemTime::now();
        for (compiled, run, left) in [
            (lately, before, true),
            (before, lately, true),
            (before, before, false),
        ] {
            let scratch = Scratch::new("legacy-line");
            let root = &scratch.root;
            let target = root.join("target");
            let profile = a_profile_to_sweep(root, &target, "a compiler");
            write(
                &profile,
                &[
                    ("deps/it-0123456789abcdef", "a test binary yet to run"),
                    (&format!("{COMPILED}/test-integration-test-it"), "0123"),
                    (&format!("{RUN}/output"), "a build script's run"),
                ],
            );
            stamped(&profile, COMPILED, compiled);
            stamped(&profile, RUN, run);
            let layout = [
                profile.join("deps"),
                profile.join(".fingerprint"),
                profile.join(RUN),
            ];
            let swept =
                sweep(&target, root, "a compiler", &BTreeSet::new(), line).expect("the sweep runs");
            if left {
                assert!(
                    layout.iter().all(|directory| directory.is_dir()),
                    "the sweep removed cargo's earlier layout, of which an earlier cargo started \
                     a unit since the line and may be about to run a test binary"
                );
                assert_eq!(
                    (swept.legacy, swept.left),
                    (0, layout.len()),
                    "the sweep did not count the earlier layout as left"
                );
            } else {
                assert!(
                    layout.iter().all(|directory| !directory.exists()),
                    "cargo's earlier layout outlived a sweep whose line is after every unit of it"
                );
                assert_eq!(
                    (swept.legacy, swept.left),
                    (layout.len(), 0),
                    "the sweep did not count the earlier layout as removed"
                );
            }
        }
    }

    /// The sweep alone leaves a unit started since its line and removes one
    /// started before it, though no record names either: a test run beside
    /// it may be about to run the one, and the other is a build no cargo has
    /// asked for since. The line is when the gate last wrote its builds down,
    /// or when the sweep began where that is earlier: a gate of the same
    /// workspace beside the sweep writes its record after the sweep began,
    /// and a unit a third cargo started between the two may be about to run.
    #[test]
    fn the_sweep_alone_leaves_what_was_started_since_the_line() {
        let scratch = Scratch::new("alone-line");
        let root = &scratch.root;
        let target = root.join("target");
        let profile = target.join("debug");
        write(&profile, &[(".cargo-build-lock", "")]);
        let ago = |minutes: u64| SystemTime::now() - Duration::from_secs(minutes * 60);
        // A tool asked as `metadata`, which builds nothing: the census asks
        // no cargo again.
        let nothing = Asked {
            directory: root.clone(),
            args: vec!["metadata".to_owned()],
            target: None,
        };
        for (case, written, began) in [
            ("the gate's record, written before the sweep began", 60, 0),
            (
                "when the sweep began, before a gate beside it wrote",
                10,
                45,
            ),
        ] {
            let before = a_unit(&profile, "a", "0123456789abcdef", 1);
            started_at(&before, ago(120));
            let since_then = a_unit(&profile, "a", "fedcba9876543210", 1);
            started_at(&since_then, ago(30));
            write_record(
                &target,
                root,
                "check",
                &a_record_of(root, "this compiler", &[]),
            )
            .expect("a writable scratch");
            std::fs::File::options()
                .write(true)
                .open(record_of(&target, root, "check"))
                .and_then(|record| record.set_modified(ago(written)))
                .expect("a writable scratch");
            let swept = alone(
                &target,
                root,
                "this compiler",
                &BTreeSet::new(),
                &nothing,
                ago(began),
            )
            .expect("the sweep runs");
            assert!(
                since_then.is_dir(),
                "with the line at {case}, the sweep alone removed a unit started since it"
            );
            assert!(
                !before.exists(),
                "with the line at {case}, the sweep alone kept a unit started before it that no \
                 record names"
            );
            assert_eq!((swept.other_builds, swept.left), (1, 1), "{case}");
        }
    }

    /// A unit started since the line keeps its incremental crate directory,
    /// though no record names the unit: an editor's or a hand-run cargo
    /// sharing the build directory built it a moment before the gate, and
    /// leaving the unit but not its session would start that crate's next
    /// incremental build from nothing. The session of a unit of the same crate
    /// started before the line, which no record names either, goes with it.
    #[test]
    fn a_unit_started_since_the_line_keeps_its_incremental_session() {
        let scratch = Scratch::new("incremental-line");
        let root = &scratch.root;
        let target = root.join("target");
        let profile = target.join("debug");
        write(&profile, &[(".cargo-build-lock", "")]);
        write_record(
            &target,
            root,
            "check",
            &a_record_of(root, "this compiler", &[]),
        )
        .expect("a writable scratch");
        let line = SystemTime::now() - Duration::from_secs(600);
        let planted = |hash: &str, named: &str, at: SystemTime| {
            let unit = a_unit(&profile, "a", hash, 1);
            write(&unit, &[(&format!("out/a-{hash}.d"), "")]);
            started_at(&unit, at);
            let session = a_session_of(&profile, named, at + Duration::from_secs(1));
            (unit, session)
        };
        let (before, its_before) = planted(
            "0123456789abcdef",
            "a-0000000000001",
            line - Duration::from_secs(3600),
        );
        let (since_then, its_since) = planted(
            "fedcba9876543210",
            "a-0000000000002",
            line + Duration::from_secs(300),
        );
        let swept =
            sweep(&target, root, "this compiler", &BTreeSet::new(), line).expect("the sweep runs");
        assert!(
            since_then.is_dir(),
            "the sweep removed a unit started since the line"
        );
        assert!(
            its_since.is_dir(),
            "the sweep removed the incremental session of a unit it left because it was started \
             since the line, so the next build of that crate starts from nothing"
        );
        assert!(
            !before.exists() && !its_before.exists(),
            "the sweep kept a unit started before the line that no record names, or its session"
        );
        assert_eq!(
            (swept.other_builds, swept.incremental, swept.left),
            (1, 1, 1),
            "the sweep counted otherwise than one unit and one session removed and one unit left"
        );
    }

    /// Says `unit` was started at `at`, as cargo says it: the time of its
    /// `invoked.timestamp`, under `run` where it is a build script's run, as
    /// a copy of a live unit may be, and under `fingerprint` otherwise.
    fn started_at(unit: &Path, at: SystemTime) {
        let kept_in = if unit.join("run").is_dir() {
            "run"
        } else {
            "fingerprint"
        };
        let stamp = unit.join(kept_in).join("invoked.timestamp");
        std::fs::create_dir_all(stamp.parent().expect("a directory of the unit's"))
            .expect("a writable scratch");
        std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(&stamp)
            .and_then(|stamp| stamp.set_modified(at))
            .expect("a writable scratch");
    }

    /// A unit planted at `profile` of `package`, named `hash`, whose
    /// fingerprint names the compiler `compiler`.
    fn a_unit(profile: &Path, package: &str, hash: &str, compiler: u64) -> PathBuf {
        let unit = profile.join("build").join(package).join(hash);
        let fingerprint = serde_json::json!({ "rustc": compiler }).to_string();
        write(
            &unit,
            &[(&format!("fingerprint/lib-{package}.json"), &fingerprint)],
        );
        unit
    }

    /// A record of the workspace `workspace` and the compiler `rustc` that
    /// keeps `units` in the build directory it is written in.
    fn a_record_of(workspace: &Path, rustc: &str, units: &[&str]) -> serde_json::Value {
        serde_json::json!({
            "workspace": workspace,
            "rustc": rustc,
            "compiler": 1,
            "directories": [""],
            "units": units,
        })
    }

    /// A record of another compiler beside this one's is passed over, not
    /// taken for a disagreement: after the toolchain moves, the earlier
    /// compiler's records stay until each verb writes its own again.
    #[test]
    fn a_record_of_another_compiler_is_passed_over() {
        let scratch = Scratch::new("compilers");
        let root = &scratch.root;
        let target = root.join("target");
        let mut earlier = a_record_of(
            root,
            "an earlier compiler",
            &["debug/build/a/fedcba9876543210"],
        );
        earlier["compiler"] = serde_json::json!(2);
        write_record(&target, root, "build", &earlier).expect("a writable scratch");
        let current = a_record_of(root, "this compiler", &["debug/build/a/0123456789abcdef"]);
        write_record(&target, root, "check", &current).expect("a writable scratch");
        let kept = kept(&target, root, "this compiler")
            .expect("this compiler's record is read, and the earlier one passed over");
        assert_eq!(kept.compiler, 1);
        assert_eq!(
            kept.units,
            BTreeSet::from([target.join("debug/build/a/0123456789abcdef")])
        );
    }

    /// With no record of this compiler for this workspace the sweep refuses
    /// and removes nothing — with no record at all, with one of another
    /// compiler alone, and with another workspace's alone: what the units are
    /// for cannot be said.
    #[test]
    fn with_no_record_of_this_workspace_and_compiler_nothing_is_removed() {
        let scratch = Scratch::new("unrecorded");
        let root = &scratch.root;
        let target = root.join("target");
        let profile = a_profile_to_sweep(root, &target, "another compiler");
        let unit = a_unit(&profile, "a", "0123456789abcdef", 1);
        let another = root.join("another workspace");
        std::fs::create_dir_all(&another).expect("a writable scratch");
        let theirs = a_record_of(&another, "this compiler", &[]);
        for (case, then) in [
            ("a record of another compiler alone", None),
            ("another workspace's record alone", Some(&theirs)),
            ("no record at all", None),
        ] {
            if let Some(record) = then {
                write_record(&target, &another, "check", record).expect("a writable scratch");
            }
            if case == "no record at all" {
                std::fs::remove_dir_all(target.join("nc-built")).expect("written");
            }
            let refused = sweep(
                &target,
                root,
                "this compiler",
                &BTreeSet::new(),
                SystemTime::now(),
            );
            assert!(
                refused.is_err_and(|why| why.contains("nothing is removed")),
                "with {case} the sweep went on"
            );
            assert!(
                unit.is_dir() && profile.join("deps").is_dir(),
                "with {case} the sweep removed what no record of it can say the use of"
            );
        }
    }

    /// A record of a workspace that is no longer there keeps nothing and goes:
    /// a checkout moved or removed beside a shared build directory would
    /// otherwise keep its units for as long as the compiler stays.
    #[test]
    fn a_record_of_a_workspace_no_longer_there_keeps_nothing_and_goes() {
        let scratch = Scratch::new("stale");
        let root = &scratch.root;
        let target = root.join("target");
        let profile = target.join("debug");
        write(&profile, &[(".cargo-build-lock", "")]);
        let ours = a_unit(&profile, "a", "0123456789abcdef", 1);
        let theirs = a_unit(&profile, "a", "fedcba9876543210", 1);
        let gone = root.join("moved away");
        let record = a_record_of(root, "this compiler", &["debug/build/a/0123456789abcdef"]);
        write_record(&target, root, "check", &record).expect("a writable scratch");
        let record = a_record_of(&gone, "this compiler", &["debug/build/a/fedcba9876543210"]);
        write_record(&target, &gone, "check", &record).expect("a writable scratch");
        let swept = sweep(
            &target,
            root,
            "this compiler",
            &BTreeSet::new(),
            SystemTime::now(),
        )
        .expect("the sweep runs");
        assert!(
            ours.is_dir(),
            "the sweep removed a unit this workspace's record keeps"
        );
        assert!(
            !theirs.exists(),
            "a unit only a workspace no longer there names is kept"
        );
        assert_eq!(swept.other_builds, 1);
        let records = std::fs::read_dir(target.join("nc-built"))
            .expect("written")
            .count();
        assert_eq!(
            records, 1,
            "the record of a workspace no longer there is kept"
        );
    }

    /// A record that names no workspace keeps what it names, and stays: a
    /// tool sharing the build directory that writes its records as
    /// `<verb>.json`, `rustc`, `compiler` and `units` alone — one of a verb
    /// that starts no cargo naming no unit and no compiler — is not shown to
    /// be gone by a key it never writes.
    #[test]
    fn a_record_that_names_no_workspace_keeps_its_units_and_stays() {
        let scratch = Scratch::new("unnamed");
        let root = &scratch.root;
        let target = root.join("target");
        let profile = target.join("debug");
        write(&profile, &[(".cargo-build-lock", "")]);
        let ours = a_unit(&profile, "a", "0123456789abcdef", 1);
        let theirs = a_unit(&profile, "a", "fedcba9876543210", 1);
        let record = a_record_of(root, "this compiler", &["debug/build/a/0123456789abcdef"]);
        write_record(&target, root, "check", &record).expect("a writable scratch");
        let records = target.join("nc-built");
        let unnamed = [
            (
                "check.json",
                serde_json::json!({
                    "rustc": "this compiler",
                    "compiler": 1,
                    "units": ["debug/build/a/fedcba9876543210"],
                }),
            ),
            (
                "docs.json",
                serde_json::json!({
                    "rustc": "this compiler",
                    "compiler": null,
                    "units": [],
                }),
            ),
        ];
        for (name, record) in &unnamed {
            std::fs::write(records.join(name), record.to_string()).expect("a writable scratch");
        }
        let swept = sweep(
            &target,
            root,
            "this compiler",
            &BTreeSet::new(),
            SystemTime::now(),
        )
        .expect("the sweep runs");
        assert!(
            ours.is_dir() && theirs.is_dir(),
            "the sweep removed a unit a record that names no workspace keeps"
        );
        assert_eq!(swept.other_builds, 0);
        for (name, _) in &unnamed {
            assert!(
                records.join(name).is_file(),
                "`{name}`, which names no workspace, was removed as a record of one no longer there"
            );
        }
    }

    /// Two sweeps sharing a build directory that both found the record of a
    /// checkout no longer there stale both run: the second to remove it finds
    /// it removed, which is what it was removing it for.
    #[test]
    fn two_sweeps_that_found_one_record_stale_both_run() {
        let scratch = Scratch::new("stale-twice");
        let root = &scratch.root;
        let target = root.join("target");
        let profile = target.join("debug");
        write(&profile, &[(".cargo-build-lock", "")]);
        let ours = a_unit(&profile, "a", "0123456789abcdef", 1);
        let theirs = a_unit(&profile, "a", "fedcba9876543210", 1);
        let gone = root.join("moved away");
        let record = a_record_of(root, "this compiler", &["debug/build/a/0123456789abcdef"]);
        write_record(&target, root, "check", &record).expect("a writable scratch");
        let record = a_record_of(&gone, "this compiler", &["debug/build/a/fedcba9876543210"]);
        write_record(&target, &gone, "check", &record).expect("a writable scratch");
        let stale = record_of(&target, &gone, "check");
        let first = kept(&target, root, "this compiler").expect("the records are read");
        let second = kept(&target, root, "this compiler").expect("the records are read");
        assert_eq!(
            (&first.stale, &second.stale),
            (&vec![stale.clone()], &vec![stale.clone()]),
            "the two sweeps did not both find the record of a checkout no longer there stale"
        );
        for (which, kept) in [("first", &first), ("second", &second)] {
            swept_but(kept, &BTreeSet::new(), SystemTime::now()).unwrap_or_else(|why| {
                panic!("the {which} sweep to remove the stale record failed: {why}")
            });
        }
        assert!(!stale.exists(), "the stale record outlived both sweeps");
        assert!(
            ours.is_dir() && !theirs.exists(),
            "the sweeps did not keep what this workspace's record names and remove the rest"
        );
    }

    std::thread_local! {
        /// The record the test on this thread removes just before
        /// [`super::kept`] reads it, where it removes one.
        static VANISHING: std::cell::RefCell<Option<PathBuf>> =
            const { std::cell::RefCell::new(None) };
    }

    /// Called by [`super::kept`] before it reads the record `path`. Where the
    /// test on this thread has `path` vanish, it is removed now, as another
    /// sweep sharing the build directory removes a stale record between this
    /// one's listing it and reading it.
    pub(super) fn before_reading(path: &Path) {
        VANISHING.with_borrow_mut(|vanishing| {
            if vanishing.as_deref() == Some(path) {
                std::fs::remove_file(path).expect("a record listed a moment ago");
                *vanishing = None;
            }
        });
    }

    /// A record gone between the listing of the records and its reading keeps
    /// nothing, and fails nothing: another sweep sharing the build directory
    /// found it stale and removed it in between.
    #[test]
    fn a_record_gone_once_listed_keeps_nothing() {
        let scratch = Scratch::new("vanished");
        let root = &scratch.root;
        let target = root.join("target");
        let gone = root.join("moved away");
        let record = a_record_of(root, "this compiler", &["debug/build/a/0123456789abcdef"]);
        write_record(&target, root, "check", &record).expect("a writable scratch");
        let record = a_record_of(&gone, "this compiler", &["debug/build/a/fedcba9876543210"]);
        write_record(&target, &gone, "check", &record).expect("a writable scratch");
        let vanished = record_of(&target, &gone, "check");
        VANISHING.set(Some(vanished.clone()));
        let read = kept(&target, root, "this compiler");
        let unread = VANISHING.take();
        assert_eq!(
            unread,
            None,
            "the sweep never came to read `{}`",
            vanished.display()
        );
        let read = read.unwrap_or_else(|why| {
            panic!("a record gone between its listing and its reading failed the sweep: {why}")
        });
        assert_eq!(
            (read.units, read.stale),
            (
                BTreeSet::from([target.join("debug/build/a/0123456789abcdef")]),
                Vec::new()
            ),
            "a record gone between its listing and its reading kept its units or was found stale"
        );
    }

    /// What a census asks again includes this tool's own build, which
    /// `cargo xtask` makes before any step runs: without it the sweep after
    /// every check would remove the running tool's unit, and every
    /// `cargo xtask` would build it again.
    #[test]
    fn this_tools_own_build_is_asked_again() {
        let root = Path::new("a root");
        assert!(
            super::so_far(root).contains(&super::this_tool(root)),
            "this tool's own build is not asked again"
        );
    }

    /// This tool's own build is the one `cargo xtask` runs: the alias in
    /// `.cargo/config.toml`, without the `--` that hands the rest to this
    /// tool. Apart, every census would write down a build that is not the
    /// running tool's, and every sweep would remove the one that is.
    #[test]
    fn this_tools_own_build_is_the_one_the_alias_runs() {
        let config = Path::new(env!("CARGO_MANIFEST_DIR")).join("../.cargo/config.toml");
        let text = std::fs::read_to_string(&config).expect("the alias's configuration");
        let alias = text
            .lines()
            .skip_while(|line| line.trim() != "[alias]")
            .find_map(|line| {
                line.trim()
                    .strip_prefix("xtask")
                    .map(str::trim_start)
                    .and_then(|rest| rest.strip_prefix('='))
            })
            .map(|value| value.trim().trim_matches('"').to_owned())
            .expect("an `xtask` alias, written as one string");
        let mut words: Vec<String> = alias.split_whitespace().map(str::to_owned).collect();
        assert_eq!(
            words.pop().as_deref(),
            Some("--"),
            "the alias hands nothing on to this tool"
        );
        assert_eq!(
            super::this_tool(Path::new("a root")).args,
            words,
            "this tool's own build is not the one `cargo xtask` runs"
        );
    }

    /// A `build`'s record asks again what the build asked for, and not this
    /// tool's own build: `dev` builds the site again at every change, from
    /// the tool it started with, and an edit to this tool's sources that does
    /// not compile yet would fail every rebuild. Run in a process of its own,
    /// which asks for no cargo but the site's.
    #[test]
    fn a_builds_record_does_not_ask_this_tools_build_again() {
        const BUILT: &str = "NOCTUA_COLORS_SWEEP_A_BUILD_IN";
        if let Some(root) = std::env::var_os(BUILT) {
            let root = PathBuf::from(root);
            let built =
                crate::check::cargo_command(&root, &["build", "--quiet", "--package", "w"], None)
                    .status()
                    .is_ok_and(|status| status.success());
            assert!(built, "the site's build failed");
            super::after_a_build(&root).unwrap_or_else(|why| panic!("{why}"));
            return;
        }
        let scratch = Scratch::new("a-build");
        let root = &scratch.root;
        let target = root.join("target");
        a_workspace(root, "0.1.0");
        let manifest = std::fs::read_to_string(root.join("Cargo.toml")).expect("written");
        write(
            root,
            &[
                (
                    "Cargo.toml",
                    &manifest.replace("\"w\"]", "\"w\", \"xtask\"]"),
                ),
                (
                    "xtask/Cargo.toml",
                    "[package]\nname = \"xtask\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
                ),
                (
                    "xtask/src/main.rs",
                    "//! This tool, mid-edit.\n\nfn main( {\n",
                ),
            ],
        );
        let this = format!(
            "{}::a_builds_record_does_not_ask_this_tools_build_again",
            module_path!()
                .split_once("::")
                .map_or(module_path!(), |(_, path)| path)
        );
        let built =
            std::process::Command::new(std::env::current_exe().expect("this test's binary"))
                .args([this.as_str(), "--exact", "--nocapture", "--test-threads=1"])
                .env(BUILT, root)
                .env("CARGO_TARGET_DIR", &target)
                .env("CARGO_BUILD_BUILD_DIR", &target)
                .output()
                .expect("this test's binary runs");
        assert!(
            built.status.success(),
            "the build's record asked again for a build it did not ask for: {}{}",
            String::from_utf8_lossy(&built.stdout),
            String::from_utf8_lossy(&built.stderr)
        );
        let units = kept(&target, root, &the_compiler(root).expect("rustc answers"))
            .expect("the build's record")
            .units;
        assert!(
            !units.is_empty()
                && units
                    .iter()
                    .all(|unit| !unit.starts_with(target.join("debug/build/xtask"))),
            "the build's record names {units:?}, which is not the site's build alone"
        );
    }

    /// The workspace [`a_workspace`] makes, at `0.1.0`, with a member named
    /// as this tool is, which the gate's record asks again as the running
    /// tool's own build.
    fn with_this_tool(root: &Path) {
        a_workspace(root, "0.1.0");
        let manifest = std::fs::read_to_string(root.join("Cargo.toml")).expect("written");
        write(
            root,
            &[
                (
                    "Cargo.toml",
                    &manifest.replace("\"w\"]", "\"w\", \"xtask\"]"),
                ),
                (
                    "xtask/Cargo.toml",
                    "[package]\nname = \"xtask\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
                ),
                ("xtask/src/main.rs", "//! This tool.\n\nfn main() {}\n"),
            ],
        );
    }

    /// A tree that moved under a run that passed — a file saved while it ran,
    /// which does not build yet — fails neither the gate nor a build of the
    /// site: a cargo the census asks again refuses, so nothing is written
    /// down and nothing removed, not even an earlier generation, and the verb
    /// says so and passes. Each verb is run in a process of its own, which
    /// asks for its own cargos alone and then saves the file: a test's
    /// source, which the census's build refuses, after the gate; a manifest,
    /// which `cargo metadata` refuses, after a build of the site.
    #[test]
    fn a_tree_that_moved_under_a_passing_run_fails_nothing_and_removes_nothing() {
        const CHECKED: &str = "NOCTUA_COLORS_SWEEP_MOVED_UNDER_A_CHECK";
        const BUILT: &str = "NOCTUA_COLORS_SWEEP_MOVED_UNDER_A_BUILD";
        let verbs: [(&str, &str, &[&str], &str); 2] = [
            (
                CHECKED,
                "check",
                &["test", "--workspace", "--quiet"],
                "b/tests/it.rs",
            ),
            (
                BUILT,
                "build",
                &["build", "--quiet", "--package", "w"],
                "w/Cargo.toml",
            ),
        ];
        for (child, _, args, saved) in verbs {
            if let Some(root) = std::env::var_os(child) {
                let root = PathBuf::from(root);
                let passed = crate::check::cargo_command(&root, args, None)
                    .status()
                    .is_ok_and(|status| status.success());
                assert!(passed, "`cargo {}` failed", args.join(" "));
                write(
                    &root,
                    &[(saved, "//! Saved mid-edit.\n\nfn half_written( {\n")],
                );
                let after = if child == CHECKED {
                    super::after_a_passing_check(&root)
                } else {
                    super::after_a_build(&root)
                };
                after.unwrap_or_else(|why| panic!("{why}"));
                return;
            }
        }
        let scratch = Scratch::new("moved");
        let root = &scratch.root;
        let target = root.join("target");
        // An earlier generation, which a sweep after either verb removes.
        a_workspace(root, "0.0.1");
        ran(&verbs.map(|(_, _, args, _)| asked(root, args, &target, &target)));
        let earlier = units_under(&target);
        assert!(
            earlier.len() > 10,
            "{} unit(s) were built, which is not an earlier generation",
            earlier.len()
        );
        let this = format!(
            "{}::a_tree_that_moved_under_a_passing_run_fails_nothing_and_removes_nothing",
            module_path!()
                .split_once("::")
                .map_or(module_path!(), |(_, path)| path)
        );
        for (child, verb, _, saved) in verbs {
            with_this_tool(root);
            let run =
                std::process::Command::new(std::env::current_exe().expect("this test's binary"))
                    .args([this.as_str(), "--exact", "--nocapture", "--test-threads=1"])
                    .env(child, root)
                    .env("CARGO_TARGET_DIR", &target)
                    .env("CARGO_BUILD_BUILD_DIR", &target)
                    .output()
                    .expect("this test's binary runs");
            let said = String::from_utf8_lossy(&run.stdout);
            assert!(
                run.status.success(),
                "`{verb}` passed and failed on `{saved}`, saved while it ran: {said}{}",
                String::from_utf8_lossy(&run.stderr)
            );
            assert!(
                said.contains("nothing was removed"),
                "`{verb}` did not say it wrote nothing down: {said}"
            );
            assert!(
                !record_of(&target, root, verb).exists(),
                "`{verb}` wrote down the builds of a tree that does not build"
            );
            let lost: Vec<&PathBuf> = earlier.iter().filter(|unit| !unit.is_dir()).collect();
            assert!(
                lost.is_empty(),
                "`{verb}` removed units though it wrote nothing down: {lost:?}"
            );
        }
    }

    /// Where `build.build-dir` puts the build directory apart from the
    /// target directory, every verb keeps its records in the build directory:
    /// a `build`'s, which the gate's sweep then reads and keeps the release
    /// build it names; the gate's; and the sweep alone, which finds the
    /// gate's there and goes on. Kept in the target directory, the gate's
    /// sweep would not see the build's record, and the sweep alone would
    /// refuse after every gate. Each verb is run in a process of its own, as
    /// `cargo xtask` runs it, given the two directories apart.
    #[test]
    fn every_verb_keeps_its_records_in_a_build_directory_apart() {
        const APART: &str = "NOCTUA_COLORS_SWEEP_APART_IN";
        const VERB: &str = "NOCTUA_COLORS_SWEEP_APART_VERB";
        let verbs: [(&str, &[&str]); 3] = [
            (
                "build",
                &["build", "--quiet", "--package", "w", "--release"],
            ),
            ("check", &["test", "--workspace", "--quiet"]),
            ("sweep", &[]),
        ];
        if let (Some(root), Some(verb)) = (std::env::var_os(APART), std::env::var_os(VERB)) {
            let root = PathBuf::from(root);
            let (verb, args) = verbs
                .iter()
                .find(|(name, _)| verb == *name)
                .expect("a verb this test runs");
            let built = args.is_empty()
                || crate::check::cargo_command(&root, args, None)
                    .status()
                    .is_ok_and(|status| status.success());
            assert!(built, "`cargo {}` failed", args.join(" "));
            let after = match *verb {
                "build" => super::after_a_build(&root),
                "check" => super::after_a_passing_check(&root),
                _ => super::run(&root),
            };
            after.unwrap_or_else(|why| panic!("{why}"));
            return;
        }
        let scratch = Scratch::new("apart-records");
        let root = &scratch.root;
        let target = root.join("target");
        let build = root.join("build");
        let rustc = the_compiler(root).expect("rustc answers");
        with_this_tool(root);
        let this = format!(
            "{}::every_verb_keeps_its_records_in_a_build_directory_apart",
            module_path!()
                .split_once("::")
                .map_or(module_path!(), |(_, path)| path)
        );
        for (verb, _) in verbs {
            let run =
                std::process::Command::new(std::env::current_exe().expect("this test's binary"))
                    .args([this.as_str(), "--exact", "--nocapture", "--test-threads=1"])
                    .env(APART, root)
                    .env(VERB, verb)
                    .env("CARGO_TARGET_DIR", &target)
                    .env("CARGO_BUILD_BUILD_DIR", &build)
                    .output()
                    .expect("this test's binary runs");
            assert!(
                run.status.success(),
                "`{verb}` failed with the build directory apart: {}{}",
                String::from_utf8_lossy(&run.stdout),
                String::from_utf8_lossy(&run.stderr)
            );
            assert!(
                !target.join(super::RECORDS).exists(),
                "`{verb}` kept a record in the target directory, apart from the build directory"
            );
        }
        for verb in ["build", "check"] {
            assert!(
                record_of(&build, root, verb).is_file(),
                "`{verb}` kept no record in the build directory"
            );
        }
        let release: Vec<PathBuf> = kept(&build, root, &rustc)
            .expect("the records of this compiler")
            .units
            .into_iter()
            .filter(|unit| unit.starts_with(build.join("release")))
            .collect();
        assert!(
            !release.is_empty() && release.iter().all(|unit| unit.is_dir()),
            "the gate's sweep removed the release build the build's record names: {release:?}"
        );
    }

    /// The gate's sweep and the sweep alone each sweep the profiles cargo
    /// keeps under a directory named after a target, beside the build
    /// directory's own: `--target`, `build.target` and `CARGO_BUILD_TARGET`
    /// put a build's units there, and the playground's are under
    /// `wasm32-unknown-unknown`. Given no target the compiler knows, either
    /// would leave there for good every generation a version, a dependency or
    /// the toolchain moved away from. Here the build is `b`'s for the host,
    /// named, which the gate's process asks for through the door, and the
    /// generation it moved away from is a copy of one of `a`'s units there,
    /// under a name no record gives it and started an hour before the line.
    /// Each verb is run in a process of its own, as `cargo xtask` runs it.
    #[test]
    fn every_verb_sweeps_the_profiles_of_a_target_named() {
        const NAMED: &str = "NOCTUA_COLORS_SWEEP_TARGET_NAMED_IN";
        const VERB: &str = "NOCTUA_COLORS_SWEEP_TARGET_NAMED_VERB";
        const PLANTED: &str = "build/a/0000000000000000";
        if let (Some(root), Some(verb)) = (std::env::var_os(NAMED), std::env::var_os(VERB)) {
            let root = PathBuf::from(root);
            let after = if verb == "check" {
                let host = the_host(&the_compiler(&root).expect("rustc answers"));
                let built = crate::check::cargo_command(
                    &root,
                    &["build", "--quiet", "--package", "b", "--target", &host],
                    None,
                )
                .status()
                .is_ok_and(|status| status.success());
                assert!(built, "`cargo build --target {host}` failed");
                super::after_a_passing_check(&root)
            } else {
                super::run(&root)
            };
            after.unwrap_or_else(|why| panic!("{why}"));
            return;
        }
        let scratch = Scratch::new("target-named");
        let root = &scratch.root;
        let target = root.join("target");
        let rustc = the_compiler(root).expect("rustc answers");
        let host = the_host(&rustc);
        let profile = target.join(&host).join("debug");
        let planted = profile.join(PLANTED);
        with_this_tool(root);
        ran(&[asked(
            root,
            &["build", "--quiet", "--package", "b", "--target", &host],
            &target,
            &target,
        )]);
        let this = format!(
            "{}::every_verb_sweeps_the_profiles_of_a_target_named",
            module_path!()
                .split_once("::")
                .map_or(module_path!(), |(_, path)| path)
        );
        for verb in ["check", "sweep"] {
            let a_live_unit = std::fs::read_dir(planted.parent().expect("a unit has a package"))
                .expect("the units of `a` built for the host, named")
                .flatten()
                .map(|entry| entry.path())
                .find(|unit| is_a_unit(unit) && *unit != planted)
                .expect("a unit of `a` built for the host, named");
            copied(&a_live_unit, &planted);
            started_at(&planted, SystemTime::now() - Duration::from_secs(3600));
            let run =
                std::process::Command::new(std::env::current_exe().expect("this test's binary"))
                    .args([this.as_str(), "--exact", "--nocapture", "--test-threads=1"])
                    .env(NAMED, root)
                    .env(VERB, verb)
                    .env("CARGO_TARGET_DIR", &target)
                    .env("CARGO_BUILD_BUILD_DIR", &target)
                    .output()
                    .expect("this test's binary runs");
            assert!(
                run.status.success(),
                "`{verb}` failed: {}{}",
                String::from_utf8_lossy(&run.stdout),
                String::from_utf8_lossy(&run.stderr)
            );
            assert!(
                !planted.exists(),
                "`{verb}` left a unit no record names under `{}`, so it never sweeps a profile \
                 of a target named",
                profile.display()
            );
            let recorded: Vec<PathBuf> = kept(&target, root, &rustc)
                .expect("the gate's record")
                .units
                .into_iter()
                .filter(|unit| unit.starts_with(&profile))
                .collect();
            assert!(
                !recorded.is_empty() && recorded.iter().all(|unit| unit.is_dir()),
                "`{verb}` removed a unit under `{}` that the gate's record names: {recorded:?}",
                profile.display()
            );
        }
    }

    /// `build` hands wasm-bindgen the module cargo built, wherever cargo built
    /// it: `CARGO_TARGET_DIR` and `build.target-dir` each move the build out
    /// of `target/`, where a module an earlier build left is not this build's
    /// and would be bound in its place without a word. Here the module is
    /// `w`'s, compiled and handed on as `build` compiles `noctua-wasm` and
    /// hands it wasm-bindgen. Each move is asked in a process of its own, as
    /// `cargo xtask` runs, its environment that move's alone.
    #[test]
    fn the_playground_is_read_where_cargo_built_it() {
        const IN: &str = "NOCTUA_COLORS_PLAYGROUND_IN";
        const MOVED_TO: &str = "NOCTUA_COLORS_PLAYGROUND_MOVED_TO";
        if let (Some(root), Some(moved)) = (std::env::var_os(IN), std::env::var_os(MOVED_TO)) {
            let mut handed = None;
            crate::wasm::bound(
                Path::new(&root),
                "w",
                &Path::new(&root).join("bound"),
                |module, _| {
                    handed = Some(module.to_path_buf());
                    Ok(())
                },
            )
            .unwrap_or_else(|why| panic!("{why}"));
            let module = handed.expect("a module handed on");
            let canonical = |path: &Path| {
                std::fs::canonicalize(path)
                    .unwrap_or_else(|error| panic!("`{}` is not there: {error}", path.display()))
            };
            assert!(
                canonical(&module).starts_with(canonical(Path::new(&moved)))
                    && std::fs::read(&module).is_ok_and(|bytes| bytes.starts_with(b"\0asm")),
                "`build` hands wasm-bindgen `{}`, not the module cargo built in `{}`",
                module.display(),
                Path::new(&moved).display()
            );
            return;
        }
        let scratch = Scratch::new("playground-read");
        let root = &scratch.root;
        a_workspace(root, "0.1.0");
        write(
            root,
            &[(
                "target/wasm32-unknown-unknown/release/w.wasm",
                "an earlier build's module",
            )],
        );
        let this = format!(
            "{}::the_playground_is_read_where_cargo_built_it",
            module_path!()
                .split_once("::")
                .map_or(module_path!(), |(_, path)| path)
        );
        for (how, moved, configured) in [
            ("CARGO_TARGET_DIR", root.join("moved"), false),
            ("build.target-dir", root.join("configured"), true),
        ] {
            let mut child =
                std::process::Command::new(std::env::current_exe().expect("this test's binary"));
            child
                .args([this.as_str(), "--exact", "--nocapture", "--test-threads=1"])
                .env(IN, root)
                .env(MOVED_TO, &moved)
                .env("CARGO_BUILD_BUILD_DIR", &moved);
            if configured {
                write(
                    root,
                    &[(
                        ".cargo/config.toml",
                        "[build]\ntarget-dir = \"configured\"\n",
                    )],
                );
                child
                    .env_remove("CARGO_TARGET_DIR")
                    .env_remove("CARGO_BUILD_TARGET_DIR");
            } else {
                child.env("CARGO_TARGET_DIR", &moved);
            }
            let run = child.output().expect("this test's binary runs");
            assert!(
                run.status.success(),
                "with {how} moving the target directory, `build` did not read the module cargo \
                 built: {}{}",
                String::from_utf8_lossy(&run.stdout),
                String::from_utf8_lossy(&run.stderr)
            );
        }
    }

    /// The sweep alone — `cargo xtask build --sweep` — keeps the running
    /// tool's build as it is now, which no record names once its units moved
    /// away from what the gate wrote down: here the gate wrote down the tool
    /// at one version, and the checkout went back to the version before, as a
    /// branch switched back does, whose units cargo still has and finds
    /// fresh. `b`'s binary is run as the alias runs this tool. Those units
    /// were started before the gate's record, so its line does not leave
    /// them: kept by the records alone, every unit the running tool uses
    /// would go.
    #[test]
    fn the_sweep_alone_keeps_this_tools_own_build_where_it_moved() {
        let scratch = Scratch::new("alone");
        let root = &scratch.root;
        let target = root.join("target");
        let rustc = the_compiler(root).expect("rustc answers");
        let targets = the_targets(root).expect("rustc answers");
        let tool = asked(
            root,
            &["run", "--quiet", "--package", "b"],
            &target,
            &target,
        );
        // A version moved in the manifests alone, so the sources cargo finds
        // the earlier units fresh against are the ones it built them from.
        let versioned = |from: &str, to: &str| {
            for manifest in ["a/Cargo.toml", "b/Cargo.toml", "w/Cargo.toml"] {
                let path = root.join(manifest);
                let text = std::fs::read_to_string(&path).expect("written");
                std::fs::write(
                    &path,
                    text.replace(&format!("\"{from}\""), &format!("\"{to}\"")),
                )
                .expect("a writable scratch");
            }
        };
        a_workspace(root, "0.0.1");
        ran(std::slice::from_ref(&tool));
        let before = census(std::slice::from_ref(&tool))
            .expect("the census places every unit")
            .units;
        versioned("0.0.1", "0.1.0");
        ran(std::slice::from_ref(&tool));
        record(&target, root, "check", &rustc, std::slice::from_ref(&tool))
            .expect("the census places every unit");
        let recorded = kept(&target, root, &rustc)
            .expect("a record of this compiler")
            .units;
        let written = std::fs::metadata(record_of(&target, root, "check"))
            .and_then(|record| record.modified())
            .expect("written");
        versioned("0.1.0", "0.0.1");
        ran(std::slice::from_ref(&tool));
        let now = census(std::slice::from_ref(&tool))
            .expect("the census places every unit")
            .units;
        assert!(
            now == before && now.len() >= 4 && now.is_disjoint(&recorded),
            "the checkout went back and the tool's units are not the ones it had there, apart \
             from those written down: {now:?}"
        );
        // Every unit keeps when it was started, a build script's run too, and
        // the line leaves none started after it.
        assert!(
            now.iter()
                .all(|unit| super::started(unit).is_some_and(|started| started < written)),
            "a unit the tool uses keeps no start, or cargo built it again after the gate's \
             record, so its line leaves it"
        );
        let swept = alone(&target, root, &rustc, &targets, &tool, SystemTime::now())
            .expect("the sweep runs");
        let lost: Vec<&PathBuf> = now.iter().filter(|unit| !unit.is_dir()).collect();
        assert!(
            lost.is_empty(),
            "the sweep alone removed units the running tool uses: {lost:?}"
        );
        assert_eq!(
            swept.other_builds, 0,
            "the sweep alone removed units the records name"
        );
    }

    /// The sweep alone refuses, removing nothing, where no gate of the
    /// workspace has written its builds down — a `build`'s record alone is
    /// there: the line is the gate's record, and drawn at when the sweep
    /// began it would leave nothing a test run beside it built a moment
    /// before.
    #[test]
    fn the_sweep_alone_refuses_where_no_gate_wrote_its_builds_down() {
        let scratch = Scratch::new("alone-no-gate");
        let root = &scratch.root;
        let target = root.join("target");
        let profile = target.join("debug");
        write(&profile, &[(".cargo-build-lock", "")]);
        let a_moment_ago = a_unit(&profile, "a", "0123456789abcdef", 1);
        started_at(&a_moment_ago, SystemTime::now() - Duration::from_secs(60));
        write_record(
            &target,
            root,
            "build",
            &a_record_of(root, "this compiler", &[]),
        )
        .expect("a writable scratch");
        // A tool asked as `metadata`, which builds nothing: the census asks
        // no cargo again.
        let nothing = Asked {
            directory: root.clone(),
            args: vec!["metadata".to_owned()],
            target: None,
        };
        let refused = alone(
            &target,
            root,
            "this compiler",
            &BTreeSet::new(),
            &nothing,
            SystemTime::now(),
        );
        assert!(
            refused
                .as_ref()
                .is_err_and(|why| why.contains("nothing is removed")),
            "the sweep alone went on with no gate's line: {refused:?}"
        );
        assert!(
            a_moment_ago.is_dir(),
            "the sweep alone removed a unit started a moment before it"
        );
    }

    /// The sweep alone refuses, removing nothing, where the running tool's
    /// build names another compiler than the records: kept under theirs, the
    /// tool's units would go as another compiler's.
    #[test]
    fn the_sweep_alone_refuses_a_tool_of_another_compiler_than_the_records() {
        let scratch = Scratch::new("alone-compiler");
        let root = &scratch.root;
        let target = root.join("target");
        let rustc = the_compiler(root).expect("rustc answers");
        let tool = asked(
            root,
            &["run", "--quiet", "--package", "b"],
            &target,
            &target,
        );
        a_workspace(root, "0.1.0");
        ran(std::slice::from_ref(&tool));
        let its = census(std::slice::from_ref(&tool))
            .expect("the census places every unit")
            .units;
        let profile = a_profile_to_sweep(root, &target, &rustc);
        let refused = alone(
            &target,
            root,
            &rustc,
            &BTreeSet::new(),
            &tool,
            SystemTime::now(),
        );
        let lost: Vec<&PathBuf> = its.iter().filter(|unit| !unit.is_dir()).collect();
        assert!(
            refused
                .as_ref()
                .is_err_and(|why| why.contains("another compiler"))
                && lost.is_empty()
                && profile.join("deps").is_dir(),
            "the sweep alone went on under the records' compiler ({refused:?}) and removed \
             {lost:?}"
        );
    }

    /// A scratch a run of these tests left behind, stopped by a signal that
    /// drops nothing, is removed by the next run of the same test. The run
    /// stopped is this test's, started again by its own binary, which makes
    /// its scratch and ends the process there.
    #[test]
    fn a_scratch_a_stopped_run_left_behind_is_removed_by_the_next() {
        const STOPPED: &str = "NOCTUA_COLORS_SWEEP_A_STOPPED_RUN";
        const SAID: &str = "the scratch: ";
        if std::env::var_os(STOPPED).is_some() {
            let scratch = Scratch::new("stopped");
            write(&scratch.root, &[("left", "by a run that was stopped")]);
            println!("\n{SAID}{}", scratch.root.display());
            std::process::exit(3);
        }
        let this = format!(
            "{}::a_scratch_a_stopped_run_left_behind_is_removed_by_the_next",
            module_path!()
                .split_once("::")
                .map_or(module_path!(), |(_, path)| path)
        );
        let stopped =
            std::process::Command::new(std::env::current_exe().expect("this test's binary"))
                .args([this.as_str(), "--exact", "--nocapture", "--test-threads=1"])
                .env(STOPPED, "1")
                .output()
                .expect("this test's binary runs");
        assert_eq!(
            stopped.status.code(),
            Some(3),
            "the run to be stopped did not end where it was stopped: {}",
            String::from_utf8_lossy(&stopped.stderr)
        );
        let left = String::from_utf8_lossy(&stopped.stdout)
            .lines()
            .find_map(|line| line.strip_prefix(SAID))
            .map(PathBuf::from)
            .filter(|left| left.join("left").is_file())
            .expect("the stopped run left its scratch behind");
        let next = Scratch::new("stopped");
        let removed = !left.join("left").exists();
        if left != next.root {
            let _ = std::fs::remove_dir_all(&left);
        }
        assert!(
            removed,
            "`{}`, which a stopped run left behind, outlived the next run of its test",
            left.display()
        );
    }

    /// The same test run beside one whose scratch is in use — another
    /// checkout's suite — waits for it rather than removing it from under
    /// that run, now that every run of a test has one path.
    #[test]
    fn a_scratch_in_use_is_waited_for() {
        let first = Scratch::new("in-use");
        write(&first.root, &[("kept", "while the first run writes here")]);
        let (made, waiting) = std::sync::mpsc::channel();
        let second = std::thread::spawn(move || {
            let second = Scratch::new("in-use");
            made.send(()).expect("the test waits for it");
            second
        });
        let waited = waiting.recv_timeout(Duration::from_millis(500)).is_err();
        let intact = first.root.join("kept").is_file();
        drop(first);
        drop(second.join().expect("the second run does not panic"));
        assert!(
            waited && intact,
            "a run made its scratch while the same test's was in use, and removed what that \
             run wrote"
        );
    }

    /// Every scratch is in a directory named by this user's id that only its
    /// owner, this user, may enter: under one name for every user of a
    /// shared `/tmp`, the first to run the suite would own it and every other
    /// user's run would fail.
    #[cfg(unix)]
    #[test]
    fn every_scratch_is_in_a_directory_of_this_users_own() {
        use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
        let scratch = Scratch::new("own");
        let all = scratch.root.parent().expect("a scratch is in a directory");
        let user = this_user(&scratch.root).expect("a writable scratch");
        let metadata = std::fs::symlink_metadata(all).expect("there");
        assert!(
            all.file_name() == Some(std::ffi::OsStr::new(&format!("{SCRATCHES}-{user}")))
                && metadata.is_dir()
                && metadata.uid() == user
                && metadata.permissions().mode() & 0o777 == 0o700,
            "`{}`, of mode {:o}, is not a directory of this user's own that only it may enter",
            all.display(),
            metadata.permissions().mode()
        );
    }

    /// A directory of scratches already there that is not this user's own is
    /// refused, and nothing is written in it: a link to another directory,
    /// one others may enter, and one another user owns. One the suite makes
    /// is its own.
    #[cfg(unix)]
    #[test]
    fn a_directory_of_scratches_not_this_users_own_is_refused() {
        use std::os::unix::fs::{PermissionsExt as _, symlink};
        let scratch = Scratch::new("not-own");
        let user = this_user(&scratch.root).expect("a writable scratch");
        let named = format!("{SCRATCHES}-{user}");
        let linked = scratch.root.join("linked");
        let elsewhere = scratch.root.join("elsewhere");
        std::fs::create_dir_all(&elsewhere).expect("a writable scratch");
        std::fs::set_permissions(&elsewhere, std::fs::Permissions::from_mode(0o700))
            .expect("a writable scratch");
        std::fs::create_dir_all(&linked).expect("a writable scratch");
        symlink(&elsewhere, linked.join(&named)).expect("a writable scratch");
        let open = scratch.root.join("open");
        std::fs::create_dir_all(open.join(&named)).expect("a writable scratch");
        std::fs::set_permissions(open.join(&named), std::fs::Permissions::from_mode(0o755))
            .expect("a writable scratch");
        let made = scratch.root.join("made");
        std::fs::create_dir_all(&made).expect("a writable scratch");
        let ours = scratches_in(&made).expect("a directory the suite makes is its own");
        assert!(
            scratches_in(&linked).is_err()
                && std::fs::read_dir(&elsewhere)
                    .expect("there")
                    .next()
                    .is_none(),
            "a link to another directory was taken for this user's directory of scratches"
        );
        assert!(
            scratches_in(&open).is_err(),
            "a directory others may enter was taken for this user's directory of scratches"
        );
        assert!(
            its_own(&ours, user.wrapping_add(1)).is_err(),
            "a directory another user owns was taken for this user's directory of scratches"
        );
    }

    /// A file cargo uplifted by copying — from a build directory on another
    /// file system, where it cannot link — is the same file as what it
    /// copies; one of the same length and time and other bytes is not. **The
    /// same time on every system**: a copy on Windows keeps the time of what
    /// it copies, and two files written within one tick of the file system's
    /// clock share one.
    #[test]
    fn an_uplifted_copy_is_the_same_file_as_what_it_copies() {
        let scratch = Scratch::new("copy");
        let root = &scratch.root;
        write(root, &[("unit/out/b", "a binary"), ("other", "a binarY")]);
        let copy = root.join("b");
        std::fs::copy(root.join("unit/out/b"), &copy).expect("a writable scratch");
        let at = SystemTime::now() - Duration::from_secs(60);
        for path in [&root.join("unit/out/b"), &root.join("other"), &copy] {
            std::fs::File::options()
                .write(true)
                .open(path)
                .and_then(|file| file.set_modified(at))
                .expect("a writable scratch");
        }
        assert!(
            the_same_file(&root.join("unit/out/b"), &copy),
            "a copy is not taken for what it copies"
        );
        assert!(
            !the_same_file(&root.join("other"), &copy),
            "a file of the same length and other bytes is taken for the same file"
        );
    }

    /// A build directory `target` of the workspace `root` whose one profile,
    /// `debug`, holds cargo's three locks and the layout cargo wrote before,
    /// and a record of `rustc` that keeps nothing in it.
    fn a_profile_to_sweep(root: &Path, target: &Path, rustc: &str) -> PathBuf {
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
        let nothing = serde_json::json!({
            "workspace": root,
            "rustc": rustc,
            "compiler": 1,
            "directories": [""],
            "units": [],
        });
        write_record(target, root, "check", &nothing).expect("a writable scratch");
        profile
    }

    /// The sweep waits for a cargo holding any one of a profile's locks before
    /// it removes anything there: the build lock, the lock a build holds
    /// shared beside it, and the artifact lock, each held alone.
    #[test]
    fn the_sweep_waits_for_a_cargo_holding_any_of_the_build_directorys_locks() {
        for (lock, shared) in [
            (".cargo-build-lock", false),
            (".cargo-lock", true),
            (".cargo-artifact-lock", false),
        ] {
            let scratch = Scratch::new("lock");
            let root = scratch.root.clone();
            let target = root.join("target");
            let profile = a_profile_to_sweep(&root, &target, "a compiler");
            let held = std::fs::File::open(profile.join(lock)).expect("written");
            if shared {
                held.lock_shared().expect("a lock nobody holds");
            } else {
                held.lock().expect("a lock nobody holds");
            }
            let sweeping = {
                let target = target.clone();
                std::thread::spawn(move || {
                    sweep(
                        &target,
                        &root,
                        "a compiler",
                        &BTreeSet::new(),
                        SystemTime::now(),
                    )
                })
            };
            std::thread::sleep(Duration::from_millis(500));
            let waited = profile.join("deps").exists();
            held.unlock().expect("held");
            let swept = sweeping
                .join()
                .expect("the sweep does not panic")
                .expect("the sweep runs");
            assert!(
                waited,
                "the sweep removed what a cargo holding `{lock}` may be writing"
            );
            assert!(
                !profile.join("deps").exists(),
                "the sweep did not remove `deps` once `{lock}` was free"
            );
            assert_eq!(swept.legacy, 1);
        }
    }

    /// The sweep takes cargo's locks in the order cargo takes them, so it
    /// never holds one a cargo needs next while it waits for one that cargo
    /// holds. Cargo 1.100 takes `.cargo-build-lock` exclusively, then
    /// `.cargo-lock` shared, then `.cargo-artifact-lock` exclusively
    /// (measured under strace): wherever a cargo has taken the first of them
    /// and not yet the next, the next stays free beside a sweep that waits. A
    /// sweep that took `.cargo-lock` ahead of the build lock would hold it
    /// while it waits for a cargo that has the build lock alone, and one that
    /// took the artifact lock ahead of either would hold that; neither the
    /// sweep nor the cargo would ever go on.
    #[test]
    fn the_sweep_takes_cargos_locks_in_cargos_order() {
        // Each of cargo's locks in the order it takes them, and whether it
        // takes that one shared.
        let cargos = [
            (".cargo-build-lock", false),
            (".cargo-lock", true),
            (".cargo-artifact-lock", false),
        ];
        for taken in 1..cargos.len() {
            let scratch = Scratch::new("order");
            let root = scratch.root.clone();
            let target = root.join("target");
            let profile = a_profile_to_sweep(&root, &target, "a compiler");
            let open = |lock: &str| std::fs::File::open(profile.join(lock)).expect("written");
            let held: Vec<std::fs::File> = cargos[..taken]
                .iter()
                .map(|(lock, shared)| {
                    let file = open(lock);
                    if *shared {
                        file.lock_shared().expect("a lock nobody holds");
                    } else {
                        file.lock().expect("a lock nobody holds");
                    }
                    file
                })
                .collect();
            let sweeping = {
                let target = target.clone();
                std::thread::spawn(move || {
                    sweep(
                        &target,
                        &root,
                        "a compiler",
                        &BTreeSet::new(),
                        SystemTime::now(),
                    )
                })
            };
            std::thread::sleep(Duration::from_millis(500));
            // The cargo goes on to its next lock, and finds it free only if
            // the sweep took nothing ahead of the locks that cargo holds.
            let (next, shared) = cargos[taken];
            let file = open(next);
            let free = if shared {
                file.try_lock_shared().is_ok()
            } else {
                file.try_lock().is_ok()
            };
            // Every lock let go either way, so a sweep in the wrong order is a
            // failed assertion and not a test that never ends.
            drop(file);
            drop(held);
            sweeping
                .join()
                .expect("the sweep does not panic")
                .expect("the sweep runs");
            let holding: Vec<&str> = cargos[..taken].iter().map(|(lock, _)| *lock).collect();
            assert!(
                free,
                "a cargo holding {holding:?} could not take `{next}` beside the sweep, which \
                 holds it while it waits for what that cargo holds: neither would go on"
            );
        }
    }

    /// A file system a test plays for [`super::hold`].
    #[derive(Clone, Copy, Debug)]
    struct Played {
        /// The type of the mount the system's mount table gives it, or none
        /// where the table names no mount of its device. Read on Linux with
        /// glibc alone, where cargo reads an NFS mount by its type.
        #[cfg(all(target_os = "linux", not(target_env = "musl")))]
        mounted_as: Option<&'static str>,
        /// What it answers a lock with.
        answers: Answer,
    }

    /// What a file system a test plays answers a lock with.
    #[derive(Clone, Copy, Debug)]
    enum Answer {
        /// This error, by its number in this system, to every lock.
        Every(i32),
        /// To a lock on a file not open for writing, the error a write to it
        /// gets — `EBADF`, as Linux's NFS client answers an exclusive lock
        /// there — and to any other what the system does.
        OnlyOpenForWriting,
    }

    std::thread_local! {
        /// The file system the test on this thread plays, where it plays one:
        /// a thread's own, so a sweep another test runs beside it takes its
        /// locks as the real file system answers.
        static PLAYED: std::cell::Cell<Option<Played>> = const { std::cell::Cell::new(None) };
        /// How many locks a sweep on this thread has tried on the file system
        /// the test plays.
        static TRIED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// Called by [`super::file_system_of`] with what reading the system's
    /// mount table gave and the device it looks up there: where the test on
    /// this thread plays a file system, a table that mounts that device as
    /// the played type instead, or, where it plays none, mounts another
    /// device alone, as an NFS mount.
    #[cfg(all(target_os = "linux", not(target_env = "musl")))]
    pub(super) fn as_the_mount_table_reads(
        read: std::io::Result<String>,
        device: u64,
    ) -> std::io::Result<String> {
        let Some(played) = PLAYED.get() else {
            return read;
        };
        let (major, minor) = super::major_and_minor(device);
        Ok(match played.mounted_as {
            Some(kind) => format!("1 1 {major}:{minor} / / rw shared:1 - {kind} played rw\n"),
            None => format!(
                "1 1 {major}:{} / / rw shared:1 - nfs4 server:/ rw\n",
                minor + 1
            ),
        })
    }

    /// Called by [`super::hold`] with what trying a lock on `file` gave: where
    /// the test on this thread plays a file system, that file system's answer
    /// instead, and the try counted.
    pub(super) fn as_the_file_system_answers(
        file: &std::fs::File,
        tried: Result<(), std::fs::TryLockError>,
    ) -> Result<(), std::fs::TryLockError> {
        let Some(played) = PLAYED.get() else {
            return tried;
        };
        TRIED.set(TRIED.get() + 1);
        match played.answers {
            Answer::Every(code) => Err(std::fs::TryLockError::Error(
                std::io::Error::from_raw_os_error(code),
            )),
            // A write of nothing changes nothing, and is refused where the
            // file is not open for writing.
            Answer::OnlyOpenForWriting => match std::io::Write::write(&mut &*file, &[]).err() {
                None => tried,
                Some(error) => Err(std::fs::TryLockError::Error(error)),
            },
        }
    }

    /// Errors a file system answers a lock with, in this system's numbers,
    /// and whether cargo builds on without the lock where it answers one
    /// (`error_unsupported` in cargo's `util/flock.rs`): it does where the
    /// file system keeps no locks — `ENOSYS`, `ENOTSUP` and `EOPNOTSUPP`,
    /// `ERROR_INVALID_FUNCTION` — and refuses where it could not take this
    /// one, `ENOLCK`, `EBADF` or `ERROR_LOCK_FAILED`. Measured, cargo 1.100
    /// under `flock` answering `ENOSYS` or `EOPNOTSUPP` builds and exits 0,
    /// and under `ENOLCK` fails with `No locks available`, and under `EBADF`
    /// with `Bad file descriptor`.
    const ANSWERED: &[(i32, &str, bool)] = &[
        #[cfg(target_os = "linux")]
        (38, "ENOSYS", true),
        #[cfg(target_os = "linux")]
        (95, "ENOTSUP, which is EOPNOTSUPP", true),
        #[cfg(target_os = "linux")]
        (37, "ENOLCK", false),
        #[cfg(target_os = "linux")]
        (9, "EBADF", false),
        #[cfg(target_os = "macos")]
        (78, "ENOSYS", true),
        #[cfg(target_os = "macos")]
        (45, "ENOTSUP", true),
        #[cfg(target_os = "macos")]
        (102, "EOPNOTSUPP", true),
        #[cfg(target_os = "macos")]
        (77, "ENOLCK", false),
        #[cfg(target_os = "macos")]
        (9, "EBADF", false),
        #[cfg(windows)]
        (1, "ERROR_INVALID_FUNCTION", true),
        #[cfg(windows)]
        (167, "ERROR_LOCK_FAILED", false),
    ];

    /// Where the file system keeps no locks the sweep goes on without
    /// cargo's, as cargo builds there without them, and removes what it
    /// removes elsewhere; where it could not take one for any other reason,
    /// it refuses, as cargo does, and removes nothing. Found by review: every
    /// error was refused, so where `flock` answers `ENOSYS` — a Lustre mount
    /// with `noflock` — every gate that passed exited 1 and swept nothing,
    /// and the build directory grew without end.
    #[test]
    fn the_sweep_goes_on_without_locks_where_the_file_system_keeps_none() {
        for &(code, named, keeps_none) in ANSWERED {
            let scratch = Scratch::new("unkept");
            let root = &scratch.root;
            let target = root.join("target");
            let profile = a_profile_to_sweep(root, &target, "a compiler");
            PLAYED.set(Some(Played {
                #[cfg(all(target_os = "linux", not(target_env = "musl")))]
                mounted_as: Some("ext4"),
                answers: Answer::Every(code),
            }));
            let swept = sweep(
                &target,
                root,
                "a compiler",
                &BTreeSet::new(),
                SystemTime::now(),
            );
            PLAYED.set(None);
            let old = profile.join("deps");
            match swept {
                Ok(swept) => {
                    assert!(
                        keeps_none,
                        "the sweep went on without a lock the file system answered `{named}` \
                         for, which cargo refuses: it may remove what a cargo is writing"
                    );
                    assert_eq!(swept.legacy, 1, "under `{named}`");
                    assert!(
                        !old.exists(),
                        "the sweep left `deps` where the file system answers `{named}`"
                    );
                }
                Err(why) => {
                    assert!(
                        !keeps_none,
                        "the sweep refused where the file system answers `{named}`, which \
                         cargo builds on without, so every gate that passes there fails: {why}"
                    );
                    assert!(
                        why.contains("could not be locked") && why.contains(".cargo-build-lock"),
                        "under `{named}` the sweep refused for another reason: {why}"
                    );
                    assert!(old.exists(), "the sweep removed `deps` under `{named}`");
                }
            }
        }
    }

    /// Where cargo reads the file system as an NFS mount — the system's mount
    /// table gives it as `nfs` or `nfs4` — the sweep tries none of cargo's
    /// locks, as cargo tries none there, and removes what it removes
    /// elsewhere, whatever a lock there would be answered with — `EBADF`, as
    /// Linux's NFS client answers an exclusive lock on a file open only for
    /// reading, or `ENOLCK`, where no lock daemon runs. Found by review: the
    /// sweep tried them, so on a Linux NFS mount, where cargo builds without
    /// them, every gate that passed exited 1 with `Bad file descriptor` and
    /// swept nothing, and the build directory grew without end.
    #[cfg(all(target_os = "linux", not(target_env = "musl")))]
    #[test]
    fn the_sweep_tries_no_locks_where_cargo_reads_an_nfs_mount() {
        for mounted_as in ["nfs", "nfs4"] {
            for &(code, named, _) in ANSWERED {
                let scratch = Scratch::new("nfs");
                let root = &scratch.root;
                let target = root.join("target");
                let profile = a_profile_to_sweep(root, &target, "a compiler");
                PLAYED.set(Some(Played {
                    mounted_as: Some(mounted_as),
                    answers: Answer::Every(code),
                }));
                TRIED.set(0);
                let swept = sweep(
                    &target,
                    root,
                    "a compiler",
                    &BTreeSet::new(),
                    SystemTime::now(),
                );
                PLAYED.set(None);
                let tried = TRIED.take();
                let swept = swept.unwrap_or_else(|why| {
                    panic!(
                        "the sweep refused on an `{mounted_as}` mount answering `{named}`, where \
                         cargo tries no lock and builds, so every gate that passes there fails: \
                         {why}"
                    )
                });
                assert_eq!(
                    tried, 0,
                    "the sweep tried cargo's locks on an `{mounted_as}` mount answering \
                     `{named}`, where cargo tries none and `flock` may wait for ever"
                );
                assert_eq!(
                    swept.legacy, 1,
                    "on an `{mounted_as}` mount answering `{named}`"
                );
                assert!(
                    !profile.join("deps").exists(),
                    "the sweep left `deps` on an `{mounted_as}` mount answering `{named}`"
                );
            }
        }
    }

    /// The sweep reads a profile as on an NFS mount, and tries none of
    /// cargo's locks there, where the system's mount table gives the mount of
    /// the profile's device as `nfs` or `nfs4`, and nowhere else: where it
    /// gives another type — `nfsd`, the NFS server's own file system, among
    /// them — or names no mount of that device, as for a subvolume of btrfs,
    /// though it names an NFS mount of another, it tries and holds all three.
    /// Found by review: the tests told the sweep whether the mount was NFS,
    /// past the mount table, so a sweep that read no table, or took `nfs4`
    /// for no NFS, passed every test, and on an `nfs4` mount tried locks
    /// cargo tries none of and refused after every gate that passed.
    #[cfg(all(target_os = "linux", not(target_env = "musl")))]
    #[test]
    fn the_sweep_reads_an_nfs_mount_where_the_mount_table_gives_one() {
        let scratch = Scratch::new("mounted-as");
        let root = &scratch.root;
        let profile = a_profile_to_sweep(root, &root.join("target"), "a compiler");
        for (mounted_as, nfs) in [
            (Some("nfs"), true),
            (Some("nfs4"), true),
            (Some("nfsd"), false),
            (Some("zfs"), false),
            (Some("ext4"), false),
            (None, false),
        ] {
            PLAYED.set(Some(Played {
                mounted_as,
                answers: Answer::OnlyOpenForWriting,
            }));
            TRIED.set(0);
            let held = super::hold(&profile);
            PLAYED.set(None);
            let tried = TRIED.take();
            let held = held.unwrap_or_else(|why| {
                panic!("the sweep refused cargo's locks mounted as {mounted_as:?}: {why}")
            });
            let locks = if nfs { 0 } else { 3 };
            assert_eq!(
                (tried, held.len()),
                (locks, locks),
                "mounted as {mounted_as:?}, the sweep tried and held cargo's locks as on {} \
                 mount",
                if nfs { "no NFS" } else { "an NFS" }
            );
        }
    }

    /// The sweep opens cargo's locks for writing, as cargo opens one it takes
    /// exclusively, so a file system that grants a lock only on a file open
    /// for writing grants the sweep's where it grants cargo's, and the sweep
    /// tries and holds all three. Found by review beside the NFS mount: the
    /// sweep opened them for reading alone, which Linux's NFS client answers
    /// `EBADF` where it keeps locks.
    #[test]
    fn the_sweep_opens_cargos_locks_for_writing_as_cargo_does() {
        let scratch = Scratch::new("writing");
        let root = &scratch.root;
        let target = root.join("target");
        let profile = a_profile_to_sweep(root, &target, "a compiler");
        PLAYED.set(Some(Played {
            #[cfg(all(target_os = "linux", not(target_env = "musl")))]
            mounted_as: Some("ext4"),
            answers: Answer::OnlyOpenForWriting,
        }));
        TRIED.set(0);
        let swept = sweep(
            &target,
            root,
            "a compiler",
            &BTreeSet::new(),
            SystemTime::now(),
        );
        PLAYED.set(None);
        let tried = TRIED.take();
        let swept = swept.unwrap_or_else(|why| {
            panic!(
                "the sweep refused a file system that grants a lock only on a file open for \
                 writing, which grants cargo's: {why}"
            )
        });
        assert_eq!(
            tried, 3,
            "the sweep did not try each of cargo's three locks"
        );
        assert_eq!(swept.legacy, 1);
        assert!(
            !profile.join("deps").exists(),
            "the sweep left `deps` on a file system that grants a lock only on a file open for \
             writing"
        );
    }

    /// A file system's type is read from the mount table by the device `stat`
    /// gives it, numbered as glibc numbers one — a device whose minor passes
    /// 255, as many an NFS mount's does, and one whose major passes 255 —
    /// past optional fields of any number; and the system's own table gives
    /// `/proc` as `proc`.
    #[cfg(all(target_os = "linux", not(target_env = "musl")))]
    #[test]
    fn a_file_system_is_read_by_its_device_as_the_mount_table_gives_it() {
        let mounts = "\
            65 1 0:31 / / rw,relatime shared:1 - zfs rpool/root rw,xattr\n\
            70 65 0:300 / /home/a\\040b rw,relatime shared:7 master:3 - nfs4 server:/home rw\n\
            71 65 0:44 /export /srv rw - nfs server:/export rw,vers=3\n\
            72 65 259:3 / /boot rw,relatime - vfat /dev/nvme0n1p1 rw\n";
        // Each device as glibc's `makedev` numbers it, as Python's
        // `os.makedev` gives it: (0, 300), (0, 44), (259, 3), (0, 31), (0, 45).
        for (device, kind) in [
            (1_048_620, Some("nfs4")),
            (44, Some("nfs")),
            (66_307, Some("vfat")),
            (31, Some("zfs")),
            (45, None),
        ] {
            assert_eq!(super::mounted_as(mounts, device), kind, "device {device}");
        }
        assert_eq!(
            super::file_system_of(Path::new("/proc")).as_deref(),
            Some("proc"),
            "this system's mount table does not give `/proc` as `proc` by its device"
        );
    }

    /// A profile whose locks a test tries at each removal a sweep on the
    /// test's own thread makes, and what it found.
    struct Watched {
        /// The profile whose locks are tried.
        profile: PathBuf,
        /// Every path the sweep was about to remove, with each of cargo's
        /// locks on the profile another handle could take then.
        removals: Vec<(PathBuf, Vec<&'static str>)>,
    }

    std::thread_local! {
        /// What the test on this thread watches, where it watches anything:
        /// a thread's own, so a sweep another test runs beside it is not read.
        static WATCHED: std::cell::RefCell<Option<Watched>> =
            const { std::cell::RefCell::new(None) };
    }

    /// Called by [`super::remove`] before it removes `path`. Where the test on
    /// this thread watches a profile, each of cargo's locks on it is tried
    /// from a handle of its own, as a cargo starting then would take it, and
    /// every one taken is written down beside `path` and let go.
    pub(super) fn before_removing(path: &Path) {
        WATCHED.with_borrow_mut(|watched| {
            if let Some(watched) = watched {
                let free = super::CARGO_LOCKS
                    .into_iter()
                    .filter(|lock| {
                        std::fs::File::open(watched.profile.join(lock))
                            .is_ok_and(|file| file.try_lock().is_ok())
                    })
                    .collect();
                watched.removals.push((path.to_path_buf(), free));
            }
        });
    }

    /// The sweep holds all three of cargo's locks on a profile for as long as
    /// it removes anything there, so a cargo that starts after the sweep has
    /// begun waits for it to end rather than building into what it removes:
    /// at each removal — cargo's earlier layout, an earlier run of a build
    /// script, an incremental crate directory, a unit and the package
    /// directory it leaves empty — no lock can be taken beside the sweep.
    #[test]
    fn the_sweep_holds_cargos_locks_for_as_long_as_it_removes() {
        let scratch = Scratch::new("held");
        let root = &scratch.root;
        let target = root.join("target");
        let profile = a_profile_to_sweep(root, &target, "a compiler");
        let unit = a_unit(&profile, "a", "0123456789abcdef", 1);
        let incremental = of_no_unit(&profile);
        let run = profile.join("build").join("b-0123456789abcdef");
        write(&run, &[("output", "an earlier run of a build script")]);
        WATCHED.set(Some(Watched {
            profile: profile.clone(),
            removals: Vec::new(),
        }));
        let swept = sweep(
            &target,
            root,
            "a compiler",
            &BTreeSet::new(),
            SystemTime::now(),
        );
        let watched = WATCHED.take().expect("watched until now");
        swept.expect("the sweep runs");
        let removed: BTreeSet<PathBuf> = watched
            .removals
            .iter()
            .map(|(path, _)| path.clone())
            .collect();
        assert_eq!(
            removed,
            BTreeSet::from([
                profile.join("deps"),
                run,
                incremental,
                unit,
                profile.join("build").join("a"),
            ]),
            "the sweep did not remove what the profile was planted with"
        );
        for (path, free) in &watched.removals {
            assert!(
                free.is_empty(),
                "the sweep removed `{}` while {free:?} could be taken beside it, so a cargo \
                 starting then builds into what it removes",
                path.display()
            );
        }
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
        let at = Directories {
            build: nowhere.clone(),
            target: nowhere.clone(),
        };
        let mut units = BTreeSet::new();
        for unplaced in [nowhere.join("liba.rlib"), nowhere.join("doc/a/index.html")] {
            let refused = placed(&message(&unplaced), &at, &mut units);
            assert!(
                refused.is_err_and(|why| why.contains("nothing is removed")),
                "`{}`, which nothing places, was accepted",
                unplaced.display()
            );
        }
        let unit = nowhere.join("debug/build/a/0123456789abcdef");
        placed(&message(&unit.join("out/liba.rlib")), &at, &mut units)
            .expect("a unit's own output is placed");
        assert_eq!(units, BTreeSet::from([unit]));
    }

    /// This tool asks for a cargo that writes the build directory the census
    /// reads, a unit in a directory of its own: cargo 1.100 or later
    /// (`xtask/Cargo.toml` says why and how it was measured). Under a lower
    /// `rust-version` an earlier cargo builds this tool, runs the whole gate,
    /// and fails it, in this module's fixtures and past them in the census
    /// after the verdict, which places no unit.
    #[test]
    fn this_tool_asks_for_a_cargo_that_writes_the_layout_the_census_reads() {
        let floor: Vec<u32> = env!("CARGO_PKG_RUST_VERSION")
            .split('.')
            .map(|part| part.parse().expect("a rust-version is numbers"))
            .collect();
        assert!(
            floor.as_slice() >= [1, 100].as_slice(),
            "xtask's rust-version is {}, and a cargo before 1.100 writes a build directory the \
             census places nothing in",
            env!("CARGO_PKG_RUST_VERSION")
        );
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

    /// The door notes every cargo it starts, as it was asked, so the census
    /// asks each again: a door that started a cargo without the note would
    /// leave the gate's builds out of the record, and the sweep after every
    /// passing check would remove them.
    #[test]
    fn the_door_notes_every_cargo_it_starts() {
        let directory = Path::new("a directory only the door is asked in");
        let target = Path::new("a target directory only the door is given");
        let _unrun = crate::check::cargo_command(directory, &["build", "-p", "w"], Some(target));
        let asked = Asked {
            directory: directory.to_path_buf(),
            args: ["build", "-p", "w"].map(str::to_owned).to_vec(),
            target: Some(target.to_path_buf()),
        };
        assert!(
            super::ASKED
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .contains(&asked),
            "the door started a cargo it did not note"
        );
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
