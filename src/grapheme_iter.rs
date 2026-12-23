//! Iterator over a range of the grapheme clusters of a [`Buffer`](crate::Buffer).

/// Iterates over the grapheme clusters `[start, end)` of a string, given the
/// byte offset of every grapheme in it.
///
/// Created by the `range_graphemes*` methods of [`Buffer`](crate::Buffer).
/// Out of range bounds are clamped, so an empty or inverted range is empty.
#[derive(Debug, Clone, Default)]
pub struct GraphemeIter<'a> {
    data: &'a str,
    offsets: &'a [usize],
    // Next grapheme to return from the front.
    front: usize,
    // One past the next grapheme to return from the back.
    back: usize,
    // The full range, for slice().
    min_grapheme: usize,
    max_grapheme: usize,
}

impl<'a> GraphemeIter<'a> {
    /// Iterator over graphemes `start..end` of `data`, `offsets` holds the byte
    /// offset of each grapheme in data.
    pub(crate) fn new(data: &'a str, offsets: &'a [usize], start: usize, end: usize) -> Self {
        let max_grapheme = end.min(offsets.len());
        let min_grapheme = start.min(max_grapheme);
        GraphemeIter {
            data,
            offsets,
            front: min_grapheme,
            back: max_grapheme,
            min_grapheme,
            max_grapheme,
        }
    }

    /// Byte offset of grapheme idx (the end of data for one past the last).
    fn byte_offset(&self, idx: usize) -> usize {
        self.offsets.get(idx).copied().unwrap_or(self.data.len())
    }

    fn grapheme(&self, idx: usize) -> &'a str {
        let data: &'a str = self.data;
        &data[self.byte_offset(idx)..self.byte_offset(idx + 1)]
    }

    /// The whole range (independent of iteration) as a string slice.
    pub fn slice(&self) -> &'a str {
        let data: &'a str = self.data;
        &data[self.byte_offset(self.min_grapheme)..self.byte_offset(self.max_grapheme)]
    }

    /// The grapheme at index idx (an index into the whole string, not the
    /// range), None if idx is outside of the range.
    pub fn get(&self, idx: usize) -> Option<&'a str> {
        if idx >= self.min_grapheme && idx < self.max_grapheme {
            Some(self.grapheme(idx))
        } else {
            None
        }
    }
}

impl<'a> From<GraphemeIter<'a>> for String {
    fn from(g_iter: GraphemeIter) -> Self {
        g_iter.slice().to_string()
    }
}

impl<'a> Iterator for GraphemeIter<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<Self::Item> {
        if self.front < self.back {
            let g = self.grapheme(self.front);
            self.front += 1;
            Some(g)
        } else {
            None
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let len = self.back - self.front;
        (len, Some(len))
    }
}

impl DoubleEndedIterator for GraphemeIter<'_> {
    fn next_back(&mut self) -> Option<Self::Item> {
        if self.front < self.back {
            self.back -= 1;
            Some(self.grapheme(self.back))
        } else {
            None
        }
    }
}

impl ExactSizeIterator for GraphemeIter<'_> {}

impl std::iter::FusedIterator for GraphemeIter<'_> {}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "012\u{924}\u{947}345";
    const OFFSETS: &[usize] = &[0, 1, 2, 3, 9, 10, 11];

    #[test]
    fn test_get() {
        let gs = GraphemeIter::new(BASE, OFFSETS, 0, 7);
        assert_eq!("5", gs.get(6).unwrap());
        assert_eq!("\u{924}\u{947}", gs.get(3).unwrap());
        assert_eq!(None, gs.get(7));
        let gs = GraphemeIter::new(BASE, OFFSETS, 2, 4);
        assert_eq!(None, gs.get(1));
        assert_eq!("2", gs.get(2).unwrap());
        assert_eq!("\u{924}\u{947}", gs.get(3).unwrap());
        assert_eq!(None, gs.get(4));
    }

    #[test]
    fn test_slices() {
        let true_min_artificial_max = GraphemeIter::new(BASE, OFFSETS, 0, 6);
        assert_eq!("012\u{924}\u{947}34", true_min_artificial_max.slice());

        let true_min_and_max = GraphemeIter::new(BASE, OFFSETS, 0, 7);
        assert_eq!("012\u{924}\u{947}345", true_min_and_max.slice());

        let artificial_min_and_true_max = GraphemeIter::new(BASE, OFFSETS, 2, 7);
        assert_eq!("2\u{924}\u{947}345", artificial_min_and_true_max.slice());

        let artificial_min_and_max = GraphemeIter::new(BASE, OFFSETS, 2, 4);
        assert_eq!("2\u{924}\u{947}", artificial_min_and_max.slice());

        let one_grapheme = GraphemeIter::new(BASE, OFFSETS, 3, 4);
        assert_eq!("\u{924}\u{947}", one_grapheme.slice());

        let no_graphemes = GraphemeIter::new(BASE, OFFSETS, 3, 3);
        assert_eq!("", no_graphemes.slice());
    }

    #[test]
    fn test_iterate() {
        let gs = GraphemeIter::new(BASE, OFFSETS, 0, 7);
        assert_eq!(BASE, gs.clone().collect::<String>());
        assert_eq!(BASE, gs.slice());
        assert_eq!(7, gs.count());
    }

    #[test]
    fn test_iterate_forward_slice() {
        let gs = GraphemeIter::new(BASE, OFFSETS, 3, 6);
        assert_eq!("\u{924}\u{947}34", gs.clone().collect::<String>());
        assert_eq!("\u{924}\u{947}34", gs.slice());
    }

    #[test]
    fn test_iterate_back() {
        let gs = GraphemeIter::new(BASE, OFFSETS, 0, 7);
        assert_eq!("543\u{924}\u{947}210", gs.clone().rev().collect::<String>());
        assert_eq!(BASE, gs.slice());
    }

    #[test]
    fn test_iterate_backwards_slice() {
        let gs = GraphemeIter::new(BASE, OFFSETS, 3, 6);
        assert_eq!("43\u{924}\u{947}", gs.clone().rev().collect::<String>());
        assert_eq!("\u{924}\u{947}34", gs.slice());
    }

    #[test]
    fn test_special_case_back_iter() {
        let mut iter = GraphemeIter::new(BASE, OFFSETS, 6, 7);
        assert_eq!(1, iter.len());
        assert_eq!("5", iter.next_back().unwrap());
        assert_eq!(0, iter.len());
        assert_eq!(None, iter.next_back());

        let mut iter = GraphemeIter::new(BASE, OFFSETS, 0, 1);
        assert_eq!(1, iter.len());
        assert_eq!("0", iter.next_back().unwrap());
        assert_eq!(0, iter.len());
        assert_eq!(None, iter.next());
    }

    #[test]
    fn test_special_case_forward_iter() {
        let mut iter = GraphemeIter::new(BASE, OFFSETS, 6, 7);
        assert_eq!(1, iter.len());
        assert_eq!("5", iter.next().unwrap());
        assert_eq!(0, iter.len());

        let mut iter = GraphemeIter::new(BASE, OFFSETS, 0, 1);
        assert_eq!(1, iter.len());
        assert_eq!("0", iter.next().unwrap());
        assert_eq!(0, iter.len());
        assert_eq!(None, iter.next());
    }

    #[test]
    fn test_exact_size_iter() {
        let mut iter = GraphemeIter::new(BASE, OFFSETS, 3, 6);
        assert_eq!(3, iter.len());
        assert_eq!("4", iter.next_back().unwrap());
        assert_eq!(2, iter.len());
        assert_eq!("\u{924}\u{947}", iter.next().unwrap());
        assert_eq!(1, iter.len());
        assert_eq!("3", iter.next_back().unwrap());
        assert_eq!(0, iter.len());
        assert_eq!(None, iter.next());
        assert_eq!(None, iter.next_back());
    }

    #[test]
    fn test_empty_ranges() {
        // An empty range at the start of a non-empty string used to return the
        // first grapheme.
        let mut iter = GraphemeIter::new(BASE, OFFSETS, 0, 0);
        assert_eq!(None, iter.next());
        assert_eq!("", iter.slice());
        let mut iter = GraphemeIter::new(BASE, OFFSETS, 0, 0);
        assert_eq!(None, iter.next_back());
        // Inverted and out of range bounds are clamped.
        let iter = GraphemeIter::new(BASE, OFFSETS, 5, 2);
        assert_eq!(0, iter.len());
        assert_eq!("", iter.slice());
        let iter = GraphemeIter::new(BASE, OFFSETS, 5, 100);
        assert_eq!("45", iter.slice());
        assert_eq!(vec!["4", "5"], iter.collect::<Vec<_>>());
        let iter = GraphemeIter::new(BASE, OFFSETS, 100, 200);
        assert_eq!("", iter.slice());
        assert_eq!(0, iter.len());
    }

    #[test]
    fn test_empty_grapheme_iter() {
        let gs = GraphemeIter::default();
        assert_eq!(None, gs.get(8));
        assert_eq!("", gs.slice());
        assert_eq!(0, gs.len());
        let g: String = gs.into();
        assert_eq!("", g);

        let mut gs = GraphemeIter::default();
        assert_eq!(None, gs.next());
        let mut gs = GraphemeIter::default();
        assert_eq!(None, gs.next_back());
    }
}
