//! Switches a site between two versions of its code with the commands of the user, and always leaves it on the new one.

use std::os::unix::process::CommandExt as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Before,
    After,
}

impl Side {
    pub const BOTH: [Self; 2] = [Self::Before, Self::After];

    pub fn name(self) -> &'static str {
        match self {
            Self::Before => "before",
            Self::After => "after",
        }
    }
}

/// Which side comes when: before after, after before, and so on. So between two rounds nothing has to be switched.
pub fn turns(rounds: usize) -> Vec<(usize, Side)> {
    let sides = |round: usize| match round % 2 {
        0 => [Side::Before, Side::After],
        _ => [Side::After, Side::Before],
    };
    (0..rounds)
        .flat_map(|round| sides(round).map(|side| (round, side)))
        .collect()
}

pub struct Versions<'a> {
    pub before: &'a str,
    pub after: &'a str,
    /// Tells which version the site is on.
    pub check: Option<&'a str>,
    /// Where the commands run: the folder of the project.
    pub folder: &'a Path,
    /// After each switch.
    pub wait: Duration,
    /// Set when the user wants to stop.
    pub stopped: &'a AtomicBool,
    /// What the check printed on each side.
    said: [Vec<String>; 2],
    /// `None` before the first switch, during one, and after one that failed.
    on: Option<Side>,
    /// Whether a command ran that can have changed the site.
    touched: bool,
}

impl<'a> Versions<'a> {
    pub fn new(before: &'a str, after: &'a str, folder: &'a Path, stopped: &'a AtomicBool) -> Self {
        Self {
            before,
            after,
            check: None,
            folder,
            wait: Duration::ZERO,
            stopped,
            said: [Vec::new(), Vec::new()],
            on: None,
            touched: false,
        }
    }

    /// Calls `work` for each turn, with whether the site was just switched. Returns how many rounds are complete.
    pub fn take_turns(
        &mut self,
        rounds: usize,
        mut work: impl FnMut(usize, Side, bool) -> Result<(), String>,
    ) -> (usize, Result<(), String>) {
        let turns = turns(rounds);
        let mut complete = 0;
        for (at, (round, side)) in turns.iter().copied().enumerate() {
            let is_new = self.on != Some(side);
            let switched = if is_new { self.switch_to(side) } else { Ok(()) };
            if let Err(why) = switched.and_then(|()| work(round, side, is_new)) {
                return (complete, Err(why));
            }
            if turns.get(at + 1).is_none_or(|next| next.0 != round) {
                complete = round + 1;
            }
        }
        (complete, Ok(()))
    }

    fn command(&self, side: Side) -> &'a str {
        match side {
            Side::Before => self.before,
            Side::After => self.after,
        }
    }

    fn switch_to(&mut self, side: Side) -> Result<(), String> {
        self.go_on()?;
        (self.on, self.touched) = (None, true);
        shell(self.command(side), self.folder, None)?;
        self.on = Some(side);
        // Only now: a switch that is cut off halfway leaves files of both versions.
        self.go_on()?;
        let end = Instant::now() + self.wait;
        while Instant::now() < end {
            self.go_on()?;
            std::thread::sleep(Duration::from_millis(100).min(self.wait));
        }
        if let Some(check) = self.check {
            let said = shell(check, self.folder, None)?;
            let known = &mut self.said[side as usize];
            if !known.contains(&said) {
                known.push(said);
            }
        }
        self.go_on()
    }

    fn go_on(&self) -> Result<(), String> {
        if self.stopped.load(Ordering::Relaxed) {
            Err("stopped.".to_owned())
        } else {
            Ok(())
        }
    }

    /// Brings the site to the version after the change, if it isn't there, and says where it is. Also when the user has
    /// stopped it.
    pub fn end(&mut self) -> Result<String, String> {
        if !self.touched {
            return Ok("Nothing was switched.".to_owned());
        }
        if self.on != Some(Side::After) {
            // Not a second time from `drop` if this fails: that would do nothing else.
            self.touched = false;
            shell(self.after, self.folder, None)
                .map_err(|why| format!("Look which version your site is on now: {why}"))?;
            (self.on, self.touched) = (Some(Side::After), true);
        }
        let Some(check) = self.check else {
            return Ok("The site is on the version after the change.".to_owned());
        };
        let now = shell(check, self.folder, None)
            .map_err(|why| format!("Look which version your site is on now. The check failed: {why}"))?;
        let earlier = &self.said[Side::After as usize];
        let now_line = now.replace('\n', " ");
        if earlier.is_empty() || earlier.contains(&now) {
            Ok(format!(
                "The site is on the version after the change. The check says: {now_line}"
            ))
        } else {
            Err(format!(
                "Look which version your site is on now. The check says {now_line}, and on the version after the change it said {} before.",
                earlier.join(" / ").replace('\n', " ")
            ))
        }
    }

    /// What the check says about the two sides.
    pub fn checked(&self) -> Option<String> {
        let one = |said: &[String]| said.join(" / ").replace('\n', " ");
        let [before, after] = &self.said;
        let (was, now) = (one(before), one(after));
        match (before.as_slice(), after.as_slice()) {
            ([], _) | (_, []) => None,
            ([one], [other]) if one != other => Some(format!("The check says before: {was}, after: {now}.")),
            ([_], [_]) => Some(format!(
                "Careful: the check says the same on both sides: {was}. Did the commands switch anything?"
            )),
            _ => Some(format!(
                "Careful: the check doesn’t say the same each time. Before: {was}. After: {now}."
            )),
        }
    }
}

/// Whatever ends it, also a mistake in Flatline itself.
impl Drop for Versions<'_> {
    fn drop(&mut self) {
        if self.touched && self.on != Some(Side::After) {
            let _ = shell(self.after, self.folder, None);
        }
    }
}

/// Why a command can't be used to switch. Each runs many times, and from either version: one that takes the last thing from
/// a pile can take something else of the user the next time.
pub fn refuse(command: &str) -> Option<String> {
    let words: Vec<&str> = command
        .split(|c: char| c.is_whitespace() || ";&|()'\"`$".contains(c))
        .filter(|word| !word.is_empty())
        .collect();
    let runs = |name: &str, what: &str| {
        words.iter().enumerate().any(|(at, word)| {
            let is_program = *word == name || word.ends_with(&format!("/{name}"));
            // `git -C folder stash`: its own options come first.
            is_program && words[at + 1..].iter().take(6).any(|word| *word == what)
        })
    };
    if runs("git", "stash") {
        return Some(format!(
            "“{command}” uses git stash. Each command runs several times, so it could take another stash of yours and mix that into your files. Commit the change on a branch, and switch between branches."
        ));
    }
    let is_checked = words.iter().any(|word| ["--check", "--dry-run"].contains(word));
    let patches = runs("git", "apply") || words.iter().any(|word| *word == "patch" || word.ends_with("/patch"));
    (patches && !is_checked).then(|| {
        format!(
            "“{command}” applies a patch, and each command has to work when it already ran. Switch between branches, or check first: git apply --check fix.patch && git apply fix.patch || true"
        )
    })
}

/// Runs what the user typed in `folder`, and returns what it printed. Flatline itself can be started from anywhere, and
/// `git switch` must never reach another repository. It is a group of its own, so Ctrl-C doesn't reach it: it finishes first.
pub fn shell(command: &str, folder: &Path, address: Option<&str>) -> Result<String, String> {
    let mut shell = Command::new("/bin/sh");
    shell.arg("-c").arg(command).current_dir(folder).process_group(0);
    shell.stdin(Stdio::null());
    if let Some(address) = address {
        shell.env("FLATLINE_URL", address);
    }
    let output = shell
        .output()
        .map_err(|error| format!("“{command}” can’t be run: {error}"))?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned());
    }
    let said = [&output.stdout, &output.stderr]
        .map(|bytes| String::from_utf8_lossy(bytes).trim().to_owned())
        .join("\n");
    let lines: Vec<&str> = said.trim().lines().collect();
    let last = lines[lines.len().saturating_sub(10)..].join("\n  ");
    Err(format!("“{command}” failed ({}).\n  {last}", output.status))
}

#[cfg(test)]
mod tests {
    use super::*;

    const BEFORE: &str = "printf old > version; echo before >> log";
    const AFTER: &str = "printf new > version; echo after >> log";

    /// A folder whose version is `new`, as when someone has just made the change.
    fn site() -> tempfile::TempDir {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("version"), "new").unwrap();
        folder
    }

    fn read(folder: &tempfile::TempDir, file: &str) -> String {
        std::fs::read_to_string(folder.path().join(file)).unwrap_or_default()
    }

    #[test]
    fn takes_turns_as_the_help_says() {
        use Side::{After, Before};
        assert_eq!(turns(1), [(0, Before), (0, After)]);
        assert_eq!(turns(2), [(0, Before), (0, After), (1, After), (1, Before)]);
        for rounds in 1..9 {
            let sides: Vec<Side> = turns(rounds).iter().map(|(_, side)| *side).collect();
            assert!(sides.as_chunks::<2>().0.iter().all(|round| round[0] != round[1]));
            let between = sides[1..].as_chunks::<2>().0;
            assert!(between.iter().all(|between| between[0] == between[1]));
        }
    }

    #[test]
    fn starts_with_before_and_ends_on_after() {
        for rounds in [1, 5, 6] {
            let (folder, stopped) = (site(), AtomicBool::new(false));
            let mut versions = Versions::new(BEFORE, AFTER, folder.path(), &stopped);
            versions.check = Some("cat version");
            let mut seen = Vec::new();
            let (complete, result) = versions.take_turns(rounds, |round, side, is_new| {
                // The site is on this side while the pages load.
                assert_eq!(
                    read(&folder, "version"),
                    if side == Side::Before { "old" } else { "new" }
                );
                seen.push((round, side, is_new));
                Ok(())
            });
            assert_eq!((complete, result), (rounds, Ok(())));
            assert!(versions.checked().unwrap().contains("before: old, after: new"));
            let end = versions.end().unwrap();
            assert!(end.contains("The check says: new"), "{end}");
            assert_eq!(read(&folder, "version"), "new");
            let log = read(&folder, "log");
            assert!(log.starts_with("before\nafter\n"), "{log}");
            // Never the same command twice in a row, and nothing more when it is dropped.
            drop(versions);
            assert_eq!(read(&folder, "log"), log);
            let lines: Vec<&str> = log.lines().collect();
            assert!(lines.windows(2).all(|two| two[0] != two[1]), "{log}");
            assert_eq!(seen.len(), rounds * 2);
        }
    }

    #[test]
    fn every_way_out_leaves_the_new_version() {
        // It goes wrong in the turn with this number, from the first on.
        for at in 0..8 {
            let (folder, stopped) = (site(), AtomicBool::new(false));
            let mut versions = Versions::new(BEFORE, AFTER, folder.path(), &stopped);
            let mut turn = 0;
            let (complete, result) = versions.take_turns(4, |_, _, _| {
                turn += 1;
                if turn > at { Err("no page".to_owned()) } else { Ok(()) }
            });
            assert_eq!((complete, result), (at / 2, Err("no page".to_owned())));
            assert!(versions.end().is_ok());
            assert_eq!(read(&folder, "version"), "new", "{at}");

            // A mistake in Flatline: nobody calls `end` any more.
            let (folder, stopped) = (site(), AtomicBool::new(false));
            let crash = std::panic::catch_unwind(|| {
                let mut versions = Versions::new(BEFORE, AFTER, folder.path(), &stopped);
                let mut turn = 0;
                let _ = versions.take_turns(4, |_, _, _| {
                    turn += 1;
                    assert!(turn <= at, "made to fail");
                    Ok(())
                });
            });
            assert!(crash.is_err());
            assert_eq!(read(&folder, "version"), "new", "{at}");
        }
    }

    #[test]
    fn a_switch_that_runs_is_finished_before_it_stops() {
        let (folder, stopped) = (site(), AtomicBool::new(false));
        let slow = "sleep 0.4; printf old > version; echo before >> log";
        let mut versions = Versions::new(slow, AFTER, folder.path(), &stopped);
        let result = std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(100));
                stopped.store(true, Ordering::Relaxed);
            });
            versions.take_turns(2, |_, _, _| panic!("no page is loaded any more"))
        });
        assert_eq!(result, (0, Err("stopped.".to_owned())));
        // The old version is complete, and only then the new one comes back.
        assert!(versions.end().is_ok());
        assert_eq!(read(&folder, "log"), "before\nafter\n");
        assert_eq!(read(&folder, "version"), "new");
        // Ctrl-C reaches every program in the group of the terminal, and the command isn't in it.
        let said = shell("echo $$; ps -o pgid= -p $$", folder.path(), None).unwrap();
        let numbers: Vec<&str> = said.split_whitespace().collect();
        assert_eq!(numbers[0], numbers[1]);
    }

    #[test]
    fn says_so_when_the_new_version_does_not_come_back() {
        let (folder, stopped) = (site(), AtomicBool::new(false));
        let mut versions = Versions::new(BEFORE, "echo no such branch >&2; false", folder.path(), &stopped);
        let (complete, result) = versions.take_turns(2, |_, _, _| Ok(()));
        assert!(complete == 0 && result.unwrap_err().contains("no such branch"));
        assert!(versions.end().unwrap_err().starts_with("Look which version"));

        // The command says that all is well, and the check says otherwise: files that stayed behind.
        let after = "[ -e log ] || printf new > version; touch log";
        std::fs::remove_file(folder.path().join("log")).unwrap();
        let mut versions = Versions::new("printf old > version", after, folder.path(), &stopped);
        versions.check = Some("cat version");
        let (_, result) = versions.take_turns(2, |_, _, _| Ok(()));
        assert!(result.is_ok());
        let why = versions.end().unwrap_err();
        assert!(why.contains("says old") && why.contains("said new before"), "{why}");
    }

    #[test]
    fn nothing_is_switched_before_the_first_turn() {
        let (folder, stopped) = (site(), AtomicBool::new(true));
        let mut versions = Versions::new(BEFORE, AFTER, folder.path(), &stopped);
        assert!(versions.take_turns(2, |_, _, _| Ok(())).1.is_err());
        assert_eq!(versions.end().as_deref(), Ok("Nothing was switched."));
        drop(versions);
        assert_eq!(read(&folder, "log"), "");
    }

    #[test]
    fn refuses_what_can_not_run_twice() {
        for command in [
            "git stash",
            "git stash pop",
            "cd site && git -C . stash pop",
            "/usr/bin/git stash",
            "git apply fix.patch",
            "patch -p1 < fix.patch",
        ] {
            assert!(refuse(command).is_some(), "{command}");
        }
        for command in [
            ":",
            "git switch main",
            "git switch stash-fix; ddev craft clear-caches/all",
            "git apply --check fix.patch && git apply fix.patch || true",
            "./patches/new.sh",
        ] {
            assert_eq!(refuse(command), None, "{command}");
        }
    }

    #[test]
    fn tells_why_a_command_failed() {
        let here = Path::new("/");
        let said = shell("echo $FLATLINE_URL", here, Some("https://a.test/"));
        assert_eq!(said.as_deref(), Ok("https://a.test/"));
        let why = shell("echo out; echo wrong >&2; exit 3", here, None).unwrap_err();
        assert!(
            why.contains("exit 3") && why.contains("wrong") && why.contains("status: 3"),
            "{why}"
        );
    }

    #[test]
    fn commands_run_in_the_folder_of_the_project() {
        let folder = site();
        let folder = folder.path().canonicalize().unwrap();
        assert_eq!(shell("pwd -P", &folder, None).as_deref(), Ok(folder.to_str().unwrap()));
    }
}
