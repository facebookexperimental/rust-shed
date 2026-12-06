/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is dual-licensed under either the MIT license found in the
 * LICENSE-MIT file in the root directory of this source tree or the Apache
 * License, Version 2.0 found in the LICENSE-APACHE file in the root directory
 * of this source tree. You may select, at your option, one of the
 * above-listed licenses.
 */

//! Source locations for parsed nodes, as byte ranges into the source text: see [`SourceLocation`]
//! & [`Loc`].
//!
//! ```
//! use token_location::IntoLoc;
//! use token_location::Located;
//! use token_location::SourceLocation;
//!
//! let source = "let answer = 42;";
//! let name = "answer".at(4..10);
//! let value = 42.at(13..15);
//! assert_eq!(&source[name.location.range()], "answer");
//!
//! // Spanning a larger node from its parts
//! let binding = name.location().to(value.location());
//! assert_eq!(binding, SourceLocation::new(4, 15));
//! assert_eq!(&source[binding.range()], "answer = 42");
//! ```

#![deny(warnings, missing_docs, clippy::all, rustdoc::broken_intra_doc_links)]

use std::fmt;
use std::ops::Deref;
use std::ops::DerefMut;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

/// The location of a node within a stream, as a half-open `[start, end)` range of byte offsets.
///
/// `start` is expected not to exceed `end`. Line & column information isn't tracked; derive it from
/// the source text when needed, e.g. with a line index.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct SourceLocation {
    /// The offset of the first byte
    pub start: usize,
    /// The offset just past the last byte, or `start` for an empty location
    pub end: usize,
}

impl SourceLocation {
    /// Returns the location of the bytes from `start` up to, but excluding, `end`.
    #[inline]
    pub fn new(start: usize, end: usize) -> Self {
        SourceLocation { start, end }
    }

    /// Returns a zero-width [`SourceLocation`] at `offset`.
    #[inline]
    pub fn point(offset: usize) -> Self {
        Self::new(offset, offset)
    }

    /// Returns a zero-width [`SourceLocation`] at the start of the input.
    #[inline]
    pub fn begin() -> Self {
        Self::point(0)
    }

    /// The number of bytes covered.
    #[inline]
    pub fn len(&self) -> usize {
        self.end.saturating_sub(self.start)
    }

    /// Whether no bytes are covered, e.g. for a [`point`](Self::point).
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Whether the byte at `offset` is covered.
    #[inline]
    pub fn contains(&self, offset: usize) -> bool {
        self.start <= offset && offset < self.end
    }

    /// Whether any byte is covered by both `self` & `other`.
    #[inline]
    pub fn overlaps(&self, other: &Self) -> bool {
        self.start != self.end
            && other.start != other.end
            && self.start < other.end
            && other.start < self.end
    }

    /// Returns the range from the start of `self` up to the end of `other`, e.g. to span a node from
    /// its first to its last child.
    #[inline]
    pub fn to(&self, other: SourceLocation) -> Self {
        Self::new(self.start, other.end)
    }

    /// Returns a zero-width [`SourceLocation`] "point" at the end of `self`.
    ///
    /// Useful for anchoring an empty or synthesized node (e.g. an absent field
    /// list) at a single position rather than spanning a range.
    #[inline]
    pub fn end_point(&self) -> SourceLocation {
        Self::point(self.end)
    }

    /// The byte range of `self`, e.g. for slicing the source text.
    #[inline]
    pub fn range(&self) -> Range<usize> {
        self.start..self.end
    }
}

impl fmt::Display for SourceLocation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}..{}", self.start, self.end)
    }
}

impl From<Range<usize>> for SourceLocation {
    #[inline]
    fn from(value: Range<usize>) -> Self {
        Self::new(value.start, value.end)
    }
}

impl From<SourceLocation> for Range<usize> {
    #[inline]
    fn from(value: SourceLocation) -> Self {
        value.range()
    }
}

/// A node alongside its location in the source text.
///
/// Derefs to the node, so its fields & methods can be used directly.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Loc<T> {
    /// The located node
    pub node: T,
    /// Where the node is in the source text
    pub location: SourceLocation,
}

impl<T> Loc<T> {
    /// Pairs `node` with its `location`.
    #[inline]
    pub fn new(node: T, location: SourceLocation) -> Self {
        Self { node, location }
    }

    /// Maps the node, keeping its location.
    #[inline]
    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> Loc<U> {
        Loc {
            node: f(self.node),
            location: self.location,
        }
    }

    /// Maps the node with a fallible function, keeping its location.
    #[inline]
    pub fn try_map<U, E>(self, f: impl FnOnce(T) -> Result<U, E>) -> Result<Loc<U>, E> {
        Ok(Loc {
            node: f(self.node)?,
            location: self.location,
        })
    }
}

impl<T: Deref> Loc<T> {
    /// Borrows the node's target, keeping its location, like [`Option::as_deref`].
    #[inline]
    pub fn as_deref(&self) -> Loc<&T::Target> {
        Loc {
            node: &self.node,
            location: self.location,
        }
    }
}

impl<T> Deref for Loc<T> {
    type Target = T;

    #[inline]
    fn deref(&self) -> &Self::Target {
        &self.node
    }
}

impl<T> DerefMut for Loc<T> {
    #[inline]
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.node
    }
}

/// Extension trait to pair any value with a location, converting it into a [`Loc`].
///
/// ```
/// use token_location::IntoLoc;
///
/// let name = "foo".at(0..3);
/// assert_eq!(*name, "foo");
/// assert_eq!(name.location.len(), 3);
/// ```
pub trait IntoLoc: Sized {
    /// Pairs `self` with `location`.
    fn at(self, location: impl Into<SourceLocation>) -> Loc<Self>;

    /// Pairs `self` with an empty location at the start of the input.
    #[inline]
    fn at_begin(self) -> Loc<Self> {
        self.at(SourceLocation::begin())
    }
}

/// Blanket implementation for all types to provide a default implementation of [`IntoLoc`]
impl<T> IntoLoc for T {
    #[inline]
    fn at(self, location: impl Into<SourceLocation>) -> Loc<T> {
        Loc {
            node: self,
            location: location.into(),
        }
    }
}

/// Values that know their location in the source text
pub trait Located {
    /// The location of `self` in the source text.
    fn location(&self) -> SourceLocation;
}

/// Implementation of [`Located`] for SourceLocation itself
impl Located for SourceLocation {
    #[inline]
    fn location(&self) -> SourceLocation {
        *self
    }
}

/// Blanket implementation of [`Located`] for all [`Loc`] wrappers
impl<T> Located for Loc<T> {
    #[inline]
    fn location(&self) -> SourceLocation {
        self.location
    }
}

impl<T: Located> Located for Rc<T> {
    #[inline]
    fn location(&self) -> SourceLocation {
        self.deref().location()
    }
}

impl<T: Located> Located for Arc<T> {
    #[inline]
    fn location(&self) -> SourceLocation {
        self.deref().location()
    }
}

impl<T: Located> Located for Box<T> {
    #[inline]
    fn location(&self) -> SourceLocation {
        self.deref().location()
    }
}

impl<T: Located> Located for &T {
    #[inline]
    fn location(&self) -> SourceLocation {
        (*self).location()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn location_of(node: impl Located) -> SourceLocation {
        node.location()
    }

    #[test]
    fn contains_is_end_exclusive() {
        let loc = SourceLocation::new(2, 5);
        assert!(!loc.contains(1));
        assert!(loc.contains(2));
        assert!(loc.contains(4));
        assert!(!loc.contains(5), "the end offset is one past the last byte");
    }

    #[test]
    fn overlaps() {
        let loc = SourceLocation::new(2, 5);
        assert!(loc.overlaps(&SourceLocation::new(4, 8)));
        assert!(loc.overlaps(&SourceLocation::new(0, 3)));
        assert!(
            !loc.overlaps(&SourceLocation::new(5, 8)),
            "adjacent ranges share no bytes"
        );
    }

    #[test]
    fn zero_width_location_shares_no_bytes() {
        let span = SourceLocation::new(0, 2);
        for offset in [0, 1, 2] {
            let point = SourceLocation::point(offset);
            assert_eq!(
                [point.overlaps(&span), span.overlaps(&point)],
                [false, false],
                "a point at offset {offset} shares no bytes in either order",
            );
        }
    }

    #[test]
    fn spans_and_points() {
        let name = SourceLocation::new(4, 10);
        let value = SourceLocation::new(13, 15);
        assert_eq!(name.to(value), SourceLocation::new(4, 15));
        assert_eq!(name.len(), 6);
        assert_eq!(name.end_point(), SourceLocation::point(10));
        assert!(name.end_point().is_empty());
        assert_eq!(SourceLocation::begin(), SourceLocation::point(0));
    }

    #[test]
    fn converts_to_and_from_ranges() {
        let loc = SourceLocation::from(2..5);
        assert_eq!(loc, SourceLocation::new(2, 5));
        assert_eq!(Range::<usize>::from(loc), 2..5);
        assert_eq!(loc.range(), 2..5);
        assert_eq!(loc.to_string(), "2..5");
    }

    #[test]
    fn mapping_keeps_the_location() {
        let loc = "42".at(3..5);
        assert_eq!(loc.map(str::len), 2usize.at(3..5));
        assert_eq!(loc.try_map(str::parse::<u32>), Ok(42u32.at(3..5)));
        assert!(loc.try_map(str::parse::<bool>).is_err());
        assert_eq!(String::from("42").at(3..5).as_deref(), loc);
    }

    #[test]
    fn located_through_wrappers() {
        let loc = String::from("x").at(1..2);
        let expected = loc.location;
        assert_eq!(location_of(expected), expected);
        assert_eq!(location_of(&loc), expected);
        assert_eq!(location_of(Box::new(loc.clone())), expected);
        assert_eq!(location_of(Arc::new(loc.clone())), expected);
        assert_eq!(location_of(Rc::new(loc)), expected);
    }
}
