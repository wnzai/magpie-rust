//! Custom `--privacy-literal` matching without external dependencies.
//!
//! A handful of literals are cheapest to find with `str::match_indices`, which
//! uses a vectorised two-way search per literal. Larger sets would repeat that
//! full-text pass once per literal (`O(K·N)`), so they share one byte-level
//! Aho-Corasick automaton that reads the text once (`O(N + occurrences)`).
//!
//! A literal that ends with many other literals (`x`, `xx`, `xxx`, ...) would
//! make the automaton report every one of them at every byte. Literals whose
//! suffix chain is deeper than `MAX_CHAIN` stay on the per-literal search, so
//! the automaton visits at most `MAX_CHAIN` outputs per byte and such rule sets
//! never cost more than one search per literal.
//!
//! Both paths report exactly what `text.match_indices(literal)` reports for
//! every literal: leftmost, non-overlapping occurrences of the same literal,
//! while occurrences of different literals may overlap. Since literals and
//! text are valid UTF-8, every byte-level match starts and ends on a char
//! boundary.

/// Sets up to this size keep the per-literal search.
const SCAN_LIMIT: usize = 4;
/// Most literals the automaton may report ending at one byte.
const MAX_CHAIN: u32 = 8;
const NONE: u32 = u32::MAX;

pub(super) struct LiteralSet {
    /// Literals searched one at a time.
    scan: Vec<String>,
    /// Literals sharing the automaton, in automaton pattern order.
    indexed: Vec<String>,
    automaton: Option<Automaton>,
}

impl LiteralSet {
    /// Drops empty and repeated literals. A repeat produces identical spans,
    /// which the span merge collapses anyway, so dropping it changes nothing.
    pub(super) fn new(literals: Vec<String>) -> Self {
        Self::with_scan_limit(literals, SCAN_LIMIT)
    }

    fn with_scan_limit(literals: Vec<String>, scan_limit: usize) -> Self {
        // Literal order has no effect on the reported spans.
        let mut patterns = literals;
        patterns.retain(|literal| !literal.is_empty());
        patterns.sort_unstable();
        patterns.dedup();
        patterns.shrink_to_fit();
        if patterns.len() <= scan_limit {
            return Self {
                scan: patterns,
                indexed: Vec::new(),
                automaton: None,
            };
        }
        let full = Automaton::new(&patterns);
        let deep = full.deep_chain_patterns(&patterns);
        if deep.iter().all(|&d| !d) {
            return Self {
                scan: Vec::new(),
                indexed: patterns,
                automaton: Some(full),
            };
        }
        drop(full);
        let (mut scan, mut indexed) = (Vec::new(), Vec::new());
        for (literal, deep) in patterns.into_iter().zip(deep) {
            if deep { &mut scan } else { &mut indexed }.push(literal);
        }
        if indexed.len() <= scan_limit {
            scan.append(&mut indexed);
        }
        let automaton = (!indexed.is_empty()).then(|| Automaton::new(&indexed));
        Self {
            scan,
            indexed,
            automaton,
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.scan.is_empty() && self.indexed.is_empty()
    }

    /// Calls `found(start, end)` for every `match_indices` occurrence of every literal.
    /// Occurrences are not reported in start order.
    pub(super) fn for_each_match(&self, text: &str, mut found: impl FnMut(usize, usize)) {
        for literal in &self.scan {
            for (start, matched) in text.match_indices(literal.as_str()) {
                found(start, start + matched.len());
            }
        }
        if let Some(automaton) = &self.automaton {
            automaton.for_each_match(&self.indexed, text.as_bytes(), found);
        }
    }

    pub(super) fn contains_any(&self, text: &str) -> bool {
        self.automaton
            .as_ref()
            .is_some_and(|automaton| automaton.contains_any(text.as_bytes()))
            || self
                .scan
                .iter()
                .any(|literal| text.contains(literal.as_str()))
    }

    /// Lowers `start` to the earliest offset whose suffix is a proper prefix of some
    /// literal, so a literal split across stream fragments is held back whole.
    pub(super) fn pending_start(&self, bytes: &[u8], start: usize) -> usize {
        let len = bytes.len();
        let mut start = start;
        if let Some(automaton) = &self.automaton {
            start = start.min(len - automaton.open_prefix_len(bytes));
        }
        for literal in &self.scan {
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
        // Build the trie with flat sibling lists, avoiding one allocation per
        // node, then lay each node's edges out contiguously and sorted.
        let mut first = vec![NONE];
        let mut sibling: Vec<u32> = vec![NONE];
        let mut label = vec![0u8];
        let mut pattern = vec![NONE];
        let mut depth = vec![0u32];
        for (id, literal) in patterns.iter().enumerate() {
            let mut node = 0usize;
            for &b in literal.as_bytes() {
                let mut child = first[node];
                while child != NONE && label[child as usize] != b {
                    child = sibling[child as usize];
                }
                node = if child != NONE {
                    child as usize
                } else {
                    let next = first.len();
                    first.push(NONE);
                    sibling.push(first[node]);
                    first[node] = next as u32;
                    label.push(b);
                    pattern.push(NONE);
                    depth.push(depth[node] + 1);
                    next
                };
            }
            pattern[node] = id as u32;
        }
        let count = first.len();
        let mut edge_start = Vec::with_capacity(count + 1);
        let mut edge_bytes = Vec::with_capacity(count - 1);
        let mut edge_next = Vec::with_capacity(count - 1);
        for &head in &first {
            let from = edge_bytes.len();
            edge_start.push(from as u32);
            let mut child = head;
            while child != NONE {
                edge_bytes.push(label[child as usize]);
                edge_next.push(child);
                child = sibling[child as usize];
            }
            // Insertion sort keeps this in place; most nodes have one child.
            for i in from + 1..edge_bytes.len() {
                let mut j = i;
                while j > from && edge_bytes[j - 1] > edge_bytes[j] {
                    edge_bytes.swap(j - 1, j);
                    edge_next.swap(j - 1, j);
                    j -= 1;
                }
            }
        }
        edge_start.push(edge_bytes.len() as u32);
        drop((first, sibling, label));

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

        // Breadth-first order: a node's failure target is always shallower.
        let mut queue: Vec<u32> = automaton.edges(0).map(|e| automaton.edge_next[e]).collect();
        queue.reserve(count);
        let mut head = 0;
        while head < queue.len() {
            let node = queue[head] as usize;
            head += 1;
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
                queue.push(child as u32);
            }
        }
        automaton
    }

    /// Marks literals that end with more than `MAX_CHAIN - 1` other kept
    /// literals. Shorter literals are decided first, and a literal's chain only
    /// counts kept literals, so the kept set never reports more than
    /// `MAX_CHAIN` literals at one byte: every literal ending there is a suffix
    /// of the longest one.
    fn deep_chain_patterns(&self, patterns: &[String]) -> Vec<bool> {
        let mut order: Vec<usize> = (0..patterns.len()).collect();
        order.sort_by_key(|&id| patterns[id].len());
        let mut chain = vec![0u32; patterns.len()];
        let mut deep = vec![false; patterns.len()];
        for id in order {
            let mut node = 0usize;
            for &b in patterns[id].as_bytes() {
                node = self.child(node, b).expect("literal is in the trie");
            }
            let mut below = self.output[node];
            while below != NONE && deep[self.pattern[below as usize] as usize] {
                below = self.output[below as usize];
            }
            let shorter = if below == NONE {
                0
            } else {
                chain[self.pattern[below as usize] as usize]
            };
            chain[id] = shorter + 1;
            deep[id] = chain[id] > MAX_CHAIN;
        }
        deep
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
            (
                NESTED,
                "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx ax xxxx axxxxxxxxxxxxxxx",
            ),
        ];
        for &(literals, text) in cases {
            let (scan, automaton) = both(literals);
            assert!(automaton.automaton.is_some() && scan.automaton.is_none());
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
        let alphabets: [&[&str]; 2] = [&["a", "b", "ab", "猫", "-", "🙂"], &["a", "a", "a", "b"]];
        for round in 0..800 {
            let alphabet = alphabets[round % 2];
            let count = 1 + rng.next() as usize % 24;
            let literals: Vec<String> = (0..count)
                .map(|_| {
                    let len = 1 + rng.next() as usize % (5 + 7 * (round % 2));
                    (0..len).map(|_| rng.pick(alphabet)).collect()
                })
                .collect();
            let text: String = (0..rng.next() as usize % 96)
                .map(|_| rng.pick(alphabet))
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

    const NESTED: &[&str] = &[
        "x",
        "xx",
        "xxx",
        "xxxx",
        "xxxxx",
        "xxxxxx",
        "xxxxxxx",
        "xxxxxxxx",
        "xxxxxxxxx",
        "xxxxxxxxxx",
        "xxxxxxxxxxx",
        "xxxxxxxxxxxx",
        "ax",
        "axx",
    ];

    #[test]
    fn deep_suffix_chains_leave_the_automaton() {
        let set = LiteralSet::new(NESTED.iter().map(|s| (*s).to_owned()).collect());
        // `x` .. `x`*8 plus `ax` and `axx` keep every chain at most 8 long.
        assert_eq!(set.indexed.len(), 10, "{:?}", set.indexed);
        assert_eq!(set.scan, &NESTED[8..12]);
        let nested: Vec<String> = (1..=512).map(|n| "x".repeat(n)).collect();
        let set = LiteralSet::new(nested);
        assert_eq!((set.indexed.len(), set.scan.len()), (8, 504));
    }

    #[test]
    fn empty_and_duplicate_literals_are_dropped() {
        let set = LiteralSet::new(vec![String::new(), "x".into(), "x".into()]);
        assert_eq!(set.scan, ["x"]);
        for k in [1, 4, 5, 64] {
            let mut literals = vec![String::new(); 3];
            literals.extend((0..k).map(|i| format!("rule-{i}")));
            literals.push(String::new());
            let set = LiteralSet::new(literals);
            assert_eq!(set.scan.len() + set.indexed.len(), k);
            let mut hits = Vec::new();
            set.for_each_match("a rule-0 b", |s, e| hits.push((s, e)));
            assert_eq!(hits, [(2, 8)]);
            assert!(!set.contains_any("no match"));
            assert_eq!(set.pending_start(b"plain", 5), 5);
        }
        assert!(LiteralSet::new(vec![String::new()]).is_empty());
    }
}
