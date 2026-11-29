//! A project install's files in a marked block of `.git/info/exclude`,
//! never the tracked `.gitignore` (D206). In a worktree, whose `.git` is a
//! file naming its gitdir, the block goes in the shared `info/exclude` its
//! `commondir` leads to, which Git reads for every worktree, marked with
//! the worktree's name so each checkout keeps its own (D236). No Git, no
//! block.

use std::path::{Path, PathBuf};

use super::InstallError;
use super::files::{read, write_atomic};

const START: &str =
    "# sekisho: start (sekisho use writes this block, sekisho uninstall removes it)";
const END: &str = "# sekisho: end";

/// The block's first line: the main checkout's, or a worktree's.
fn start(worktree: Option<&str>) -> String {
    match worktree {
        None => START.to_owned(),
        Some(name) => format!("{START} (worktree {name})"),
    }
}

/// `text` without the block of `worktree` (`None`: the main checkout's).
fn strip(text: &str, worktree: Option<&str>) -> String {
    let first = start(worktree);
    let mut out = String::new();
    let mut inside = false;
    for line in text.split_inclusive('\n') {
        let bare = line.trim_end_matches(['\n', '\r']);
        if bare == first {
            inside = true;
        } else if bare == END && inside {
            inside = false;
        } else if !inside {
            out.push_str(line);
        }
    }
    out
}

/// The `info/exclude` Git reads for `project`, and the worktree's name
/// when it is one; `None` without Git.
fn exclude_file(project: &Path) -> Option<(PathBuf, Option<String>)> {
    let git = project.join(".git");
    let meta = std::fs::symlink_metadata(&git).ok()?;
    if meta.is_dir() {
        return Some((git.join("info").join("exclude"), None));
    }
    if !meta.is_file() {
        return None;
    }
    // `gitdir: <path>`, as `git worktree add` writes it.
    let text = std::fs::read_to_string(&git).ok()?;
    let gitdir = PathBuf::from(text.lines().next()?.strip_prefix("gitdir:")?.trim());
    let gitdir = if gitdir.is_absolute() {
        gitdir
    } else {
        project.join(gitdir)
    };
    if !gitdir.is_dir() {
        return None;
    }
    let common = match std::fs::read_to_string(gitdir.join("commondir")) {
        Ok(c) => {
            let c = PathBuf::from(c.trim());
            if c.is_absolute() { c } else { gitdir.join(c) }
        }
        Err(_) => gitdir.clone(),
    };
    if !common.is_dir() {
        return None;
    }
    let name = gitdir.file_name()?.to_string_lossy().into_owned();
    Some((common.join("info").join("exclude"), Some(name)))
}

/// Makes the block list `paths` (each `/`-separated, from the project
/// folder), or removes it when there are none.
pub fn update(project: &Path, paths: &[String]) -> Result<(), InstallError> {
    let Some((file, worktree)) = exclude_file(project) else {
        return Ok(());
    };
    let before = match read(&file)? {
        super::files::Disk::File(b) => String::from_utf8_lossy(&b).into_owned(),
        _ => String::new(),
    };
    let mut text = strip(&before, worktree.as_deref());
    if !paths.is_empty() {
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&start(worktree.as_deref()));
        text.push('\n');
        for p in paths {
            text.push('/');
            text.push_str(p);
            text.push('\n');
        }
        text.push_str(END);
        text.push('\n');
    }
    if text != before {
        write_atomic(&file, text.as_bytes(), false)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_block_is_stripped_whole() {
        let text = format!("a\n{START}\n/x\n{END}\nb\n");
        assert_eq!(strip(&text, None), "a\nb\n");
    }

    /// D236: a worktree's files are excluded too (a `git add -A` there
    /// would commit `.sekisho/`), in the shared `info/exclude` its `.git`
    /// file leads to, in a block of its own beside the main checkout's.
    #[test]
    fn a_worktree_gets_its_own_block_in_the_shared_exclude() {
        let tmp = tempfile::tempdir().unwrap();
        let main = tmp.path().join("main");
        let common = main.join(".git");
        let gitdir = common.join("worktrees").join("feature");
        std::fs::create_dir_all(&gitdir).unwrap();
        std::fs::write(gitdir.join("commondir"), "../..\n").unwrap();
        let tree = tmp.path().join("feature");
        std::fs::create_dir_all(&tree).unwrap();
        std::fs::write(tree.join(".git"), format!("gitdir: {}\n", gitdir.display())).unwrap();

        update(&main, &[".sekisho/".into()]).unwrap();
        update(&tree, &[".sekisho/".into(), ".mcp.json".into()]).unwrap();
        let exclude = std::fs::read_to_string(common.join("info").join("exclude")).unwrap();
        assert!(exclude.contains(START), "{exclude}");
        assert!(exclude.contains("(worktree feature)"), "{exclude}");
        assert_eq!(exclude.matches("/.sekisho/").count(), 2, "{exclude}");
        assert!(exclude.contains("/.mcp.json"), "{exclude}");

        // Removing the worktree's block keeps the main checkout's.
        update(&tree, &[]).unwrap();
        let exclude = std::fs::read_to_string(common.join("info").join("exclude")).unwrap();
        assert!(!exclude.contains("(worktree feature)"), "{exclude}");
        assert!(!exclude.contains("/.mcp.json"), "{exclude}");
        assert_eq!(exclude.matches("/.sekisho/").count(), 1, "{exclude}");
    }
}
