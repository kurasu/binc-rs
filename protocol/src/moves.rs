//! Where documents on a server went when they were moved or deleted (SP18)

use binc::time::Time;
use std::collections::BTreeMap;

/// The directory that has everything that was deleted, until it is removed for good
pub const TRASH: &str = ".trash";

/// Whether a path is this one, or somewhere below it
pub fn is_below(path: &str, directory: &str) -> bool {
    rest(path, directory).is_some()
}

/// What comes after a directory, with the slash
fn rest<'a>(path: &'a str, directory: &str) -> Option<&'a str> {
    let rest = path.strip_prefix(directory)?;
    (rest.is_empty() || rest.starts_with('/')).then_some(rest)
}

/// The path after something was moved, which can be a directory above it
pub fn after_move(path: &str, old: &str, new: &str) -> Option<String> {
    rest(path, old).map(|rest| format!("{new}{rest}"))
}

/// Whether something is in the trash
pub fn is_in_trash(path: &str) -> bool {
    is_below(path, TRASH)
}

/// Something in the trash
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Deleted<'a> {
    /// When it was deleted, in milliseconds since 1970, if the name tells that
    pub time: Option<u64>,
    /// Where it was before
    pub path: &'a str,
}

impl Deleted<'_> {
    /// `None` for a path that is not in the trash, and for the directories that the trash itself needs
    pub fn read(path: &str) -> Option<Deleted<'_>> {
        let (directory, path) = Deleted::split(path)?;
        let time = time_of(&directory[TRASH.len() + 1..]);
        Some(Deleted { time, path })
    }

    /// The directory in the trash, and what was the path
    pub(crate) fn split(path: &str) -> Option<(&str, &str)> {
        let rest = path.strip_prefix(TRASH)?.strip_prefix('/')?;
        let end = path.len() - rest.len() + rest.find('/')?;
        Some((&path[..end], &path[end + 1..]))
    }
}

/// The name of a directory in the trash, such as `20261223T170102Z`. It is `count` if there are others with the same
/// time, and 1 for the first.
pub(crate) fn trash_name(now: u64, count: u64) -> String {
    let seconds = i64::try_from(now / 1000).unwrap_or(0);
    let time = Time::moment(seconds.saturating_mul(1000)).unwrap_or_else(|| {
        let start = Time::moment(0);
        start.expect("1970 is a valid time")
    });
    let time = time.to_string().replace(['-', ':'], "");
    match count {
        1 => time,
        count => format!("{time}-{count}"),
    }
}

/// When something was put into this directory of the trash, in milliseconds since 1970
pub(crate) fn time_of(name: &str) -> Option<u64> {
    let digits = |range| {
        name.get(range)
            .filter(|d: &&str| d.bytes().all(|b| b.is_ascii_digit()))
    };
    let (date, time) = (digits(0..8)?, digits(9..15)?);
    if name.get(8..9) != Some("T") || !name[15..].starts_with('Z') {
        return None;
    }
    let text = format!(
        "{}-{}-{}T{}:{}:{}Z",
        &date[..4],
        &date[4..6],
        &date[6..],
        &time[..2],
        &time[2..4],
        &time[4..]
    );
    u64::try_from(text.parse::<Time>().ok()?.value()).ok()
}

/// All moves on a server that still matter, in their order. Looking up a path only takes long if it was used again and
/// again.
#[derive(Debug, Clone, Default)]
pub struct Moves {
    /// The number of each move, with the old path and the new one
    moves: BTreeMap<u64, (String, String)>,
    /// The numbers of the moves from each path, in their order
    by_path: BTreeMap<String, Vec<u64>>,
    last: u64,
}

/// Somebody could move the same document back and forth all day. Older moves are not found then.
const MAX_STEPS: usize = 1000;

impl Moves {
    pub fn len(&self) -> usize {
        self.moves.len()
    }

    pub fn is_empty(&self) -> bool {
        self.moves.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        let moves = self.moves.values();
        moves.map(|(old, new)| (old.as_str(), new.as_str()))
    }

    pub fn add(&mut self, old: &str, new: &str) {
        self.last += 1;
        let numbers = self.by_path.entry(old.to_string());
        numbers.or_default().push(self.last);
        self.moves
            .insert(self.last, (old.to_string(), new.to_string()));
    }

    /// Moves of a path or of a directory above it, each with its number
    fn from<'a>(&'a self, path: &'a str) -> impl Iterator<Item = &'a [u64]> {
        let ends = path.match_indices('/').map(|(i, _)| i);
        let paths = ends.chain([path.len()]).map(move |end| &path[..end]);
        paths.filter_map(|p| self.by_path.get(p).map(Vec::as_slice))
    }

    /// The first move after this one
    fn next(&self, path: &str, after: u64) -> Option<u64> {
        let next = |numbers: &[u64]| {
            let index = numbers.partition_point(|n| *n <= after);
            numbers.get(index).copied()
        };
        self.from(path).filter_map(next).min()
    }

    /// The paths where something can be now that was at an old one. The first at which there is what somebody looks for is
    /// the right one.
    ///
    /// They begin with the newest move from there, and only follow later ones. So nothing goes in a circle, and both of
    /// two documents are found that had the same path one after the other.
    pub fn find(&self, path: &str) -> Vec<String> {
        let mut found = vec![];
        let mut starts: Vec<u64> = self.from(path).flatten().copied().collect();
        starts.sort_unstable_by(|a, b| b.cmp(a));
        let mut steps = 0;
        for start in starts {
            let mut path = path.to_string();
            let mut next = Some(start);
            while let Some(number) = next {
                steps += 1;
                if steps > MAX_STEPS {
                    return found;
                }
                let (old, new) = &self.moves[&number];
                path = after_move(&path, old, new).expect("it was found by this path");
                next = self.next(&path, number);
            }
            if !found.contains(&path) {
                found.push(path);
            }
        }
        found
    }

    /// All that put something into the trash, each with its number: the directory there, and where the thing was
    pub(crate) fn deletions(&self) -> impl Iterator<Item = (&str, &str, u64)> {
        self.moves.iter().filter_map(|(number, (old, new))| {
            let is_deleted = Deleted::read(new)?.path == old;
            let directory = new.strip_suffix(old.as_str())?.strip_suffix('/')?;
            is_deleted.then_some((directory, old.as_str(), *number))
        })
    }

    pub(crate) fn last(&self) -> u64 {
        self.last
    }

    /// Where something went that was at this path after the move with this number. Later things with the same path are others.
    /// `None` if it was moved too often.
    pub(crate) fn follow(&self, path: &str, after: u64) -> Option<String> {
        let (mut path, mut after) = (path.to_string(), after);
        for _ in 0..MAX_STEPS {
            let Some(number) = self.next(&path, after) else {
                return Some(path);
            };
            let (old, new) = &self.moves[&number];
            path = after_move(&path, old, new).expect("it was found by this path");
            after = number;
        }
        None
    }

    /// Forget those that lead to nothing any more
    pub fn forget(&mut self, mut exists: impl FnMut(&str) -> bool) {
        // What is in the trash has the rights of the folder where it was (SP27), which may be gone. Without the moves of that,
        // the rights of a later folder with the same name would count.
        let mut folders: BTreeMap<String, u64> = BTreeMap::new();
        for (directory, item, number) in self.deletions() {
            if exists(&format!("{directory}/{item}")) {
                for (end, _) in item.match_indices('/') {
                    let first = folders.entry(item[..end].to_string()).or_insert(number);
                    *first = number.min(*first);
                }
            }
        }
        let mut kept: BTreeMap<String, Vec<u64>> = BTreeMap::new();
        self.moves = std::mem::take(&mut self.moves)
            .into_iter()
            .rev()
            .filter(|(number, (old, new))| {
                // Something may have been moved on from there, or from a directory in it
                let ends = new.match_indices('/').map(|(i, _)| i);
                let mut paths = ends.chain([new.len()]).map(|end| &new[..end]);
                let below = format!("{new}/");
                let mut later = kept.range(below.clone()..);
                let is_needed = folders.get(old).is_some_and(|first| first < number)
                    || paths.any(|p| kept.contains_key(p))
                    || later.next().is_some_and(|(p, _)| p.starts_with(&below))
                    || exists(new);
                if is_needed {
                    kept.entry(old.clone()).or_default().push(*number);
                }
                is_needed
            })
            .collect();
        for numbers in kept.values_mut() {
            numbers.reverse();
        }
        self.by_path = kept;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trash() {
        let now = 1_798_045_262_123;
        let name = trash_name(now, 1);
        assert_eq!(name, "20261223T170102Z");
        assert_eq!(trash_name(now, 2), "20261223T170102Z-2");
        assert_eq!(time_of(&name), Some(now / 1000 * 1000));
        assert_eq!(time_of(&trash_name(now, 12)), Some(now / 1000 * 1000));
        for name in [
            "",
            "20261223T170102",
            "2026122 T170102Z",
            "20261340T170102Z",
            "€€€€€€€",
        ] {
            assert_eq!(time_of(name), None, "{name}");
        }
        let path = format!("{TRASH}/{name}/a/b");
        let deleted = Deleted::read(&path).unwrap();
        assert_eq!((deleted.time, deleted.path), (time_of(&name), "a/b"));
        for path in ["a/b", TRASH, ".trash/x", ".trashy/x/a"] {
            assert_eq!(Deleted::read(path), None, "{path}");
        }
        assert!(is_in_trash(TRASH) && is_in_trash(".trash/x") && !is_in_trash(".trashy"));
    }

    /// Documents and directories are moved, and paths are used again. An old path and the right document always lead to
    /// where it is now.
    #[test]
    fn finds_everything() {
        let mut state = 1_u64;
        let mut random = |end: usize| {
            state = state.wrapping_mul(0x5851_F42D_4C95_7F2D).wrapping_add(11);
            (state >> 33) as usize % end
        };
        let names = ["a", "b", "ab"];
        let mut lookups = 0;
        for _ in 0..3000 {
            let mut moves = Moves::default();
            let mut documents: BTreeMap<String, usize> = BTreeMap::new();
            let mut seen = vec![];
            for step in 0..25 {
                let mut path = names[random(3)].to_string();
                if random(4) > 0 {
                    path = format!("{path}/{}", names[random(3)]);
                }
                let is_free = |documents: &BTreeMap<String, usize>, path: &str| {
                    !documents
                        .keys()
                        .any(|p| is_below(p, path) || is_below(path, p))
                };
                let kind = random(10);
                if kind < 4 {
                    if is_free(&documents, &path) {
                        documents.insert(path.clone(), step);
                        seen.push((path, step));
                    }
                    continue;
                }
                let Some(old) = documents.keys().nth(random(documents.len().max(1))) else {
                    continue;
                };
                let mut old = old.clone();
                if random(3) == 0 && !old.starts_with('.') {
                    old = old.split('/').next().unwrap().to_string();
                }
                // Remove it for good
                if kind == 4 {
                    documents.retain(|path, _| !is_below(path, &old));
                    moves.forget(|path| documents.keys().any(|p| is_below(p, path)));
                    continue;
                }
                if kind < 7 {
                    path = format!(".{step}/{old}");
                }
                if is_below(&path, &old) || !is_free(&documents, &path) {
                    continue;
                }
                moves.add(&old, &path);
                for (document, number) in std::mem::take(&mut documents) {
                    let new = after_move(&document, &old, &path).unwrap_or(document);
                    seen.push((new.clone(), number));
                    documents.insert(new, number);
                }
            }
            for (path, number) in seen {
                lookups += 1;
                let now = documents.iter().find(|(_, n)| **n == number);
                if documents.get(&path) != Some(&number) {
                    let mut found = moves.find(&path).into_iter();
                    let found = found.find(|p| documents.get(p) == Some(&number));
                    assert_eq!(found.as_ref(), now.map(|(p, _)| p), "{path} {moves:?}");
                }
            }
        }
        assert!(lookups > 10_000);
    }
}
