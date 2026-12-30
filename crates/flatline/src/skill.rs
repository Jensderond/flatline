//! The skill that tells a coding agent how to use Flatline.

use std::io::ErrorKind;
use std::path::Path;

pub const TEXT: &str = include_str!("../../../skills/flatline/SKILL.md");

/// In the first lines of every version of the skill, and so what tells it from a skill of someone else.
const OURS: &str = "\nname: flatline\n";

/// Puts it where Claude Code finds it, for all projects.
pub fn install() -> Result<String, String> {
    let home = std::env::home_dir().ok_or("without a home folder there is no place for a skill.")?;
    let file = home.join(".claude/skills/flatline/SKILL.md");
    let how = install_at(&file)?;
    Ok(format!(
        "{how} {}\nNew sessions of Claude Code know it.",
        file.display()
    ))
}

/// Brings it up to date, when it is there and ours. Not through a link, which can lead to the source of the skill.
pub fn renew() {
    let Some(home) = std::env::home_dir() else { return };
    renew_in(&home.join(".claude/skills/flatline"));
}

fn renew_in(folder: &Path) {
    let file = folder.join("SKILL.md");
    let is_link = |path: &Path| path.symlink_metadata().is_ok_and(|about| about.is_symlink());
    if file.is_file() && !is_link(folder) && !is_link(&file) {
        // It is only an extra. `flatline skill --install` says what is wrong with it.
        install_at(&file).ok();
    }
}

fn install_at(file: &Path) -> Result<&'static str, String> {
    let how = match std::fs::read(file) {
        Ok(there) if there == TEXT.as_bytes() => return Ok("This version is there already:"),
        Ok(there) if !String::from_utf8_lossy(&there).contains(OURS) => {
            return Err(format!(
                "{} is another skill. Move it away and try again.",
                file.display()
            ));
        }
        Ok(_) => "Updated",
        Err(error) if error.kind() == ErrorKind::NotFound => "Installed",
        Err(error) => return Err(format!("can’t read {}: {error}", file.display())),
    };
    let write = || {
        if let Some(folder) = file.parent() {
            std::fs::create_dir_all(folder)?;
        }
        std::fs::write(file, TEXT)
    };
    write().map_err(|error| format!("can’t write {}: {error}", file.display()))?;
    Ok(how)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installs_updates_and_leaves_others_alone() {
        let folder = std::env::temp_dir().join(format!("flatline-skill-{}", std::process::id()));
        let file = folder.join("flatline/SKILL.md");
        assert_eq!(install_at(&file), Ok("Installed"));
        assert_eq!(install_at(&file), Ok("This version is there already:"));
        std::fs::write(&file, "---\nname: flatline\n---\nAn older version").unwrap();
        assert_eq!(install_at(&file), Ok("Updated"));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), TEXT);
        for other in [&b"---\nname: something-else\n---"[..], b"---\nname: caf\xe9\n---"] {
            std::fs::write(&file, other).unwrap();
            assert!(install_at(&file).unwrap_err().contains("another skill"));
            assert_eq!(std::fs::read(&file).unwrap(), other);
        }
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn only_renews_what_is_there_and_ours() {
        let home = tempfile::tempdir().unwrap();
        let folder = home.path().join("flatline");
        let file = folder.join("SKILL.md");
        renew_in(&folder);
        assert!(!folder.exists());
        std::fs::create_dir(&folder).unwrap();
        let old = "---\nname: flatline\n---\nAn older version";
        for (before, after) in [(old, TEXT), ("---\nname: other\n---", "---\nname: other\n---")] {
            std::fs::write(&file, before).unwrap();
            renew_in(&folder);
            assert_eq!(std::fs::read_to_string(&file).unwrap(), after);
        }
        std::fs::write(&file, old).unwrap();
        let link = home.path().join("link");
        std::os::unix::fs::symlink(&folder, &link).unwrap();
        renew_in(&link);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), old);
    }

    /// An agent only sees the name and description at first, and types what the skill says.
    #[test]
    fn says_what_really_works() {
        assert!(TEXT.starts_with("---\nname: flatline\ndescription: "));
        let lines = TEXT.lines().map(str::trim);
        let commands: Vec<&str> = lines.filter(|line| line.starts_with("flatline ")).collect();
        assert!(commands.len() >= 6, "{commands:?}");
        for command in commands {
            let command = command.split(" #").next().unwrap_or(command);
            // Every second part is between quotes, and one word.
            let parts = command.split('\'').enumerate();
            let words = parts.flat_map(|(at, part)| match at % 2 {
                0 => part.split_whitespace().collect(),
                _ => vec![part],
            });
            let words: Vec<String> = words
                .skip(1)
                .map(|word| {
                    word.replace("<before-id>", "a1")
                        .replace("<after-id>", "b1")
                        .replace("<id>", "c1")
                        .replace('…', "")
                })
                .collect();
            assert!(crate::read(&words).is_ok(), "{command}");
        }
    }
}
