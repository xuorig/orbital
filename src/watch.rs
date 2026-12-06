//! Notices when files under a directory change.

use std::path::{Component, Path};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};

/// A burst of changes counts as over once nothing has changed for this long.
const QUIET: Duration = Duration::from_millis(150);

/// A burst that never pauses, such as a long build, is reported this often.
const LONGEST_WAIT: Duration = Duration::from_secs(1);

/// A watch on a directory. Dropping it stops the watch.
pub struct Watch {
    _watcher: RecommendedWatcher,
}

/// Calls `on_change` when files under `root` change. A burst of changes
/// gives one call, made from a thread of the watch's own.
///
/// Under `git_dir`, only changes to what the work tree is compared with
/// count: HEAD, the branches and the index. The rest, such as the objects
/// that reading the changes writes, would make each reading cause another.
pub fn watch(root: &Path, git_dir: &Path, on_change: impl Fn() + Send + 'static) -> Result<Watch> {
    let git_dir = git_dir.to_path_buf();
    let (changed, changes) = mpsc::channel();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        if event.is_ok_and(|event| counts(&event, &git_dir)) {
            let _ = changed.send(());
        }
    })
    .context("Could not start watching for changes")?;
    watcher
        .watch(root, RecursiveMode::Recursive)
        .with_context(|| format!("Could not watch {}", root.display()))?;

    // This thread ends when the watcher is dropped, which closes the channel.
    thread::spawn(move || report_bursts(&changes, on_change));
    Ok(Watch { _watcher: watcher })
}

/// Whether `event` is a change worth reading the work tree again for.
fn counts(event: &notify::Event, git_dir: &Path) -> bool {
    // Reading a file isn't a change. Some systems report reads, and
    // counting them would make every look at the files cause another.
    if matches!(event.kind, EventKind::Access(_)) {
        return false;
    }
    // An event without paths, such as a request to look at everything
    // again, counts.
    event.paths.is_empty() || event.paths.iter().any(|path| path_counts(path, git_dir))
}

/// Whether a change to `path` counts: anything outside `git_dir`, and
/// inside it what says which commit the work tree is on and what is staged.
fn path_counts(path: &Path, git_dir: &Path) -> bool {
    let Ok(inside) = path.strip_prefix(git_dir) else {
        return true;
    };
    match inside.components().next() {
        Some(Component::Normal(name)) => {
            matches!(name.to_str(), Some("HEAD" | "index" | "packed-refs" | "refs" | "MERGE_HEAD"))
        }
        _ => false,
    }
}

/// Calls `on_change` once for each burst of changes, when the burst ends,
/// until the sending side of `changes` is gone.
fn report_bursts(changes: &Receiver<()>, on_change: impl Fn()) {
    while changes.recv().is_ok() {
        let give_up = Instant::now() + LONGEST_WAIT;
        loop {
            let wait = QUIET.min(give_up.saturating_duration_since(Instant::now()));
            match changes.recv_timeout(wait) {
                Ok(()) if Instant::now() < give_up => continue,
                Ok(()) | Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
        on_change();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[test]
    fn reports_each_burst_of_changes_once() {
        let (changed, changes) = mpsc::channel();
        let sender = thread::spawn(move || {
            for _ in 0..3 {
                changed.send(()).unwrap();
            }
            thread::sleep(QUIET * 4);
            for _ in 0..2 {
                changed.send(()).unwrap();
            }
            thread::sleep(QUIET * 4);
        });

        let reports = AtomicUsize::new(0);
        report_bursts(&changes, || {
            reports.fetch_add(1, Ordering::Relaxed);
        });
        sender.join().unwrap();
        assert_eq!(reports.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn only_some_changes_inside_git_count() {
        let git_dir = Path::new("/work/.git");
        let counts = |path: &str| path_counts(Path::new(path), git_dir);
        assert!(counts("/work/src/main.rs"));
        assert!(counts("/work/.gitignore"));
        assert!(counts("/work/.git/HEAD"));
        assert!(counts("/work/.git/index"));
        assert!(counts("/work/.git/refs/heads/main"));
        assert!(!counts("/work/.git/objects/ab/cdef"));
        assert!(!counts("/work/.git/index.lock"));
        assert!(!counts("/work/.git/orbital/review.json"));
        assert!(!counts("/work/.git"));
    }

    #[test]
    fn notices_a_file_written_under_the_directory() {
        let dir = std::env::temp_dir().join(format!("orbital-watch-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // The system may report the directory by its real path.
        let dir = dir.canonicalize().unwrap();

        let (reported, reports) = mpsc::channel();
        let _watch = watch(&dir, &dir.join(".git"), move || {
            let _ = reported.send(());
        })
        .unwrap();

        // Give the system a moment to start the watch, then change a file.
        thread::sleep(Duration::from_millis(200));
        std::fs::write(dir.join("a.txt"), "changed").unwrap();
        assert!(reports.recv_timeout(Duration::from_secs(10)).is_ok(), "no change was reported");

        std::fs::remove_dir_all(&dir).unwrap();
    }
}
