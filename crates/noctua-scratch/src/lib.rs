//! A directory of a test's own under the system's temporary one, taken away
//! however the test ends: **the one way a test in this repository makes
//! one.** A test in `xtask` fails on a `temp_dir()` anywhere else.
//!
//! **Taken away when its test ends, passed, failed or panicked.** A
//! [`Scratch`] removes its directory when it is dropped, and a failing
//! assertion unwinds through that drop. A directory removed only at the end
//! of a test that passed stays behind for every run that failed, and one
//! named by its process's id is never found again.
//!
//! **What a stopped run left is taken by the next.** A run stopped by a
//! signal — a timeout, a person's `^C` — drops nothing. So a scratch is at
//! the same path in every run, under the name its test gives it, in a
//! directory of this user's own, and beside it is a lock its run holds until
//! the scratch is gone, which the system lets go of with its process. The
//! next scratch of that name takes the lock and removes what is there, and
//! the first scratch of every process removes each scratch, under any name,
//! whose lock nobody holds. A scratch a running test writes in is never
//! removed: its lock is held, so the same test run beside it — another
//! checkout's suite — waits for it, and another process's first scratch
//! passes it by.
//!
//! **The locks stay**, empty, one for each name a test has given a scratch.
//! A lock removed while another run waits on it would hand that run a lock
//! nobody else takes again, and two runs would write in one scratch.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Where every scratch is, under the system's temporary directory, followed
/// by the user's id where the system has one.
const SCRATCHES: &str = "noctua-colors-scratch";

/// What the lock beside a scratch is named: the scratch's name, and this.
const LOCK: &str = ".lock";

/// A directory of a test's own in this user's directory of scratches,
/// removed when this is dropped.
#[derive(Debug)]
pub struct Scratch {
    /// The directory the test writes in.
    path: PathBuf,
    /// The lock on it, held until it is removed, so the same test run beside
    /// this one waits rather than removing it from under this one, and no
    /// other process's first scratch removes it.
    _held: File,
}

impl Scratch {
    /// The scratch `what`, made new and empty, at the same path in every
    /// run: **one a stopped run left is removed here**, and one the same test
    /// run beside this one holds is waited for.
    ///
    /// # Panics
    ///
    /// Where `what` is not one plain name, or where the directory of
    /// scratches, the lock or the scratch cannot be made: a test that cannot
    /// have its scratch has nothing to run in.
    #[must_use]
    pub fn new(what: &str) -> Self {
        assert!(plain(what), "`{what}` is not one plain name for a scratch");
        let all = scratches();
        let held = lock(all, what)
            .unwrap_or_else(|error| panic!("the lock of `{what}` could not be made: {error}"));
        held.lock()
            .unwrap_or_else(|error| panic!("the lock of `{what}` could not be taken: {error}"));
        let path = all.join(what);
        match std::fs::remove_dir_all(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => panic!("`{}` could not be removed: {error}", path.display()),
        }
        std::fs::create_dir(&path)
            .unwrap_or_else(|error| panic!("`{}` could not be made: {error}", path.display()));
        Self { path, _held: held }
    }

    /// The directory.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for Scratch {
    /// Removes the directory, and only then lets go of its lock, a field
    /// dropped after this returns: let go of first, the same test waiting on
    /// it would make its scratch while the removal went on, and the removal
    /// would take it.
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// Whether `what` names one directory in the directory of scratches and not
/// a lock: one component, with nothing a system reads as a separator, a
/// drive or a step up.
fn plain(what: &str) -> bool {
    !what.is_empty()
        && what != "."
        && what != ".."
        && !what.ends_with(LOCK)
        && !what.contains(['/', '\\', ':', '\0'])
}

/// The lock of the scratch `what` in `all`, made where it is not there.
fn lock(all: &Path, what: &str) -> std::io::Result<File> {
    std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(all.join(format!("{what}{LOCK}")))
}

/// The directory every scratch is in, made once in a process, which first
/// removes what stopped runs left there ([`swept`]).
fn scratches() -> &'static Path {
    static ALL: OnceLock<PathBuf> = OnceLock::new();
    ALL.get_or_init(|| {
        let all = scratches_in(&std::env::temp_dir()).unwrap_or_else(|why| panic!("{why}"));
        swept(&all);
        all
    })
}

/// Removes every scratch in `all` whose lock nobody holds — what a run
/// stopped by a signal left, under any name — and answers how many.
///
/// **Each under its lock, taken without waiting**: a scratch a running test
/// writes in holds it and is passed by, and one whose lock is taken here is
/// removed before the lock is let go of, so the same test starting now waits
/// and then finds nothing there.
fn swept(all: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(all) else {
        return 0;
    };
    let mut removed = 0_usize;
    for entry in entries.filter_map(Result::ok) {
        let Ok(what) = entry.file_name().into_string() else {
            continue;
        };
        // Not through a link: only a directory a scratch made is removed.
        if !plain(&what) || !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        let Ok(held) = lock(all, &what) else {
            continue;
        };
        if held.try_lock().is_ok() && std::fs::remove_dir_all(entry.path()).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// The directory of this user's own that every scratch is in, under `temp`,
/// made where it is not there.
///
/// **This user's, and nobody else's.** The temporary directory is one for
/// every user where it is `/tmp`, as on Linux: under one name for all, the
/// first user to run a suite would own it and every other user's run would
/// fail, and one who made that name first — a link to a directory of the
/// user's — would decide what a run removes. So the name carries the user's
/// id, the directory is made for its owner alone, and one already there is
/// refused unless it is a directory, not a link, that only its owner may
/// enter, and its owner is this user.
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

/// The directory every scratch is in, under `temp`: Windows gives each user
/// a temporary directory of its own, which no other user enters.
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

/// The user this run is: the owner of a file it makes in `temp`, under a name
/// no other run makes, and removes.
///
/// # Errors
///
/// Returns why the file could not be made, read or removed.
#[cfg(unix)]
fn this_user(temp: &Path) -> Result<u32, String> {
    use std::os::unix::fs::MetadataExt as _;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::SystemTime::UNIX_EPOCH)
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
    if metadata.is_dir() && metadata.uid() == user && metadata.permissions().mode() & 0o777 == 0o700
    {
        Ok(())
    } else {
        Err(format!(
            "`{}` is not a directory of this user's own that only its owner may enter, so no \
             test writes in it: remove it",
            all.display()
        ))
    }
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use super::{SCRATCHES, its_own, scratches_in, this_user};
    use super::{Scratch, lock, plain, scratches, swept};
    use std::fs::TryLockError;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    /// The path of this crate's test `name`, as `--exact` takes it.
    fn this_test(name: &str) -> String {
        format!(
            "{}::{name}",
            module_path!()
                .split_once("::")
                .map_or(module_path!(), |(_, path)| path)
        )
    }

    /// Runs this crate's test `name` again in a process of its own, with
    /// `variable` set, and answers what it printed after `said`: the test
    /// sees the variable, makes what it is asked to and ends its process
    /// with code 3, as a signal ends one, dropping nothing.
    fn stopped(name: &str, variable: &str, said: &str) -> PathBuf {
        let stopped =
            std::process::Command::new(std::env::current_exe().expect("this test's binary"))
                .args([
                    this_test(name).as_str(),
                    "--exact",
                    "--nocapture",
                    "--test-threads=1",
                ])
                .env(variable, "1")
                .output()
                .expect("this test's binary runs");
        assert_eq!(
            stopped.status.code(),
            Some(3),
            "the run to be stopped did not end where it was stopped: {}",
            String::from_utf8_lossy(&stopped.stderr)
        );
        String::from_utf8_lossy(&stopped.stdout)
            .lines()
            .find_map(|line| line.strip_prefix(said))
            .map(PathBuf::from)
            .expect("the stopped run said what it made")
    }

    /// A scratch is taken away when its test ends, whether it passed or
    /// failed: a failing assertion is a panic, and it unwinds through the
    /// scratch's drop.
    #[test]
    fn a_scratch_is_taken_away_however_its_test_ends() {
        let passed = Scratch::new("ends-passed");
        std::fs::write(passed.path().join("written"), "by a test that passed").expect("written");
        let path = passed.path().to_path_buf();
        drop(passed);
        assert!(!path.exists(), "`{}` outlived its test", path.display());

        let (made, said) = std::sync::mpsc::channel();
        let failed = std::thread::spawn(move || {
            let scratch = Scratch::new("ends-failed");
            std::fs::write(scratch.path().join("written"), "by a test that failed")
                .expect("written");
            made.send(scratch.path().to_path_buf())
                .expect("the test waits for it");
            panic!("an assertion that failed");
        });
        assert!(failed.join().is_err(), "the failing test did not fail");
        let path = said.recv().expect("the failing test made its scratch");
        assert!(
            !path.exists(),
            "`{}` outlived a test that failed",
            path.display()
        );
    }

    /// A scratch a run left behind, stopped by a signal that drops nothing,
    /// is removed by the next scratch of its name. The run stopped is this
    /// test's, started again by its own binary, which makes its scratch and
    /// ends the process there.
    #[test]
    fn a_scratch_a_stopped_run_left_behind_is_removed_by_the_next() {
        const STOPPED: &str = "NOCTUA_COLORS_SCRATCH_A_STOPPED_RUN";
        const SAID: &str = "the scratch: ";
        if std::env::var_os(STOPPED).is_some() {
            let scratch = Scratch::new("stopped");
            std::fs::write(scratch.path().join("left"), "by a run that was stopped")
                .expect("written");
            println!("\n{SAID}{}", scratch.path().display());
            std::process::exit(3);
        }
        // It ended where it was stopped, so it wrote what it left: whether
        // that is still there is not asked first, because another process's
        // first scratch may have removed it already.
        let left = stopped(
            "a_scratch_a_stopped_run_left_behind_is_removed_by_the_next",
            STOPPED,
            SAID,
        );
        let next = Scratch::new("stopped");
        let removed = !left.join("left").exists();
        if left != next.path() {
            let _ = std::fs::remove_dir_all(&left);
        }
        assert!(
            removed,
            "`{}`, which a stopped run left behind, outlived the next run of its test",
            left.display()
        );
    }

    /// What a stopped run left under a name no test gives any more is
    /// removed by the first scratch of the next process, whatever its name.
    /// The process is this test's, started again by its own binary, which
    /// makes a scratch and ends there.
    #[test]
    fn what_a_stopped_run_left_under_any_name_is_removed_by_the_next_process() {
        const NEXT: &str = "NOCTUA_COLORS_SCRATCH_THE_NEXT_PROCESS";
        const SAID: &str = "the scratch: ";
        if std::env::var_os(NEXT).is_some() {
            let scratch = Scratch::new("next-process");
            println!("\n{SAID}{}", scratch.path().display());
            std::process::exit(3);
        }
        let left = scratches().join("left-under-a-name-no-test-gives");
        std::fs::create_dir_all(&left).expect("a writable scratch");
        std::fs::write(left.join("left"), "by a run that was stopped").expect("written");
        let made = stopped(
            "what_a_stopped_run_left_under_any_name_is_removed_by_the_next_process",
            NEXT,
            SAID,
        );
        let removed = !left.exists();
        let _ = std::fs::remove_dir_all(&left);
        // And what that process left, by the next scratch of its name.
        drop(Scratch::new("next-process"));
        assert!(
            removed,
            "`{}`, which a stopped run left behind, outlived the first scratch of the next \
             process, `{}`",
            left.display(),
            made.display()
        );
    }

    /// The sweep a process's first scratch makes removes each scratch whose
    /// lock nobody holds, with its lock or without one, and passes by one
    /// whose lock is held, a file and a link.
    #[test]
    fn a_sweep_removes_what_nobody_holds_and_keeps_what_a_run_holds() {
        let scratch = Scratch::new("swept");
        let all = scratch.path();
        for what in ["left", "unlocked", "held"] {
            std::fs::create_dir(all.join(what)).expect("a writable scratch");
            std::fs::write(all.join(what).join("file"), what).expect("written");
        }
        drop(lock(all, "left").expect("a lock nobody holds"));
        let held = lock(all, "held").expect("a lock");
        held.lock().expect("held by a run");
        std::fs::write(all.join("a-file"), "not a scratch").expect("written");
        #[cfg(unix)]
        std::os::unix::fs::symlink(all.join("held"), all.join("linked")).expect("a link");

        let removed = swept(all);
        let kept = all.join("held/file").is_file() && all.join("a-file").is_file();
        drop(held);
        assert_eq!(
            (
                removed,
                all.join("left").exists(),
                all.join("unlocked").exists()
            ),
            (2, false, false),
            "a scratch nobody holds was kept"
        );
        assert!(kept, "the sweep removed what a running test holds");
    }

    /// The same test run beside one whose scratch is in use — another
    /// checkout's suite — waits for it rather than removing it from under
    /// that run, now that every run of a test has one path.
    #[test]
    fn a_scratch_in_use_is_waited_for() {
        let first = Scratch::new("in-use");
        std::fs::write(first.path().join("kept"), "while the first run writes here")
            .expect("written");
        let (made, waiting) = std::sync::mpsc::channel();
        let second = std::thread::spawn(move || {
            let second = Scratch::new("in-use");
            made.send(()).expect("the test waits for it");
            second
        });
        let waited = waiting.recv_timeout(Duration::from_millis(500)).is_err();
        let intact = first.path().join("kept").is_file();
        drop(first);
        drop(second.join().expect("the second run does not panic"));
        assert!(
            waited && intact,
            "a run made its scratch while the same test's was in use, and removed what that \
             run wrote"
        );
    }

    /// A scratch is gone before its lock is let go of, so the same test
    /// waiting on that lock finds nothing of it when it takes it. Let go of
    /// first, the waiting run would make its scratch while this one's
    /// removal went on, and that removal, which ends by removing the path
    /// and not what this run made, would take the scratch just made.
    ///
    /// **The removal is made slow**, with many files in the scratch, so a run
    /// woken by a lock let go of first wakes while it goes on. A scratch
    /// removed first is gone whatever the timing, so this never fails on
    /// the order the drop keeps. **Its files are named by this run alone**:
    /// what the same test run beside this one left at that path, stopped by
    /// a signal while it held the lock, is not this one's.
    #[test]
    fn a_scratch_is_gone_before_its_lock_is_let_go_of() {
        const NAME: &str = "removed-first";
        let first = Scratch::new(NAME);
        let this_run = format!(
            "{}-{}-",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::SystemTime::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        for each in 0..1_000 {
            std::fs::write(first.path().join(format!("{this_run}{each}")), "").expect("written");
        }
        let path = first.path().to_path_buf();
        let waiter = lock(scratches(), NAME).expect("the lock");
        let (started, waiting) = std::sync::mpsc::channel();
        let second = std::thread::spawn(move || {
            started.send(()).expect("the test waits for it");
            waiter
                .lock()
                .expect("taken once the first run lets go of it");
            std::fs::read_dir(&path).is_ok_and(|entries| {
                entries
                    .filter_map(Result::ok)
                    .any(|entry| entry.file_name().to_string_lossy().starts_with(&this_run))
            })
        });
        waiting.recv().expect("the second run started");
        // Time for the second run to be waiting on the lock: one that asked
        // for it only after the drop ended would find nothing in either order.
        std::thread::sleep(Duration::from_millis(200));
        drop(first);
        assert!(
            !second.join().expect("the second run does not panic"),
            "the first run let go of its scratch's lock before the scratch was gone, so the same \
             test waiting on it could make its scratch while the removal went on"
        );
    }

    /// A sweep removes a scratch before it lets go of its lock, as a drop
    /// does, so the same test waiting on that lock finds nothing of it when
    /// it takes it. Let go of first, the waiting run would make its scratch
    /// while the sweep's removal went on, and that removal would take it.
    ///
    /// **The second run asks for the lock once the removal has begun**, and
    /// not before: the sweep takes a lock without waiting, so a run holding
    /// it first would have the scratch passed by, and a removal under way is
    /// one whose lock the sweep has taken. **The removal is made slow**, with
    /// many files in the scratch, so a run woken by a lock let go of first
    /// takes it while the removal goes on. A scratch removed first is gone
    /// whatever the timing, so this never fails on the order the sweep keeps.
    #[test]
    fn a_swept_scratch_is_gone_before_its_lock_is_let_go_of() {
        const FILES: usize = 1_000;
        let scratch = Scratch::new("swept-first");
        let all = scratch.path();
        let left = all.join("left");
        std::fs::create_dir(&left).expect("a writable scratch");
        for each in 0..FILES {
            std::fs::write(left.join(each.to_string()), "").expect("written");
        }
        let waiter = lock(all, "left").expect("the lock");
        let ended = AtomicBool::new(false);
        let (started, waiting) = std::sync::mpsc::channel();
        let (removed, found) = std::thread::scope(|scope| {
            let second = scope.spawn(|| {
                started.send(()).expect("the test waits for it");
                while !ended.load(Ordering::Acquire)
                    && std::fs::read_dir(&left).is_ok_and(|entries| entries.count() == FILES)
                {
                    std::thread::yield_now();
                }
                waiter.lock().expect("taken once the sweep lets go of it");
                left.exists()
            });
            waiting.recv().expect("the second run started");
            let removed = swept(all);
            ended.store(true, Ordering::Release);
            (
                removed,
                second.join().expect("the second run does not panic"),
            )
        });
        assert_eq!(removed, 1, "the sweep passed by a scratch nobody held");
        assert!(
            !found,
            "the sweep let go of a scratch's lock before the scratch was gone, so the same test \
             waiting on it could make its scratch while the removal went on"
        );
    }

    /// **The locks stay**: a run waiting on a scratch's lock when the
    /// scratch is removed, by its drop or by a sweep, holds that lock once it
    /// takes it, and a run starting then waits for it. A lock removed with
    /// its scratch would leave the waiting run holding a file nobody opens
    /// again, and the run starting then would make a lock of its own, take
    /// it at once and remove the scratch the waiting run writes in.
    ///
    /// A run waits on the lock it opened, so the one here opens it before
    /// the scratch is removed and takes it after: when it asks does not
    /// matter, only which file it has.
    #[test]
    fn a_lock_stays_when_its_scratch_is_removed() {
        const NAME: &str = "lock-stays";
        let first = Scratch::new(NAME);
        let waiting = lock(scratches(), NAME).expect("the lock");
        drop(first);
        waiting
            .lock()
            .expect("taken once the first run lets go of it");
        let after_drop = lock(scratches(), NAME).expect("the lock").try_lock();
        drop(waiting);

        let scratch = Scratch::new("lock-stays-swept");
        let all = scratch.path();
        std::fs::create_dir(all.join("left")).expect("a writable scratch");
        let waiting = lock(all, "left").expect("the lock");
        let removed = swept(all);
        waiting.lock().expect("nobody else holds it");
        let after_sweep = lock(all, "left").expect("the lock").try_lock();
        drop(waiting);

        assert!(
            matches!(after_drop, Err(TryLockError::WouldBlock)),
            "a run starting after a scratch was dropped took its lock while the run waiting on it \
             held it: {after_drop:?}"
        );
        assert_eq!(removed, 1, "the sweep passed by a scratch nobody held");
        assert!(
            matches!(after_sweep, Err(TryLockError::WouldBlock)),
            "a run starting after a sweep took a scratch's lock while the run waiting on it held \
             it: {after_sweep:?}"
        );
    }

    /// A name is one plain component: never a path that leaves the
    /// directory of scratches, and never a lock's.
    #[test]
    fn a_scratch_is_named_by_one_plain_component() {
        for name in ["", ".", "..", "a/b", "a\\b", "c:b", "x.lock", "a\0b"] {
            assert!(!plain(name), "`{name}` was taken for a scratch's name");
        }
        assert!(plain("faces"));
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
        let all = scratch
            .path()
            .parent()
            .expect("a scratch is in a directory");
        let user = this_user(scratch.path()).expect("a writable scratch");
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
        let root = scratch.path();
        let user = this_user(root).expect("a writable scratch");
        let named = format!("{SCRATCHES}-{user}");
        let linked = root.join("linked");
        let elsewhere = root.join("elsewhere");
        std::fs::create_dir_all(&elsewhere).expect("a writable scratch");
        std::fs::set_permissions(&elsewhere, std::fs::Permissions::from_mode(0o700))
            .expect("a writable scratch");
        std::fs::create_dir_all(&linked).expect("a writable scratch");
        symlink(&elsewhere, linked.join(&named)).expect("a writable scratch");
        let open = root.join("open");
        std::fs::create_dir_all(open.join(&named)).expect("a writable scratch");
        std::fs::set_permissions(open.join(&named), std::fs::Permissions::from_mode(0o755))
            .expect("a writable scratch");
        let made = root.join("made");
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
}
