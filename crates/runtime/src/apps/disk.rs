//! `disk`: how much an app's private folder holds.

use std::os::unix::fs::MetadataExt;
use std::path::Path;

/// More files than this in the folder count as over any limit: looking at
/// each takes the node time too.
const MOST_FILES: usize = 200_000;

/// The bytes the files under `dir` take, up to a little over `limit`; links
/// aren't followed. Blocks: it reads the disk.
pub fn used(dir: &Path, limit: u64) -> u64 {
    let (mut total, mut files) = (0u64, 0);
    let mut dirs = vec![dir.to_path_buf()];
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let Ok(m) = e.metadata() else { continue };
            files += 1;
            if m.is_dir() {
                dirs.push(e.path());
            } else {
                // What it takes, not its length: a file can have holes.
                total += m.blocks() * 512;
            }
            if total > limit {
                return total;
            }
            if files > MOST_FILES {
                return limit.saturating_add(1);
            }
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_what_files_take() {
        let dir = std::env::temp_dir().join(format!("disk-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("a/b")).unwrap();
        std::fs::write(dir.join("one"), vec![1u8; 100_000]).unwrap();
        std::fs::write(dir.join("a/b/two"), vec![1u8; 200_000]).unwrap();
        std::os::unix::fs::symlink("/", dir.join("root")).unwrap();
        let all = used(&dir, u64::MAX);
        assert!((300_000..400_000).contains(&all), "{all}");
        assert!(used(&dir, 1000) > 1000);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(used(&dir, 1000), 0);
    }
}
