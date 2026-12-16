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
    Err(failure_report(
        &output.status,
        &String::from_utf8_lossy(&output.stdout),
        &String::from_utf8_lossy(&output.stderr),
    ))
}

/// How many of a failing test's own lines the report keeps of one that wrote
/// more than both together: its first, and its last, where its panic is.
const TEST_LINES: (usize, usize) = (50, 150);

/// How many of the failing tests' own lines the report keeps in all. The
/// tests past it are still named, in the harness's list of them.
const FAILURES_LINES: usize = 1000;

/// How many lines of anything else cargo wrote the report keeps: its first,
/// where a compiler's first error is, and its last, where cargo says which
/// step failed.
const CARGO_LINES: (usize, usize) = (30, 10);

/// What a cargo that exited with `status` wrote, kept to what identifies the
/// failure, so the gate's verdict below it is not buried.
///
/// **Both of its streams.** A failing `cargo test` writes each failing test's
/// name and its own output — its panic among it — to standard output, in the
/// harness's failures section, and only which binary failed to standard
/// error: the error alone once left CI with no test's name. Of standard
/// output, every failures section, each test's lines whole up to
/// [`TEST_LINES`] and [`FAILURES_LINES`] in all, without the harness's
/// progress; where it has none — a formatting diff, a test binary that
/// died — its first and last lines. Of standard error, its first and last.
fn failure_report(status: &impl std::fmt::Display, stdout: &str, stderr: &str) -> String {
    let out: Vec<&str> = stdout.lines().collect();
    let mut parts = failures_sections(&out);
    if parts.is_empty() {
        parts.push(bounded(trimmed(&out), CARGO_LINES));
    }
    let err: Vec<&str> = stderr.lines().collect();
    parts.push(bounded(trimmed(&err), CARGO_LINES));
    let report = parts
        .into_iter()
        .filter(|part| !part.is_empty())
        .map(|part| part.join("\n"))
        .collect::<Vec<_>>()
        .join("\n\n");
    if report.is_empty() {
        format!("cargo failed, writing nothing ({status})")
    } else {
        report
    }
}

/// Every failures section the test harness wrote among `lines`: from its
/// `failures:` to its `test result:`, each failing test's own lines after its
/// `---- <name> stdout ----`, then the list naming every failing test.
fn failures_sections(lines: &[&str]) -> Vec<Vec<String>> {
    let mut sections = Vec::new();
    let mut at = 0;
    while let Some(start) = lines[at..]
        .iter()
        .position(|line| line.trim_end() == "failures:")
        .map(|found| at + found)
    {
        let end = lines[start..]
            .iter()
            .position(|line| line.starts_with("test result: "))
            .map_or(lines.len(), |found| start + found + 1);
        sections.push(failures_section(&lines[start..end]));
        at = end;
    }
    sections
}

/// One failures section, each test's own lines kept to [`TEST_LINES`] and
/// all of them to [`FAILURES_LINES`].
fn failures_section(lines: &[&str]) -> Vec<String> {
    // The list naming every failing test begins at the section's last
    // `failures:`, past every line a test wrote, which may say anything.
    let list = lines
        .iter()
        .rposition(|line| line.trim_end() == "failures:")
        .filter(|&found| found > 0)
        .unwrap_or(lines.len());
    let starts: Vec<usize> = (0..list)
        .filter(|&at| {
            let line = lines[at].trim_end();
            line.starts_with("---- ") && line.ends_with(" stdout ----")
        })
        .collect();
    let first = starts.first().copied().unwrap_or(list);
    let mut kept: Vec<String> = lines[..first].iter().map(|&line| line.to_owned()).collect();
    let mut spent = 0;
    for (index, &start) in starts.iter().enumerate() {
        let end = starts.get(index + 1).copied().unwrap_or(list);
        let own = bounded(&lines[start..end], TEST_LINES);
        if spent + own.len() > FAILURES_LINES {
            kept.push(format!(
                "[the lines of {} more failing test(s) left out; each is named below]",
                starts.len() - index
            ));
            kept.push(String::new());
            break;
        }
        spent += own.len();
        kept.extend(own);
    }
    kept.extend(lines[list..].iter().map(|&line| line.to_owned()));
    kept
}

/// `lines`, or their first and last as many as `(head, tail)` says, and how
/// many were left out between.
fn bounded(lines: &[&str], (head, tail): (usize, usize)) -> Vec<String> {
    if lines.len() <= head + tail {
        return lines.iter().map(|&line| line.to_owned()).collect();
    }
    let mut kept: Vec<String> = lines[..head].iter().map(|&line| line.to_owned()).collect();
    kept.push(format!("[{} line(s) left out]", lines.len() - head - tail));
    kept.extend(
        lines[lines.len() - tail..]
            .iter()
            .map(|&line| line.to_owned()),
    );
    kept
}

/// `lines` without the blank lines they begin and end with.
fn trimmed<'a>(lines: &'a [&'a str]) -> &'a [&'a str] {
    let start = lines
        .iter()
        .position(|line| !line.trim().is_empty())
        .unwrap_or(lines.len());
    let end = lines
        .iter()
        .rposition(|line| !line.trim().is_empty())
        .map_or(start, |last| last + 1);
    &lines[start..end]
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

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

    /// What a failing binary's test harness wrote to standard output under
    /// `cargo test --quiet`, as it writes it: two of three tests failed.
    const A_FAILING_BINARY: &str = "
running 3 tests
tests::fails_plainly --- FAILED
. 2/3
tests::fails_with_output --- FAILED

failures:

---- tests::fails_plainly stdout ----

thread 'tests::fails_plainly' (469945) panicked at src/main.rs:17:9:
multi
line
panic
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace

---- tests::fails_with_output stdout ----
a line the test printed
a line on its stderr

thread 'tests::fails_with_output' (469946) panicked at src/main.rs:12:9:
assertion `left == right` failed: the two differ
  left: 1
 right: 2


failures:
    tests::fails_plainly
    tests::fails_with_output

test result: FAILED. 1 passed; 2 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s

";

    /// What cargo wrote to standard error when a test of this tool failed in
    /// CI, and nothing else.
    const CARGO_SAID: &str = "\nerror: test failed, to rerun pass `-p xtask --bin xtask`\n";

    /// A failing `cargo test` names each failing test and gives its panic on
    /// standard output, after every binary that passed, and says only which
    /// binary failed on standard error. Reporting standard error alone once
    /// left CI with no test's name. The report carries both, the harness's
    /// failures section whole and cargo's error after it, and not the
    /// harness's progress, which would bury them.
    #[test]
    fn a_failing_test_s_name_and_panic_reach_the_report() {
        let mut stdout = String::new();
        for _ in 0..40 {
            stdout.push_str(
                "\nrunning 12 tests\n............\ntest result: ok. 12 passed; 0 failed; \
                 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n\n",
            );
        }
        stdout.push_str(A_FAILING_BINARY);
        let report = super::failure_report(&"exit status: 101", &stdout, CARGO_SAID);
        for said in [
            "failures:\n\n---- tests::fails_plainly stdout ----\n\n\
             thread 'tests::fails_plainly' (469945) panicked at src/main.rs:17:9:\nmulti\nline\n\
             panic\n",
            "---- tests::fails_with_output stdout ----\na line the test printed\n",
            "thread 'tests::fails_with_output' (469946) panicked at src/main.rs:12:9:\n\
             assertion `left == right` failed: the two differ\n  left: 1\n right: 2\n",
            "\nfailures:\n    tests::fails_plainly\n    tests::fails_with_output\n\n\
             test result: FAILED. 1 passed; 2 failed;",
        ] {
            assert!(
                report.contains(said),
                "the report leaves out {said:?}:\n{report}"
            );
        }
        assert!(
            report.ends_with("\n\nerror: test failed, to rerun pass `-p xtask --bin xtask`"),
            "the report does not end with cargo's error:\n{report}"
        );
        for progress in ["running ", "test result: ok.", "......", "--- FAILED"] {
            assert!(
                !report.contains(progress),
                "the report carries the harness's progress {progress:?}:\n{report}"
            );
        }
    }

    /// A failure cargo wrote to standard error alone — a test that does not
    /// compile — is reported: its first lines, where the compiler's first
    /// error is, and its last, where cargo says what it could not build, with
    /// how many were left out between. And a cargo that failed writing
    /// nothing says so, with how it exited.
    #[test]
    fn a_failure_on_standard_error_alone_is_reported() {
        let (head, tail) = super::CARGO_LINES;
        let first = "error[E0425]: cannot find value `palette` in this scope";
        let last = "error: could not compile `xtask` (bin \"xtask\" test) due to 1 previous error";
        let mut stderr = format!("{first}\n  --> xtask/src/check.rs:68:9\n");
        for line in 0..80 {
            let _ = writeln!(stderr, "   | line {line} of the diagnostic");
        }
        stderr.push_str(last);
        stderr.push('\n');
        let report = super::failure_report(&"exit status: 101", "", &stderr);
        assert!(
            report.starts_with(first) && report.ends_with(last),
            "the report does not carry the compiler's first error and cargo's last:\n{report}"
        );
        let left_out = 83 - head - tail;
        assert!(
            report.contains(&format!("\n[{left_out} line(s) left out]\n")),
            "the report does not say how many lines it left out:\n{report}"
        );
        assert_eq!(
            report.lines().count(),
            head + tail + 1,
            "the report is not bounded:\n{report}"
        );

        assert_eq!(
            super::failure_report(&"exit code: 0xc0000005", "\n", ""),
            "cargo failed, writing nothing (exit code: 0xc0000005)"
        );
    }

    /// Where standard output holds no failures section — a formatting diff, a
    /// test binary that died before its harness could write one — its first
    /// and last lines are reported before standard error's, where the dying
    /// binary said what killed it.
    #[test]
    fn standard_output_without_a_failures_section_is_reported_first_and_last() {
        let diff = "Diff in xtask/src/check.rs:12:\n-use std::path::Path;\n+use std::path::{Path};";
        assert_eq!(
            super::failure_report(&"exit status: 1", &format!("{diff}\n"), ""),
            diff
        );

        let (head, tail) = super::CARGO_LINES;
        let mut stdout = String::new();
        for binary in 0..40 {
            let _ = writeln!(
                stdout,
                "\nrunning 12 tests\n............\ntest result: ok. binary {binary}\n"
            );
        }
        stdout.push_str("\nrunning 3 tests\n..\n");
        let died = "thread 'tests::deep' has overflowed its stack\nfatal runtime error: stack \
                    overflow\nerror: test failed, to rerun pass `-p xtask --bin xtask`\n\n\
                    Caused by:\n  process didn't exit successfully: `xtask.exe --quiet` (exit \
                    code: 0xc00000fd, STATUS_STACK_OVERFLOW)";
        let report = super::failure_report(&"exit status: 101", &stdout, died);
        assert!(
            report.ends_with(&format!("running 3 tests\n..\n\n{died}")),
            "the report does not end with the last test binary's output and cargo's error:\n\
             {report}"
        );
        assert!(
            report.lines().count() <= head + tail + 1 + 1 + died.lines().count(),
            "standard output is not bounded:\n{report}"
        );
    }

    /// A failing test's own lines are reported whole up to [`super::TEST_LINES`];
    /// past that, their first and their last — its panic among those — with how
    /// many were left out between.
    #[test]
    fn a_failing_test_s_own_lines_are_kept_whole_up_to_a_limit() {
        let (head, tail) = super::TEST_LINES;
        // Its own lines: its heading, what it wrote, its panic's two and a
        // blank line.
        for wrote in [head + tail - 4, head + tail + 1000] {
            let mut stdout = String::from("failures:\n\n---- tests::talkative stdout ----\n");
            for line in 0..wrote {
                let _ = writeln!(stdout, "line {line} of what the test wrote");
            }
            stdout.push_str(
                "thread 'tests::talkative' panicked at src/main.rs:1:1:\nwhat went wrong\n\n\
                 failures:\n    tests::talkative\n\ntest result: FAILED. 0 passed; 1 failed; \
                 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n",
            );
            let report = super::failure_report(&"exit status: 101", &stdout, CARGO_SAID);
            let left_out = (wrote + 4).saturating_sub(head + tail);
            // The first line of what it wrote that the report keeps from its
            // end: the panic's two and the blank line are the last three.
            let resumes = if left_out == 0 { 0 } else { wrote - (tail - 3) };
            for line in 0..wrote {
                let kept = line < head - 1 || line >= resumes;
                assert_eq!(
                    report.contains(&format!("\nline {line} of what the test wrote\n")),
                    kept,
                    "of {wrote} lines the test wrote, line {line} is kept: {kept}"
                );
            }
            assert_eq!(
                report.contains(&format!("\n[{left_out} line(s) left out]\n")),
                left_out > 0,
                "of {wrote} lines, {left_out} left out"
            );
            assert!(
                report.contains(
                    "panicked at src/main.rs:1:1:\nwhat went wrong\n\nfailures:\n    \
                     tests::talkative\n"
                ),
                "the report leaves out the panic or the test's name:\n{report}"
            );
        }
    }

    /// Past [`super::FAILURES_LINES`] of failing tests' own lines, the rest of
    /// the failing tests' lines are left out, and said to be; and every
    /// failing test is still named, in the harness's list after them.
    #[test]
    fn every_failing_test_is_named_past_the_lines_the_report_keeps() {
        // Fifty lines of each test's own: its heading, what it wrote, its
        // panic and a blank line.
        let names: Vec<String> = (0..40).map(|n| format!("tests::failing_{n:02}")).collect();
        let mut stdout = String::from("failures:\n\n");
        for name in &names {
            let _ = writeln!(stdout, "---- {name} stdout ----");
            for line in 0..47 {
                let _ = writeln!(stdout, "line {line} of what {name} wrote");
            }
            let _ = writeln!(stdout, "thread '{name}' panicked at src/main.rs:1:1:\n");
        }
        stdout.push_str("failures:\n");
        for name in &names {
            let _ = writeln!(stdout, "    {name}");
        }
        stdout.push_str("\ntest result: FAILED. 0 passed; 40 failed; 0 ignored; 0 measured\n");
        let report = super::failure_report(&"exit status: 101", &stdout, CARGO_SAID);
        let shown = super::FAILURES_LINES / 50;
        for (index, name) in names.iter().enumerate() {
            assert!(
                report.contains(&format!("\n    {name}\n")),
                "the report does not name {name}"
            );
            assert_eq!(
                report.contains(&format!("thread '{name}' panicked")),
                index < shown,
                "the {index}th failing test's lines kept: {}",
                index < shown
            );
        }
        assert!(
            report.contains(&format!(
                "\n[the lines of {} more failing test(s) left out; each is named below]\n",
                names.len() - shown
            )),
            "the report does not say it left failing tests' lines out:\n{report}"
        );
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

    /// Every crate this workspace depends on but its own has a row in the
    /// table under "Dependencies" in `AGENTS.md`, which says why it is there,
    /// and every row is of a crate the workspace depends on: that table is the
    /// record of each dependency, and adding to it is the conversation with
    /// the developer (`NOCTUA.md §2.3`). And every member asks for each of its
    /// dependencies of `[workspace.dependencies]`, so none is past the table.
    /// This found `same-file`, added for the sweep with no row.
    #[test]
    fn every_dependency_has_a_row_in_agents_md_and_every_row_a_dependency() {
        use std::collections::BTreeSet;
        let root = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/.."));
        let manifest = |path: &std::path::Path| -> toml::Table {
            std::fs::read_to_string(path)
                .expect("a manifest")
                .parse()
                .expect("a manifest cargo reads")
        };
        let workspace = manifest(&root.join("Cargo.toml"));
        let workspace = workspace
            .get("workspace")
            .and_then(toml::Value::as_table)
            .expect("the workspace's table");
        let depended: BTreeSet<&str> = workspace
            .get("dependencies")
            .and_then(toml::Value::as_table)
            .expect("`[workspace.dependencies]`")
            .iter()
            .filter(|(_, how)| how.get("path").is_none())
            .map(|(name, _)| name.as_str())
            .collect();
        assert!(
            depended.len() >= 10,
            "{depended:?} read as the workspace's dependencies, which are not this workspace's"
        );

        let mut members = Vec::new();
        for pattern in workspace
            .get("members")
            .and_then(toml::Value::as_array)
            .expect("the workspace's members")
        {
            let pattern = pattern.as_str().expect("a member's path");
            match pattern.strip_suffix("/*") {
                Some(parent) => members.extend(
                    std::fs::read_dir(root.join(parent))
                        .expect("the members' directory")
                        .map(|entry| entry.expect("listed").path())
                        .filter(|member| member.join("Cargo.toml").is_file()),
                ),
                None => members.push(root.join(pattern)),
            }
        }
        assert!(
            members.len() >= 10,
            "{members:?} read as the workspace's members, which are not this workspace's"
        );
        let mut past = Vec::new();
        for member in &members {
            let its = manifest(&member.join("Cargo.toml"));
            let targets = its
                .get("target")
                .and_then(toml::Value::as_table)
                .into_iter()
                .flatten()
                .filter_map(|(cfg, kinds)| Some((format!("target.'{cfg}'."), kinds.as_table()?)));
            for (under, kinds) in std::iter::once((String::new(), &its)).chain(targets) {
                for kind in ["dependencies", "dev-dependencies", "build-dependencies"] {
                    for (name, how) in kinds
                        .get(kind)
                        .and_then(toml::Value::as_table)
                        .into_iter()
                        .flatten()
                    {
                        if how.get("workspace").and_then(toml::Value::as_bool) != Some(true) {
                            past.push(format!(
                                "{}: `{name}` in [{under}{kind}]",
                                member.strip_prefix(root).unwrap_or(member).display()
                            ));
                        }
                    }
                }
            }
        }
        assert!(
            past.is_empty(),
            "a member asks for a dependency past `[workspace.dependencies]`, so past the table in \
             AGENTS.md: {past:?}"
        );

        let agents = std::fs::read_to_string(root.join("AGENTS.md")).expect("AGENTS.md");
        let section = agents
            .split("\n## Dependencies\n")
            .nth(1)
            .expect("AGENTS.md has a section \"Dependencies\"");
        let section = section.split("\n## ").next().unwrap_or_default();
        // A row's first cell names its crates, each between backticks.
        let recorded: BTreeSet<&str> = section
            .lines()
            .filter_map(|row| row.strip_prefix('|')?.split('|').next())
            .flat_map(|cell| cell.split('`').skip(1).step_by(2))
            .collect();
        let unrecorded: Vec<&&str> = depended.difference(&recorded).collect();
        assert!(
            unrecorded.is_empty(),
            "AGENTS.md says nowhere why the workspace depends on {unrecorded:?}: add a row to its \
             table under \"Dependencies\", after the conversation `NOCTUA.md §2.3` asks for"
        );
        let unused: Vec<&&str> = recorded.difference(&depended).collect();
        assert!(
            unused.is_empty(),
            "AGENTS.md records why the workspace depends on {unused:?}, and it does not"
        );
    }
}
