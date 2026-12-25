//! Puts the page of `flatline web` in the binary. `scripts/build-web.sh` makes it; without it everything else works.

use std::collections::hash_map::DefaultHasher;
use std::fmt::Write as _;
use std::hash::Hasher;
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use std::{env, fs};

const PAGE: &str = "target/page";
/// In the browser's tab.
const ICONS: [&str; 3] = ["favicon.ico", "favicon.svg", "touch-icon.png"];
const ICON_FOLDER: &str = "assets/icon";
/// What the page is made of.
const SOURCES: [&str; 4] = ["crates/core/src", "crates/ui/src", "crates/web/src", "crates/web/page"];

fn main() {
    let root = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("cargo sets it")).join("../..");
    let page = root.join(PAGE);
    let mut files = Vec::new();
    find(&page, &mut files);
    files.sort();
    let mut names: Vec<(String, PathBuf)> = files.iter().map(|file| (name(file, &page), file.clone())).collect();
    if !names.is_empty() {
        names.extend(ICONS.map(|icon| (icon.to_owned(), root.join(ICON_FOLDER).join(icon))));
    }

    let mut build = DefaultHasher::new();
    let mut code = "pub const FILES: &[(&str, &[u8])] = &[\n".to_owned();
    for (name, file) in &names {
        build.write(name.as_bytes());
        build.write(&fs::read(file).expect("it was just found"));
        writeln!(code, "({name:?}, include_bytes!({file:?})),").expect("a string has room");
    }
    writeln!(code, "];\npub const BUILD: &str = \"{:016x}\";", build.finish()).expect("a string has room");
    let out = PathBuf::from(env::var("OUT_DIR").expect("cargo sets it"));
    fs::write(out.join("page.rs"), code).expect("cargo made the folder");

    for path in [&page, &root.join(ICON_FOLDER)] {
        println!("cargo::rerun-if-changed={}", path.display());
    }
    let mut newest = None;
    for folder in SOURCES {
        println!("cargo::rerun-if-changed={}", root.join(folder).display());
        let mut sources = Vec::new();
        find(&root.join(folder), &mut sources);
        newest = newest.max(sources.iter().filter_map(|file| changed(file)).max());
    }
    if newest > changed(&page.join("app_bg.wasm")) && !names.is_empty() {
        println!("cargo::warning=The page of `flatline web` is older than its code. Run scripts/build-web.sh");
    }
}

fn changed(file: &Path) -> Option<SystemTime> {
    fs::metadata(file).ok()?.modified().ok()
}

/// As it is asked for: `snippets/a/b.js`.
fn name(file: &Path, page: &Path) -> String {
    let name = file.strip_prefix(page).expect("it was found there");
    name.to_str().expect("a plain name").to_owned()
}

fn find(folder: &Path, files: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            find(&path, files);
        } else {
            files.push(path);
        }
    }
}
