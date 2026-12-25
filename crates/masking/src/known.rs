//! Searches a text for many strings at once.
//!
//! A trie that is walked from every byte of the text. It grows as values arrive, so nothing is
//! ever built again, and unlike a ready-made automaton it can wipe what it holds.

use std::collections::HashMap;

use zeroize::Zeroize;

/// Depth of the trie. The rest of a longer needle is compared directly, so a huge value
/// cannot make every byte of a hostile text cost its whole length.
const MAX_DEPTH: usize = 64;

#[derive(Default)]
struct Node {
    /// Sorted by byte.
    next: Vec<(u8, u32)>,
    /// Needles that end here, or go on past the deepest level.
    ends: Vec<u32>,
}

pub(crate) struct Trie<T> {
    nodes: Vec<Node>,
    needles: Vec<(String, T)>,
}

impl<T> Default for Trie<T> {
    fn default() -> Self {
        Self {
            nodes: vec![Node::default()],
            needles: Vec::new(),
        }
    }
}

impl<T> Trie<T> {
    /// Takes over `needle`, which is wiped when the trie is dropped. Empty ones are ignored.
    pub(crate) fn insert(&mut self, needle: String, tag: T) {
        if needle.is_empty() {
            return;
        }
        let mut node = 0;
        for &byte in needle.as_bytes().iter().take(MAX_DEPTH) {
            let next = &self.nodes[node].next;
            node = match next.binary_search_by_key(&byte, |&(byte, _)| byte) {
                Ok(found) => next[found].1 as usize,
                Err(place) => {
                    let new = self.nodes.len();
                    self.nodes[node].next.insert(place, (byte, new as u32));
                    self.nodes.push(Node::default());
                    new
                }
            };
        }
        self.nodes[node].ends.push(self.needles.len() as u32);
        self.needles.push((needle, tag));
    }

    /// Calls `hit` with the start, length and tag of every occurrence, by ascending start.
    /// Occurrences of one needle do not overlap each other, as with `str::match_indices`.
    pub(crate) fn find<'a>(&'a self, text: &str, hit: impl FnMut(usize, usize, &'a T)) {
        self.search(text, false, hit);
    }

    /// Like `find`, but also reports occurrences that overlap, for a caller that rejects some.
    pub(crate) fn find_overlapping<'a>(&'a self, text: &str, hit: impl FnMut(usize, usize, &'a T)) {
        self.search(text, true, hit);
    }

    fn search<'a>(
        &'a self,
        text: &str,
        overlapping: bool,
        mut hit: impl FnMut(usize, usize, &'a T),
    ) {
        let bytes = text.as_bytes();
        // Where the latest occurrence of a needle ends.
        let mut ends: HashMap<u32, usize> = HashMap::new();
        for start in 0..bytes.len() {
            let mut node = &self.nodes[0];
            for &byte in &bytes[start..] {
                let Ok(found) = node.next.binary_search_by_key(&byte, |&(byte, _)| byte) else {
                    break;
                };
                node = &self.nodes[node.next[found].1 as usize];
                for &id in &node.ends {
                    let (needle, tag) = &self.needles[id as usize];
                    if bytes[start..].starts_with(needle.as_bytes())
                        && (overlapping || ends.get(&id).is_none_or(|&end| end <= start))
                    {
                        if !overlapping {
                            ends.insert(id, start + needle.len());
                        }
                        hit(start, needle.len(), tag);
                    }
                }
            }
        }
    }
}

impl<T> Drop for Trie<T> {
    fn drop(&mut self) {
        for (needle, _) in &mut self.needles {
            needle.zeroize();
        }
        for node in &mut self.nodes {
            for (byte, _) in &mut node.next {
                byte.zeroize();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Trie;

    #[test]
    fn finds_what_match_indices_finds() {
        let long = "ab".repeat(50);
        let needles = [
            "a", "aa", "aaa", "aba", "ab", "b", "şa", "😀", "aa", &long, "",
        ];
        let mut trie = Trie::default();
        for (id, needle) in needles.iter().enumerate() {
            trie.insert((*needle).to_owned(), id);
        }
        for text in [
            "",
            "aaaaaaa",
            "ababababa",
            "şaşaaba😀😀b",
            &"ab".repeat(120),
            &format!("x{long}{long}ab"),
        ] {
            let mut found = Vec::new();
            trie.find(text, |at, len, &id| found.push((id, at, len)));
            found.sort_unstable();
            let expected: Vec<_> = needles
                .iter()
                .enumerate()
                .filter(|(_, needle)| !needle.is_empty())
                .flat_map(|(id, needle)| {
                    text.match_indices(needle)
                        .map(move |(at, found)| (id, at, found.len()))
                })
                .collect();
            assert_eq!(found, expected, "{text}");
        }
    }
}
