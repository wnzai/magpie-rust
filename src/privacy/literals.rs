//! Custom `--privacy-literal` matching without external dependencies.
//!
//! A handful of literals are cheapest to find with `str::match_indices`, which
//! uses a vectorised two-way search per literal. Larger sets would repeat that
//! full-text pass once per literal (`O(K·N)`), so they share one byte-level
//! Aho-Corasick automaton that reads the text once (`O(N + occurrences)`).
//!
//! Both paths report exactly what `text.match_indices(literal)` reports for
//! every literal: leftmost, non-overlapping occurrences of the same literal,
//! while occurrences of different literals may overlap. Since literals and
//! text are valid UTF-8, every byte-level match starts and ends on a char
//! boundary.

/// Sets up to this size keep the per-literal search.
const SCAN_LIMIT: usize = 4;
const NONE: u32 = u32::MAX;

pub(super) struct LiteralSet {
    patterns: Vec<String>,
    automaton: Option<Automaton>,
}

impl LiteralSet {
    /// Drops empty and repeated literals. A repeat produces identical spans,
    /// which the span merge collapses anyway, so dropping it changes nothing.
    pub(super) fn new(literals: Vec<String>) -> Self {
        Self::with_scan_limit(literals, SCAN_LIMIT)
    }

    fn with_scan_limit(literals: Vec<String>, scan_limit: usize) -> Self {
        let mut seen = std::collections::HashSet::new();
        let patterns: Vec<String> = literals
            .into_iter()
            .filter(|literal| !literal.is_empty() && seen.insert(literal.clone()))
            .collect();
        let automaton = (patterns.len() > scan_limit).then(|| Automaton::new(&patterns));
        Self {
            patterns,
            automaton,
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.patterns.is_empty()
    }

    /// Calls `found(start, end)` for every `match_indices` occurrence of every literal.
    /// Occurrences are not reported in start order.
    pub(super) fn for_each_match(&self, text: &str, mut found: impl FnMut(usize, usize)) {
        match &self.automaton {
            None => {
                for literal in &self.patterns {
                    for (start, matched) in text.match_indices(literal.as_str()) {
                        found(start, start + matched.len());
                    }
                }
            }
            Some(automaton) => automaton.for_each_match(&self.patterns, text.as_bytes(), found),
        }
    }

    pub(super) fn contains_any(&self, text: &str) -> bool {
        match &self.automaton {
            None => self
                .patterns
                .iter()
                .any(|literal| text.contains(literal.as_str())),
            Some(automaton) => automaton.contains_any(text.as_bytes()),
        }
    }

    /// Lowers `start` to the earliest offset whose suffix is a proper prefix of some
    /// literal, so a literal split across stream fragments is held back whole.
    pub(super) fn pending_start(&self, bytes: &[u8], start: usize) -> usize {
        let len = bytes.len();
        match &self.automaton {
            None => {
                let mut start = start;
                for literal in &self.patterns {
                    let lower = len.saturating_sub(literal.len() - 1);
                    for i in lower..start {
                        if literal.as_bytes().starts_with(&bytes[i..]) {
                            start = i;
                            break;
                        }
                    }
                }
                start
            }
            Some(automaton) => {
                let depth = automaton.open_prefix_len(bytes);
                if depth > 0 {
                    start.min(len - depth)
                } else {
                    start
                }
            }
        }
    }
}

/// Byte trie with failure links. Edges are stored flat and sorted per node, and
/// the root keeps a dense table so text that cannot start a literal is skipped
/// with one lookup per byte. Memory is linear in the total literal length.
struct Automaton {
    root: Box<[u32; 256]>,
    /// Node `i` owns `edge_bytes[edge_start[i]..edge_start[i + 1]]`.
    edge_start: Vec<u32>,
    edge_bytes: Vec<u8>,
    edge_next: Vec<u32>,
    fail: Vec<u32>,
    /// Nearest proper suffix node that ends a literal.
    output: Vec<u32>,
    /// Literal ending exactly at this node.
    pattern: Vec<u32>,
    depth: Vec<u32>,
    max_len: usize,
}

impl Automaton {
    fn new(patterns: &[String]) -> Self {
        // Build the trie with per-node child lists, then flatten it.
        let mut children: Vec<Vec<(u8, u32)>> = vec![Vec::new()];
        let mut pattern = vec![NONE];
        let mut depth = vec![0u32];
        for (id, literal) in patterns.iter().enumerate() {
            let mut node = 0usize;
            for &b in literal.as_bytes() {
                node = match children[node].iter().find(|&&(c, _)| c == b) {
                    Some(&(_, next)) => next as usize,
                    None => {
                        let next = children.len();
                        children[node].push((b, next as u32));
                        children.push(Vec::new());
                        pattern.push(NONE);
                        depth.push(depth[node] + 1);
                        next
                    }
                };
            }
            pattern[node] = id as u32;
        }
        let count = children.len();
        let mut edge_start = Vec::with_capacity(count + 1);
        let mut edge_bytes = Vec::new();
        let mut edge_next = Vec::new();
        for list in &mut children {
            list.sort_unstable_by_key(|&(b, _)| b);
            edge_start.push(edge_bytes.len() as u32);
            for &(b, next) in list.iter() {
                edge_bytes.push(b);
                edge_next.push(next);
            }
        }
        edge_start.push(edge_bytes.len() as u32);
        drop(children);

        let mut root = Box::new([0u32; 256]);
        for e in edge_start[0] as usize..edge_start[1] as usize {
            root[edge_bytes[e] as usize] = edge_next[e];
        }
        let mut automaton = Self {
            root,
            edge_start,
            edge_bytes,
            edge_next,
            fail: vec![0; count],
            output: vec![NONE; count],
            pattern,
            depth,
            max_len: patterns.iter().map(String::len).max().unwrap_or(0),
        };

        // Breadth-first order guarantees every shorter suffix is resolved first.
        let mut queue = std::collections::VecDeque::new();
        for e in automaton.edges(0) {
            queue.push_back(automaton.edge_next[e]);
        }
        while let Some(node) = queue.pop_front() {
            let node = node as usize;
            for e in automaton.edges(node) {
                let (b, child) = (automaton.edge_bytes[e], automaton.edge_next[e] as usize);
                let fail = if node == 0 {
                    0
                } else {
                    automaton.step(automaton.fail[node] as usize, b)
                };
                automaton.fail[child] = fail as u32;
                automaton.output[child] = if automaton.pattern[fail] != NONE {
                    fail as u32
                } else {
                    automaton.output[fail]
                };
                queue.push_back(child as u32);
            }
        }
        automaton
    }

    fn edges(&self, node: usize) -> std::ops::Range<usize> {
        self.edge_start[node] as usize..self.edge_start[node + 1] as usize
    }

    fn child(&self, node: usize, b: u8) -> Option<usize> {
        let range = self.edges(node);
        let bytes = &self.edge_bytes[range.clone()];
        let found = if bytes.len() <= 8 {
            bytes.iter().position(|&c| c == b)
        } else {
            bytes.binary_search(&b).ok()
        };
        found.map(|i| self.edge_next[range.start + i] as usize)
    }

    /// Each failure hop shortens the current match, so a whole scan performs at
    /// most as many hops as bytes read.
    fn step(&self, mut node: usize, b: u8) -> usize {
        loop {
            if node == 0 {
                return self.root[b as usize] as usize;
            }
            if let Some(next) = self.child(node, b) {
                return next;
            }
            node = self.fail[node] as usize;
        }
    }

    fn for_each_match(
        &self,
        patterns: &[String],
        bytes: &[u8],
        mut found: impl FnMut(usize, usize),
    ) {
        // `match_indices` resumes after each accepted occurrence of the same literal.
        let mut resume = vec![0usize; patterns.len()];
        let mut node = 0usize;
        let mut i = 0;
        while i < bytes.len() {
            if node == 0 {
                while i < bytes.len() && self.root[bytes[i] as usize] == 0 {
                    i += 1;
                }
                if i == bytes.len() {
                    break;
                }
            }
            node = self.step(node, bytes[i]);
            i += 1;
            let mut hit = if self.pattern[node] != NONE {
                node as u32
            } else {
                self.output[node]
            };
            while hit != NONE {
                let id = self.pattern[hit as usize] as usize;
                let start = i - patterns[id].len();
                if start >= resume[id] {
                    resume[id] = i;
                    found(start, i);
                }
                hit = self.output[hit as usize];
            }
        }
    }

    fn contains_any(&self, bytes: &[u8]) -> bool {
        let mut node = 0usize;
        for &b in bytes {
            if node == 0 && self.root[b as usize] == 0 {
                continue;
            }
            node = self.step(node, b);
            if self.pattern[node] != NONE || self.output[node] != NONE {
                return true;
            }
        }
        false
    }

    /// Length of the longest suffix of `bytes` that is a proper prefix of a literal.
    /// Only the last `max_len - 1` bytes can contribute, so only they are read.
    fn open_prefix_len(&self, bytes: &[u8]) -> usize {
        let from = bytes.len().saturating_sub(self.max_len.saturating_sub(1));
        let mut node = 0usize;
        for &b in &bytes[from..] {
            node = self.step(node, b);
        }
        // The failure chain lists every trie suffix from longest to shortest.
        // A node with a child is a proper prefix of some literal.
        while node != 0 && self.edges(node).is_empty() {
            node = self.fail[node] as usize;
        }
        self.depth[node] as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collect(set: &LiteralSet, text: &str) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        set.for_each_match(text, |s, e| out.push((s, e)));
        out.sort_unstable();
        out
    }

    fn both(literals: &[&str]) -> (LiteralSet, LiteralSet) {
        let owned: Vec<String> = literals.iter().map(|s| (*s).to_owned()).collect();
        (
            LiteralSet::with_scan_limit(owned.clone(), usize::MAX),
            LiteralSet::with_scan_limit(owned, 0),
        )
    }

    /// Deterministic xorshift so the differential test needs no extra crate.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
            items[self.next() as usize % items.len()]
        }
    }

    #[test]
    fn automaton_matches_per_literal_search_on_overlapping_and_utf8_rules() {
        let cases: &[(&[&str], &str)] = &[
            (&["aa", "a", "aaa"], "aaaaaaa"),
            (&["abab", "bab", "ab"], "abababab xababa"),
            (&["he", "she", "his", "hers"], "ushers ahishers"),
            (&["猫猫", "猫", "小猫咪", "咪"], "小猫咪猫猫猫🙂猫"),
            (&["🧪/x", "/x=", "x=hide"], "🧪/x=hide 🧪/x"),
            (&["secret", "secret", ""], "a secret, secretsecret"),
            (
                &["internal.corp", "corp.example", "rp.e"],
                "internal.corp.example",
            ),
        ];
        for &(literals, text) in cases {
            let (scan, automaton) = both(literals);
            assert!(automaton.automaton.is_some());
            assert_eq!(
                collect(&scan, text),
                collect(&automaton, text),
                "{literals:?}"
            );
            assert_eq!(scan.contains_any(text), automaton.contains_any(text));
            for cut in 0..=text.len() {
                let bytes = &text.as_bytes()[..cut];
                for start in [cut, cut.saturating_sub(1), 0] {
                    assert_eq!(
                        scan.pending_start(bytes, start),
                        automaton.pending_start(bytes, start),
                        "{literals:?} at {cut}/{start}"
                    );
                }
            }
        }
    }

    #[test]
    fn automaton_matches_per_literal_search_on_random_shared_prefix_sets() {
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        let alphabet = ["a", "b", "ab", "猫", "-", "🙂"];
        for round in 0..400 {
            let count = 1 + rng.next() as usize % 24;
            let literals: Vec<String> = (0..count)
                .map(|_| {
                    let len = 1 + rng.next() as usize % 5;
                    (0..len).map(|_| rng.pick(&alphabet)).collect()
                })
                .collect();
            let text: String = (0..rng.next() as usize % 96)
                .map(|_| rng.pick(&alphabet))
                .collect();
            let refs: Vec<&str> = literals.iter().map(String::as_str).collect();
            let (scan, automaton) = both(&refs);
            assert_eq!(
                collect(&scan, &text),
                collect(&automaton, &text),
                "round {round}: {literals:?} in {text:?}"
            );
            assert_eq!(scan.contains_any(&text), automaton.contains_any(&text));
            let bytes = text.as_bytes();
            assert_eq!(
                scan.pending_start(bytes, bytes.len()),
                automaton.pending_start(bytes, bytes.len()),
                "round {round}: {literals:?} in {text:?}"
            );
        }
    }

    #[test]
    fn empty_and_duplicate_literals_are_dropped() {
        let set = LiteralSet::new(vec![String::new(), "x".into(), "x".into()]);
        assert_eq!(set.patterns, ["x"]);
        assert!(LiteralSet::new(vec![String::new()]).is_empty());
    }
}
