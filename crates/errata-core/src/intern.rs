//! String interning: every name, dotted path and constant string becomes a dense [`Sym`].
//!
//! All strings live in one arena `String`; an open-addressing table of ids finds them again. One allocation
//! per arena growth instead of one per string, and a `Sym` is four bytes. Each worker interns into a file-local
//! table; the link stage re-interns those into one global table in file order, so ids are deterministic.

use std::hash::BuildHasher;

use rustc_hash::FxBuildHasher;

/// An interned string. [`Sym::NONE`] stands for "absent".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct Sym(pub(crate) u32);

impl Default for Sym {
    fn default() -> Self {
        Self::NONE
    }
}

impl Sym {
    pub(crate) const NONE: Sym = Sym(u32::MAX);

    pub(crate) fn is_none(self) -> bool {
        self == Self::NONE
    }

    pub(crate) fn index(self) -> usize {
        self.0 as usize
    }
}

#[derive(Debug, Default, Clone)]
pub(crate) struct Interner {
    arena: String,
    /// `(start, end)` of every string in `arena`, indexed by `Sym`.
    spans: Vec<(u32, u32)>,
    /// Open addressing: `0` is empty, otherwise `id + 1`.
    table: Vec<u32>,
}

impl Interner {
    pub(crate) fn with_capacity(strings: usize, bytes: usize) -> Self {
        let mut interner =
            Self { arena: String::with_capacity(bytes), spans: Vec::with_capacity(strings), table: Vec::new() };
        interner.table = vec![0; (strings * 2).next_power_of_two().max(64)];
        interner
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.spans.len()
    }

    pub(crate) fn get(&self, sym: Sym) -> &str {
        match self.spans.get(sym.index()) {
            Some(&(start, end)) => self.arena.get(start as usize..end as usize).unwrap_or(""),
            None => "",
        }
    }

    /// Look a string up without inserting it.
    #[cfg(test)]
    pub(crate) fn find(&self, text: &str) -> Option<Sym> {
        if self.table.is_empty() {
            return None;
        }
        let mask = self.table.len() - 1;
        let mut slot = (FxBuildHasher.hash_one(text) as usize) & mask;
        loop {
            match self.table[slot] {
                0 => return None,
                id => {
                    let sym = Sym(id - 1);
                    if self.get(sym) == text {
                        return Some(sym);
                    }
                }
            }
            slot = (slot + 1) & mask;
        }
    }

    pub(crate) fn intern(&mut self, text: &str) -> Sym {
        if self.table.is_empty() {
            self.table = vec![0; 64];
        }
        let mask = self.table.len() - 1;
        let mut slot = (FxBuildHasher.hash_one(text) as usize) & mask;
        loop {
            match self.table[slot] {
                0 => break,
                id => {
                    let sym = Sym(id - 1);
                    if self.get(sym) == text {
                        return sym;
                    }
                }
            }
            slot = (slot + 1) & mask;
        }
        let start = self.arena.len() as u32;
        self.arena.push_str(text);
        let sym = Sym(self.spans.len() as u32);
        self.spans.push((start, self.arena.len() as u32));
        self.table[slot] = sym.0 + 1;
        if self.spans.len() * 2 > self.table.len() {
            self.grow();
        }
        sym
    }

    fn grow(&mut self) {
        let capacity = self.table.len() * 2;
        let mask = capacity - 1;
        let mut table = vec![0u32; capacity];
        for (index, &(start, end)) in self.spans.iter().enumerate() {
            let text = self.arena.get(start as usize..end as usize).unwrap_or("");
            let mut slot = (FxBuildHasher.hash_one(text) as usize) & mask;
            while table[slot] != 0 {
                slot = (slot + 1) & mask;
            }
            table[slot] = index as u32 + 1;
        }
        self.table = table;
    }

    /// Iterate `(sym, text)` in id order.
    pub(crate) fn iter(&self) -> impl Iterator<Item = (Sym, &str)> {
        self.spans.iter().enumerate().map(|(index, &(start, end))| {
            (Sym(index as u32), self.arena.get(start as usize..end as usize).unwrap_or(""))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interning_is_stable_and_dense() {
        let mut interner = Interner::default();
        let words: Vec<String> = (0..1000).map(|index| format!("name{index}")).collect();
        let syms: Vec<Sym> = words.iter().map(|word| interner.intern(word)).collect();
        for (index, word) in words.iter().enumerate() {
            assert_eq!(interner.intern(word), syms[index]);
            assert_eq!(interner.get(syms[index]), word);
            assert_eq!(interner.find(word), Some(syms[index]));
            assert_eq!(syms[index].index(), index);
        }
        assert_eq!(interner.find("missing"), None);
        assert_eq!(interner.len(), 1000);
        assert_eq!(interner.intern(""), Sym(1000));
        assert_eq!(interner.get(Sym::NONE), "");
        assert_eq!(interner.iter().count(), 1001);
        assert_eq!(Interner::with_capacity(4, 16).intern("b"), Sym(0));
    }
}
