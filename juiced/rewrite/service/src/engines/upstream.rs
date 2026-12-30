//! Compares release tags.

use std::ops::Range;

/// Whether a build installed from release `installed` should move to this version of Juiced's
/// `pinned` release. A release later than the pinned one stays.
pub fn behind(pinned: &str, installed: &str) -> bool {
    pinned != installed && later(pinned, installed) != Some(false)
}

/// The parts of a tag that change from release to release: version numbers (`13035`,
/// `1.8.4`, the `0.1.5` of `moonshine0.1.5`) and commit hashes (`711e3f3`).
fn variables(tag: &str) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut start = 0;
    for piece in tag.split(['-', '_']) {
        let range = start..start + piece.len();
        start = range.end + 1;
        let hash = piece.len() >= 7
            && piece
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
            && piece.bytes().any(|byte| byte.is_ascii_digit())
            && piece.bytes().any(|byte| byte.is_ascii_alphabetic());
        if hash {
            ranges.push(range);
            continue;
        }
        let version = piece
            .bytes()
            .rposition(|byte| !(byte.is_ascii_digit() || byte == b'.'))
            .map_or(0, |position| position + 1);
        let version = range.start + version..range.end;
        if let Some(first) = tag[version.clone()]
            .bytes()
            .position(|byte| byte.is_ascii_digit())
        {
            ranges.push(version.start + first..version.end);
        }
    }
    ranges
}

fn shape(tag: &str) -> String {
    let mut shape = String::new();
    let mut position = 0;
    for range in variables(tag) {
        shape.push_str(&tag[position..range.start]);
        shape.push('#');
        position = range.end;
    }
    shape.push_str(&tag[position..]);
    shape
}

/// Whether release `candidate` is later than `installed` in the same series: tags of the same
/// shape compare their version numbers in order. `None` when they cannot be compared.
fn later(candidate: &str, installed: &str) -> Option<bool> {
    if shape(candidate) != shape(installed) {
        return None;
    }
    // Commit hashes do not order releases, so only the version numbers count.
    let numbers = |tag: &str| -> Vec<u64> {
        variables(tag)
            .into_iter()
            .flat_map(|range| tag[range].split('.').map(str::to_owned).collect::<Vec<_>>())
            .filter_map(|part| part.parse().ok())
            .collect()
    };
    Some(numbers(candidate) > numbers(installed))
}

/// Catalog builds hold `'static` text. Names read at runtime are kept once per process.
#[cfg(feature = "test-fixture")]
pub(super) fn intern(value: &str) -> &'static str {
    use std::{
        collections::HashSet,
        sync::{Mutex, OnceLock},
    };
    static NAMES: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();
    let mut names = NAMES
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    if let Some(name) = names.get(value) {
        return name;
    }
    let name: &'static str = Box::leak(value.to_owned().into_boxed_str());
    names.insert(name);
    name
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn later_compares_releases_of_one_series_only() {
        assert_eq!(later("llama.cpp-b13146", "llama.cpp-b13046"), Some(true));
        assert_eq!(later("llama.cpp-b13046", "llama.cpp-b13146"), Some(false));
        assert_eq!(later("llama.cpp-b13046", "llama.cpp-b13046"), Some(false));
        assert_eq!(
            later("whisper.cpp-v1.10.0", "whisper.cpp-v1.9.6"),
            Some(true)
        );
        assert_eq!(later("ik_llama.cpp-b5407", "llama.cpp-b13046"), None);
        assert_eq!(
            later("master-1213-4e1f8e1", "master-1204-682da3a"),
            Some(true)
        );
    }

    #[test]
    fn a_build_is_behind_an_older_or_differently_named_release_but_not_a_later_one() {
        assert!(behind("llama.cpp-b200", "llama.cpp-b100"));
        assert!(behind("llama.cpp-b200", "b100"));
        assert!(!behind("llama.cpp-b200", "llama.cpp-b200"));
        assert!(!behind("llama.cpp-b200", "llama.cpp-b300"));
        assert!(behind(
            "stable-diffusion.cpp-master-1300-400a530",
            "stable-diffusion.cpp-master-1200-9e2415c"
        ));
        assert!(!behind("0.34.0", "0.35.1"));
    }

    #[test]
    fn version_parts_of_tags_are_found() {
        for (tag, shaped) in [
            ("b13035", "b#"),
            ("v1.8.4", "v#"),
            ("0.4.0", "#"),
            ("master-1202-711e3f3", "master-#-#"),
            ("moonshine0.1.5", "moonshine#"),
            ("thenoise-0.18.0-rocm10.1.0", "thenoise-#-rocm#"),
            ("hrx-b148", "hrx-b#"),
            ("rocm-v0.3.2", "rocm-v#"),
            ("b21", "b#"),
        ] {
            assert_eq!(shape(tag), shaped, "{tag}");
        }
    }
}
