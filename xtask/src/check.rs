//! `cargo xtask check` — the single gate.
//!
//! Everything CI runs, in the order that fails fastest on the most likely
//! mistake. A spec that does not parse should say so before waiting on a
//! clippy pass.

use std::path::Path;
use std::process::Command;

use crate::{build, ui};

/// Where in the target directory the example consumer builds: a directory of
/// its own, since the consumer is a workspace of its own. `examples/README.md`
/// gives the command that builds it there.
const CONSUMER_BUILDS_IN: &str = "examples";

/// Runs every gate.
///
/// # Errors
///
/// The first stage that fails, with what to do about it.
pub(crate) fn run(root: &Path, spec_path: &Path, colors_only: bool) -> Result<(), String> {
    gate(
        colors_only,
        || colors(root, spec_path),
        |failures| workspace(root, failures),
        || crate::sweep::after_a_passing_check(root),
    )
}

/// The gate's stages in its order: `colors`, then `workspace` unless the run
/// is a `part` of the gate — `--colors-only` — then the [`verdict`], which
/// sweeps after a whole run that passed.
///
/// **One flag decides both what runs and whether the build directory is
/// swept**, here and nowhere else, so no run sweeps after writing down only a
/// part of the gate's builds.
///
/// # Errors
///
/// What `colors` could not read, or what the verdict returns.
fn gate(
    part: bool,
    colors: impl FnOnce() -> Result<Vec<String>, String>,
    workspace: impl FnOnce(&mut Vec<String>),
    sweep: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let mut failures = colors()?;
    if !part {
        workspace(&mut failures);
    }
    verdict(&failures, part, sweep)
}

/// The gates over the colour system, which `--colors-only` runs alone: the
/// specification, the quality gates and the generated output.
///
/// # Errors
///
/// Only when the spec or `system/` cannot be read. A gate that fails is a
/// returned failure, so the remaining gates still run.
fn colors(root: &Path, spec_path: &Path) -> Result<Vec<String>, String> {
    let mut failures: Vec<String> = Vec::new();

    ui::heading("specification");
    // Deliberately `palette`, not `run`: `check` must never write system/ before
    // comparing against it, or the hand-edit guard checks nothing.
    let palette = build::palette(root, spec_path)?;

    ui::gap();
    ui::heading("quality gates");
    failures.extend(gates(root, &palette));

    ui::gap();
    ui::heading("generated output");
    failures.extend(generated_output(root, spec_path, &palette)?);

    Ok(failures)
}

/// The gates over the whole workspace, which `--colors-only` does not run:
/// formatting, lints and tests.
fn workspace(root: &Path, failures: &mut Vec<String>) {
    ui::gap();
    ui::heading("workspace");
    for (label, args) in [
        ("formatting", vec!["fmt", "--all", "--check"]),
        (
            "lints",
            vec![
                "clippy",
                "--workspace",
                "--all-targets",
                "--",
                "-D",
                "warnings",
            ],
        ),
        ("tests", vec!["test", "--workspace", "--quiet"]),
    ] {
        match cargo(root, &args) {
            Ok(()) => ui::ok(label),
            Err(error) => {
                ui::failure(&format!("{label}:\n{error}"));
                failures.push(label.to_owned());
            }
        }
    }
}

/// The verdict on a run of the gate that found `failures`, and after a whole
/// one that passed, `sweep`: the build directory kept to what the run's
/// builds use (`xtask/src/sweep.rs`).
///
/// **After the verdict**, so a run that failed removes nothing a fix would
/// build again. **Never after a `part` of the gate** — `--colors-only` —
/// which would write down a part of its builds and remove the rest.
///
/// # Errors
///
/// Returns what failed, or that the run passed and why the build directory
/// was not swept.
fn verdict(
    failures: &[String],
    part: bool,
    sweep: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    ui::gap();
    if !failures.is_empty() {
        return Err(format!("check failed: {}", failures.join(", ")));
    }
    ui::heading("check passed");
    if !part {
        sweep()
            .map_err(|why| format!("check passed, and the build directory was not swept: {why}"))?;
    }
    Ok(())
}

/// Runs cargo in `directory`, returning its output on failure.
fn cargo(directory: &Path, args: &[&str]) -> Result<(), String> {
    run_cargo(directory, args, None)
}

/// The same, with an explicit target directory.
fn cargo_with_target(directory: &Path, args: &[&str], target: &Path) -> Result<(), String> {
    run_cargo(directory, args, Some(target))
}

/// Every quality gate, reported together.
///
/// Collected rather than short-circuited: a gate that stops at the first
/// problem turns one bad build into five.
fn gates(root: &Path, palette: &noctua_engine::Palette) -> Vec<String> {
    let palette_report = noctua_check::run(palette);
    let source_report = noctua_check::source::check(root);
    let palette_checks = palette_report.checked;
    let source_lines = source_report.checked;

    // Read rather than regenerated: the point is to check what shipped.
    let sheets = noctua_check::references::read_stylesheets(&root.join("system/css"));
    let reference_report = noctua_check::references::check(root, sheets.iter().map(String::as_str));
    let reference_lines = reference_report.checked;

    let mut report = palette_report;
    report.absorb(source_report);
    report.absorb(reference_report);

    for finding in report.warnings() {
        ui::warn(&finding.to_string());
    }
    for finding in report.notes() {
        ui::note(&finding.to_string());
    }

    if report.failures().is_empty() {
        ui::ok(&format!(
            "{palette_checks} palette checks, {source_lines} lines of source, \
             {reference_lines} lines of consumers, {} warning(s), {} note(s)",
            report.warnings().len(),
            report.notes().len()
        ));
        return Vec::new();
    }

    for finding in report.failures() {
        ui::failure(&finding.to_string());
    }
    vec![format!(
        "{} quality gate failure(s)",
        report.failures().len()
    )]
}

/// That `system/` is in sync, and that what it contains actually works.
///
/// # Errors
///
/// Only when the spec or `system/` cannot be read. A file being out of sync is
/// a returned failure, not an error, so the remaining checks still run.
fn generated_output(
    root: &Path,
    spec_path: &Path,
    palette: &noctua_engine::Palette,
) -> Result<Vec<String>, String> {
    let mut failures = Vec::new();

    let relative = build::relative_to(root, spec_path);
    let spec_text = std::fs::read_to_string(spec_path)
        .map_err(|error| format!("could not read {relative}: {error}"))?;
    let drift = noctua_emit::output::check(&root.join("system"), palette, &relative, &spec_text)
        .map_err(|error| format!("could not read system/: {error}"))?;

    if drift.is_empty() {
        ui::ok("system/ matches the specification");
    } else {
        for item in &drift {
            ui::failure(&item.to_string());
        }
        ui::detail(
            "if you meant this, run `cargo xtask build --system`; \
             if you did not, a generated file was edited by hand",
        );
        failures.push(format!("{} generated file(s) out of sync", drift.len()));
    }

    // The generated Rust crate is a deliverable, and a deliverable that does
    // not compile is not one. Cheap to check and it has caught a real manifest
    // mistake before.
    //
    // Built into the workspace's own target directory rather than inside
    // system/. Otherwise compiling leaves artifacts among the generated files,
    // and the determinism check — which diffs two builds of system/ — starts
    // comparing incremental-compilation fingerprints. Inside the directory
    // cargo names, wherever `CARGO_TARGET_DIR` moves it, so the sweep after a
    // pass reaches its earlier generations.
    let target = crate::sweep::target_directory(root)?;
    match cargo_with_target(
        &root.join("system/rust"),
        &["build", "--quiet"],
        &target.join("generated-crate"),
    ) {
        Ok(()) => ui::ok("the generated Rust crate compiles"),
        Err(error) => {
            ui::failure(&error);
            failures.push("the generated Rust crate does not compile".to_owned());
        }
    }

    // The example consumer, run rather than merely compiled: it asserts the
    // neutral ramp is monotone, so running it tests the output and not only
    // the manifest. It sits outside the workspace on purpose — a sibling
    // project is not a member of this one — which is exactly why the
    // workspace `cargo test` would never reach it.
    let example = root.join("examples/consumer-rust");
    if example.is_dir() {
        match cargo_with_target(
            &example,
            &["run", "--quiet"],
            &target.join(CONSUMER_BUILDS_IN),
        ) {
            Ok(()) => ui::ok("the example consumer builds and runs against system/rust"),
            Err(error) => {
                ui::failure(&error);
                failures.push("the example consumer does not build against system/rust".to_owned());
            }
        }
    }

    // The npm package's claims about system/, checked in Rust so this fires on a
    // machine with only rustup. `npm pack --dry-run` in CI is the authority;
    // this is what catches the mistake before it is pushed.
    //
    // The version compared against comes off the palette — the colour system's,
    // read from the spec on this run. Not `env!("CARGO_PKG_VERSION")`, which is
    // the compiler's and is baked in at compile time; that made a stale binary
    // check a stale number, which is the failure mode this whole check exists
    // to prevent.
    failures.extend(crate::packaging::check(root, &palette.identity.version)?);

    Ok(failures)
}

/// Every cargo this tool starts: in `directory`, given `target` as its build
/// directory where one is given.
///
/// **Noted, so the sweep after a passing check can ask each again for what it
/// built** (`xtask/src/sweep.rs`). A cargo this tool starts any other way
/// builds units the sweep removes, and builds them again at every run.
pub(crate) fn cargo_command(directory: &Path, args: &[&str], target: Option<&Path>) -> Command {
    crate::sweep::note(directory, args, target);
    unnoted(directory, args, target)
}

/// The same cargo, not noted: the census's own, which asks a build again.
pub(crate) fn unnoted(directory: &Path, args: &[&str], target: Option<&Path>) -> Command {
    let mut command = Command::new(env!("CARGO"));
    command.args(args).current_dir(directory);
    if let Some(target) = target {
        command.env("CARGO_TARGET_DIR", target);
    }
    command
}

fn run_cargo(directory: &Path, args: &[&str], target: Option<&Path>) -> Result<(), String> {
    let output = cargo_command(directory, args, target)
        .output()
        .map_err(|error| format!("could not run cargo: {error}"))?;

    if output.status.success() {
        return Ok(());
    }

    let mut message = String::from_utf8_lossy(&output.stderr).into_owned();
    if message.trim().is_empty() {
        message = String::from_utf8_lossy(&output.stdout).into_owned();
    }
    // Enough to identify the problem without burying the summary.
    Err(message.lines().take(30).collect::<Vec<_>>().join("\n"))
}

#[cfg(test)]
mod tests {
    fn shipped_palette() -> noctua_engine::Palette {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../specs/noctua.toml");
        noctua_engine::build(&noctua_spec::load(path).expect("valid")).expect("builds")
    }

    /// The two independent readings of the semantic contract — the emitter's,
    /// which decides what ships, and the gate's, which decides what is checked
    /// — must resolve every token to the same step.
    ///
    /// They are written separately on purpose: a gate that imported the
    /// emitter's view would agree with it by construction, and a bug in that
    /// view would pass its own check. Independence nobody compares is just
    /// drift, so this is where they are compared.
    #[test]
    fn the_gate_and_the_emitter_resolve_every_token_alike() {
        let palette = shipped_palette();
        for theme in &palette.themes {
            for mode in &theme.modes {
                let emitted: Vec<(String, String)> = noctua_emit::tokens::semantic_tokens(mode)
                    .into_iter()
                    .map(|alias| (alias.name, alias.target))
                    .collect();
                let gated: Vec<(String, String)> = noctua_check::contrast::semantic_view(mode)
                    .into_iter()
                    .map(|(name, (family, role))| (name, format!("{family}-{role}")))
                    .collect();

                assert_eq!(
                    emitted,
                    gated,
                    "{}/{}: the emitter and the gate disagree about the contract",
                    theme.name,
                    mode.mode.id()
                );
            }
        }
    }

    /// The docs-site literal check and the source gate scan the same files.
    /// They are separate because `noctua-docs` does not depend on the gates,
    /// which means their rules can diverge — and a rule that is stricter in
    /// one than the other fails a file that the other says is fine.
    #[test]
    fn both_literal_checks_use_the_same_marker() {
        assert_eq!(noctua_check::source::ALLOW_MARKER, "allow-literal:");
    }

    /// The documentation site renders the contrast matrix from a table of its
    /// own, because `noctua-docs` reads `system/` and never depends on the
    /// gates. That independence is deliberate, and it means the two tables
    /// can drift — so they are compared here, in the one crate that can see
    /// both.
    ///
    /// The drift this catches is not cosmetic. The site once showed a soft
    /// pair with the same cross as a hard failure, which told a reader the
    /// palette was broken while `cargo xtask check` said it shipped.
    #[test]
    fn the_site_and_the_gate_agree_on_every_pair() {
        use noctua_check::Severity;

        let palette = shipped_palette();
        let gated_pairs = noctua_check::contrast::pairs(&palette.themes[0].modes[0]);

        for (fg, bg, minimum, severity) in noctua_docs::sections::contrast_pairs() {
            let gated = gated_pairs
                .iter()
                .find(|p| p.foreground == fg && p.background == bg)
                .unwrap_or_else(|| {
                    panic!("the site shows `{fg}` on `{bg}`, which the compiler does not gate")
                });

            assert!(
                (gated.minimum - minimum).abs() < f64::EPSILON,
                "`{fg}` on `{bg}`: the site says {minimum} Lc, the gate says {}",
                gated.minimum
            );

            let expected = match gated.severity {
                Severity::Fail => "fail",
                Severity::Warn => "warn",
                Severity::Note => "note",
            };
            assert_eq!(
                severity, expected,
                "`{fg}` on `{bg}`: the site calls it `{severity}`, the gate calls it `{expected}`"
            );
        }
    }

    /// The function a line of Rust begins, where it begins one.
    fn function_begun(line: &str) -> Option<&str> {
        let mut rest = line.trim_start();
        for qualifier in [
            "pub(crate) ",
            "pub(super) ",
            "pub ",
            "const ",
            "async ",
            "unsafe ",
        ] {
            rest = rest.strip_prefix(qualifier).unwrap_or(rest);
        }
        rest.strip_prefix("fn ")?.split(['(', '<']).next()
    }

    /// Every cargo this tool starts goes through the door, which notes it for
    /// the sweep. Outside the tests, no source of this tool names cargo's
    /// program, or the variable cargo sets to it, but `unnoted`; and nothing
    /// calls `unnoted` but the door and the census, which asks again what the
    /// door noted. A step that started its cargo any other way would build
    /// what no record names, and the sweep after every passing check would
    /// remove it.
    #[test]
    fn every_cargo_this_tool_starts_goes_through_the_door() {
        // Each spelling, and the functions it may stand in, by file.
        let by_name: &[(&str, &str)] = &[("check.rs", "unnoted")];
        let rules: [(&str, &[(&str, &str)]); 3] = [
            (
                "unnoted",
                &[
                    ("check.rs", "unnoted"),
                    ("check.rs", "cargo_command"),
                    ("sweep.rs", "census"),
                    ("sweep.rs", "where_asked"),
                ],
            ),
            ("\"cargo\"", by_name),
            ("\"CARGO\"", by_name),
        ];
        let mut waiting = vec![std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/src"
        ))];
        let mut read = 0_usize;
        let mut past = Vec::new();
        while let Some(next) = waiting.pop() {
            if next.is_dir() {
                waiting.extend(
                    std::fs::read_dir(&next)
                        .expect("the tool's sources")
                        .map(|entry| entry.expect("listed").path()),
                );
                continue;
            }
            if next.extension().is_none_or(|kind| kind != "rs") {
                continue;
            }
            let file = next
                .file_name()
                .and_then(std::ffi::OsStr::to_str)
                .expect("a source's name");
            let text = std::fs::read_to_string(&next).expect("a source");
            let code = text
                .split("\n#[cfg(test)]\nmod tests {")
                .next()
                .unwrap_or_default();
            let mut within = "";
            for (number, line) in code.lines().enumerate() {
                if line.trim_start().starts_with("//") {
                    continue;
                }
                if let Some(named) = function_begun(line) {
                    within = named;
                }
                for (spelled, allowed) in rules {
                    if line.contains(spelled) && !allowed.contains(&(file, within)) {
                        past.push(format!("{file}:{}: `{spelled}` in `{within}`", number + 1));
                    }
                }
            }
            read += 1;
        }
        assert!(read >= 10, "{read} source(s) read, which is not this tool");
        assert!(
            past.is_empty(),
            "a cargo started past the door builds what the sweep removes after every pass:\n{}",
            past.join("\n")
        );
    }

    /// Only a whole run of the gate that passed sweeps the build directory:
    /// not a part of it — `--colors-only` — which would write down a part of
    /// its builds and remove the rest, and not one that failed, which would
    /// remove what a fix builds again. And a sweep that refuses fails the run
    /// that passed.
    #[test]
    fn only_a_whole_gate_that_passed_sweeps() {
        let failed = ["tests".to_owned()];
        let cases: [(&[String], bool, bool); 4] = [
            (&[], false, true),
            (&[], true, false),
            (&failed, false, false),
            (&failed, true, false),
        ];
        for (failures, part, sweeps) in cases {
            let mut swept = false;
            let verdict = super::verdict(failures, part, || {
                swept = true;
                Ok(())
            });
            assert_eq!(
                (swept, verdict.is_ok()),
                (sweeps, failures.is_empty()),
                "a run that found {failures:?}, of a part of the gate: {part}"
            );
        }
        let refused = super::verdict(&[], false, || Err("a refusal".to_owned()));
        assert!(
            refused.is_err_and(|why| why.contains("a refusal")),
            "a sweep that refused passed the run"
        );
    }

    /// The flag that leaves the workspace's gates out of a run is the one
    /// that keeps the sweep from it: a part of the gate — `--colors-only` —
    /// runs the colour system's gates alone and sweeps nothing, whatever they
    /// found, where it would otherwise write down only its own builds and
    /// remove the rest; a whole run runs both and sweeps where both passed;
    /// and gates that could not read the spec stop the run there.
    #[test]
    fn a_part_of_the_gate_runs_that_part_and_sweeps_nothing() {
        // A whole run or a part, the stage that fails ("unread": the colour
        // system's could not read the spec), the stages that ran, and whether
        // the run passed.
        let cases: [(bool, Option<&str>, &[&str], bool); 8] = [
            (false, None, &["colors", "workspace", "sweep"], true),
            (false, Some("colors"), &["colors", "workspace"], false),
            (false, Some("workspace"), &["colors", "workspace"], false),
            (false, Some("unread"), &["colors"], false),
            (true, None, &["colors"], true),
            (true, Some("colors"), &["colors"], false),
            (true, Some("workspace"), &["colors"], true),
            (true, Some("unread"), &["colors"], false),
        ];
        for (part, failing, expected, passes) in cases {
            let ran = std::cell::RefCell::new(Vec::new());
            let stage = |name: &'static str| {
                ran.borrow_mut().push(name);
                if failing == Some(name) {
                    vec![format!("{name} failed")]
                } else {
                    Vec::new()
                }
            };
            let verdict = super::gate(
                part,
                || {
                    let found = stage("colors");
                    if failing == Some("unread") {
                        Err("the spec could not be read".to_owned())
                    } else {
                        Ok(found)
                    }
                },
                |failures| failures.extend(stage("workspace")),
                || {
                    ran.borrow_mut().push("sweep");
                    Ok(())
                },
            );
            assert_eq!(
                (ran.take().as_slice(), verdict.is_ok()),
                (expected, passes),
                "a run of a part of the gate: {part}, where {failing:?} fails"
            );
        }
    }

    /// Every directory a test in this repository writes in is a scratch of
    /// `crates/noctua-scratch`: no Rust source but that crate's names the
    /// system's temporary directory or cargo's own for tests. A directory made
    /// there any other way stays behind for every run that fails or is
    /// stopped, and one named by its process's id is never found again.
    #[test]
    fn every_directory_a_test_writes_in_is_a_scratch() {
        let root = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/.."));
        let door = root.join("crates/noctua-scratch/src/lib.rs");
        // Spelled in two halves, so this test does not name them itself.
        let spellings = [concat!("temp", "_dir("), concat!("CARGO_TARGET", "_TMPDIR")];
        let mut waiting = vec![root.to_path_buf()];
        let mut read = 0_usize;
        let mut past = Vec::new();
        while let Some(next) = waiting.pop() {
            let name = next
                .file_name()
                .and_then(std::ffi::OsStr::to_str)
                .unwrap_or_default();
            if next.is_dir() {
                if !(name.starts_with('.') || name == "target" || name == "node_modules") {
                    waiting.extend(
                        std::fs::read_dir(&next)
                            .expect("the repository")
                            .map(|entry| entry.expect("listed").path()),
                    );
                }
                continue;
            }
            if next.extension().is_none_or(|kind| kind != "rs") || next == door {
                continue;
            }
            let text = std::fs::read_to_string(&next).expect("a source");
            for (number, line) in text.lines().enumerate() {
                for spelled in spellings {
                    if line.contains(spelled) {
                        past.push(format!(
                            "{}:{}: `{spelled}`",
                            next.strip_prefix(root).unwrap_or(&next).display(),
                            number + 1
                        ));
                    }
                }
            }
            read += 1;
        }
        assert!(
            read >= 40,
            "{read} source(s) read, which is not this repository"
        );
        assert!(
            past.is_empty(),
            "a directory made past `noctua_scratch::Scratch` outlives every run that fails or is \
             stopped:\n{}",
            past.join("\n")
        );
    }

    /// The command `examples/README.md` gives for the Rust consumer builds it
    /// where `check` does: in [`super::CONSUMER_BUILDS_IN`] in the target
    /// directory, wherever `CARGO_TARGET_DIR` puts that. A build anywhere else
    /// is in no directory a record names, and nothing would ever sweep it.
    #[cfg(unix)]
    #[test]
    fn the_readme_builds_the_consumer_where_the_gate_does() {
        let readme = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../examples/README.md"
        ))
        .expect("the examples' README");
        let command = readme
            .lines()
            .find(|line| line.starts_with("cargo run --manifest-path examples/consumer-rust/"))
            .expect("the README gives the command that runs the Rust consumer");
        // A shell reads the command as a reader's does, and says what follows
        // `--target-dir` in it.
        let script = format!(
            "set -- {command}\n\
             while [ \"$#\" -gt 1 ] && [ \"$1\" != --target-dir ]; do shift; done\n\
             printf '%s' \"$2\""
        );
        let elsewhere = std::path::Path::new("/a target directory elsewhere");
        for (moved, expected) in [
            (Some(elsewhere), elsewhere.join(super::CONSUMER_BUILDS_IN)),
            (
                None,
                std::path::Path::new("target").join(super::CONSUMER_BUILDS_IN),
            ),
        ] {
            let mut shell = std::process::Command::new("sh");
            shell.arg("-c").arg(&script).env_remove("CARGO_TARGET_DIR");
            if let Some(moved) = moved {
                shell.env("CARGO_TARGET_DIR", moved);
            }
            let output = shell.output().expect("sh runs");
            assert!(output.status.success(), "sh could not read `{command}`");
            assert_eq!(
                std::path::Path::new(&*String::from_utf8_lossy(&output.stdout)),
                expected,
                "with CARGO_TARGET_DIR at {moved:?}, `{command}` builds the consumer where `check` \
                 does not, and nothing sweeps it"
            );
        }
    }
}
